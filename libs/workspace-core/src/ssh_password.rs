//! A server that has only a password (a fresh machine whose company mailed its root password): the
//! app signs in with the password once, puts the key there and tests a sign-in with the key. The lock
//! down ([`crate::server_orders`]) turns password sign-in off afterwards.
//!
//! The password is used for that one connection and kept nowhere.

use std::time::Duration;

use crate::{
    limits::Limits,
    ssh::{SshTransport, Target},
    ssh_upgrade::{put_line, test_key, Like, SIGNED_IN_SCRIPT},
    words::{Outcome, Words},
};

/// The first sign-in with the password: puts `public_line` into `authorized_keys`, then signs in
/// with the key (`key_ssh`) to show it works.
///
/// # Errors
///
/// The words of the connection; `azworkspace-ssh-password-refused` when the server did not take the password; `azworkspace-ssh-password-expired`
/// when it wants a new one before it does anything; `azworkspace-ssh-key-add-failed`; or the words of the key's test.
pub fn first_login(password_ssh: &dyn SshTransport, key_ssh: &dyn SshTransport, target: &Target, public_line: &str, limits: &Limits) -> Outcome<()> {
    let wait = Duration::from_secs(limits.command_seconds);
    let with_target = |key: &str| Words::new(key).arg("host", target.host.as_str()).arg("user", target.user.as_str());
    // first a sign-in that changes nothing: its answer has what the server says about the password
    let out = password_ssh.run(target, SIGNED_IN_SCRIPT, wait).map_err(|words| match words.key.as_str() {
        "azworkspace-ssh-auth-failed" => with_target("azworkspace-ssh-password-refused"),
        _ => words,
    })?;
    // a company that mails a root password has it changed at the first sign-in: such a server runs nothing before that
    if [&out.stderr, &out.stdout].iter().any(|text| text.contains("Password change required") || text.contains("password has expired")) {
        return Err(with_target("azworkspace-ssh-password-expired"));
    }
    put_line(password_ssh, target, public_line, Like::NoKey, limits)?;
    test_key(key_ssh, target, public_line, limits)
}

#[cfg(test)]
#[path = "ssh_password_test.rs"]
mod ssh_password_test;
