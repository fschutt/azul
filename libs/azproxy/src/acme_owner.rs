//! `azproxy cert HOST --acme` on the computer of the person who manages the servers: what is sent to a server, and what is said about
//! what came back. This computer does not talk to the certificate authority for the proof `http-01`: it makes (once for a network, and
//! keeps in its own folder) the account key, writes it with the settings to every server over ssh, and every server asks for its own
//! certificate and renews it by itself ([`crate::acme_serve`]).
//!
//! **Before anything is sent** every server is asked (`acme-check`, which sends nothing to the authority) whether it can answer the
//! authority: HTTPS is on, the redirect listener is on port 80 (the authority asks only there), and port 80 is taken by this
//! program and by no other. The command stops with one sentence for each server that cannot, with the command that fixes it.
//!
//! **What is sent.** The account key, over the standard input of `sh -s` (never an argument, never printed, never logged), into a
//! folder of the server that only the service user can read: `<state>/acme/account.key`, mode 0600, owner the service user, folder 0700.
//! The thumbprint of that key (public text) beside it. The settings of the site (`sites/HOST/acme.txt`): the authority's directory, the
//! contact address when the person typed one, the terms the person agreed to.
//!
//! Which servers get the key: the ones the command is given (a network, or one proxy). A server that is taken out of a network still holds
//! the key; `azproxy remove --uninstall` deletes it with the folder, and a person who removes a server without that makes a new account
//! (`cert HOST --acme --new-account`) so that the key it holds is good for nothing.

use std::io::Write;

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azul_crypto::compat::Es256Key;
use zeroize::Zeroizing;

use crate::{acme, acme_site, store::Store};

/// The seconds a command waits for the servers to report a try, when the person gives no other number: a first certificate takes a few
/// seconds to a minute.
pub const WAIT_DEFAULT: u64 = 150;
/// The most seconds `--wait` takes.
pub const WAIT_MAX: u64 = 900;

/// What the person gave and what was made of it.
pub struct Plan {
    pub host: String,
    pub settings: acme_site::Settings,
    pub key_pem: Zeroizing<String>,
    pub thumbprint: String,
    /// Ask the authority now, whatever the certificate in place has left.
    pub renew: bool,
    pub wait_seconds: u64,
}

impl Plan {
    /// # Errors
    ///
    /// A usage failure (64) for a host that is no name for a certificate.
    pub fn new(host: &str, settings: acme_site::Settings, account: &Es256Key, renew: bool, wait_seconds: u64) -> Result<Plan, Failure> {
        if !acme::valid_name(host) {
            return Err(Failure::usage(format!("{host:?} is not a host name for a certificate: lower case letters, digits, - and . with at least one dot")));
        }
        Ok(Plan { host: host.to_string(), settings, key_pem: acme::key_pem(account), thumbprint: acme::thumbprint(account), renew, wait_seconds })
    }
}

/// The directory of an authority: a word for the two that are known, an address for any other.
///
/// # Errors
///
/// A usage failure (64) for `--staging` together with another directory.
pub fn directory_of(named: Option<&str>, staging: bool) -> Result<String, Failure> {
    match (named, staging) {
        (Some(_), true) => Err(Failure::usage("cert: --staging is the staging service of Let's Encrypt; give it or --acme-directory, not both")),
        (None, true) | (Some("letsencrypt-staging"), false) => Ok(acme::LETS_ENCRYPT_STAGING.to_string()),
        (None | Some("letsencrypt"), false) => Ok(acme::LETS_ENCRYPT.to_string()),
        (Some(url), false) => Ok(url.to_string()),
    }
}

/// What a server says about whether it can answer the authority.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    pub https: bool,
    /// The port of the redirect listener; `None` when there is none.
    pub redirect: Option<u16>,
    pub port80: Port80,
}

/// Who listens on port 80 of the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Port80 {
    /// This program.
    Ours,
    /// Nobody.
    Free,
    /// Another program: its name and process number as `ss` prints them.
    Taken(String),
    /// The server has no `ss` to ask.
    Unknown,
}

impl Facts {
    /// Reads the lines `AZ-ACME-HTTPS`, `AZ-ACME-REDIRECT` and `AZ-ACME-PORT80` of a script's answer.
    #[must_use]
    pub fn read(stdout: &str) -> Option<Facts> {
        let line = |name: &str| stdout.lines().find_map(|line| line.strip_prefix(name).and_then(|rest| rest.strip_prefix('='))).map(str::trim);
        let https = match line("AZ-ACME-HTTPS")? {
            "on" => true,
            "off" => false,
            _ => return None,
        };
        let redirect = match line("AZ-ACME-REDIRECT")? {
            "none" => None,
            port => Some(port.parse::<u16>().ok()?),
        };
        let port80 = match line("AZ-ACME-PORT80")? {
            "ours" => Port80::Ours,
            "free" => Port80::Free,
            "unknown" => Port80::Unknown,
            other => Port80::Taken(other.strip_prefix("taken:").unwrap_or(other).chars().filter(|c| !c.is_control()).take(80).collect()),
        };
        Some(Facts { https, redirect, port80 })
    }

    /// One sentence for a server that cannot answer the authority, with the command that fixes it; `None` for one that can (or that
    /// cannot tell).
    #[must_use]
    pub fn problem(&self, name: &str) -> Option<String> {
        if !self.https {
            return Some(format!("{name}: HTTPS is off on this server, so nothing answers the authority on port 80. Turn it on: azproxy install --server {name} --public"));
        }
        match (self.redirect, &self.port80) {
            (None, _) => Some(format!("{name}: the server has no listener on port 80 (the redirect is off), and the authority asks only there. Turn it on: azproxy install --server {name} --public")),
            (Some(port), _) if port != 80 => Some(format!("{name}: the redirect listener is on port {port} and the authority asks only on port 80. Move it: azproxy install --server {name} --public --redirect-port 80")),
            (_, Port80::Taken(who)) => Some(format!("{name}: port 80 is taken by {who}, so azproxy cannot listen there. Stop that program or move it to another port, then run this command again")),
            (_, Port80::Free) => Some(format!("{name}: nothing listens on port 80: is the service running? See: azproxy status --proxy {name}")),
            (_, Port80::Ours | Port80::Unknown) => None,
        }
    }
}

/// What a server said after the settings were put in place and it tried.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reported {
    /// `issued`, `failed`, `limit` or `never` (nothing was tried in the time that was waited).
    pub outcome: String,
    /// The line `certificate` of the status of the server.
    pub certificate: String,
    /// The sentence of the status about the renewal.
    pub note: String,
}

impl Reported {
    /// Reads the lines `AZ-ACME-OUTCOME`, `AZ-ACME-CERT` and `AZ-ACME-NOTE` of a script's answer (a line of at most 900 characters).
    #[must_use]
    pub fn read(stdout: &str) -> Reported {
        let line = |name: &str| stdout.lines().find_map(|line| line.strip_prefix(name).and_then(|rest| rest.strip_prefix('='))).map(|text| text.chars().filter(|c| !c.is_control()).take(900).collect::<String>()).unwrap_or_default();
        Reported { outcome: line("AZ-ACME-OUTCOME"), certificate: line("AZ-ACME-CERT"), note: line("AZ-ACME-NOTE") }
    }

    /// The words of one server for the person.
    #[must_use]
    pub fn words(&self, name: &str) -> String {
        match self.outcome.as_str() {
            "issued" => format!("{name}: {}", if self.note.is_empty() { &self.certificate } else { &self.note }),
            "limit" | "failed" => format!("{name}: {}", self.note),
            _ => format!("{name}: no try yet in the time that was waited; the proxy tries within seconds of its next pass. See: azproxy status --proxy {name}"),
        }
    }

    /// Whether the server has a certificate from its first try (or has asked and waits for a limit, which is not a failure).
    #[must_use]
    pub fn good(&self) -> bool {
        matches!(self.outcome.as_str(), "issued" | "limit")
    }
}

/// The files of a server of this computer (`--root`): what a script does on a server, done here as the user the proxy runs as. Nothing
/// is checked of port 80.
///
/// # Errors
///
/// An IO failure (74).
pub fn install_local(proxy: &Store, plan: &Plan) -> Result<(), Failure> {
    perm::make_private_dir(proxy.root())?;
    let site = proxy.ensure_site(&plan.host)?;
    perm::make_private_dir(&proxy.acme_dir())?;
    perm::write_file(&proxy.acme_account_file(), plan.key_pem.as_bytes(), 0o600, true)?;
    perm::write_file(&proxy.acme_thumbprint_file(), format!("{}\n", plan.thumbprint).as_bytes(), 0o600, true)?;
    perm::write_file(&site.acme_file(), plan.settings.to_text().as_bytes(), 0o600, true)?;
    if plan.renew {
        perm::write_file(&site.acme_now_file(), b"", 0o600, true)?;
    }
    Ok(())
}

/// The sentence about the terms: what a person must have read before the account is made.
#[must_use]
pub fn terms_sentence(directory: &str, terms: &str) -> String {
    format!("{} has terms of service: {terms}. Read them, and if you agree add --accept-terms", acme::host_name(directory))
}

/// What `--staging` says: a certificate that no browser trusts.
pub fn say_staging(out: &mut dyn Write) {
    let _ = writeln!(out, "staging: this is the test service of Let's Encrypt. Its certificates are for trying; no browser trusts them. Run the command again without --staging for a real one");
}

/// The sentence for a failure of the transport to the authority, as a refusal with the code.
#[must_use]
pub fn no_transport(why: &str) -> Failure {
    Failure::new(exit::REFUSED, "acme-transport", format!("cert: {why}"))
}

#[cfg(feature = "install")]
pub use remote::{run_on, Reply};

#[cfg(feature = "install")]
mod remote {
    use azul_crypto::Rng;
    use azworkspace_core::ssh::{SshTransport, Target};

    use super::{Facts, Plan, Reported};
    use crate::{
        home::{split_login, Home},
        random::hex_token,
        remote::{site_fragment, trust_host, Remote, SCRIPT_SECONDS},
        unit::{Instance, BINARY_PATH},
    };
    use azdrive_cli::tools::exit::{self, Failure};

    /// The script. `install` false only checks (nothing is written, nothing is asked of the authority); true puts the files in place, asks
    /// for the first try when the site has no certificate (or `renew` is set), and waits for the server to report it.
    ///
    /// The key and the settings arrive in the text itself (the standard input of `sh -s`, never an argument), inside here-documents whose
    /// end marker is a random word that is not in the text.
    ///
    /// # Errors
    ///
    /// A failure (1) when the random source does not answer, a usage failure (64) for a host that is no name.
    pub fn script(plan: &Plan, instance: &Instance, install: bool, rng: &mut dyn Rng) -> Result<String, Failure> {
        let key = plan.key_pem.as_str();
        let settings = plan.settings.to_text();
        let marker = loop {
            let word = format!("AZPROXY_END_{}", hex_token(rng, 8)?.to_ascii_uppercase());
            if !key.contains(&word) && !settings.contains(&word) {
                break word;
            }
        };
        let tries = plan.wait_seconds / 2;
        let mut text = String::from(CHECK);
        if install {
            text.push_str(INSTALL);
        }
        let newline = |text: &str| if text.ends_with('\n') { "" } else { "\n" };
        // The words of the person come last: no placeholder of this program is looked for in them.
        Ok(text
            .replace("@ROOT@", &instance.root())
            .replace("@BIN@", BINARY_PATH)
            .replace("@USER@", &instance.user())
            .replace("@CONFIG@", &instance.config_flag())
            .replace("@SITE@", &site_fragment(Some(&plan.host))?)
            .replace("@MARKER@", &marker)
            .replace("@RENEW@", if plan.renew { "1" } else { "0" })
            .replace("@TRIES@", &tries.to_string())
            .replace("@KEY@", &format!("{key}{}", newline(key)))
            .replace("@SETTINGS@", &format!("{settings}{}", newline(&settings))))
    }

    const CHECK: &str = r##"set -eu
if [ "$(id -u)" = 0 ]; then SUDO=''; else SUDO='sudo -n'; fi
ROOT=@ROOT@
BIN=@BIN@
if [ ! -x "$BIN" ] || [ ! -d "$ROOT" ]; then echo 'AZ-ERROR=not-installed' >&2; exit 40; fi
@SITE@START=$(date +%s)
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
chmod 0700 "$TMP"
cat > "$TMP/key" <<'@MARKER@'
@KEY@@MARKER@
chmod 0600 "$TMP/key"
cat > "$TMP/settings" <<'@MARKER@'
@SETTINGS@@MARKER@
if ! $SUDO "$BIN" acme-check@CONFIG@ --root "$ROOT" --site "$SITE" --key-file "$TMP/key" --settings-file "$TMP/settings" > "$TMP/check" 2> "$TMP/why"; then echo "AZ-ERROR=$(head -c 400 "$TMP/why" | tr '\n' ' ')" >&2; exit 43; fi
cat "$TMP/check"
if command -v ss > /dev/null 2>&1; then
  P80=$($SUDO ss -H -ltnp 'sport = :80' 2> /dev/null | head -n 1) || P80=''
  case "$P80" in
    '') echo 'AZ-ACME-PORT80=free' ;;
    *'"azproxy"'*) echo 'AZ-ACME-PORT80=ours' ;;
    *) echo "AZ-ACME-PORT80=taken:$(printf '%s' "$P80" | sed -n 's/.*users:(("\([^"]*\)",pid=\([0-9]*\).*/\1 (pid \2)/p' | head -n 1)" ;;
  esac
else
  echo 'AZ-ACME-PORT80=unknown'
fi
"##;

    const INSTALL: &str = r##"$SUDO install -d -m 0700 -o @USER@ -g @USER@ "$ROOT/sites" "$ROOT/sites/$SITE" "$ROOT/sites/$SITE/state" "$ROOT/acme"
$SUDO install -m 0600 -o @USER@ -g @USER@ "$TMP/key" "$ROOT/acme/.account.key.new"
$SUDO mv -f "$ROOT/acme/.account.key.new" "$ROOT/acme/account.key"
sed -n 's/^AZ-ACME-THUMBPRINT=//p' "$TMP/check" > "$TMP/thumb"
$SUDO install -m 0600 -o @USER@ -g @USER@ "$TMP/thumb" "$ROOT/acme/.account.thumbprint.new"
$SUDO mv -f "$ROOT/acme/.account.thumbprint.new" "$ROOT/acme/account.thumbprint"
NEED=1
if [ @RENEW@ = 0 ] && [ -f "$ROOT/sites/$SITE/tls/bundle.pem" ]; then NEED=0; fi
$SUDO install -m 0600 -o @USER@ -g @USER@ "$TMP/settings" "$ROOT/sites/$SITE/.acme.txt.new"
$SUDO mv -f "$ROOT/sites/$SITE/.acme.txt.new" "$ROOT/sites/$SITE/acme.txt"
if [ @RENEW@ = 1 ]; then $SUDO install -m 0600 -o @USER@ -g @USER@ /dev/null "$ROOT/sites/$SITE/state/acme-now"; fi
if [ "$NEED" = 1 ]; then
  for _ in $(seq 1 @TRIES@); do
    TRIED=$($SUDO sed -n 's/^tried //p' "$ROOT/sites/$SITE/state/acme.txt" 2> /dev/null | head -n 1) || TRIED=0
    case "$TRIED" in ''|*[!0-9]*) TRIED=0 ;; esac
    if [ "$TRIED" -ge "$START" ]; then break; fi
    sleep 2
  done
  sleep 3
fi
OUT=$($SUDO "$BIN" status@CONFIG@ --root "$ROOT" --site "$SITE" 2> /dev/null) || OUT=''
echo "AZ-ACME-CERT=$(printf '%s\n' "$OUT" | sed -n 's/^certificate  *//p' | head -n 1)"
echo "AZ-ACME-NOTE=$(printf '%s\n' "$OUT" | sed -n 's/^cert note  *//p' | head -n 1)"
echo "AZ-ACME-OUTCOME=$($SUDO sed -n 's/^outcome //p' "$ROOT/sites/$SITE/state/acme.txt" 2> /dev/null | head -n 1)"
echo "AZ-SITE=$SITE"
echo 'AZ-STATE=changed'
"##;

    /// What a server answered.
    pub struct Reply {
        pub facts: Facts,
        pub result: Option<Reported>,
    }

    /// Runs the script on the proxy `name`: the check, or the install and the wait.
    ///
    /// # Errors
    ///
    /// A failure for an unknown proxy (2), a connection that does not work, a host key that is not the one that was confirmed (77), a
    /// proxy that is not installed, or an answer that has no facts.
    #[allow(clippy::too_many_arguments)]
    pub fn run_on(ssh: &dyn SshTransport, home: &Home, name: &str, plan: &Plan, install: bool, rng: &mut dyn Rng, err: &mut dyn std::io::Write) -> Result<Reply, Failure> {
        let record = home.record(name)?;
        let (user, host) = split_login(&record.login)?;
        let target = Target { host: host.to_string(), port: record.ssh_port, user: user.to_string(), key_path: record.key.clone(), known_hosts: home.known_hosts() };
        let remote = Remote::new(ssh, target);
        remote.validate()?;
        let mut never = |_: &azworkspace_core::ssh::HostKey| false;
        trust_host(ssh, home, host, record.ssh_port, None, &mut never)?;
        let instance = record.server()?;
        let text = script(plan, &instance, install, rng)?;
        let _ = writeln!(err, "{name}: {}", if install { "putting the account key and the settings in place and waiting for the first try" } else { "can it answer the authority on port 80?" });
        let output = remote.run_ok(&text, SCRIPT_SECONDS + plan.wait_seconds, "certificate authority")?;
        let facts = Facts::read(&output.stdout).ok_or_else(|| Failure::new(exit::FAILED, "script", format!("{name}: the server's answer has no facts about port 80")))?;
        Ok(Reply { facts, result: install.then(|| Reported::read(&output.stdout)) })
    }
}

#[cfg(test)]
#[path = "acme_owner_test.rs"]
mod tests;
