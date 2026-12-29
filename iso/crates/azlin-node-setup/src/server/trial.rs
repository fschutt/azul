//! Everything that is different in a build for a trial in a virtual machine (feature `trial`).
//!
//! Such a build writes images that a test key signed, as root, so it must never get to anybody's server:
//!
//! 1. It trusts test keys only, and it does not compile without one. `setup-trial key FILE` makes a new key for each trial, so there is none in the
//!    repository that everybody has.
//! 2. Its bytes hold [`MARKER`]. `scripts/check_no_test_hooks.py` refuses such a file, and what packs, signs or uploads a release asks that script.
//! 3. The first line that it prints is `TRIAL BUILD`. It goes to the standard error, because the standard output belongs to the answer.
//! 4. It starts only on a machine that was made for a trial: a virtual one, started with [`MACHINE`] as its name.

use std::{fmt, path::Path};

use azlin_known::{text_of, Read};

/// What the bytes of every trial build hold, and those of no other one.
pub const MARKER: &str = "AZLIN-BUILD-MARKER:trial:it-writes-images-that-a-test-key-signed";

/// The name that the machine of a trial has. The person who starts it says so: `qemu-system-x86_64 -smbios "type=1,product=Azlin trial machine"`. To ask
/// for any virtual machine would not be enough, because a rented server is one, too.
pub const MACHINE: &str = "Azlin trial machine";

/// Where the kernel shows the name that the firmware gives the machine.
const PRODUCT: &str = "sys/class/dmi/id/product_name";

/// Why a trial build does not start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoTrial {
    /// The machine has another name.
    OtherMachine,
    /// The name of the machine cannot be read, or it has none.
    MachineNotKnown,
}

impl fmt::Display for NoTrial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let why = match self {
            NoTrial::OtherMachine => "this machine has another name",
            NoTrial::MachineNotKnown => "the name of this machine is not known",
        };
        write!(
            f,
            "a trial build starts only on a virtual machine with the name {MACHINE:?}, and {why}"
        )
    }
}

/// Whether the machine whose files are in `top` was made for a trial.
///
/// # Errors
///
/// [`NoTrial`].
pub fn made_for_a_trial(top: &Path) -> Result<(), NoTrial> {
    match text_of(&top.join(PRODUCT), 4096) {
        Read::Known(name) if name.trim_end() == MACHINE => Ok(()),
        Read::Known(_) => Err(NoTrial::OtherMachine),
        Read::NotThere | Read::NotKnown(_) => Err(NoTrial::MachineNotKnown),
    }
}

#[cfg(feature = "trial")]
mod build {
    use std::path::PathBuf;

    use azlin_proto::relkey::names_only_test_keys;

    use super::{made_for_a_trial, NoTrial, MARKER};
    use crate::server::{keys_of_this_build, system, Least, Setup, Trust, KEYS};

    const _: () = assert!(
        match KEYS {
            Some(keys) => names_only_test_keys(keys),
            None => false,
        },
        "a build for a trial trusts test keys only: AZLIN_RELEASE_PUBKEY has to be what `setup-trial key FILE` printed"
    );

    /// The linker leaves out what nothing uses. This stays, and [`setup`] reads it, too.
    #[used]
    static IN_THIS_PROGRAM: &str = MARKER;

    /// The program for a trial, when this is the machine for it.
    ///
    /// # Errors
    ///
    /// [`NoTrial`].
    pub fn setup() -> Result<Setup, NoTrial> {
        eprintln!("TRIAL BUILD ({IN_THIS_PROGRAM})");
        let top = PathBuf::from("/");
        made_for_a_trial(&top)?;
        Ok(Setup {
            system: Box::new(system::Real),
            top,
            trust: Trust::Trial(keys_of_this_build()),
            // such a machine has neither much memory nor long disks
            least: Least {
                memory: 512 << 20,
                data: 64 << 20,
            },
        })
    }
}
#[cfg(feature = "trial")]
pub use build::setup;

#[cfg(test)]
#[path = "trial_test.rs"]
mod trial_test;
