//! "Test the relay": a short look at the relay from the SERVER, not from the app. The server is
//! the one that must reach the relay, and the port that a hosting company blocks is blocked for
//! the server. No message is sent: the look connects, reads the greeting, asks what the relay
//! offers, and tries the login. The login is the only thing that costs a secret, and the secret
//! goes into the script text like the mailbox password does (over the SSH channel, never in an
//! argument, never shown).
//!
//! The script is `bash`, run with its text on the standard input, so no secret is in a process
//! list. A TLS relay is looked at with `openssl s_client` (STARTTLS or TLS from the first byte,
//! with the certificate checked). The plain mode talks to the relay with nothing around it: it is
//! for a relay that sits on a trusted network, and for the tests, whose simulator has no TLS.
//!
//! What the answer lines say: `AZ-RELAY=connect=ok|failed`, `banner=<code>`, `starttls=offered|
//! not-offered|na`, `tls=ok|failed|na`, `auth=ok|refused|deferred|not-offered|untested`,
//! `code=<last reply code>`. [`parse_probe`] reads them and [`ProbeReport::verdict`] says in words
//! what it means.
//!
//! The TLS path was read from `openssl s_client` of OpenSSL 3.0.2 (ubuntu-22.04) against the relay
//! simulator with TLS (`azlin-workspace-testbeds`, `smtp_relay_tls_test`). What the first version
//! got wrong, and what the script does now:
//!
//! - `s_client -starttls smtp` prints nothing of the greeting and of the list in the clear. The
//!   script reads both itself on a first connection (`/dev/tcp`) and only then asks for TLS. A relay
//!   that does not list STARTTLS gets no TLS and no login (`starttls=not-offered`).
//! - A relay that lists STARTTLS and then refuses it gives a failed handshake (`tls=failed`).
//! - TLS is `ok` only when `s_client` says `Verification: OK` or `Verify return code: 0 (ok)` and
//!   a cipher was chosen. The chain is checked against the authorities of the system
//!   (`SSL_CERT_FILE` and the store of the system), and the name of the relay is checked against the
//!   certificate (`-verify_hostname` for a name, `-verify_ip` for an address). The look has no way to
//!   switch the check off: a certificate that is not good ends the look before the login.
//! - A login that got no answer is `deferred`, not `refused`.
//!
//! The server makes its own connections to the relay, and `azworkspace-vmrelay` shows what it does
//! with each answer on a real Stalwart (ledger row WS-29d). The look and the server agree: a
//! certificate that the look refuses is refused by the server, and a relay without STARTTLS gets no
//! login and no mail from either.

use crate::{
    checks::Level,
    limits::Limits,
    mail_relay::RelayEntry,
    mail_settings::Security,
    ssh::{SshTransport, Target},
    stalwart_plan::{sh_quote, values, Secret},
    stalwart_ssh::timeout,
    words::{Outcome, Words},
};

/// How the script talks to the relay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProbeMode {
    /// The relay starts in the clear and upgrades (port 587, 2525): `openssl s_client -starttls smtp`.
    Starttls,
    /// TLS from the first byte (port 465): `openssl s_client`.
    Implicit,
    /// No TLS at all. Only for a relay on a trusted network and for the tests.
    Plain,
}

impl ProbeMode {
    /// The mode that a relay entry needs.
    #[must_use]
    pub fn of(entry: &RelayEntry) -> ProbeMode {
        match entry.security {
            Security::Tls => ProbeMode::Implicit,
            Security::Starttls => ProbeMode::Starttls,
        }
    }

    fn word(self) -> &'static str {
        match self {
            ProbeMode::Starttls => "starttls",
            ProbeMode::Implicit => "implicit",
            ProbeMode::Plain => "plain",
        }
    }
}

/// The seconds the whole look may take on the server.
pub const PROBE_SECONDS: u32 = 30;

/// The script that looks at the relay. `login` is the user name and the secret, or `None` to look
/// without trying the login. The returned text holds the secret; [`probe_script_shown`] is the
/// same script with the secret hidden, for the screen and for the log.
#[must_use]
pub fn probe_script(host: &str, port: u16, mode: ProbeMode, login: Option<(&str, &Secret)>) -> Option<String> {
    build(host, port, mode, login.map(|(user, secret)| (user, secret.expose())))
}

/// The same script with `***` in place of the secret.
#[must_use]
pub fn probe_script_shown(host: &str, port: u16, mode: ProbeMode, login: Option<(&str, &Secret)>) -> Option<String> {
    build(host, port, mode, login.map(|(user, _)| (user, "***")))
}

/// A host, a user or a secret that may go into the script: no line break, no control character.
fn safe(text: &str) -> bool {
    !text.is_empty() && !text.chars().any(char::is_control)
}

fn build(host: &str, port: u16, mode: ProbeMode, login: Option<(&str, &str)>) -> Option<String> {
    if !safe(host) || host.contains(['\'', '"', '\\', '$', '`', ' ']) {
        return None;
    }
    let (user, pass) = match login {
        Some((user, pass)) if safe(user) && safe(pass) => (user, pass),
        Some(_) => return None,
        None => ("", ""),
    };
    let mut text = String::new();
    text.push_str(&format!("timeout {PROBE_SECONDS} bash <<'AZPROBE'\n"));
    text.push_str(&format!("HOST={}\nPORT={port}\nMODE={}\nUSER_NAME={}\nPASS_WORD={}\n", sh_quote(host), mode.word(), sh_quote(user), sh_quote(pass)));
    text.push_str(BODY);
    text.push_str("AZPROBE\n");
    Some(text)
}

/// The body of the script. The words of every line it prints are in [`parse_probe`].
const BODY: &str = r#"umask 077
out() { printf 'AZ-RELAY=%s\n' "$1"; }
out started
ALL=""
reply() {
  REPLY=""
  while IFS= read -r -t 10 -u 3 line; do
    line=${line%$'\r'}
    ALL="$ALL
$line"
    REPLY=$line
    case "$line" in [0-9][0-9][0-9]-*) ;; *) return 0 ;; esac
  done
  return 1
}
code_of() { printf '%s' "${1:0:3}"; }
token() { printf '\0%s\0%s' "$USER_NAME" "$PASS_WORD" | base64 | tr -d '\n'; }
if [ "$MODE" = plain ]; then
  if ! { exec 3<>"/dev/tcp/$HOST/$PORT"; } 2>/dev/null; then out connect=failed; exit 0; fi
  out connect=ok
  if ! reply; then out banner=none; exit 0; fi
  out "banner=$(code_of "$REPLY")"
  case "$REPLY" in 220*) ;; *) exit 0 ;; esac
  ALL=""
  printf 'EHLO azlin-probe\r\n' >&3
  reply || true
  case "$ALL" in *STARTTLS*) out starttls=offered ;; *) out starttls=not-offered ;; esac
  out tls=na
  case "$ALL" in *AUTH*) AUTH_OFFERED=yes ;; *) AUTH_OFFERED=no ;; esac
  if [ -z "$USER_NAME" ]; then out auth=untested
  elif [ "$AUTH_OFFERED" = no ]; then out auth=not-offered
  else
    printf 'AUTH PLAIN %s\r\n' "$(token)" >&3
    if reply; then
      out "code=$(code_of "$REPLY")"
      case "$REPLY" in 235*) out auth=ok ;; 4*) out auth=deferred ;; *) out auth=refused ;; esac
    else out auth=deferred; fi
  fi
  printf 'QUIT\r\n' >&3
  exit 0
fi
if [ "$MODE" = starttls ]; then
  # the plain half: the greeting and the list, read before any TLS is asked for (s_client says nothing of them)
  if ! { exec 3<>"/dev/tcp/$HOST/$PORT"; } 2>/dev/null; then out connect=failed; exit 0; fi
  out connect=ok
  if ! reply; then out banner=none; exit 0; fi
  out "banner=$(code_of "$REPLY")"
  case "$REPLY" in 220*) ;; *) exit 0 ;; esac
  ALL=""
  printf 'EHLO azlin-probe\r\n' >&3
  reply || true
  printf 'QUIT\r\n' >&3
  exec 3<&- 3>&-
  if printf '%s\n' "$ALL" | grep -Eiq '^250[- ]STARTTLS'; then out starttls=offered; else out starttls=not-offered; exit 0; fi
fi
OUT=$(mktemp); trap 'rm -f "$OUT"' EXIT
OPEN=(-connect "$HOST:$PORT" -crlf -verify_return_error)
case "$HOST" in
  *:*) OPEN+=(-verify_ip "$HOST") ;;
  *[!0-9.]*) OPEN+=(-servername "$HOST" -verify_hostname "$HOST") ;;
  *) OPEN+=(-verify_ip "$HOST") ;;
esac
[ "$MODE" = starttls ] && OPEN+=(-starttls smtp)
{
  printf 'EHLO azlin-probe\r\n'; sleep 1
  if [ -n "$USER_NAME" ]; then printf 'AUTH PLAIN %s\r\n' "$(token)"; sleep 2; fi
  printf 'QUIT\r\n'; sleep 1
} | openssl s_client "${OPEN[@]}" >"$OUT" 2>/dev/null
ALL=$(tr -d '\r' <"$OUT")
if ! printf '%s\n' "$ALL" | grep -q '^CONNECTED('; then out connect=failed; exit 0; fi
if [ "$MODE" = implicit ]; then
  out connect=ok
  BANNER=$(printf '%s\n' "$ALL" | grep -m1 -E '^[0-9]{3}[ -]' | cut -c1-3)
  out "banner=${BANNER:-none}"
  out starttls=na
fi
if printf '%s\n' "$ALL" | grep -Eq '^(Verification: OK|Verify return code: 0 \(ok\))' && ! printf '%s\n' "$ALL" | grep -q '^New, (NONE)'; then out tls=ok; else out tls=failed; exit 0; fi
if printf '%s\n' "$ALL" | grep -Eq '^250[- ].*AUTH'; then AUTH_OFFERED=yes; else AUTH_OFFERED=no; fi
if [ -z "$USER_NAME" ]; then out auth=untested
elif [ "$AUTH_OFFERED" = no ]; then out auth=not-offered
else
  CODE=$(printf '%s\n' "$ALL" | grep -E '^(235|4[0-9][0-9]|5[0-9][0-9]) ' | tail -n 1 | cut -c1-3)
  if [ -z "$CODE" ]; then out auth=deferred
  else
    out "code=$CODE"
    case "$CODE" in 235) out auth=ok ;; 4*) out auth=deferred ;; *) out auth=refused ;; esac
  fi
fi
"#;

/// What the look found. A field that was not printed is `None`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProbeReport {
    /// The script ran and said so. A script that said it started and nothing more was stopped by
    /// its time limit: nothing answered.
    pub started: bool,
    /// The connection was made.
    pub connected: Option<bool>,
    /// The code of the greeting.
    pub banner: Option<u16>,
    /// The relay offers STARTTLS (`None`: not asked or not applicable).
    pub starttls: Option<bool>,
    /// The TLS handshake and the certificate were fine (`None`: no TLS in this mode).
    pub tls_ok: Option<bool>,
    pub auth: Option<AuthResult>,
    /// The code of the answer to the login.
    pub code: Option<u16>,
}

/// What the relay said to the login.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthResult {
    Ok,
    Refused,
    /// A 4xx answer or no answer: try again later.
    Deferred,
    /// The relay does not offer a login (`AUTH` is not in its list).
    NotOffered,
    /// The look had no login to try.
    Untested,
}

/// Reads the lines `AZ-RELAY=key=value` of the script's answer. Unknown keys and values are left
/// out; a value is read from at most `limits.name_chars` characters.
#[must_use]
pub fn parse_probe(stdout: &str, limits: &Limits) -> ProbeReport {
    let mut report = ProbeReport::default();
    for line in values(stdout, "AZ-RELAY", limits.name_chars) {
        let (key, value) = line.split_once('=').unwrap_or((line, ""));
        match (key, value) {
            ("started", _) => report.started = true,
            ("connect", "ok") => report.connected = Some(true),
            ("connect", "failed") => report.connected = Some(false),
            ("banner", v) => report.banner = v.parse().ok(),
            ("starttls", "offered") => report.starttls = Some(true),
            ("starttls", "not-offered") => report.starttls = Some(false),
            ("tls", "ok") => report.tls_ok = Some(true),
            ("tls", "failed") => report.tls_ok = Some(false),
            ("auth", "ok") => report.auth = Some(AuthResult::Ok),
            ("auth", "refused") => report.auth = Some(AuthResult::Refused),
            ("auth", "deferred") => report.auth = Some(AuthResult::Deferred),
            ("auth", "not-offered") => report.auth = Some(AuthResult::NotOffered),
            ("auth", "untested") => report.auth = Some(AuthResult::Untested),
            ("code", v) => report.code = v.parse().ok(),
            _ => {}
        }
    }
    report
}

/// What a look means, for the person who sets up the relay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayVerdict {
    /// Connected, protected, and the login was accepted (or there was none to try).
    Ready,
    /// The server could not connect: the port is blocked, or the host does not answer.
    PortBlocked,
    /// Something answered that is not a mail server.
    NotSmtp,
    /// The relay does not offer to protect the connection. Nothing is sent in the clear.
    NoTls,
    /// The handshake failed or the certificate is not good.
    TlsFailed,
    /// The login was refused.
    WrongPassword,
    /// The relay is busy or slow: try again later.
    TryLater,
    /// The relay offers no login.
    NoLogin,
    /// The answer could not be read.
    Unclear,
}

impl ProbeReport {
    /// The verdict, in the order a person would look for the trouble: first the connection, then
    /// the protection, then the login.
    #[must_use]
    pub fn verdict(&self, mode: ProbeMode) -> RelayVerdict {
        match self.connected {
            Some(false) => return RelayVerdict::PortBlocked,
            None if self.started => return RelayVerdict::PortBlocked,
            None => return RelayVerdict::Unclear,
            Some(true) => {}
        }
        match self.banner {
            Some(220) => {}
            Some(code) if (400..500).contains(&code) => return RelayVerdict::TryLater,
            Some(_) | None if self.tls_ok == Some(false) => {}
            Some(_) | None => return RelayVerdict::NotSmtp,
        }
        if self.tls_ok == Some(false) {
            return RelayVerdict::TlsFailed;
        }
        if mode == ProbeMode::Starttls && self.starttls == Some(false) {
            return RelayVerdict::NoTls;
        }
        match self.auth {
            Some(AuthResult::Refused) => RelayVerdict::WrongPassword,
            Some(AuthResult::Deferred) => RelayVerdict::TryLater,
            Some(AuthResult::NotOffered) => RelayVerdict::NoLogin,
            Some(AuthResult::Ok | AuthResult::Untested) => RelayVerdict::Ready,
            None => RelayVerdict::Unclear,
        }
    }
}

impl RelayVerdict {
    /// How bad it is.
    #[must_use]
    pub fn level(self) -> Level {
        match self {
            RelayVerdict::Ready => Level::Ok,
            RelayVerdict::TryLater | RelayVerdict::Unclear => Level::Warn,
            _ => Level::Fail,
        }
    }

    /// The words, with the host and the port the look was about.
    #[must_use]
    pub fn words(self, host: &str, port: u16) -> Words {
        let key = match self {
            RelayVerdict::Ready => "azworkspace-relay-probe-ready",
            RelayVerdict::PortBlocked => "azworkspace-relay-probe-blocked",
            RelayVerdict::NotSmtp => "azworkspace-relay-probe-not-smtp",
            RelayVerdict::NoTls => "azworkspace-relay-probe-no-tls",
            RelayVerdict::TlsFailed => "azworkspace-relay-probe-tls-failed",
            RelayVerdict::WrongPassword => "azworkspace-relay-probe-wrong-password",
            RelayVerdict::TryLater => "azworkspace-relay-probe-try-later",
            RelayVerdict::NoLogin => "azworkspace-relay-probe-no-login",
            RelayVerdict::Unclear => "azworkspace-relay-probe-unclear",
        };
        Words::new(key).arg("host", host).arg("port", port)
    }
}

/// What a reply of the relay to a message means in plain words. `code` and `text` are the last
/// reply the queue kept for the message (a 4xx is a delay, a 5xx is a refusal). The text of the
/// relay is not shown: it can hold anything. Only the code and a few well-known words decide.
#[must_use]
pub fn explain_reply(code: u16, text: &str) -> Words {
    let lower = text.to_ascii_lowercase();
    let key = match code {
        421 | 450 | 451 | 452 | 454 => "azworkspace-relay-reply-delay",
        530 | 534 | 535 | 538 => "azworkspace-relay-reply-login",
        550..=554 if ["not verified", "unverified", "sandbox", "not authorized", "not authorised", "sender", "from address"].iter().any(|w| lower.contains(w)) => "azworkspace-relay-reply-sender",
        550..=554 => "azworkspace-relay-reply-refused",
        400..=499 => "azworkspace-relay-reply-delay",
        _ => "azworkspace-relay-reply-unknown",
    };
    Words::new(key).arg("code", code)
}

/// The look at the relay from the server. No mail is sent.
///
/// # Errors
///
/// The connection to the server fails (the words of [`crate::ssh`]), or the entry or the secret is not one that a script may hold
/// (`azworkspace-relay-setup-invalid`).
pub fn look_at_relay(ssh: &dyn SshTransport, target: &Target, entry: &RelayEntry, secret: &Secret, limits: &Limits) -> Outcome<RelayVerdict> {
    let script = probe_entry_script(entry, secret).ok_or_else(|| Words::new("azworkspace-relay-setup-invalid").arg("field", "secret"))?;
    let output = ssh.run(target, &script, timeout(limits, u64::from(PROBE_SECONDS) + 30))?;
    Ok(parse_probe(&output.stdout, limits).verdict(ProbeMode::of(entry)))
}

/// The look for an entry, with its secret: the script to send over SSH.
#[must_use]
pub fn probe_entry_script(entry: &RelayEntry, secret: &Secret) -> Option<String> {
    probe_script(&entry.host, entry.port, ProbeMode::of(entry), Some((&entry.username, secret)))
}

#[cfg(test)]
#[path = "mail_relay_probe_test.rs"]
mod mail_relay_probe_test;
