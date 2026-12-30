//! Look-alike domains: `paypa1.com`, a Cyrillic letter, `paypal.com.evil.example`, `paypal-login.example`.
//!
//! [`is_like`] compares a name with the names the person knows ([`Known`]): the domains they have written to, their contacts,
//! their own, and a list of often imitated companies ([`companies::COMPANIES`]). It says which one a name imitates and how
//! ([`Finding`]). [`link`] reads where a link really goes. The library asks nobody: no network, no file, no dependency.
//!
//! **It must not cry wolf.** [`Finding::sure`] is for a warning, and is given only for tricks with a name nobody else has:
//! PayPal, Commerzbank. Everyday words (Apple, Zoll, "office", "email"), short names, surnames and trades are hints at most:
//! hofmann.example and hoffmann.example are two firms, `email.support.firma.example` is somebody's newsletter.
//! The honest cases that stay silent were learned from Chromium's `lookalike_url_util.cc` (its rules, not its code), from
//! names in Germany and from a review with 200 honest names; `honest_test.rs` holds them.
//!
//! **Data**: `data/suffixes.txt` (Public Suffix List of 21 December 2026, MPL-2.0), `data/pictures.txt` and
//! `data/capitals.txt` (Unicode TR39 18.0.0) and `data/plain.txt` (all three Unicode-3.0, `data/LICENSE-UNICODE.txt`). `data/make.py` writes them and names the checksums.

pub mod companies;
mod host;
pub mod link;
mod picture;
mod punycode;
mod suffix;
mod typing;
mod words;

use std::collections::HashSet;

use companies::{Company, Kind, COMPANIES, FREE_MAIL};
use host::Host;
pub use host::{is_blank, is_invisible, readable, registered};
pub use picture::{read_as_ascii, NameAsRead};
use picture::Trick;
use typing::Slip;
use words::{Front, Lists, Part, Wanted};

/// The data in this library that is not its own, each with its licence, for the About of an app that brings it.
pub const CREDITS: [(&str, &str); 2] = [("Public Suffix List (publicsuffix.org)", "MPL-2.0"), ("Unicode security data (unicode.org)", "Unicode-3.0")];

/// The most names [`Known`] holds. More are not taken in.
pub const MOST_KNOWN: usize = 20_000;
/// Labels shorter than this are compared by their picture only: between short names one letter is a different name.
const TYPING_FROM: usize = 5;
/// From this length on a letter that is easily overlooked is no accident in a rare name, whatever stands behind the dot.
const LONG: usize = 8;
/// And from this one on any typing error.
const VERY_LONG: usize = 9;

/// Where a known name comes from. It decides how much a resemblance says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    /// The person's own domain.
    Own,
    /// Somebody the person knows: a contact, or an address they have written to.
    Contact,
    /// One of the often imitated companies, or a provider of mailboxes.
    Listed,
    /// Named by the caller ([`Known::from_domains`]).
    Given,
}

/// How a name imitates another one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum How {
    /// Letters that look the same: `paypa1`, `arnazon`, a Cyrillic `а`, an invisible one in between.
    Letters,
    /// A typing error away: `paypall`, `papyal`.
    Typo,
    /// The real name stands in front of somebody else's: `paypal.com.evil.example`.
    NameInFront,
    /// The name with more words: `paypal-login.example`.
    NamePlusWords,
    /// The name with another ending: `paypal.example`. Never sure: companies have many endings.
    OtherEnding,
}

impl How {
    /// A stable short word for files and programs.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            How::Letters => "letters",
            How::Typo => "typo",
            How::NameInFront => "name-in-front",
            How::NamePlusWords => "name-plus-words",
            How::OtherEnding => "other-ending",
        }
    }
}

/// What a name imitates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// The known domain, `paypal.com`.
    pub imitates: String,
    pub how: How,
    /// Where the known domain comes from.
    pub source: Source,
    /// Certain enough to warn a person. When false: a hint among others.
    pub sure: bool,
}

/// How much a resemblance to a known name says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Weight {
    /// A name nobody else has, or one the caller singles out.
    Rare,
    /// Somebody the person knows. Firms are called like people, and people have surnames that differ by a letter.
    Person,
    /// An everyday word, a product, a provider of mailboxes: apple, office, email.
    Everyday,
}

/// A known name, prepared for comparing.
#[derive(Debug, Clone)]
struct Entry {
    domain: String,
    label: String,
    ending: String,
    /// Its bare picture and its letters.
    bare: String,
    letters: String,
    /// The pictures of the words of the label and of the ending.
    words: Vec<String>,
    tail: Vec<String>,
    source: Source,
    weight: Weight,
    /// The place in [`COMPANIES`].
    company: Option<usize>,
}

/// The names a person knows.
#[derive(Debug, Clone, Default)]
pub struct Known {
    entries: Vec<Entry>,
    /// The registered domains, for the quick look.
    names: HashSet<String>,
    /// The companies that are looked for in longer names, with the place of each in [`COMPANIES`].
    listed: Vec<(usize, Wanted)>,
    /// The names of the caller that are looked for in the same way, with the place of the entry.
    given: Vec<(usize, Wanted)>,
    lists: Lists,
}

impl Known {
    /// Knows nothing.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Exactly these names and nothing else, for a program that has its own list.
    #[must_use]
    pub fn from_domains<I, S>(domains: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut known = Self::new();
        for domain in domains {
            known.add(domain.as_ref(), Source::Given);
        }
        known
    }

    /// The often imitated companies and the providers of mailboxes. The person's own names come on top ([`Known::add`]).
    #[must_use]
    pub fn listed() -> Self {
        let mut known = Self::default();
        // each site first: instagram.com is Instagram's, and one of Facebook's domains
        for (at, company) in COMPANIES.iter().enumerate() {
            known.put(company.site, Source::Listed, Some(at));
            known.listed.push((at, company.wanted()));
        }
        for (at, company) in COMPANIES.iter().enumerate() {
            for domain in company.domains {
                known.put(domain, Source::Listed, Some(at));
            }
        }
        for domain in FREE_MAIL {
            known.put(domain, Source::Listed, None);
        }
        known
    }

    /// Adds a name the person knows, with everything below its registered domain. What is no domain is left out; a name
    /// that is there already stays as it is.
    pub fn add(&mut self, domain: &str, source: Source) {
        self.put(domain, source, None);
    }

    fn put(&mut self, domain: &str, source: Source, company: Option<usize>) {
        if self.entries.len() >= MOST_KNOWN {
            return;
        }
        let Some(host) = Host::parse(domain).filter(|host| !host.odd) else {
            return;
        };
        let (registered, label, ending) = match (host.registered(), host.own_label()) {
            (Some(registered), Some(label)) => (registered, label.to_string(), host.ending()),
            // a public suffix is nobody's name, what lies below it belongs to strangers. A caller may name one all the same:
            // githubusercontent.com
            _ if source == Source::Given && host.hosted => (
                host.text(),
                host.labels[0].clone(),
                host.labels[1..].join("."),
            ),
            _ => return,
        };
        if !self.names.insert(registered.clone()) {
            return;
        }
        let weight = match (source, company.map(|at| &COMPANIES[at])) {
            (Source::Given, _) => Weight::Rare,
            (Source::Listed, Some(company)) if company.is_rare(&label) => Weight::Rare,
            (Source::Listed, _) => Weight::Everyday,
            (Source::Own | Source::Contact, _) => Weight::Person,
        };
        let pictures = |text: &str, cut: char| {
            text.split(cut)
                .filter(|w| !w.is_empty())
                .map(words::picture_of)
                .collect()
        };
        let entry = Entry {
            bare: words::picture_of(&label),
            letters: picture::letters(&label),
            words: pictures(&label, '-'),
            tail: pictures(&ending, '.'),
            label,
            ending,
            domain: registered,
            source,
            weight,
            company,
        };
        if source == Source::Given {
            let wanted = Wanted::of_one(&entry.words.concat(), &entry.letters.replace('-', ""));
            self.given.push((self.entries.len(), wanted));
        }
        self.entries.push(entry);
    }

    /// Whether the name is a known one or lies below one. A name that only seems to be one (an invisible letter) is not.
    #[must_use]
    pub fn holds(&self, name: &str) -> bool {
        Host::parse(name).is_some_and(|host| self.holds_host(&host))
    }

    fn holds_host(&self, host: &Host) -> bool {
        !host.odd
            && (0..host.labels.len().saturating_sub(1))
                .any(|from| self.names.contains(&host.labels[from..].join(".")))
    }

    /// How many names are known.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// A name that is asked about.
struct Name {
    label: String,
    ending: String,
    bare: String,
    letters: String,
    /// The words of all labels before the suffix.
    parts: Vec<Part>,
    host: Host,
}

/// Which known name `name` imitates, and how. `None` for a known name and everything below it, an address, a single label,
/// and a name that resembles nothing. `name` is a host name without a port; letters of other alphabets may stand in it as
/// they are or as `xn--`.
#[must_use]
pub fn is_like(name: &str, known: &Known) -> Option<Finding> {
    let host = Host::parse(name)?;
    if known.holds_host(&host) {
        return None;
    }
    let label = host.own_label()?.to_string();
    let name = Name {
        bare: words::picture_of(&label),
        letters: picture::letters(&label),
        ending: host.ending(),
        parts: words::parts(&host),
        label,
        host,
    };
    let mut best: Option<Finding> = None;
    let mut take = |finding: Option<Finding>| {
        if let Some(finding) = finding {
            if best.as_ref().is_none_or(|b| rank(&finding) < rank(b)) {
                best = Some(finding);
            }
        }
    };
    for entry in &known.entries {
        take(compare_front(&name, entry, &known.lists));
        take(compare(&name, entry));
    }
    let carrier = is_carrier(&name.host);
    let beside = |wanted: &Wanted| {
        words::beside(&name.host, &name.parts, wanted, &known.lists).map(|sure| sure && !carrier)
    };
    for (at, wanted) in &known.listed {
        let company = &COMPANIES[*at];
        take(beside(wanted).map(|sure| Finding {
            imitates: company.site.to_string(),
            how: How::NamePlusWords,
            source: Source::Listed,
            sure,
        }));
        take(house_in_front(&name, company, wanted));
    }
    for (at, wanted) in &known.given {
        take(beside(wanted).map(|sure| known.entries[*at].found(How::NamePlusWords, sure)));
    }
    best
}

/// Sure ones first, then the kind that names the trick best.
fn rank(finding: &Finding) -> (bool, u8, u8) {
    let how = match finding.how {
        How::Letters => 0,
        How::NameInFront => 1,
        How::Typo => 2,
        How::NamePlusWords => 3,
        How::OtherEnding => 4,
    };
    let source = match finding.source {
        Source::Given | Source::Listed => 0,
        Source::Own => 1,
        Source::Contact => 2,
    };
    (!finding.sure, how, source)
}

impl Entry {
    fn found(&self, how: How, sure: bool) -> Finding {
        Finding {
            imitates: self.domain.clone(),
            how,
            source: self.source,
            sure,
        }
    }
}

/// The known name in front of the name that was registered.
fn compare_front(name: &Name, entry: &Entry, lists: &Lists) -> Option<Finding> {
    let front = words::in_front(
        &name.host,
        &name.parts,
        &entry.label,
        &entry.words,
        &entry.tail,
    )?;
    let length = entry.label.chars().count();
    // what was registered speaks of accounts itself: paypal.konto-sicherheit.example
    let registered = name.host.own_place()?;
    let speaks = name
        .parts
        .iter()
        .any(|p| p.label == registered && lists.is_account(&p.picture));
    let company = entry.company.map(|at| &COMPANIES[at]);
    let own_site = company.is_some_and(|c| c.kind == Kind::Everyday && c.label() == entry.label);
    // google.de.firma.example: a firm counts or shows by country what comes from there
    let by_country = company.is_some_and(Company::is_channel) && entry.ending != "com";
    let sure = match (entry.weight, front) {
        (Weight::Rare, Front::Dotted) => !by_country || speaks,
        // amazon-it.de is a firm for computers
        (Weight::Rare, Front::Dashed) => {
            length >= TYPING_FROM && ["com", "de", "org", "net"].contains(&entry.ending.as_str())
        }
        (Weight::Rare, Front::Alone) if entry.source == Source::Listed && speaks => true,
        (Weight::Rare, Front::Alone) if length >= TYPING_FROM => false,
        // apple.com.evil.example; but mail.de.firma.example and zoll.de.firma.example are the German pages of a firm
        (Weight::Everyday, Front::Dotted) if own_site || speaks => entry.ending == "com" || speaks,
        (Weight::Everyday, Front::Dotted) if length >= TYPING_FROM && entry.ending == "com" => {
            false
        }
        // mailing services put the domain of their customer in front
        (Weight::Person, Front::Dotted | Front::Dashed) => false,
        _ => return None,
    };
    Some(entry.found(How::NameInFront, sure && !is_carrier(&name.host)))
}

/// A house of a group, or a company's name with more words, with its ending in front of somebody else's name:
/// `www.sparkasse-hannover.de.konto.example`, `mein-dkb.de.evil.example`.
fn house_in_front(name: &Name, company: &'static Company, wanted: &Wanted) -> Option<Finding> {
    if !matches!(company.kind, Kind::Own | Kind::Group) || is_carrier(&name.host) {
        return None;
    }
    let registered = name.host.own_place()?;
    let labels = name.host.chosen();
    let ending = |label: &String| {
        (company.ending() == label || label == "de") && (label == "com" || !company.is_channel())
    };
    let found = (0..registered).any(|at| {
        // the next label is its ending, alone or with more words behind: de, com-konto
        let next = labels[at + 1].split('-').next().unwrap_or("").to_string();
        let named = name.parts.iter().filter(|p| p.label == at).any(|p| {
            wanted.main.contains(&p.picture)
                || (company.kind == Kind::Group
                    && wanted
                        .names
                        .iter()
                        .any(|n| n.len() >= LONG && p.picture.starts_with(n)))
        });
        ending(&next) && named
    });
    found.then(|| Finding {
        imitates: company.site.to_string(),
        how: How::NameInFront,
        source: Source::Listed,
        sure: true,
    })
}

/// The registered name beside the known one.
fn compare(name: &Name, entry: &Entry) -> Option<Finding> {
    let company = entry.company.map(|at| &COMPANIES[at]);
    let length = entry.label.chars().count();
    let short = length < TYPING_FROM;
    let same_ending = name.ending == entry.ending;

    if name.label == entry.label {
        if name.host.odd {
            // it is written like the known one, and is another name
            return Some(entry.found(How::Letters, true));
        }
        if name.host.hosted {
            return (entry.weight == Weight::Rare && !short)
                .then(|| entry.found(How::NameInFront, false));
        }
        // companies and providers have many endings, and so have the houses of a group
        let other_firm = company.is_some_and(|c| c.kind != Kind::Own)
            || (entry.source == Source::Listed && company.is_none());
        return (!short && !other_firm).then(|| entry.found(How::OtherEnding, false));
    }
    if company.is_some_and(|c| c.not.contains(&name.label.as_str()) || c.is_member(&name.host)) {
        return None;
    }
    if name.bare == entry.bare {
        return same_picture(name, entry, length, same_ending);
    }
    if name.label.strip_prefix("www") == Some(entry.label.as_str()) && !short {
        return Some(entry.found(How::Typo, entry.weight == Weight::Rare));
    }
    if short || same_but_number(&name.label, &entry.label) {
        return None;
    }
    let slip = typing::slip(&name.letters, &entry.letters)?;
    // a real firm sits one letter beside most names: microsort, payal, avanzia. A letter that is doubled, turned or looks the
    // same is overlooked; another one only in a long name
    let overlooked = matches!(
        slip,
        Slip::Swapped | Slip::Doubled | Slip::Alike | Slip::FirstAlike
    );
    let easy = overlooked || matches!(slip, Slip::Missing | Slip::Near);
    let its_ending = same_ending || company.is_some_and(|c| c.has_ending(&name.ending));
    let sure = match entry.weight {
        Weight::Rare if easy => {
            let sure = match length {
                TYPING_FROM => same_ending && matches!(slip, Slip::Swapped | Slip::Doubled),
                VERY_LONG.. => true,
                LONG.. => overlooked,
                _ => overlooked && its_ending,
            };
            if !sure && !its_ending && entry.source != Source::Listed {
                return None;
            }
            sure
        }
        Weight::Rare if slip == Slip::Far && (its_ending || length >= LONG) => false,
        Weight::Rare if slip == Slip::Dash && entry.source == Source::Listed => false,
        // officer and office, window and windows; hofmann and hoffmann: two firms
        Weight::Everyday if easy && same_ending && length > TYPING_FROM => false,
        Weight::Person if easy && same_ending => false,
        _ => return None,
    };
    Some(entry.found(How::Typo, sure))
}

/// Two names with one picture. Whether that is a trick depends on what makes them alike.
fn same_picture(name: &Name, entry: &Entry, length: usize, same_ending: bool) -> Option<Finding> {
    let long_enough = length >= TYPING_FROM;
    let sure = match (picture::trick(&name.label, &entry.label), entry.weight) {
        // müller and mueller, straße and strasse: one name, written out
        (Trick::Accents, Weight::Person)
            if written_out(&name.label) == written_out(&entry.label) =>
        {
            return None
        }
        (Trick::Accents, Weight::Rare) => long_enough,
        (Trick::Accents, _) => false,
        // no honest name mixes them: whoever writes Cyrillic writes the whole name in it
        (Trick::Foreign, Weight::Rare) => true,
        (Trick::Foreign, _) => length >= 4,
        (Trick::Figures, Weight::Rare) => true,
        (Trick::Shapes, Weight::Rare) | (Trick::Figures, Weight::Everyday) => long_enough,
        (Trick::Shapes, Weight::Everyday) => length >= LONG,
        (Trick::Figures, Weight::Person) => long_enough && same_ending,
        // modern and modem, dorn and dom, hornbach and hombach
        (Trick::Shapes, Weight::Person) => false,
    };
    // rne.example is not me.com
    (sure || long_enough).then(|| entry.found(How::Letters, sure))
}

/// A name with its umlauts written out.
fn written_out(label: &str) -> String {
    label
        .replace('ä', "ae")
        .replace('ö', "oe")
        .replace('ü', "ue")
        .replace('ß', "ss")
}

/// `site45` and `site35`, `shop` and `shop2`: another one of a row, not a trick.
fn same_but_number(a: &str, b: &str) -> bool {
    let trim = |s: &str| s.trim_end_matches(|c: char| c.is_ascii_digit()).to_string();
    let (x, y) = (trim(a), trim(b));
    // a 1 behind a name that has no number is read as an l: paypal1
    let one_more = a.strip_suffix('1') == Some(b);
    x == y && !x.is_empty() && !one_more
}

/// Services that put the name of a page or a customer in front of their own: that is how they work.
fn is_carrier(host: &Host) -> bool {
    static CARRIERS: &[&str] = &[
        "translate.goog",
        "ampproject.org",
        "outlook.com",
        "sharepoint.com",
        "onmicrosoft.com",
        "zendesk.com",
        "atlassian.net",
        "statuspage.io",
    ];
    CARRIERS.iter().any(|c| host.is_below(c))
}

/// Whether the letters of a name come from two alphabets that share shapes, which no honest name does: Latin with Cyrillic
/// or Greek inside one label. Also when an invisible character is in it.
#[must_use]
pub fn mixes_alphabets(name: &str) -> bool {
    Host::parse(name)
        .is_some_and(|host| host.odd || host.labels.iter().any(|l| picture::is_mixed(l)))
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod lib_test;

#[cfg(test)]
#[path = "honest_test.rs"]
mod honest_test;
