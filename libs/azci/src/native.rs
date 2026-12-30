//! Native steps: a step of a split that names a runner type, `@macos <program> [args]`,
//! runs on this machine and not in WASM. It runs a program that the earlier steps (or the
//! checkout) put into the job's folder.
//!
//! It runs in a box (`mac_box.rs`), and only for the repositories of the owner of this Mac.
//!
//! Off by default: this machine runs such a step only after its user typed `azci native
//! allow macos` here. It waits until the machine has CPU and memory to spare.
//!
//! The steps of a Linux node (`@linux PROGRAM ...`) run programs of the system: `native_linux.rs`.
//! A system program runs natively only when the person at the node put it on that node's own list, or approved the native line of the repository of its job, or in the built-in kvm self-test
//! with its fixed argv.

use std::{
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use crate::{
    job::Store,
    door_guest::Keeper,
    mac_box::{self, Making, Sender, Stand, Trying, Watching, Yes},
    mac_files, mac_job,
    mac_profile::Net,
    mac_room,
    native_linux, native_policy, native_setup,
    own_end::{BoxEnd, Limit},
    own_lane,
    own_limits::Limits,
    split::Outcome,
};

/// How long the door of a step stands at the most.
const STEP_LIMIT: Duration = Duration::from_secs(6 * 3600);
/// The one runner type there is.
const MACOS: &str = "macos";
/// The flag by which the person lets the jobs of one repository run without a user of their own. It names what they can do then.
pub const RUN_AS_ME: &str = "--run-as-me";
/// The flag that names the repository whose jobs may start a program.
const REPO: &str = "--repo";
const WITH: &str = "--with";

/// A step waits while the load per CPU is above this ...
const BUSY_LOAD: f64 = 0.8;
/// ... or less than this percentage of memory is free.
const FREE_MEMORY: u64 = 15;

/// `@macos <command>`: the runner type and the command. A step without `@` runs in WASM.
pub fn parse_step(step: &str) -> Option<(&str, &str)> {
    let rest = step.strip_prefix('@')?;
    Some(match rest.split_once(char::is_whitespace) {
        Some((kind, command)) => (kind, command.trim()),
        None => (rest, ""),
    })
}

/// What this machine's user allowed, kept in `<root>/native-allow`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Allowed {
    pub busy_load: f64,
    pub free_memory: u64,
}

impl Allowed {
    pub fn to_text(self) -> String {
        format!(
            "{MACOS}\nbusy-load={}\nfree-memory={}\n",
            self.busy_load, self.free_memory
        )
    }

    /// `None`: the file does not allow anything.
    pub fn parse(text: &str) -> Option<Allowed> {
        let mut lines = text.lines();
        if lines.next()? != MACOS {
            return None;
        }
        let value = |key: &str| crate::fsio::field(text, key);
        Some(Allowed {
            busy_load: value("busy-load")
                .and_then(|v| v.parse().ok())
                .unwrap_or(BUSY_LOAD),
            free_memory: value("free-memory")
                .and_then(|v| v.parse().ok())
                .unwrap_or(FREE_MEMORY),
        })
    }
}

fn allowed(store: &Store) -> Option<Allowed> {
    native_linux::read(&store.root).0.macos
}

/// The entry for the `node` of the folder node24 of the store: that folder is verified when it holds the pinned archive and filled from
/// nodejs.org otherwise (the person at the node asked for it with `allow linux node`), and the program has to answer `--version` with a
/// version of that major version. The `node` of the path of the node stays refused.
fn own_node(store: &Store, repo: &str, place: &native_linux::Place) -> Result<native_linux::Entry, String> {
    use crate::nodejs;
    let pin = nodejs::pins_here(crate::runtime::MANIFEST)?.into_iter().next().ok_or("no archive of Node is pinned")?;
    if nodejs::verified_program(&store.root, &pin).is_err() {
        crate::say(&format!("Node {} is fetched from nodejs.org into the folder {} of this store", pin.version, pin.name()));
        nodejs::install(&store.root, &pin, &nodejs::Host::here(), &nodejs::fetch_archive)?;
    }
    let entry = native_linux::resolve_own_node(&store.root, repo, &pin, place.me)?;
    let answer = nodejs::answer_of(&entry.path).ok_or_else(|| format!("{}: the program fails to answer --version", entry.path.display()))?;
    match nodejs::judge(&answer, pin.major) {
        nodejs::Seen::Ready(version) => crate::say(&format!("the node of the folder {} is {version}", pin.name())),
        nodejs::Seen::Other(version) | nodejs::Seen::Unclear(version) => {
            return Err(format!("{}: the program says {version}, and it is Node {}", entry.path.display(), pin.version));
        }
    }
    if let Some(found) = nodejs::system_answer() {
        crate::say(&format!("the node of the path of this node ({found}) stays refused: a step starts the node of the folder {} only", pin.name()));
    }
    Ok(entry)
}

/// What a program gets beside the files of its job: the words behind each `--with`, for example `--with kvm --with memory=8192`.
fn beside_of(words: &[&str]) -> Result<Vec<native_linux::Beside>, String> {
    let mut beside = Vec::new();
    for pair in words.chunks(2) {
        let &[WITH, word] = pair else { return Err(format!("{WITH} WORD hands the program something: {WITH} kvm, {WITH} host=static.crates.io, {WITH} memory=8192")) };
        let one = native_linux::Beside::parse(word)?;
        if !beside.contains(&one) {
            beside.push(one);
        }
    }
    Ok(beside)
}

/// `azci native [list | allow macos [--busy-load X] [--free-memory N] | forbid macos | allow linux PROGRAM --repo OWNER/NAME [--with WORD]... | forbid linux PROGRAM [--repo OWNER/NAME] | setup --print [--user NAME]]`
pub fn command(store: &Store, args: &[String]) -> Result<(), String> {
    const USAGE: &str = "usage: azci native (`azci native --help` lists the forms)";
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        [] | ["list"] => {
            let (list, why) = native_linux::read(&store.root);
            crate::say(&native_linux::list_text(&list, why.as_deref()));
        }
        ["allow", "linux", name] => return Err(format!("say for which repository: {}", native_linux::allow_line(name))),
        ["allow", "linux", name, REPO, repo, with @ ..] => {
            let beside = beside_of(with)?;
            if !cfg!(target_os = "linux") {
                return Err("this is not a Linux machine".to_string());
            }
            let place = native_linux::Place::of(store);
            if place.me == 0 {
                return Err("a native step does not start as root: run azci as a user of its own on this node".to_string());
            }
            let mut entry = if *name == native_linux::OWN_NODE {
                own_node(store, repo, &place)?
            } else {
                native_linux::resolve(name, repo, &place.folders, place.me)?
            };
            entry.beside = beside;
            let (mut list, why) = native_linux::read(&store.root);
            if let Some(why) = why {
                return Err(format!("the list of this node is refused: {why}"));
            }
            let said = format!(
                "{} is {} ({} bytes). A step `{} {} WORDS` of a job of {} runs it here in a box of its own, with the words as its argv. {}",
                entry.name,
                entry.path.display(),
                entry.size,
                native_linux::MARK,
                entry.name,
                entry.repo,
                native_linux::handed(&entry.beside)
            );
            list.allow(entry);
            native_linux::write(&store.root, &list)?;
            crate::say(&said);
        }
        ["setup", rest @ ..] => native_setup::command(store, rest)?,
        ["forbid", "linux", name, of @ ..] => {
            let of = match of {
                [] => native_linux::Of::EachRepo,
                [REPO, repo] => native_linux::Of::Repo(repo),
                _ => return Err(USAGE.to_string()),
            };
            let (mut list, why) = native_linux::read(&store.root);
            if let Some(why) = why {
                return Err(format!("the list of this node is refused: {why}"));
            }
            if let native_linux::Of::Repo(repo) = of {
                native_linux::repo_name(repo).ok_or("a repository is named OWNER/NAME")?;
            }
            list.forbid(name, of);
            native_linux::write(&store.root, &list)?;
            crate::say(&match of {
                native_linux::Of::EachRepo => format!("{name} is off the list of this node"),
                native_linux::Of::Repo(repo) => format!("{name} is off the list of this node for {repo}"),
            });
        }
        ["allow", MACOS, RUN_AS_ME, repo] => {
            // an agent does not say yes for the person
            if crate::agent::strict_caller().is_agent() {
                return Err(format!("{RUN_AS_ME} is a yes of the person at this Mac: type it in a terminal"));
            }
            let (mut list, why) = native_linux::read(&store.root);
            if let Some(why) = why {
                return Err(format!("the list of this node is refused: {why}"));
            }
            let repo = native_linux::repo_name(repo).ok_or("a repository is named OWNER/NAME")?;
            list.run_as_me.insert(repo.clone());
            native_linux::write(&store.root, &list)?;
            crate::say(&format!("the jobs of {repo} run as you on this Mac. Only the macOS sandbox keeps them from your files. {}", mac_box::GOES_ON));
            if list.macos.is_none() {
                crate::say("this machine runs no @macos steps yet: azci native allow macos");
            }
        }
        ["forbid", MACOS, RUN_AS_ME, repo] => {
            let (mut list, why) = native_linux::read(&store.root);
            if let Some(why) = why {
                return Err(format!("the list of this node is refused: {why}"));
            }
            let repo = native_linux::repo_name(repo).ok_or("a repository is named OWNER/NAME")?;
            list.run_as_me.remove(&repo);
            native_linux::write(&store.root, &list)?;
            crate::say(&format!("@macos steps of {repo} run only with a user of their own"));
        }
        ["allow", MACOS, rest @ ..] => {
            if !cfg!(target_os = "macos") {
                return Err("this is not a Mac".to_string());
            }
            let mut allowed = Allowed { busy_load: BUSY_LOAD, free_memory: FREE_MEMORY };
            let mut rest = rest.iter();
            while let Some(flag) = rest.next() {
                let value = rest.next().ok_or(USAGE)?;
                match *flag {
                    "--busy-load" => allowed.busy_load = value.parse().map_err(|_| USAGE)?,
                    "--free-memory" => allowed.free_memory = value.parse().map_err(|_| USAGE)?,
                    _ => return Err(USAGE.to_string()),
                }
            }
            let (mut list, _) = native_linux::read(&store.root);
            list.macos = Some(allowed);
            native_linux::write(&store.root, &list)?;
            crate::say(
                "this machine now runs @macos steps and Mac jobs of your repositories. Each \
                 of them runs in a sandbox, with a folder of its own, and reaches the hosts that azci.json names.",
            );
            lines_of_lane(&list).iter().for_each(|line| crate::say(line));
        }
        ["forbid", MACOS] => {
            let (mut list, _) = native_linux::read(&store.root);
            list.macos = None;
            list.run_as_me.clear();
            native_linux::write(&store.root, &list)?;
            crate::say("this machine runs no @macos steps");
        }
        _ => return Err(USAGE.to_string()),
    }
    Ok(())
}

/// The percentage in the last line of `memory_pressure -Q`:
/// `System-wide memory free percentage: 63%`.
pub fn parse_free_memory(text: &str) -> Option<u64> {
    let (_, after) = text.rsplit_once("free percentage:")?;
    after.trim().trim_end_matches('%').trim().parse().ok()
}

/// Whether the machine can take a step now. What cannot be measured does not hold it up.
fn has_room(allowed: Allowed) -> bool {
    let cpus = thread::available_parallelism().map_or(1, usize::from) as f64;
    let load = crate::system::load_average();
    let free = mac_box::said("/usr/bin/memory_pressure", &["-Q"]).ok().and_then(|t| parse_free_memory(&t));
    load.is_none_or(|load| load / cpus <= allowed.busy_load)
        && free.is_none_or(|free| free >= allowed.free_memory)
}

/// The program of a step: a file inside `folder`, also after following links.
pub fn program_in(folder: &Path, name: &str) -> Result<PathBuf, String> {
    let folder = folder.canonicalize().map_err(|e| crate::fsio::io_error(folder, &e))?;
    let program = folder
        .join(name)
        .canonicalize()
        .map_err(|_| format!("there is no file {name:?} in the job's folder"))?;
    if !program.starts_with(&folder) || !program.is_file() {
        return Err(format!(
            "{name:?} is not a file in the job's folder: a native step runs only those"
        ));
    }
    Ok(program)
}

/// Runs a native step in the job's `folder` in the box of `mac_box.rs`, its output going to `log`. `repo` is the repository of the checkout that the step
/// comes from. `waiting` is called once if the step has to wait for the machine.
pub fn run(
    store: &Store,
    step: &str,
    repo: Option<&str>,
    folder: &Path,
    log: &Path,
    say: &mut dyn FnMut(&str),
    waiting: impl FnOnce(),
) -> Result<Outcome, String> {
    let (kind, command) = parse_step(step).ok_or("not a native step")?;
    if kind != MACOS {
        return Err(format!("there is no runner type {kind:?}, only {MACOS}"));
    }
    let Some(allowed) = allowed(store) else {
        return Err(
            "no machine here runs @macos steps: on a Mac, `azci native allow macos`".to_string(),
        );
    };
    // what cannot run here is said before anything is waited for
    mac_box::gaps_here().map_err(|why| why.to_string())?;
    // the lane asks itself whose code it is, whoever called it
    native_policy::check_here(&store.root, repo)?;
    let mut words = command.split_whitespace();
    let name = words.next().ok_or("a native step names a program")?;
    let program = program_in(folder, name)?;
    crate::processor::Machine::here().check(&program).map_err(|why| why.with_member(store))?;
    // WASM cannot set the bit that lets a file run
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&program).map_err(|e| crate::fsio::io_error(&program, &e))?.permissions().mode() & 0o7777;
        mac_files::set_bits(&program, mode | 0o100)?;
    }
    if !has_room(allowed) {
        waiting();
        while !has_room(allowed) {
            thread::sleep(Duration::from_secs(5));
        }
    }
    let folder = folder.canonicalize().map_err(|e| crate::fsio::io_error(folder, &e))?;
    let below = program.strip_prefix(&folder).map_err(|_| format!("{name:?} is not in the job's folder"))?;
    let args: Vec<&str> = words.collect();
    let began = Instant::now();
    let done = |end: &BoxEnd| Outcome { job: None, passed: *end == BoxEnd::Passed, millis: began.elapsed().as_millis() as u64, ending: ending(end) };
    // the same door as that of a job on Linux, with the hosts that azci.json names and the person has approved. A checkout without that has no network
    let here = std::env::current_dir().map_err(|e| e.to_string())?;
    let opened = match own_lane::admitted(&store.root, &here) {
        Ok(let_in) => {
            let rules = crate::azci_approve::load_of(&store.root, &let_in.top, &let_in.common, None, &crate::azci_approve::recorded)?.rules;
            Some((Keeper::for_words(store, &let_in, ("a step on a Mac", command), STEP_LIMIT.as_secs(), &crate::azci_approve::recorded)?, own_lane::in_its_box(&let_in.repo, &rules)?))
        }
        Err(why) => {
            say(&format!("this step has no network: {why}"));
            None
        }
    };
    let (keeper, line) = opened.map_or((None, Limits::small()), |(keeper, line)| (Some(keeper), line));
    keeper.iter().flat_map(|keeper| &keeper.notes).for_each(|note| say(note));
    let net = match keeper.as_ref().and_then(Keeper::address) {
        Some(door) => Net::Door(mac_job::port_of(&door).map_err(|why| why.to_string())?),
        None => Net::Closed,
    };
    let job = format!("{} @macos {name}", repo.unwrap_or("no repository"));
    let limits = Limits::here(line)?;
    let making = Making {
        store: &store.root,
        files: &folder,
        objects: &[],
        net,
        limits,
        need: mac_room::need(&store.root, &job, None),
        sender: Sender::Own(said_for(&native_linux::read(&store.root).0, repo)),
        trying: Trying::No,
        stop: &|| false,
    };
    let stand = match Stand::up(&making, say) {
        Ok(stand) => stand,
        Err(why) => return Ok(done(&why.into())),
    };
    let pass = match &keeper {
        Some(keeper) => keeper.let_native_in(&stand.seen(), &stand.seen(), 1, name)?,
        None => None,
    };
    let variables = pass.as_ref().map_or_else(|| Ok(azlin_run_program::variables::Variables::none()), |(variables, _)| mac_job::in_the_box(variables, &[], &stand.seen(), &stand.home()))?;
    let output = crate::private::create(log).map_err(|e| crate::fsio::io_error(log, &e))?;
    let errors = output.try_clone().map_err(|e| crate::fsio::io_error(log, &e))?;
    let program = stand.files().join(below).display().to_string();
    let words: Vec<&str> = std::iter::once(program.as_str()).chain(args).collect();
    let mut started = stand.command(&words, &variables)?;
    started.stdout(output).stderr(errors);
    let mut told = Vec::new();
    let mut watching = Watching { time: (Duration::from_secs(limits.minutes * 60), Limit::JobTime { minutes: limits.minutes }), log, stop: &|| false, started: &mut |_| {} };
    let end = stand.run(started, &mut watching, &mut told);
    if let (Some(keeper), Some((_, pass))) = (&keeper, &pass) {
        told.extend(keeper.end(pass).refused.iter().map(|line| format!("closed: {line}")));
    }
    mac_room::note(&store.root, &job, stand.grew())?;
    told.extend(stand.down());
    told.iter().for_each(|line| say(line));
    Ok(done(&end))
}

/// Whether the person let the jobs of this repository run without a user of their own.
pub fn said_for(list: &native_linux::List, repo: Option<&str>) -> Yes {
    match repo.and_then(native_linux::repo_name) {
        Some(repo) if list.run_as_me.contains(&repo) => Yes::Said,
        Some(_) | None => Yes::NotSaid,
    }
}

/// How the step ended, for the list of the steps.
fn ending(end: &BoxEnd) -> String {
    match end {
        BoxEnd::Passed => "passed".to_string(),
        BoxEnd::Code(code) => format!("failed (exit {code})"),
        BoxEnd::Signal(_) | BoxEnd::Limit(_) | BoxEnd::Cancelled | BoxEnd::TakenBack(_) | BoxEnd::NotStarted(_) | BoxEnd::NoAnswer(_) => format!("failed: {}", end.stopped().unwrap_or_default()),
    }
}

/// What `azci native list` says of the Mac lane below the line that it is on: the locks that a job does not have here.
pub fn lines_of_lane(list: &native_linux::List) -> Vec<String> {
    match mac_box::gaps_here() {
        Ok(gaps) => {
            let mut lines: Vec<String> = gaps.iter().map(|gap| format!("  less than on Linux: {gap}")).collect();
            if gaps.iter().any(|gap| matches!(gap, mac_box::Gap::NoUser(_))) {
                let said = if list.run_as_me.is_empty() { "none".to_string() } else { list.run_as_me.iter().cloned().collect::<Vec<_>>().join(", ") };
                lines.push(format!("  so it runs only the jobs of these repositories, as you: {said}"));
            }
            lines
        }
        Err(why) => vec![format!("  runs none: {why}")],
    }
}

#[cfg(test)]
#[path = "native_test.rs"]
mod tests;
