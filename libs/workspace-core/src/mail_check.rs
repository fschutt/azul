//! The check of a mail server that is in use: does mail still work, for the mailboxes this computer has the password of and for two
//! test mailboxes of the app? It is asked before an update and after it ([`crate::upgrade_run`]), and on its own at any time.
//!
//! One script on the server asks it everything a mail program asks, over TLS and by its name, on the loopback: the sign-in over IMAP
//! and SMTP with the certificate checked, a mail from each mailbox to the next one, which is read back and deleted, a mail as another
//! server hands it in, a stranger who wants to send to a third domain, calendar and contacts. From here come the ports as this computer
//! sees them, the signature of a mail against the key in DNS, and the SPF and DMARC records.
//!
//! The two test mailboxes ([`TESTERS`]) have fixed names, so a run that broke off leaves nothing a later run does not take away. The
//! server makes their password, which is used here and kept nowhere. Made before an update, they are part of its data: they show that a
//! mailbox of before signs in after it. A password is in the text of the script (the standard input of the shell) and in a file only
//! this script reads, never in an argument, a sentence or a result.

use std::{
    collections::BTreeSet,
    fmt::Write as _,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use crate::{
    checks::Level,
    limits::Limits,
    ssh::{SshTransport, Target},
    stalwart_plan::{domains_script, mailbox_plan, mailbox_script, parse_domains, parse_secret, sh_quote, values, Secret, StepId, CLI_FUNCTION, PRELUDE},
    stalwart_ssh::{run_step, Reach},
    words::{Outcome, Words},
};

/// The names of the two test mailboxes. Nobody else has a mailbox of this name: the check makes them, and takes them away.
pub static TESTERS: [&str; 2] = ["azlin-check-a", "azlin-check-b"];
/// How long the script waits for the mails, in seconds.
pub const WAIT_SECONDS: u64 = 40;
/// The ports a mail program and other servers use, as this computer sees them.
static PORTS: [u16; 4] = [25, 443, 465, 993];
/// How often a port that does not answer is asked: a short gap of the network here is no fault of the server.
const PORT_TRIES: u32 = 3;
/// The most mailboxes with a password that are signed in to.
const MAX_ACCOUNTS: usize = 20;
/// The longest mail that is read back whole, in bytes of base64.
const MAX_MAIL: usize = 256 * 1024;

/// A mailbox this computer has the password of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub address: String,
    pub password: Secret,
}

/// The two protocols of a sign-in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Way {
    Imap,
    Smtp,
}

impl Way {
    const fn name(self) -> &'static str {
        match self {
            Way::Imap => "IMAP",
            Way::Smtp => "SMTP",
        }
    }
}

/// What is looked at. The order is the order of the list.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Proof {
    SignIn { address: String, way: Way },
    /// A mail from one mailbox to the other arrives and is read back.
    Mail { from: String, to: String },
    /// A mail that another server hands in arrives.
    Incoming,
    /// The signature (DKIM) of a mail that was sent, against the key in DNS.
    Signature,
    /// Somebody without a sign-in cannot send to a third domain.
    Stranger,
    Calendar,
    Contacts,
    /// This computer reaches the port.
    Port(u16),
    Spf,
    Dmarc,
    /// A mail from the internet: the app has no way to send one.
    FromOutside,
    /// The mailboxes whose password is not on this computer.
    Others,
}

impl Proof {
    /// Whether an update that breaks it is taken back. The records in DNS are not on the server: the way back would not mend them.
    #[must_use]
    pub const fn decides(&self) -> bool {
        match self {
            Proof::SignIn { .. } | Proof::Mail { .. } | Proof::Incoming | Proof::Signature | Proof::Stranger | Proof::Calendar | Proof::Contacts | Proof::Port(_) => true,
            Proof::Spf | Proof::Dmarc | Proof::FromOutside | Proof::Others => false,
        }
    }
}

/// How a proof came out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    Good,
    Bad,
    NotTested,
}

/// One proof with its sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub proof: Proof,
    pub found: Found,
    pub words: Words,
    /// What a record in DNS says; empty for everything else.
    pub text: String,
}

impl Line {
    fn new(proof: Proof, found: Found, words: Words) -> Line {
        Line { proof, found, words, text: String::new() }
    }

    /// How the line is shown.
    #[must_use]
    pub const fn level(&self) -> Level {
        match self.found {
            Found::Good => Level::Ok,
            Found::Bad => Level::Fail,
            Found::NotTested => Level::Warn,
        }
    }
}

/// Everything one check found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Checked {
    pub lines: Vec<Line>,
}

impl Checked {
    /// What works: the part of the check that is kept with an update that was begun.
    #[must_use]
    pub fn good(&self) -> Vec<Proof> {
        self.lines.iter().filter(|line| line.found == Found::Good && line.proof.decides()).map(|line| line.proof.clone()).collect()
    }

    /// What worked before (`good`) and does not work now. What was broken before is no fault of the update.
    #[must_use]
    pub fn worse_than(&self, good: &[Proof]) -> Vec<Words> {
        self.lines.iter().filter(|line| line.found == Found::Bad && line.proof.decides() && good.contains(&line.proof)).map(|line| line.words.clone()).collect()
    }

    /// Nothing that was tested is broken.
    #[must_use]
    pub fn works(&self) -> bool {
        self.lines.iter().all(|line| line.found != Found::Bad)
    }
}

/// What the look at a signature came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signature {
    Good,
    Bad,
    /// DNS did not answer, or has no key yet.
    Unknown,
}

/// The two questions that are asked from this computer: the signature of a mail, and a record in DNS.
pub trait Names: Send + Sync {
    /// The signature of `domain` over the mail `bytes`.
    fn signature(&self, bytes: &[u8], domain: &str) -> Signature;
    /// The TXT records at `name`; `None` when nobody answered.
    fn txt(&self, name: &str) -> Option<Vec<String>>;
}

/// The check of one server.
#[derive(Clone, Copy)]
pub struct MailCheck<'a> {
    pub ssh: &'a dyn SshTransport,
    pub target: &'a Target,
    pub reach: &'a dyn Reach,
    pub names: &'a dyn Names,
    pub domain: &'a str,
    pub mail_host: &'a str,
    /// The mailboxes whose password this computer has.
    pub accounts: &'a [Account],
    /// How many mailboxes the workspace has at this server.
    pub mailboxes: usize,
    pub limits: &'a Limits,
}

/// The test mailboxes of one run, with the password the server made for them.
#[derive(Clone, Debug)]
pub struct Testers(Secret);

/// Whether port 25 can be asked from outside: an update holds it closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Door {
    Open,
    Held,
}

fn address_ok(address: &str, limits: &Limits) -> bool {
    address.len() <= limits.address_chars
        && address.matches('@').count() == 1
        && !address.starts_with('@')
        && !address.ends_with('@')
        && address.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'_' | b'@' | b'+'))
}

/// The test mailboxes go: every account with one of the two names. The last line says how many are left.
const END: &str = r#"testers() { cli query Account --json --fields name 2>/dev/null | grep -E '"name":"azlin-check-[ab]"' | sed -n 's/.*"id":"\([^"]*\)".*/\1/p'; }
for id in $(testers); do cli delete Account --ids "$id" >/dev/null 2>&1 || true; done
echo "AZ-LEFT=$(testers | wc -l | tr -d ' ')"
"#;

/// The questions. `one` and the mails are asked for each mailbox; the numbers are those of the list the script was made for.
const ASK: &str = r#"T=$(mktemp -d)
trap 'rm -rf "$T"' EXIT
ask() { curl -s --max-time 20 --resolve "$HOST:993:127.0.0.1" --resolve "$HOST:465:127.0.0.1" --resolve "$HOST:443:127.0.0.1" "$@"; }
# the server takes five connections in a second from one address: the check stays below
smtp() { sleep 0.3; ask "$@"; }
code() { C=0; "$@" >/dev/null 2>&1 || C=$?; }
one() {
  code ask -K "$T/a$1" "imaps://$HOST/" -X NOOP; echo "AZ-IMAP=$1 $C"
  if [ "$C" = 0 ]; then : > "$T/reads$1"; fi
  code smtp -K "$T/a$1" "smtps://$HOST:465" -X NOOP; echo "AZ-SMTP=$1 $C"
}
# the path of an smtp address is the name curl greets with; without one it is the name of the file, and a server refuses a name without a dot
letter() {
  # letter <from> <to> <subject>
  printf 'From: %s\r\nTo: %s\r\nSubject: Azlin test mail %s\r\nMessage-ID: <%s@azlin.invalid>\r\nDate: %s\r\n\r\nThis mail was sent by Azlin Workspace to try the mail server. It is deleted again.\r\n' "$1" "$2" "$3" "$3" "$(LC_ALL=C date -u '+%a, %d %b %Y %H:%M:%S +0000')" > "$T/mail"
}
hand_in() {
  # hand_in <number> <from> <to> <subject>: as a mail program, signed in
  letter "$2" "$3" "$4"
  code smtp -K "$T/a$1" "smtps://$HOST:465/probe.example.net" --mail-from "$2" --mail-rcpt "$3" -T "$T/mail"
  if [ "$C" = 0 ]; then : > "$T/sent$1"; fi
}
# nobody waits for a mail that was not taken, or that cannot be read
awaited() { if [ -e "$T/sent$1" ] && [ -e "$T/reads$2" ]; then LEFT="$LEFT $1:$2:$3"; fi; }
take() {
  # take <number> <subject>: the mail is there; it is read into $T/got and deleted
  for box in INBOX 'Junk%20Mail'; do
    U=$(ask -K "$T/a$1" "imaps://$HOST/$box" -X "UID SEARCH SUBJECT \"$2\"" 2>/dev/null | tr -d '\r' | awk '$2 == "SEARCH" && $3 ~ /^[0-9]+$/ { print $3; exit }' || true)
    if [ -n "$U" ]; then
      ask -K "$T/a$1" "imaps://$HOST/$box;UID=$U" > "$T/got" 2>/dev/null || true
      grep -q "$2" "$T/got" || return 1
      ask -K "$T/a$1" "imaps://$HOST/$box" -X "UID STORE $U +FLAGS.SILENT (\\Deleted)" >/dev/null 2>&1 || true
      ask -K "$T/a$1" "imaps://$HOST/$box" -X "UID EXPUNGE $U" >/dev/null 2>&1 || true
      return 0
    fi
  done
  return 1
}
"#;

impl MailCheck<'_> {
    fn testers(&self) -> Vec<String> {
        TESTERS.iter().map(|name| format!("{name}@{}", self.domain)).collect()
    }

    /// Makes the two test mailboxes. Run again, they get a new password.
    ///
    /// # Errors
    ///
    /// The connection fails, or the server does not make them.
    pub fn begin(&self) -> Outcome<Testers> {
        let listing = run_step(self.ssh, self.target, StepId::Configure, &domains_script(), 120, &[], self.limits)?;
        let domains = parse_domains(&listing.stdout, self.limits);
        let id = domains.iter().find(|(_, name)| name.eq_ignore_ascii_case(self.domain)).map(|(id, _)| id.as_str()).ok_or_else(|| Words::new("azworkspace-mail-no-domain").arg("domain", self.domain))?;
        let plan: String = TESTERS.iter().map(|name| mailbox_plan(name, id, None)).collect();
        let script = mailbox_script(&plan).ok_or_else(|| Words::new("azworkspace-install-script-unsafe"))?;
        let output = run_step(self.ssh, self.target, StepId::Configure, &format!("# azlin-mail-check:begin\n{script}"), 120, &[], self.limits)?;
        parse_secret(&output.stdout, self.limits).map(Testers).ok_or_else(|| Words::new("azworkspace-mailcheck-no-tester"))
    }

    /// Takes the test mailboxes away again, with the mail that is in them.
    ///
    /// # Errors
    ///
    /// The connection fails, or one of them is still there.
    pub fn end(&self) -> Outcome<()> {
        let output = run_step(self.ssh, self.target, StepId::Configure, &format!("# azlin-mail-check:end\n{PRELUDE}{CLI_FUNCTION}{END}"), 120, &[], self.limits)?;
        match values(&output.stdout, "AZ-LEFT", 10).first() {
            Some(&"0") => Ok(()),
            Some(_) | None => Err(Words::new("azworkspace-mailcheck-tester-left").arg("name", TESTERS[0])),
        }
    }

    /// The mailboxes that are asked, the test mailboxes first.
    fn asked(&self, testers: Option<&Testers>) -> Vec<Account> {
        let mut all: Vec<Account> = testers.map(|t| self.testers().into_iter().map(|address| Account { address, password: t.0.clone() }).collect()).unwrap_or_default();
        all.extend(self.accounts.iter().filter(|a| address_ok(&a.address, self.limits) && !a.password.expose().contains(['\n', '\r'])).take(MAX_ACCOUNTS).cloned());
        all
    }

    fn script(&self, all: &[Account], nonce: &str) -> String {
        let mut s = format!("# azlin-mail-check:ask\n{PRELUDE}HOST={}\n{ASK}", sh_quote(self.mail_host));
        for (n, account) in all.iter().enumerate() {
            let quoted = |text: &str| text.replace('\\', "\\\\").replace('"', "\\\"");
            let line = format!("user = \"{}:{}\"", quoted(&account.address), quoted(account.password.expose()));
            let _ = writeln!(s, "printf '%s\\n' {} > \"$T/a{n}\"", sh_quote(&line)); // drop: a String takes every line
        }
        for n in 0..all.len() {
            let _ = writeln!(s, "one {n}"); // drop: a String takes every line
        }
        let ring = ring(all);
        for (from, to) in &ring {
            let _ = writeln!(s, "hand_in {from} {} {} {nonce}x{from}x; echo \"AZ-SENT={from} $C\"", sh_quote(&all[*from].address), sh_quote(&all[*to].address)); // drop: a String takes every line
        }
        // as another server hands it in: no sign-in, on the port for other servers
        if let Some(first) = all.first() {
            let to = sh_quote(&first.address);
            let _ = writeln!(s, "letter probe@example.net {to} {nonce}xin\ncode smtp \"smtp://127.0.0.1:25/probe.example.net\" --mail-from probe@example.net --mail-rcpt {to} -T \"$T/mail\"\necho \"AZ-IN=$C\"\nif [ \"$C\" = 0 ]; then : > \"$T/sentin\"; fi"); // drop: a String takes every line
        }
        s.push_str("letter probe@example.net stranger@azlin.invalid stranger\necho \"AZ-STRANGER=$(smtp -o /dev/null -w '%{response_code}' 'smtp://127.0.0.1:25/probe.example.net' --mail-from probe@example.net --mail-rcpt stranger@azlin.invalid -T \"$T/mail\" 2>/dev/null || true)\"\n");
        if !all.is_empty() {
            s.push_str("for w in cal card; do echo \"AZ-DAV=$w $(ask -K \"$T/a0\" -X PROPFIND -H 'Depth: 0' -o /dev/null -w '%{http_code}' \"https://$HOST/dav/$w/\" 2>/dev/null || true)\"; done\n");
            let waits: Vec<String> = ring.iter().map(|(from, to)| format!("awaited {from} {to} {nonce}x{from}x")).chain([format!("awaited in 0 {nonce}xin")]).collect();
            let _ = write!(
                s,
                "LEFT=''\n{}\nBEGAN=$(date +%s)\nwhile [ -n \"$LEFT\" ]; do\n  NEXT=''\n  for w in $LEFT; do\n    F=${{w%%:*}}; R=${{w#*:}}; N=${{R#*:}}; R=${{R%%:*}}\n    if take \"$R\" \"$N\"; then\n      echo \"AZ-GOT=$F $N $(($(date +%s) - BEGAN))\"\n      if [ \"$F\" = 0 ]; then echo \"AZ-RAW=$(base64 < \"$T/got\" | tr -d '\\n')\"; fi\n    else NEXT=\"$NEXT $w\"; fi\n  done\n  LEFT=$NEXT\n  if [ $(($(date +%s) - BEGAN)) -ge {WAIT_SECONDS} ]; then break; fi\n  if [ -n \"$LEFT\" ]; then sleep 1; fi\ndone\n",
                waits.join("\n")
            ); // drop: a String takes every line
        }
        s.push_str("echo AZ-ASKED=1\n");
        s
    }

    /// Asks everything. `testers`: the test mailboxes of [`MailCheck::begin`]; without them only the mailboxes with a password are asked.
    ///
    /// # Errors
    ///
    /// The connection fails, or the script does. A mail that does not arrive is no error: it is a line.
    pub fn look(&self, testers: Option<&Testers>, door: Door) -> Outcome<Checked> {
        let mut random = [0u8; 8];
        getrandom::getrandom(&mut random).map_err(|_| Words::new("azworkspace-ssh-random-failed"))?;
        let nonce: String = format!("azt{}", random.iter().map(|b| format!("{b:02x}")).collect::<String>());
        let all = self.asked(testers);
        let secrets: Vec<&str> = all.iter().map(|a| a.password.expose()).collect();
        let seconds = WAIT_SECONDS + 60 + 30 * all.len() as u64;
        let output = run_step(self.ssh, self.target, StepId::Verify, &self.script(&all, &nonce), seconds, &secrets, self.limits)?;
        if values(&output.stdout, "AZ-ASKED", 4).is_empty() {
            return Err(Words::new("azworkspace-mailcheck-no-answer"));
        }
        let mut lines = self.read(&output.stdout, &all, &nonce);
        lines.extend(self.from_here(door));
        lines.sort_by(|a, b| a.proof.cmp(&b.proof));
        Ok(Checked { lines })
    }

    /// The answers of the script as lines.
    fn read(&self, stdout: &str, all: &[Account], nonce: &str) -> Vec<Line> {
        let mut lines = Vec::new();
        let pairs = |key: &str| -> Vec<(String, String)> { values(stdout, key, 200).iter().filter_map(|v| v.split_once(' ')).map(|(a, b)| (a.to_string(), b.trim().to_string())).collect() };
        let said = |key: &str, n: &str| pairs(key).into_iter().find(|(a, _)| a == n).map(|(_, b)| b);
        for (n, account) in all.iter().enumerate() {
            for (key, way) in [("AZ-IMAP", Way::Imap), ("AZ-SMTP", Way::Smtp)] {
                let proof = Proof::SignIn { address: account.address.clone(), way };
                let code = said(key, &n.to_string()).and_then(|c| c.parse().ok()).unwrap_or(-1);
                lines.push(sign_in(proof, &account.address, way, code));
            }
        }
        let got = |from: &str, subject: &str| pairs("AZ-GOT").into_iter().find_map(|(a, rest)| (a == from).then(|| rest.strip_prefix(subject)?.trim().parse::<u64>().ok()).flatten());
        for (from, to) in ring(all) {
            let (a, b) = (&all[from].address, &all[to].address);
            let proof = Proof::Mail { from: a.clone(), to: b.clone() };
            let sent = said("AZ-SENT", &from.to_string()).as_deref() == Some("0");
            let line = match got(&from.to_string(), &format!("{nonce}x{from}x")) {
                Some(seconds) if sent => Line::new(proof, Found::Good, Words::new("azworkspace-mailcheck-mail-ok").arg("from", a).arg("to", b).arg("seconds", seconds)),
                Some(_) | None if !sent => Line::new(proof, Found::Bad, Words::new("azworkspace-mailcheck-mail-not-sent").arg("from", a)),
                Some(_) | None => Line::new(proof, Found::Bad, Words::new("azworkspace-mailcheck-mail-late").arg("from", a).arg("to", b)),
            };
            lines.push(line);
        }
        if !all.is_empty() {
            lines.push(match got("in", &format!("{nonce}xin")) {
                Some(_) => Line::new(Proof::Incoming, Found::Good, Words::new("azworkspace-mailcheck-incoming-ok")),
                None => Line::new(Proof::Incoming, Found::Bad, Words::new("azworkspace-mailcheck-incoming-bad")),
            });
        }
        lines.push(match values(stdout, "AZ-STRANGER", 10).first().and_then(|c| c.trim().parse::<u16>().ok()) {
            Some(500..=599) => Line::new(Proof::Stranger, Found::Good, Words::new("azworkspace-mailcheck-stranger-ok")),
            Some(200..=399) => Line::new(Proof::Stranger, Found::Bad, Words::new("azworkspace-mailcheck-stranger-bad")),
            Some(_) | None => Line::new(Proof::Stranger, Found::NotTested, Words::new("azworkspace-mailcheck-stranger-unknown")),
        });
        for (name, proof, what) in [("cal", Proof::Calendar, "CalDAV"), ("card", Proof::Contacts, "CardDAV")] {
            if let Some(code) = said("AZ-DAV", name) {
                lines.push(if code == "207" {
                    Line::new(proof, Found::Good, Words::new("azworkspace-mailcheck-dav-ok").arg("what", what))
                } else {
                    Line::new(proof, Found::Bad, Words::new("azworkspace-mailcheck-dav-bad").arg("what", what).arg("code", code))
                });
            }
        }
        if let Some(mail) = values(stdout, "AZ-RAW", MAX_MAIL).first().and_then(|raw| decode(raw)) {
            lines.push(match self.names.signature(&mail, self.domain) {
                Signature::Good => Line::new(Proof::Signature, Found::Good, Words::new("azworkspace-mailcheck-signature-ok").arg("domain", self.domain)),
                Signature::Bad => Line::new(Proof::Signature, Found::Bad, Words::new("azworkspace-mailcheck-signature-bad").arg("domain", self.domain)),
                Signature::Unknown => Line::new(Proof::Signature, Found::NotTested, Words::new("azworkspace-mailcheck-signature-unknown").arg("domain", self.domain)),
            });
        }
        let others = self.mailboxes.saturating_sub(self.accounts.len());
        if others > 0 {
            lines.push(Line::new(Proof::Others, Found::NotTested, Words::new("azworkspace-mailcheck-others").arg("count", others)));
        }
        lines
    }

    /// What is seen from this computer: the ports, and the records in DNS.
    fn from_here(&self, door: Door) -> Vec<Line> {
        let mut lines = Vec::new();
        for port in PORTS {
            if port == 25 && door == Door::Held {
                continue;
            }
            let answers = (0..PORT_TRIES).any(|n| {
                if n > 0 {
                    std::thread::sleep(Duration::from_secs(1));
                }
                self.reach.can_connect(&self.target.host, port)
            });
            lines.push(match (answers, port) {
                (true, _) => Line::new(Proof::Port(port), Found::Good, Words::new("azworkspace-mailcheck-port-ok").arg("port", port)),
                // most networks at home let nobody out to port 25: that says nothing about the server
                (false, 25) => Line::new(Proof::Port(port), Found::NotTested, Words::new("azworkspace-mailcheck-port-25").arg("port", port)),
                (false, _) => Line::new(Proof::Port(port), Found::Bad, Words::new("azworkspace-mailcheck-port-bad").arg("port", port)),
            });
        }
        for (proof, name, begins, what) in [(Proof::Spf, self.domain.to_string(), "v=spf1", "SPF"), (Proof::Dmarc, format!("_dmarc.{}", self.domain), "v=DMARC1", "DMARC")] {
            let text = self.names.txt(&name).map(|all| all.into_iter().find(|text| text.starts_with(begins)).unwrap_or_default());
            let (found, key) = match text.as_deref() {
                Some("") => (Found::Bad, "azworkspace-mailcheck-record-none"),
                Some(_) => (Found::Good, "azworkspace-mailcheck-record-ok"),
                None => (Found::NotTested, "azworkspace-mailcheck-record-unknown"),
            };
            lines.push(Line { text: text.unwrap_or_default(), ..Line::new(proof, found, Words::new(key).arg("what", what).arg("domain", self.domain)) });
        }
        lines.push(Line::new(Proof::FromOutside, Found::NotTested, Words::new("azworkspace-mailcheck-outside")));
        lines
    }

    /// The whole check on its own ("Test mail"): the test mailboxes are made, everything is asked, and they are taken away.
    ///
    /// # Errors
    ///
    /// The connection fails, the test mailboxes cannot be made, or the script fails.
    pub fn run(&self) -> Outcome<Checked> {
        let testers = self.begin()?;
        let checked = self.look(Some(&testers), Door::Open);
        let ended = self.end();
        let checked = checked?;
        ended.map(|()| checked)
    }
}

/// Each mailbox sends to the next one, the last one to the first.
fn ring(all: &[Account]) -> Vec<(usize, usize)> {
    if all.len() < 2 {
        return Vec::new();
    }
    (0..all.len()).map(|n| (n, (n + 1) % all.len())).collect()
}

/// The sentence of a sign-in from the exit code of curl.
fn sign_in(proof: Proof, address: &str, way: Way, code: i32) -> Line {
    let (found, key) = match code {
        0 => (Found::Good, "azworkspace-mailcheck-sign-ok"),
        67 => (Found::Bad, "azworkspace-mailcheck-sign-refused"),
        51 | 60 => (Found::Bad, "azworkspace-mailcheck-sign-certificate"),
        7 | 28 => (Found::Bad, "azworkspace-mailcheck-sign-closed"),
        _ => (Found::Bad, "azworkspace-mailcheck-sign-failed"),
    };
    Line::new(proof, found, Words::new(key).arg("address", address).arg("way", way.name()).arg("code", code))
}

fn decode(text: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.decode(text.trim()).ok().filter(|mail| !mail.is_empty())
}

/// What changed in DNS between two checks, for the user to look at.
#[must_use]
pub fn records_changed(before: &Checked, after: &Checked) -> Vec<Words> {
    let text = |checked: &Checked, proof: &Proof| checked.lines.iter().find(|line| line.proof == *proof && line.found != Found::NotTested).map(|line| line.text.clone());
    [(Proof::Spf, "SPF"), (Proof::Dmarc, "DMARC")]
        .iter()
        .filter(|(proof, _)| matches!((text(before, proof), text(after, proof)), (Some(a), Some(b)) if a != b))
        .map(|(_, what)| Words::new("azworkspace-mailcheck-record-changed").arg("what", *what))
        .collect()
}

/// What the checks around an update found, and how long the server took no mail.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AroundUpdate {
    /// `None`: this press did not ask before the update.
    pub before: Option<Checked>,
    pub after: Option<Checked>,
    /// From the moment incoming mail was held to the moment it was let in again. `None` when an earlier press held it.
    pub silent: Option<Duration>,
    /// Something of the check was left behind, in words.
    pub left: Option<Words>,
}

/// A clock for [`AroundUpdate::silent`].
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Silence(Option<Instant>);

impl Silence {
    pub(crate) fn begins(&mut self) {
        self.0 = Some(Instant::now());
    }

    pub(crate) fn lasted(self) -> Option<Duration> {
        self.0.map(|at| at.elapsed())
    }
}

/// The mailboxes of `lines` that were signed in to, for a count.
#[must_use]
pub fn signed_in(checked: &Checked) -> usize {
    checked.lines.iter().filter(|line| line.found == Found::Good).filter_map(|line| if let Proof::SignIn { address, .. } = &line.proof { Some(address.as_str()) } else { None }).collect::<BTreeSet<_>>().len()
}

#[cfg(test)]
#[path = "mail_check_test.rs"]
mod mail_check_test;
