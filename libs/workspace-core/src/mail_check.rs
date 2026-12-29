//! The check of a mail server that is in use: does mail still work, for the mailboxes this computer has the password of and for two
//! test mailboxes of the app? It is asked before an update and after it ([`crate::upgrade_run`]), and on its own at any time.
//!
//! One script on the server asks it everything a mail program asks, over TLS and by its name, on the loopback: the sign-in over IMAP
//! and SMTP with the certificate checked, a mail from each mailbox to the next one, which is read back and deleted, a mail as another
//! server hands it in, a stranger who wants to send to a third domain, calendar and contacts ([`MailCheck::look`]). What needs the
//! outside is asked on its own ([`MailCheck::look_outside`]): the ports as this computer sees them, the certificate as others see it, and
//! the SPF and DMARC records.
//!
//! The two test mailboxes ([`Testers`]) have a random name for each run, and only the run that made them takes them away: two people who
//! test at once do not meet, and nobody's mailbox is touched. The server makes their password, which is used here and kept nowhere. Made
//! before an update, they are part of its data: they show that a mailbox of before signs in after it. Mail goes between the two of them
//! only; a mailbox of a person is signed in to and nothing else. A password is in the text of the script (the standard input of the
//! shell) and in a file only this script reads, never in an argument, a sentence or a result.
//!
//! One red line is not a fault yet: before something is decided, it is asked again ([`MailCheck::settle`]).

use std::{
    collections::BTreeSet,
    fmt::Write as _,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use crate::{
    checks::Level,
    limits::Limits,
    mail_update_scripts::JOURNAL_FILE,
    ssh::{Output, SshTransport, Target},
    stalwart_plan::{domains_script, mailbox_plan, mailbox_script, parse_domains, parse_secret, sh_quote, values, Secret, StepId, CLI_FUNCTION, PRELUDE},
    stalwart_ssh::{failure, Reach},
    upgrade_run::MARKER_FILE,
    words::{Outcome, Words},
};

/// What the names of the test mailboxes begin with.
const TESTER: &str = "azlin-check-";
/// So many times a line has to be red before something is decided because of it, and so long it waits in between: 90 seconds in all.
pub const LOOKS: u32 = 3;
pub const BETWEEN_LOOKS: Duration = Duration::from_secs(45);
/// How long the script waits for the mails, in seconds.
pub const WAIT_SECONDS: u64 = 40;
/// The ports a mail program and other servers use, as this computer sees them.
static PORTS: [u16; 4] = [25, 443, 465, 993];
/// How often a port that does not answer is asked: a short gap of the network here is no fault of the server.
const PORT_TRIES: u32 = 3;
/// The most mailboxes with a password that are signed in to.
pub const MAX_ACCOUNTS: usize = 20;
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
    #[must_use]
    pub const fn name(self) -> &'static str {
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
    /// The certificate, by the name of the server and without a detour.
    Certificate,
    Spf,
    Dmarc,
    /// A mail from the internet: the app has no way to send one.
    FromOutside,
    /// The mailboxes whose password is not on this computer.
    Others,
}

/// Who decides when something that worked does not work any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Asked on the server itself, while nobody else reaches it: an update that breaks it is taken back.
    Server,
    /// Asked from outside, when people use the new version already: the person decides.
    Outside,
    /// Not on the server, or not tested: it is told.
    Told,
}

impl Proof {
    #[must_use]
    pub const fn side(&self) -> Side {
        match self {
            Proof::SignIn { .. } | Proof::Mail { .. } | Proof::Incoming | Proof::Signature | Proof::Stranger | Proof::Calendar | Proof::Contacts => Side::Server,
            Proof::Port(_) | Proof::Certificate => Side::Outside,
            Proof::Spf | Proof::Dmarc | Proof::FromOutside | Proof::Others => Side::Told,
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

/// What a check says against one of before.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Nothing is worse, and something works that did not.
    Better,
    Same,
    /// What worked and does not any more.
    Worse(Vec<Words>),
    /// What worked and got no answer now: nobody knows.
    NotAsked(Vec<Words>),
}

impl Checked {
    /// What works: the part of the check that is kept with an update that was begun.
    #[must_use]
    pub fn good(&self) -> Vec<Proof> {
        self.lines.iter().filter(|line| line.found == Found::Good && line.proof.side() != Side::Told).map(|line| line.proof.clone()).collect()
    }

    /// This check against what worked before (`good`), as far as `side` goes. What was broken before is no fault of the update.
    pub fn against(&self, good: &[Proof], side: Side) -> Verdict {
        let line = |proof: &Proof| self.lines.iter().find(|line| line.proof == *proof);
        let before = || good.iter().filter(|proof| proof.side() == side);
        let worse: Vec<Words> = before().filter_map(line).filter(|line| line.found == Found::Bad).map(|line| line.words.clone()).collect();
        if !worse.is_empty() {
            return Verdict::Worse(worse);
        }
        let silent: Vec<Words> = before()
            // the key of a signature is asked in the DNS of this computer: no answer there says nothing about the server
            .filter(|proof| **proof != Proof::Signature)
            .filter_map(|proof| match line(proof) {
                Some(line) if line.found == Found::Good => None,
                Some(line) => Some(line.words.clone()),
                None => Some(Words::new("azworkspace-mailcheck-no-answer")),
            })
            .collect();
        if !silent.is_empty() {
            return Verdict::NotAsked(silent);
        }
        if self.lines.iter().any(|line| line.found == Found::Good && line.proof.side() == side && !good.contains(&line.proof)) {
            Verdict::Better
        } else {
            Verdict::Same
        }
    }

    /// Nothing that was tested is broken.
    #[must_use]
    pub fn works(&self) -> bool {
        self.lines.iter().all(|line| line.found != Found::Bad)
    }

    /// The same question asked again: what was good once is good.
    fn and(mut self, later: Checked) -> Checked {
        for line in later.lines {
            let rank = |found: &Found| match found {
                Found::NotTested => 0,
                Found::Bad => 1,
                Found::Good => 2,
            };
            match self.lines.iter_mut().find(|known| known.proof == line.proof) {
                Some(known) if rank(&known.found) < rank(&line.found) => *known = line,
                Some(_) => {}
                None => self.lines.push(line),
            }
        }
        self.lines.sort_by(|a, b| a.proof.cmp(&b.proof));
        self
    }

    /// Both parts of a check as one list.
    #[must_use]
    pub fn with(mut self, other: Checked) -> Checked {
        self.lines.extend(other.lines);
        self.lines.sort_by(|a, b| a.proof.cmp(&b.proof));
        self
    }
}

/// Why there is no answer to a check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoLook {
    /// The server cannot be reached from here: that says nothing about its mail.
    Lost(Words),
    /// The server was reached, and it says no.
    No(Words),
}

impl NoLook {
    #[must_use]
    pub fn words(self) -> Words {
        match self {
            NoLook::Lost(words) | NoLook::No(words) => words,
        }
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

/// TXT records by their name, for example the public key of a signature at `s1._domainkey.example.org`. An update asks them once, before it begins, and
/// checks each later signature with them: a DNS that is away for a moment then says nothing against the new version.
pub type KeptRecords = std::collections::BTreeMap<String, Vec<String>>;

/// Checks the signature of a domain over a mail with the records that were kept: `mail_names::signed_with`, or a stand-in of a test.
pub type SignedWith = fn(&[u8], &str, &KeptRecords) -> Signature;

/// [`Names`] that knows the kept records only.
pub struct KeptNames<'a> {
    pub records: &'a KeptRecords,
    pub signed_with: SignedWith,
}

impl Names for KeptNames<'_> {
    fn signature(&self, bytes: &[u8], domain: &str) -> Signature {
        (self.signed_with)(bytes, domain, self.records)
    }

    fn txt(&self, name: &str) -> Option<Vec<String>> {
        self.records.get(name).cloned()
    }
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
    /// How long it waits before it asks again ([`BETWEEN_LOOKS`]).
    pub between: Duration,
    pub limits: &'a Limits,
}

/// The test mailboxes of one run, with the password the server made for them.
#[derive(Clone, Debug)]
pub struct Testers {
    run: String,
    password: Secret,
}

impl Testers {
    /// The part of the names that is different in each run.
    #[must_use]
    pub fn run(&self) -> &str {
        &self.run
    }
}

/// The names of the two test mailboxes of `run`.
pub(crate) fn names_of(run: &str) -> [String; 2] {
    ["a", "b"].map(|one| format!("{TESTER}{run}-{one}"))
}

/// Whether `run` is the name of a run: it goes into scripts.
#[must_use]
pub fn valid_run(run: &str) -> bool {
    (8..=40).contains(&run.len()) && run.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b) || b == b'-')
}

fn random_hex() -> Outcome<String> {
    let mut random = [0u8; 8];
    getrandom::getrandom(&mut random).map_err(|_| Words::new("azworkspace-ssh-random-failed"))?;
    Ok(random.iter().map(|b| format!("{b:02x}")).collect())
}

/// Whose test mailboxes are made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose<'a> {
    /// A test, or the look before an update: while another update is not ended, there is none.
    New,
    /// An update that was begun with test mailboxes of this run: they get a new password.
    GoesOn(&'a str),
}

fn address_ok(address: &str, limits: &Limits) -> bool {
    address.len() <= limits.address_chars
        && address.matches('@').count() == 1
        && !address.starts_with('@')
        && !address.ends_with('@')
        && address.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'_' | b'@' | b'+'))
}

/// The test mailboxes of this run go. The last line says how many are left; a server that does not answer does not say 0.
const END: &str = r#"testers() {
  ALL=$(cli query Account --json --fields name 2>/dev/null) || return 1
  printf '%s\n' "$ALL" | grep -E '"name":"(@@NAMES@@)"' | sed -n 's/.*"id":"\([^"]*\)".*/\1/p'
}
unknown() { echo 'AZ-LEFT=unknown'; exit 0; }
IDS=$(testers) || unknown
for id in $IDS; do cli delete Account --ids "$id" >/dev/null 2>&1 || true; done
IDS=$(testers) || unknown
echo "AZ-LEFT=$(printf '%s\n' "$IDS" | grep -c . || true)"
"#;

/// No test beside an update that is not ended: the record of an update is on the disk from its first step to its end.
const NO_UPDATE: &str = "for f in @@RECORDS@@; do if $SUDO test -f \"$f\"; then echo 'AZ-ERROR=update' >&2; exit 37; fi; done\n";

/// The certificate, by the name of the server as everybody finds it. A port that is not reached from here says nothing: a server behind
/// a router does not reach its own name.
const OUTSIDE: &str = r#"for u in smtps://$HOST:465 imaps://$HOST:993 https://$HOST:443/; do
  C=0; curl -s --noproxy '*' --connect-timeout 5 --max-time 15 -o /dev/null "$u" </dev/null >/dev/null 2>&1 || C=$?
  echo "AZ-CERT=$C"
done
"#;

/// The questions. `one` and the mails are asked for each mailbox; the numbers are those of the list the script was made for.
const ASK: &str = r#"umask 077
T=$(mktemp -d -p /dev/shm 2>/dev/null || mktemp -d)
trap 'rm -rf "$T"' EXIT
# the shell of Debian does not clear up when a signal ends it
trap 'exit 1' HUP INT TERM PIPE
ask() { curl -s --max-time 20 --resolve "$HOST:993:127.0.0.1" --resolve "$HOST:465:127.0.0.1" --resolve "$HOST:443:127.0.0.1" "$@"; }
# the server takes five connections in a second from one address: the check stays below
smtp() { sleep 0.3; ask "$@"; }
imap() { sleep 0.2; ask "$@"; }
code() { C=0; "$@" >/dev/null 2>&1 || C=$?; }
one() {
  code imap -K "$T/a$1" "imaps://$HOST/" -X NOOP; echo "AZ-IMAP=$1 $C"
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
    U=$(imap -K "$T/a$1" "imaps://$HOST/$box" -X "UID SEARCH SUBJECT \"$2\"" 2>/dev/null | tr -d '\r' | awk '$2 == "SEARCH" && $3 ~ /^[0-9]+$/ { print $3; exit }' || true)
    if [ -n "$U" ]; then
      imap -K "$T/a$1" "imaps://$HOST/$box;UID=$U" > "$T/got" 2>/dev/null || true
      grep -q "$2" "$T/got" || return 1
      imap -K "$T/a$1" "imaps://$HOST/$box" -X "UID STORE $U +FLAGS.SILENT (\\Deleted)" >/dev/null 2>&1 || true
      imap -K "$T/a$1" "imaps://$HOST/$box" -X "UID EXPUNGE $U" >/dev/null 2>&1 || true
      return 0
    fi
  done
  return 1
}
stranger() {
  # what the server says to somebody who names a third domain. It ends there: a server that says yes is not given a mail to pass on
  {
    sleep 1; printf 'EHLO probe.example.net\r\n'; sleep 0.5; printf 'MAIL FROM:<probe@example.net>\r\n'; sleep 0.5
    printf 'RCPT TO:<stranger@azlin.invalid>\r\n'; sleep 1; printf 'QUIT\r\n'; sleep 0.5
  } | curl -s --max-time 15 telnet://127.0.0.1:25 2>/dev/null | tr -d '\r' | awk '/^[0-9][0-9][0-9] / { n++; if (n == 3 && $1 !~ /^2/) exit; if (n == 4) { print $1; exit } }'
}
"#;

impl MailCheck<'_> {
    /// Runs a script of the check that must exit with 0.
    fn step(&self, step: StepId, script: &str, seconds: u64, secrets: &[&str]) -> Result<Output, NoLook> {
        let output = self.ssh.run(self.target, script, Duration::from_secs(seconds)).map_err(NoLook::Lost)?;
        match output.code {
            0 => Ok(output),
            37 if output.stderr.contains("AZ-ERROR=update") => Err(NoLook::No(Words::new("azworkspace-mailcheck-update-runs"))),
            _ => Err(NoLook::No(failure(step, &output, secrets, self.limits))),
        }
    }

    /// Makes the two test mailboxes.
    ///
    /// # Errors
    ///
    /// The connection fails, the server does not have the domain, or it does not make them.
    pub fn begin(&self, purpose: Purpose<'_>) -> Result<Testers, NoLook> {
        let listing = self.step(StepId::Configure, &domains_script(), 120, &[])?;
        let domains = parse_domains(&listing.stdout, self.limits);
        let id = domains.iter().find(|(_, name)| name.eq_ignore_ascii_case(self.domain)).map(|(id, _)| id.as_str()).ok_or_else(|| NoLook::No(Words::new("azworkspace-mail-no-domain").arg("domain", self.domain)))?;
        let (run, guard) = match purpose {
            Purpose::New => (random_hex().map_err(NoLook::No)?, format!("{PRELUDE}{}", NO_UPDATE.replace("@@RECORDS@@", &format!("{JOURNAL_FILE} {MARKER_FILE}")))),
            Purpose::GoesOn(run) if valid_run(run) => (run.to_string(), String::new()),
            Purpose::GoesOn(_) => return Err(NoLook::No(Words::new("azworkspace-upgrade-marker-unreadable"))),
        };
        let plan: String = names_of(&run).iter().map(|name| mailbox_plan(name, id, None)).collect();
        let script = mailbox_script(&plan).ok_or_else(|| NoLook::No(Words::new("azworkspace-install-script-unsafe")))?;
        let output = self.step(StepId::Configure, &format!("# azlin-mail-check:begin\n{guard}{script}"), 120, &[])?;
        let password = parse_secret(&output.stdout, self.limits).ok_or_else(|| NoLook::No(Words::new("azworkspace-mailcheck-no-tester")))?;
        Ok(Testers { run, password })
    }

    /// Takes the test mailboxes of `run` away again, with the mail that is in them.
    ///
    /// # Errors
    ///
    /// Nobody can say that both are gone: the sentence names them.
    pub fn end(&self, run: &str) -> Outcome<()> {
        let left = || Words::new("azworkspace-mailcheck-tester-left").arg("name", names_of(run).join(", "));
        if !valid_run(run) {
            return Err(left());
        }
        let script = format!("# azlin-mail-check:end\n{PRELUDE}{CLI_FUNCTION}{}", END.replace("@@NAMES@@", &names_of(run).join("|")));
        let output = self.step(StepId::Configure, &script, 120, &[]).map_err(|_| left())?;
        match values(&output.stdout, "AZ-LEFT", 10).first() {
            Some(&"0") => Ok(()),
            Some(_) | None => Err(left()),
        }
    }

    /// Whether the sign-in of this mailbox can be asked: the address and the password stay in their line of the script.
    #[must_use]
    pub fn can_ask(account: &Account, limits: &Limits) -> bool {
        address_ok(&account.address, limits) && !account.password.expose().contains(['\n', '\r'])
    }

    /// The mailboxes that are asked, the test mailboxes first.
    fn asked(&self, testers: &Testers) -> Vec<Account> {
        let mut all: Vec<Account> = names_of(&testers.run).iter().map(|name| Account { address: format!("{name}@{}", self.domain), password: testers.password.clone() }).collect();
        all.extend(self.accounts.iter().filter(|a| Self::can_ask(a, self.limits)).take(MAX_ACCOUNTS).cloned());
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
        for (from, to) in &RING {
            let _ = writeln!(s, "hand_in {from} {} {} {nonce}x{from}x; echo \"AZ-SENT={from} $C\"", sh_quote(&all[*from].address), sh_quote(&all[*to].address)); // drop: a String takes every line
        }
        // as another server hands it in: no sign-in, on the port for other servers
        if let Some(first) = all.first() {
            let to = sh_quote(&first.address);
            let _ = writeln!(s, "letter probe@example.net {to} {nonce}xin\ncode smtp \"smtp://127.0.0.1:25/probe.example.net\" --mail-from probe@example.net --mail-rcpt {to} -T \"$T/mail\"\necho \"AZ-IN=$C\"\nif [ \"$C\" = 0 ]; then : > \"$T/sentin\"; fi"); // drop: a String takes every line
        }
        s.push_str("echo \"AZ-STRANGER=$(stranger || true)\"\n");
        if !all.is_empty() {
            s.push_str("for w in cal card; do echo \"AZ-DAV=$w $(ask -K \"$T/a0\" -X PROPFIND -H 'Depth: 0' -o /dev/null -w '%{http_code}' \"https://$HOST/dav/$w/\" 2>/dev/null || true)\"; done\n");
            let waits: Vec<String> = RING.iter().map(|(from, to)| format!("awaited {from} {to} {nonce}x{from}x")).chain([format!("awaited in 0 {nonce}xin")]).collect();
            let _ = write!(
                s,
                "LEFT=''\n{}\nBEGAN=$(date +%s)\nwhile [ -n \"$LEFT\" ]; do\n  NEXT=''\n  for w in $LEFT; do\n    F=${{w%%:*}}; R=${{w#*:}}; N=${{R#*:}}; R=${{R%%:*}}\n    if take \"$R\" \"$N\"; then\n      echo \"AZ-GOT=$F $N $(($(date +%s) - BEGAN))\"\n      if [ \"$F\" = 0 ]; then echo \"AZ-RAW=$(base64 < \"$T/got\" | tr -d '\\n')\"; fi\n    else NEXT=\"$NEXT $w\"; fi\n  done\n  LEFT=$NEXT\n  if [ $(($(date +%s) - BEGAN)) -ge {WAIT_SECONDS} ]; then break; fi\n  if [ -n \"$LEFT\" ]; then sleep 1; fi\ndone\n",
                waits.join("\n")
            ); // drop: a String takes every line
        }
        s.push_str("echo AZ-ASKED=1\n");
        s
    }

    /// Asks everything that can be asked on the server itself, once.
    ///
    /// # Errors
    ///
    /// The connection fails, or the script does. A mail that does not arrive is no error: it is a line.
    pub fn look(&self, testers: &Testers) -> Result<Checked, NoLook> {
        let nonce = format!("azt{}", random_hex().map_err(NoLook::No)?);
        let all = self.asked(testers);
        let secrets: Vec<&str> = all.iter().map(|a| a.password.expose()).collect();
        let seconds = WAIT_SECONDS + 90 + 30 * all.len() as u64;
        let output = self.step(StepId::Verify, &self.script(&all, &nonce), seconds, &secrets)?;
        if values(&output.stdout, "AZ-ASKED", 4).is_empty() {
            return Err(NoLook::No(Words::new("azworkspace-mailcheck-no-answer")));
        }
        let mut lines = self.read(&output.stdout, &all, &nonce);
        lines.sort_by(|a, b| a.proof.cmp(&b.proof));
        Ok(Checked { lines })
    }

    /// Whether one of the test mailboxes can sign in; if not, why.
    ///
    /// # Errors
    ///
    /// Neither can: the sentence of the first one.
    pub fn can_sign_in(&self, testers: &Testers, checked: &Checked) -> Outcome<()> {
        let names = names_of(testers.run());
        let theirs = || checked.lines.iter().filter(|line| matches!(&line.proof, Proof::SignIn { address, .. } if names.iter().any(|name| address.split('@').next() == Some(name))));
        if theirs().any(|line| line.found == Found::Good) {
            return Ok(());
        }
        Err(theirs().next().map_or_else(|| Words::new("azworkspace-mailcheck-no-tester"), |line| line.words.clone()))
    }

    /// Asks again as long as `not_yet` says so: a line is red only when it was red [`LOOKS`] times, [`MailCheck::between`] apart.
    ///
    /// # Errors
    ///
    /// One of the questions got no answer, and the others do not settle it.
    pub fn settle(&self, mut ask: impl FnMut() -> Result<Checked, NoLook>, not_yet: impl Fn(&Checked) -> bool) -> Result<Checked, NoLook> {
        let (mut seen, mut silent) = (None::<Checked>, None);
        for look in 0..LOOKS {
            if look > 0 {
                std::thread::sleep(self.between);
            }
            match ask() {
                Ok(checked) => {
                    let all = match seen.take() {
                        Some(before) => before.and(checked),
                        None => checked,
                    };
                    if !not_yet(&all) {
                        return Ok(all);
                    }
                    seen = Some(all);
                }
                Err(why) => silent = Some(why),
            }
        }
        match (silent, seen) {
            (None, Some(all)) => Ok(all),
            (Some(why), _) => Err(why),
            (None, None) => Err(NoLook::No(Words::new("azworkspace-mailcheck-no-answer"))),
        }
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
        for (from, to) in RING.into_iter().filter(|_| all.len() > 1) {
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
        let others = self.mailboxes.saturating_sub(all.len().saturating_sub(RING.len()));
        if others > 0 {
            lines.push(Line::new(Proof::Others, Found::NotTested, Words::new("azworkspace-mailcheck-others").arg("count", others)));
        }
        lines
    }

    /// What others see: the ports from this computer, the certificate by the name of the server, and the records in DNS.
    ///
    /// # Errors
    ///
    /// The connection to the server fails.
    pub fn look_outside(&self) -> Result<Checked, NoLook> {
        let mut lines = Vec::new();
        for port in PORTS {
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
        let output = self.step(StepId::Verify, &format!("# azlin-mail-check:outside\n{PRELUDE}HOST={}\n{OUTSIDE}", sh_quote(self.mail_host)), 90, &[])?;
        let codes: Vec<i32> = values(&output.stdout, "AZ-CERT", 6).iter().filter_map(|code| code.trim().parse().ok()).collect();
        let (found, key) = if codes.iter().any(|code| matches!(code, 51 | 60)) {
            (Found::Bad, "azworkspace-mailcheck-cert-bad")
        } else if codes.contains(&0) {
            (Found::Good, "azworkspace-mailcheck-cert-ok")
        } else {
            (Found::NotTested, "azworkspace-mailcheck-cert-unknown")
        };
        lines.push(Line::new(Proof::Certificate, found, Words::new(key).arg("host", self.mail_host)));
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
        Ok(Checked { lines })
    }

    /// The whole check on its own ("Test mail"): the test mailboxes are made, everything is asked, and they are taken away.
    ///
    /// # Errors
    ///
    /// The connection fails, an update of this server is not ended, the test mailboxes cannot be made or taken away, or the script fails.
    pub fn run(&self) -> Outcome<Checked> {
        let testers = self.begin(Purpose::New).map_err(NoLook::words)?;
        let checked = self.look(&testers).and_then(|inside| Ok(inside.with(self.look_outside()?)));
        // a mailbox that stays is said first: somebody has to do something about it
        self.end(testers.run())?;
        checked.map_err(NoLook::words)
    }
}

/// The two test mailboxes, the first ones of the list, write to each other.
static RING: [(usize, usize); 2] = [(0, 1), (1, 0)];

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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AroundUpdate {
    /// `None`: this press did not ask before the update.
    pub before: Option<Checked>,
    /// With the new version.
    pub after: Option<Checked>,
    /// With the old version, after the way back.
    pub again: Option<Checked>,
    /// The new version against the old one.
    pub verdict: Verdict,
    /// From the moment the server was stopped to the moment mail came in again. `None` when an earlier press stopped it.
    pub silent: Option<Duration>,
    /// Something of the check was left behind, in words.
    pub left: Option<Words>,
}

impl Default for AroundUpdate {
    fn default() -> AroundUpdate {
        AroundUpdate { before: None, after: None, again: None, verdict: Verdict::NotAsked(Vec::new()), silent: None, left: None }
    }
}

/// A clock for [`AroundUpdate::silent`].
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Silence {
    began: Option<Instant>,
    lasted: Option<Duration>,
}

impl Silence {
    pub(crate) fn begins(&mut self) {
        self.began = Some(Instant::now());
    }

    /// Mail comes in again.
    pub(crate) fn ends(&mut self) {
        self.lasted = self.lasted.or(self.began.map(|at| at.elapsed()));
    }

    pub(crate) const fn lasted(self) -> Option<Duration> {
        self.lasted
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
