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

/// A platform decided once: the first question decides it, every later one gets that answer and
/// asks no probe ([`PLATFORM`] is this process's).
pub struct Decided(OnceLock<Platform>);

impl Decided {
    #[must_use]
    pub const fn new() -> Decided {
        Decided(OnceLock::new())
    }

    /// The platform decided here; the first call decides it with `under_init` (asked then only)
    /// and `virtual_disks`.
    pub fn get_or_decide(
        &self,
        under_init: impl FnOnce() -> bool,
        virtual_disks: bool,
    ) -> Platform {
        *self
            .0
            .get_or_init(|| Platform::of(under_init(), virtual_disks))
    }
}

impl Default for Decided {
    fn default() -> Self {
        Decided::new()
    }
}

static PLATFORM: Decided = Decided::new();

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
        PLATFORM.get_or_decide(probe_under_init, virtual_disks)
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

/// Whether s3d runs under the image's init (PID 1) rather than as a plain process: a Linux parent
/// of pid 1 that made init's request directory. A plain process re-parented to pid 1 (launchd on
/// macOS, once the `azctl` that started it exited) is not under init. The one probe, asked once
/// by [`Platform::init`].
fn probe_under_init() -> bool {
    #[cfg(unix)]
    {
        cfg!(target_os = "linux")
            && std::os::unix::process::parent_id() == 1
            && config_dir_is_there(crate::util::present::dir(std::path::Path::new(
                super::admin::CONFIG_DIR,
            )))
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// The probe's last answer from the stat of init's folder: there is under init; not there is a plain process; a
/// stat that FAILS is neither - the platform is decided ONCE for the life of the process, and a plain process
/// judges its disks as directories (no SMART, no enterprise list, no burn-in). In doubt a process that Linux
/// re-parented to PID 1 is under init: the stricter platform, said in the log (ARCH30-3; it was `is_dir()`).
fn config_dir_is_there(looked: std::io::Result<bool>) -> bool {
    match looked {
        Ok(there) => there,
        Err(e) => {
            log::warn!(
                target: "azlin::platform",
                "init's folder cannot be looked at ({e}): this node is taken to run under init, and judged by the image's rules"
            );
            true
        }
    }
}

/// Whether this process is PID 1, the image's init: the binary's first question (`main` runs
/// init then), asked here beside the other probes.
#[must_use]
pub fn this_process_is_init() -> bool {
    std::process::id() == 1
}

#[cfg(test)]
#[path = "platform_tests.rs"]
mod tests;
