//! Where this node runs (ARCH27 RF7, K10): real hardware, a local VM or a plain process, decided
//! once at s3d's start and asked by every check that differs between them. Before, each site
//! asked its own predicate (`!under_init()`, `HealthFiles::process_mode`, `virtual_disks()`), at
//! its own time: a process re-parented to PID 1 could turn into "under init" halfway through a run.

use std::sync::OnceLock;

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

static PLATFORM: OnceLock<Platform> = OnceLock::new();

impl Platform {
    /// The platform of a node under the image's init (`under_init`) or not, with virtual disks
    /// or not.
    #[must_use]
    pub fn of(under_init: bool, virtual_disks: bool) -> Platform {
        match (under_init, virtual_disks) {
            (false, _) => Platform::Process,
            (true, true) => Platform::Vm,
            (true, false) => Platform::Hardware,
        }
    }

    /// Decides this process's platform, once, at s3d's start: under the image's init
    /// ([`super::upgrade::under_init`]) and node.toml's `[dev] virtual_disks`. Every later call
    /// keeps the first answer.
    pub fn init(virtual_disks: bool) -> Platform {
        *PLATFORM.get_or_init(|| Platform::of(super::upgrade::under_init(), virtual_disks))
    }

    /// This process's platform ([`Platform::init`]). A process that never started s3d (a tool, a
    /// test) is decided at its first question, without virtual disks.
    #[must_use]
    pub fn current() -> Platform {
        Platform::init(false)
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

#[cfg(test)]
#[path = "platform_tests.rs"]
mod tests;
