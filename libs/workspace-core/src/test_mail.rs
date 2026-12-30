//! The test mail of the set-up: the server sends one mail to the new mailbox and looks for it there with the password of the mailbox
//! ([`crate::server_orders::OwnedServer::try_mailbox`]). What it found is a check line. The line is `Ok` only when the mail was found: a mail the
//! server took but that did not arrive in the time is a warning ("not yet"), and a mail the server did not take is a failure.

pub use azlin_root::mail::Tried;

use crate::{
    checks::{Check, Level},
    words::Words,
};

/// What the test mail found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestMail {
    /// The address the mail was sent to.
    pub address: String,
    pub tried: Tried,
}

/// The check line of a test mail.
#[must_use]
pub fn check_of(result: &TestMail) -> Check {
    let line = |level, key: &str| Check::new("test-mail", level, Words::new(key).arg("address", result.address.as_str()));
    let timed = |level, key: &str, seconds: u64| Check::new("test-mail", level, Words::new(key).arg("address", result.address.as_str()).arg("seconds", seconds));
    match result.tried {
        Tried::Arrived { seconds } => timed(Level::Ok, "azworkspace-test-mail-ok", seconds),
        Tried::Late { seconds } => timed(Level::Warn, "azworkspace-test-mail-late", seconds),
        Tried::NotTaken => line(Level::Fail, "azworkspace-test-mail-not-sent"),
        Tried::NotLetIn => line(Level::Fail, "azworkspace-test-mail-not-let-in"),
    }
}

#[cfg(test)]
#[path = "test_mail_test.rs"]
mod test_mail_test;
