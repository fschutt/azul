//! The host key of a server the app orders, known before the first connection.
//!
//! A server that the user adds by hand shows its key on the first connection, and the user
//! compares the fingerprint. A server the app orders needs no such question: the app makes an
//! Ed25519 host key, sends it in the order as cloud-init user data ([`user_data`]), and writes its
//! public half into the journal before the billed call. The first connection then has to show
//! exactly that key ([`first_contact`]); any other key is a changed key, and the app does not
//! connect.
//!
//! The provider has seen the private half of that key, and its metadata service serves it to the
//! server for as long as the server lives. So in the first session the server makes a new host
//! key of its own, which never leaves it ([`rotate`], [`ROTATE_SCRIPT`]). The app pins the new
//! key, checks that the server shows it, and only then forgets the key of the order.
//!
//! Only the public halves are kept: in the journal, in `known_hosts` and in the workspace. The
//! private half lives in the order's [`Secret`] and is wiped with it.

use std::{fs, path::Path, time::Duration};

use zeroize::Zeroizing;

use crate::{
    limits::Limits,
    ssh::{known_host_name, pin, pinned_fingerprints, HostKey, HostTrust, SshTransport, Target},
    ssh_keys::{self, blob_of_line, fingerprint, write_private_file},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// The comment of the host key the app makes for an order.
// in two parts: the check of the words takes a whole `azworkspace-...` text for a key of the resources
pub const ORDER_HOST_KEY_COMMENT: &str = concat!("azworkspace", "-order");
/// The algorithm of that key: every cloud image's OpenSSH takes it.
pub const ORDER_HOST_KEY_ALGORITHM: &str = "ssh-ed25519";
/// The mark before the new public key in the output of [`ROTATE_SCRIPT`].
pub const NEW_HOST_KEY_MARK: &str = "AZ-NEW-HOST-KEY";
/// How long the rotation may run on the server.
pub const ROTATE_TIMEOUT_SECS: u64 = 60;
/// How often the server's key is read after the rotation, and how many seconds apart: sshd takes
/// the new key when it has reloaded.
pub const ROTATE_LOOKS: u32 = 5;
pub const ROTATE_LOOK_EVERY_SECS: u64 = 2;

/// The host key of one order: the public line for the journal, the cloud-init text for the
/// provider. The private half is only in [`HostKeySeed::user_data`].
pub struct HostKeySeed {
    public_line: String,
    fingerprint: String,
    user_data: Secret,
}

impl std::fmt::Debug for HostKeySeed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostKeySeed").field("public_line", &self.public_line).field("fingerprint", &self.fingerprint).finish_non_exhaustive()
    }
}

impl HostKeySeed {
    /// `ssh-ed25519 AAAA... azworkspace-order`: what the journal keeps and the first connection
    /// has to show.
    #[must_use]
    pub fn public_line(&self) -> &str {
        &self.public_line
    }

    /// `SHA256:...` of the key.
    #[must_use]
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// The cloud-config the order carries. A secret: it holds the private half.
    #[must_use]
    pub fn user_data(&self) -> &Secret {
        &self.user_data
    }
}

/// Makes the host key of one order and its cloud-config.
///
/// # Errors
///
/// `azworkspace-ssh-random-failed` when the system has no random numbers.
pub fn host_key_seed() -> Outcome<HostKeySeed> {
    let mut pair = ssh_keys::generate(ORDER_HOST_KEY_COMMENT)?;
    let private = Zeroizing::new(std::mem::take(&mut pair.private_pem));
    let user_data = Secret::from_string(cloud_config(&private, &pair.public_line));
    Ok(HostKeySeed { public_line: pair.public_line.clone(), fingerprint: pair.fingerprint.clone(), user_data })
}

/// The cloud-config that makes `private` the server's only host key: the image's keys are
/// deleted, none is generated, and the two given ones are written (cloud-init's `cc_ssh`).
fn cloud_config(private: &str, public_line: &str) -> String {
    let mut text = String::with_capacity(private.len() + public_line.len() + 160);
    text.push_str("#cloud-config\nssh_deletekeys: true\nssh_genkeytypes: []\nssh_keys:\n  ed25519_private: |\n");
    for line in private.lines() {
        text.push_str("    ");
        text.push_str(line);
        text.push('\n');
    }
    text.push_str("  ed25519_public: ");
    text.push_str(public_line.trim());
    text.push('\n');
    text
}

/// The `known_hosts` line of `public_line` for `host:port`.
///
/// # Errors
///
/// `azworkspace-ssh-key-invalid` when the line holds no key.
pub fn host_key_of(host: &str, port: u16, public_line: &str) -> Outcome<HostKey> {
    let blob = blob_of_line(public_line)?;
    let algorithm = public_line.split_whitespace().next().unwrap_or_default().to_string();
    let encoded = public_line.split_whitespace().nth(1).unwrap_or_default();
    Ok(HostKey { line: format!("{} {algorithm} {encoded}", known_host_name(host, port)), algorithm, fingerprint: fingerprint(&blob) })
}

/// The first connection to a server of an order: it has to show the key of the order
/// (`expected`, the public line from the journal). That key is pinned then, and the answer is
/// [`HostTrust::Pinned`]. A key pinned before is taken as [`check_host_key`](crate::ssh::check_host_key)
/// takes it. Any other key is [`HostTrust::Changed`]: never pinned, never asked about as new.
///
/// # Errors
///
/// The server cannot be reached, the expected line holds no key, or `known_hosts` cannot be written.
pub fn first_contact(ssh: &dyn SshTransport, known_hosts: &Path, host: &str, port: u16, expected: &str) -> Outcome<HostTrust> {
    let want = host_key_of(host, port, expected)?;
    let seen = ssh.scan_host_key(host, port)?;
    let pinned = pinned_fingerprints(known_hosts, host, port);
    if pinned.contains(&seen.fingerprint) {
        return Ok(HostTrust::Pinned { fingerprint: seen.fingerprint });
    }
    if !pinned.is_empty() || seen.algorithm != want.algorithm || blob_of_line(&seen.line).ok() != blob_of_line(&want.line).ok() {
        let mut named = pinned;
        named.push(want.fingerprint);
        return Ok(HostTrust::Changed { pinned: named, seen });
    }
    pin(known_hosts, &want)?;
    Ok(HostTrust::Pinned { fingerprint: want.fingerprint })
}

/// What runs on the server in the first session: a new Ed25519 host key, made there, takes the
/// place of the order's; cloud-init's stored copies of the user data are removed; the new public
/// key is printed after [`NEW_HOST_KEY_MARK`]; sshd reloads (the open session stays). Runs as root.
pub const ROTATE_SCRIPT: &str = r#"set -eu
umask 077
k=/etc/ssh/ssh_host_ed25519_key
rm -f "$k.az-new" "$k.az-new.pub"
ssh-keygen -q -t ed25519 -N '' -C '' -f "$k.az-new" < /dev/null
chmod 600 "$k.az-new"
chmod 644 "$k.az-new.pub"
mv -f "$k.az-new" "$k"
mv -f "$k.az-new.pub" "$k.pub"
rm -f /var/lib/cloud/instance/user-data.txt /var/lib/cloud/instance/user-data.txt.i /run/cloud-init/instance-data-sensitive.json
sshd -t
echo "AZ-NEW-HOST-KEY $(cat "$k.pub")"
systemctl reload ssh 2> /dev/null || systemctl reload sshd 2> /dev/null || kill -HUP "$(cat /run/sshd.pid)"
"#;

/// The new public line in the output of [`ROTATE_SCRIPT`]: one Ed25519 key after the mark.
///
/// # Errors
///
/// `azworkspace-ssh-host-rotate-failed` when the output holds no such line.
pub fn new_host_key_in(stdout: &str) -> Outcome<String> {
    let failed = || Words::new("azworkspace-ssh-host-rotate-failed");
    let mut lines = stdout.lines().filter_map(|l| l.trim().strip_prefix(NEW_HOST_KEY_MARK)).map(str::trim);
    let line = lines.next().ok_or_else(failed)?;
    if lines.next().is_some() || line.len() > 512 || !line.starts_with(ORDER_HOST_KEY_ALGORITHM) || blob_of_line(line).is_err() {
        return Err(failed());
    }
    Ok(line.to_string())
}

/// Removes every line of `host:port` from `known_hosts` but the one of `keep`. Lines of other
/// hosts stay as they are.
///
/// # Errors
///
/// `azworkspace-ssh-key-write-failed` when the file cannot be written.
pub fn unpin_others(known_hosts: &Path, host: &str, port: u16, keep: &HostKey) -> Outcome<()> {
    let failed = || Words::new("azworkspace-ssh-key-write-failed").arg("folder", known_hosts.display());
    let name = known_host_name(host, port);
    let keep_blob = blob_of_line(&keep.line)?;
    let text = fs::read_to_string(known_hosts).map_err(|_| failed())?;
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let of_host = line.split_whitespace().next().is_some_and(|hosts| hosts.split(',').any(|h| h == name));
        if of_host && blob_of_line(line).ok().as_ref() != Some(&keep_blob) {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    let dir = known_hosts.parent().ok_or_else(failed)?;
    let stem = known_hosts.file_stem().and_then(|s| s.to_str()).ok_or_else(failed)?;
    let temporary = write_private_file(dir, &format!("{stem}-new"), "tmp", out.as_bytes())?;
    fs::rename(&temporary, known_hosts).map_err(|_| failed())
}

/// The first session of a server of an order: the server makes its own host key, the app pins
/// it, reads the key the server shows, and when it is the new one forgets every other key of the
/// server. When the server still shows the old key both stay pinned and the answer is an error:
/// the next session tries again. `wait` sleeps between the looks (a test passes one that does not).
///
/// # Errors
///
/// `azworkspace-ssh-host-rotate-failed` when the script fails or the server does not show the new
/// key; the errors of the connection and of `known_hosts`.
pub fn rotate(ssh: &dyn SshTransport, target: &Target, limits: &Limits, wait: &dyn Fn(Duration)) -> Outcome<HostKey> {
    crate::ssh::validate(target, limits)?;
    let failed = || Words::new("azworkspace-ssh-host-rotate-failed");
    let output = ssh.run(target, ROTATE_SCRIPT, Duration::from_secs(ROTATE_TIMEOUT_SECS))?;
    if output.code != 0 {
        return Err(failed());
    }
    let line = new_host_key_in(&output.stdout)?;
    let new = host_key_of(&target.host, target.port, &line)?;
    pin(&target.known_hosts, &new)?;
    for look in 0..ROTATE_LOOKS {
        if look > 0 {
            wait(Duration::from_secs(ROTATE_LOOK_EVERY_SECS));
        }
        if let Ok(seen) = ssh.scan_host_key(&target.host, target.port) {
            if seen.fingerprint == new.fingerprint {
                unpin_others(&target.known_hosts, &target.host, target.port, &new)?;
                return Ok(new);
            }
        }
    }
    Err(failed())
}

#[cfg(test)]
#[path = "cloud_init_test.rs"]
mod cloud_init_test;
