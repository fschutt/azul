//! The dialog of the system that asks who sits at the computer. macOS has one that a program can open without a window: Touch ID, or the password
//! of the account. The system draws it and takes the answer: a program of the same account gets no yes out of it.

use std::time::Duration;

/// How a question ended.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Said {
    Yes,
    /// The dialog was closed.
    No,
    /// The finger or the password was a wrong one.
    NotHim,
    NoAnswer,
    /// The system opened none: nobody is signed in at the screen, or the account has no password.
    NotAsked,
}

/// Whether the system has a dialog for a program without a window.
#[must_use]
pub const fn is_on_this_system() -> bool {
    cfg!(target_os = "macos")
}

#[cfg(not(target_os = "macos"))]
pub fn ask(_reason: &str, _patience: Duration) -> Said {
    Said::NotAsked
}

/// Asks, and waits so long. `reason` ends the sentence "AzCI is trying to ...". Blocking.
#[cfg(target_os = "macos")]
pub fn ask(reason: &str, patience: Duration) -> Said {
    use std::sync::mpsc::channel;

    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2_foundation::{NSError, NSString};
    use objc2_local_authentication::{LAContext, LAPolicy};

    // LAPolicyDeviceOwnerAuthentication: a finger, or the password
    let policy = LAPolicy(2);
    // the system throws for an empty one
    let reason = NSString::from_str(if reason.trim().is_empty() { "confirm that you are here" } else { reason });
    let (says, said) = channel();
    let reply = RcBlock::new(move |is_he: Bool, error: *mut NSError| {
        // SAFETY: the system hands over an error that lives as long as the call, or none
        let code = unsafe { error.as_ref() }.map(NSError::code);
        // drop: nobody waits any more
        let _late = says.send(if is_he.as_bool() { Said::Yes } else { of_error(code) });
    });
    // SAFETY: a plain object, used from this thread; the block is copied by the system
    unsafe {
        let context = LAContext::new();
        context.evaluatePolicy_localizedReason_reply(policy, &reason, &reply);
        let answer = said.recv_timeout(patience).unwrap_or(Said::NoAnswer);
        // closes the dialog when it is still there
        context.invalidate();
        answer
    }
}

/// The numbers of `LAError` (LocalAuthentication/LAError.h).
#[cfg(any(target_os = "macos", test))]
const fn of_error(code: Option<isize>) -> Said {
    match code {
        // a wrong finger or password, and too many of them
        Some(-1 | -8) => Said::NotHim,
        // the person, the button for another way, the system, the program
        Some(-2 | -3 | -4 | -9) => Said::No,
        Some(_) | None => Said::NotAsked,
    }
}

#[cfg(test)]
#[path = "dialog_test.rs"]
mod tests;
