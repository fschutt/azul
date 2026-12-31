//! The password of the account that somebody uses this computer with, checked by the computer itself.
//!
//! macOS, Windows and the phones ask for it in a dialog of their own. Linux has none that is always there (polkit wants a rule that a
//! package installs): the window asks, and PAM checks what was typed ([`OfTheSystem`]). The password goes to PAM and nowhere else, and its
//! copies are zeroed.
//!
//! PAM's yes counts only when it asked for the password in secret and got the one that was typed: a computer whose rules let everybody in
//! without a question proves nothing. A computer can ask for more than the password, for example for the code of a phone. The person gets
//! those questions too ([`More`]).

pub mod dialog;
pub mod pages;
pub mod secret;
pub mod signs;
pub mod terminal;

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
    /// It asked for something else too, and nobody answered.
    AskedForMore,
    /// The account has no password: whoever uses it comes in with a key. No password is the right one there.
    NoPassword,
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

/// Puts a further question of the computer to the person (`Verification code:`) and waits for the answer. `None`: there is none.
pub type More<'a> = &'a mut dyn FnMut(&str) -> Option<Zeroizing<String>>;

/// Who checks a password.
pub trait Passwords: Send + Sync + std::fmt::Debug {
    /// Cheap: nobody is asked.
    fn way(&self) -> Way;

    /// Blocking: a wrong password takes seconds, and `more` waits for the person.
    fn check(&self, password: &Zeroizing<String>, more: More<'_>) -> Checked;
}

/// Checks none: the sample runs, and the tests that do not bring their own.
#[derive(Clone, Copy, Debug, Default)]
pub struct Nobody;

impl Passwords for Nobody {
    fn way(&self) -> Way {
        Way::None
    }

    fn check(&self, _password: &Zeroizing<String>, _more: More<'_>) -> Checked {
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

    fn check(&self, password: &Zeroizing<String>, more: More<'_>) -> Checked {
        match pam::check(password, more) {
            Checked::Wrong if has_password() == HasPassword::No => Checked::NotChecked(Cause::NoPassword),
            checked => checked,
        }
    }
}

#[cfg(not(target_os = "linux"))]
impl Passwords for OfTheSystem {
    fn way(&self) -> Way {
        Way::None
    }

    fn check(&self, _password: &Zeroizing<String>, _more: More<'_>) -> Checked {
        Checked::NotChecked(Cause::NoWay)
    }
}

#[cfg(target_os = "linux")]
mod pam;

/// Whether the account that runs this program has a password that somebody could type.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HasPassword {
    Yes,
    /// It is locked, or there is none: whoever uses the account comes in with a key.
    No,
    NotKnown,
}

/// `passwd -S` says it about the own account, and the file it reads belongs to the administrator.
#[cfg(target_os = "linux")]
pub fn has_password() -> HasPassword {
    let said = std::process::Command::new("/usr/bin/passwd").arg("-S").env_clear().env("LC_ALL", "C").stdin(std::process::Stdio::null()).output();
    match said {
        Ok(out) if out.status.success() => status_of(&String::from_utf8_lossy(&out.stdout)),
        Ok(_) | Err(_) => HasPassword::NotKnown,
    }
}

#[cfg(not(target_os = "linux"))]
pub fn has_password() -> HasPassword {
    HasPassword::NotKnown
}

/// The second word of the line: `name P 2026-01-01 0 99999 7 -1`.
#[cfg(any(target_os = "linux", test))]
fn status_of(line: &str) -> HasPassword {
    match line.split_whitespace().nth(1) {
        Some("P" | "PS") => HasPassword::Yes,
        Some("L" | "LK" | "NP") => HasPassword::No,
        Some(_) | None => HasPassword::NotKnown,
    }
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod tests;
