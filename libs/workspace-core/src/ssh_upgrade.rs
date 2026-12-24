//! The sign-in key of a server moves to the strongest type the server takes.
//!
//! A provider's page and its programming interface take an Ed25519 key, and almost no server takes
//! a post-quantum key today: only OpenSSH 10.6 and newer take `ssh-mldsa44-ed25519`. So a server is
//! added with an Ed25519 key, and the first look at it (the host check) reads its OpenSSH version.
//! When the server takes the hybrid, [`upgrade_to_hybrid`] makes a hybrid key in the key store, puts
//! its public line into the server's `authorized_keys` over the Ed25519 connection, and signs in
//! with the hybrid key alone. Only a sign-in that worked makes it the key of the server; the Ed25519
//! line stays on the server until the person removes it with [`remove_line`], behind a confirmation.
//! A server that cannot take the hybrid keeps Ed25519 and says so in [`auth_check`]: a named
//! exception, never a silent one.

use std::{sync::Arc, time::Duration};

use azul_crypto::registry::SUITE_COMPAT_SSH_MLDSA44_ED25519;

use crate::{
    checks::{Check, Level},
    key_store::KeyStore,
    limits::Limits,
    ssh::{Output, SshTransport, Target},
    ssh_keys::{blob_of_line, generate_in_store_as, is_post_quantum, openssh_takes_hybrid, openssh_version, KeyRef},
    words::{Outcome, Words},
};

/// How long one of the small scripts here may take.
const SCRIPT_SECONDS: u64 = 60;
/// The longest public line a script here takes (a hybrid line is about 1.9 KB).
const LINE_BYTES: usize = 8 * 1024;

/// The base64 key of a public line, checked to be plain base64 so that it can stand in a script.
fn plain_key(line: &str) -> Outcome<String> {
    let invalid = || Words::new("azworkspace-ssh-key-invalid");
    if line.len() > LINE_BYTES {
        return Err(invalid());
    }
    blob_of_line(line)?;
    let key = line.split_whitespace().find(|t| t.len() > 40 && t.starts_with("AAAA")).ok_or_else(invalid)?;
    if key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'=') {
        Ok(key.to_string())
    } else {
        Err(invalid())
    }
}

/// The type and the key of a public line, without its comment: what goes into `authorized_keys`.
fn bare_line(line: &str) -> Outcome<String> {
    let key = plain_key(line)?;
    let kind = line.split_whitespace().next().unwrap_or_default();
    if kind.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'@' || b == b'.') {
        Ok(format!("{kind} {key} azlin-workspace"))
    } else {
        Err(Words::new("azworkspace-ssh-key-invalid"))
    }
}

/// The script that adds `line` to the `authorized_keys` of the user it runs as, once: a line that
/// holds the same key already is left as it is. It prints `AZ-KEY=added` or `AZ-KEY=there`. A file whose last line has no end gets one
/// first: without it the new key would become a part of the line of another one.
///
/// # Errors
///
/// `azworkspace-ssh-key-invalid` for a line that is no public key.
pub fn add_line_script(line: &str) -> Outcome<String> {
    let key = plain_key(line)?;
    let bare = bare_line(line)?;
    Ok(format!(
        "set -eu\numask 077\nF=\"$HOME/.ssh/authorized_keys\"\nmkdir -p \"$HOME/.ssh\"\ntouch \"$F\"\n\
         if awk -v k='{key}' '{{ for (i = 1; i <= NF; i++) if ($i == k) found = 1 }} END {{ exit !found }}' \"$F\"; then echo 'AZ-KEY=there'; exit 0; fi\n\
         if [ -s \"$F\" ] && [ -n \"$(tail -c 1 \"$F\")\" ]; then echo >> \"$F\"; fi\n\
         printf '%s\\n' '{bare}' >> \"$F\"\necho 'AZ-KEY=added'\n"
    ))
}

/// The script that removes every line that holds the key of `old` from `authorized_keys`, only when
/// a line with the key of `keep` is there (so the server never ends without the key that signed
/// in). It prints `AZ-KEY=removed`, or changes nothing and prints `AZ-KEY=keep-missing` (exit 3), `AZ-KEY=one-line` (exit 4: one line holds
/// both keys, and only one of them can be the key of that line) or `AZ-KEY=not-written` (exit 5: the new file has not all of it).
///
/// # Errors
///
/// `azworkspace-ssh-key-invalid` for a line that is no public key.
pub fn remove_line_script(old: &str, keep: &str) -> Outcome<String> {
    let old = plain_key(old)?;
    let keep = plain_key(keep)?;
    if old == keep {
        return Err(Words::new("azworkspace-ssh-key-invalid"));
    }
    Ok(format!(
        "set -eu\numask 077\nF=\"$HOME/.ssh/authorized_keys\"\n\
         awk -v k='{keep}' '{{ for (i = 1; i <= NF; i++) if ($i == k) found = 1 }} END {{ exit !found }}' \"$F\" || {{ echo 'AZ-KEY=keep-missing'; exit 3; }}\n\
         if awk -v k='{keep}' -v o='{old}' '{{ a = 0; b = 0; for (i = 1; i <= NF; i++) {{ if ($i == k) a = 1; if ($i == o) b = 1 }}; if (a && b) both = 1 }} END {{ exit !both }}' \"$F\"; then echo 'AZ-KEY=one-line'; exit 4; fi\n\
         T=\"$F.azlin-$$\"\ntrap 'rm -f \"$T\"' 0\n\
         awk -v k='{old}' '{{ for (i = 1; i <= NF; i++) if ($i == k) next; print }}' \"$F\" > \"$T\" || {{ echo 'AZ-KEY=not-written'; exit 5; }}\n\
         awk -v k='{keep}' '{{ for (i = 1; i <= NF; i++) if ($i == k) found = 1 }} END {{ exit !found }}' \"$T\" || {{ echo 'AZ-KEY=not-written'; exit 5; }}\n\
         if [ -L \"$F\" ]; then cat \"$T\" > \"$F\"; else mv -f \"$T\" \"$F\"; fi\necho 'AZ-KEY=removed'\n"
    ))
}

/// The script of a sign-in test: it changes nothing.
pub const SIGNED_IN_SCRIPT: &str = "echo 'AZ-SIGNED-IN=1'\n";

fn timeout(limits: &Limits) -> Duration {
    Duration::from_secs(SCRIPT_SECONDS.min(limits.command_seconds.max(1)))
}

/// Signs in with the transport of a key and runs [`SIGNED_IN_SCRIPT`]. The config of ssh may have let another key in: when this very key must
/// work, it is [`test_key`].
///
/// # Errors
///
/// The words of the transport, or `azworkspace-ssh-key-test-failed` when the server answered
/// something else.
pub fn test_sign_in(ssh: &dyn SshTransport, target: &Target, limits: &Limits) -> Outcome<()> {
    signed_in(ssh, target, limits).map(|_| ())
}

/// Signs in, and the key that the server let in is the one of the public line `line`.
///
/// # Errors
///
/// As [`test_sign_in`], and `azworkspace-ssh-key-test-failed` when another key was let in or the transport cannot say which.
pub fn test_key(ssh: &dyn SshTransport, target: &Target, line: &str, limits: &Limits) -> Outcome<()> {
    let output = signed_in(ssh, target, limits)?;
    if output.let_in.is_of(line) {
        Ok(())
    } else {
        Err(Words::new("azworkspace-ssh-key-test-failed").arg("host", &target.host).arg("code", output.code))
    }
}

fn signed_in(ssh: &dyn SshTransport, target: &Target, limits: &Limits) -> Outcome<Output> {
    let output = ssh.run(target, SIGNED_IN_SCRIPT, timeout(limits))?;
    if is_signed_in(&output) {
        Ok(output)
    } else {
        Err(Words::new("azworkspace-ssh-key-test-failed").arg("host", &target.host).arg("code", output.code))
    }
}

/// Whether [`SIGNED_IN_SCRIPT`] ran.
pub(crate) fn is_signed_in(output: &Output) -> bool {
    output.code == 0 && output.stdout.lines().any(|line| line.trim() == "AZ-SIGNED-IN=1")
}

/// Puts the public line of a key into the `authorized_keys` of the user that `ssh` signs in as. A line that is there already stays as it is.
///
/// # Errors
///
/// `azworkspace-ssh-key-invalid` for a line that is no public key, the words of the transport, or `azworkspace-ssh-key-add-failed`.
pub fn put_line(ssh: &dyn SshTransport, target: &Target, line: &str, limits: &Limits) -> Outcome<()> {
    let added = ssh.run(target, &add_line_script(line)?, timeout(limits))?;
    if added.code == 0 && added.stdout.contains("AZ-KEY=") {
        Ok(())
    } else {
        Err(Words::new("azworkspace-ssh-key-add-failed").arg("host", &target.host).arg("code", added.code))
    }
}

/// Moves the sign-in of a server to a new hybrid key: made in `store`, its line added over `old`
/// (the transport of the key the server has now), then a sign-in with the new key alone through
/// `connect`. The new key is returned only when that sign-in worked; on any failure the new key is
/// taken out of the store again (and its line out of the server when it got there), and the server
/// keeps the key it had.
///
/// # Errors
///
/// The server does not take the hybrid (`azworkspace-ssh-hybrid-not-taken`), the key cannot be made
/// or kept, a script fails, or the sign-in with the new key fails.
pub fn upgrade_to_hybrid(
    old: &dyn SshTransport,
    target: &Target,
    current: &KeyRef,
    store: &dyn KeyStore,
    connect: &dyn Fn(&KeyRef) -> Outcome<Arc<dyn SshTransport>>,
    limits: &Limits,
) -> Outcome<KeyRef> {
    let new = generate_in_store_as(store, &format!("{}-pq", current.label), SUITE_COMPAT_SSH_MLDSA44_ED25519)?;
    let undo_store = |words: Words| {
        let _ = new.store_name().map(|name| store.remove(&name));
        words
    };
    let line = new.public_line.clone().ok_or_else(|| undo_store(Words::new("azworkspace-ssh-key-invalid")))?;
    put_line(old, target, &line, limits).map_err(undo_store)?;
    let tested = connect(&new).and_then(|ssh| test_key(ssh.as_ref(), target, &line, limits));
    match tested {
        Ok(()) => Ok(new),
        Err(words) => {
            // the line of a key that does not sign in goes again; the old key still signs in
            if let Ok(script) = remove_line_script(&line, current.public_line.as_deref().unwrap_or_default()) {
                let _ = old.run(target, &script, timeout(limits));
            }
            Err(undo_store(Words::new("azworkspace-ssh-hybrid-not-taken").arg("host", &target.host).arg("reason", &words.key)))
        }
    }
}

/// Removes the line of `old` from the server, signed in with `keep` (the transport of the key that
/// stays). The person confirmed it on the screen; the script refuses when the line of `keep` is
/// not there.
///
/// # Errors
///
/// The words of the transport, or `azworkspace-ssh-key-remove-failed`.
pub fn remove_line(keep_ssh: &dyn SshTransport, target: &Target, old: &KeyRef, keep: &KeyRef, limits: &Limits) -> Outcome<()> {
    let (Some(old_line), Some(keep_line)) = (old.public_line.as_deref(), keep.public_line.as_deref()) else {
        return Err(Words::new("azworkspace-ssh-key-invalid"));
    };
    let output = keep_ssh.run(target, &remove_line_script(old_line, keep_line)?, timeout(limits))?;
    if output.code == 0 && output.stdout.contains("AZ-KEY=removed") {
        Ok(())
    } else {
        Err(Words::new("azworkspace-ssh-key-remove-failed").arg("host", &target.host).arg("code", output.code))
    }
}

/// What the sign-in key of a server is, as a line of its checks: the hybrid (fine), Ed25519 on a
/// server that cannot take more (a named exception, a line of its own on every look: the server's
/// OpenSSH is older than 10.6), or Ed25519 on a server that could take the hybrid (a warning). `openssh` is what the host check read.
#[must_use]
pub fn auth_check(key: &KeyRef, openssh: &str) -> Check {
    let version = openssh_version(openssh).map_or_else(String::new, |(major, minor)| format!("{major}.{minor}"));
    if is_post_quantum(&key.algorithm) {
        return Check::new("auth-key", Level::Ok, Words::new("azworkspace-check-auth-hybrid").arg("type", &key.algorithm));
    }
    if version.is_empty() {
        return Check::new("auth-key", Level::Ok, Words::new("azworkspace-check-auth-unknown").arg("type", &key.algorithm));
    }
    if openssh_takes_hybrid(openssh) {
        Check::new("auth-key", Level::Warn, Words::new("azworkspace-check-auth-can-upgrade").arg("type", &key.algorithm).arg("version", version))
    } else {
        // the named exception: shown on every look, and not a warning, since nothing on this side can do better
        Check::new("auth-key-classical", Level::Ok, Words::new("azworkspace-check-auth-classical").arg("type", &key.algorithm).arg("version", version))
    }
}

#[cfg(test)]
#[path = "ssh_upgrade_test.rs"]
mod ssh_upgrade_test;
