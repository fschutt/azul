//! A job of a workflow run on another machine of the network, seen from the machine that starts the run. Each one is a job of this
//! machine too (`remote.rs`): it has a code, `azci logs CODE -f` shows its log while it runs, `azci cancel` stops it. The process
//! `azci __remote CODE` sends the files and brings the answer; this module makes the job folder and judges what came back.
//!
//! What the job folder holds besides the files of `remote.rs`:
//!
//! ```text
//! parts    where the files that go to the other machine are: the checkout of the run and the artifacts of the jobs before this one
//! fault    `turned-away <why>` or `lost <why>`: the end of the job there says nothing about the job
//! ```
//!
//! A run keeps one copy of its checkout (`<run>/src`), so every machine gets the same files, whatever is edited meanwhile.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use serde_json::{json, Value};

use crate::{
    azci_approve::Sent,
    ci_ask::{self, Answer, Ask, Ended, Need},
    ci_cache,
    ci_ref::{self, RunRef},
    ci_run::{art_of, not_cancelled, outcome_of, read_log, slug, Done, Entry, Fault, Final, Launcher, NotHere, Running},
    ci_secrets,
    end::{Basis, HadBegun, Judged, Silent},
    fsio::io_error,
    file_worker::Worker,
    job::{Job, Spec, State, Status, Store},
    known_files::Known,
    plan::{self, NodeReport},
    remote::{self, Record},
    retention,
    rights::{Judge, Takes},
    runner,
    tool_use::{self, Used},
    workflow::{Arch, Os},
};

/// A machine that has not answered for this long takes no new job.
const FRESH: Duration = Duration::from_secs(20);
/// How often the process that follows a job is started again when it was killed.
const MOST_REVIVALS: u32 = 3;
/// A job has to look lost for this long: after this machine slept, the process that follows it needs a moment to say that it is there.
const LOOKS_LOST: Duration = Duration::from_secs(5);
/// The most artifacts of one need, as `ci_ask` reads them.
const MOST_ARTIFACTS: usize = 256;

// ---------------------------------------------------------------------------------------------------------------
// the other machines

/// What a machine said of itself last.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub seen: Option<Instant>,
    /// Why the last question had no answer.
    pub silent: String,
    /// The version of the workflow jobs it takes; 0 for an azci that takes none.
    pub protocol: u64,
    /// [`ci_cache::engine_mark`] there.
    pub engine: String,
    pub slots: usize,
    /// Why it takes no job now; empty when it does.
    pub closed: String,
    /// What its settings take from this machine.
    pub takes: Takes,
    /// The load of its processor, 1.0 for one busy program on each core.
    pub load: f64,
    /// The jobs that run there for others, those of workflows and commands together.
    pub busy: usize,
    /// What it is, for the scheduler. `None` until it has answered.
    pub report: Option<NodeReport>,
}

/// A machine of the network. The thread that asks it (`mesh/net/ci_net.rs`) writes the facts, the run reads them.
#[derive(Clone, Debug)]
pub struct Member {
    pub name: String,
    pub facts: Arc<Mutex<Facts>>,
}

impl Member {
    pub fn new(name: &str) -> Member {
        Member { name: name.to_string(), facts: Arc::new(Mutex::new(Facts { silent: "it has not answered yet".to_string(), ..Facts::default() })) }
    }

    pub fn now(&self) -> Facts {
        self.facts.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn set(&self, facts: Facts) {
        *self.facts.lock().unwrap_or_else(PoisonError::into_inner) = facts;
    }

    /// The machine did not answer: what it said before stays, with its age.
    pub fn silent(&self, why: String) {
        self.facts.lock().unwrap_or_else(PoisonError::into_inner).silent = why;
    }

    /// Whether the machine can take jobs of this azci at all. A machine that never answered may.
    pub fn fits(&self) -> Result<(), NotHere> {
        if matches!(self.name.as_str(), "here" | "local" | crate::nodes::ANY) {
            return Err(NotHere::Name);
        }
        let facts = self.now();
        if facts.seen.is_none() {
            return Ok(());
        }
        if facts.protocol != ci_ask::PROTOCOL {
            return Err(NotHere::OtherAzci);
        }
        facts.takes.any()?;
        let mine = ci_cache::engine_mark();
        if facts.engine != mine {
            return Err(NotHere::OtherEngine { theirs: facts.engine, mine });
        }
        Ok(())
    }

    /// The machine as the scheduler sees it: what it is, what it has to do, and why it takes no job when it takes none. `None` for one that has not
    /// answered.
    pub fn report(&self) -> Option<NodeReport> {
        let facts = self.now();
        let mut report = facts.report.clone()?;
        report.name.clone_from(&self.name);
        report.jobs_at_once = u32::try_from(facts.slots.max(1)).ok();
        report.press(facts.load, facts.busy, facts.slots);
        report.takes = facts.takes;
        if let Err(why) = self.fits().map_err(|why| why.to_string()).and_then(|()| self.open()) {
            report.state = plan::State::Refuses(why);
        }
        Some(report)
    }

    /// Whether it takes a job now.
    pub fn open(&self) -> Result<(), String> {
        let facts = self.now();
        match facts.seen {
            Some(seen) if seen.elapsed() < FRESH => {}
            _ => return Err(format!("it does not answer ({})", facts.silent)),
        }
        if facts.closed.is_empty() { Ok(()) } else { Err(facts.closed) }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// what is sent

/// The checkout of a run, as every machine gets it. It is copied when the first job goes away.
pub struct Snapshot {
    pub root: PathBuf,
    known: Known,
    worker: Worker,
    /// The files git knows in it.
    pub names: BTreeSet<String>,
    pub dir: PathBuf,
    /// The checkout is a copy of this run already (`--ref`).
    pub is_copy: bool,
    ready: RefCell<Option<Result<(), String>>>,
}

impl Snapshot {
    pub fn new(worker: Worker, root: &Path, dir: &Path, is_copy: bool) -> Result<Snapshot, String> {
        let known = Known::of(root)?.without(ci_ask::GIVEN);
        let names = known.files().iter().cloned().collect();
        Ok(Snapshot { root: root.to_path_buf(), known, worker, names, dir: dir.to_path_buf(), is_copy, ready: RefCell::new(None) })
    }

    fn src(&self) -> PathBuf {
        if self.is_copy { self.root.clone() } else { self.dir.join("src") }
    }

    fn index(&self) -> PathBuf {
        self.dir.join("src.index")
    }

    /// Copies the checkout and writes the list of its files with their digests, once.
    fn prepare(&self) -> Result<(), String> {
        let mut ready = self.ready.borrow_mut();
        if let Some(done) = ready.as_ref() {
            return done.clone();
        }
        let done = (|| {
            let names: Vec<String> = self.names.iter().cloned().collect();
            if !self.is_copy {
                fs::create_dir_all(self.src()).map_err(|e| io_error(&self.src(), &e))?;
                self.worker.copy_in(&self.known, &self.src())?;
            }
            index(self.worker, &self.src(), &names, &self.index())
        })();
        *ready = Some(done.clone());
        done
    }

    /// The run is over: the copy goes.
    pub fn forget(&self) {
        if !self.is_copy {
            let _ = fs::remove_dir_all(self.dir.join("src"));
        }
        let _ = fs::remove_file(self.index());
    }
}

/// Writes the list of the files of the checkout with their digests.
fn index(worker: Worker, src: &Path, names: &[String], to: &Path) -> Result<(), String> {
    #[cfg(feature = "mesh")]
    return crate::mesh::net::ci_net::write_index(worker, src, names, to);
    #[cfg(not(feature = "mesh"))]
    {
        // drop: only a build with the mesh sends files
        let _ = (worker, src, names, to);
        Err("this build of azci has no mesh".to_string())
    }
}

/// Where the files of a job are on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parts {
    pub src: PathBuf,
    pub index: PathBuf,
    /// The folder of the artifacts of each job before this one, in the order of the question.
    pub given: Vec<PathBuf>,
}

impl Parts {
    fn write(&self, job: &Job) -> Result<(), String> {
        let text = json!({"src": self.src, "index": self.index, "given": self.given}).to_string();
        crate::fsio::write_whole(&job.dir.join("parts"), text)
    }

    /// The parts of a workflow job that goes to another machine; `None` for every other job.
    pub fn of(job: &Job) -> Option<Parts> {
        let value: Value = serde_json::from_str(&fs::read_to_string(job.dir.join("parts")).ok()?).ok()?;
        let path = |v: &Value| v.as_str().map(PathBuf::from);
        Some(Parts { src: path(&value["src"])?, index: path(&value["index"])?, given: value["given"].as_array()?.iter().filter_map(path).collect() })
    }
}

/// Whether the job is a workflow job that another machine runs for this one.
pub fn is_one(job: &Job) -> bool {
    job.dir.join("parts").is_file()
}

/// Notes that the end of the job there says nothing about the job: before the state is written, so that whoever sees the state sees
/// this too.
pub fn note_fault(job: &Job, fault: &Fault) {
    if !is_one(job) {
        return;
    }
    let text = match fault {
        Fault::TurnedAway(why) => format!("turned-away {why}"),
        Fault::Lost(why) => format!("{} {why}", Status::Lost.name()),
        Fault::StoppedAnswering(silent) => {
            format!("stopped-answering {} {} {}\n{}", silent.last_ms.map_or("-".to_string(), |ms| ms.to_string()), silent.began.word(), silent.machine, silent.why)
        }
    };
    let _ = crate::fsio::write_whole(&job.dir.join("fault"), text);
}

/// Takes the note away: the machine answered.
#[cfg(feature = "mesh")]
pub fn forget_fault(job: &Job) {
    // drop: a note that stays keeps the job from being started again
    let _ = fs::remove_file(job.dir.join("fault"));
}

pub(crate) fn fault_of(job: &Job) -> Option<Fault> {
    let text = fs::read_to_string(job.dir.join("fault")).ok()?;
    let (kind, rest) = text.split_once(' ').unwrap_or((text.as_str(), ""));
    let why = || crate::textfmt::one_line(rest, 400);
    Some(match kind {
        "turned-away" => Fault::TurnedAway(why()),
        kind if kind == Status::Lost.name() => Fault::Lost(why()),
        "stopped-answering" => Fault::StoppedAnswering(silent_of(job, rest)),
        // the word of another version too: what is not known is not started again
        _ => Fault::StoppedAnswering(Silent { machine: machine_of(job), last_ms: None, began: HadBegun::NotKnown, why: why() }),
    })
}

/// The words behind `stopped-answering`: when, whether the job had begun, which machine, and on the next line why.
fn silent_of(job: &Job, rest: &str) -> Silent {
    let (first, why) = rest.split_once('\n').unwrap_or((rest, ""));
    let mut words = first.splitn(3, ' ');
    let (last, began, machine) = (words.next(), words.next(), words.next());
    Silent {
        machine: machine.filter(|name| !name.trim().is_empty()).map_or_else(|| machine_of(job), |name| crate::textfmt::one_line(name, 100)),
        last_ms: last.and_then(|ms| ms.parse().ok()),
        began: began.map_or(HadBegun::NotKnown, HadBegun::of_word),
        why: crate::textfmt::one_line(why, 400),
    }
}

fn machine_of(job: &Job) -> String {
    remote::node_of(job).unwrap_or_else(|| "the other machine".to_string())
}

// ---------------------------------------------------------------------------------------------------------------
// the launcher

/// The way to one other machine.
pub struct Away {
    pub store: Store,
    pub member: Member,
    /// The code and the folder of the run.
    pub run: String,
    pub dir: PathBuf,
    pub snapshot: Rc<Snapshot>,
    pub no_cache: bool,
    pub bust: Vec<String>,
    pub variables: Vec<(String, String)>,
    /// How often each job was sent: a second try is another question.
    pub attempts: Rc<RefCell<BTreeMap<String, u32>>>,
    /// The files of the tools that a list of names stands for: they go with the job, so that the other machine runs it from the same ones.
    pub tools: Rc<RefCell<BTreeMap<Vec<String>, Vec<Used>>>>,
    pub secrets: ci_secrets::Held,
    pub judge: Rc<Judge>,
    /// What this machine says of the repository, for each job by its name in the run: a job goes with its own lines of azci.json.
    pub sent: Rc<BTreeMap<String, Sent>>,
}

/// `GITHUB_SHA`, `GITHUB_REF` and the others of this checkout, for the machines that have no history of it.
/// `at` is the ref of the run. When it is not known nothing says it: a job that asks for it does not run on a guess.
pub fn variables_of(root: &Path, event: Option<&str>, at: Option<&RunRef>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    if let Some(event) = event {
        out.push(("GITHUB_EVENT_NAME".to_string(), event.to_string()));
    }
    let mut found = Vec::new();
    crate::github::add(&mut found, root);
    let own = |name: &str| ["GITHUB_ENV", "GITHUB_OUTPUT", "GITHUB_EVENT_NAME"].contains(&name) || ci_ref::VARIABLES.contains(&name);
    out.extend(found.into_iter().filter(|(name, _)| name.starts_with("GITHUB_") && !own(name)));
    out.extend(at.iter().flat_map(|at| at.variables()).map(|(name, value)| (name.to_string(), value)));
    out.retain(|(_, value)| !value.contains(char::is_control));
    out
}

impl Away {
    fn files_of(&self, names: &[String]) -> Result<Vec<Used>, String> {
        if let Some(known) = self.tools.borrow().get(names) {
            return Ok(known.clone());
        }
        let found = tool_use::fetch_for_job(&self.store, names, &mut crate::secrets::Wanted::default())?;
        self.tools.borrow_mut().insert(names.to_vec(), found.clone());
        Ok(found)
    }

    fn file_of(&self, entry: &Entry) -> String {
        ci_cache::workflow_name(&entry.file, &self.snapshot.root)
    }

    fn question(&self, entry: &Entry, needed: &[String], attempt: u32) -> Result<(Ask, Parts), String> {
        let (mut needs, mut given) = (Vec::new(), Vec::new());
        for need in needed {
            // a job that was unchanged has a link to the folder of the run that made its files
            let Ok(dir) = art_of(&self.dir, need).canonicalize() else { continue };
            let artifacts = ci_ask::artifacts_in(&dir);
            if artifacts.len() > MOST_ARTIFACTS {
                return Err(format!("the job {need} has {} artifacts; the most is {MOST_ARTIFACTS}", artifacts.len()));
            }
            needs.push(Need { id: need.clone(), artifacts });
            given.push(dir);
        }
        let ask = Ask {
            run: self.run.clone(),
            attempt,
            file: self.file_of(entry),
            key: entry.key.clone(),
            id: entry.cell.clone(),
            no_cache: self.no_cache,
            bust: self.bust.clone(),
            variables: self.variables.clone(),
            needs,
            secrets: self.secrets.names_for(entry),
            sent: self.sent.get(&entry.id).cloned().ok_or_else(|| format!("the run has no lines of azci.json for the job {}", entry.id))?,
        };
        Ok((ask, Parts { src: self.snapshot.src(), index: self.snapshot.index(), given }))
    }
}

impl Launcher for Away {
    fn takes(&self, entry: &Entry) -> Result<(), NotHere> {
        self.member.fits()?;
        if let Some(why) = &entry.stays {
            return Err(NotHere::Stays(why.clone()));
        }
        self.member.now().takes.takes(&self.judge.kinds(&entry.file, &entry.key, &self.snapshot.root)?)?;
        self.secrets.serves(entry)?;
        let file = self.file_of(entry);
        if !self.snapshot.names.contains(&file) {
            return Err(NotHere::NotTracked(file));
        }
        Ok(())
    }

    fn open(&mut self) -> Result<(), String> {
        self.member.open()
    }

    fn report(&self) -> NodeReport {
        let facts = self.member.now();
        let mut report = facts.report.unwrap_or_else(|| NodeReport::new(&self.member.name, Os::Unknown, Arch::Unknown, 1));
        report.press(facts.load, 0, 1);
        report
    }

    fn start(&mut self, entry: &Entry, needed: &[String]) -> Result<Box<dyn Running>, String> {
        not_cancelled(&self.dir)?;
        crate::disk_guard::admit(&self.store)?;
        self.snapshot.prepare()?;
        let attempt = {
            let mut attempts = self.attempts.borrow_mut();
            let count = attempts.entry(entry.id.clone()).or_insert(0);
            *count += 1;
            *count
        };
        let (ask, parts) = self.question(entry, needed, attempt)?;
        crate::ci_run::note_place(&self.dir, &entry.id, &self.member.name)?;
        let command = ask.to_command();
        // what is sent is what the other machine will read
        Ask::parse(&command)?;
        let tools = self.files_of(&entry.tools)?;
        let job = self.store.create(&Spec { command: command.clone(), outputs: true, tools, ..Spec::default() }).map_err(|e| format!("new job: {e}"))?;
        let record = Record { node: self.member.name.clone(), ..Record::default() };
        let secrets = self.secrets.pack_for(entry);
        parts
            .write(&job)
            .and_then(|()| remote::write(&job, &record).map_err(|e| e.to_string()))
            .and_then(|()| crate::fsio::write_whole(&self.dir.join(format!("{}.code", slug(&entry.id))), job.code.to_string()))
            .map_err(|why| runner::failed(&job, why))?;
        remote::launch(&self.store, &job, &secrets)?;
        let hold = Some(retention::Hold::on(&job));
        Ok(Box::new(AwayRun { _hold: hold, store: self.store.clone(), job, ask: ci_ask::digest_of(&command), art: art_of(&self.dir, &entry.id), dir: self.dir.clone(), id: entry.id.clone(), fault: None, revivals: 0, silent_since: None }))
    }
}

/// A job on another machine.
pub struct AwayRun {
    pub store: Store,
    pub job: Job,
    /// The digest of the question.
    pub ask: String,
    /// Where the artifacts go.
    pub art: PathBuf,
    /// The folder of the run and the id of the job in it.
    pub dir: PathBuf,
    pub id: String,
    pub fault: Option<Fault>,
    pub revivals: u32,
    pub silent_since: Option<Instant>,
    /// No sweep takes the answer before it is judged.
    pub _hold: Option<retention::Hold>,
}

impl AwayRun {
    fn blank(&self, state: &State) -> Done {
        Done { seconds: state.duration_ms() / 1000, job: Some(self.job.code), ..Done::without_running(Final::Lost("it has no result".to_string())) }
    }

    /// The end of a job whose answer counts, with the artifacts where the jobs after it look.
    fn settle(&self, state: &State, answer: &Answer) -> Done {
        let mut done = self.blank(state);
        let said = read_log(&self.job.log_path());
        let Judged { mut end, without, basis } = match &answer.end {
            Ended::Code(code) => outcome_of(Some(*code), &if answer.report.is_null() { String::new() } else { answer.report.to_string() }, &said.last),
            Ended::Halted(halt) => Judged { end: halt.end(), without: Vec::new(), basis: Basis::default() },
        };
        let from = self.job.work().join(ci_ask::ART);
        if !answer.artifacts.is_empty() {
            let moved = (|| -> std::io::Result<()> {
                if fs::symlink_metadata(&self.art).is_ok() {
                    fs::remove_dir_all(&self.art)?;
                }
                if let Some(parent) = self.art.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::rename(&from, &self.art)
            })();
            match moved {
                Ok(()) => done.art = Some(self.art.clone()),
                Err(e) => end = Final::Failed(format!("the artifacts of the job were not kept: {}", io_error(&self.art, &e))),
            }
        }
        let log = self.job.log_bytes();
        if log != answer.log_bytes {
            done.note = format!("(the log has {log} of {} bytes)", answer.log_bytes);
        }
        done.cache = ci_cache::cache_note(&said.about_caches, &answer.report);
        let _ = self.job.remove_work("its files are in the folder of the run");
        crate::ci_outputs::keep_log(&self.dir, &self.id, None, Some(&self.job), true);
        // `azci wait CODE` reads the state of the job alone
        if matches!(state.status, Status::Passed | Status::Partly) && !end.starts_the_next() {
            let _ = self.job.write_state(&State { status: Status::Failed, exit: Some(1), ..state.clone() });
        }
        (done.end, done.without, done.basis) = (end, without, basis);
        done
    }

    fn lost(&mut self, state: &State, why: String) -> Option<Done> {
        self.fault = Some(Fault::Lost(format!("{why} (job {})", self.job.code)));
        // a follower that still talks to the machine stops the job there, and without one the machine stops it after its lease
        let _ = self.job.request_cancel();
        // nor does a job without a usable result read as passed for `azci wait CODE`
        if matches!(state.status, Status::Passed | Status::Partly) {
            let _ = self.job.write_state(&State { status: Status::Lost, exit: None, ..state.clone() });
        }
        crate::ci_outputs::keep_log(&self.dir, &self.id, None, Some(&self.job), true);
        Some(self.blank(state))
    }
}

impl Running for AwayRun {
    fn poll(&mut self) -> Option<Done> {
        let state = self.job.state();
        if !state.status.is_final() {
            self.silent_since = None;
            return None;
        }
        if let Some(fault) = fault_of(&self.job) {
            return match fault {
                Fault::Lost(why) => self.lost(&state, why),
                // its follower goes on asking: what the machine says later stands in the record as late
                silent @ Fault::StoppedAnswering(_) => {
                    self.fault = Some(silent);
                    crate::ci_outputs::keep_log(&self.dir, &self.id, None, Some(&self.job), true);
                    Some(self.blank(&state))
                }
                turned @ Fault::TurnedAway(_) => {
                    self.fault = Some(turned);
                    // it never was a job over there: its folder would only fill the list of the failed jobs
                    let _ = fs::remove_dir_all(&self.job.dir);
                    Some(Done { job: None, ..self.blank(&state) })
                }
            };
        }
        match state.status {
            // the state is only read as lost (nobody wrote it): wait a moment
            Status::Lost if !remote::ended(&self.job) && self.silent_since.get_or_insert_with(Instant::now).elapsed() < LOOKS_LOST => None,
            // the process that follows the job was killed: the job itself goes on over there
            Status::Lost if self.revivals < MOST_REVIVALS && remote::needs_follower(&self.job) => {
                self.revivals += 1;
                self.silent_since = None;
                remote::revive(&self.store, &self.job);
                None
            }
            Status::Passed | Status::Partly | Status::Failed => match ci_ask::judge(&self.ask, state.status.name(), state.exit, &self.job.work()) {
                Ok(answer) => Some(self.settle(&state, &answer)),
                Err(why) => self.lost(&state, why),
            },
            Status::Cancelled if self.job.cancel_requested() => {
                let mut done = self.blank(&state);
                done.end = Final::Cancelled;
                Some(done)
            }
            Status::Cancelled => self.lost(&state, "the machine stopped the job".to_string()),
            Status::Lost | Status::Preparing | Status::Running => self.lost(&state, "the job stopped reporting".to_string()),
        }
    }

    fn fault(&self) -> Option<Fault> {
        self.fault.clone()
    }
}

#[cfg(all(test, unix))]
#[path = "ci_remote_test.rs"]
mod tests;
