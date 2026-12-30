//! This machine tests its own box for native jobs, before the first job runs in it. It makes a real box and runs the harmless tests of
//! `lock_acts.rs` in there, for example "open a key of the person". Then it looks from outside whether one of them left something on the machine.
//! Without the download of the Ubuntu image this takes about 30 seconds.
//!
//! Tests that use up memory, processes, disk or time are part of the full test of a release (`native-box-check.sh`), so a machine that is working
//! keeps its speed.

use std::{collections::BTreeMap, path::Path, time::Duration};

use crate::{
    lock_acts::Cost,
    fsio,
    lock_cases::{Act, Held, Lane, Machine, Tried, Wall, CASES},
    lock_tries::{self, Key, Trial},
    own_limits::Limits,
};

/// The limits of the box for these tests, kept small.
const LIMITS: Limits = Limits { cpus: 1, memory: 512, disk: 1024, files: 50_000, processes: 128, open: 768, log: 5, minutes: 5 };

/// The tests that a machine runs by itself for a lane: those of all cases that the lane says it holds, except the ones that use up the machine.
pub fn wanted(lane: Lane) -> Vec<Act> {
    let held = |case| match (Lane::held(lane, case), lane.machine()) {
        (Held::ByBox { .. }, Machine::Shared | Machine::OwnForEachJob) | (Held::ByMachine { .. }, Machine::OwnForEachJob) => true,
        (Held::ByMachine { .. }, Machine::Shared) | (Held::NotHeld { .. }, Machine::Shared | Machine::OwnForEachJob) => false,
    };
    CASES.into_iter().filter(|case| held(*case)).flat_map(|case| case.acts(lane.system())).copied().filter(|act| act.cost() == Cost::Nothing).collect()
}

/// The program, the start of the machine, the system and the settings, for which a result counts. Example: after an update of azci the key is
/// another one, and the box is tested again.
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

#[cfg(target_os = "macos")]
pub fn key() -> Result<Key, String> {
    crate::mac_try::key()
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn key() -> Result<Key, String> {
    Err("this machine cannot make the box of a native job".to_string())
}

/// The lane of the native jobs on this system.
pub fn lane_here() -> Lane {
    if cfg!(target_os = "macos") { Lane::MacStep } else { Lane::LinuxBox }
}

/// The acts that the box of this machine has to refuse.
pub fn wanted_here() -> Vec<Act> {
    wanted(lane_here())
}

/// Tests the box with the Ubuntu image for `label`. `Err`: the box could not be made, so its locks stay untested.
#[cfg(target_os = "linux")]
fn native_box(root: &Path, label: &str, stop: &dyn Fn() -> bool, say: &mut dyn FnMut(&str)) -> Result<BTreeMap<Act, Tried>, String> {
    linux::native_box(root, label, stop, say)
}

#[cfg(target_os = "macos")]
fn native_box(root: &Path, _label: &str, _stop: &dyn Fn() -> bool, _say: &mut dyn FnMut(&str)) -> Result<BTreeMap<Act, Tried>, String> {
    crate::mac_try::tries(root, crate::mac_try::Eats::No)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn native_box(_root: &Path, _label: &str, _stop: &dyn Fn() -> bool, _say: &mut dyn FnMut(&str)) -> Result<BTreeMap<Act, Tried>, String> {
    Err("this machine cannot make the box of a native job".to_string())
}

/// A job that waits for the test of another job looks this often whether it has ended.
const LOOK: Duration = Duration::from_millis(200);
const LOCK: &str = "lock-tries/try.lock";

/// Whether the box has to be tested. That is so when there is no result, when it was made with another key, or when its file cannot be read.
fn due(root: &Path, now: &Key) -> bool {
    !matches!(lock_tries::read(root, Wall::Box), Ok(Some(trial)) if trial.key == *now)
}

/// Tests the box when that is due: before the first job after a set-up, an update of azci, a restart or a change of the limits. Two jobs that
/// start together share one test: the second waits for it.
///
/// If the test cannot run, the job's log says why, and the last result stays as it is.
pub fn when_due(root: &Path, label: &str, stop: &dyn Fn() -> bool, say: &mut dyn FnMut(&str)) {
    if let Err(why) = try_if(root, label, When::Due, stop, say) {
        say(&format!("the box was not tried: {why}"));
    }
}

/// When the box is tested.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum When {
    /// If there is no result yet for this azci and this start of the machine.
    Due,
    /// In any case, because somebody asked for it.
    Asked,
}

/// Tests the box and keeps the result. `None`: there is a result already, or the job was cancelled.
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
    // another job may have done the test while this one waited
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
/// The image for a test that a person asked for.
const LABEL: &str = "ubuntu-24.04";

/// `azci __try-locks`: tests the box, keeps the result and prints one line for each test. The exit code is 1 when one of them got out of the box.
pub fn command(root: &Path) -> Result<u8, String> {
    let trial = try_if(root, LABEL, When::Asked, &|| false, &mut |text| eprintln!("AzCI: {text}"))?.ok_or("the box was not tried")?;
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
