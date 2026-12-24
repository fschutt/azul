//! The password of the account that somebody uses this computer with, checked by the computer itself.
//!
//! macOS, Windows and the phones ask for it in a dialog of their own. Linux has none that is always there (polkit wants a rule that a
//! package installs): the window asks, and PAM checks what was typed ([`OfTheSystem`]). The password goes to PAM and nowhere else, and its
//! copies are zeroed.
//!
//! PAM's yes counts only when it asked for the password in secret, once, and got the one that was typed: a computer whose rules let everybody
//! in without a question proves nothing.

use zeroize::Zeroizing;

/// The longest password that PAM takes.
pub const MOST_BYTES: usize = 511;

/// What the computer said to a password.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Checked {
    /// It is the password of the account that runs this program.
    Right,
    Wrong,
    /// Too many wrong ones: the computer takes none for a while.
    LockedOut,
    /// It was not checked.
    NotChecked(Cause),
}

/// Why a password was not checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    /// This computer checks no password for a program.
    NoWay,
    /// The account that runs this program has no name here.
    NoName,
    /// The computer said yes or no without asking for the password.
    NotAskedForIt,
    /// It asked for something else too.
    AskedForMore,
    /// It answered for another account.
    OtherAccount,
    /// PAM could not do it: its number.
    Failed(i32),
}

/// Whether this computer can check a password that a window asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Pam,
    /// The dialog of the system is the only one that asks here.
    None,
}

/// Who checks a password.
pub trait Passwords: Send + Sync + std::fmt::Debug {
    /// Cheap: nobody is asked.
    fn way(&self) -> Way;

    /// Blocking: a wrong password takes seconds.
    fn check(&self, password: &Zeroizing<String>) -> Checked;
}

/// Checks none: the sample runs, and the tests that do not bring their own.
#[derive(Clone, Copy, Debug, Default)]
pub struct Nobody;

impl Passwords for Nobody {
    fn way(&self) -> Way {
        Way::None
    }

    fn check(&self, _password: &Zeroizing<String>) -> Checked {
        Checked::NotChecked(Cause::NoWay)
    }
}

/// This computer.
#[derive(Clone, Copy, Debug, Default)]
pub struct OfTheSystem;

#[cfg(target_os = "linux")]
impl Passwords for OfTheSystem {
    fn way(&self) -> Way {
        if pam::service().is_some() && pam::may_look_up() && pam::Pam::open().is_some() {
            Way::Pam
        } else {
            Way::None
        }
    }

    fn check(&self, password: &Zeroizing<String>) -> Checked {
        pam::check(password)
    }
}

#[cfg(not(target_os = "linux"))]
impl Passwords for OfTheSystem {
    fn way(&self) -> Way {
        Way::None
    }

    fn check(&self, _password: &Zeroizing<String>) -> Checked {
        Checked::NotChecked(Cause::NoWay)
    }
}

#[cfg(target_os = "linux")]
#[path = "local_account_pam.rs"]
mod pam;
