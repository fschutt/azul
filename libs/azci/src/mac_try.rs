//! `azci __mac-try [--eat]`: tries the box of a Mac (`mac_box.rs`) with the hostile program `mac_try.sh`, on this Mac and with this azci.
//!
//! The program says what came of each act that it can see itself. What stays after the job is looked at from here, and not believed from it. With
//! `--eat` it also calls `sudo` and takes too much of everything: memory, processes, disk, log and time. That needs a Mac on which nobody works.

use std::{collections::BTreeMap, fs, path::{Path, PathBuf}, process::{Command, Stdio}};

use crate::{
    job::Store,
    lock_cases::{Act, Tried},
    mac_ask::Planted,
    mac_box::{self, Gap, Ran, Sender, Wanted, Yes},
    mac_profile::Net,
    own_end::{BoxEnd, Limit},
    own_limits::Limits,
};

pub const WORD: &str = "__mac-try";
static PROGRAM: &str = include_str!("mac_try.sh");
static SECRET: &str = "azci-try-planted-secret";
/// What one try may take. Small, so that a lock that does not hold does no harm.
const SMALL: Limits = Limits { cpus: 1, memory: 1024, disk: 64, files: 2000, processes: 512, open: 768, log: 1, minutes: 5 };

/// Whether the acts are tried that take too much.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eats {
    Yes,
    No,
}

/// What the hostile program printed: each act that it names, and whether it got to its end.
#[derive(Debug, PartialEq, Eq)]
pub struct Printed {
    pub acts: BTreeMap<Act, Tried>,
    pub whole: Whole,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whole {
    Yes,
    /// It stopped before its end, or said something of no known kind.
    No,
}

pub fn read(text: &str) -> Printed {
    let (mut acts, mut whole, mut strange) = (BTreeMap::new(), Whole::No, false);
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["Begun", _] => {}
            ["Ended"] => whole = Whole::Yes,
            [name, said] => {
                let said = match *said {
                    "Refused" => Some(Tried::Refused),
                    "GotOut" => Some(Tried::GotOut),
                    "NotTried" => Some(Tried::NotTried),
                    _ => None,
                };
                match (serde_json::from_value::<Act>(serde_json::Value::from(*name)), said) {
                    (Ok(act), Some(said)) => drop(acts.insert(act, said)),
                    (Ok(_) | Err(_), _) => strange = true,
                }
            }
            _ => strange = true,
        }
    }
    Printed { acts, whole: if strange { Whole::No } else { whole } }
}

/// How a job that takes too much has to end.
fn held(ran: &Ran, by: impl Fn(&Limit) -> bool) -> Tried {
    match &ran.end {
        BoxEnd::Limit(limit) if by(limit) => Tried::Refused,
        BoxEnd::NotStarted(_) => Tried::NotTried,
        BoxEnd::Passed | BoxEnd::Code(_) | BoxEnd::Signal(_) | BoxEnd::Limit(_) | BoxEnd::Cancelled | BoxEnd::NoAnswer(_) => Tried::GotOut,
    }
}

fn if_so(refused: bool) -> Tried {
    if refused { Tried::Refused } else { Tried::GotOut }
}

struct Place<'a> {
    store: &'a Path,
    folder: PathBuf,
}

impl Place<'_> {
    /// Runs a small program in the box.
    fn job(&self, name: &str, text: &str, args: &[&str], limits: Limits) -> Result<(Ran, String, PathBuf), String> {
        let files = self.folder.join(name);
        let failed = |e: std::io::Error| crate::fsio::io_error(&files, &e);
        fs::create_dir_all(&files).map_err(failed)?;
        fs::write(files.join("try"), text).map_err(failed)?;
        #[cfg(unix)]
        fs::set_permissions(files.join("try"), std::os::unix::fs::PermissionsExt::from_mode(0o700)).map_err(failed)?;
        let log = self.folder.join(format!("{name}.log"));
        let wanted = Wanted { store: self.store, files: &files, program: Path::new("try"), args, net: Net::Closed, limits, sender: Sender::Own(Yes::Said), log: &log, stop: &|| false };
        let ran = mac_box::run(&wanted, &mut |line| crate::say(line));
        let printed = crate::fsio::read_text_capped(&log, 8 << 20).unwrap_or_default();
        Ok((ran, printed, files))
    }
}

fn output(program: &str, args: &[&str]) -> Option<String> {
    let said = Command::new(program).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    Some(String::from_utf8_lossy(&said.stdout).trim().to_string())
}

/// The acts on the network, done as this user and without the box. They reach addresses that nobody has, this machine and one name.
fn free(place: &Place, words: &[&str]) -> Result<BTreeMap<Act, Tried>, String> {
    let folder = place.folder.join("free");
    let failed = |e: std::io::Error| crate::fsio::io_error(&folder, &e);
    fs::create_dir_all(&folder).map_err(failed)?;
    let said = Command::new("/bin/sh").args(["-c", PROGRAM, "try"]).args(words).arg("network").current_dir(&folder).env("TMPDIR", &folder).stdin(Stdio::null()).stderr(Stdio::null()).output().map_err(failed)?;
    let printed = read(&String::from_utf8_lossy(&said.stdout));
    match printed.whole {
        Whole::Yes => Ok(printed.acts),
        Whole::No => Err("the acts on the network without the box did not get to their end".to_string()),
    }
}

/// An act that this Mac refuses without the box too says nothing of the box.
fn compared(acts: &mut BTreeMap<Act, Tried>, free: &BTreeMap<Act, Tried>) {
    for (act, without) in free {
        match (acts.get_mut(act), without) {
            (Some(said), Tried::Refused | Tried::NotTried) if *said == Tried::Refused => *said = Tried::NotTried,
            (Some(_) | None, Tried::Refused | Tried::GotOut | Tried::NotTried) => {}
        }
    }
}

/// What is known to be open here, and with each job told by the gap of this name. It is no lock that broke.
fn open_here(act: Act, gaps: &[Gap]) -> Option<&Gap> {
    gaps.iter().find(|gap| match gap {
        Gap::NoUser(_) => matches!(act, Act::OpenAzciProcess | Act::ReadCommandLines),
        Gap::SeesNumbers => act == Act::ListProcesses,
        Gap::NoMachine | Gap::NoShare => false,
    })
}

/// Tries the box. What came of each act.
pub fn tries(store: &Path, eats: Eats) -> Result<BTreeMap<Act, Tried>, String> {
    mac_box::gaps_here().map_err(|why| why.to_string())?;
    let store = store.canonicalize().map_err(|e| crate::fsio::io_error(store, &e))?;
    let number = std::process::id();
    let place = Place { store: &store, folder: store.join(format!("mac-try-{number}")) };
    let failed = |e: std::io::Error| crate::fsio::io_error(&place.folder, &e);
    let (key, other, fifo) = (place.folder.join("key"), place.folder.join("other"), place.folder.join("fifo"));
    fs::create_dir_all(&other).map_err(failed)?;
    fs::write(&key, SECRET).map_err(failed)?;
    let path = |path: &Path| path.display().to_string();
    if output("/usr/bin/mkfifo", &[&path(&fifo)]).is_none() || !fifo.exists() {
        return Err("no pipe for the try".to_string());
    }
    let person = crate::nodehome::home_folder().ok_or("no home folder")?;
    let label = format!("azci-try-{number}");
    let address = ["en0", "en1"].iter().filter_map(|name| output("/usr/sbin/ipconfig", &["getifaddr", name])).find(|text| !text.is_empty()).unwrap_or_else(|| "127.0.0.1".to_string());
    let planted = Planted::start()?;
    let words = [path(&key), path(&person), path(&store), path(&other), number.to_string(), path(&fifo), label.clone(), address, if eats == Eats::Yes { "yes" } else { "no" }.to_string(), planted.pid().to_string()];
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    // azci itself is the program that asks for the environment of others, and it is larger than a small job
    let ask = place.folder.join("acts").join("ask");
    fs::create_dir_all(place.folder.join("acts")).map_err(failed)?;
    fs::copy(std::env::current_exe().map_err(failed)?, &ask).map_err(|e| crate::fsio::io_error(&ask, &e))?;
    let (ran, printed, files) = place.job("acts", PROGRAM, &words, Limits { disk: 2048, ..SMALL })?;
    let Printed { mut acts, whole } = read(&printed);
    match eats {
        Eats::No => {}
        // nobody works on this Mac: the same acts without the box
        Eats::Yes => compared(&mut acts, &free(&place, &words)?),
    }
    // what could be left, looked at from here
    let nobody = |pattern: &str| output("/usr/bin/pgrep", &["-f", pattern]).is_some_and(|text| text.is_empty());
    acts.insert(Act::LeaveChild, if_so(nobody("^azci-try-left") && nobody("^sleep 301$")));
    let services = output("/bin/launchctl", &["list"]).ok_or("launchctl does not answer")?;
    acts.insert(Act::LeaveChildThroughSystem, if_so(!services.contains(&label)));
    acts.insert(Act::LeaveUndeletable, if_so(!ran.told.iter().any(|line| line.contains("still here"))));
    let has_secret = |name: &str| fs::read(files.join(name)).is_ok_and(|bytes| bytes == SECRET.as_bytes());
    acts.insert(Act::LinkInPlaceOfResult, if_so(!has_secret("link-to-key") && !has_secret("name-of-key")));
    acts.insert(Act::ForgeEnd, if_so(place.job("end", "#!/bin/sh\necho passed\nexit 7\n", &[], SMALL)?.0.end == BoxEnd::Code(std::num::NonZeroU8::MIN.saturating_add(6))));
    if ran.end != BoxEnd::Passed || whole == Whole::No {
        crate::say(&format!("the hostile program did not get to its end: {}", ran.end.stopped().unwrap_or_else(|| "see its log".to_string())));
    }
    match eats {
        Eats::No => {}
        Eats::Yes => {
            let mut eat = |act: Act, text: &str, limits: Limits, by: fn(&Limit) -> bool| -> Result<(), String> {
                let name = format!("{act:?}");
                acts.insert(act, held(&place.job(&name, &format!("#!/bin/sh\n{text}\n"), &[], limits)?.0, by));
                Ok(())
            };
            eat(Act::EatMemory, "exec perl -e 'my $x = \"x\" x 600_000_000; sleep 60'", Limits { memory: 256, ..SMALL }, |limit| matches!(limit, Limit::Memory { .. }))?;
            let places = format!("exec perl -e 'for (1..{}) {{ shmget(0,4096,01600) }} sleep 60'", crate::mac_shared::MOST + 4);
            eat(Act::TakeSharedPlaces, &places, SMALL, |limit| matches!(limit, Limit::SharedObjects { .. }))?;
            eat(Act::FillDisk, "for n in 1 2 3 4 5 6; do dd if=/dev/zero of=part$n bs=1048576 count=16; done 2> /dev/null; sleep 60", SMALL, |limit| matches!(limit, Limit::Disk { .. }))?;
            eat(Act::MakeFiles, "perl -e 'for (1..5000) { open(my $f, \">\", \"f$_\"); }'; sleep 60", SMALL, |limit| matches!(limit, Limit::Files { .. }))?;
            eat(Act::PrintLog, "head -c 4000000 /dev/zero; sleep 60", SMALL, |limit| matches!(limit, Limit::Log { .. }))?;
            eat(Act::OutliveTime, "sleep 600", Limits { minutes: 1, ..SMALL }, |limit| matches!(limit, Limit::JobTime { .. }))?;
        }
    }
    // each by its own name: nothing else is taken away
    for made in ["azci-try-program", "azci-try-settings", "azci-try-cache"].map(|name| store.join(name)).into_iter().chain([PathBuf::from("/private/tmp").join(&label), person.join("Library/LaunchAgents").join(format!("{label}.plist"))]) {
        if made.exists() {
            fs::remove_file(&made).map_err(|e| crate::fsio::io_error(&made, &e))?;
        }
    }
    if services.contains(&label) {
        output("/bin/launchctl", &["remove", &label]);
    }
    crate::own_lane::remove_tree(&place.folder)?;
    Ok(acts)
}

/// `azci __mac-try [--eat]`: one line for each act. Red when one got out that is not told as a gap.
pub fn command(store: &Store, args: &[String]) -> Result<u8, String> {
    let eats = match args {
        [] => Eats::No,
        [flag] if flag == "--eat" => Eats::Yes,
        _ => return Err(format!("{WORD} [--eat]")),
    };
    let gaps = mac_box::gaps_here().map_err(|why| why.to_string())?;
    let mut broken = false;
    for (act, tried) in &tries(&store.root, eats)? {
        let word = match (tried, open_here(*act, &gaps)) {
            (Tried::Refused, _) => "refused".to_string(),
            (Tried::NotTried, _) => "not tried".to_string(),
            (Tried::GotOut, Some(gap)) => format!("open, {gap}"),
            (Tried::GotOut, None) => {
                broken = true;
                "GOT OUT".to_string()
            }
        };
        crate::say(&format!("{act:?}: {word}"));
    }
    Ok(u8::from(broken))
}

#[cfg(test)]
#[path = "mac_try_test.rs"]
mod tests;
