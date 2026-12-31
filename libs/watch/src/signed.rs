//! The texts that are signed. A text goes with its signature as it was signed, byte for byte, and with the keys of the signer: they count when their
//! digest is the id that the list of the network names (a server), or when they are the ones of the owner.

use std::fmt;

use azlin_mesh::{Id, SUITE};
use azul_crypto::{
    policy::Policy,
    rng::OsRng,
    sig::{self, sigset_len, SigSet, SigningKeys, VerifyKeys},
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::{
    alert::Alert,
    hex,
    item::{Item, Items},
    unhex,
};

/// The most bytes of a signed text.
pub const MOST_BODY: usize = 900 << 10;
/// How long the owner may announce a change ahead.
pub const MOST_AHEAD_MS: u64 = 3_600_000;

/// The kind of a text. Each kind has its own signature domain, so a signed heartbeat cannot be passed off as an alert.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Text {
    Baseline,
    Expected,
    Over,
    Beat,
    Alert,
    Ask,
}

impl Text {
    const fn domain(self) -> &'static str {
        match self {
            Text::Baseline => "azlin-watch-baseline-1",
            Text::Expected => "azlin-watch-expected-1",
            Text::Over => "azlin-watch-over-1",
            Text::Beat => "azlin-watch-beat-1",
            Text::Alert => "azlin-watch-alert-1",
            Text::Ask => "azlin-watch-ask-1",
        }
    }
}

/// What can be signed.
pub trait Body: Serialize + DeserializeOwned {
    const TEXT: Text;
}

/// How a server is meant to be. The owner signs it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Baseline {
    pub server: String,
    pub network: String,
    /// It only rises.
    pub serial: u64,
    pub at_ms: u64,
    pub items: Items,
}

/// What an announced item becomes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum Comes {
    /// The file with this digest.
    As { digest: String },
    /// The file that the last signed change of this item replaced. The server kept it, and the owner's computer has no copy: the watch knows its digest.
    Before,
    /// An account for a service, with this home and this shell. The server gives it a number, and any number but that of root is right.
    Account { home: String, shell: String },
}

/// Whether an announced change starts the watch again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Start {
    /// The install or the update does so when it is done, once. That start is a note.
    Again,
    /// It has no reason to. The owner announced a file that a person copies by hand.
    NotAgain,
}

/// A change that the owner announces: what these items become until that time. It is valid for one server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Expected {
    pub server: String,
    pub network: String,
    pub number: u64,
    pub from_ms: u64,
    pub until_ms: u64,
    pub items: Vec<(Item, Comes)>,
    pub start: Start,
}

/// The announcement with this number is over before its time: the install or the update that it was for has ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Over {
    pub server: String,
    pub network: String,
    pub number: u64,
}

/// A sign of life.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Beat {
    pub server: String,
    pub network: String,
    pub boot: u64,
    pub number: u64,
    pub at_ms: u64,
    /// The serial and the digest of the approved state it uses; `None` before the first approval.
    pub baseline: Option<(u64, String)>,
    /// The number of its last alert since `boot`.
    pub alerts: u64,
    pub version: String,
}

/// The owner asks for the current state of a server. The answer lists all accounts and ports, so only the owner receives it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ask {
    pub server: String,
    pub network: String,
    pub at_ms: u64,
}

impl Body for Ask {
    const TEXT: Text = Text::Ask;
}
impl Body for Baseline {
    const TEXT: Text = Text::Baseline;
}
impl Body for Expected {
    const TEXT: Text = Text::Expected;
}
impl Body for Over {
    const TEXT: Text = Text::Over;
}
impl Body for Beat {
    const TEXT: Text = Text::Beat;
}
impl Body for Alert {
    const TEXT: Text = Text::Alert;
}

/// Why a signed text is not taken.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum NotTaken {
    TooLong,
    Malformed,
    /// The signature is not the one of the server or of the owner that it has to be.
    NotSigned,
    /// It could not be signed here.
    NotMade,
    OtherNetwork,
    OtherServer,
    NotAMember,
    /// One that is as new or newer is here.
    Old,
    /// Its time is over, or longer than allowed.
    Time,
    /// It could not be written down.
    Disk,
    #[serde(other)]
    NotKnown,
}

impl fmt::Display for NotTaken {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            NotTaken::TooLong => "the text is too long",
            NotTaken::Malformed => "the text cannot be read",
            NotTaken::NotSigned => "the signature is not the right one",
            NotTaken::NotMade => "the text could not be signed",
            NotTaken::OtherNetwork => "it is of another network",
            NotTaken::OtherServer => "it is for another server",
            NotTaken::NotAMember => "the server is not in the list of the network",
            NotTaken::Old => "a newer one is there",
            NotTaken::Time => "its time is over",
            NotTaken::Disk => "it could not be written to the disk",
            NotTaken::NotKnown => "a reason that this version does not know",
        })
    }
}

/// A text with its signature.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signed {
    body: String,
    sig: String,
    keys: String,
}

impl Signed {
    /// Signs `body`.
    ///
    /// # Errors
    ///
    /// [`NotTaken::TooLong`] or [`NotTaken::NotMade`].
    pub fn sign<T: Body>(body: &T, keys: &SigningKeys) -> Result<Signed, NotTaken> {
        let body = serde_json::to_string(body).map_err(|_| NotTaken::NotMade)?;
        if body.len() > MOST_BODY {
            return Err(NotTaken::TooLong);
        }
        let set = sig::sign(&Policy::strongest(), keys, T::TEXT.domain(), body.as_bytes(), &mut OsRng).map_err(|_| NotTaken::NotMade)?;
        Ok(Signed { body, sig: hex(&set.to_bytes()), keys: hex(&keys.verify_keys().to_bytes()) })
    }

    fn open<T: Body>(&self, keys: &VerifyKeys) -> Result<T, NotTaken> {
        let policy = Policy::strongest();
        let bytes = unhex(&self.sig).ok_or(NotTaken::Malformed)?;
        let set = SigSet::from_bytes(&bytes, &policy.limits).map_err(|_| NotTaken::Malformed)?;
        let is_whole = sigset_len(SUITE).is_ok_and(|length| bytes.len() == length) && set.to_bytes() == bytes;
        if keys.suite != SUITE || set.suite != SUITE || !is_whole || !sig::verify(&policy, keys, T::TEXT.domain(), self.body.as_bytes(), &set).is_verified() {
            return Err(NotTaken::NotSigned);
        }
        serde_json::from_str(&self.body).map_err(|_| NotTaken::Malformed)
    }

    /// The text, when the owner signed it.
    ///
    /// # Errors
    ///
    /// Why not.
    pub fn by_owner<T: Body>(&self, owner: &VerifyKeys) -> Result<T, NotTaken> {
        self.check_length()?;
        self.open(owner)
    }

    /// The text and the server that signed it. Whether it is a member is asked by the caller.
    ///
    /// # Errors
    ///
    /// Why not.
    pub fn by_server<T: Body>(&self) -> Result<(Id, T), NotTaken> {
        self.check_length()?;
        let keys = VerifyKeys::from_bytes(SUITE, &unhex(&self.keys).ok_or(NotTaken::Malformed)?).map_err(|_| NotTaken::Malformed)?;
        Ok((Id::of(&keys), self.open(&keys)?))
    }

    /// The text without a look at its signature: only for one that was checked before it was written down here.
    #[must_use]
    pub fn read<T: Body>(&self) -> Option<T> {
        serde_json::from_str(&self.body).ok()
    }

    fn check_length(&self) -> Result<(), NotTaken> {
        if self.body.len() > MOST_BODY || self.sig.len() > 64 << 10 || self.keys.len() > 64 << 10 {
            return Err(NotTaken::TooLong);
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "signed_test.rs"]
mod tests;
