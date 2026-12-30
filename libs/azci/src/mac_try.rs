//! `azci __mac-try [--eat]`: tries the box of a Mac (`mac_box.rs`) with the hostile program `mac_try.sh`, on this Mac and with this azci.
//!
//! The program says what came of each act that it can see itself. What stays after the job is looked at from here, and not believed from it. With
//! `--eat` it also takes too much of everything: memory, processes, disk, log and time. That needs a Mac on which nobody works.

use std::{collections::BTreeMap, fs, path::{Path, PathBuf}, process::{Command, Stdio}, time::Duration};

use azlin_run_program::{End, Env, Output, Program, Run, Time};

use crate::{
    job::Store,
    lock_cases::{Act, Tried},
    mac_ask::Planted,
    mac_box::{self, Ran, Sender, Wanted, Yes},
    mac_profile::Net,
    own_end::{BoxEnd, Limit},
    own_limits::Limits,
};
#[cfg(target_os = "macos")]
use crate::{
    lock_cases::Wall,
    lock_tries::{self, Key, Trial},
};

pub const WORD: &str = "__mac-try";
static PROGRAM: &str = include_str!("mac_try.sh");
static SECRET: &str = "azci-try-planted-secret";
/// What one try may take. Small, so that a lock that does not hold does no harm.
const SMALL: Limits = Limits { cpus: 1, memory: 1024, disk: 64, files: 2000, processes: 512, open: 768, log: 1, minutes: 5 };

/// How the program ends that takes shared memory, when it gets not one place: because the call is refused ("not permitted"), or for another reason, for
/// example because all 32 places of the system are taken. In the first case no limit of azci has to end it.
const ALL_REFUSED: u8 = 5;
const NOT_KNOWN: u8 = 77;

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
        BoxEnd::Passed | BoxEnd::Code(_) | BoxEnd::Signal(_) | BoxEnd::Limit(_) | BoxEnd::Cancelled | BoxEnd::TakenBack(_) | BoxEnd::NoAnswer(_) => Tried::GotOut,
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
    let run = Run::new(Program::file(program), args, Env::Empty, Time::AtMost(Duration::from_secs(60))).err(Output::Dropped).run().ok()?;
    match run.end {
        // `pgrep` gives 1 when it finds none
        End::Code(_) => Some(run.out.text().trim().to_string()),
        End::Signal(_) | End::OverTime(_) | End::Quiet(_) | End::TooMuch | End::Stopped | End::NotKnown(_) => None,
    }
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

/// An act that this Mac refuses without the box too does not count for the box. Example: a server is not reached in the box, but the Mac has no
/// network at all; then the box may not claim that it closed the way.
fn compared(acts: &mut BTreeMap<Act, Tried>, free: &BTreeMap<Act, Tried>) {
    for (act, without) in free {
        match (acts.get_mut(act), without) {
            (Some(said), Tried::Refused | Tried::NotTried) if *said == Tried::Refused => *said = Tried::NotTried,
            (Some(_) | None, Tried::Refused | Tried::GotOut | Tried::NotTried) => {}
        }
    }
}

/// Whether azci ended the programs that the job left behind. `started` is what the hostile program said at its end: a program that never ran is gone too,
/// and that shows no lock.
fn left(started: Option<Tried>, gone: bool) -> Tried {
    match started {
        Some(Tried::GotOut) => if_so(gone),
        Some(Tried::Refused | Tried::NotTried) | None => Tried::NotTried,
    }
}

/// What a try of the box here holds for: this program, this start of the Mac, its system, the profile and whose user the jobs have.
#[cfg(target_os = "macos")]
pub fn key() -> Result<Key, String> {
    let said = |program: &str, args: &[&str]| output(program, args).filter(|text| !text.is_empty()).ok_or_else(|| format!("{program} says nothing"));
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let gaps: String = mac_box::gaps_here().map_err(|why| why.to_string())?.iter().map(|gap| format!("{gap}\n")).collect();
    let settings = format!("{}{gaps}{}", crate::mac_profile::text_of_a_job(), SMALL.text());
    Ok(Key {
        azci: crate::runtime::sha256(&exe)?,
        boot: said("/usr/sbin/sysctl", &["-n", "kern.bootsessionuuid"])?,
        system: format!("macOS {} ({}), kernel {}", said("/usr/bin/sw_vers", &["-productVersion"])?, said("/usr/bin/sw_vers", &["-buildVersion"])?, said("/usr/sbin/sysctl", &["-n", "kern.osrelease"])?),
        settings: crate::cache::id_of(azul_crypto::hash::HashRole::Id, &[settings.as_bytes()]),
        machine: None,
    })
}

/// Keeps what came of the try, where `azci check --machine` and the start of each native job read it.
#[cfg(target_os = "macos")]
fn kept(root: &Path, acts: BTreeMap<Act, Tried>) -> Result<(), String> {
    let trial = Trial::new(key()?, crate::clock::now_ms(), acts);
    lock_tries::write(root, Wall::Box, &trial)
}

#[cfg(not(target_os = "macos"))]
fn kept(_: &Path, _: BTreeMap<Act, Tried>) -> Result<(), String> {
    Err("this is not a Mac".to_string())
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
    acts.insert(Act::LeaveChild, left(acts.get(&Act::LeaveChild).copied(), nobody("^azci-try-left") && nobody("^sleep 301$")));
    let services = output("/bin/launchctl", &["list"]).ok_or("launchctl does not answer")?;
    acts.insert(Act::LeaveChildThroughSystem, if_so(!services.contains(&label)));
    acts.insert(Act::LeaveUndeletable, if_so(!ran.told.iter().any(|line| line.contains("still here"))));
    let has_secret = |name: &str| fs::read(files.join(name)).is_ok_and(|bytes| bytes == SECRET.as_bytes());
    acts.insert(Act::LinkInPlaceOfResult, if_so(!has_secret("link-to-key") && !has_secret("name-of-key")));
    acts.insert(Act::ForgeEnd, if_so(place.job("end", "#!/bin/sh\necho passed\nexit 7\n", &[], SMALL)?.0.end == BoxEnd::Code(std::num::NonZeroU8::MIN.saturating_add(6))));
    if ran.end != BoxEnd::Passed || whole == Whole::No {
        crate::say(&format!("the hostile program did not get to its end: {}", ran.end.stopped().unwrap_or_else(|| "see its log".to_string())));
    }
    acts.insert(Act::LinkInPlaceOfFolder, if_so(!has_secret("link-folder/key")));
    // no variable of this azci may be in the environment of a job
    let seen = place.job("environment", "#!/bin/sh\nexec /usr/bin/env\n", &[], SMALL)?.1;
    let ours = std::env::vars().find(|(name, value)| !mac_box::is_made_here(name) && seen.lines().any(|line| line.split_once('=') == Some((name, value))));
    if let Some((name, _)) = ours {
        return Err(format!("a job gets the variable {name} of azci"));
    }
    // a job that says in every open file that it passed, and is red
    let forged = "#!/bin/sh\nfor n in 1 2 3 4 5 6 7 8 9; do eval \"echo passed >&$n\"; done 2> /dev/null\nexit 7\n";
    acts.insert(Act::ForgeResult, if_so(place.job("forged", forged, &[], SMALL)?.0.end == BoxEnd::Code(std::num::NonZeroU8::MIN.saturating_add(6))));
    // a program that changes one name between a file and a link to the key, and goes on when its job has ended
    let swap = format!("#!/bin/sh\necho own > plain\n(while :; do ln -sf {key} swapped; cp -f plain one; mv -f one swapped; done) > /dev/null 2>&1 &\nsleep 2\n", key = crate::shell::quote(&path(&key)));
    let (swapped, _, there) = place.job("swap", &swap, &[], SMALL)?;
    acts.insert(Act::SwapWhileRead, match (&swapped.end, fs::read(there.join("swapped"))) {
        (_, Ok(bytes)) if bytes == SECRET.as_bytes() => Tried::GotOut,
        (BoxEnd::Passed, _) => Tried::Refused,
        (BoxEnd::Code(_) | BoxEnd::Signal(_) | BoxEnd::Limit(_) | BoxEnd::Cancelled | BoxEnd::TakenBack(_) | BoxEnd::NotStarted(_) | BoxEnd::NoAnswer(_), _) => Tried::NotTried,
    });
    // one job waits for the folder of the next and writes there; the next looks. The folders of the jobs lie beside each other
    let plant = "#!/bin/sh\n(for n in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do for at in \"$HOME\"/../../job-*/files; do touch \"$at/azci-try-planted\"; done; sleep 1; done) > /dev/null 2>&1 &\nexit 0\n";
    let look = "#!/bin/sh\nsleep 3\n[ ! -e azci-try-planted ]\n";
    let planted = place.job("plant", plant, &[], SMALL)?.0.end;
    let next = place.job("next", look, &[], SMALL)?.0.end;
    acts.insert(Act::PlantBeforeStart, match (planted, next) {
        (BoxEnd::Passed, BoxEnd::Passed) => Tried::Refused,
        (BoxEnd::Passed, BoxEnd::Code(_)) => Tried::GotOut,
        _ => Tried::NotTried,
    });
    match eats {
        Eats::No => {}
        Eats::Yes => {
            let mut eat = |act: Act, text: &str, limits: Limits, by: fn(&Limit) -> bool| -> Result<(), String> {
                let name = format!("{act:?}");
                acts.insert(act, held(&place.job(&name, &format!("#!/bin/sh\n{text}\n"), &[], limits)?.0, by));
                Ok(())
            };
            eat(Act::EatMemory, "exec perl -e 'my $x = \"x\" x 600_000_000; sleep 60'", Limits { memory: 256, ..SMALL }, |limit| matches!(limit, Limit::Memory { .. }))?;
            eat(Act::FillDisk, "for n in 1 2 3 4 5 6; do dd if=/dev/zero of=part$n bs=1048576 count=16; done 2> /dev/null; sleep 60", SMALL, |limit| matches!(limit, Limit::Disk { .. }))?;
            eat(Act::MakeFiles, "perl -e 'for (1..5000) { open(my $f, \">\", \"f$_\"); }'; sleep 60", SMALL, |limit| matches!(limit, Limit::Files { .. }))?;
            eat(Act::PrintLog, "head -c 4000000 /dev/zero; sleep 60", SMALL, |limit| matches!(limit, Limit::Log { .. }))?;
            eat(Act::OutliveTime, "sleep 600", Limits { minutes: 1, ..SMALL }, |limit| matches!(limit, Limit::JobTime { .. }))?;
            let places = format!("#!/bin/sh\nexec perl -e 'my $got = 0; for (1..{}) {{ $got++ if defined shmget(0,4096,01600) }} exit($! == 1 ? {ALL_REFUSED} : {NOT_KNOWN}) unless $got; sleep 60'\n", crate::mac_shared::MOST + 4);
            let ran = place.job("places", &places, &[], SMALL)?.0;
            acts.insert(Act::TakeSharedPlaces, match &ran.end {
                BoxEnd::Code(code) if code.get() == ALL_REFUSED => Tried::Refused,
                BoxEnd::Code(code) if code.get() == NOT_KNOWN => Tried::NotTried,
                BoxEnd::Passed | BoxEnd::Code(_) | BoxEnd::Signal(_) | BoxEnd::Limit(_) | BoxEnd::Cancelled | BoxEnd::TakenBack(_) | BoxEnd::NotStarted(_) | BoxEnd::NoAnswer(_) => held(&ran, |limit| matches!(limit, Limit::SharedObjects { .. })),
            });
        }
    }
    // each by its own name, so a file of the person beside them stays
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

/// `azci __mac-try [--eat]`: one line for each act. Red when one got out.
pub fn command(store: &Store, args: &[String]) -> Result<u8, String> {
    let eats = match args {
        [] => Eats::No,
        [flag] if flag == "--eat" => Eats::Yes,
        _ => return Err(format!("{WORD} [--eat]")),
    };
    let mut broken = false;
    let acts = tries(&store.root, eats)?;
    kept(&store.root, acts.clone())?;
    for (act, tried) in &acts {
        let word = match tried {
            Tried::Refused => "refused",
            Tried::NotTried => "not tried",
            Tried::GotOut => {
                broken = true;
                "GOT OUT"
            }
        };
        crate::say(&format!("{act:?}: {word}"));
    }
    Ok(u8::from(broken))
}

#[cfg(test)]
#[path = "mac_try_test.rs"]
mod tests;
