//! A known name among other words: in front of somebody else's domain, or joined with "login" and the like.

use std::collections::HashSet;

use crate::{
    companies::Kind,
    host::Host,
    picture,
    typing::{self, Slip},
};

/// One word of a name and where it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Part {
    /// Its bare picture.
    pub picture: String,
    /// Its letters, as a finger typed them.
    pub letters: String,
    /// The number of its label, from the left.
    pub label: usize,
    /// Its label ends behind it, or a sign that looks like a slash stands there: everything but a `-`.
    pub last: bool,
}

/// The picture of a word, as names are compared.
pub(crate) fn picture_of(word: &str) -> String {
    picture::bare(&picture::with_accents(word))
}

/// The words of every label before the public suffix. A `-` and signs that look like a slash part them.
pub(crate) fn parts(host: &Host) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::new();
    for (at, label) in host.chosen().iter().enumerate() {
        let mut word = String::new();
        for c in label.chars() {
            if (c.is_alphanumeric() && !is_like_a_slash(c)) || is_joined_mark(c) {
                word.push(c);
                continue;
            }
            if !word.is_empty() {
                out.push(Part {
                    picture: picture_of(&word),
                    letters: picture::letters(&word),
                    label: at,
                    last: false,
                });
                word.clear();
            }
            if let Some(part) = out.last_mut().filter(|p| p.label == at && c != '-') {
                part.last = true;
            }
        }
        if !word.is_empty() {
            out.push(Part {
                picture: picture_of(&word),
                letters: picture::letters(&word),
                label: at,
                last: false,
            });
        }
        if let Some(part) = out.last_mut().filter(|p| p.label == at) {
            part.last = true;
        }
    }
    out
}

/// Letters of other scripts that a person takes for a slash.
fn is_like_a_slash(c: char) -> bool {
    matches!(c, 'ノ' | 'ﾉ' | '丿' | '〳' | 'ǀ' | 'ᐟ')
}

/// A mark that belongs to the letter before it (an accent, a vowel sign).
fn is_joined_mark(c: char) -> bool {
    matches!(u32::from(c), 0x0300..=0x036F | 0x0591..=0x05C7 | 0x064B..=0x065F | 0x0900..=0x0DFF)
}

/// Words of signing in and of accounts, German and English, that a stranger puts beside a company's name.
static ACCOUNT: &[&str] = &[
    "login",
    "logon",
    "signin",
    "signon",
    "anmelden",
    "anmeldung",
    "einloggen",
    "konto",
    "konten",
    "kundenkonto",
    "kontocheck",
    "account",
    "accounts",
    "verify",
    "verified",
    "verification",
    "verifizierung",
    "verifizieren",
    "verifikation",
    "validierung",
    "validation",
    "bestaetigung",
    "bestatigung",
    "bestaetigen",
    "bestatigen",
    "confirm",
    "confirmation",
    "aktualisierung",
    "aktualisieren",
    "datenabgleich",
    "password",
    "passwort",
    "kennwort",
    "unlock",
    "entsperren",
    "entsperrung",
    "freischaltung",
    "freischalten",
    "reaktivierung",
    "reactivate",
    "activate",
    "aktivierung",
    "aktivieren",
    "wallet",
    "refund",
    "refunds",
    "erstattung",
    "rueckerstattung",
    "ruckerstattung",
    "steuererstattung",
    "phototan",
    "pushtan",
    "tan",
    "tan2go",
    "bestsign",
    "securego",
    "banking",
    "onlinebanking",
    "auth",
    "authentication",
    "authentifizierung",
    "2fa",
    "mfa",
    "sso",
    "ident",
    "gesperrt",
    "suspended",
    "limited",
    "recovery",
    "restore",
    "sicherheitscenter",
    "sicherheitscheck",
    "pruefung",
    "ueberpruefung",
    "kaeuferschutz",
];
/// Safety and help: a trade of their own. Beside a long name nobody else has they are a trick, beside a short one they may
/// be a firm ("GLS Sicherheit").
static HELP: &[&str] = &[
    "secure",
    "secured",
    "security",
    "safety",
    "sicher",
    "sicherheit",
    "alert",
    "alerts",
    "warnung",
    "support",
    "helpdesk",
    "kundenservice",
    "kundendienst",
    "kundencenter",
];
/// Money.
static MONEY: &[&str] = &[
    "billing",
    "payment",
    "payments",
    "zahlung",
    "zahlungen",
    "rechnung",
    "rechnungen",
    "invoice",
];
/// What a parcel is said to cost. Beside a bank it is a page that compares fees.
static FEES: &[&str] = &[
    "gebuehr",
    "gebuehren",
    "gebuhr",
    "gebuhren",
    "zoll",
    "zollgebuehr",
    "zollgebuehren",
    "zustellgebuehr",
    "nachgebuehr",
    "versandgebuehr",
    "customs",
    "fee",
];
/// Words of ordinary business. They prove nothing.
static TRADE: &[&str] = &[
    "update",
    "updates",
    "id",
    "service",
    "services",
    "zustellung",
    "sendung",
    "sendungsverfolgung",
    "tracking",
    "delivery",
    "paket",
    "abo",
    "info",
    "news",
    "portal",
    "center",
];
/// Words that say nothing.
static FILL: &[&str] = &[
    "my", "mein", "meine", "ihr", "ihre", "www", "de", "com", "e", "app", "online", "web",
    "kunden", "customer", "user", "hilfe", "help", "the", "und", "and", "neu", "new", "check",
    "log", "in", "sign",
];
/// The few with which an everyday name means the company all the same: elster-login, apple-id.
static ENTRY: &[&str] = &[
    "login",
    "signin",
    "konto",
    "account",
    "id",
    "verify",
    "verifizierung",
];

/// The lists as pictures.
#[derive(Debug, Clone)]
pub(crate) struct Lists {
    account: HashSet<String>,
    help: HashSet<String>,
    money: HashSet<String>,
    fees: HashSet<String>,
    trade: HashSet<String>,
    fill: HashSet<String>,
    entry: HashSet<String>,
}

impl Default for Lists {
    fn default() -> Self {
        let set = |words: &[&str]| words.iter().map(|w| picture_of(w)).collect();
        Self {
            account: set(ACCOUNT),
            help: set(HELP),
            money: set(MONEY),
            fees: set(FEES),
            trade: set(TRADE),
            fill: set(FILL),
            entry: set(ENTRY),
        }
    }
}

/// What stands beside a name.
#[derive(Default)]
struct Rest {
    count: usize,
    account: bool,
    help: bool,
    money: bool,
    fees: bool,
    trade: bool,
    /// Every word is one of the lists: nothing of somebody's own ("hamburg", "blog", "meier").
    only_ours: bool,
    entry: bool,
}

impl Lists {
    pub fn is_account(&self, word: &str) -> bool {
        self.account.contains(word)
    }

    fn rest<'a>(&self, words: impl Iterator<Item = &'a str>) -> Rest {
        let mut rest = Rest {
            only_ours: true,
            ..Rest::default()
        };
        for word in words {
            // "24" and the like say nothing, also behind a word: login2
            let short = word.trim_end_matches(|c: char| c.is_ascii_digit());
            let word = if self.account.contains(word) {
                word
            } else {
                short
            };
            if word.is_empty() {
                continue;
            }
            rest.count += 1;
            rest.account |= self.account.contains(word);
            rest.help |= self.help.contains(word);
            rest.money |= self.money.contains(word);
            rest.fees |= self.fees.contains(word);
            rest.trade |= self.trade.contains(word);
            rest.entry |= self.entry.contains(word);
            rest.only_ours &= [
                &self.account,
                &self.help,
                &self.money,
                &self.fees,
                &self.trade,
                &self.fill,
            ]
            .iter()
            .any(|list| list.contains(word));
        }
        rest
    }
}

/// A known domain that stands in the name in front of what was really registered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Front {
    /// As it is written: `paypal.com.evil.example`, `paypal.com-login.example`.
    Dotted,
    /// With `-` for the dot: `paypal-com.example`.
    Dashed,
    /// The name without its ending is a label of its own: `paypal.evil.example`.
    Alone,
}

/// Whether the known domain (the pictures of the words of its label, and of its ending) stands in front.
pub(crate) fn in_front(
    host: &Host,
    parts: &[Part],
    label: &str,
    words: &[String],
    ending: &[String],
) -> Option<Front> {
    let whole = words.len() + ending.len();
    let mut found = None;
    if !words.is_empty() && parts.len() >= whole {
        for (at, window) in parts.windows(whole).enumerate() {
            if !window
                .iter()
                .map(|p| &p.picture)
                .eq(words.iter().chain(ending))
            {
                continue;
            }
            // it must begin a word of its own: at the start of a label, or behind "www"
            if at > 0 && !parts[at - 1].last && parts[at - 1].picture != "www" {
                continue;
            }
            // the dot between the name and its ending is a real one: paypal.com-konto.example reads as paypal.com too
            if window[words.len() - 1].last {
                return Some(Front::Dotted);
            }
            // "de" and "es" are words too: casa-de-campo is no casa.de
            if window[whole - 1].last {
                found = Some(Front::Dashed);
            }
        }
    }
    let registered = host.own_place().unwrap_or(0);
    found.or_else(|| {
        host.chosen()
            .iter()
            .take(registered)
            .any(|l| l == label)
            .then_some(Front::Alone)
    })
}

/// A company, as it is looked for among other words.
#[derive(Debug, Clone)]
pub(crate) struct Wanted {
    pub kind: Kind,
    /// Its names as pictures, without spaces and dashes.
    pub names: Vec<String>,
    /// The same as letters, for typing errors.
    pub typed: Vec<String>,
    /// Those of the names that are the company's own, not a product or half a name.
    pub main: Vec<String>,
    /// Honest names one typing error away, as pictures.
    pub not: Vec<String>,
    /// It brings parcels: a fee beside its name is the trick.
    pub fees: bool,
}

impl Wanted {
    /// One name of the caller's own list, as a picture and as letters.
    pub fn of_one(picture: &str, letters: &str) -> Self {
        Self {
            kind: Kind::Own,
            names: vec![picture.to_string()],
            typed: vec![letters.to_string()],
            main: vec![picture.to_string()],
            not: Vec::new(),
            fees: false,
        }
    }
}

/// Letters a company's name must have to be found inside a longer word, and with words of safety and money beside it.
const LONG_ENOUGH: usize = 6;
/// And to leave a hint when it stands beside any other word.
const WORD_FROM: usize = 5;

/// Whether a company's name stands beside other words in one label of the name. `Some(true)`: as only a stranger writes it.
/// `Some(false)`: a hint. `None`: not there, or as others use the word.
pub(crate) fn beside(host: &Host, parts: &[Part], wanted: &Wanted, lists: &Lists) -> Option<bool> {
    let registered = host.own_place()?;
    let account_registered = parts
        .iter()
        .any(|p| p.label == registered && lists.is_account(&p.picture));
    let mut best = None;
    for label in 0..=registered {
        let words: Vec<&str> = parts
            .iter()
            .filter(|p| p.label == label)
            .map(|p| p.picture.as_str())
            .collect();
        // a label of the registered name, or below somebody else's name that speaks of accounts itself
        let counts = label == registered || account_registered;
        for name in &wanted.names {
            let Some((rest, own_word)) = around(&words, name, wanted, lists) else {
                continue;
            };
            let sure = judge(wanted, name, &rest, own_word, &host.ending());
            best = match (best, sure) {
                (_, Some(true)) if counts => return Some(true),
                (_, Some(_)) => Some(false),
                (best, None) => best,
            };
        }
        // paypall-login: a typing error beside such a word
        if counts && wanted.kind == Kind::Own {
            let typed: Vec<&str> = parts
                .iter()
                .filter(|p| p.label == label)
                .map(|p| p.letters.as_str())
                .collect();
            let near = |w: &str, name: &String| {
                name.chars().count() >= LONG_ENOUGH
                    && matches!(
                        typing::slip(w, name),
                        Some(Slip::Swapped | Slip::Doubled | Slip::Missing | Slip::Near)
                    )
            };
            let misspelt = |at: &usize| {
                wanted.typed.iter().any(|name| near(typed[*at], name))
                    && !wanted.not.iter().any(|n| n == words[*at])
            };
            if let Some(at) = (0..typed.len()).find(misspelt) {
                let rest = lists.rest(
                    words
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| *i != at)
                        .map(|(_, w)| *w),
                );
                if rest.account && rest.only_ours {
                    return Some(true);
                }
            }
        }
    }
    best
}

/// What stands around `name` in the words of a label, and whether the name is a word of its own there.
fn around(words: &[&str], name: &str, wanted: &Wanted, lists: &Lists) -> Option<(Rest, bool)> {
    // as one or more whole words: trade-republic-login, pay-pal-login, deutschebank-login
    for from in 0..words.len() {
        let mut joined = String::new();
        for to in from..words.len() {
            joined.push_str(words[to]);
            if joined.len() > name.len() {
                break;
            }
            if joined == name {
                if from == 0 && to + 1 == words.len() {
                    // nothing stands beside it
                    return None;
                }
                let rest = lists.rest(words[..from].iter().chain(&words[to + 1..]).copied());
                return Some((rest, true));
            }
        }
    }
    // written against other words without a dash: paypalsecure, my-paypallogin
    if name.chars().count() < LONG_ENOUGH
        || wanted.kind == Kind::Everyday
        || wanted.kind == Kind::Common
    {
        return None;
    }
    let (at, front, back) = words
        .iter()
        .enumerate()
        .find_map(|(at, word)| word.split_once(name).map(|(front, back)| (at, front, back)))?;
    if wanted.not.iter().any(|n| n == words[at]) {
        return None;
    }
    let rest = lists.rest(
        [front, back]
            .into_iter()
            .chain(
                words
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != at)
                    .map(|(_, w)| *w),
            )
            .filter(|w| !w.is_empty()),
    );
    Some((rest, false))
}

fn judge(
    wanted: &Wanted,
    name: &String,
    rest: &Rest,
    own_word: bool,
    ending: &str,
) -> Option<bool> {
    let length = name.chars().count();
    let hint = |yes: bool| yes.then_some(false);
    match wanted.kind {
        Kind::Own => {
            // google-security-news and paypal-gebuehren are pages about the company
            let help = length >= LONG_ENOUGH
                && wanted.main.contains(name)
                && (rest.help || rest.money)
                && !rest.trade;
            let speaks = rest.account || help || (wanted.fees && (rest.fees || rest.money));
            if rest.only_ours && speaks {
                return Some(true);
            }
            hint(own_word && (length >= WORD_FROM || speaks) || (!own_word && rest.only_ours))
        }
        Kind::Group => {
            if !(rest.account || rest.help || rest.money) {
                return None;
            }
            // the houses of a group have names of their own at home
            Some(rest.only_ours && !["de", "at", "ch", "it", "lu"].contains(&ending))
        }
        Kind::Everyday => match (own_word, rest.count, rest.entry) {
            (true, 1, true) => Some(true),
            _ => hint(own_word && rest.account),
        },
        Kind::Common => hint(own_word && rest.count == 1 && rest.entry),
    }
}

#[cfg(test)]
#[path = "words_test.rs"]
mod words_test;
