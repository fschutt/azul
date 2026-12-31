//! The server side of `install` and `connect`: one login on one server through the SSH layer of the
//! Workspace app. Nothing here is written a second time: the transport runs a script on the standard input
//! of `sh -s` (so no secret is in any argument list), pins the host key before the first command, and
//! refuses a key that changed.
//!
//! The scripts answer in lines `NAME=value`; the last line of a script that changes something is
//! `AZ-STATE=changed` or `AZ-STATE=unchanged`, and a script that fails says `AZ-ERROR=word` on its error
//! output and exits with a number.

use std::{io::IsTerminal, path::Path, time::Duration};

use azdrive_cli::tools::exit::{self, Failure};
use azworkspace_core::{
    limits::Limits as SshLimits,
    ssh::{self, check_host_key, HostKey, HostTrust, Output, SshTransport, Target},
    stalwart_plan::{parse_state, values, StepState},
    words::Words,
};

use crate::{home::Home, outcome};

/// How long one script may run.
pub const SCRIPT_SECONDS: u64 = 300;
/// How long the copy of the program may take.
pub const COPY_SECONDS: u64 = 600;

/// What went wrong with the connection, in a sentence.
#[must_use]
pub fn describe(words: &Words) -> String {
    let get = |name: &str| words.get(name).unwrap_or("?").to_string();
    match words.key.as_str() {
        "azworkspace-ssh-kex-refused" => format!("{} offers no post-quantum key exchange (it offers: {}). Update its OpenSSH (9.0 or later), or reach it with a classical exchange on purpose: give --allow-classical-kex", get("host"), get("offer")),
        "azworkspace-ssh-local-no-pq-kex" => "the ssh of this computer knows no post-quantum key exchange (mlkem768x25519-sha256 or sntrup761x25519-sha512). Update OpenSSH (9.0 or later), or give --allow-classical-kex".to_string(),
        "azworkspace-ssh-auth-failed" => format!("{} refused the key for {}. Check the key file, and that its public half is in ~/.ssh/authorized_keys of {}", get("host"), get("user"), get("user")),
        "azworkspace-ssh-only-orders" => format!("{} runs no scripts for this key: it opens only azlin-root there. An owner of the server lets it open a shell in AzWorkspace", get("host")),
        "azworkspace-ssh-host-key-changed" => format!("the host key of {} is not the one that was confirmed (the confirmed keys are in {}). No data was sent. If the server was set up again, take its line out of that file and run the command again", get("host"), get("known_hosts")),
        "azworkspace-ssh-refused" => format!("{} refused the connection: nothing listens for ssh on that port", get("host")),
        "azworkspace-ssh-unreachable" => format!("{} did not answer", get("host")),
        "azworkspace-ssh-no-such-host" => format!("the name {} is not known", get("host")),
        "azworkspace-ssh-key-unusable" => "the key file cannot be used: it is not a private key, or its mode is too open (chmod 600)".to_string(),
        "azworkspace-ssh-timeout" => format!("{} took too long", get("host")),
        "azworkspace-ssh-no-client" => "this computer has no ssh, scp and ssh-keyscan to run".to_string(),
        "azworkspace-ssh-copy-failed" => format!("copying the program to {} failed", get("host")),
        "azworkspace-ssh-copy-unsupported" => "this connection cannot copy a file".to_string(),
        "azworkspace-ssh-host-invalid" => "the host is not a name or an address that ssh takes".to_string(),
        "azworkspace-ssh-user-invalid" => "the user is not a name that ssh takes".to_string(),
        "azworkspace-ssh-port-invalid" => "the ssh port is not from 1 to 65535".to_string(),
        "azworkspace-ssh-key-write-failed" => format!("the known_hosts file in {} cannot be written", get("folder")),
        "azworkspace-ssh-known-hosts-unread" => format!("the known servers in {} cannot be read: {}", get("file"), get("why")),
        "azworkspace-ssh-failed" => format!("ssh to {} as {} failed", get("host"), get("user")),
        "azproxy-key-in-store" => "the key of this server is kept in the key store of AzWorkspace, and this program reads a key from a file. Use AzWorkspace for this server, or install it again with --key FILE".to_string(),
        _ => words.to_string(),
    }
}

/// The failure for a connection that did not work.
#[must_use]
pub fn failure_of(words: &Words) -> Failure {
    let (code, status) = match words.key.as_str() {
        "azworkspace-ssh-auth-failed" | "azworkspace-ssh-host-key-changed" => ("ssh-denied", exit::DENIED),
        "azworkspace-ssh-refused" | "azworkspace-ssh-unreachable" | "azworkspace-ssh-no-such-host" => (outcome::SSH_UNREACHABLE, exit::TRY_LATER),
        // The time ran out, or ssh ended without a reason that it knows: a script may be at work on the server, or be done.
        "azworkspace-ssh-timeout" | "azworkspace-ssh-failed" => (outcome::SSH_LOST, exit::TRY_LATER),
        "azproxy-key-in-store" => ("key-in-store", exit::REFUSED),
        "azworkspace-ssh-kex-refused" | "azworkspace-ssh-local-no-pq-kex" => ("ssh-kex", exit::REFUSED),
        "azworkspace-ssh-only-orders" => ("ssh-only-orders", exit::REFUSED),
        "azworkspace-ssh-key-unusable" | "azworkspace-ssh-host-invalid" | "azworkspace-ssh-user-invalid" | "azworkspace-ssh-port-invalid" | "azworkspace-ssh-no-client" => ("ssh-config", exit::CONFIG),
        _ => ("ssh-failed", exit::FAILED),
    };
    Failure::new(status, code, describe(words))
}

/// What a script said last.
fn last_words(output: &Output) -> String {
    let lines: Vec<&str> = output.stderr.lines().rev().take(3).collect::<Vec<_>>().into_iter().rev().map(|line| line.strip_prefix("azproxy: ").unwrap_or(line)).collect();
    if lines.is_empty() { "the server could not do it now".to_string() } else { lines.join(" / ") }
}

/// The sentence for a script that ended with an error.
#[must_use]
pub fn script_failure(output: &Output, step: &str) -> Failure {
    let word = output.stderr.lines().find_map(|line| line.strip_prefix("AZ-ERROR=")).unwrap_or("");
    let (code, why) = match word {
        "not-installed" => ("not-installed", "azproxy is not installed on the server: run azproxy install first".to_string()),
        "checksum" => ("checksum", "the program that arrived is not the one that was sent (its checksum differs)".to_string()),
        "binary-does-not-run" => ("binary-does-not-run", "the program does not run on the server (wrong CPU or a missing system library)".to_string()),
        "busy" => ("server-busy", "another install or update runs on the server".to_string()),
        "disk" => ("disk", "the program could not be written on the server (is its disk full?): nothing was changed".to_string()),
        "no-sudo" => ("no-sudo", "the user is not root and sudo asks for a password: the install needs root, or sudo without a password".to_string()),
        "stop" => ("stop-failed", "the service could not be stopped (systemctl disable --now failed)".to_string()),
        "trust" => ("trust", "the proxy could not take the public control key of this computer (azproxy trust failed on the server)".to_string()),
        "no-certificate" => ("no-certificate", "the server has no certificate for the site to give".to_string()),
        "on-acme" => ("certificate-on-acme", "the site is kept by ACME there, and this certificate is its own issuer: the authority's would take its place at once. Take the site off ACME first (azproxy acme off HOST)".to_string()),
        "no-dns-token" => ("no-dns-token", "the server has no token to write the DNS record of the proof with: --dns-01 cloudflare --token - < FILE gives one to every server".to_string()),
        "site-needed" => ("site-needed", "the proxy has no site yet, or has more than one: say which with --site HOST (azproxy status --proxy NAME lists the sites)".to_string()),
        "link" => {
            let path = output.stderr.lines().find_map(|line| line.strip_prefix("AZ-LINK=")).unwrap_or("a folder");
            ("link", format!("{path} on the server is a link, and a folder of the proxy is never a link: the service user made it, or something else did. Look at it on the server (ls -ld {path}), and take the link away if it is not yours"))
        }
        "sites-unread" => ("sites-unread", "the folder of the websites is on the server, and the user of the proxy cannot read it".to_string()),
        "lists-unread" => ("lists-unread", "the server list of the network is on the server, and the user of the proxy cannot read it, so nobody knows in which network the server is".to_string()),
        "now-unread" => ("now-unread", "the server does not say which network it is in: the link \"now\" in the folder of its azproxy is not there or names no folder of a network, so nothing was changed. A server that was installed with an older azproxy has no such link: install it anew".to_string()),
        "moved-meanwhile" => ("moved-meanwhile", "the server was moved to another network while the command ran: run it again".to_string()),
        "sites-full" => ("sites-full", format!("the proxy serves {} sites already, the most it takes (setting sites): take one away first", crate::limits::Limits::default().sites)),
        other if !other.is_empty() => ("script", format!("the script said {other}")),
        // The azproxy of the server says that it can be tried again: nobody knows more than that.
        _ if output.code == exit::TRY_LATER => return Failure::new(exit::TRY_LATER, "no-answer", format!("{step}: {}", last_words(output))),
        _ => {
            let tail: Vec<&str> = output.stderr.lines().rev().take(3).collect::<Vec<_>>().into_iter().rev().collect();
            ("script", format!("the script ended with status {}{}", output.code, if tail.is_empty() { String::new() } else { format!(": {}", tail.join(" / ")) }))
        }
    };
    Failure::new(exit::FAILED, code, format!("{step}: {why}"))
}

/// The lines of a script that set `SUDO` and `AS` for a service of the system that runs as `user` (see
/// [`crate::unit::system_privilege`]; a script for a proxy reads them from [`crate::unit::Instance::privilege`]).
#[must_use]
pub fn privilege_line(user: &str) -> String {
    crate::unit::system_privilege(user)
}

/// The shell functions for what a script does inside the folder of the proxy (`ROOT`); each runs as `AS`.
/// `az_dir DIR...` makes the folders that are not there (mode 0700). One that is there stays as it is: `sites`, the folder of a site and its
/// `versions` let the group of the app runner through, and to close them takes the files away from an app that runs. `az_put MODE FILE` makes FILE from the standard input, whole or not at all, with mode
/// MODE. `az_rm FILE...` takes files away.
pub static FILE_FUNCTIONS: &str = "az_dir() { $AS sh -ec 'for D; do [ -d \"$D\" ] || install -d -m 0700 -- \"$D\"; done' sh \"$@\"; }\n\
az_put() { $AS sh -c 'umask 077; cat > \"$2.part\" && chmod \"$1\" \"$2.part\" && mv -f -- \"$2.part\" \"$2\"' sh \"$1\" \"$2\"; }\n\
az_rm() { $AS rm -f -- \"$@\"; }\n";

/// The lines of a script that set `ROOM` to the folder of the network that the server at `ROOT` is in ([`crate::store::rooms`]). The link `now` is read once, as
/// the user of the service, and its text has to be the name of such a folder: a script that runs as root never opens a path through a link that the service can
/// change. The script stays in this folder to its end, and `az_stays` ends it (`AZ-ERROR=moved-meanwhile`, status 52) when the owner moved the server meanwhile.
pub static ROOM: &str = r#"ROOM_NAME=$($AS readlink "$ROOT/now" 2>/dev/null) || ROOM_NAME=''
case "$ROOM_NAME" in *[!a-z0-9./-]*) ROOM_NAME='' ;; esac
if ! printf '%s\n' "$ROOM_NAME" | grep -qxE 'networks/(local-)?[0-9a-f]{32}\.[1-9][0-9]{0,19}'; then echo 'AZ-ERROR=now-unread' >&2; exit 51; fi
ROOM="$ROOT/$ROOM_NAME"
for P in "$ROOT" "$ROOT/networks" "$ROOM"; do
  if $SUDO test -L "$P"; then echo "AZ-LINK=$P" >&2; echo 'AZ-ERROR=link' >&2; exit 46; fi
done
az_stays() { if [ "$($AS readlink "$ROOT/now" 2>/dev/null)" != "$ROOM_NAME" ]; then echo 'AZ-ERROR=moved-meanwhile' >&2; exit 52; fi; }
"#;

/// [`ROOM`] for a script that also looks at a server on which azproxy never ran: `ROOM` is a folder that is not there then.
#[must_use]
pub fn room_if_any() -> String {
    format!("if $SUDO test -e \"$ROOT/bridge.key\" || $SUDO test -e \"$ROOT/networks\" || $SUDO test -L \"$ROOT/now\"; then\n{ROOM}else ROOM=\"$ROOT/none\"; fi\n")
}

/// The shell that prints the hosts of all sites that the server at `ROOT` may answer for, one for each line: the ones of its network and the ones of the networks
/// before it, whose copies answer until the site is published again.
pub static HOSTS: &str = r#"$AS sh -c 'ls -1 "$1"/networks/*/sites 2>/dev/null' sh "$ROOT" | grep -E '^[a-z0-9][a-z0-9.-]*$' | sort -u"#;

/// The shell that stops a script (`AZ-ERROR=link`, status 46) when one of the folders `paths` (words of the shell, for example
/// `\"$ROOT\"`) is a link. The test is made as `SUDO`, so a folder that only the service user can enter is looked at too.
#[must_use]
pub fn link_guard(paths: &str) -> String {
    format!("for P in {paths}; do\n  if $SUDO test -L \"$P\"; then echo \"AZ-LINK=$P\" >&2; echo 'AZ-ERROR=link' >&2; exit 46; fi\ndone\n")
}

/// The lines of a script that set `SITE` to the site it works on: the one that was named (a host name that is checked here,
/// so it can be put in a script), or the only site the proxy has. A script that names none and finds no site or several
/// ends with `AZ-ERROR=site-needed`; one that names a new site on a proxy that has as many sites as the setting `sites`
/// allows ends with `AZ-ERROR=sites-full`. A script that finds the folder of the proxy, its `sites` or the folder of the site
/// to be a link ends with `AZ-ERROR=link`. `ROOT`, `SUDO` and `AS` must be set before, and it sets `ROOM` ([`ROOM`]).
///
/// # Errors
///
/// A usage failure (64) for a name that cannot be the name of a site.
pub fn site_fragment(site: Option<&str>) -> Result<String, Failure> {
    let most = crate::limits::Limits::default().sites;
    let before = format!("{ROOM}{}", link_guard("\"$ROOM/sites\""));
    let after = link_guard("\"$ROOM/sites/$SITE\"");
    match site {
        Some(host) => {
            if !crate::store::valid_site_name(host) {
                return Err(Failure::usage(format!("{host:?} is not a host name: use lower case letters, digits, - and . (for example pages.example.org)")));
            }
            Ok(format!("{before}SITE={host}\nif ! $AS test -d \"$ROOM/sites/$SITE\" && [ \"$($AS ls -1 \"$ROOM/sites\" 2>/dev/null | wc -l)\" -ge {most} ]; then echo 'AZ-ERROR=sites-full' >&2; exit 45; fi\n{after}"))
        }
        None => Ok(format!("{before}SITE=''\nfor D in $($AS ls -1 \"$ROOM/sites\" 2>/dev/null | grep -E '^[a-z0-9][a-z0-9.-]*$'); do\n  if [ -n \"$SITE\" ]; then echo 'AZ-ERROR=site-needed' >&2; exit 44; fi\n  SITE=$D\ndone\nif [ -z \"$SITE\" ]; then echo 'AZ-ERROR=site-needed' >&2; exit 44; fi\n{after}")),
    }
}

/// A login on a server.
pub struct Remote<'a> {
    pub ssh: &'a dyn SshTransport,
    pub target: Target,
    limits: SshLimits,
}

impl<'a> Remote<'a> {
    #[must_use]
    pub fn new(ssh: &'a dyn SshTransport, target: Target) -> Remote<'a> {
        Remote { ssh, target, limits: SshLimits::default() }
    }

    /// Checks the target before any process starts.
    ///
    /// # Errors
    ///
    /// A usage or config failure for a host, user or port ssh would take as an option.
    pub fn validate(&self) -> Result<(), Failure> {
        ssh::validate(&self.target, &self.limits).map_err(|words| failure_of(&words))
    }

    /// Runs a script. A script that exits with a number is an `Ok`; the caller reads the lines.
    ///
    /// # Errors
    ///
    /// The failure of a connection that did not work.
    pub fn run(&self, script: &str, seconds: u64) -> Result<Output, Failure> {
        self.ssh.run(&self.target, script, Duration::from_secs(seconds)).map_err(|words| failure_of(&words))
    }

    /// Runs a script that must end with 0, and gives its lines.
    ///
    /// # Errors
    ///
    /// The failure of a connection, or the sentence of a script that failed.
    pub fn run_ok(&self, script: &str, seconds: u64, step: &str) -> Result<Output, Failure> {
        ended_well(self.run(script, seconds)?, step)
    }

    /// Copies a file.
    ///
    /// # Errors
    ///
    /// The failure of a copy that did not work.
    pub fn copy(&self, local: &Path, remote: &str) -> Result<(), Failure> {
        self.ssh.copy_file(&self.target, local, remote, Duration::from_secs(COPY_SECONDS)).map_err(|words| failure_of(&words))
    }
}

/// The lines of a script that must end with 0.
///
/// # Errors
///
/// The sentence of a script that failed.
pub fn ended_well(output: Output, step: &str) -> Result<Output, Failure> {
    if output.code == 0 {
        Ok(output)
    } else {
        Err(script_failure(&output, step))
    }
}

/// A private folder for files on the way to a server. Whatever ends the work before the script that takes the files does (and takes the folder
/// away itself), the folder goes: a program of 40 MB does not stay in `/tmp` for every try.
pub struct Stage<'a> {
    remote: &'a Remote<'a>,
    /// The folder, until a script has it.
    folder: Option<String>,
}

impl<'a> Stage<'a> {
    /// `folder` is a name that this program made, never one that somebody typed.
    #[must_use]
    pub fn new(remote: &'a Remote<'a>, folder: &str) -> Stage<'a> {
        Stage { remote, folder: Some(folder.to_string()) }
    }

    /// From here on a script has the folder: it may be at work still when its answer is lost, so this side does not delete it any more.
    pub fn is_taken(&mut self) {
        self.folder = None;
    }
}

impl Drop for Stage<'_> {
    fn drop(&mut self) {
        if let Some(folder) = self.folder.take() {
            // drop: the failure that ended the work is the one to tell; a server that does not answer now keeps the folder until its next start.
            let _ = self.remote.run(&format!("rm -rf -- {}\n", azworkspace_core::stalwart_plan::sh_quote(&folder)), 20);
        }
    }
}

/// The value of the line `NAME=value` of a script's answer.
#[must_use]
pub fn pick(output: &Output, name: &str) -> Option<String> {
    values(&output.stdout, name, 300).into_iter().next().map(str::to_string)
}

/// The value of the line `NAME=value` of a script's answer, for a value that is the public key of a proxy: 3,330 digits for
/// suite 3, more than the 300 characters that [`pick`] reads of any other value.
#[must_use]
pub fn pick_key(output: &Output, name: &str) -> Option<String> {
    values(&output.stdout, name, azlin_sdt::keys::public_digits_max()).into_iter().next().map(str::to_string)
}

/// The site a script says it worked on (`AZ-SITE`), when that is a host name, else the one that was asked for. The words
/// of a server are only printed, but they are not printed when they are not a name.
#[must_use]
pub fn picked_site(output: &Output, asked: Option<&str>) -> Option<String> {
    pick(output, "AZ-SITE").filter(|host| crate::store::valid_site_name(host)).or_else(|| asked.map(str::to_string))
}

/// What the script changed.
#[must_use]
pub fn state(output: &Output) -> StepState {
    parse_state(&output.stdout)
}

/// Whether the server's host key is one this computer confirmed. A key that is new is pinned only when the
/// caller says it is the one it expects (`expected`, a fingerprint `SHA256:...`) or `ask` says yes; a key
/// that changed is refused.
///
/// # Errors
///
/// A failure (77) for a key that changed or is not the expected one, or is new and nobody confirmed it.
pub fn trust_host(ssh: &dyn SshTransport, home: &Home, host: &str, port: u16, expected: Option<&str>, ask: &mut dyn FnMut(&HostKey) -> bool) -> Result<String, Failure> {
    // This is the first word to a server: a connection that is lost here has sent nothing.
    let trust = check_host_key(ssh, &home.known_hosts(), host, port).map_err(|words| match failure_of(&words) {
        failure if failure.code == outcome::SSH_LOST => Failure { code: outcome::SSH_UNREACHABLE.to_string(), ..failure },
        failure => failure,
    })?;
    match trust {
        HostTrust::Pinned { fingerprint } => Ok(fingerprint),
        HostTrust::Changed { pinned, seen } => Err(Failure::new(exit::DENIED, "host-key-changed", format!("the host key of {host} is {} and the one that was confirmed is {}. Nothing was sent. If the server was set up again, take its line out of {} and run the command again", seen.fingerprint, pinned.join(", "), home.known_hosts().display()))),
        HostTrust::New(key) => {
            let confirmed = match expected {
                Some(fingerprint) if fingerprint == key.fingerprint => true,
                Some(fingerprint) => return Err(Failure::new(exit::DENIED, "host-key-mismatch", format!("the host key of {host} is {} and you expected {fingerprint}. Nothing was sent", key.fingerprint))),
                None => ask(&key),
            };
            if !confirmed {
                return Err(Failure::new(exit::DENIED, "host-key-unconfirmed", format!("the host key of {host} is {} and nobody confirmed it. Compare it with the fingerprint your provider shows, then run the command again with --host-key {}", key.fingerprint, key.fingerprint)));
            }
            let _lock = home.lock()?;
            ssh::pin(&home.known_hosts(), &key).map_err(|words| failure_of(&words))?;
            Ok(key.fingerprint)
        }
    }
}

/// Asks on the terminal whether this is the server; `false` when there is no terminal to ask on.
#[must_use]
pub fn ask_on_terminal(host: &str, key: &HostKey) -> bool {
    use std::io::{BufRead, Write};
    if !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
        return false;
    }
    eprint!("The host key of {host} is {} ({}). Is this your server? [y/N] ", key.fingerprint, key.algorithm);
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer).is_ok() && matches!(answer.trim(), "y" | "Y" | "yes" | "Yes")
}

#[cfg(test)]
#[path = "remote_test.rs"]
mod tests;
