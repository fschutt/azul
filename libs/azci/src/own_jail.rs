//! The walls of a native box: `azci __box FILE` builds them around itself and becomes the first process inside.
//!
//! There is no other program and no daemon behind this: no podman, no crun, no right of the machine. The order of the steps is where such programs
//! have failed, so it is written down here with the reason of each:
//!
//!  1. The scope. The user's systemd has put this process into a cgroup with the limits before it began. Nothing of the box ever ran without them.
//!  2. Limits that go with a process (open files, no core files, first to go when the memory runs out, the processors where the cgroup cannot).
//!  3. A new user namespace, alone and first, with one user in it: root inside is this user outside. All rights that the next steps need are rights
//!     over things of this namespace only. No other user exists, so nothing can be given to one. It gets a small part of what the kernel counts for
//!     each user of the machine (the watches of files), or a job could take all of them from the person.
//!  4. The other namespaces: files, processes, network, messages between processes, names, cgroups. The cgroup one after step 1, so that the box sees
//!     its own limits as the top. Then a fork: the first process of the new process namespace is the one that goes on.
//!  5. No mount of the box is seen outside, and none from outside comes in later (private, before the first mount).
//!  6. The files: the image below, an own folder over it. Then every other mount, the outer ones first. What is mounted was opened before by a path
//!     without a link, and what it is mounted on is opened inside of the new root the same way, and both are used by their handles: a link that an
//!     earlier job left in the checkout leads nowhere (the mount races of runc: CVE-2025-31133, CVE-2025-52565, CVE-2025-52881). A mount gets
//!     read-only, no set-id programs and no devices before anybody can see it. No program of a job runs yet.
//!  7. /proc is that of the new process namespace. What it can change of the machine is read-only, what it tells of the kernel's memory is covered.
//!     The devices are six handles of the machine that are looked at by their numbers first (seven with `/dev/kvm`, for a program that the person handed it to). The box gets an empty list of handlers for programs of
//!     other processors (binfmt_misc, Linux 6.7): the kernel asks the list of the nearest user namespace that has one, so no qemu of the machine runs
//!     such a program for the box. It is mounted below /dev and covered by it, and no program of a job can open it.
//!  8. The new root becomes the root and the old one is taken off. Before the next program starts, the working folder is `/` and every handle but
//!     the four that are named here is closed: a handle or a folder of the machine that is left open is a way out (CVE-2024-21626).
//!  9. The network of the box is a loopback.
//! 10. No program gets new rights, and then all rights go, also those that a later program could get back. After the mounts, which need them.
//! 11. The filter of system calls (`libs/syscalls`), last: it closes what the steps above used.
//! 12. The next program is the azci in the folder of the box, on a read-only mount: whatever a job does to `/proc/1/exe`, it is not the file of the machine
//!     (CVE-2019-5736). It looks at the walls from inside before it says that the box stands ([`crate::own_box`]).
//!
//! No program enters a box later. A step is started by the first process, which was born inside: it is asked over a socket that lies outside, and gets
//! the two pipes for what the step prints ([`step`], [`serve`]). Each step is under Landlock on top, which keeps it from looking into the first process. When
//! the kernel has Landlock and refuses the rules, the job ends with that reason. On a kernel that lacks Landlock a box stands when the owner of the
//! machine has set `AZCI_NATIVE_WITHOUT=landlock` ([`Without`]).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::own_sources::Mount;

/// The hidden words: the program that builds the walls, and the one that asks for a step.
pub const WORD: &str = "__box";
pub const STEP: &str = "__box-step";

/// What the box is made of.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Plan {
    /// An empty folder of the machine that the root is mounted on.
    pub root: PathBuf,
    /// The layers of the image, the top one first.
    pub layers: Vec<PathBuf>,
    /// The folder with `up` and `work`, where the box writes.
    pub upper: PathBuf,
    pub mounts: Vec<Mount>,
    pub open: u64,
    pub shm_mb: u64,
    pub cpus: u64,
    pub handlers: Handlers,
    pub kvm: Kvm,
    /// The socket that takes the steps, outside of the box.
    pub socket: PathBuf,
    /// The first program inside with its words.
    pub first: Vec<String>,
}

/// What the kernel does in the box with a program that is built for another processor (`processor.rs`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Handlers {
    /// The box has a list of handlers of its own, and it is empty: the program does not start.
    #[default]
    Empty,
    /// The job asks for emulation: the handlers of the machine count in the box too.
    OfTheMachine,
}

/// Whether the box has `/dev/kvm`, the device that runs a guest system at the speed of the processor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kvm {
    #[default]
    Closed,
    /// The person at this machine handed it to the program that runs in the box.
    Open,
}

/// Why a kernel has no Landlock for the steps of a box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lack {
    /// It was built without it.
    NotBuilt,
    /// It has it, and the machine was started without it.
    SwitchedOff,
    /// Under this version no program may move a file into another folder.
    TooOld { version: u32 },
}

impl std::fmt::Display for Lack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Lack::NotBuilt => f.write_str("this kernel was built without Landlock"),
            Lack::SwitchedOff => f.write_str("Landlock is switched off on this machine"),
            Lack::TooOld { version } => write!(f, "Landlock has version {version} here, and a box needs 2"),
        }
    }
}

/// How Landlock stands round the steps of a box that takes steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[must_use]
pub enum Under {
    /// The first process laid the rules on a thread of its own before it said this.
    Landlock { version: u32 },
    /// The kernel has none, and the owner of the machine said that jobs run all the same.
    Nothing(Lack),
}

/// What the owner of a machine lets a box go without: the variable [`Without::VARIABLE`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Without {
    /// Every wall has to stand.
    Nothing,
    /// The kernel may have no Landlock. One that has it and does not lay the rules stops the job all the same.
    Landlock,
}

impl Without {
    pub const VARIABLE: &str = "AZCI_NATIVE_WITHOUT";

    pub fn word(self) -> &'static str {
        match self {
            Without::Nothing => "",
            Without::Landlock => "landlock",
        }
    }

    /// # Errors
    ///
    /// The word names no wall that a box can go without.
    pub fn of(word: &str) -> Result<Without, String> {
        [Without::Nothing, Without::Landlock].into_iter().find(|one| one.word() == word.trim()).ok_or_else(|| format!("{}: a box can go without landlock, and not without {word}", Without::VARIABLE))
    }

    pub fn here() -> Result<Without, String> {
        Without::of(&std::env::var(Without::VARIABLE).unwrap_or_default())
    }
}

/// What the first process of a box is asked.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Request {
    Step(Step),
    /// Every program of the job ends.
    EndAll,
}

/// What a step is.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Step {
    /// The path of the program, and its words.
    pub words: Vec<String>,
    /// The name that the program sees as its own, when that is another one than its path. rustup asks it whether it is to be `cargo` or `rustc`.
    pub name: Option<String>,
    pub variables: Vec<(String, String)>,
    pub folder: String,
    /// The bytes that it may print. The rest is read and left out.
    pub most: u64,
}

#[cfg(target_os = "linux")]
#[path = "own_jail_linux.rs"]
mod walls;
#[cfg(target_os = "linux")]
pub use walls::{end_all, enter, folder_below, has_no_namespaces, home_of_the_system, is_bound, opened, second_name, serve, step, try_it};

/// No other system has these walls, and [`crate::own_box::possible`] refuses native jobs there.
#[cfg(not(target_os = "linux"))]
mod nowhere {
    use crate::own_end::Left;
    const NO: &str = "a box needs Linux";
    pub fn enter(_: &[String]) -> Result<u8, String> {
        Err(NO.to_string())
    }
    pub fn step(_: &[String]) -> Result<u8, String> {
        Err(NO.to_string())
    }
    pub fn try_it() -> Result<u8, String> {
        Err(NO.to_string())
    }
    pub fn serve(_: super::Without) -> Result<super::Under, String> {
        Err(NO.to_string())
    }
    pub fn end_all(_: &std::path::Path) -> Result<Left, String> {
        Err(NO.to_string())
    }
    pub fn opened(path: &std::path::Path) -> Result<std::fs::File, String> {
        match std::fs::symlink_metadata(path) {
            Ok(meta) if meta.is_symlink() => Err(format!("{}: a link", path.display())),
            _ => std::fs::File::open(path).map_err(|e| crate::fsio::io_error(path, &e)),
        }
    }
    pub fn second_name(_: &std::fs::File, _: &std::path::Path) -> Result<(), String> {
        Err(NO.to_string())
    }
    pub fn folder_below(_: &std::path::Path, _: &std::path::Path) -> Result<(), String> {
        Err(NO.to_string())
    }
    pub fn home_of_the_system() -> Option<std::path::PathBuf> {
        None
    }
    pub fn is_bound(_: u64) -> bool {
        false
    }
    pub fn has_no_namespaces() -> bool {
        false
    }
}
#[cfg(not(target_os = "linux"))]
pub use nowhere::{end_all, enter, folder_below, has_no_namespaces, home_of_the_system, is_bound, opened, second_name, serve, step, try_it};

#[cfg(test)]
#[path = "own_jail_test.rs"]
mod tests;
