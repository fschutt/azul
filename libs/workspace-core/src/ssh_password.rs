//! A server that has only a password (a fresh machine whose company mailed its root password): the
//! app signs in with the password once, puts the key there and tests a sign-in with the key. After
//! that test, and only then, it offers to turn password sign-in off (a drop-in file of sshd, checked
//! with `sshd -t` and `sshd -T` before it stays, and taken back by the undo).
//!
//! The password is used for that one connection and kept nowhere.

use std::time::Duration;

use crate::{
    limits::Limits,
    ssh::{SshTransport, Target},
    ssh_upgrade::{add_line_script, test_key, test_sign_in},
    words::{Outcome, Words},
};

/// The drop-in file that turns password sign-in off.
pub const DROP_IN: &str = "/etc/ssh/sshd_config.d/00-azlin-no-password.conf";

/// Turns password sign-in off. The lines stand twice in the file, because a block `Match User bob` in another file counts more than a line outside of
/// such blocks. sshd takes the first block that fits, and this file sorts first.
///
/// Answers `AZ-PW=off`, or the reason it did nothing (and left the
/// server as it was): `not-root`, `no-dropin` (sshd reads no `sshd_config.d`), `invalid` (sshd -t
/// refused the file), `reload-failed`, `still-on` (an earlier line of the config wins).
pub const PASSWORD_OFF_SCRIPT: &str = r#"set -u
f=/etc/ssh/sshd_config.d/00-azlin-no-password.conf
if [ "$(id -u)" != 0 ]; then echo 'AZ-PW=not-root'; exit 3; fi
if [ ! -d /etc/ssh/sshd_config.d ] || ! grep -Eiq '^[[:space:]]*Include[[:space:]]+/etc/ssh/sshd_config\.d/' /etc/ssh/sshd_config; then echo 'AZ-PW=no-dropin'; exit 3; fi
SSHD=$(command -v sshd || echo /usr/sbin/sshd)
umask 022
printf '# Written by AzWorkspace: sign-in with a key only.\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nMatch all\n    PasswordAuthentication no\n    KbdInteractiveAuthentication no\n' > "$f.tmp" && mv "$f.tmp" "$f"
if ! "$SSHD" -t >/dev/null 2>&1; then rm -f "$f"; echo 'AZ-PW=invalid'; exit 4; fi
if ! "$SSHD" -T 2>/dev/null | grep -qi '^passwordauthentication no'; then rm -f "$f"; echo 'AZ-PW=still-on'; exit 6; fi
reload() { systemctl reload ssh 2>/dev/null || systemctl reload sshd 2>/dev/null || service ssh reload 2>/dev/null || service sshd reload 2>/dev/null; }
if ! reload >/dev/null 2>&1; then rm -f "$f"; echo 'AZ-PW=reload-failed'; exit 5; fi
echo 'AZ-PW=off'
"#;

/// Takes the drop-in file away again: password sign-in is as the server had it.
pub const PASSWORD_ON_SCRIPT: &str = r#"set -u
f=/etc/ssh/sshd_config.d/00-azlin-no-password.conf
if [ "$(id -u)" != 0 ]; then echo 'AZ-PW=not-root'; exit 3; fi
rm -f "$f"
(systemctl reload ssh 2>/dev/null || systemctl reload sshd 2>/dev/null || service ssh reload 2>/dev/null || service sshd reload 2>/dev/null) >/dev/null 2>&1
echo 'AZ-PW=on'
"#;

fn marker<'a>(stdout: &'a str, name: &str) -> Option<&'a str> {
    stdout.lines().rev().find_map(|l| l.trim().strip_prefix(name))
}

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
    let out = password_ssh.run(target, &add_line_script(public_line)?, wait).map_err(|words| match words.key.as_str() {
        "azworkspace-ssh-auth-failed" => with_target("azworkspace-ssh-password-refused"),
        _ => words,
    })?;
    // a company that mails a root password has it changed at the first sign-in: such a server runs nothing before that
    if [&out.stderr, &out.stdout].iter().any(|text| text.contains("Password change required") || text.contains("password has expired")) {
        return Err(with_target("azworkspace-ssh-password-expired"));
    }
    if !matches!(marker(&out.stdout, "AZ-KEY="), Some("added" | "there")) {
        return Err(Words::new("azworkspace-ssh-key-add-failed").arg("host", target.host.as_str()).arg("code", out.code));
    }
    test_key(key_ssh, target, public_line, limits)
}

/// Turns password sign-in off on the server, after a sign-in with the key worked in the same go.
///
/// # Errors
///
/// The words of the key's test, or `azworkspace-password-off-<reason>`.
pub fn turn_off_password(key_ssh: &dyn SshTransport, target: &Target, limits: &Limits) -> Outcome<()> {
    test_sign_in(key_ssh, target, limits)?;
    let out = key_ssh.run(target, PASSWORD_OFF_SCRIPT, Duration::from_secs(limits.command_seconds))?;
    match marker(&out.stdout, "AZ-PW=") {
        Some("off") => Ok(()),
        Some("not-root") => Err(Words::new("azworkspace-password-off-not-root").arg("host", target.host.as_str())),
        Some("no-dropin") => Err(Words::new("azworkspace-password-off-no-dropin").arg("host", target.host.as_str())),
        Some("invalid") => Err(Words::new("azworkspace-password-off-invalid").arg("host", target.host.as_str())),
        Some("still-on") => Err(Words::new("azworkspace-password-off-still-on").arg("host", target.host.as_str())),
        Some("reload-failed") => Err(Words::new("azworkspace-password-off-reload-failed").arg("host", target.host.as_str())),
        _ => Err(Words::new("azworkspace-password-off-failed").arg("host", target.host.as_str()).arg("code", out.code)),
    }
}

/// Undo: password sign-in as the server had it.
///
/// # Errors
///
/// The words of the connection, or `azworkspace-password-off-failed`.
pub fn turn_on_password(key_ssh: &dyn SshTransport, target: &Target, limits: &Limits) -> Outcome<()> {
    let out = key_ssh.run(target, PASSWORD_ON_SCRIPT, Duration::from_secs(limits.command_seconds))?;
    match marker(&out.stdout, "AZ-PW=") {
        Some("on") => Ok(()),
        Some("not-root") => Err(Words::new("azworkspace-password-off-not-root").arg("host", target.host.as_str())),
        _ => Err(Words::new("azworkspace-password-off-failed").arg("host", target.host.as_str()).arg("code", out.code)),
    }
}

#[cfg(test)]
#[path = "ssh_password_test.rs"]
mod ssh_password_test;
