//! The tests that a mail server has to pass before and after its update, each with a name that stands in the record of the update.
//!
//! Example: "sign-in of test mailbox 1 over IMAP" works before the update and fails after it, so the old version comes back. The name is English in the
//! record and on the command line. A window turns it into a [`MailTest`] again ([`MailTest::of`]) and shows its sentence in the language of the person.

use std::collections::BTreeMap;

use azlin_update_flow::check::{Finding, Findings, Side};

use crate::{
    mail_check::{Checked, Found, Proof, Way},
    words::Words,
};

/// Over which kind of address a port was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Family {
    V4,
    V6,
}

impl Family {
    const fn name(self) -> &'static str {
        match self {
            Family::V4 => "IPv4",
            Family::V6 => "IPv6",
        }
    }
}

/// One test. The two test mailboxes of an update are number 1 and number 2.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MailTest {
    /// The service runs and says that it is ready.
    Answers,
    /// The version that should run is the one that runs.
    Version,
    Listens(u16),
    /// The server knows this domain.
    Domain(String),
    /// The key that signs the mail of a domain is there, and it is the same one.
    Key { selector: String, domain: String },
    SignIn { mailbox: u8, way: Way },
    /// A mail from one test mailbox to the other arrives.
    Mail { from: u8, to: u8 },
    /// A mail that another server hands in arrives.
    Incoming,
    /// The signature (DKIM) of a sent mail is good.
    Signature,
    /// Somebody without a sign-in is refused when he wants to send to a third domain.
    Stranger,
    Calendar,
    Contacts,
    /// Others reach this port.
    Port { port: u16, family: Family },
    /// The certificate is good for the name of the server.
    Certificate,
}

impl MailTest {
    /// Its name in the record. In a list by name, the first test is the one that says most: a server that does not run fails all others too.
    #[must_use]
    pub fn name(&self) -> String {
        match self {
            MailTest::Answers => "answers".to_string(),
            MailTest::Version => "version".to_string(),
            MailTest::Listens(port) => format!("listens on port {port}"),
            MailTest::Domain(domain) => format!("domain {domain}"),
            MailTest::Key { selector, domain } => format!("signing key {selector} of {domain}"),
            MailTest::SignIn { mailbox, way } => format!("sign-in of test mailbox {mailbox} over {}", way.name()),
            MailTest::Mail { from, to } => format!("mail from test mailbox {from} to {to}"),
            MailTest::Incoming => "mail from another server".to_string(),
            MailTest::Signature => "signature of sent mail".to_string(),
            MailTest::Stranger => "strangers are refused".to_string(),
            MailTest::Calendar => "calendar".to_string(),
            MailTest::Contacts => "contacts".to_string(),
            MailTest::Port { port, family } => format!("port {port} from outside over {}", family.name()),
            MailTest::Certificate => "certificate".to_string(),
        }
    }

    /// The test with this name; `None` for a name of another version of this program.
    #[must_use]
    pub fn of(name: &str) -> Option<MailTest> {
        for plain in [MailTest::Answers, MailTest::Version, MailTest::Incoming, MailTest::Signature, MailTest::Stranger, MailTest::Calendar, MailTest::Contacts, MailTest::Certificate] {
            if plain.name() == name {
                return Some(plain);
            }
        }
        if let Some(port) = name.strip_prefix("listens on port ") {
            return port.parse().ok().map(MailTest::Listens);
        }
        if let Some(domain) = name.strip_prefix("domain ") {
            return Some(MailTest::Domain(domain.to_string()));
        }
        if let Some((selector, domain)) = name.strip_prefix("signing key ").and_then(|rest| rest.split_once(" of ")) {
            return Some(MailTest::Key { selector: selector.to_string(), domain: domain.to_string() });
        }
        if let Some((mailbox, way)) = name.strip_prefix("sign-in of test mailbox ").and_then(|rest| rest.split_once(" over ")) {
            let way = [Way::Imap, Way::Smtp].into_iter().find(|one| one.name() == way)?;
            return mailbox.parse().ok().map(|mailbox| MailTest::SignIn { mailbox, way });
        }
        if let Some((from, to)) = name.strip_prefix("mail from test mailbox ").and_then(|rest| rest.split_once(" to ")) {
            return from.parse().ok().zip(to.parse().ok()).map(|(from, to)| MailTest::Mail { from, to });
        }
        let (port, family) = name.strip_prefix("port ")?.split_once(" from outside over ")?;
        let family = [Family::V4, Family::V6].into_iter().find(|one| one.name() == family)?;
        port.parse().ok().map(|port| MailTest::Port { port, family })
    }

    /// Its name for the window.
    #[must_use]
    pub fn words(&self) -> Words {
        match self {
            MailTest::Answers => Words::new("azworkspace-mailtest-answers"),
            MailTest::Version => Words::new("azworkspace-mailtest-version"),
            MailTest::Listens(port) => Words::new("azworkspace-mailtest-listens").arg("port", port),
            MailTest::Domain(domain) => Words::new("azworkspace-mailtest-domain").arg("domain", domain),
            MailTest::Key { selector, domain } => Words::new("azworkspace-mailtest-key").arg("selector", selector).arg("domain", domain),
            MailTest::SignIn { mailbox, way } => Words::new("azworkspace-mailtest-sign-in").arg("mailbox", mailbox).arg("way", way.name()),
            MailTest::Mail { from, to } => Words::new("azworkspace-mailtest-mail").arg("from", from).arg("to", to),
            MailTest::Incoming => Words::new("azworkspace-mailtest-incoming"),
            MailTest::Signature => Words::new("azworkspace-mailtest-signature"),
            MailTest::Stranger => Words::new("azworkspace-mailtest-stranger"),
            MailTest::Calendar => Words::new("azworkspace-mailtest-calendar"),
            MailTest::Contacts => Words::new("azworkspace-mailtest-contacts"),
            MailTest::Port { port, family } => Words::new("azworkspace-mailtest-port").arg("port", port).arg("family", family.name()),
            MailTest::Certificate => Words::new("azworkspace-mailtest-certificate"),
        }
    }

    /// While the server is closed for its update, only the tests on the machine itself are compared.
    #[must_use]
    pub const fn side(&self) -> Side {
        match self {
            MailTest::Port { .. } | MailTest::Certificate => Side::Outside,
            MailTest::Answers
            | MailTest::Version
            | MailTest::Listens(_)
            | MailTest::Domain(_)
            | MailTest::Key { .. }
            | MailTest::SignIn { .. }
            | MailTest::Mail { .. }
            | MailTest::Incoming
            | MailTest::Signature
            | MailTest::Stranger
            | MailTest::Calendar
            | MailTest::Contacts => Side::Inside,
        }
    }

    /// The test that a line of [`crate::mail_check`] belongs to. `testers` are the addresses of the two test mailboxes, number 1 first. `None` for what an
    /// update does not compare: the records of the domain in DNS, and the mailboxes of people.
    fn of_proof(proof: &Proof, testers: &[String; 2]) -> Option<MailTest> {
        let number = |address: &String| if *address == testers[0] { Some(1) } else if *address == testers[1] { Some(2) } else { None };
        match proof {
            Proof::SignIn { address, way } => number(address).map(|mailbox| MailTest::SignIn { mailbox, way: *way }),
            Proof::Mail { from, to } => number(from).zip(number(to)).map(|(from, to)| MailTest::Mail { from, to }),
            Proof::Incoming => Some(MailTest::Incoming),
            Proof::Signature => Some(MailTest::Signature),
            Proof::Stranger => Some(MailTest::Stranger),
            Proof::Calendar => Some(MailTest::Calendar),
            Proof::Contacts => Some(MailTest::Contacts),
            Proof::Port(_) | Proof::Certificate | Proof::Spf | Proof::Dmarc | Proof::FromOutside | Proof::Others => None,
        }
    }
}

/// How sure an answer is: of two answers to the same test the surer one counts, so a test that worked once works.
const fn rank(finding: &Finding) -> u8 {
    match finding {
        Finding::NotTested(_) => 0,
        Finding::Bad(_) => 1,
        Finding::Works | Finding::Page { .. } => 2,
    }
}

/// What some looks at the server found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Round {
    found: BTreeMap<MailTest, Finding>,
}

impl Round {
    /// Notes a finding. An answer of an earlier look stays when it is surer.
    pub fn note(&mut self, test: MailTest, finding: Finding) {
        match self.found.get(&test) {
            Some(known) if rank(known) >= rank(&finding) => {}
            Some(_) | None => {
                self.found.insert(test, finding);
            }
        }
    }

    /// Notes the lines of a check of the mail.
    pub fn note_mail(&mut self, checked: &Checked, testers: &[String; 2]) {
        for line in &checked.lines {
            let Some(test) = MailTest::of_proof(&line.proof, testers) else { continue };
            let finding = match line.found {
                Found::Good => Finding::Works,
                Found::Bad => Finding::Bad(said(&line.words)),
                Found::NotTested => Finding::NotTested(said(&line.words)),
            };
            self.note(test, finding);
        }
    }

    pub fn and(&mut self, later: Round) {
        for (test, finding) in later.found {
            self.note(test, finding);
        }
    }

    #[must_use]
    pub fn get(&self, test: &MailTest) -> Option<&Finding> {
        self.found.get(test)
    }

    /// Whether a test failed.
    #[must_use]
    pub fn has_bad(&self) -> bool {
        self.found.values().any(|finding| matches!(finding, Finding::Bad(_)))
    }

    #[must_use]
    pub fn findings(&self) -> Findings {
        let mut out = Findings::default();
        for (test, finding) in &self.found {
            out.note_at(test.side(), &test.name(), finding.clone());
        }
        out
    }
}

/// The sentence of a finding, as its key with what stands in it.
fn said(words: &Words) -> String {
    said_of(words).to_string()
}

/// A sentence of this library for the record of an update.
#[must_use]
pub fn said_of(words: &Words) -> azlin_update_flow::said::Said {
    words.args.iter().fold(azlin_update_flow::said::Said::key(&words.key), |said, (name, value)| said.with(name, value))
}

#[cfg(test)]
#[path = "mail_proofs_test.rs"]
mod tests;
