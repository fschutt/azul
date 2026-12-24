//! Native steps: a step of a split that names a runner type, `@macos <program> [args]`,
//! runs on this machine and not in WASM. It runs a program that the earlier steps (or the
//! checkout) put into the job's folder.
//!
//! Off by default: this machine runs such a step only after its user typed `azci native
//! allow macos` here. It waits until the machine has CPU and memory to spare.
//!
//! The steps of a Linux node (`@linux PROGRAM ...`) run programs of the system: `native_linux.rs`.
//! A system program runs natively only when the person at the node put it, or the repository of its job, on that node's own list, or in the built-in kvm self-test
//! with its fixed argv.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use crate::{
    azci_approve::{Added, Yes},
    job::Store,
    native_linux, native_setup,
    split::Outcome,
};

/// The one runner type there is.
const MACOS: &str = "macos";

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

/// Asks on the terminal of this process. Only `y` and `yes` are a yes: an empty answer opens nothing.
fn yes_on_terminal(text: &str) -> bool {
    use std::io::{BufRead, Write};
    eprint!("{text}");
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer).is_ok() && is_yes(&answer)
}

fn is_yes(answer: &str) -> bool {
    matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

/// The question before a repository goes on the list. Without a terminal nobody can answer it: a script says `--yes`.
fn allow_repo(repo: &str, terminal: bool, confirm: &mut dyn FnMut(&str) -> bool) -> Result<(), String> {
    let sentence = format!("Who can push to {repo} can run any program on this machine as this user.");
    if !terminal {
        return Err(format!("{sentence}\nNothing was changed: confirm in a terminal, or add --yes"));
    }
    if confirm(&format!("{sentence} Allow it? [y/N] ")) {
        Ok(())
    } else {
        Err("nothing was changed".to_string())
    }
}

/// `azci native [list | allow macos [--busy-load X] [--free-memory N] | forbid macos | allow linux PROGRAM | forbid linux PROGRAM | allow repo OWNER/NAME [--yes] | forbid repo OWNER/NAME | setup --print [--user NAME]]`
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
        [verb @ ("allow" | "forbid"), "repo", name, rest @ ..] if rest.is_empty() || (*verb == "allow" && *rest == ["--yes"]) => {
            let repo = native_linux::valid_repo(name)?;
            // in a checkout of it, what its azci.json opens is approved with it
            let checkout = crate::runner::checkout_root().ok().filter(|root| *verb == "allow" && crate::azci_approve::name_of(root).is_ok_and(|name| name == format!("github.com/{repo}")));
            if *verb == "allow" && rest.is_empty() {
                allow_repo(&repo, std::io::IsTerminal::is_terminal(&std::io::stdin()), &mut yes_on_terminal)?;
            }
            let (mut list, why) = native_linux::read(&store.root);
            if let Some(why) = why {
                return Err(format!("the list of this node is refused: {why}"));
            }
            list.repos.retain(|known| *known != repo);
            if *verb == "allow" {
                list.repos.push(repo.clone());
            }
            if let Some(root) = checkout {
                let mut ask = crate::secrets::ask_on_the_terminal;
                let yes = if rest.is_empty() { Yes::Asked(&mut ask) } else { Yes::Said };
                match crate::azci_approve::add(store, &root, yes) {
                    Added::Approved => {}
                    Added::Refused => return Err("nothing was changed".to_string()),
                    Added::Waits(why) => crate::say(&format!("not approved: {why}")),
                }
            }
            native_linux::write(&store.root, &list)?;
            crate::say(&if *verb == "allow" {
                format!("the jobs of {repo} run on this machine itself with --native")
            } else {
                format!("{repo} is off the list of this node")
            });
        }
        ["forbid", "linux", name] => {
            let (mut list, why) = native_linux::read(&store.root);
            if let Some(why) = why {
                return Err(format!("the list of this node is refused: {why}"));
            }
            list.linux.retain(|known| known.name != *name);
            native_linux::write(&store.root, &list)?;
            crate::say(&format!("{name} is off the list of this node"));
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
                "this machine now runs @macos steps. Such a step is a program that a job \
                 built: it can do whatever you can do here.",
            );
        }
        ["forbid", MACOS] => {
            let (mut list, _) = native_linux::read(&store.root);
            list.macos = None;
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

/// Runs a native step in the job's `folder`, its output going to `log`. `waiting` is
/// called once if the step has to wait for the machine.
pub fn run(
    store: &Store,
    step: &str,
    folder: &Path,
    log: &Path,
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
    if !cfg!(target_os = "macos") {
        return Err("this is not a Mac".to_string());
    }
    let mut words = command.split_whitespace();
    let name = words.next().ok_or("a native step names a program")?;
    let program = program_in(folder, name)?;
    // WASM cannot set the bit that lets a file run
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(&program).map_err(|e| crate::fsio::io_error(&program, &e))?.permissions();
        permissions.set_mode(permissions.mode() | 0o100);
        fs::set_permissions(&program, permissions).map_err(|e| crate::fsio::io_error(&program, &e))?;
    }
    if !has_room(allowed) {
        waiting();
        while !has_room(allowed) {
            thread::sleep(Duration::from_secs(5));
        }
    }
    let output = fs::File::create(log).map_err(|e| crate::fsio::io_error(log, &e))?;
    let errors = output.try_clone().map_err(|e| crate::fsio::io_error(log, &e))?;
    let scratch = folder.join(".azci-native");
    fs::create_dir_all(&scratch).map_err(|e| crate::fsio::io_error(&scratch, &e))?;
    let began = Instant::now();
    // nothing of this user's environment goes along
    let mut command = Command::new(&program);
    command
        .args(words)
        .current_dir(folder)
        .env_clear()
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .env("HOME", &scratch)
        .env("TMPDIR", &scratch)
        .stdin(Stdio::null())
        .stdout(output)
        .stderr(errors);
    crate::private::like_the_user(&mut command);
    let status = command.status().map_err(|e| format!("{name}: {e}"))?;
    Ok(Outcome {
        job: None,
        passed: status.success(),
        millis: began.elapsed().as_millis() as u64,
        ending: match status.code() {
            Some(0) => "passed".to_string(),
            Some(code) => format!("failed (exit {code})"),
            None => "killed".to_string(),
        },
    })
}

#[cfg(test)]
#[path = "native_test.rs"]
mod tests;
