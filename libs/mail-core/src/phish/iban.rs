//! Bank accounts in mails: an account number that a sender never used before is the last sign when their mailbox was
//! broken into. What is kept is no number: a keyed fingerprint per sender ([`Memory`]), on this computer only.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use crate::kept;

/// The file of the fingerprints, in an account's folder.
pub const FILE: &str = "bank-accounts.json";
/// The most account numbers that are read of one mail.
const MOST_PER_MAIL: usize = 20;
/// The most senders that are remembered, and the most accounts of one.
const MOST_SENDERS: usize = 5_000;
const MOST_PER_SENDER: usize = 200;
/// Who used so many accounts writes for others: a marketplace, a tax adviser. One more is no surprise.
const WRITES_FOR_OTHERS: usize = 12;
/// The most accounts that an ordinary footer names. A mail with more of them may bury a new one among them.
const MANY: usize = 3;
/// How much of a fingerprint is kept, in bytes.
const KEPT: usize = 16;

/// The lengths of the account numbers of every country that has them (the register of SWIFT, 2026).
static LENGTHS: &[(&str, usize)] = &[
    ("AD", 24), ("AE", 23), ("AL", 28), ("AT", 20), ("AZ", 28), ("BA", 20), ("BE", 16), ("BG", 22), ("BH", 22), ("BI", 27),
    ("BR", 29), ("BY", 28), ("CH", 21), ("CR", 22), ("CY", 28), ("CZ", 24), ("DE", 22), ("DJ", 27), ("DK", 18), ("DO", 28),
    ("EE", 20), ("EG", 29), ("ES", 24), ("FI", 18), ("FK", 18), ("FO", 18), ("FR", 27), ("GB", 22), ("GE", 22), ("GI", 23),
    ("GL", 18), ("GR", 27), ("GT", 28), ("HN", 28), ("HR", 21), ("HU", 28), ("IE", 22), ("IL", 23), ("IQ", 23), ("IS", 26),
    ("IT", 27), ("JO", 30), ("KW", 30), ("KZ", 20), ("LB", 28), ("LC", 32), ("LI", 21), ("LT", 20), ("LU", 20), ("LV", 21),
    ("LY", 25), ("MC", 27), ("MD", 24), ("ME", 22), ("MK", 19), ("MN", 20), ("MR", 27), ("MT", 31), ("MU", 30), ("NI", 28),
    ("NL", 18), ("NO", 15), ("OM", 23), ("PK", 24), ("PL", 28), ("PS", 29), ("PT", 25), ("QA", 29), ("RO", 24), ("RS", 22),
    ("RU", 33), ("SA", 24), ("SC", 31), ("SD", 18), ("SE", 24), ("SI", 19), ("SK", 24), ("SM", 27), ("SO", 23), ("ST", 25),
    ("SV", 28), ("TL", 23), ("TN", 24), ("TR", 26), ("UA", 29), ("VA", 22), ("VG", 24), ("XK", 20), ("YE", 30),
];
/// The fewest digits of an account number, the two of its checksum with them. "At 20 percent of the people" has the letters of
/// one, and in long mails every hundredth such sentence the checksum too.
const LEAST_DIGITS: usize = 10;
/// The most signs between two characters of a number: "DE89-3704", "DE89 / 3704". Blanks and line ends count for none.
const MOST_SIGNS: usize = 3;

/// The remainder of ISO 7064 (MOD 97-10): 1 for a right number.
fn is_right(number: &str) -> bool {
    let (head, tail) = number.split_at(4);
    let mut rest = 0u32;
    for c in tail.chars().chain(head.chars()) {
        let Some(value) = c.to_digit(36) else {
            return false;
        };
        rest = (if value > 9 { rest * 100 } else { rest * 10 } + value) % 97;
    }
    rest == 1
}

/// The mark between two pieces of a text that a page keeps apart although no blank stands there: "KONTO" and the number behind
/// it, each in a tag of its own. Like every other sign that shows nothing it ends a word.
pub(crate) const APART: char = '\u{2063}';

/// Whether a number may begin at a letter.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Begins {
    /// A word begins there.
    Word,
    /// One begins there when its digits follow at once: behind the letters of a word, "KONTODE89...", where "Kunde 89" is none,
    /// and at "No", which stands before every other number too.
    OnlyWithDigits,
    /// It is the inside of another number.
    No,
}

/// What a person reads, one letter after the other.
struct Read {
    /// Letters and digits as capitals of ASCII when they look like one.
    letters: Vec<char>,
    begins: Vec<Begins>,
    /// Whether something that shows nothing, or a mark, stands before it.
    apart: Vec<bool>,
}

impl Read {
    fn of(text: &str) -> Read {
        let mut read = Read { letters: Vec::new(), begins: Vec::new(), apart: Vec::new() };
        // a long text in another alphabet has the same few letters again and again
        let mut alike: HashMap<char, char> = HashMap::new();
        let (mut apart, mut has_digit, mut before) = (true, false, ' ');
        for c in text.chars() {
            if azlin_lookalike::is_invisible(c) {
                apart = true;
                continue;
            }
            let letter = if c.is_ascii() {
                c.to_ascii_uppercase()
            } else {
                *alike.entry(c).or_insert_with(|| azlin_lookalike::read_as_ascii(c).unwrap_or(c))
            };
            // a raised or circled digit is a mark at a number, no part of it
            if !c.is_ascii() && letter.is_ascii_digit() && !is_digit_of_a_font(c) {
                apart = true;
                continue;
            }
            let is_first = apart || read.letters.last().is_none_or(|before| !before.is_alphanumeric());
            has_digit &= !is_first;
            let begins = if is_first || (before.is_lowercase() && c.is_uppercase()) || read.letters.ends_with(&['I', 'B', 'A', 'N']) {
                Begins::Word
            } else if has_digit {
                Begins::No
            } else {
                Begins::OnlyWithDigits
            };
            if letter == 'O' && read.letters.ends_with(&['N']) && !(before.is_uppercase() && c.is_uppercase()) {
                match read.begins.last_mut() {
                    Some(begins) if *begins == Begins::Word => *begins = Begins::OnlyWithDigits,
                    Some(_) | None => {}
                }
            }
            read.letters.push(letter);
            read.begins.push(begins);
            read.apart.push(apart);
            has_digit |= letter.is_ascii_digit();
            (apart, before) = (false, c);
        }
        read
    }

    /// The right number of `length` characters that begins at `from`, however it is divided.
    fn number_at(&self, from: usize, length: usize) -> Option<String> {
        let mut number = String::with_capacity(length);
        let mut signs = 0;
        for (at, c) in self.letters.iter().enumerate().skip(from) {
            if number.len() == length {
                // more digits: it is the beginning of a longer one
                if c.is_ascii_digit() && !self.apart[at] {
                    return None;
                }
                break;
            }
            if c.is_ascii_alphanumeric() {
                // two letters, and the two digits of the checksum
                if matches!(number.len(), 2 | 3) && !c.is_ascii_digit() {
                    return None;
                }
                number.push(*c);
                signs = 0;
            } else if c.is_alphanumeric() {
                return None;
            } else if !c.is_whitespace() {
                signs += 1;
                if signs > MOST_SIGNS {
                    return None;
                }
            }
        }
        let digits = number.bytes().filter(u8::is_ascii_digit).count();
        (number.len() == length && digits >= LEAST_DIGITS && is_right(&number)).then_some(number)
    }
}

/// Whether a digit is an ordinary one in another font: full width, mathematical, of an old screen.
fn is_digit_of_a_font(c: char) -> bool {
    matches!(u32::from(c), 0xff10..=0xff19 | 0x1d7ce..=0x1d7ff | 0x1fbf0..=0x1fbf9)
}

/// The IBANs in a text, each once, without spaces and in capitals. Only right ones: length and checksum.
#[must_use]
pub fn find(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let read = Read::of(text);
    for (at, pair) in read.letters.windows(2).enumerate() {
        if out.len() >= MOST_PER_MAIL {
            break;
        }
        let Some(third) = read.letters.get(at + 2).filter(|_| pair.iter().all(char::is_ascii_alphabetic)) else {
            continue;
        };
        let may_begin = match read.begins[at] {
            Begins::Word => !third.is_ascii_alphabetic(),
            Begins::OnlyWithDigits => third.is_ascii_digit(),
            Begins::No => false,
        };
        if !may_begin {
            continue;
        }
        let Some((_, length)) = LENGTHS.iter().find(|(name, _)| name.chars().eq(pair.iter().copied())) else {
            continue;
        };
        if let Some(number) = read.number_at(at, *length).filter(|number| !out.contains(number)) {
            out.push(number);
        }
    }
    out
}

/// The accounts each sender used, as fingerprints. Without the key, which is in the keyring, neither a sender nor an
/// account number can be tried against it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Memory {
    /// By the fingerprint of a sender.
    senders: BTreeMap<String, Sender>,
}

impl kept::Contents for Memory {
    const FILE: &'static str = FILE;
    const VERSION: u64 = 1;
}

/// What is kept of one sender.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Sender {
    /// The fingerprints of the accounts.
    accounts: Vec<String>,
    /// Those of the accounts that stand in this sender's mail where nobody sees them. Shown, they are new.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    hidden: Vec<String>,
    /// Those that stand only in what this sender quotes. In their own words, they are new.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    quoted: Vec<String>,
    #[serde(default)]
    word: Word,
    /// The sender was among the contacts: when it is no more, this goes too.
    #[serde(default)]
    contact: bool,
}

/// Whether the person was asked about an account of a sender of whom none is known.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Word {
    #[default]
    NotAsked,
    /// A mail is marked and not answered: until then no account is this sender's first one.
    Awaited,
}

/// The key of the fingerprints.
pub type Key = [u8; 32];

/// A new key from the operating system's random source.
///
/// # Errors
///
/// The system gives no random bytes.
pub fn new_key() -> Result<Key, String> {
    use azul_crypto::rng::Rng;
    let mut key = [0; 32];
    azul_crypto::rng::OsRng
        .fill(&mut key)
        .map_err(|e| e.to_string())?;
    Ok(key)
}

/// The key as the keyring keeps it, and back.
#[must_use]
pub fn key_text(key: &Key) -> String {
    key.iter().map(|b| format!("{b:02x}")).collect()
}

#[must_use]
pub fn key_from_text(text: &str) -> Option<Key> {
    let text = text.trim();
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut key = [0; 32];
    for (at, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * at..2 * at + 2], 16).ok()?;
    }
    Some(key)
}

fn fingerprint(key: &Key, kind: &str, text: &str) -> String {
    let mut data = Vec::with_capacity(kind.len() + text.len() + 1);
    data.extend_from_slice(kind.as_bytes());
    data.push(0);
    data.extend_from_slice(text.as_bytes());
    azul_crypto::kdf::blake3_keyed(key, &data)[..KEPT]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// What stands for a sender: the domain of a firm, whose invoices come from more than one address, and the whole address
/// at a provider of mailboxes.
#[must_use]
pub fn sender_name(address: &str) -> String {
    let address = address.trim().to_lowercase();
    let domain = address.rsplit_once('@').map_or("", |(_, domain)| domain);
    match azlin_lookalike::registered(domain) {
        Some(registered) if !azlin_lookalike::companies::is_free_mail(domain) => {
            registered.to_string()
        }
        _ => address,
    }
}

/// The bank accounts a mail names, by where they stand.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Named {
    /// What its sender wrote, where a person sees it.
    pub shown: Vec<String>,
    /// What stands in the mail and is not shown: in a text its style hides, or in the plain text beside a page that has no
    /// such number.
    pub hidden: Vec<String>,
    /// What stands only in the mail it quotes.
    pub quoted: Vec<String>,
    /// Its text speaks of a new account.
    pub says_new: bool,
}

impl Named {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.shown.is_empty() && self.hidden.is_empty() && self.quoted.is_empty()
    }
}

/// What a mail's account numbers say about its sender.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accounts {
    /// The mail names none.
    Nothing,
    /// This sender never sent one before.
    First,
    /// The sender used each of them before.
    Known,
    /// A new one that need not be the sender's: it stands beside a known one, as in a footer with two banks, or only in what the
    /// mail quotes, or the sender writes of many accounts. A stranger in their mailbox writes the old one beside his own too, so
    /// this is said at the mail, and the account is not the sender's yet.
    Beside,
    /// The sender used another one before, and this one is new.
    New,
}

/// Whether the accounts of a sender can be remembered.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Room {
    Free,
    /// There are [`MOST_SENDERS`], and this sender is none of them: [`Memory::keep`] keeps nothing.
    Full,
}

impl Memory {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.senders.is_empty()
    }

    /// Whether [`Memory::keep`] can remember the accounts of `sender`.
    pub fn room_for(&self, key: &Key, sender: &str) -> Room {
        self.room(&fingerprint(key, "sender", &sender_name(sender)))
    }

    fn room(&self, sender: &str) -> Room {
        if self.senders.len() < MOST_SENDERS || self.senders.contains_key(sender) {
            Room::Free
        } else {
            Room::Full
        }
    }

    /// Compares the account numbers of a mail with those its sender used.
    pub fn look(&self, key: &Key, sender: &str, named: &Named) -> Accounts {
        if named.is_empty() {
            return Accounts::Nothing;
        }
        let known = self.senders.get(&fingerprint(key, "sender", &sender_name(sender)));
        let Some(known) = known.filter(|known| !known.accounts.is_empty() || known.word == Word::Awaited) else {
            return Accounts::First;
        };
        let new_in = |numbers: &[String], also: &[String]| {
            let prints = numbers.iter().map(|number| fingerprint(key, "account", number));
            prints.filter(|print| !known.accounts.contains(print) && !also.contains(print)).count()
        };
        let shown = new_in(&named.shown, &[]);
        let (hidden, quoted) = (new_in(&named.hidden, &known.hidden), new_in(&named.quoted, &known.quoted));
        if shown + hidden + quoted == 0 {
            return Accounts::Known;
        }
        // whoever hides a number means nothing good by it: a new one, or a known one beside a new one that is shown
        let is_trick = hidden > 0 || (shown > 0 && !named.hidden.is_empty());
        let is_buried = shown > 0 && named.shown.len() > MANY;
        // a mail that says nothing itself means what it quotes: "see below"
        let (new, all) =
            if named.shown.is_empty() { (quoted, named.quoted.len()) } else { (shown, named.shown.len()) };
        let is_only = new == all && known.accounts.len() < WRITES_FOR_OTHERS;
        if named.says_new || is_trick || is_buried || is_only {
            Accounts::New
        } else {
            Accounts::Beside
        }
    }

    /// Keeps the account numbers of a mail for its sender; of too many, the oldest go. True when something changed.
    pub fn keep(&mut self, key: &Key, sender: &str, numbers: &[String]) -> bool {
        let sender = fingerprint(key, "sender", &sender_name(sender));
        if numbers.is_empty() || self.room(&sender) == Room::Full {
            return false;
        }
        let known = self.senders.entry(sender).or_default();
        let was_asked = std::mem::take(&mut known.word) == Word::Awaited;
        add(&mut known.accounts, key, numbers) || was_asked
    }

    /// Keeps what stands in a mail of a known sender where nobody sees it, and what it quotes: the same in the same place says
    /// nothing new again. It is none of the sender's accounts.
    pub fn keep_beside(&mut self, key: &Key, sender: &str, named: &Named) {
        if let Some(known) = self.senders.get_mut(&fingerprint(key, "sender", &sender_name(sender))) {
            add(&mut known.hidden, key, &named.hidden);
            add(&mut known.quoted, key, &named.quoted);
        }
    }

    /// A mail of this sender waits for the person's word: no account becomes the sender's by itself before it.
    pub fn await_word(&mut self, key: &Key, sender: &str) {
        let sender = fingerprint(key, "sender", &sender_name(sender));
        match self.room(&sender) {
            Room::Free => self.senders.entry(sender).or_default().word = Word::Awaited,
            Room::Full => {}
        }
    }

    /// Compares with the contacts of today: who was one and is no more is forgotten. True when something changed.
    pub fn follow_contacts<'a>(
        &mut self,
        key: &Key,
        addresses: impl Iterator<Item = &'a str>,
    ) -> bool {
        let contacts: BTreeSet<String> = addresses
            .map(|address| fingerprint(key, "sender", &sender_name(address)))
            .collect();
        let before = self.senders.len();
        let is_gone = |sender: &String, kept: &Sender| kept.contact && !contacts.contains(sender);
        self.senders.retain(|sender, kept| kept.word == Word::Awaited || !is_gone(sender, &*kept));
        let mut changed = self.senders.len() != before;
        for (sender, kept) in &mut self.senders {
            // whoever deletes a hacked contact has not said that the new account is right
            if is_gone(sender, &*kept) {
                *kept = Sender { word: Word::Awaited, ..Sender::default() };
                changed = true;
            }
            if !kept.contact && contacts.contains(sender) {
                kept.contact = true;
                changed = true;
            }
        }
        changed
    }
}

/// Adds the fingerprints of numbers to a list; of too many, the oldest go. True when something changed.
fn add(list: &mut Vec<String>, key: &Key, numbers: &[String]) -> bool {
    let mut changed = false;
    for number in numbers {
        let print = fingerprint(key, "account", number);
        if !list.contains(&print) {
            if list.len() >= MOST_PER_SENDER {
                list.remove(0);
            }
            list.push(print);
            changed = true;
        }
    }
    changed
}

#[cfg(test)]
#[path = "iban_test.rs"]
mod iban_test;
