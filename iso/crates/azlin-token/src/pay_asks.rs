//! What `azctl pay deliver` and the payments program say to each other.
//!
//! The program is a site whose functions run one call each, and none of them can start another one. So a program of the
//! operator asks for each step, once a minute:
//!
//! ```text
//!  azctl ── Work::Heard ─────► pay.settle    reads what the payment companies sent, asks them back, writes the books
//!        ── Work::Tick ──────► pay.settle    the periodic work
//!        ── Work::Owed ──────► pay.settle    which accounts have to get an entitlement: Vec<Paper>
//!        ── those papers ────► pay.sign      signs them, and nothing else: it has no network
//!        ── entitlement_put ─► the storage
//!        ── Work::Owed { told } ► pay.settle  what the storage said
//! ```
//!
//! Three keys keep the steps apart ([`For`]). `azctl` cannot make a paper: it brings one, and `pay.sign` signs it only with
//! the seal of `pay.settle`. `pay.settle` reads what strangers sent, and cannot sign.
//!
//! Whoever has just paid does not wait for the timer. His app gets the paper with the answer of `pay.redeem`, has it signed by
//! `pay.sign`, and brings it to the storage itself. The timer brings the papers that nobody brought.

use azlin_proto::units::{Secs, UnixSecs, WorkerClock};
use azlin_proto::{b64, b64_decode};
use azul_crypto::{ct::ct_eq, kdf, Secret};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::paid::Delivered;

/// How old an ask may be, and how far in the future: the clocks of two servers.
pub const WINDOW: Secs = Secs::new(5 * 60);

/// The most papers of one answer. A signed one has about 7 KB, and the answer of a function 64 KB.
pub const MOST_PAPERS: u32 = 8;

/// What a key is for. The word is under the seal, so a text sealed for one of them is none for another, also when somebody
/// gives two of them the same key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum For {
    /// An [`Ask`] of the operator.
    Settle,
    /// A [`Paper`] of `pay.settle`.
    Owed,
    /// An [`Invitation`] of the operator.
    Invite,
}

impl For {
    const fn word(self) -> &'static str {
        match self {
            For::Settle => "settle",
            For::Owed => "owed",
            For::Invite => "invite",
        }
    }
}

/// A key that two programs of one operator share: 32 random bytes, as base64 in a secret of each.
pub struct SharedKey {
    key: Secret<32>,
    whom: For,
}

/// The text is no key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("this is no key: it has to be 32 random bytes in base64 (`openssl rand -base64 32`)")]
pub struct NoKey;

impl SharedKey {
    /// # Errors
    ///
    /// The text is not the base64 of 32 bytes.
    pub fn parse(text: &str, whom: For) -> Result<SharedKey, NoKey> {
        let bytes = Zeroizing::new(b64_decode(text.trim()).ok_or(NoKey)?);
        let key = Secret::from_slice(&bytes).ok_or(NoKey)?;
        Ok(SharedKey { key, whom })
    }

    fn mac(&self, text: &str) -> Option<[u8; 64]> {
        let under = format!("azlin-pay {} v1\n{text}", self.whom.word());
        // It takes every key, so this never happens; and a caller without a seal has none that fits.
        kdf::mac(self.key.expose(), under.as_bytes()).ok()
    }

    /// The seal over `text`, as base64.
    #[must_use]
    pub fn seal(&self, text: &str) -> String {
        self.mac(text).map(|mac| b64(&mac)).unwrap_or_default()
    }

    /// Whether `seal` is the one over `text`.
    #[must_use]
    pub fn fits(&self, text: &str, seal: &str) -> bool {
        match (self.mac(text), b64_decode(seal)) {
            (Some(mac), Some(shown)) => ct_eq(&mac, &shown),
            (None, _) | (_, None) => false,
        }
    }
}

/// What the operator asks `pay.settle` for. Its text is sealed ([`For::Settle`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ask {
    /// When it was asked.
    pub at: UnixSecs<WorkerClock>,
    #[serde(flatten)]
    pub work: Work,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Work {
    /// Read what the payment companies sent.
    Heard,
    /// The periodic work.
    Tick,
    /// Note what the storage said, and tell what it has to get next.
    Owed {
        told: Vec<Told>,
        /// Behind this account ([`Did::Owed`]). `None`: from the first one on.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
    },
    /// Somebody stole the payments key, and a new one signs now. The thief may have signed for any account, so every account
    /// gets its entitlement once more, with a higher number. They are owed then, as after a payment.
    Again {
        /// Behind this account ([`Did::Again`]). `None`: from the first one on.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<String>,
    },
}

/// What the storage said to the entitlement of an account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Told {
    /// 32 hex digits.
    pub account: String,
    #[serde(flatten)]
    pub said: Delivered,
}

/// An entitlement before it is signed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Paper {
    /// Whose it is, for the one who brings it. What counts stands in `claims`.
    pub account: String,
    pub version: u64,
    /// Its canonical bytes, as base64.
    pub claims: String,
    /// Over `claims` ([`For::Owed`]).
    pub seal: String,
}

/// What `pay.settle` did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "did", rename_all = "snake_case")]
pub enum Did {
    Heard {
        /// These are in the books now.
        booked: u32,
        /// These were from nobody we know, and are gone.
        junk: u32,
        /// These stay for the next time: a payment company or a database did not answer.
        wait: u32,
        /// There are more.
        more: bool,
    },
    Tick {
        /// So many problems were written for the watcher.
        problems: u32,
    },
    /// Another one is at the periodic work, or that could not be read.
    LeftOut,
    Owed {
        papers: Vec<Paper>,
        /// What of `told` could not be noted. The storage says it again next time.
        not_noted: u32,
        /// There are more behind this account.
        next: Option<String>,
    },
    Again {
        /// So many accounts get a new one.
        accounts: u32,
        /// There are more behind this account.
        next: Option<String>,
    },
}

/// What `pay.sign` is asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "sign", rename_all = "snake_case")]
pub enum ToSign {
    /// What accounts have paid for.
    Owed { papers: Vec<Paper> },
    /// The entitlement for whoever shows a secret first. The operator's to make.
    Invitation(Invitation),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invitation {
    /// When it was asked.
    pub at: UnixSecs<WorkerClock>,
    /// Its canonical bytes, as base64.
    pub claims: String,
    /// Over [`Invitation::text`] ([`For::Invite`]).
    pub seal: String,
}

impl Invitation {
    /// What is sealed.
    #[must_use]
    pub fn text(at: UnixSecs<WorkerClock>, claims: &str) -> String {
        format!("{} {claims}", at.get())
    }

    #[must_use]
    pub fn new(at: UnixSecs<WorkerClock>, claims: &[u8], key: &SharedKey) -> Invitation {
        let claims = b64(claims);
        let seal = key.seal(&Invitation::text(at, &claims));
        Invitation { at, claims, seal }
    }
}

/// The signed entitlements, as base64, in the order of the ask.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signed {
    pub papers: Vec<String>,
}

/// Whether something that was asked at `at` is asked now.
#[must_use]
pub fn is_now(at: UnixSecs<WorkerClock>, now: UnixSecs<WorkerClock>) -> bool {
    now.get().abs_diff(at.get()) <= WINDOW.get()
}

#[cfg(test)]
#[path = "pay_asks_test.rs"]
mod tests;
