//! Bank accounts in mails: an account number that a sender never used before is the last sign when their mailbox was
//! broken into. What is kept is no number: a keyed fingerprint per sender ([`Memory`]), on this computer only.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// The file of the fingerprints, in an account's folder.
pub const FILE: &str = "bank-accounts.json";
/// The most account numbers that are read of one mail.
const MOST_PER_MAIL: usize = 20;
/// The most senders that are remembered, and the most accounts of one.
const MOST_SENDERS: usize = 5_000;
const MOST_PER_SENDER: usize = 12;
/// A sender with this many accounts writes about other people's: a bank, a market place. A new one says nothing then.
const MANY: usize = 4;
/// How much of a fingerprint is kept, in bytes.
const KEPT: usize = 16;

/// The lengths of the account numbers of the countries whose firms write here (the register of SWIFT, 2026).
static LENGTHS: &[(&str, usize)] = &[
    ("DE", 22),
    ("AT", 20),
    ("CH", 21),
    ("LI", 21),
    ("LU", 20),
    ("FR", 27),
    ("BE", 16),
    ("NL", 18),
    ("DK", 18),
    ("PL", 28),
    ("CZ", 24),
    ("SK", 24),
    ("IT", 27),
    ("ES", 24),
    ("PT", 25),
    ("IE", 22),
    ("GB", 22),
    ("SE", 24),
    ("NO", 15),
    ("FI", 18),
    ("EE", 20),
    ("LV", 21),
    ("LT", 20),
    ("HU", 28),
    ("SI", 19),
    ("HR", 21),
    ("RO", 24),
    ("BG", 22),
    ("GR", 27),
    ("CY", 28),
    ("MT", 31),
    ("TR", 26),
    ("UA", 29),
    ("RS", 22),
    ("MC", 27),
    ("SM", 27),
    ("GI", 23),
];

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

/// The IBANs in a text, each once, without spaces and in capitals. Only right ones: length and checksum.
#[must_use]
pub fn find(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let letters: Vec<char> = text
        .chars()
        .filter(|c| !azlin_lookalike::is_invisible(*c))
        .map(|c| c.to_ascii_uppercase())
        .collect();
    for at in 0..letters.len() {
        if out.len() >= MOST_PER_MAIL {
            break;
        }
        // it begins a word: two letters of a country and two digits
        let begins = at == 0 || !letters[at - 1].is_alphanumeric();
        let Some(&[a, b, c, d]) = letters[at..].first_chunk::<4>() else {
            break;
        };
        if !(begins
            && a.is_ascii_alphabetic()
            && b.is_ascii_alphabetic()
            && c.is_ascii_digit()
            && d.is_ascii_digit())
        {
            continue;
        }
        let country: String = [a, b].iter().collect();
        let Some((_, length)) = LENGTHS.iter().find(|(name, _)| *name == country) else {
            continue;
        };
        let mut number = String::with_capacity(*length);
        for c in &letters[at..] {
            if number.len() == *length {
                break;
            }
            match c {
                c if c.is_ascii_alphanumeric() => number.push(*c),
                // a mail program breaks the line wherever it likes
                ' ' | '\u{a0}' | '\u{202f}' | '-' | '.' | '\n' | '\r' | '\t' => {}
                _ => break,
            }
        }
        if number.len() == *length && is_right(&number) && !out.contains(&number) {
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
    #[serde(default)]
    senders: BTreeMap<String, Kept>,
}

/// What is kept of one sender.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Kept {
    /// The fingerprints of the accounts.
    accounts: Vec<String>,
    /// The sender was among the contacts: when it is no more, this goes too.
    #[serde(default)]
    contact: bool,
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

/// What a mail's account numbers say about its sender.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accounts {
    /// There is none in it, or this sender never sent one before, or it is one they used.
    Nothing,
    /// The sender used another one before, and this one is new.
    New,
}

impl Memory {
    /// What the file holds.
    ///
    /// # Errors
    ///
    /// It is no such file.
    pub fn from_json(bytes: &[u8]) -> Result<Memory, String> {
        // serde takes a list for a struct with defaults
        if bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
            return Err("not a list of fingerprints".to_string());
        }
        serde_json::from_slice(bytes).map_err(|e| e.to_string())
    }

    /// The contents of the file.
    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.senders.is_empty()
    }

    /// Compares the account numbers of a mail with those its sender used. `says_new`: its text speaks of a new account, so a
    /// new number counts beside a known one too ("our old account DE.. is closed, please pay to GB..").
    #[must_use]
    pub fn look(&self, key: &Key, sender: &str, numbers: &[String], says_new: bool) -> Accounts {
        let Some(known) = self
            .senders
            .get(&fingerprint(key, "sender", &sender_name(sender)))
        else {
            return Accounts::Nothing;
        };
        let known = &known.accounts;
        if known.is_empty() || known.len() >= MANY {
            return Accounts::Nothing;
        }
        let new = numbers
            .iter()
            .filter(|number| !known.contains(&fingerprint(key, "account", number)))
            .count();
        // a known one beside a new one is an honest footer with two banks, unless the text says otherwise
        if new > 0 && (new == numbers.len() || says_new) {
            Accounts::New
        } else {
            Accounts::Nothing
        }
    }

    /// Keeps the account numbers of a mail for its sender. True when something changed.
    pub fn keep(&mut self, key: &Key, sender: &str, numbers: &[String]) -> bool {
        let sender = fingerprint(key, "sender", &sender_name(sender));
        if numbers.is_empty()
            || (self.senders.len() >= MOST_SENDERS && !self.senders.contains_key(&sender))
        {
            return false;
        }
        let known = &mut self.senders.entry(sender).or_default().accounts;
        let mut changed = false;
        for number in numbers {
            let print = fingerprint(key, "account", number);
            if known.len() < MOST_PER_SENDER && !known.contains(&print) {
                known.push(print);
                changed = true;
            }
        }
        changed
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
        self.senders
            .retain(|sender, kept| !kept.contact || contacts.contains(sender));
        let mut changed = self.senders.len() != before;
        for (sender, kept) in &mut self.senders {
            if !kept.contact && contacts.contains(sender) {
                kept.contact = true;
                changed = true;
            }
        }
        changed
    }
}

#[cfg(test)]
#[path = "iban_test.rs"]
mod iban_test;
