//! This machine tries its own native box: a real box, in it the acts of the hostile program that eat nothing (`lock_acts.rs`), and afterwards a look
//! at what of them is on the machine. It takes seconds once the image of the box is there. The acts that eat memory, processes, disk and time are not
//! in it: they run in the full hostile job (`native-box-check.sh`), never on a machine that works.
//!
//! Some acts are tried without a box first. One that finds nothing out there either is [`Tried::NotTried`]: its bait was not good.

use std::{collections::BTreeMap, path::Path};

use crate::{
    lock_acts::Cost,
    lock_cases::{Act, Held, Lane, Machine, Tried, CASES},
    lock_tries::Key,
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
    let read = |path: &str| crate::fsio::read_text_capped(Path::new(path), 64 << 10).map(|text| text.trim().to_string());
    let release = read("/etc/os-release")?;
    let system = release.lines().find_map(|line| line.strip_prefix("PRETTY_NAME=")).unwrap_or("Linux").trim_matches('"').to_string();
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let settings = ["AZCI_NATIVE_MOST", "AZCI_NATIVE_LIMITS"].map(|name| std::env::var(name).unwrap_or_default()).join("\n") + &LIMITS.text();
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

/// The acts that the box of this machine has to refuse. On a Mac without a user for the jobs those are left out that only such a user closes: the wall that
/// is missing there is the account, and it is named as that.
pub fn wanted_here() -> Vec<Act> {
    let gaps = crate::mac_box::gaps_here().unwrap_or_default();
    wanted(lane_here()).into_iter().filter(|act| crate::mac_try::open_here(*act, &gaps).is_none()).collect()
}

/// Tries the native box of this machine. `Err`: no box could be made, so nothing is known of it.
#[cfg(target_os = "linux")]
pub fn native_box(root: &Path, say: &mut dyn FnMut(&str)) -> Result<BTreeMap<Act, Tried>, String> {
    linux::native_box(root, say)
}

#[cfg(target_os = "macos")]
pub fn native_box(root: &Path, _say: &mut dyn FnMut(&str)) -> Result<BTreeMap<Act, Tried>, String> {
    crate::mac_try::tries(root, crate::mac_try::Eats::No).and_then(crate::mac_try::of_the_box)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn native_box(_root: &Path, _say: &mut dyn FnMut(&str)) -> Result<BTreeMap<Act, Tried>, String> {
    Err("this machine cannot make the box of a native job".to_string())
}

pub const WORD: &str = "__try-locks";

/// `azci __try-locks`: tries the native box, keeps the result and prints one line for each act. 1: an act got through.
pub fn command(root: &Path) -> Result<u8, String> {
    let began = std::time::Instant::now();
    let (key, acts) = (key()?, native_box(root, &mut |text| eprintln!("AzCI: {text}"))?);
    for (act, tried) in &acts {
        println!("{act:?} {tried:?}");
    }
    let wrong = acts.values().any(|tried| *tried == Tried::GotOut);
    let trial = crate::lock_tries::Trial::new(key.clone(), crate::clock::now_ms(), acts);
    crate::lock_tries::write(root, crate::lock_cases::Wall::Box, &trial)?;
    let locks = crate::lock_told::native(root);
    let up = |wall| locks.iter().find(|(one, _)| *one == wall).map_or(crate::lock_cases::Up::Untried, |(_, up)| *up);
    println!("{} ({} s)", crate::lock_told::line(crate::lock_cases::Kind::Native, &up), began.elapsed().as_secs());
    Ok(u8::from(wrong))
}

#[cfg(target_os = "linux")]
#[path = "lock_try_linux.rs"]
mod linux;

#[cfg(test)]
#[path = "lock_try_test.rs"]
mod tests;
