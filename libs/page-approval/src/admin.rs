//! The admin's side of the signed texts: the card that says "requests go to me", and the decision.
//!
//! Both are signed with the control key, the key the proxies take records from. The card is how a sender learns that key; a sender keeps
//! it with the request, so a decision that another key signed is none.

use azlin_sdt::{json::Json, text::hex};
use azul_crypto::{
    hash::blake3_256,
    sig::{SigningKeys, VerifyKeys},
    Rng,
};

use crate::{
    request::{Id, MAX_NAME, MAX_SKEW_SECONDS},
    signed::{self, object, words, Fields},
    Refused,
};

const CARD: &str = "azlin-page-admin 1";
const DECISION: &str = "azlin-page-decision 1";
/// The most bytes of the reason of a refusal.
pub const MAX_REASON: usize = 500;

/// The fingerprint of a control key: 32 hexadecimal digits.
#[must_use]
pub fn fingerprint(key: &VerifyKeys) -> String {
    hex(&blake3_256(&key.to_bytes())[..16])
}

/// An admin who takes requests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    /// The name to show. A claim: an admin is known by the key.
    pub name: String,
    /// The fingerprint of the control key.
    pub id: String,
    /// When the admin took the requests on, in seconds since 1970. A card that another computer of the same admin wrote has another one.
    pub issued: u64,
}

impl Card {
    /// The signed card of the admin called `name`.
    ///
    /// # Errors
    ///
    /// `malformed` for an empty name, `not-signed` when the key or the random source fails.
    pub fn sign(name: &str, keys: &SigningKeys, now: u64, rng: &mut dyn Rng) -> Result<(Card, String), Refused> {
        let card = Card { name: crate::plain(name, MAX_NAME), id: fingerprint(&keys.verify_keys()), issued: now };
        if card.name.is_empty() {
            return Err(Refused::new("malformed", "an admin has a name"));
        }
        let text = signed::by_admin(CARD, &object(vec![("name", words(&card.name)), ("issued", Json::Int(now))]), keys, now, rng)?;
        Ok((card, text))
    }

    /// Reads a signed card.
    ///
    /// # Errors
    ///
    /// `malformed` for a text that is none, `signature` when the signature does not hold.
    pub fn open(text: &str, now: u64) -> Result<Card, Refused> {
        let (value, key) = signed::open_admin(CARD, text, now)?;
        let fields = Fields::of(&value, &["name", "issued"])?;
        let issued = fields.number("issued")?;
        let name = fields.words("name", MAX_NAME)?;
        if name.is_empty() {
            return Err(Refused::new("malformed", "an admin has a name"));
        }
        Ok(Card { name, id: fingerprint(&key), issued })
    }

    /// The code to compare with the admin.
    #[must_use]
    pub fn code(&self) -> String {
        crate::code_of(self.id.as_bytes())
    }
}

/// What the admin said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The page may go on the servers. `later`: so may later versions that ask for nothing new.
    Approved { later: bool },
    Refused { reason: String },
}

/// The answer to one request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    /// The number of the request.
    pub id: Id,
    /// The build that was read.
    pub build: [u8; 32],
    pub verdict: Verdict,
    /// The name of the admin.
    pub by: String,
    pub at: u64,
}

impl Decision {
    /// The signed text.
    ///
    /// # Errors
    ///
    /// `malformed` for a refusal with no reason, `not-signed` when the key or the random source fails.
    pub fn sign(&self, keys: &SigningKeys, rng: &mut dyn Rng) -> Result<String, Refused> {
        let (approved, later, reason) = match &self.verdict {
            Verdict::Approved { later } => (true, *later, String::new()),
            Verdict::Refused { reason } => (false, false, crate::plain(reason, MAX_REASON)),
        };
        if !approved && reason.is_empty() {
            return Err(Refused::new("reason", "a refusal has a reason"));
        }
        let value = object(vec![
            ("id", words(&hex(&self.id))),
            ("build", words(&hex(&self.build))),
            ("approved", Json::Bool(approved)),
            ("later", Json::Bool(later)),
            ("reason", words(&reason)),
            ("by", words(&crate::plain(&self.by, MAX_NAME))),
            ("at", Json::Int(self.at)),
        ]);
        signed::by_admin(DECISION, &value, keys, self.at, rng)
    }

    /// Reads the decision on the request `id` for `build`, signed by the admin with the fingerprint `admin`.
    ///
    /// # Errors
    ///
    /// `malformed` for a text that is none, `signature` when it is not this admin's, `other-request` when it answers something else.
    pub fn open(text: &str, admin: &str, id: &Id, build: &[u8; 32], now: u64) -> Result<Decision, Refused> {
        let (value, key) = signed::open_admin(DECISION, text, now)?;
        if fingerprint(&key) != admin {
            return Err(Refused::new("signature", "another key signed the decision"));
        }
        let fields = Fields::of(&value, &["id", "build", "approved", "later", "reason", "by", "at"])?;
        let (approved, later, reason) = (fields.flag("approved")?, fields.flag("later")?, fields.words("reason", MAX_REASON)?);
        let verdict = match (approved, later, reason.is_empty()) {
            (true, later, true) => Verdict::Approved { later },
            (false, false, false) => Verdict::Refused { reason },
            _ => return Err(Refused::new("malformed", "a decision approves, or refuses with a reason")),
        };
        let decision = Decision { id: fields.digits("id")?, build: fields.digits("build")?, verdict, by: fields.words("by", MAX_NAME)?, at: fields.number("at")? };
        if decision.id != *id || decision.build != *build {
            return Err(Refused::new("other-request", "the decision is for another request"));
        }
        if decision.at > now.saturating_add(MAX_SKEW_SECONDS) {
            return Err(Refused::new("malformed", "the decision is dated ahead of this clock"));
        }
        Ok(decision)
    }
}

#[cfg(test)]
#[path = "admin_test.rs"]
mod tests;
