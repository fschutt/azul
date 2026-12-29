//! Where this node runs (ARCH27 RF7, K10): real hardware, a local VM or a plain process, decided
//! once at s3d's start and asked by every check that differs between them. Before, each site
//! asked its own predicate (`!under_init()`, `HealthFiles::process_mode`, `virtual_disks()`), at
//! its own time: a process re-parented to PID 1 could turn into "under init" halfway through a run.
//!
//! Whether init runs the node is what the start itself knows: init gave it the line on handle 3
//! ([`ToInit`]). It was a question to the system before (`getppid`, and whether init's folder is
//! there), and behind the locks of the program that question gets no answer.

use std::sync::OnceLock;

use crate::contract::started::ToInit;

/// The platform a node runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    /// Under the image's init on real disks: SMART, the enterprise list, the whole burn-in.
    Hardware,
    /// Under the image's init on a hypervisor's virtual disks (node.toml `[dev] virtual_disks`, a
    /// local VM): no firmware answers SMART and no model is on the enterprise list, so the disks
    /// are judged as a process's directories are.
    Vm,
    /// A plain process (the local stack, the tests): its disks are directories and no init
    /// answers its requests.
    Process,
}

/// A platform decided once ([`PLATFORM`] is this process's): the first decision stands, and a later one
/// gets that answer.
pub struct Decided(OnceLock<Platform>);

impl Decided {
    #[must_use]
    pub const fn new() -> Decided {
        Decided(OnceLock::new())
    }

    pub fn decide(&self, platform: Platform) -> Platform {
        *self.0.get_or_init(|| platform)
    }

    /// The platform; a plain process as long as none is decided.
    #[must_use]
    pub fn get(&self) -> Platform {
        self.0.get().copied().unwrap_or(Platform::Process)
    }
}

impl Default for Decided {
    fn default() -> Self {
        Decided::new()
    }
}

static PLATFORM: Decided = Decided::new();

impl Platform {
    /// The platform of a node that started with this line to init, and with node.toml's `[dev]
    /// virtual_disks`.
    #[must_use]
    pub fn of(init: &ToInit, virtual_disks: bool) -> Platform {
        match (init, virtual_disks) {
            (ToInit::Nobody, _) => Platform::Process,
            #[cfg(unix)]
            (ToInit::Line(_), true) => Platform::Vm,
            #[cfg(unix)]
            (ToInit::Line(_), false) => Platform::Hardware,
        }
    }

    /// Decides this process's platform, once, at the start of its node.
    pub fn decide(platform: Platform) -> Platform {
        PLATFORM.decide(platform)
    }

    /// This process's platform. A process that starts no node of the image (a tool, a test, the
    /// nodes of a test cluster inside one process) is a plain process.
    #[must_use]
    pub fn current() -> Platform {
        PLATFORM.get()
    }

    /// Whether the image's init runs this node (its requests go to init).
    #[must_use]
    pub fn under_init(self) -> bool {
        self != Platform::Process
    }

    /// A plain process: its disks are directories.
    #[must_use]
    pub fn is_process(self) -> bool {
        self == Platform::Process
    }

    /// A local VM's virtual disks.
    #[must_use]
    pub fn is_vm(self) -> bool {
        self == Platform::Vm
    }

    /// Real disks, whose model, rotation, TRIM and SMART admission judges (as azlin-proto's
    /// `Inventory::disks_are_hardware` reads a report).
    #[must_use]
    pub fn disks_are_hardware(self) -> bool {
        self == Platform::Hardware
    }
}

/// Whether this process is PID 1, the image's init: the binary's first question (`main` runs
/// init then), the one probe that is left.
#[must_use]
pub fn this_process_is_init() -> bool {
    std::process::id() == 1
}

#[cfg(test)]
#[path = "platform_tests.rs"]
mod tests;
