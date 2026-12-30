//! `split --node ...`: the steps of a file spread over several nodes. A node that is free
//! takes the next step. What a step wrote comes back into one folder. A node that stops
//! answering has its step run on another.
//!
//! The submodules are the other mesh: a laptop offloads a job to a machine of the same person over the local network,
//! with iroh (`net`, the feature `mesh`), and the settings both read (`settings`).

// the notification and the panel of requests to join are the window's; a program without the window does not use them
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
pub mod join_notice;
pub mod settings;
pub mod verbs;
#[cfg(feature = "mesh")]
pub mod firewall;
#[cfg(feature = "mesh")]
pub mod listener;
#[cfg(feature = "mesh")]
pub mod net;

/// `azci mesh ...` and `azci join <code>`: the mesh of the person's own machines.
pub fn command(store: &Store, name: &str, args: &[String]) -> Result<u8, String> {
    #[cfg(feature = "mesh")]
    return net::cli::command(store, name, args);
    #[cfg(not(feature = "mesh"))]
    {
        let _ = (store, args);
        Err(format!("`azci {name}` is in the builds with the feature `mesh`; this one has none"))
    }
}

/// The listener service of this machine (`network create` and `join` install it).
pub fn install_listener(store: &Store, args: &[String]) -> Result<u8, String> {
    #[cfg(feature = "mesh")]
    return listener::install_command(store, args);
    #[cfg(not(feature = "mesh"))]
    {
        let _ = (store, args);
        Err("this build of azci has no mesh, so it has no listener to install".to_string())
    }
}

/// `azci uninstall`: the listener service of this machine goes.
pub fn remove_listener(store: &Store, json_out: bool, args: &[String]) -> Result<u8, String> {
    #[cfg(feature = "mesh")]
    return listener::remove_command(store, json_out, args);
    #[cfg(not(feature = "mesh"))]
    {
        let _ = (store, json_out, args);
        Err("this build of azci has no mesh, so it has no listener service".to_string())
    }
}

/// What `-n NAME` and `--network NAME` accept: the name of the network of this machine and the hosted network of Azlin.
pub fn check_selected(asked: &str) -> Result<(), String> {
    #[cfg(feature = "mesh")]
    return net::network::check_selected(asked);
    #[cfg(not(feature = "mesh"))]
    {
        let _ = asked;
        Err(format!("This machine is in no network; -n takes the name of the network of this machine or {}", "ci.azlin.io"))
    }
}

/// The line `azci status` prints for the network of this machine; `None` for a machine in no network and in a build without the
/// mesh.
pub fn network_status() -> Option<String> {
    #[cfg(feature = "mesh")]
    return net::network::status_line();
    #[cfg(not(feature = "mesh"))]
    None
}

/// The line `azci status` prints for the listener service; `None` in a build without the mesh, on a system without a service
/// manager, and, with `quiet_if_absent`, when no listener is installed (a line an agent does not need to pay for).
pub fn listener_status(store: &Store, quiet_if_absent: bool) -> Option<String> {
    #[cfg(feature = "mesh")]
    return listener::status_text(store, quiet_if_absent);
    #[cfg(not(feature = "mesh"))]
    {
        let _ = (store, quiet_if_absent);
        None
    }
}

use std::{
    collections::{BTreeSet, HashSet, VecDeque},
    path::Path,
    sync::{mpsc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError},
    thread,
};

use azlin_secrets::Zeroizing;

use crate::{
    file_worker::Worker,
    job::{Code, Spec, Status, Store},
    known_files::Known,
    lost::{self, Health},
    metrics::Kind,
    metrics_flow::{Recorder, LOCAL},
    native_linux,
    node::{self, Node},
    profile, runner,
    split::Outcome,
    tool_use,
};

/// Where a runner tells what happens to its steps. `file_steps[i]` is the number, from 1, that step `i` of the
/// runner's list has in the file of steps.
pub struct Watch<'a> {
    pub recorder: &'a Recorder,
    pub file_steps: &'a [usize],
}

impl Watch<'_> {
    fn number(&self, step: usize) -> usize {
        self.file_steps.get(step).copied().unwrap_or(step) + 1
    }

    fn event(&self, node: &str, step: usize, kind: Kind) {
        self.recorder.event(node, self.number(step), kind, 0);
    }

    /// A tool was on the node already (a cache hit) or had to be sent (a miss), after `millis`.
    fn cache(&self, node: &str, step: usize, hit: bool, millis: u64) {
        let kind = if hit { Kind::CacheHit } else { Kind::CacheMiss };
        self.recorder.event(node, self.number(step), kind, millis as i64);
    }

    fn bind(&self, node: &str, job: &str, step: usize) {
        if let Ok(job) = job.parse::<Code>() {
            self.recorder.bind(node, job.value(), self.number(step));
        }
    }

    fn ended(&self, node: &str, job: &str) {
        if let Ok(job) = job.parse::<Code>() {
            self.recorder.ended(node, job.value());
        }
    }
}

/// A runner that stopped answering in the middle of a step.
#[derive(Debug)]
pub struct Gone {
    /// What failed.
    pub what: String,
    /// The step's job on that runner, if it had started.
    pub job: Option<String>,
}

/// A place a step can run.
pub trait Runner: Sync {
    fn name(&self) -> &str;
    /// Runs a step to its end. `step` counts from 0 in the list the splitter was given. `Err`: the runner is
    /// gone and the step has to run elsewhere.
    fn run(&self, step: usize, command: &str) -> Result<Outcome, Gone>;
    /// Finds out why the runner is gone. This may take a while: the step is already on its
    /// way to another runner.
    fn why(&self, _gone: &Gone) -> Option<String> {
        None
    }
    /// Whether the runner can take this step. A `@linux` step goes to a runner whose list holds its program, and a step
    /// that starts a guest goes to a runner with `/dev/kvm`.
    fn takes(&self, _line: &str) -> bool {
        true
    }
}

/// Whether a step line is a `@linux` step whose program is off `listed`; the node would refuse it.
fn unlisted(listed: &BTreeSet<String>, line: &str) -> bool {
    native_linux::program_of(&profile::parse(line).command).is_some_and(|program| !listed.contains(&program))
}

/// Whether a step line starts a guest while the runner has no `/dev/kvm`; the step would stop at the device.
fn lacks_device(has: bool, line: &str) -> bool {
    !has && crate::kvm::wants_device(&profile::parse(line).command)
}

impl Runner for Box<dyn Runner + '_> {
    fn name(&self) -> &str {
        (**self).name()
    }

    fn run(&self, step: usize, command: &str) -> Result<Outcome, Gone> {
        (**self).run(step, command)
    }

    fn why(&self, gone: &Gone) -> Option<String> {
        (**self).why(gone)
    }

    fn takes(&self, line: &str) -> bool {
        (**self).takes(line)
    }
}

/// What the splitter reports while it runs. `step` counts from 0.
pub enum Event<'a> {
    /// A runner took the step.
    Chosen { step: usize, runner: &'a str },
    Done { step: usize, runner: &'a str, outcome: Outcome },
    Lost { step: usize, runner: &'a str, what: String },
    Why { runner: &'a str, why: String },
}

struct Work {
    waiting: VecDeque<usize>,
    running: usize,
    /// The runners that are gone, by their place in the list.
    gone: HashSet<usize>,
}

fn lock(work: &Mutex<Work>) -> MutexGuard<'_, Work> {
    work.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs every step on one of the runners, `each` at a time on every runner. The result is
/// in the order of the steps; a step that no runner was left for has failed.
pub fn spread<R: Runner>(
    runners: &[R],
    each: usize,
    steps: &[String],
    mut hear: impl FnMut(&Event),
) -> Vec<Outcome> {
    let work = Mutex::new(Work {
        waiting: (0..steps.len()).collect(),
        running: 0,
        gone: HashSet::new(),
    });
    let changed = Condvar::new();
    let mut outcomes: Vec<Option<Outcome>> = vec![None; steps.len()];
    thread::scope(|scope| {
        let (tell, events) = mpsc::channel();
        for (place, runner) in runners.iter().enumerate() {
            for _ in 0..each.max(1) {
                let tell = tell.clone();
                let (work, changed) = (&work, &changed);
                scope.spawn(move || serve((place, runner), steps, work, changed, &tell));
            }
        }
        drop(tell);
        for event in events {
            if let Event::Done { step, outcome, .. } = &event {
                outcomes[*step] = Some(outcome.clone());
            }
            hear(&event);
        }
    });
    outcomes
        .into_iter()
        .enumerate()
        .map(|(step, outcome)| {
            outcome.unwrap_or_else(|| Outcome {
                job: None,
                passed: false,
                millis: 0,
                ending: untaken(runners, &steps[step]),
            })
        })
        .collect()
}

/// The ending of a step that ran nowhere: every runner is gone, or every runner leaves the program of a `@linux` step off
/// its list, or no runner has the device that a guest needs.
fn untaken<R: Runner>(runners: &[R], line: &str) -> String {
    let command = profile::parse(line).command;
    if runners.iter().any(|runner| runner.takes(line)) {
        return "no node left".to_string();
    }
    let mut notes = Vec::new();
    if crate::kvm::wants_device(&command) {
        notes.push(KVM_NOTE.to_string());
    }
    if let Some(program) = native_linux::program_of(&command) {
        notes.push(native_linux::split_note(&program));
    }
    if notes.is_empty() { "no node left".to_string() } else { notes.join("; ") }
}

/// What a split says about a step that starts a guest when no runner has `/dev/kvm`.
static KVM_NOTE: &str = "no runner has /dev/kvm: the step starts a guest, and only a node with kvm = true takes it (azci kvm test shows what a node answers)";

/// One slot of a runner: takes steps until none is left or the runner is gone.
fn serve<'a, R: Runner>(
    (place, runner): (usize, &'a R),
    steps: &[String],
    work: &Mutex<Work>,
    changed: &Condvar,
    tell: &mpsc::Sender<Event<'a>>,
) {
    loop {
        let step = {
            let mut now = lock(work);
            // a step that runs elsewhere may still come back
            while !now.gone.contains(&place) && now.running > 0 && !now.waiting.iter().any(|step| runner.takes(&steps[*step])) {
                now = changed.wait(now).unwrap_or_else(PoisonError::into_inner);
            }
            if now.gone.contains(&place) {
                return;
            }
            let Some(at) = now.waiting.iter().position(|step| runner.takes(&steps[*step])) else {
                return;
            };
            let Some(step) = now.waiting.remove(at) else {
                return;
            };
            now.running += 1;
            step
        };
        let _ = tell.send(Event::Chosen { step, runner: runner.name() });
        let result = runner.run(step, &steps[step]);
        let mut now = lock(work);
        now.running -= 1;
        let gone = match result {
            Ok(outcome) => {
                let _ = tell.send(Event::Done { step, runner: runner.name(), outcome });
                drop(now);
                changed.notify_all();
                continue;
            }
            Err(gone) => gone,
        };
        now.waiting.push_front(step);
        let first = now.gone.insert(place);
        let _ = tell.send(Event::Lost {
            step,
            runner: runner.name(),
            what: gone.what.clone(),
        });
        drop(now);
        changed.notify_all();
        if first {
            if let Some(why) = runner.why(&gone) {
                let _ = tell.send(Event::Why { runner: runner.name(), why });
            }
        }
        return;
    }
}

/// A step that could not be run.
fn failed(why: String) -> Outcome {
    Outcome { job: None, passed: false, millis: 0, ending: why }
}

/// A node, reached over ssh.
pub struct OverSsh<'a> {
    /// Of this machine, where the files of the tools are.
    pub store: &'a Store,
    pub node: Node,
    /// Packages and engine of every step.
    pub like: &'a Spec,
    /// The secrets of a job on this node, packed.
    pub secrets: Zeroizing<Vec<u8>>,
    pub checkout: &'a Path,
    /// The files of the checkout.
    pub known: &'a Known,
    /// What the steps write comes here.
    pub results: &'a Path,
    /// The node as it was before its first step.
    pub before: OnceLock<Option<Health>>,
    /// The digests of the tool files that the node has, once it said so or was given them: the base of a job is the same for
    /// every step, so the node is not asked for it again.
    pub has: Mutex<Vec<String>>,
    /// The programs on the list of the node, as its `__facts` say.
    pub native_linux: BTreeSet<String>,
    /// The node has `/dev/kvm`, as its `__facts` say.
    pub kvm: bool,
    /// Where the numbers of the steps go.
    pub watch: Option<Watch<'a>>,
}

impl Runner for OverSsh<'_> {
    fn name(&self) -> &str {
        &self.node.name
    }

    fn takes(&self, line: &str) -> bool {
        !unlisted(&self.native_linux, line) && !lacks_device(self.kvm, line)
    }

    fn run(&self, index: usize, line: &str) -> Result<Outcome, Gone> {
        self.before.get_or_init(|| node::health(&self.node));
        let step = profile::parse(line);
        let spec = Spec {
            command: step.command.clone(),
            outputs: true,
            ..self.like.clone()
        };
        let files = match profile::files(&step, self.known.files(), self.checkout) {
            Ok(files) => files,
            // the step asks for what is not there: that is no fault of the node
            Err(why) => return Ok(failed(why)),
        };
        let name = self.node.name.as_str();
        let with_tools = !spec.tools.is_empty();
        if let (Some(watch), true) = (&self.watch, with_tools) {
            watch.event(name, index, Kind::ToolStart);
        }
        let not_known: Vec<_> = {
            let has = self.has.lock().unwrap_or_else(PoisonError::into_inner);
            spec.tools.iter().filter(|used| !has.contains(&used.digest)).cloned().collect()
        };
        let given = tool_use::give_heard(&self.node, self.store, &not_known, &mut |hit, millis| {
            if let Some(watch) = &self.watch {
                watch.cache(name, index, hit, millis);
            }
        });
        if given.is_ok() {
            let mut has = self.has.lock().unwrap_or_else(PoisonError::into_inner);
            has.extend(not_known.iter().map(|used| used.digest.clone()));
        }
        if let (Some(watch), true) = (&self.watch, with_tools) {
            watch.event(name, index, Kind::ToolEnd);
        }
        let job = given
            .and_then(|()| node::send(&self.node, &spec, &self.secrets, Worker::of(self.store)?, self.known, &files))
            .map_err(|what| Gone { what, job: None })?;
        if let Some(watch) = &self.watch {
            watch.bind(name, &job, index);
        }
        let gone = |what| Gone { what, job: Some(job.clone()) };
        let waited = node::wait_for(&self.node, &job);
        if let Some(watch) = &self.watch {
            watch.ended(name, &job);
        }
        let outcome = waited.map_err(gone)?;
        // the node answers, but the process that ran the step is dead
        if outcome.ending == Status::Lost.name() {
            return Err(Gone {
                what: "the step stopped reporting".to_string(),
                job: Some(job),
            });
        }
        Worker::of(self.store).and_then(|worker| node::fetch_outputs(&self.node, &job, worker, self.results, &step.back)).map_err(|what| Gone {
            what,
            job: Some(job.clone()),
        })?;
        Ok(outcome)
    }

    fn why(&self, gone: &Gone) -> Option<String> {
        let before = self.before.get().and_then(Option::as_ref);
        let reason = lost::find_out(&self.node, before, gone.job.as_deref());
        Some(reason.words().to_string())
    }
}

/// This machine: a step is a job here.
pub struct Here<'a> {
    pub store: &'a Store,
    pub like: &'a Spec,
    pub secrets: Zeroizing<Vec<u8>>,
    pub checkout: &'a Path,
    pub results: &'a Path,
    /// The programs on the list of this machine.
    pub native_linux: BTreeSet<String>,
    /// This machine has `/dev/kvm`: its probe says it is usable.
    pub kvm: bool,
    /// Where the numbers of the steps go.
    pub watch: Option<Watch<'a>>,
}

impl Runner for Here<'_> {
    fn name(&self) -> &str {
        "this machine"
    }

    fn takes(&self, line: &str) -> bool {
        !unlisted(&self.native_linux, line) && !lacks_device(self.kvm, line)
    }

    fn run(&self, index: usize, line: &str) -> Result<Outcome, Gone> {
        let step = profile::parse(line);
        let spec = Spec {
            command: step.command,
            outputs: true,
            ..self.like.clone()
        };
        // this machine does not drop out: what goes wrong fails the step
        let started = runner::start_in(self.store, &spec, &self.secrets, crate::rights::Origin::Here, Some(self.checkout), |work| {
            runner::copy_checkout(Worker::of(self.store)?, self.checkout, work)
        });
        let job = match started {
            Ok(job) => job,
            Err(why) => return Ok(failed(why)),
        };
        if let Some(watch) = &self.watch {
            watch.bind(LOCAL, &job.code.to_string(), index);
        }
        let state = runner::wait(&job);
        if let Some(watch) = &self.watch {
            watch.ended(LOCAL, &job.code.to_string());
        }
        if let Err(why) = Worker::of(self.store).and_then(|worker| runner::copy_outputs(worker, &job, self.results, &step.back)) {
            return Ok(failed(why));
        }
        Ok(Outcome {
            job: Some(job.code),
            passed: state.status == Status::Passed,
            millis: state.duration_ms(),
            ending: crate::ending(&state),
        })
    }
}

#[cfg(test)]
#[path = "mesh_test.rs"]
mod tests;
