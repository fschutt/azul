//! Compiles side by side in the little memory of a box.
//!
//! cargo starts as many compilers as it is told, whatever each one takes: azul-layout alone needs 6 GB, and two such in a box of 7 GB end the job.
//! In a box every compile of the wrapper says what it will need, and waits until that fits beside those that run. What it took is noted beside
//! the compile cache for the next time; the first time it is guessed from the size of the sources.

use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use crate::own_limits::{self, Room};

/// The memory of the box in MB. It is set in a box and nowhere else.
pub static VARIABLE: &str = "AZCI_BOX_MEMORY";
/// What cargo, the shells and the files in memory have beside the compiles, in MB.
const BESIDE_MB: u64 = 600;
/// The memory for each byte of the sources: 170 (azul-layout, 37 MB with its tests) to 330 (azci) were measured with rustc 1.100.
const FOR_EACH_BYTE: u64 = 350;
const LEAST_MB: u64 = 200;
const MOST_FILES: usize = 20_000;

/// The turn of a compile.
pub struct Turn {
    noted: Option<PathBuf>,
    _room: Room,
}

/// The file with what a compile of this command line took: a check, a build and the tests of a crate are three.
fn note_of(cache: &Path, args: &[String]) -> Option<PathBuf> {
    let name = args.iter().position(|arg| arg == "--crate-name").and_then(|at| args.get(at + 1))?;
    let plain = !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    let has = |what: &str| args.iter().any(|arg| arg == what);
    let links = args.iter().any(|arg| arg.starts_with("--emit") && arg.contains("link"));
    let fast = args.iter().any(|arg| arg.starts_with("opt-level=") && arg != "opt-level=0");
    plain.then(|| cache.join("memory").join(format!("{name}{}{}{}", if has("--test") { "-test" } else { "" }, if links { "-link" } else { "" }, if fast { "-fast" } else { "" })))
}

/// The bytes of the Rust sources in the folder of the file that is compiled.
fn sources(args: &[String]) -> u64 {
    let Some(folder) = args.iter().find(|arg| arg.ends_with(".rs") && !arg.starts_with('-')).and_then(|file| Path::new(file).parent()) else { return 0 };
    let (mut sum, mut seen, mut todo) = (0, 0, vec![if folder.as_os_str().is_empty() { PathBuf::from(".") } else { folder.to_path_buf() }]);
    while let Some(at) = todo.pop() {
        for entry in fs::read_dir(at).into_iter().flatten().flatten() {
            seen += 1;
            if seen > MOST_FILES {
                return sum;
            }
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => todo.push(entry.path()),
                Ok(kind) if kind.is_file() && entry.path().extension().is_some_and(|end| end == "rs") => sum += entry.metadata().map_or(0, |meta| meta.len()),
                _ => {}
            }
        }
    }
    sum
}

/// What the compile will take, in MB: what it took the last time and a tenth, else a guess.
fn wanted(noted: Option<&Path>, bytes: u64) -> u64 {
    let known = noted.and_then(|file| fs::read_to_string(file).ok()).and_then(|text| text.trim().parse::<u64>().ok());
    known.map_or_else(|| bytes.saturating_mul(FOR_EACH_BYTE) >> 20, |megabytes| megabytes.saturating_add(megabytes / 10)).max(LEAST_MB)
}

/// Waits for the turn of a compile in a box. `bytes`: the size of everything it reads, when that is known. `None` outside of a box, and when the
/// folder of the box gives no room: the limit of the box holds in any case.
pub fn turn(args: &[String], bytes: Option<u64>) -> Option<Turn> {
    let memory: u64 = std::env::var(VARIABLE).ok()?.parse().ok()?;
    let noted = std::env::var_os("AZCI_CACHE_DIR").and_then(|cache| note_of(Path::new(&cache), args));
    let wants = wanted(noted.as_deref(), bytes.unwrap_or_else(|| sources(args)));
    let folder = Path::new(crate::own_box::SEEN).join("compiles");
    let room = own_limits::room_in(memory.saturating_sub(BESIDE_MB).max(1), &folder, &std::process::id().to_string(), wants, own_limits::For::Person, Duration::from_millis(150), &|| false, &mut |_| {}).ok()?;
    Some(Turn { noted, _room: room })
}

impl Turn {
    /// The compile has ended: what the largest of the programs of this wrapper took is noted.
    pub fn done(self, passed: bool) {
        let (Some(file), Some(megabytes)) = (&self.noted, taken().filter(|_| passed)) else { return };
        if let Some(folder) = file.parent() {
            let _ = fs::create_dir_all(folder);
        }
        let _ = crate::fsio::write_whole(file, megabytes.to_string());
    }
}

#[cfg(target_os = "linux")]
fn taken() -> Option<u64> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: the call writes one rusage into the buffer.
    if unsafe { libc::getrusage(libc::RUSAGE_CHILDREN, usage.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: the call wrote the struct.
    u64::try_from(unsafe { usage.assume_init() }.ru_maxrss).ok().map(|kilobytes| kilobytes / 1024)
}

#[cfg(not(target_os = "linux"))]
fn taken() -> Option<u64> {
    None
}

#[cfg(test)]
#[path = "compile_room_test.rs"]
mod tests;
