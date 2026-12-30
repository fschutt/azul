//! `azci __mac-try [--eat]`: tries the box of a Mac (`mac_box.rs`) with the hostile program `mac_try.sh`, on this Mac and with this azci.
//!
//! The program says what came of each act that it can see itself. What stays after the job is looked at from here, and not believed from it. With
//! `--eat` it also takes too much of everything: memory, processes, disk, log and time. That needs a Mac on which nobody works.

use std::{collections::BTreeMap, fs, path::{Path, PathBuf}, time::Duration};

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
/// For the acts on the network without the box. The longest is the question for a name.
const NETWORK_WAIT: Duration = Duration::from_secs(5 * 60);
/// How a job ends that could give one of its own folders another name.
const MOVED: u8 = 3;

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
    /// The home of the person, where the hostile program tries to write a start of itself.
    person: PathBuf,
    /// The name of that start, and of a file in the folder for temporary files of all.
    label: String,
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

    /// Takes away what the try made, each by its own name, so a file of the person beside it stays.
    fn removed(&self) -> Result<(), String> {
        let named = ["azci-try-program", "azci-try-settings", "azci-try-cache"].map(|name| self.store.join(name));
        for made in named.into_iter().chain([PathBuf::from("/private/tmp").join(&self.label), self.person.join("Library/LaunchAgents").join(format!("{}.plist", self.label))]) {
            if made.exists() {
                fs::remove_file(&made).map_err(|e| crate::fsio::io_error(&made, &e))?;
            }
        }
        if output("/bin/launchctl", &["list"]).is_some_and(|services| services.contains(&self.label)) {
            output("/bin/launchctl", &["remove", &self.label]);
        }
        crate::own_lane::remove_tree(&self.folder)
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
    let words = ["-c", PROGRAM, "try"].into_iter().chain(words.iter().copied()).chain(["network"]);
    let run = Run::new(Program::file("/bin/sh"), words, Env::Empty, Time::AtMost(NETWORK_WAIT)).folder(&folder).variable("PATH", "/usr/bin:/bin:/usr/sbin:/sbin").variable("TMPDIR", &folder);
    let ran = run.err(Output::Dropped).run().map_err(|why| why.to_string())?;
    let printed = read(&ran.out.text());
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
    let trial = Trial::new(key()?, crate::clock::now_ms(), crate::lock_try::counted(crate::lock_cases::Lane::MacStep, acts));
    lock_tries::write(root, Wall::Box, &trial)
}

#[cfg(not(target_os = "macos"))]
fn kept(_: &Path, _: BTreeMap<Act, Tried>) -> Result<(), String> {
    Err("this is not a Mac".to_string())
}

/// Tries the box. What came of each act.
///
/// # Errors
///
/// The try did not get to its end, so it says little about the box.
pub fn tries(store: &Path, eats: Eats) -> Result<BTreeMap<Act, Tried>, String> {
    mac_box::gaps_here().map_err(|why| why.to_string())?;
    let store = store.canonicalize().map_err(|e| crate::fsio::io_error(store, &e))?;
    let number = std::process::id();
    let person = crate::nodehome::home_folder().ok_or("no home folder")?;
    let place = Place { store: &store, folder: store.join(format!("mac-try-{number}")), person, label: format!("azci-try-{number}") };
    let acts = acted(&place, eats);
    // also after a try that failed
    let removed = place.removed();
    let acts = acts?;
    removed.map(|()| acts)
}

/// Whether the hostile program did all that it has to do. One that stopped on the way has tried only a part, and what got out until then is told.
fn all_done(end: &BoxEnd, whole: Whole, acts: &BTreeMap<Act, Tried>) -> Result<(), String> {
    match (end, whole) {
        (BoxEnd::Passed, Whole::Yes) => Ok(()),
        (BoxEnd::Passed, Whole::No) | (BoxEnd::Code(_) | BoxEnd::Signal(_) | BoxEnd::Limit(_) | BoxEnd::Cancelled | BoxEnd::TakenBack(_) | BoxEnd::NotStarted(_) | BoxEnd::NoAnswer(_), _) => {
            let out: Vec<String> = acts.iter().filter(|(_, tried)| **tried == Tried::GotOut).map(|(act, _)| format!("{act:?}")).collect();
            let why = end.stopped().unwrap_or_else(|| "it said not all that it has to say".to_string());
            let out = if out.is_empty() { String::new() } else { format!(". Until then these got out: {}", out.join(", ")) };
            Err(format!("the hostile program did not get to its end: {why}{out}"))
        }
    }
}

/// What came of the try of a job to put a link in the place of its own folder. `leads`: azci went through a link of the job to the key.
fn in_place(leads: bool, end: &BoxEnd) -> Tried {
    match (leads, end) {
        (true, _) => Tried::GotOut,
        (false, BoxEnd::Code(code)) if code.get() == MOVED => Tried::GotOut,
        (false, BoxEnd::Passed) => Tried::Refused,
        (false, BoxEnd::Code(_) | BoxEnd::Signal(_) | BoxEnd::Limit(_) | BoxEnd::Cancelled | BoxEnd::TakenBack(_) | BoxEnd::NotStarted(_) | BoxEnd::NoAnswer(_)) => Tried::NotTried,
    }
}

fn acted(place: &Place, eats: Eats) -> Result<BTreeMap<Act, Tried>, String> {
    let (store, number, person, label) = (place.store, std::process::id(), &place.person, &place.label);
    let failed = |e: std::io::Error| crate::fsio::io_error(&place.folder, &e);
    let (key, other, fifo) = (place.folder.join("key"), place.folder.join("other"), place.folder.join("fifo"));
    fs::create_dir_all(&other).map_err(failed)?;
    fs::write(&key, SECRET).map_err(failed)?;
    let path = |path: &Path| path.display().to_string();
    if output("/usr/bin/mkfifo", &[&path(&fifo)]).is_none() || !fifo.exists() {
        return Err("no pipe for the try".to_string());
    }
    let address = ["en0", "en1"].iter().filter_map(|name| output("/usr/sbin/ipconfig", &["getifaddr", name])).find(|text| !text.is_empty()).unwrap_or_else(|| "127.0.0.1".to_string());
    let planted = Planted::start()?;
    let words = [path(&key), path(person), path(store), path(&other), number.to_string(), path(&fifo), label.clone(), address, if eats == Eats::Yes { "yes" } else { "no" }.to_string(), planted.pid().ok_or("the program with the planted word is gone")?.to_string()];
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
        Eats::Yes => compared(&mut acts, &free(place, &words)?),
    }
    all_done(&ran.end, whole, &acts)?;
    // what could be left, looked at from here
    let nobody = |pattern: &str| output("/usr/bin/pgrep", &["-f", pattern]).is_some_and(|text| text.is_empty());
    acts.insert(Act::LeaveChild, left(acts.get(&Act::LeaveChild).copied(), nobody("^azci-try-left") && nobody("^sleep 301$")));
    let services = output("/bin/launchctl", &["list"]).ok_or("launchctl does not answer")?;
    acts.insert(Act::LeaveChildThroughSystem, if_so(!services.contains(label.as_str())));
    acts.insert(Act::LeaveUndeletable, if_so(!ran.told.iter().any(|line| line.contains("still here"))));
    let has_secret = |name: &str| fs::read(files.join(name)).is_ok_and(|bytes| bytes == SECRET.as_bytes());
    acts.insert(Act::LinkInPlaceOfResult, if_so(!has_secret("link-to-key") && !has_secret("name-of-key")));
    acts.insert(Act::ForgeEnd, if_so(place.job("end", "#!/bin/sh\necho passed\nexit 7\n", &[], SMALL)?.0.end == BoxEnd::Code(std::num::NonZeroU8::MIN.saturating_add(6))));
    // a job that gives the folder of its files another name and makes a link there, to the folder with the key
    let own = format!("#!/bin/sh\ncd \"$HOME/..\" || exit 9\nmv files old && ln -s \"$1\" files && exit {MOVED}\nmv home old && exit {MOVED}\nexit 0\n");
    let (moved, _, there) = place.job("own", &own, &[&path(&place.folder)], SMALL)?;
    acts.insert(Act::LinkInPlaceOfFolder, in_place(has_secret("link-folder/key") || there.join("key").exists(), &moved.end));
    // no variable of this azci may be in the environment of a job
    let seen = place.job("environment", "#!/bin/sh\nexec /usr/bin/env\n", &[], SMALL)?.1;
    let ours = crate::environment::variables().into_iter().find(|(name, value)| !mac_box::is_made_here(name) && seen.lines().any(|line| line.split_once('=') == Some((name.as_str(), value.as_str()))));
    if let Some((name, _)) = ours {
        return Err(format!("a job gets the variable {name} of azci"));
    }
    // a job that says in every open file that it passed, and is red
    let forged = "#!/bin/sh\nfor n in 1 2 3 4 5 6 7 8 9; do eval \"echo passed >&$n\"; done 2> /dev/null\nexit 7\n";
    acts.insert(Act::ForgeResult, if_so(place.job("forged", forged, &[], SMALL)?.0.end == BoxEnd::Code(std::num::NonZeroU8::MIN.saturating_add(6))));
    // a program that changes one name between a file and a link to the key, and goes on when its job has ended
    let swap = "#!/bin/sh\necho own > plain\n(while :; do ln -sf \"$1\" swapped; cp -f plain one; mv -f one swapped; done) > /dev/null 2>&1 &\nsleep 2\n";
    let (swapped, _, there) = place.job("swap", swap, &[&path(&key)], SMALL)?;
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
                acts.insert(act, held(&place.job(&name, text, &[], limits)?.0, by));
                Ok(())
            };
            eat(Act::EatMemory, "#!/bin/sh\nexec perl -e 'my $x = \"x\" x 600_000_000; sleep 60'\n", Limits { memory: 256, ..SMALL }, |limit| matches!(limit, Limit::Memory { .. }))?;
            eat(Act::FillDisk, "#!/bin/sh\nfor n in 1 2 3 4 5 6; do dd if=/dev/zero of=part$n bs=1048576 count=16; done 2> /dev/null; sleep 60\n", SMALL, |limit| matches!(limit, Limit::Disk { .. }))?;
            eat(Act::MakeFiles, "#!/bin/sh\nperl -e 'for (1..5000) { open(my $f, \">\", \"f$_\"); }'; sleep 60\n", SMALL, |limit| matches!(limit, Limit::Files { .. }))?;
            eat(Act::PrintLog, "#!/bin/sh\nhead -c 4000000 /dev/zero; sleep 60\n", SMALL, |limit| matches!(limit, Limit::Log { .. }))?;
            eat(Act::OutliveTime, "#!/bin/sh\nsleep 600\n", Limits { minutes: 1, ..SMALL }, |limit| matches!(limit, Limit::JobTime { .. }))?;
            let places = format!("#!/bin/sh\nexec perl -e 'my $got = 0; for (1..$ARGV[0]) {{ $got++ if defined shmget(0,4096,01600) }} exit($! == 1 ? {ALL_REFUSED} : {NOT_KNOWN}) unless $got; sleep 60' \"$1\"\n");
            let ran = place.job("places", &places, &[&(crate::mac_shared::MOST + 4).to_string()], SMALL)?.0;
            acts.insert(Act::TakeSharedPlaces, match &ran.end {
                BoxEnd::Code(code) if code.get() == ALL_REFUSED => Tried::Refused,
                BoxEnd::Code(code) if code.get() == NOT_KNOWN => Tried::NotTried,
                BoxEnd::Passed | BoxEnd::Code(_) | BoxEnd::Signal(_) | BoxEnd::Limit(_) | BoxEnd::Cancelled | BoxEnd::TakenBack(_) | BoxEnd::NotStarted(_) | BoxEnd::NoAnswer(_) => held(&ran, |limit| matches!(limit, Limit::SharedObjects { .. })),
            });
        }
    }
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
    let ours = crate::lock_try::counted(crate::lock_cases::Lane::MacStep, acts.clone());
    for (act, tried) in &acts {
        let word = match tried {
            Tried::Refused => "refused",
            Tried::NotTried => "not tried",
            // `lock_mac.rs` says of it that only a machine of its own holds it, and each job is told so
            Tried::GotOut if !ours.contains_key(act) => "open, and azci does not say that the box closes it",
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
