//! Is this mail a fraud? A look at who it says it is from, where its links go and what it wants, on this computer only:
//! nobody is asked, nothing is opened (GO/PHISHING.md holds the schemes and where they were read).
//!
//! [`look`] gives at most one [`Warning`], for what is certain, and points for what is only odd ([`Sign`]). The points add
//! to the junk suggestion ([`crate::spam::with_signs`]). [`question`] says whether a link asks before it opens: only when
//! its text shows another address than the target, or the mail has a warning or enough points. An honest mail must ask in
//! at most one of a hundred links, or people learn to click the question away.
//!
//! What cannot be seen from here: a mail from a mailbox that was really broken into (only a new bank account shows then),
//! a fraud sent through an honest service, where a short link ends.

use std::collections::{BTreeMap, BTreeSet};

use azlin_lookalike::{
    companies::{self, Company},
    is_like, link, readable, registered, How, Known, Source,
};
use mail_parser::{ContentType, Message, MessageParser, MessagePart, MimeHeaders, PartType};

use crate::{
    head::{shown_text, Head, Sender},
    message::quote_lines,
};

pub mod html;
pub mod iban;
pub mod words;

use html::Extent;
use words::{asks, Asks};

/// Points from which a mail is taken for suspicious: its links ask, and it is suggested for Junk (the same number as
/// [`crate::spam`]'s).
pub const SUSPICIOUS: i32 = 5;
/// How much of a text is read, in characters.
const MOST_TEXT: usize = 200_000;
/// The most attached pages that are read; every attachment is looked at by its name.
const MOST_PAGES: usize = 50;
/// The longest name of a saved attachment.
pub const MOST_NAME: usize = 100;
/// The most people whose names are compared.
const MOST_PEOPLE: usize = 20_000;
/// A web page as an attachment is read up to this size.
const MOST_PAGE: usize = 1024 * 1024;

/// What the person knows, without which a stranger is no stranger.
#[derive(Debug, Clone)]
pub struct Surroundings {
    /// The domains of their contacts, of those they wrote to, their own, and the listed companies.
    pub known: Known,
    /// The listed companies and their own domains only: what a link imitates. A contact's name one letter away is an accident
    /// there, and thousands of links are looked at beside thousands of contacts.
    imitated: Known,
    /// Their own addresses, lower case.
    pub own: BTreeSet<String>,
    /// Addresses they wrote to or have as a contact, lower case.
    addresses: BTreeSet<String>,
    /// The name of a person, as [`name_key`] writes it, and the addresses they are known with.
    people: BTreeMap<String, BTreeSet<String>>,
    /// Senders the person said are honest ("This is not a fraud").
    pub honest: BTreeSet<String>,
}

impl Default for Surroundings {
    fn default() -> Self {
        Self::new()
    }
}

impl Surroundings {
    /// Only the listed companies.
    #[must_use]
    pub fn new() -> Self {
        Self {
            known: Known::listed(),
            imitated: Known::listed(),
            own: BTreeSet::new(),
            addresses: BTreeSet::new(),
            people: BTreeMap::new(),
            honest: BTreeSet::new(),
        }
    }

    /// An address of the person themself.
    pub fn add_own(&mut self, address: &str) {
        let address = address.trim().to_lowercase();
        if let Some((_, domain)) = address.rsplit_once('@') {
            self.known.add(domain, Source::Own);
            self.imitated.add(domain, Source::Own);
            self.own.insert(address);
        }
    }

    /// Somebody they know: a contact, or a person they wrote to.
    pub fn add_person(&mut self, name: &str, address: &str) {
        let address = address.trim().to_lowercase();
        let Some((_, domain)) = address.rsplit_once('@') else {
            return;
        };
        self.known.add(domain, Source::Contact);
        let key = name_key(name);
        if key.contains(' ') && (self.people.len() < MOST_PEOPLE || self.people.contains_key(&key))
        {
            self.people.entry(key).or_default().insert(address.clone());
        }
        if self.addresses.len() < MOST_PEOPLE {
            self.addresses.insert(address);
        }
    }

    fn knows(&self, address: &str) -> bool {
        self.addresses.contains(address) || self.own.contains(address)
    }
}

/// A person's name for comparing: small letters, in the order of the alphabet, so that "Beispiel, Anna" is "Anna Beispiel".
/// Titles are left out. A name of one word names too many.
#[must_use]
pub fn name_key(name: &str) -> String {
    let plain = words::plain(name);
    let mut parts: Vec<&str> = plain
        .split_whitespace()
        .filter(|w| {
            w.chars().count() > 1
                && ![
                    "dr", "prof", "dipl", "ing", "herr", "frau", "mr", "mrs", "ms",
                ]
                .contains(w)
        })
        .collect();
    parts.sort_unstable();
    parts.join(" ")
}

/// What is certain enough to be said above the mail, in one sentence. The names in it are ready to be shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Warning {
    /// The sender's domain only looks like `real`.
    LooksLike { name: String, real: String },
    /// The sender's domain has the company's name in it and is not the company's.
    NotOf { name: String, company: &'static str },
    /// The mail says it is from `company`, or from the person's own firm or mail server, but was sent from `name`.
    Claims { company: String, name: String },
    /// The sender's name is the address `shown`; the mail came from `name`.
    OtherAddress { shown: String, name: String },
    /// The name of somebody the person knows, an address they do not know, and a wish for money or a code.
    Stranger { person: String, address: String },
    /// Answers go to a domain that only looks like the sender's.
    ReplyLooksLike { name: String, real: String },
    /// A link goes to a domain that only looks like `real`.
    LinkLooksLike { name: String, real: String },
    /// A link shows `shown` and goes to `name`.
    LinkHides { shown: String, name: String },
    /// An attachment that calls itself something else is a program.
    Program { file: String },
    /// This sender never used this bank account before.
    NewAccount,
}

/// What is odd and proves nothing by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sign {
    /// The sender's or a link's domain resembles a known one.
    Resembles,
    /// A company's name over an address that is not known as the company's.
    ForeignCompany,
    /// It speaks of a company whose mail it is not.
    SpeaksOfCompany,
    /// The name of the person's own firm or mail server over somebody else's address.
    OwnName,
    /// It speaks of the person's mailbox or its password, and is not from who runs it.
    Mailbox,
    /// A shop's or a firm's mail from a free mailbox.
    PrivateMailbox,
    /// Programs read its sender differently.
    UnclearSender,
    /// More links than an honest mail has: not all were looked at.
    TooMuch,
    /// Some of its text cannot be read here; another mail program may show it.
    Unreadable,
    /// The name of somebody known with an unknown address.
    NewAddress,
    /// Answers go to a free mailbox although the sender has a domain.
    ReplyElsewhere,
    /// A link shows another address than its target.
    HiddenTarget,
    /// A link goes to a number, or hides its target behind a short address.
    BareLink,
    /// A link goes to a page that anybody can put up without a name.
    FreePage,
    /// It wants data, money or a code.
    Wants,
    /// It threatens or hurries.
    Presses,
    /// Money for silence.
    Blackmail,
    /// It has a password field, an attached web page with one, or an archive whose password it names.
    AsksPassword,
    /// A program is attached.
    ProgramAttached,
    /// Letters of two alphabets in a name, or invisible ones in a word.
    OddLetters,
    /// Only a picture with a code to scan.
    OnlyCode,
    /// The model on this computer says it is a fraud.
    Model,
}

/// What a person should know of a mail although it is no warning.
#[must_use]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Note {
    #[default]
    None,
    /// Beside what its sender used before it names a bank account that is new for them ([`iban::Accounts::Beside`]).
    AccountBeside,
}

/// What a look found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Look {
    pub warning: Option<Warning>,
    /// Each once, in their order.
    pub signs: Vec<Sign>,
    pub points: i32,
    /// The bank accounts it names. Whether one is new for its sender knows only [`iban::Memory`].
    pub named: iban::Named,
    pub note: Note,
    /// Whether all of its text was looked at.
    pub extent: Extent,
    /// The sender's address, lower case; empty when it is unclear.
    pub sender: String,
    /// It went to many: a newsletter, a list.
    pub bulk: bool,
    /// The attachments a person should think about before they open them, by their place in the mail.
    pub files: Vec<(usize, FileSign)>,
    /// The mail by its own bytes, when the caller keeps such marks. This module leaves it empty.
    pub mail: String,
}

/// What an attachment is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileSign {
    /// A web page that asks for a password.
    Page,
    /// A program.
    Program,
}

impl Look {
    /// Whether every link of the mail asks before it opens.
    #[must_use]
    pub fn is_suspicious(&self) -> bool {
        self.warning.is_some() || self.points >= SUSPICIOUS
    }

    fn sign(&mut self, sign: Sign, points: i32) {
        if !self.signs.contains(&sign) {
            self.signs.push(sign);
            self.points += points;
        }
    }

    /// The first one stays: they are asked in the order of their weight.
    fn warn(&mut self, warning: Warning) {
        self.points += 6;
        self.warning.get_or_insert(warning);
    }

    /// The answer of the model on this computer. It adds to a suspicion and never takes one away, and alone it is none.
    pub fn add_model(&mut self, says_fraud: bool) {
        if says_fraud {
            self.sign(Sign::Model, 2);
        }
    }

    /// The bank account is new for this sender. Said only when nothing else is.
    pub fn add_new_account(&mut self) {
        self.warn(Warning::NewAccount);
    }

    /// A bank account that is new for this sender stands beside a known one.
    pub fn add_account_beside(&mut self) {
        self.note = Note::AccountBeside;
    }
}

/// An attachment, as far as it matters here.
struct File {
    name: String,
    /// An HTML page that asks for a password.
    asks_password: bool,
    /// An archive that opens only with a password.
    locked: bool,
}

/// What is read of a mail.
struct Mail {
    sender: String,
    name: String,
    reply_to: Vec<String>,
    subject: String,
    /// What a reader sees: the text and the page, which need not say the same.
    text: String,
    /// What the sender wrote themself, as far as that can be told from what they quote.
    own_text: String,
    /// Of that, what a person sees; and the bank accounts that stand where nobody sees them. What a page quotes, as it is
    /// read for numbers ([`html::Page::quoted`]).
    seen: String,
    hidden: Vec<String>,
    quoted: String,
    page: html::Page,
    extent: Extent,
    links: Vec<html::Anchor>,
    files: Vec<File>,
    /// Sent to a list or by a program for many.
    bulk: bool,
    /// Went through a list, which puts its own address in front.
    list: bool,
    /// Programs read its sender differently.
    unclear: bool,
    body: Body,
    /// It answers or forwards another mail.
    answers: bool,
}

/// The bank accounts of a mail, without the rest of the look.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bank {
    /// The sender's address, lower case; empty when it is unclear.
    pub sender: String,
    pub named: iban::Named,
}

/// Who a mail is from and which bank accounts it names.
#[must_use]
pub fn bank_of(bytes: &[u8]) -> Bank {
    let mail = read(bytes);
    let named = named(&mail);
    Bank { sender: mail.sender, named }
}

fn named(mail: &Mail) -> iban::Named {
    // an answer has the subject of the mail it answers
    let (own, answered) = if mail.answers { ("", mail.subject.as_str()) } else { (mail.subject.as_str(), "") };
    let shown = iban::find(&format!("{}\n\n{own}", mail.seen));
    let mut hidden = mail.hidden.clone();
    hidden.retain(|number| !shown.contains(number));
    let mut quoted = iban::find(&format!("{}\n\n{}\n\n{answered}", mail.text, mail.quoted));
    quoted.retain(|number| !shown.contains(number) && !hidden.contains(number));
    let mut named = iban::Named { shown, hidden, quoted, says_new: false };
    named.says_new = !named.is_empty() && asks(&format!("{own}\n{}", mail.own_text)).new_account;
    named
}

/// When the last mail server took a mail, in seconds since 1970: the date in the topmost `Received` line, which that server
/// wrote. The mail's own date is its sender's to choose.
#[must_use]
pub fn arrived(bytes: &[u8]) -> Option<i64> {
    let head = Head::read(bytes);
    let (_, line) = head.fields().find(|(name, _)| *name == "received")?;
    let date = line.rsplit_once(';')?.1.trim();
    Some(mail_parser::DateTime::parse_rfc822(date)?.to_timestamp())
}

/// The name an attachment is saved and handed on under: no sign a file name may not hold, no letter that turns or hides, at
/// most [`MOST_NAME`] characters with its ending kept, because the ending says what opens it. Empty when nothing is left.
#[must_use]
pub fn saved_name(name: &str) -> String {
    // Windows leaves dots and blanks at the end out: "a.pdf .exe. " is a program there
    let ended = |name: &str| {
        name.trim_end_matches(|c: char| c == '.' || c.is_whitespace())
            .to_string()
    };
    let clean: String = name
        .chars()
        .filter(|c| !azlin_lookalike::is_invisible(*c))
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let clean = ended(clean.trim().trim_start_matches('.'));
    if clean.chars().count() <= MOST_NAME {
        return clean;
    }
    let ending = clean
        .rsplit_once('.')
        .map(|(_, ending)| ending)
        .filter(|ending| ending.chars().count() <= 16)
        .map(|ending| format!(".{ending}"))
        .unwrap_or_default();
    let stem: String = clean
        .chars()
        .take(MOST_NAME - ending.chars().count())
        .collect();
    ended(&format!("{}{ending}", stem.trim_end()))
}

/// Looks at a mail. `codes` are the texts of the QR codes in its pictures, when somebody read them.
#[must_use]
pub fn look(bytes: &[u8], around: &Surroundings, codes: &[String]) -> Look {
    look_at(&read(bytes), around, codes)
}

/// What a window shows of a mail beside its bytes.
#[derive(Debug, Clone, Copy, Default)]
pub struct Shown<'a> {
    /// The documents of an encrypted mail that was opened, each a message of its own.
    pub documents: &'a [&'a [u8]],
    /// The pages as they are drawn: made safe and written anew. No trick of the mail's own page hides a link in them.
    pub pages: &'a [&'a str],
    /// The texts of the QR codes in its pictures.
    pub codes: &'a [String],
}

/// Looks at a mail as it is shown. Of an encrypted one, the mail that came says who it is from; what it wants and where it
/// leads say its documents, and the attachments are numbered through all of them.
#[must_use]
pub fn look_shown(bytes: &[u8], shown: Shown<'_>, around: &Surroundings) -> Look {
    let mut mail = read(bytes);
    if !shown.documents.is_empty() {
        (mail.text, mail.own_text, mail.page, mail.links, mail.files) = Default::default();
        (mail.seen, mail.hidden, mail.quoted, mail.extent) = Default::default();
    }
    for inner in shown.documents.iter().map(|document| read(document)) {
        // the real subject stands inside
        if !inner.subject.is_empty() {
            mail.subject = inner.subject;
        }
        mail.text.push_str(&inner.text);
        mail.text.push('\n');
        mail.own_text.push_str(&inner.own_text);
        mail.own_text.push('\n');
        mail.seen.push_str(&inner.seen);
        mail.seen.push('\n');
        mail.quoted.push_str(&inner.quoted);
        mail.quoted.push('\n');
        mail.hidden.extend(inner.hidden);
        mail.page.password |= inner.page.password;
        mail.page.cut |= inner.page.cut;
        mail.extent = both(mail.extent, inner.extent);
        mail.page.letters += inner.page.letters;
        mail.page.pictures += inner.page.pictures;
        mail.links.extend(inner.links);
        mail.files.extend(inner.files);
        match inner.body {
            Body::Read => {}
            Body::NotRead => mail.body = Body::NotRead,
        }
    }
    let pages: Vec<html::Page> = shown.pages.iter().map(|page| html::read(page)).collect();
    // more is shown than was read: the text counts too
    if pages.iter().map(|page| page.letters).sum::<usize>() > mail.page.letters + 20 {
        for page in &pages {
            mail.text.push_str(&page.text);
            mail.text.push('\n');
            mail.own_text.push_str(&page.own_text);
            mail.own_text.push('\n');
            mail.hidden.extend(iban::find(&page.hidden));
        }
    }
    // a number that is shown counts, however little more is shown than was read
    for page in &pages {
        mail.seen.push('\n');
        mail.seen.push_str(&page.seen);
        mail.quoted.push('\n');
        mail.quoted.push_str(&page.quoted);
    }
    let read: std::collections::HashSet<html::Anchor> = mail.links.iter().cloned().collect();
    for page in pages {
        mail.page.cut |= page.cut;
        mail.extent = both(mail.extent, page.extent);
        mail.links
            .extend(page.links.into_iter().filter(|link| !read.contains(link)));
    }
    look_at(&mail, around, shown.codes)
}

/// How much was looked at of two texts.
fn both(one: Extent, other: Extent) -> Extent {
    match (one, other) {
        (Extent::Whole, Extent::Whole) => Extent::Whole,
        (Extent::Part, _) | (_, Extent::Part) => Extent::Part,
    }
}

fn look_at(mail: &Mail, around: &Surroundings, codes: &[String]) -> Look {
    let mut look = Look {
        sender: mail.sender.clone(),
        bulk: mail.bulk,
        named: named(mail),
        extent: mail.extent,
        ..Look::default()
    };
    let wants = asks(&format!("{}\n{}", mail.subject, mail.text));
    let known = around.knows(&mail.sender) || around.honest.contains(&mail.sender);
    if !known && !mail.sender.is_empty() {
        sender(mail, around, wants, &mut look);
    }
    if mail.unclear {
        look.sign(Sign::UnclearSender, SUSPICIOUS);
    }
    match mail.body {
        Body::Read => {}
        // nothing was found in it because nothing was read
        Body::NotRead => look.sign(Sign::Unreadable, SUSPICIOUS),
    }
    reply(mail, around, &mut look);
    links(mail, around, wants, codes, &mut look);
    files(mail, &mut look);
    // an answer and a forward speak of what they quote, unless they lead somewhere themselves
    let from = domain_of(&mail.sender);
    let wrote = mail.own_text.chars().any(char::is_alphanumeric);
    let own = mail.answers
        && wrote
        && !mail
            .links
            .iter()
            .any(|link| !link.quoted && is_elsewhere(link, from));
    let wants = if own {
        asks(&format!("{}\n{}", mail.subject, mail.own_text))
    } else {
        wants
    };
    contents(mail, around, known, wants, codes, &mut look);
    look
}

fn domain_of(address: &str) -> &str {
    address.rsplit_once('@').map_or("", |(_, domain)| domain)
}

/// The sender: who they say they are, and from where they write.
fn sender(mail: &Mail, around: &Surroundings, wants: Asks, look: &mut Look) {
    let domain = domain_of(&mail.sender);
    if is_own(domain, around) {
        return;
    }
    // a list writes amazon.com.invalid for the address of a member whose domain forbids lists to pass its mail on, and nobody
    // can have a name below .invalid. Only the look of the name is excused by that: a forger can write a list's field too
    let compared = if mail.list {
        domain.strip_suffix(".invalid").unwrap_or(domain)
    } else {
        domain
    };
    let person = name_key(&mail.name);
    let is_known_name = around
        .people
        .get(&person)
        .is_some_and(|addresses| !addresses.contains(&mail.sender));
    if let Some(found) = is_like(compared, &around.known) {
        // a contact's domain one letter away is often another firm; with the contact's own name or mailbox it is no accident
        let same_person = is_known_name
            && around
                .people
                .get(&person)
                .is_some_and(|a| a.iter().any(|a| domain_of(a).ends_with(&found.imitates)));
        let local = mail.sender.split('@').next().unwrap_or("");
        let same_box = !is_office(local)
            && around.addresses.iter().any(|a| {
                a.split('@').next() == Some(local) && domain_of(a).ends_with(&found.imitates)
            });
        let sure = found.sure
            || (matches!(found.source, Source::Contact | Source::Own)
                && found.how != How::NameInFront
                && (same_person || same_box));
        if sure {
            let name = readable(domain);
            look.warn(match (found.how, companies::of(&found.imitates)) {
                (How::NamePlusWords, Some(company)) => Warning::NotOf {
                    name,
                    company: company.name,
                },
                _ => Warning::LooksLike {
                    name,
                    real: found.imitates,
                },
            });
        } else if found.how != How::OtherEnding {
            look.sign(
                Sign::Resembles,
                if found.source == Source::Listed { 1 } else { 2 },
            );
        }
    }
    if azlin_lookalike::mixes_alphabets(domain) {
        look.sign(Sign::OddLetters, 3);
    }
    if let Some(company) =
        companies::claimed(&mail.name).filter(|c| !c.owns(domain) && !is_undelivered(mail, c))
    {
        if !company.may_own(domain) {
            look.sign(Sign::ForeignCompany, 3);
            if wants.wants_something() {
                look.warn(Warning::Claims {
                    company: company.name.to_string(),
                    name: readable(domain),
                });
            }
        } else if company.kind == companies::Kind::Own && wants.wants_something() {
            // a domain with its name in it that nobody here knows: companies have such ones, and so have others
            look.sign(Sign::ForeignCompany, 2);
        }
    }
    if let Some((own, whole)) = claims_own(mail, around) {
        // the domain itself as the name of a sender: nobody but a stranger writes so. "Musterbau Support" is also what the
        // firm's ticket system, its office program and its computer man are called: no bar for them
        // whose links all lead to a company's real page takes nobody's password there
        let mut hosts = mail
            .links
            .iter()
            .filter_map(|link| link::read(&link.href))
            .map(|l| l.host)
            .peekable();
        let harmless = hosts.peek().is_some()
            && hosts.all(|host| companies::of(&host).is_some())
            && !mail.links.iter().any(|link| is_elsewhere(link, domain));
        let points = match (whole, wants.mailbox && !harmless) {
            (true, _) => SUSPICIOUS,
            (false, true) => 3,
            (false, false) => 2,
        };
        look.sign(Sign::OwnName, points);
        if whole && (wants.mailbox || wants.data) {
            look.warn(Warning::Claims {
                company: own,
                name: readable(domain),
            });
        }
    }
    if let Some(shown) = shown_address(&mail.name).filter(|shown| *shown != mail.sender) {
        let theirs = domain_of(&shown).to_string();
        let company = companies::of(&theirs);
        // "anna@example.org via List", "anna@example.org (Calendar)": somebody sends for a person, says so and wants nothing.
        // Nobody sends so for a company, but a company's own service may name whom it writes for
        let service = companies::of(domain).is_some() && !companies::is_free_mail(domain);
        let asks = wants.mailbox || wants.data || wants.wants_money_or_code();
        let excused = (company.is_none() && says_who_sends(&mail.name) && !asks) || service;
        let foreign = !link::same_owner(&theirs, domain);
        let own = is_own(&theirs, around);
        if foreign && !excused && (company.is_some() || around.knows(&shown) || (own && asks)) {
            look.warn(Warning::OtherAddress {
                shown,
                name: mail.sender.clone(),
            });
        } else if foreign && own && !service {
            look.sign(Sign::OwnName, if excused { 2 } else { 3 });
        } else if foreign && !excused {
            look.sign(Sign::NewAddress, 2);
        }
    }
    if is_known_name {
        look.sign(Sign::NewAddress, 1);
        if wants.wants_money_or_code() {
            look.warn(Warning::Stranger {
                person: shown_text(&mail.name),
                address: mail.sender.clone(),
            });
        }
    }
}

/// Words of a mail server or an office beside the name of a firm: "Musterbau Support", "Musterbau Mail Delivery".
static OFFICES: &[&str] = &[
    "support",
    "admin",
    "administrator",
    "administration",
    "team",
    "helpdesk",
    "help",
    "desk",
    "it",
    "webmail",
    "mail",
    "email",
    "delivery",
    "system",
    "notification",
    "notifications",
    "service",
    "server",
    "registrar",
    "hr",
    "department",
    "payroll",
    "phone",
    "voicemail",
    "security",
    "postmaster",
    "update",
    "updates",
    "webadmin",
    "domain",
    "domains",
    "abteilung",
    "personalabteilung",
    "buchhaltung",
    "verwaltung",
    "zentrale",
    "benachrichtigung",
    "benachrichtigungen",
    "sicherheit",
    "postfach",
    "netzwerk",
    "telefon",
    "human",
    "resources",
];

/// A sender who is called like an office and nobody's: "Administrator", "Mail server notification".
fn is_nameless(name: &str) -> bool {
    let name = words::plain(name);
    let mut all = name.split_whitespace().peekable();
    all.peek().is_some()
        && all.all(|word| {
            OFFICES.contains(&word)
                || [
                    "of",
                    "the",
                    "your",
                    "ihr",
                    "ihre",
                    "center",
                    "account",
                    "e",
                    "message",
                    "messages",
                    "alert",
                    "notice",
                    "care",
                    "cpanel",
                    "roundcube",
                    "zimbra",
                    "mailbox",
                    "new",
                    "internal",
                    "self",
                ]
                .contains(&word)
        })
}

/// The person's own domain when the sender's name says it, although the mail comes from somewhere else: "musterbau.example"
/// (`true`, whatever stands beside it), "Musterbau Support" (`false`). The label alone says nothing: somebody of the family
/// writes from "Anna Musterbau". An address in the name is looked at by itself.
fn claims_own(mail: &Mail, around: &Surroundings) -> Option<(String, bool)> {
    let name: Vec<&str> = mail
        .name
        .split_whitespace()
        .filter(|word| !word.contains('@'))
        .collect();
    let name = words::plain(&name.join(" "));
    around
        .own
        .iter()
        .map(|own| domain_of(own))
        .filter(|domain| !companies::is_free_mail(domain))
        .find_map(|domain| {
            let own = registered(domain)?;
            let whole = words::plain(own);
            if name.contains(whole.trim_end()) {
                return Some((own.to_string(), true));
            }
            let label = words::plain(own.split('.').next()?);
            let label = label.trim();
            let named = label.chars().count() >= 4 && name.contains(&format!(" {label} "));
            let office = name.split_whitespace().any(|word| OFFICES.contains(&word));
            (named && office).then(|| (own.to_string(), false))
        })
}

/// A name that says that somebody sends for somebody else: "Anna via List", "Anna (Calendar)".
fn says_who_sends(name: &str) -> bool {
    let name = name.to_lowercase();
    name.contains(" via ")
        || name.contains(" ueber ")
        || name.contains(" über ")
        || name.contains('(')
}

/// The person's own firm: colleagues, the notes of their own mail server ("Microsoft Outlook"), the form of their web site.
fn is_own(domain: &str, around: &Surroundings) -> bool {
    !companies::is_free_mail(domain)
        && around
            .own
            .iter()
            .any(|own| link::same_owner(domain_of(own), domain))
}

/// Mailboxes every firm has: the same one at two firms says nothing.
fn is_office(local: &str) -> bool {
    [
        "info",
        "kontakt",
        "contact",
        "office",
        "buero",
        "mail",
        "post",
        "service",
        "support",
        "rechnung",
        "rechnungen",
        "buchhaltung",
        "invoice",
        "billing",
        "vertrieb",
        "sales",
        "noreply",
        "no-reply",
        "news",
        "newsletter",
        "hallo",
        "hello",
        "team",
        "admin",
        "webmaster",
        "shop",
        "bestellung",
        "verwaltung",
        "praxis",
        "empfang",
        "sekretariat",
        "zentrale",
        "personal",
        "hr",
        "bewerbung",
        "jobs",
    ]
    .contains(&local)
}

/// The note of a mail server that a mail could not be delivered: Exchange calls itself "Microsoft Outlook" at every firm.
/// It names no address of the web but its own; the first part of the address is the sender's to choose.
fn is_undelivered(mail: &Mail, company: &Company) -> bool {
    let local = mail.sender.split('@').next().unwrap_or("");
    let machine =
        matches!(local, "postmaster" | "mailer-daemon") || local.starts_with("microsoftexchange");
    let leads = mail
        .links
        .iter()
        .filter_map(|a| link::read(&a.href))
        .any(|l| !link::same_owner(&l.host, domain_of(&mail.sender)) && !company.owns(&l.host));
    machine && words::plain(&mail.name).trim() == "microsoft outlook" && !leads
}

/// The mail address a shown name consists of or contains.
fn shown_address(name: &str) -> Option<String> {
    let name: String = name
        .chars()
        .filter(|c| !azlin_lookalike::is_invisible(*c))
        .collect::<String>()
        .to_lowercase();
    name.split(|c: char| c.is_whitespace() || "<>\"',;:[]".contains(c))
        .find(|w| {
            w.split_once('@')
                .is_some_and(|(local, domain)| !local.is_empty() && registered(domain).is_some())
        })
        .map(str::to_string)
}

fn reply(mail: &Mail, around: &Surroundings, look: &mut Look) {
    let from = domain_of(&mail.sender);
    for address in &mail.reply_to {
        let to = domain_of(address);
        if to.is_empty() || from.is_empty() || link::same_owner(from, to) {
            continue;
        }
        let like_sender = Known::from_domains([from]);
        if let Some(found) = is_like(to, &like_sender).filter(|f| f.sure) {
            look.warn(Warning::ReplyLooksLike {
                name: readable(to),
                real: found.imitates,
            });
        } else if companies::is_free_mail(to)
            && !companies::is_free_mail(from)
            && !mail.bulk
            && !is_own(from, around)
        {
            look.sign(Sign::ReplyElsewhere, 2);
        }
    }
}

/// How a link's text and its target fit together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Question {
    /// It opens at once.
    No,
    /// It shows `shown` and goes to `target`.
    OtherTarget { shown: String, target: String },
    /// The mail is suspicious: the target is shown before it opens.
    Suspicious { target: String },
}

/// The links of a mail, with what they show.
#[must_use]
pub fn links_of(bytes: &[u8]) -> Vec<html::Anchor> {
    read(bytes).links
}

/// Where a web link goes, ready to be shown: the host, and the form of the network when a letter is foreign. `None` for what
/// no browser opens.
#[must_use]
pub fn target_of(href: &str) -> Option<String> {
    link::read(href).map(|goes| goes.shown())
}

/// A file's name, ready to be shown: without the marks that turn its end around.
#[must_use]
pub fn shown_file(name: &str) -> String {
    shown_text(name)
}

/// Whether this is the address of a web page, as a browser takes it.
#[must_use]
pub fn is_web(href: &str) -> bool {
    link::read(href).is_some()
}

/// Whether a link asks before it opens. `look` is what was found in its mail. An address
/// that [`link::read`] does not understand is no web address, and is not opened as one.
#[must_use]
pub fn question(text: &str, href: &str, look: &Look, around: &Surroundings) -> Question {
    let Some(goes) = link::read(href) else {
        return Question::No;
    };
    // a newsletter leads through a counter wherever it leads: there only a name the person knows is worth a question
    let matters =
        |shown: &String| !look.bulk || goes.before_at.is_some() || around.known.holds(shown);
    if let Some(shown) = hidden(text, &goes, &look.sender).filter(matters) {
        return Question::OtherTarget {
            shown,
            target: goes.shown(),
        };
    }
    if look.is_suspicious() {
        return Question::Suspicious {
            target: goes.shown(),
        };
    }
    Question::No
}

/// The address a link shows although it goes to somebody else. A sender who counts the clicks on their OWN address through a
/// mailing service hides nothing: every newsletter does.
fn hidden(text: &str, goes: &link::Link, sender: &str) -> Option<String> {
    if let Some(name) = &goes.before_at {
        return Some(readable(name));
    }
    let shown = link::shown_host(text)?;
    let own =
        link::same_owner(&shown, domain_of(sender)) && !companies::is_free_mail(domain_of(sender));
    (!link::same_owner(&shown, &goes.host) && !own).then(|| readable(&shown))
}

fn links(mail: &Mail, around: &Surroundings, wants: Asks, codes: &[String], look: &mut Look) {
    let from = domain_of(&mail.sender);
    let in_codes = codes.iter().map(|code| html::Anchor {
        text: String::new(),
        href: code.clone(),
        quoted: false,
    });
    // programs of salespeople and newsletters lead every link through a counter: a hidden target is a trick beside another
    // sign only. The link asks in any case
    let second = !look.signs.is_empty()
        || look.warning.is_some()
        || wants.data
        || wants.threat
        || wants.fee
        || wants.mailbox
        || wants.code;
    if mail.page.cut {
        look.sign(Sign::TooMuch, SUSPICIOUS);
    }
    let mut looked: BTreeSet<String> = BTreeSet::new();
    for anchor in mail.links.iter().cloned().chain(in_codes) {
        let Some(goes) = link::read(&anchor.href) else {
            continue;
        };
        if let Some(shown) = hidden(&anchor.text, &goes, &mail.sender) {
            let name = goes.shown();
            let company =
                companies::of(&shown).is_some_and(|c| !c.may_own(from) && !c.may_own(&goes.host));
            let trick = goes.before_at.is_some() || (company && second);
            // a page anybody can put up, and an address that leads on, are no known place
            let known_place =
                around.known.holds(&goes.host) && !goes.free_page && goes.inside.is_none();
            if trick && !known_place {
                look.warn(Warning::LinkHides { shown, name });
            } else if !mail.bulk {
                look.sign(Sign::HiddenTarget, if company { 2 } else { 1 });
            }
        }
        if goes.number || goes.short {
            look.sign(Sign::BareLink, if goes.number { 2 } else { 1 });
        }
        if goes.free_page && !link::same_owner(&goes.host, from) {
            look.sign(Sign::FreePage, if wants.wants_something() { 2 } else { 1 });
        }
        if !looked.insert(goes.host.clone()) || link::same_owner(&goes.host, from) {
            continue;
        }
        if around.known.holds(&goes.host) {
            continue;
        }
        if let Some(found) = is_like(&goes.host, &around.imitated).filter(|f| f.sure) {
            look.warn(Warning::LinkLooksLike {
                name: goes.shown(),
                real: found.imitates,
            });
        } else if azlin_lookalike::mixes_alphabets(&goes.host) {
            look.sign(Sign::OddLetters, 3);
        }
    }
}

/// Endings of programs, for each system the app runs on.
static PROGRAMS: &[&str] = &[
    "exe",
    "scr",
    "com",
    "pif",
    "bat",
    "cmd",
    "msi",
    "msix",
    "js",
    "jse",
    "vbs",
    "vbe",
    "wsf",
    "wsh",
    "hta",
    "ps1",
    "jar",
    "lnk",
    "url",
    "cpl",
    "reg",
    "iso",
    "img",
    "vhd",
    "vhdx",
    "dmg",
    "pkg",
    "app",
    "command",
    "apk",
    "deb",
    "rpm",
    "appimage",
    "desktop",
    "sh",
    "scpt",
    "chm",
    "gadget",
    "xll",
    "library-ms",
    "settingcontent-ms",
];
/// Endings people take for a document.
static DOCUMENTS: &[&str] = &[
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "txt", "rtf", "jpg", "jpeg",
    "png", "gif", "html", "htm", "csv", "mp3", "mp4", "zip",
];

/// Whether a file is a program by the name it is saved under ([`saved_name`]), and whether it pretends to be a document.
fn program(name: &str) -> Option<bool> {
    // a mark that turns the direction of writing: "Rechnung\u{202E}fdp.exe" is shown as "Rechnungexe.pdf"
    let turned = name
        .chars()
        .any(|c| matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'));
    let name = saved_name(name).to_lowercase();
    let mut parts = name.rsplit('.').map(str::trim);
    let last = parts.next()?;
    let before = parts.next()?;
    PROGRAMS
        .contains(&last)
        .then(|| turned || (parts.next().is_some() && DOCUMENTS.contains(&before)))
}

fn files(mail: &Mail, look: &mut Look) {
    let names_password = words::plain(&mail.text);
    let names_password = [" passwort ", " kennwort ", " password ", " passcode "]
        .iter()
        .any(|w| names_password.contains(w));
    if mail.page.cut {
        look.sign(Sign::TooMuch, SUSPICIOUS);
    }
    for (at, file) in mail.files.iter().enumerate() {
        match program(&file.name) {
            Some(true) => look.warn(Warning::Program {
                file: shown_text(&file.name),
            }),
            Some(false) => look.sign(Sign::ProgramAttached, 3),
            None => {}
        }
        if program(&file.name).is_some() {
            look.files.push((at, FileSign::Program));
        } else if file.asks_password {
            look.files.push((at, FileSign::Page));
        }
        if file.asks_password {
            look.sign(Sign::AsksPassword, 3);
        } else if file.locked && names_password {
            look.sign(Sign::AsksPassword, 2);
        }
    }
}

/// The words, which count beside another sign only: a real bank writes about its sign-in as well.
/// Whether a link leads to somebody else than the sender. The real page of a listed company is a safe place, unless anybody
/// can put pages up there or it leads on.
fn is_elsewhere(link: &html::Anchor, from: &str) -> bool {
    link::read(&link.href).is_some_and(|goes| {
        let known = companies::of(&goes.host).is_some()
            && !goes.free_page
            && !goes.short
            && goes.inside.is_none();
        !known && !link::same_owner(&goes.host, from)
    })
}

fn contents(
    mail: &Mail,
    around: &Surroundings,
    known: bool,
    wants: Asks,
    codes: &[String],
    look: &mut Look,
) {
    if mail.page.password {
        look.sign(Sign::AsksPassword, 2);
    }
    let bare = mail.page.letters < 40 && mail.page.pictures > 0;
    if bare && !codes.is_empty() {
        look.sign(Sign::OnlyCode, 2);
    }
    if wants.blackmail && !known && !mail.bulk {
        look.sign(Sign::Blackmail, 5);
    }
    let from = domain_of(&mail.sender);
    if known || is_own(from, around) {
        return;
    }
    let leads_away = mail.links.iter().any(|link| is_elsewhere(link, from)) || !codes.is_empty();
    // who runs the mailbox writes from its own domain, and a service that asks for ITS password has a name and leads to itself
    if asks(&mail.subject).mailbox {
        // on a list people write about their mail servers
        let points = match (mail.list, is_nameless(&mail.name), leads_away) {
            (true, ..) | (false, false, false) => 1,
            (false, true, _) => 4,
            (false, false, true) => 3,
        };
        look.sign(Sign::Mailbox, points);
    }
    // the reader's own address in the subject: a program put it there
    let subject = mail.subject.to_lowercase();
    if !mail.bulk && around.own.iter().any(|own| subject.contains(own.as_str())) {
        look.sign(Sign::OwnName, 2);
    }
    if companies::is_free_mail(from) && wants.order {
        let number = words::has_number(&mail.text);
        look.sign(
            Sign::PrivateMailbox,
            if wants.call || number { 4 } else { 2 },
        );
    }
    // "Invoice PayPal", "Anna via DocuSign": no claim, and not theirs either
    let in_name = words::plain(&mail.name);
    let named = |c: &&Company| {
        c.kind == companies::Kind::Own
            && !c.may_own(from)
            && std::iter::once(&c.name)
                .chain(c.also)
                .map(|n| words::plain(n))
                .any(|n| n.trim().chars().count() >= 5 && in_name.contains(&n))
    };
    if let Some(company) = companies::COMPANIES
        .iter()
        .find(|c| !mail.list && named(c) && !is_undelivered(mail, c))
    {
        // "Anna via DocuSign" says that DocuSign sent it, "PayPal via Example Shop" says who did
        let sent_by = words::plain(&mail.name)
            .split(" via ")
            .nth(1)
            .is_some_and(|by| by.contains(words::plain(company.name).trim()));
        look.sign(Sign::ForeignCompany, if sent_by { 3 } else { 2 });
    }
    // it speaks of a company in the subject, or tells its reader to do something with its account
    // one real link in the foot is no excuse while others lead somewhere else
    let company = spoken_of(&mail.subject, &mail.text).filter(|c| {
        let mut hosts = mail
            .links
            .iter()
            .filter_map(|a| link::read(&a.href))
            .map(|l| l.host)
            .peekable();
        !c.may_own(from) && (hosts.peek().is_none() || !hosts.all(|host| c.may_own(&host)))
    });
    let alone = look.signs.is_empty() && look.warning.is_none();
    if company.is_some() && mail.bulk && wants.data {
        // newsletters write about frauds and about ways to pay
        look.sign(Sign::SpeaksOfCompany, 1);
    } else if company.is_some() && !mail.bulk && (wants.data || wants.fee || wants.threat) {
        look.sign(Sign::SpeaksOfCompany, 2);
        if leads_away {
            look.points += 1;
        }
    }
    if company.is_some() && wants.call {
        look.points += 1;
    }
    let beside = !alone || look.signs.contains(&Sign::SpeaksOfCompany);
    // what a stranger never needs of somebody, and what everybody writes about
    let much = wants.voucher || wants.code || wants.new_account;
    if beside && (much || wants.data || wants.call || wants.document) {
        look.sign(Sign::Wants, 2);
    } else if (beside && wants.wants_something()) || (much && !mail.bulk) {
        look.sign(Sign::Wants, 1);
    }
    if beside && (wants.threat || wants.hurry) {
        look.sign(Sign::Presses, 1);
    }
}

/// The company a mail speaks of as if it were its own: in the subject, or as "your PayPal account". A name that is an
/// everyday word or an abbreviation too counts only as "your ...".
fn spoken_of(subject: &str, text: &str) -> Option<&'static Company> {
    let (subject, text) = (words::plain(subject), words::plain(text));
    companies::COMPANIES.iter().find(|company| {
        std::iter::once(&company.name)
            .chain(company.also)
            .any(|name| {
                let name = words::plain(name);
                let name = name.trim();
                if name.chars().count() < 3 {
                    return false;
                }
                let alone = matches!(company.kind, companies::Kind::Own | companies::Kind::Group)
                    && subject.contains(&format!(" {name} "));
                alone
                    || [
                        "ihr", "ihre", "ihrem", "ihren", "ihres", "your", "dein", "deinem", "deine",
                    ]
                    .iter()
                    .any(|your| {
                        text.contains(&format!(" {your} {name} "))
                            || subject.contains(&format!(" {your} {name} "))
                    })
            })
    })
}

/// The text without the quoted lines and without the old message that Outlook puts below an answer.
fn own_text(text: &str) -> String {
    let lines = quote_lines(text);
    let old = lines.iter().position(|line| {
        let line = line.text.trim();
        let words = line.trim_start_matches(['-', ' ']).to_lowercase();
        line.starts_with("-----")
            && [
                "urspr",
                "original",
                "forwarded message",
                "weitergeleitete nachricht",
            ]
            .iter()
            .any(|mark| words.starts_with(mark))
    });
    let below_head = lines.windows(2).position(|two| {
        let begins = |line: &str, words: [&str; 2]| {
            words
                .iter()
                .any(|word| line.trim_start_matches('*').starts_with(word))
        };
        begins(&two[0].text, ["Von: ", "From: "]) && begins(&two[1].text, ["Gesendet: ", "Sent: "])
    });
    let end = old
        .into_iter()
        .chain(below_head)
        .min()
        .unwrap_or(lines.len());
    lines
        .into_iter()
        .take(end)
        .filter(|line| line.level == 0)
        .map(|line| line.text)
        .collect::<Vec<_>>()
        .join("\n")
}

/// What came of reading a mail's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Body {
    /// All of it was read. A mail without any text is read too.
    Read,
    /// Some text, or the whole mail, cannot be read.
    NotRead,
}

impl Body {
    /// Of a mail in which no part was found at all.
    fn of_nothing(bytes: &[u8]) -> Body {
        if bytes.iter().all(u8::is_ascii_whitespace) {
            Body::Read
        } else {
            Body::NotRead
        }
    }

    fn of(message: &Message<'_>) -> Body {
        let is_missed = |part: &MessagePart<'_>| {
            if part.contents().iter().all(u8::is_ascii_whitespace) {
                return false;
            }
            let kind = part
                .content_type()
                .map(|kind| kind.ctype().to_ascii_lowercase());
            match kind.as_deref() {
                // a part that says nothing of itself is text. The library gives up at a transfer encoding that is none and at a
                // part without an end, and calls it an attachment then
                None | Some("text") => {
                    let is_file = part
                        .content_disposition()
                        .is_some_and(ContentType::is_attachment);
                    // of the encodings that are no standard some programs know this one; the library reads its letters as text
                    let is_uuencoded = part.content_transfer_encoding().is_some_and(|name| {
                        ["x-uuencode", "uuencode", "x-uue", "uue"]
                            .iter()
                            .any(|uu| name.trim().eq_ignore_ascii_case(uu))
                    });
                    (part.is_encoding_problem || is_uuencoded) && !is_file
                }
                // it names its parts and has none, or does not say what divides them: some programs show what stands there
                Some("multipart") => !matches!(part.body, PartType::Multipart(_)),
                Some(_) => false,
            }
        };
        if message.parts.iter().any(is_missed) {
            Body::NotRead
        } else {
            Body::Read
        }
    }
}

/// Reads what is needed of a mail's bytes.
fn read(bytes: &[u8]) -> Mail {
    let head = Head::read(bytes);
    let (sender, unclear) = match head.sender() {
        Sender::One(address) | Sender::Unquoted(address) => (address.to_lowercase(), false),
        Sender::Missing | Sender::Name => (String::new(), false),
        Sender::Unclear(_) => (String::new(), true),
    };
    let alone = |name: &str| head.alone(name);
    let name = alone("from").and_then(|from| {
        let message = MessageParser::default().parse(&from)?;
        let names: Vec<&str> = message.from()?.iter().filter_map(|a| a.name()).collect();
        Some(names.join(", "))
    });
    let reply_to = if head.is_unclear("reply-to") {
        Vec::new()
    } else {
        alone("reply-to")
            .and_then(|field| {
                Some(
                    MessageParser::default()
                        .parse(&field)?
                        .reply_to()?
                        .iter()
                        .filter_map(|a| a.address())
                        .map(str::to_lowercase)
                        .collect(),
                )
            })
            .unwrap_or_default()
    };
    let subject = alone("subject")
        .and_then(|field| {
            MessageParser::default()
                .parse(&field)?
                .subject()
                .map(str::to_string)
        })
        .unwrap_or_default();
    let has = |wanted: &str| head.fields().any(|(name, _)| name == wanted);
    let list = has("list-id") || has("list-post");
    let bulk = list
        || has("list-unsubscribe")
        || head.fields().any(|(name, value)| {
            name == "precedence"
                && matches!(
                    value.trim().to_ascii_lowercase().as_str(),
                    "bulk" | "list" | "junk"
                )
        });
    let begins = subject.trim_start().to_lowercase();
    let answers = has("in-reply-to")
        || ["re:", "aw:", "fw:", "fwd:", "wg:"]
            .iter()
            .any(|mark| begins.starts_with(mark));
    let whole = head.whole(bytes);
    let mut mail = Mail {
        sender,
        name: name.unwrap_or_default(),
        reply_to,
        subject,
        text: String::new(),
        own_text: String::new(),
        seen: String::new(),
        hidden: Vec::new(),
        quoted: String::new(),
        page: html::Page::default(),
        extent: Extent::Whole,
        links: Vec::new(),
        files: Vec::new(),
        bulk,
        list,
        unclear,
        body: Body::Read,
        answers,
    };
    let Some(message) = MessageParser::default().parse(&whole[..]) else {
        mail.body = Body::of_nothing(bytes);
        return mail;
    };
    mail.body = if head.holds_text() {
        Body::NotRead
    } else {
        Body::of(&message)
    };
    let has_page = message.html_bodies().any(|part| part.is_text_html());
    // a message without a text part gets its page as text from the library: read once below
    let text = if has_page && !message.text_bodies().any(|part| !part.is_text_html()) {
        String::new()
    } else {
        message
            .body_text(0)
            // drop: a mail without a text part has no text; one whose text cannot be read is `Body::NotRead`
            .unwrap_or_default()
            .into_owned()
    };
    let text = match text.char_indices().nth(MOST_TEXT) {
        Some((end, _)) => {
            mail.extent = Extent::Part;
            text[..end].to_string()
        }
        None => text,
    };
    mail.own_text = own_text(&text);
    mail.text = text;
    if message.html_bodies().any(|part| part.is_text_html()) {
        mail.page = html::read(&message.body_html(0).unwrap_or_default());
        mail.links = std::mem::take(&mut mail.page.links);
        mail.extent = both(mail.extent, mail.page.extent);
        let in_page = [iban::find(&mail.page.text), iban::find(&mail.page.quoted)].concat();
        mail.hidden = iban::find(&mail.page.hidden);
        mail.hidden.extend(iban::find(&mail.text).into_iter().filter(|number| !in_page.contains(number)));
        // the page is what is shown; a harmless text beside it is for filters
        mail.text.push('\n');
        mail.text.push_str(&mail.page.text);
        mail.own_text = mail.page.own_text.clone();
        mail.seen = std::mem::take(&mut mail.page.seen);
        mail.quoted = std::mem::take(&mut mail.page.quoted);
    } else {
        mail.seen.clone_from(&mail.own_text);
        mail.page.letters = mail.text.chars().filter(|c| !c.is_whitespace()).count();
        let own: std::collections::HashSet<&str> = mail.own_text.split_whitespace().collect();
        mail.links = mail
            .text
            .split_whitespace()
            .filter(|w| w.contains("://") || w.to_ascii_lowercase().starts_with("www."))
            .take(html::MOST_LINKS)
            .map(|w| html::Anchor {
                text: String::new(),
                href: w
                    .trim_matches(|c: char| "<>()[],;.\"'!".contains(c))
                    .to_string(),
                quoted: !own.contains(w),
            })
            .collect();
    }
    mail.files = message
        .attachments()
        .enumerate()
        .map(|(at, part)| {
            let name = part.attachment_name().unwrap_or_default().to_string();
            let lower = name.to_lowercase();
            let contents = part.contents();
            let is_page = part.is_text_html()
                || [".html", ".htm", ".shtml", ".xhtml", ".svg"]
                    .iter()
                    .any(|e| lower.ends_with(e));
            // one that was not read asks, like one that wants a password
            let asks_password = is_page
                && (at >= MOST_PAGES || {
                    let page = html::read(&String::from_utf8_lossy(
                        &contents[..contents.len().min(MOST_PAGE)],
                    ));
                    page.password || (page.active && page.form)
                });
            File {
                asks_password,
                locked: is_locked(contents),
                name,
            }
        })
        .collect();
    mail
}

/// Whether an archive opens only with a password, by its first bytes: ZIP (the flag of its first file) and 7z or RAR with
/// their names hidden are the ones that go by mail.
fn is_locked(contents: &[u8]) -> bool {
    contents.starts_with(b"PK\x03\x04") && contents.get(6).is_some_and(|flags| flags & 1 == 1)
}

#[cfg(test)]
#[path = "look_test.rs"]
mod look_test;

#[cfg(test)]
#[path = "measure_test.rs"]
mod measure_test;
