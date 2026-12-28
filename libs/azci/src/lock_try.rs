//! This machine tries its own native box: a real box, in it the acts of the hostile program that eat nothing (`lock_acts.rs`), and afterwards a look
//! at what of them is on the machine. It takes seconds once the image of the box is there. The acts that eat memory, processes, disk and time are not
//! in it: they run in the full hostile job (`native-box-check.sh`), never on a machine that works.
//!
//! Some acts are tried without a box first. One that finds nothing out there either is [`Tried::NotTried`]: its bait was not good.

use std::{collections::BTreeMap, path::Path, time::Duration};

use crate::{
    lock_acts::Cost,
    fsio,
    lock_cases::{Act, Held, Lane, Machine, Tried, Wall, CASES},
    lock_tries::{self, Key, Trial},
    own_limits::Limits,
};

/// The box of a try. It is as small as the acts let it be.
const LIMITS: Limits = Limits { cpus: 1, memory: 512, disk: 1024, files: 50_000, processes: 128, open: 768, log: 5, minutes: 5 };

/// The acts that a machine tries by itself for a lane: those of all cases that the lane holds without a virtual machine, without those that eat.
pub fn wanted(lane: Lane) -> Vec<Act> {
    let held = |case| match (Lane::held(lane, case), lane.machine()) {
        (Held::ByBox { .. }, Machine::Shared | Machine::OwnForEachJob) | (Held::ByMachine { .. }, Machine::OwnForEachJob) => true,
        (Held::ByMachine { .. }, Machine::Shared) | (Held::NotHeld { .. }, Machine::Shared | Machine::OwnForEachJob) => false,
    };
    CASES.into_iter().filter(|case| held(*case)).flat_map(|case| case.acts(lane.system())).copied().filter(|act| act.cost() == Cost::Nothing).collect()
}

/// What a try of the native box holds for: this program, this start of the machine, its system and the limits.
#[cfg(target_os = "linux")]
pub fn key() -> Result<Key, String> {
    let read = |path: &str| fsio::read_text_capped(Path::new(path), 64 << 10).map(|text| text.trim().to_string());
    let release = read("/etc/os-release")?;
    let system = release.lines().find_map(|line| line.strip_prefix("PRETTY_NAME=")).unwrap_or("Linux").trim_matches('"').to_string();
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let settings = ["AZCI_NATIVE_MOST", "AZCI_NATIVE_LIMITS", crate::own_jail::Without::VARIABLE].map(|name| std::env::var(name).unwrap_or_default()).join("\n") + &LIMITS.text();
    Ok(Key {
        azci: crate::runtime::sha256(&exe)?,
        boot: read("/proc/sys/kernel/random/boot_id")?,
        system: format!("{system}, kernel {}", read("/proc/sys/kernel/osrelease")?),
        settings: crate::cache::id_of(azul_crypto::hash::HashRole::Id, &[settings.as_bytes()]),
        machine: None,
    })
}

#[cfg(not(target_os = "linux"))]
pub fn key() -> Result<Key, String> {
    Err("this machine cannot make the box of a native job".to_string())
}

/// Tries the native box of this machine, with the image for `label`. `Err`: no box could be made, so nothing is known of it.
#[cfg(target_os = "linux")]
fn native_box(root: &Path, label: &str, stop: &dyn Fn() -> bool, say: &mut dyn FnMut(&str)) -> Result<BTreeMap<Act, Tried>, String> {
    linux::native_box(root, label, stop, say)
}

#[cfg(not(target_os = "linux"))]
fn native_box(_root: &Path, _label: &str, _stop: &dyn Fn() -> bool, _say: &mut dyn FnMut(&str)) -> Result<BTreeMap<Act, Tried>, String> {
    Err("this machine cannot make the box of a native job".to_string())
}

/// How often a job looks whether the try of another one has ended.
const LOOK: Duration = Duration::from_millis(200);
const LOCK: &str = "lock-tries/try.lock";

/// Whether the box has no result for the key of `now`. One that cannot be read counts as none, and is written anew.
fn due(root: &Path, now: &Key) -> bool {
    !matches!(lock_tries::read(root, Wall::Box), Ok(Some(trial)) if trial.key == *now)
}

/// Tries the box before the first job after a set-up, an update of azci, a restart or a change of the limits. Two jobs that come together wait for
/// one try. A box that cannot be tried is told and keeps its state: untried, or the fault of an earlier try.
pub fn when_due(root: &Path, label: &str, stop: &dyn Fn() -> bool, say: &mut dyn FnMut(&str)) {
    if let Err(why) = try_if(root, label, When::Due, stop, say) {
        say(&format!("the box was not tried: {why}"));
    }
}

/// Tries the box because somebody asked for it, and keeps the result.
///
/// # Errors
///
/// The box could not be made.
pub fn again(root: &Path, say: &mut dyn FnMut(&str)) -> Result<Trial, String> {
    try_if(root, LABEL, When::Asked, &|| false, say)?.ok_or_else(|| "the box was not tried".to_string())
}

/// When the box is tried.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum When {
    /// When there is no result for this azci and this start of the machine.
    Due,
    /// Also when there is one: somebody asked for it.
    Asked,
}

/// Tries the box and keeps the result. `None`: there is one already, or the job was cancelled.
fn try_if(root: &Path, label: &str, when: When, stop: &dyn Fn() -> bool, say: &mut dyn FnMut(&str)) -> Result<Option<Trial>, String> {
    let now = key()?;
    let wanted = || match when {
        When::Asked => true,
        When::Due => due(root, &now),
    };
    if !wanted() {
        return Ok(None);
    }
    let file = root.join(LOCK);
    file.parent().map_or(Ok(()), crate::private::make_folder).map_err(|e| fsio::io_error(&file, &e))?;
    let _held = loop {
        match fsio::lock_file(&file)? {
            Some(held) => break held,
            None if stop() => return Ok(None),
            None => std::thread::sleep(LOOK),
        }
    };
    // another job can have tried it while this one waited
    if !wanted() {
        return Ok(None);
    }
    let began = std::time::Instant::now();
    say("this machine tries the locks of its box first");
    let acts = native_box(root, label, stop, say)?;
    if stop() {
        return Ok(None);
    }
    let trial = Trial::new(now, crate::clock::now_ms(), acts);
    lock_tries::write(root, Wall::Box, &trial)?;
    say(&format!("the locks of the box were tried in {} s", began.elapsed().as_secs()));
    Ok(Some(trial))
}

pub const WORD: &str = "__try-locks";
/// The image of a try that no job asked for.
const LABEL: &str = "ubuntu-24.04";

/// `azci __try-locks`: tries the native box, keeps the result and prints one line for each act. 1: an act got through.
pub fn command(root: &Path) -> Result<u8, String> {
    let trial = again(root, &mut |text| eprintln!("AzCI: {text}"))?;
    for (act, tried) in &trial.acts {
        println!("{act:?} {tried:?}");
    }
    println!("{}", crate::lock_told::Locks::native(root).line());
    Ok(u8::from(trial.acts.values().any(|tried| *tried == Tried::GotOut)))
}

#[cfg(target_os = "linux")]
#[path = "lock_try_linux.rs"]
mod linux;

#[cfg(test)]
#[path = "lock_try_test.rs"]
mod tests;
