//! The update of the mail server (Stalwart), done by a program on the server itself.
//!
//! The order of the steps, the record on the disk, and the question whether the new version is worse than the old one belong to
//! [`azlin_update_flow`]. This module says what each step means for a mail server ([`MailHands`]):
//!
//! 1. [`MailHands::ready`]: is there room for the copy, is the data where it can be copied, can this system keep others out, and is the new version
//!    fetched and checked? The server goes on as before.
//! 2. Tests: the server runs, its ports, domains and signing keys are there, and mail works for two test mailboxes that this run makes
//!    ([`crate::mail_check`]).
//! 3. The server is stopped. Its unit gets the rule `IPAddressDeny=any`, `IPAddressAllow=localhost`, so it starts for this computer only from now on.
//! 4. The data, the settings and the unit are copied to `/var/backups/azlin/<old version>`.
//! 5. The new version is put in and started, and the same tests are made on the server itself.
//! 6. The rule is lifted while the new version runs, and the ports and the certificate are tested as others see them.
//!
//! Other mail servers find a closed door from step 3 to step 6 and try again later; most do for several days. If the tests of step 5 fail, the copy is put
//! back. Every mail is still there, because the server took none since the copy. After step 6 the new version may have taken mail that is missing in the
//! copy, so the update stops there and a person decides.
//!
//! A test that fails is asked three times within 90 seconds before it counts. Only a test that worked before the update can count against it.
//!
//! The update leaves the permissions of the server's roles as they are. Version 1.4.0 can add new ones for calendar links
//! (`STALWART_UPDATE_ROLE_PERMISSIONS=true`): everybody could then publish a calendar at an address that asks for no password.

use std::time::Duration;

use azlin_update_flow::{
    check::{compare, Finding, Findings, Sides, MOST_FACT},
    flow::{BackAlone, Closed, End, Hands, Opened, Task, Trouble, When},
    journal::{Journal, Stage},
    said::Said,
};

use crate::{
    limits::{cap_text, Limits},
    mail_check::{names_of, valid_run, KeptNames, KeptRecords, MailCheck, Names, Purpose, SignedWith, Testers, Way, BETWEEN_LOOKS, LOOKS},
    mail_proofs::{Family, MailTest, Round},
    mail_update_scripts::{script, way_back, ADMINISTRATION, CLOSE, DOOR, END, FOLDER, KEEP, LOOK, MAY_GO_BACK, OPEN, OUTSIDE, PUT_BACK, PUT_IN, SIZE, START},
    mail_update_words::said_of,
    ssh::{Output, SshTransport, Target},
    stalwart_files::ReleaseFile,
    stalwart_plan::{fetch_script, health_script, parse_health, sh_quote, triple_for, values, HealthReport, Release, Spec},
    stalwart_ssh::Reach,
    upgrade::parse_version,
    upgrade_run::{dir_of, release_of_dir},
    words::{redact_hex_runs, Words},
};

/// The part of [`azlin_update_flow::part::Part`] that this module updates.
pub const PART: &str = "mail";
/// Room that stays free besides the copies, in kilobytes (256 MB).
const MARGIN_KB: u64 = 256 * 1024;
/// How long a copy may take: 10 MB in a second, at least 5 minutes and at most 6 hours.
const COPY_KB_IN_A_SECOND: u64 = 10_000;
const LEAST_COPY_SECONDS: u64 = 300;
const MOST_COPY_SECONDS: u64 = 6 * 3600;
/// How often a server that runs and is not ready yet is asked, each time for up to a minute: a new version may change its data at its first start.
const READY_TRIES: u32 = 10;
const READY_SECONDS: &str = "600";
/// The names of what the first tests keep for the later ones.
const FACT_DOMAIN: &str = "domain";
const FACT_HOST: &str = "mail host";
const FACT_KEYS: &str = "keys in DNS";

/// Whose mail it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    /// `example.org`: the test mailboxes are made in this domain.
    pub domain: String,
    /// `mail.example.org`: the name in the certificate.
    pub mail_host: String,
}

/// What a person has to hear.
#[derive(Debug)]
pub enum Told<'a> {
    /// The update keeps trying the same step.
    Trouble(&'a Trouble),
    /// The update ended and waits for a person.
    Waits(&'a End),
    /// The update is over, and its test mailboxes may still be on the server.
    TestersLeft(Said),
}

/// What the update works with.
#[derive(Clone, Copy)]
pub struct Tools<'a> {
    /// The shell of this computer: [`crate::this_machine::ThisMachine`].
    pub shell: &'a dyn SshTransport,
    /// DNS, asked once before the update for the keys that sign the mail.
    pub names: &'a dyn Names,
    pub signed_with: SignedWith,
    pub limits: &'a Limits,
    /// The time between two looks at a test that fails.
    pub between: Duration,
}

impl<'a> Tools<'a> {
    #[must_use]
    pub fn new(shell: &'a dyn SshTransport, names: &'a dyn Names, signed_with: SignedWith, limits: &'a Limits) -> Tools<'a> {
        Tools { shell, names, signed_with, limits, between: BETWEEN_LOOKS }
    }
}

/// [`MailCheck`] asks this for the ports as others see them. The update asks them itself, with [`OUTSIDE`].
struct NotAsked;

impl Reach for NotAsked {
    fn can_connect(&self, _host: &str, _port: u16) -> bool {
        false
    }
}

/// Who gets what is sent to the port where the mail server is administered. While the mail server is stopped, any account of the computer can listen
/// there, so a script with the administrator's password runs only after [`Administration::Server`].
#[must_use]
enum Administration {
    Server,
    /// Nobody listens there. The state of the service in the words of systemd, for example `failed`.
    Nobody(String),
    /// Somebody else listens there, or it is not known who does.
    NotKnown(Words),
}

/// How a script went wrong.
#[derive(Debug)]
struct Failed {
    /// The first word of its line `AZ-ERROR=`; empty without one.
    code: String,
    words: Words,
}

impl From<Failed> for Said {
    fn from(failed: Failed) -> Said {
        said_of(&failed.words)
    }
}

/// The mail server as a part that [`azlin_update_flow::flow`] updates.
pub struct MailHands<'a> {
    tools: Tools<'a>,
    server: Server,
    /// The line that a person types to go on with an update that waits.
    to_type: String,
    tell: &'a mut dyn FnMut(Told<'_>),
    /// This computer: its scripts need no address, no user and no key.
    here: Target,
    run: String,
    from: String,
    to: String,
    /// Seconds since 1970 when the copy was begun.
    copied_at: Option<u64>,
    /// The test mailboxes with the password that they have now.
    testers: Option<Testers>,
    /// The size of the data and the settings; `None` when it is not known.
    kb: Option<u64>,
    /// The keys that sign the mail, as DNS had them before the update.
    keys: KeptRecords,
}

/// Which numbers and answers the look before an update has to have.
struct Look<'a> {
    stdout: &'a str,
}

impl<'a> Look<'a> {
    fn text(&self, key: &str) -> &'a str {
        values(self.stdout, key, 300).first().map(|value| value.trim()).unwrap_or_default()
    }

    /// A number that is missing would make a full disk look like one with room.
    fn number(&self, key: &str) -> Result<u64, Words> {
        self.text(key).parse().map_err(|_| Words::new("azworkspace-upgrade-look-unreadable").arg("what", key))
    }
}

fn is_yes(text: &str) -> bool {
    text == "yes"
}

/// How long the copy of so many kilobytes may take. A size that is not known gets the most time.
fn copy_seconds(kb: Option<u64>) -> u64 {
    kb.map_or(MOST_COPY_SECONDS, |kb| (kb / COPY_KB_IN_A_SECOND).clamp(LEAST_COPY_SECONDS, MOST_COPY_SECONDS))
}

/// The folder with the data that the new version left behind, after a way back.
#[must_use]
pub fn failed_folder(journal: &Journal) -> String {
    format!("{FOLDER}/failed-{}-{}", journal.to, journal.run)
}

impl<'a> MailHands<'a> {
    #[must_use]
    pub fn new(tools: Tools<'a>, server: Server, to_type: String, tell: &'a mut dyn FnMut(Told<'_>)) -> MailHands<'a> {
        let here = Target { host: String::new(), port: 0, user: String::new(), key_path: std::path::PathBuf::new(), known_hosts: std::path::PathBuf::new() };
        MailHands { tools, server, to_type, tell, here, run: String::new(), from: String::new(), to: String::new(), copied_at: None, testers: None, kb: None, keys: KeptRecords::new() }
    }

    /// The server that an update was begun for, out of its record. `None` before its first tests were through.
    #[must_use]
    pub fn server_of(journal: &Journal) -> Option<Server> {
        Some(Server { domain: journal.before.fact(FACT_DOMAIN)?.to_string(), mail_host: journal.before.fact(FACT_HOST)?.to_string() })
    }

    /// Asks everything that can refuse an update while the server goes on, then fetches the new version into its folder and checks it.
    ///
    /// # Errors
    ///
    /// Why there is no update: no room, no checked file for this processor, the same version, data in another place, or a system that cannot keep others
    /// out during the tests.
    pub fn ready(&self, release: &Release, files: Vec<ReleaseFile>) -> Result<Task, Said> {
        let said = |words: Words| said_of(&words);
        let output = self.ask(Stage::Known, &script(LOOK, &[]), 900)?;
        let look = Look { stdout: &output.stdout };
        let from = look.text("CURRENT").to_string();
        let to = dir_of(release);
        if release_of_dir(&from).is_none() {
            return Err(said(Words::new("azworkspace-upgrade-no-install")));
        }
        if from == to {
            return Err(said(Words::new("azworkspace-upgrade-same").arg("version", &release.stalwart)));
        }
        let place = look.text("PLACE");
        if !place.is_empty() {
            return Err(said(Words::new("azworkspace-upgrade-place").arg("what", place)));
        }
        if !is_yes(look.text("HOLD")) {
            return Err(said(Words::new("azworkspace-upgrade-cannot-hold")));
        }
        MailHands::has_room(&look).map_err(said)?;
        let spec = Spec { files, ..self.spec(release.clone()).map_err(said)? };
        let triple = triple_for(look.text("ARCH")).map_err(said)?;
        let fetch = fetch_script(&spec, triple).map_err(said)?;
        self.ask(Stage::Known, &fetch, self.tools.limits.command_seconds.max(3600))?;
        Ok(Task { part: PART.to_string(), from, to })
    }

    /// Room for the copy and for putting it back, for the new program beside the old one, and a margin for both.
    fn has_room(look: &Look<'_>) -> Result<(), Words> {
        let copies = 2 * (look.number("DATA_KB")? + look.number("CONF_KB")?) + MARGIN_KB;
        let programs = 2 * look.number("BIN_KB")? + MARGIN_KB;
        let (free_copies, free_programs) = (look.number("FREE_COPIES_KB")?, look.number("FREE_PROGRAMS_KB")?);
        let (need, free) = if is_yes(look.text("ONE_DISK")) {
            (copies + programs, free_copies)
        } else if free_copies < copies {
            (copies, free_copies)
        } else {
            (programs, free_programs)
        };
        if free < need {
            return Err(Words::new("azworkspace-upgrade-space").arg("need_mb", need / 1024).arg("free_mb", free / 1024));
        }
        Ok(())
    }

    /// Asked before a person goes back from a version that people use: a way back that cannot work stops nobody's mail.
    ///
    /// # Errors
    ///
    /// Why: the copy or the old program is gone, or there is no room.
    pub fn may_go_back(&self, journal: &Journal) -> Result<(), Said> {
        let text = way_back(MAY_GO_BACK, &sh_quote(&journal.from), &sh_quote(&journal.to), &sh_quote(&journal.run));
        self.ask(Stage::GoingBack, &text, 600)?;
        Ok(())
    }

    fn spec(&self, release: Release) -> Result<Spec, Words> {
        Ok(Spec { mail_host: self.server.mail_host.clone(), ..Spec::new(&self.server.domain, release, self.tools.limits)? })
    }

    /// Runs a script that has to end with 0.
    fn ask(&self, stage: Stage, text: &str, seconds: u64) -> Result<Output, Failed> {
        let output = self.tools.shell.run(&self.here, text, Duration::from_secs(seconds)).map_err(|words| Failed { code: String::new(), words })?;
        if output.code == 0 {
            return Ok(output);
        }
        let error = values(&output.stderr, "AZ-ERROR", 300).into_iter().next_back().unwrap_or("").to_string();
        let (code, rest) = error.split_once(':').unwrap_or((&error, ""));
        Err(Failed { code: code.to_string(), words: self.failure(stage, code, rest, &output) })
    }

    fn failure(&self, stage: Stage, code: &str, rest: &str, output: &Output) -> Words {
        let rest = redact_hex_runs(rest.trim());
        match code {
            "checksum" => Words::new("azworkspace-install-checksum").arg("file", rest),
            "download" => Words::new("azworkspace-install-download").arg("file", rest),
            "not-checked" => Words::new("azworkspace-install-not-checked").arg("version", rest),
            "missing-tools" => Words::new("azworkspace-install-tools-missing").arg("tools", rest),
            "archive" => Words::new("azworkspace-install-archive"),
            "new-program" => Words::new("azworkspace-install-checksum").arg("file", &self.to),
            "stop" => Words::new("azworkspace-upgrade-stop"),
            "not-known" => Words::new("azworkspace-upgrade-service-not-known"),
            "not-held" => Words::new("azworkspace-upgrade-not-held"),
            "not-ready" => Words::new("azworkspace-upgrade-old-not-ready").arg("state", rest),
            "place" => Words::new("azworkspace-upgrade-place").arg("what", rest),
            "no-room" => {
                let (need, free) = rest.split_once(':').unwrap_or(("?", "?"));
                Words::new("azworkspace-upgrade-space").arg("need_mb", need).arg("free_mb", free)
            }
            "room-not-known" => Words::new("azworkspace-upgrade-look-unreadable").arg("what", "df"),
            "no-copy" => Words::new("azworkspace-upgrade-no-copy").arg("backup", rest),
            "copy" => Words::new("azworkspace-upgrade-backup-count"),
            "no-old-program" => Words::new("azworkspace-upgrade-no-old-program"),
            _ => Words::new("azworkspace-upgrade-step-failed").arg("step", stage.word()).arg("code", output.code).arg("detail", self.last_line(&output.stderr)),
        }
    }

    /// The last line that a script said, cut, and without what has the shape of a secret.
    fn last_line(&self, text: &str) -> String {
        let line = text.lines().rev().map(str::trim).find(|line| !line.is_empty()).unwrap_or("");
        cap_text(&redact_hex_runs(line), self.tools.limits.name_chars * 2, "azworkspace-limit-name").0
    }

    /// The answer of [`DOOR`] and of the steps that end with the same question.
    fn door(output: &Output) -> Closed {
        let answer = values(&output.stdout, "AZ-DOOR", 300).into_iter().next_back().unwrap_or("").trim();
        let not_known = |what: &str| Closed::NotKnown(said_of(&Words::new("azworkspace-upgrade-door-unknown").arg("what", what)));
        match answer.split_once(':').unwrap_or((answer, "")) {
            ("stopped", _) => Closed::Shut(said_of(&Words::new("azworkspace-upgrade-door-stopped"))),
            ("shut", _) => Closed::Shut(said_of(&Words::new("azworkspace-upgrade-door-shut"))),
            ("open", at) => Closed::Open(said_of(&Words::new("azworkspace-upgrade-not-closed").arg("at", at))),
            // the names of the programs that did not answer
            ("unknown", "service") => not_known("systemctl"),
            ("unknown", "ports") => not_known("ss"),
            ("unknown", "addresses") => not_known("ip"),
            ("unknown", "silent") => not_known("curl"),
            (_, _) => not_known("sh"),
        }
    }

    // -----------------------------------------------------------------------------------------------------------
    // the tests

    /// The version that runs in this round.
    const fn version_of(&self, when: When) -> &String {
        match when {
            When::Before | When::Back => &self.from,
            When::After | When::Opened => &self.to,
        }
    }

    /// Whether the round looks from outside too.
    const fn sides_of(when: When) -> Sides {
        match when {
            When::After => Sides::Inside,
            When::Before | When::Opened | When::Back => Sides::Both,
        }
    }

    fn administration(&self) -> Administration {
        let output = match self.ask(Stage::Known, &script(ADMINISTRATION, &[]), 200) {
            Ok(output) => output,
            Err(why) => return Administration::NotKnown(why.words),
        };
        let last = |key: &str| values(&output.stdout, key, 40).into_iter().next_back().unwrap_or("").trim();
        match last("AZ-ADMINISTRATION") {
            "own" => Administration::Server,
            "nobody" => Administration::Nobody(last("AZ-SERVICE").to_string()),
            "other" => Administration::NotKnown(Words::new("azworkspace-upgrade-admin-port")),
            _ => Administration::NotKnown(Words::new("azworkspace-upgrade-look-unreadable").arg("what", "/proc/net/tcp")),
        }
    }

    fn health(&self) -> Result<HealthReport, Words> {
        // the release of a health look is not used
        let spec = self.spec(Release::default())?;
        let output = self.tools.shell.run(&self.here, &health_script(&spec, true), Duration::from_secs(150))?;
        Ok(parse_health(&output.stdout, self.tools.limits))
    }

    /// Waits until the server is ready, and notes what it says about itself. A server that has ended is not waited for.
    fn look_at_health(&self, version: &str, before: &Findings, tries: &mut u32, round: &mut Round) -> Option<HealthReport> {
        let not_running = |state: &str| Words::new("azworkspace-upgrade-not-running").arg("state", if state.is_empty() { "?" } else { state });
        let not_ready = |code: u16| Words::new("azworkspace-upgrade-differs-ready").arg("code", code);
        let report = loop {
            *tries = tries.saturating_sub(1);
            let stays_silent = match self.administration() {
                Administration::Server => None,
                Administration::Nobody(state) if state == "active" && *tries > 0 => continue,
                Administration::Nobody(state) if state == "active" => Some(not_ready(0)),
                Administration::Nobody(state) => Some(not_running(&state)),
                Administration::NotKnown(why) => Some(why),
            };
            if let Some(why) = stays_silent {
                round.note(MailTest::Answers, Finding::Bad(said_of(&why)));
                return None;
            }
            let report = match self.health() {
                Ok(report) => report,
                Err(why) => {
                    round.note(MailTest::Answers, Finding::Bad(said_of(&why)));
                    return None;
                }
            };
            if report.ready == 200 || report.service != "active" || *tries == 0 {
                break report;
            }
        };
        if report.service != "active" {
            round.note(MailTest::Answers, Finding::Bad(said_of(&not_running(&report.service))));
            return None;
        }
        if report.ready != 200 {
            round.note(MailTest::Answers, Finding::Bad(said_of(&not_ready(report.ready))));
            return None;
        }
        round.note(MailTest::Answers, Finding::Works);
        let (want, have) = (parse_version(version), parse_version(&report.version));
        round.note(
            MailTest::Version,
            if want.is_some() && want == have {
                Finding::Works
            } else {
                let shown = |version: Option<crate::upgrade::Version>| version.map_or_else(|| "?".to_string(), |version| version.to_string());
                Finding::Bad(said_of(&Words::new("azworkspace-upgrade-differs-version").arg("want", shown(want)).arg("have", shown(have))))
            },
        );
        for (port, _) in report.listening.iter().filter(|(_, program)| program.contains("stalwart")) {
            round.note(MailTest::Listens(*port), Finding::Works);
        }
        for (_, domain) in &report.domains {
            round.note(MailTest::Domain(domain.clone()), Finding::Works);
        }
        for (test, public_key) in keys_of(&report) {
            let is_same = before.fact(&test.name()).is_none_or(|was| was == public_key);
            let selector = if let MailTest::Key { selector, .. } = &test { selector.clone() } else { String::new() };
            round.note(test, if is_same { Finding::Works } else { Finding::Bad(said_of(&Words::new("azworkspace-upgrade-differs-key").arg("selector", selector))) });
        }
        Some(report)
    }

    /// The addresses of the two test mailboxes.
    fn tester_addresses(&self) -> [String; 2] {
        names_of(&self.run).map(|name| format!("{name}@{}", self.server.domain))
    }

    /// The check of the mail for this server, with the test mailboxes alone.
    fn check<'c>(&'c self, names: &'c KeptNames<'c>) -> MailCheck<'c> {
        MailCheck {
            ssh: self.tools.shell,
            target: &self.here,
            reach: &NotAsked,
            names,
            domain: &self.server.domain,
            mail_host: &self.server.mail_host,
            accounts: &[],
            mailboxes: 0,
            between: self.tools.between,
            limits: self.tools.limits,
        }
    }

    /// Makes the test mailboxes, or gives those of this update a new password after a restart of this program, and tries the mail with them.
    fn look_at_mail(&mut self, round: &mut Round) {
        let known = self.testers.take();
        let names = KeptNames { records: &self.keys, signed_with: self.tools.signed_with };
        let check = self.check(&names);
        let testers = match known {
            Some(testers) => Ok(testers),
            None => check.begin(Purpose::GoesOn(&self.run)),
        };
        let looked = testers.and_then(|testers| {
            let checked = check.look(&testers);
            Ok((testers, checked?))
        });
        match looked {
            Ok((testers, checked)) => {
                round.note_mail(&checked, &self.tester_addresses());
                self.testers = Some(testers);
            }
            // the other tests of the mail are missing then, and that counts as worse
            Err(why) => round.note(MailTest::SignIn { mailbox: 1, way: Way::Imap }, Finding::Bad(said_of(&why.words()))),
        }
    }

    /// The ports and the certificate as others see them.
    fn look_from_outside(&self, round: &mut Round) {
        let output = match self.ask(Stage::Opened, &script(OUTSIDE, &[("MAIL_HOST", &sh_quote(&self.server.mail_host))]), 600) {
            Ok(output) => output,
            Err(why) => {
                round.note(MailTest::Certificate, Finding::NotTested(why.into()));
                return;
            }
        };
        for line in values(&output.stdout, "AZ-PORT", 40) {
            let mut parts = line.split(' ');
            let (Some(port), Some(family), Some(answer)) = (parts.next().and_then(|port| port.parse().ok()), parts.next(), parts.next()) else { continue };
            let family = if family == "6" { Family::V6 } else { Family::V4 };
            round.note(
                MailTest::Port { port, family },
                if is_yes(answer) { Finding::Works } else { Finding::Bad(said_of(&Words::new("azworkspace-upgrade-differs-port").arg("port", port))) },
            );
        }
        let codes: Vec<&str> = values(&output.stdout, "AZ-CERT", 6);
        let words = |key: &str| said_of(&Words::new(key).arg("host", &self.server.mail_host));
        round.note(
            MailTest::Certificate,
            if codes.iter().any(|code| matches!(*code, "51" | "60")) {
                Finding::Bad(words("azworkspace-mailcheck-cert-bad"))
            } else if codes.contains(&"0") {
                Finding::Works
            } else {
                Finding::NotTested(words("azworkspace-mailcheck-cert-unknown"))
            },
        );
    }

    /// Asks DNS for the public keys of the domain. A domain without one there has its signature "not tested" in every round.
    fn ask_for_keys(&mut self, report: &HealthReport) {
        if !self.keys.is_empty() {
            return;
        }
        let of_domain = keys_of(report).filter_map(|(test, _)| match test {
            MailTest::Key { selector, domain } if domain.eq_ignore_ascii_case(&self.server.domain) => Some(format!("{selector}._domainkey.{domain}")),
            _ => None,
        });
        let keys: KeptRecords = of_domain.filter_map(|name| self.tools.names.txt(&name).filter(|records| !records.is_empty()).map(|records| (name, records))).collect();
        // what does not fit into the record is not used now either: the later rounds could not do the same test
        if keys_text(&keys).is_some() {
            self.keys = keys;
        }
    }

    /// One look at everything of this round.
    fn look(&mut self, when: When, before: &Findings, tries: &mut u32) -> (Round, Option<HealthReport>) {
        let mut round = Round::default();
        let version = self.version_of(when).clone();
        let report = self.look_at_health(&version, before, tries, &mut round);
        if let Some(report) = &report {
            if when == When::Before {
                self.ask_for_keys(report);
            }
            self.look_at_mail(&mut round);
            match MailHands::sides_of(when) {
                Sides::Inside => {}
                Sides::Both => self.look_from_outside(&mut round),
            }
        }
        (round, report)
    }

    /// What the later rounds need, in the record of the update.
    fn keep_facts(&self, report: Option<&HealthReport>, findings: &mut Findings) {
        let keys = keys_text(&self.keys).unwrap_or_default();
        for (name, value) in [(FACT_DOMAIN, &self.server.domain), (FACT_HOST, &self.server.mail_host), (FACT_KEYS, &keys)] {
            let _ = findings.keep_fact(name, value); // drop: a name of a domain has at most 253 characters, and the length of the keys was looked at
        }
        for (test, public_key) in report.into_iter().flat_map(keys_of) {
            let _ = findings.keep_fact(&test.name(), &public_key); // drop: over 100 keys the later rounds see only whether a key is there
        }
    }
}

/// The signing keys of a server, each with its public key.
fn keys_of(report: &HealthReport) -> impl Iterator<Item = (MailTest, String)> + '_ {
    report.keys.iter().map(|(id, key)| {
        let domain = report.domains.iter().find(|(known, _)| known == id).map_or(id, |(_, name)| name);
        (MailTest::Key { selector: key.selector.clone(), domain: domain.clone() }, key.public_key.clone())
    })
}

/// The kept keys as one fact; `None` when they are too long for it.
fn keys_text(keys: &KeptRecords) -> Option<String> {
    serde_json::to_string(keys).ok().filter(|text| text.chars().count() <= MOST_FACT)
}

/// The start of a stage in seconds since 1970.
fn began(journal: &Journal, stage: Stage) -> Option<u64> {
    journal.times.iter().rev().find(|(at, _)| *at == stage).map(|(_, ms)| ms / 1000)
}

fn now_seconds() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

impl Hands for MailHands<'_> {
    fn begins(&mut self, journal: &Journal) {
        self.run = journal.run.clone();
        self.from = journal.from.clone();
        self.to = journal.to.clone();
        self.copied_at = began(journal, Stage::Keeping);
        if let Some(server) = MailHands::server_of(journal) {
            self.server = server;
        }
        if let Some(keys) = journal.before.fact(FACT_KEYS).and_then(|text| serde_json::from_str(text).ok()) {
            self.keys = keys;
        }
        let size = self.ask(Stage::Known, &script(SIZE, &[]), 600);
        self.kb = size.ok().and_then(|output| values(&output.stdout, "KB", 20).first().and_then(|kb| kb.trim().parse().ok()));
    }

    fn limit(&self, stage: Stage) -> Duration {
        let minutes = |minutes: u64| Duration::from_secs(minutes * 60);
        let copy = Duration::from_secs(copy_seconds(self.kb));
        match stage {
            Stage::Known => minutes(45),
            Stage::Closing | Stage::PuttingIn => minutes(10),
            Stage::Keeping => copy + minutes(5),
            Stage::PutIn | Stage::Opened => minutes(60),
            Stage::Opening => minutes(30),
            Stage::GoingBack => copy + minutes(15),
            Stage::OldInPlace => minutes(100),
        }
    }

    fn test(&mut self, when: When, before: &Findings) -> Findings {
        let mut all = Round::default();
        let mut tries = READY_TRIES;
        let mut last = None;
        for look in 0..LOOKS {
            if look > 0 {
                std::thread::sleep(self.tools.between);
            }
            let (round, report) = self.look(when, before, &mut tries);
            last = report.or(last);
            all.and(round);
            let is_settled = match when {
                When::Before => !all.has_bad(),
                When::After | When::Opened | When::Back => compare(before, &all.findings(), MailHands::sides_of(when)).worse.is_empty(),
            };
            if is_settled {
                break;
            }
        }
        let mut findings = all.findings();
        if when == When::Before {
            self.keep_facts(last.as_ref(), &mut findings);
        }
        findings
    }

    /// The server has to run and one of the test mailboxes has to sign in: without that the tests after the update could not say whether mail works.
    fn may_begin(&mut self, before: &Findings) -> Result<(), Said> {
        let why = |test: &MailTest| match before.get(&test.name()) {
            Some(Finding::Works | Finding::Page { .. }) => None,
            Some(Finding::Bad(why) | Finding::NotTested(why)) => Some(why.clone()),
            None => Some(said_of(&Words::new("azworkspace-mailcheck-no-tester"))),
        };
        if let Some(why) = why(&MailTest::Answers) {
            return Err(why);
        }
        if before.is_full() {
            return Err(said_of(&Words::new("azworkspace-upgrade-too-much")));
        }
        let first = why(&MailTest::SignIn { mailbox: 1, way: Way::Imap });
        match (first, why(&MailTest::SignIn { mailbox: 2, way: Way::Imap })) {
            (None, _) | (_, None) => Ok(()),
            (Some(why), Some(_)) => Err(why),
        }
    }

    fn close(&mut self) -> Closed {
        match self.ask(Stage::Closing, &script(CLOSE, &[]), 400) {
            Ok(output) => MailHands::door(&output),
            Err(why) if why.code == "stop" => Closed::Open(why.into()),
            Err(why) => Closed::NotKnown(why.into()),
        }
    }

    fn closed(&mut self) -> Closed {
        match self.ask(Stage::Closing, &script(DOOR, &[]), 400) {
            Ok(output) => MailHands::door(&output),
            Err(why) => Closed::NotKnown(why.into()),
        }
    }

    fn keep(&mut self) -> Result<String, Said> {
        self.copied_at = Some(now_seconds());
        let output = self.ask(Stage::Keeping, &script(KEEP, &[("FROM", &sh_quote(&self.from))]), copy_seconds(self.kb))?;
        let copy = values(&output.stdout, "AZ-COPY", 300).first().map(|at| at.trim().to_string());
        copy.ok_or_else(|| said_of(&Words::new("azworkspace-upgrade-backup-count")))
    }

    fn put_in(&mut self) -> Result<(), Said> {
        self.ask(Stage::PuttingIn, &script(PUT_IN, &[("FROM", &sh_quote(&self.from)), ("TO", &sh_quote(&self.to))]), 540)?;
        Ok(())
    }

    fn put_back(&mut self) -> Result<(), Said> {
        let text = way_back(PUT_BACK, &sh_quote(&self.from), &sh_quote(&self.to), &sh_quote(&self.run));
        self.ask(Stage::GoingBack, &text, copy_seconds(self.kb) + 600)?;
        // the copy may be older than the password of the test mailboxes, so they get a new one
        self.testers = None;
        Ok(())
    }

    fn start_old(&mut self) -> Result<(), Said> {
        self.ask(Stage::OldInPlace, &script(START, &[("READY_SECONDS", READY_SECONDS)]), 780)?;
        Ok(())
    }

    /// Where the look from outside fails, the server may have been open for a moment, so the answer is never [`Opened::NeverAnswered`].
    fn open(&mut self) -> Opened {
        match self.ask(Stage::Opening, &script(OPEN, &[]), 1500) {
            Ok(output) => match MailHands::door(&output) {
                Closed::Open(_) => Opened::Answers,
                Closed::Shut(_) => Opened::NotKnown(said_of(&Words::new("azworkspace-upgrade-still-closed"))),
                Closed::NotKnown(why) | Closed::NotNeeded(why) => Opened::NotKnown(why),
            },
            Err(why) => Opened::NotKnown(why.into()),
        }
    }

    /// The new version may have changed the form of the data at its start, so the mail that came in since the copy cannot be counted.
    fn back_alone(&mut self) -> BackAlone {
        let words = match self.copied_at.and_then(|at| i64::try_from(at).ok()) {
            Some(at) => crate::upgrade_run::mail_since(at),
            None => Words::new("azworkspace-upgrade-mail-since-copy"),
        };
        BackAlone::AskFirst(said_of(&words))
    }

    fn to_type(&self) -> String {
        self.to_type.clone()
    }

    fn trouble(&mut self, trouble: &Trouble) {
        (self.tell)(Told::Trouble(trouble));
    }

    /// Takes the test mailboxes away. While the update waits for a person they stay, because the tests are made again when it goes on.
    fn tidy(&mut self, end: &End) {
        if !end.is_over() {
            (self.tell)(Told::Waits(end));
            return;
        }
        if valid_run(&self.run) {
            let names = KeptNames { records: &self.keys, signed_with: self.tools.signed_with };
            let gone = match self.administration() {
                Administration::Server => self.check(&names).end(&self.run),
                Administration::Nobody(_) | Administration::NotKnown(_) => Err(Words::new("azworkspace-mailcheck-tester-left").arg("name", names_of(&self.run).join(", "))),
            };
            if let Err(why) = gone {
                (self.tell)(Told::TestersLeft(said_of(&why)));
            }
        }
        self.testers = None;
        let result = sh_quote(&format!("{} {} -> {}", end.word(), self.from, self.to));
        let _ = self.ask(Stage::Known, &script(END, &[("FROM", &sh_quote(&self.from)), ("RESULT", &result)]), 120); // drop: half a copy goes with the next update too
    }
}

#[cfg(test)]
#[path = "mail_update_test.rs"]
mod tests;
