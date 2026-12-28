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
    process::Command,
    thread,
    time::{Duration, Instant},
};

use crate::{
    job::Store,
    mac_box::{self, Sender, Wanted, Yes},
    mac_profile::Net,
    native_linux, native_policy, native_setup,
    own_end::BoxEnd,
    own_limits::Limits,
    split::Outcome,
};

/// The one runner type there is.
const MACOS: &str = "macos";
/// The flag by which the person lets the jobs of one repository run without a user of their own. It names what they can do then.
pub const MAY_READ: &str = "--may-read-my-passwords";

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

/// The entry for the `node` of the folder node22 of the store: that folder is verified when it holds the pinned archive and filled from
/// nodejs.org otherwise (the person at the node asked for it with `allow linux node`), and the program has to answer `--version` with the
/// floor or above. The `node` of the path of the node stays refused.
fn own_node(store: &Store, place: &native_linux::Place) -> Result<native_linux::Entry, String> {
    use crate::nodejs;
    let pin = nodejs::pin_here(crate::runtime::MANIFEST)?;
    if nodejs::verified_program(&store.root, &pin).is_err() {
        crate::say(&format!("Node {} is fetched from nodejs.org into the folder {} of this store", pin.version, nodejs::FOLDER));
        nodejs::install(&store.root, &pin, &nodejs::Host::here(), &nodejs::fetch_archive)?;
    }
    let entry = native_linux::resolve_own_node(&store.root, &pin, place.me)?;
    let answer = nodejs::answer_of(&entry.path).ok_or_else(|| format!("{}: the program fails to answer --version", entry.path.display()))?;
    match nodejs::judge(&answer, pin.floor) {
        nodejs::Seen::Ready(version) => crate::say(&format!("the node of the folder {} is {version}", nodejs::FOLDER)),
        nodejs::Seen::Old(version) | nodejs::Seen::Unclear(version) => {
            return Err(format!("{}: the program says {version}, and the floor is {}", entry.path.display(), pin.floor));
        }
    }
    if let Some(found) = nodejs::system_answer() {
        crate::say(&format!("the node of the path of this node ({found}) stays refused: a step starts the node of the folder {} only", nodejs::FOLDER));
    }
    Ok(entry)
}

/// `azci native [list | allow macos [--busy-load X] [--free-memory N] | forbid macos | allow linux PROGRAM | forbid linux PROGRAM | setup --print [--user NAME]]`
pub fn command(store: &Store, args: &[String]) -> Result<(), String> {
    const USAGE: &str = "usage: azci native (`azci native --help` lists the forms)";
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        [] | ["list"] => {
            let (list, why) = native_linux::read(&store.root);
            crate::say(&native_linux::list_text(&list, why.as_deref()));
        }
        ["allow", "linux", name] => {
            if !cfg!(target_os = "linux") {
                return Err("this is not a Linux machine".to_string());
            }
            let place = native_linux::Place::of(store);
            if place.me == 0 {
                return Err("a native step does not start as root: run azci as a user of its own on this node".to_string());
            }
            let entry = if *name == native_linux::OWN_NODE {
                own_node(store, &place)?
            } else {
                native_linux::resolve(name, &place.folders, place.me)?
            };
            let (mut list, why) = native_linux::read(&store.root);
            if let Some(why) = why {
                return Err(format!("the list of this node is refused: {why}"));
            }
            let said = format!(
                "{} is {} ({} bytes). A step `{} {} WORDS` of a job runs it here as this user, with the words as its argv.",
                entry.name,
                entry.path.display(),
                entry.size,
                native_linux::MARK,
                entry.name
            );
            list.linux.retain(|known| known.name != entry.name);
            list.linux.push(entry);
            native_linux::write(&store.root, &list)?;
            crate::say(&said);
        }
        ["setup", rest @ ..] => native_setup::command(store, rest)?,
        ["forbid", "linux", name] => {
            let (mut list, why) = native_linux::read(&store.root);
            if let Some(why) = why {
                return Err(format!("the list of this node is refused: {why}"));
            }
            list.linux.retain(|known| known.name != *name);
            native_linux::write(&store.root, &list)?;
            crate::say(&format!("{name} is off the list of this node"));
        }
        ["allow", MACOS, MAY_READ, repo] => {
            // an agent does not say yes for the person
            if crate::agent::strict_caller().is_agent() {
                return Err(format!("{MAY_READ} is a yes of the person at this Mac: type it in a terminal"));
            }
            let (mut list, why) = native_linux::read(&store.root);
            if let Some(why) = why {
                return Err(format!("the list of this node is refused: {why}"));
            }
            let repo = native_linux::repo_name(repo).ok_or("a repository is named OWNER/NAME")?;
            list.may_read.insert(repo.clone());
            native_linux::write(&store.root, &list)?;
            crate::say(&format!("@macos steps of {repo} run without a user of their own: they can read passwords in the environment of your other programs"));
            if list.macos.is_none() {
                crate::say("this machine runs no @macos steps yet: azci native allow macos");
            }
        }
        ["forbid", MACOS, MAY_READ, repo] => {
            let (mut list, why) = native_linux::read(&store.root);
            if let Some(why) = why {
                return Err(format!("the list of this node is refused: {why}"));
            }
            let repo = native_linux::repo_name(repo).ok_or("a repository is named OWNER/NAME")?;
            list.may_read.remove(&repo);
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
                "this machine now runs @macos steps of your repositories. Such a step is a program that a job \
                 built. It runs in a sandbox, with a folder of its own and without a network.",
            );
            lines_of_lane(&list).iter().for_each(|line| crate::say(line));
        }
        ["forbid", MACOS] => {
            let (mut list, _) = native_linux::read(&store.root);
            list.macos = None;
            list.may_read.clear();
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

fn ask(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Whether the machine can take a step now. What cannot be measured does not hold it up.
fn has_room(allowed: Allowed) -> bool {
    let cpus = thread::available_parallelism().map_or(1, usize::from) as f64;
    let load = crate::system::load_average();
    let free = ask("memory_pressure", &["-Q"]).and_then(|t| parse_free_memory(&t));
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
    // WASM cannot set the bit that lets a file run
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&program).map_err(|e| crate::fsio::io_error(&program, &e))?.permissions().mode() & 0o7777;
        mac_box::set_bits(&program, mode | 0o100)?;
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
    let wanted = Wanted {
        store: &store.root,
        files: &folder,
        program: below,
        args: &args,
        net: Net::Closed,
        limits: Limits::here(Limits::small())?,
        sender: Sender::Own(said_for(&native_linux::read(&store.root).0, repo)),
        log,
        stop: &|| false,
    };
    let ran = mac_box::run(&wanted, say);
    ran.told.iter().for_each(|line| say(line));
    Ok(Outcome { job: None, passed: ran.end == BoxEnd::Passed, millis: began.elapsed().as_millis() as u64, ending: ending(&ran.end) })
}

/// Whether the person let the jobs of this repository run without a user of their own.
fn said_for(list: &native_linux::List, repo: Option<&str>) -> Yes {
    match repo.and_then(native_linux::repo_name) {
        Some(repo) if list.may_read.contains(&repo) => Yes::Said,
        Some(_) | None => Yes::NotSaid,
    }
}

/// How the step ended, for the list of the steps.
fn ending(end: &BoxEnd) -> String {
    match end {
        BoxEnd::Passed => "passed".to_string(),
        BoxEnd::Code(code) => format!("failed (exit {code})"),
        BoxEnd::Signal(_) | BoxEnd::Limit(_) | BoxEnd::Cancelled | BoxEnd::NotStarted(_) | BoxEnd::NoAnswer(_) => format!("failed: {}", end.stopped().unwrap_or_default()),
    }
}

/// What `azci native list` says of the Mac lane below the line that it is on: the locks that a job does not have here.
pub fn lines_of_lane(list: &native_linux::List) -> Vec<String> {
    match mac_box::gaps_here() {
        Ok(gaps) => {
            let mut lines: Vec<String> = gaps.iter().map(|gap| format!("  weaker than on Linux: {gap}")).collect();
            if gaps.iter().any(|gap| matches!(gap, mac_box::Gap::NoUser(_))) {
                let said = if list.may_read.is_empty() { "none".to_string() } else { list.may_read.iter().cloned().collect::<Vec<_>>().join(", ") };
                lines.push(format!("  so it runs only the steps of these repositories, which may read your passwords: {said}"));
            }
            lines
        }
        Err(why) => vec![format!("  runs none: {why}")],
    }
}

#[cfg(test)]
#[path = "native_test.rs"]
mod tests;
