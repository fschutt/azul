//! The dialog of the system that asks who sits at the computer. macOS has one that a program can open without a window: Touch ID, or the password
//! of the account. The system draws it and takes the answer: a program of the same account gets no yes out of it.
//!
//! It shows a few lines, so a longer question has pages before it ([`crate::pages`]), each in an alert of the system with the buttons No and Next.

use std::time::Duration;

use crate::pages::Pages;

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
pub fn ask(_question: &Pages, _patience: Duration) -> Said {
    Said::NotAsked
}

/// Shows the pages and asks on the last one. It waits so long on each. The question ends the sentence "AzCI is trying to ...". Blocking.
#[cfg(target_os = "macos")]
pub fn ask(question: &Pages, patience: Duration) -> Said {
    question.turn(&mut |page| alert::show(page, patience), &mut |reason| confirm(reason, patience))
}

/// One page of a question in an alert that the system draws for a program without a window.
#[cfg(target_os = "macos")]
mod alert {
    use std::{ffi::c_void, ptr, time::Duration};

    use objc2::rc::Retained;
    use objc2_foundation::NSString;

    use crate::pages::{Page, Turned};

    /// CoreFoundation/CFUserNotification.h: an alert without a sign of its own.
    const PLAIN: usize = 3;
    /// The two bits of the answer that name the button.
    const BUTTON: usize = 3;
    const DEFAULT: usize = 0;
    const ALTERNATE: usize = 1;

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        #[allow(clippy::too_many_arguments)]
        fn CFUserNotificationDisplayAlert(
            timeout: f64, flags: usize, icon: *const c_void, sound: *const c_void, localization: *const c_void, header: *const c_void, message: *const c_void,
            default_button: *const c_void, alternate_button: *const c_void, other_button: *const c_void, answer: *mut usize,
        ) -> i32;
    }

    pub fn show(page: &Page, patience: Duration) -> Turned {
        let header = NSString::from_str(&format!("AzCI asks for your yes: {} of {}", page.number, page.of));
        // the default button is the one that Return presses: what somebody types elsewhere at this moment turns no page
        let (message, no, next) = (NSString::from_str(&page.text), NSString::from_str("No"), NSString::from_str("Next"));
        let text = |of: &Retained<NSString>| Retained::as_ptr(of).cast::<c_void>();
        let (none, mut answer) = (ptr::null(), 0);
        // SAFETY: an NSString is a CFString. The texts and the answer live until the call returns, and the system takes nulls for the rest.
        let failed = unsafe { CFUserNotificationDisplayAlert(patience.as_secs_f64(), PLAIN, none, none, none, text(&header), text(&message), text(&no), text(&next), none, &raw mut answer) };
        match (failed, answer & BUTTON) {
            (0, DEFAULT) => Turned::No,
            (0, ALTERNATE) => Turned::Next,
            // it was taken away because the time is over
            (0, _) => Turned::NoAnswer,
            _ => Turned::NotShown,
        }
    }
}

#[cfg(target_os = "macos")]
fn confirm(reason: &str, patience: Duration) -> Said {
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
