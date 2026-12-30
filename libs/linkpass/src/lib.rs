//! Azlin linkpass: the password of a link.
//!
//! The password is stretched with Argon2id ([`azul_crypto::pwhash`]) and mixed with the 256-bit key
//! of the link's URL. Two keys come out of that: a proof, which the server checks, and a key that
//! is one part of what opens the content (`azlin_linkkit::open_key`).
//!
//! | who | what they have | what they can do |
//! |---|---|---|
//! | the server | the salt, the cost, a hash of the proof | check a proof. No guessing: the URL key is in the proof and the server never sees it |
//! | somebody with the URL | the URL key | guess, one request for each guess: the server counts ([`guesses`]) |
//! | somebody with the URL and the server's record | both | guess offline, at the cost of Argon2id for each guess |
//!
//! The password is never sent. The proof is sent, inside the encrypted connection; it is good for
//! this link only.
//!
//! An OPAQUE login (RFC 9807) would hide the salt until the first message and nothing else of the
//! table, and it needs one more protocol crate that is not post-quantum. Here every step is a hash.

#![forbid(unsafe_code)]

pub mod guesses;

use azul_crypto::{
    ct::ct_eq,
    kdf::{kdf, Context},
    pwhash::{password_hash, KdfCost},
    CryptoError, Policy, Rng,
};
use zeroize::Zeroizing;

pub use azul_crypto::pwhash::{COST_DESKTOP, COST_PHONE};

const PROOF: Context = Context("azlin-linkpass proof v1");
const OPEN: Context = Context("azlin-linkpass open key v1");
const STORED: Context = Context("azlin-linkpass stored proof v1");
const NOBODY: Context = Context("azlin-linkpass link that is not there v1");

/// The shortest password of a link, in characters.
pub const PASSWORD_MIN: usize = 4;
/// The longest password, in bytes.
pub const PASSWORD_MAX: usize = 1024;
/// The bytes of a challenge.
pub const CHALLENGE_LEN: usize = 1 + 16 + 12;
/// The bytes of a record.
pub const RECORD_LEN: usize = CHALLENGE_LEN + 32;
/// The cost of the password of every link. It is worked out in a browser too, also on a phone, where a tab
/// does not get the 512 MiB of [`COST_PHONE`]. Whoever guesses needs the whole link first, because the
/// password is mixed with its key, and the servers count his tries. All links have the same cost: a link
/// that is not there has it too ([`Record::of_nobody`]), and nobody sees the difference.
pub const COST_LINK: KdfCost = KdfCost {
    memory_kib: 128 * 1024,
    passes: 3,
    lanes: 4,
};
/// The wrong passwords a link takes in an hour.
pub const GUESSES_PER_HOUR: u32 = 5;
const HOUR: u64 = 3600;

/// Why a password step failed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PassError {
    /// The password is too short or too long.
    #[error("a password has at least {PASSWORD_MIN} characters and at most {PASSWORD_MAX} bytes")]
    Length,
    /// The record is damaged or of a newer version.
    #[error("the password record of this link cannot be read")]
    Record,
    /// What azlin-crypto says (a device without the memory for the password, among others).
    #[error("the password could not be checked: {0}")]
    Crypto(String),
}

impl From<CryptoError> for PassError {
    fn from(e: CryptoError) -> PassError {
        PassError::Crypto(e.to_string())
    }
}

/// What the server tells whoever wants to open the link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Challenge {
    /// The salt of the password.
    pub salt: [u8; 16],
    /// The cost of the password hash.
    pub cost: KdfCost,
}

impl Challenge {
    /// The bytes that travel to whoever wants to open the link: a version, the salt, and the cost (memory in
    /// KiB, passes, lanes; big-endian).
    #[must_use]
    pub fn to_bytes(&self) -> [u8; CHALLENGE_LEN] {
        let mut out = [0; CHALLENGE_LEN];
        let numbers = [self.cost.memory_kib, self.cost.passes, self.cost.lanes];
        let bytes = [1]
            .into_iter()
            .chain(self.salt)
            .chain(numbers.into_iter().flat_map(u32::to_be_bytes));
        for (to, from) in out.iter_mut().zip(bytes) {
            *to = from;
        }
        out
    }

    /// Reads [`Challenge::to_bytes`] back. A cost that no device can pay is refused by [`answer`].
    ///
    /// # Errors
    ///
    /// [`PassError::Record`]: another version, or a byte too few or too many.
    pub fn from_bytes(bytes: &[u8]) -> Result<Challenge, PassError> {
        fn take<const N: usize>(rest: &mut &[u8]) -> Result<[u8; N], PassError> {
            let (head, tail) = rest.split_first_chunk::<N>().ok_or(PassError::Record)?;
            *rest = tail;
            Ok(*head)
        }
        let mut rest = bytes;
        let version = take::<1>(&mut rest)?;
        let salt = take(&mut rest)?;
        let cost = KdfCost {
            memory_kib: u32::from_be_bytes(take(&mut rest)?),
            passes: u32::from_be_bytes(take(&mut rest)?),
            lanes: u32::from_be_bytes(take(&mut rest)?),
        };
        if version != [1] || !rest.is_empty() {
            return Err(PassError::Record);
        }
        Ok(Challenge { salt, cost })
    }
}

/// What the server keeps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    challenge: Challenge,
    stored: [u8; 32],
}

/// What the password gives on the device.
pub struct Answer {
    /// Goes to the server.
    pub proof: Zeroizing<[u8; 32]>,
    /// Stays here: one part of the key that opens the link.
    pub open_key: Zeroizing<[u8; 32]>,
}

fn stored_of(proof: &[u8; 32]) -> Result<[u8; 32], CryptoError> {
    let mut out = [0u8; 32];
    kdf(&STORED, &[proof], &mut out)?;
    Ok(out)
}

/// Sets the password of a link whose URL has the key `url_key`.
///
/// # Errors
///
/// [`PassError::Length`], and what azlin-crypto says.
pub fn register(
    policy: &Policy,
    password: &str,
    url_key: &[u8; 32],
    cost: KdfCost,
    rng: &mut dyn Rng,
) -> Result<(Record, Answer), PassError> {
    if password.chars().count() < PASSWORD_MIN {
        return Err(PassError::Length);
    }
    let mut salt = [0u8; 16];
    rng.fill(&mut salt).map_err(CryptoError::from)?;
    let challenge = Challenge { salt, cost };
    let answer = answer(policy, password, url_key, &challenge)?;
    let stored = stored_of(&answer.proof)?;
    Ok((Record { challenge, stored }, answer))
}

/// What `password` gives for a link. A wrong password gives an answer too; the server refuses it.
///
/// # Errors
///
/// [`PassError::Length`], and a cost over the caps.
pub fn answer(
    policy: &Policy,
    password: &str,
    url_key: &[u8; 32],
    challenge: &Challenge,
) -> Result<Answer, PassError> {
    if password.len() > PASSWORD_MAX {
        return Err(PassError::Length);
    }
    let stretched = password_hash(
        policy,
        password.as_bytes(),
        &challenge.salt,
        &challenge.cost,
    )?;
    let mut proof = Zeroizing::new([0u8; 32]);
    let mut open_key = Zeroizing::new([0u8; 32]);
    kdf(&PROOF, &[stretched.expose(), url_key], proof.as_mut_slice())?;
    kdf(
        &OPEN,
        &[stretched.expose(), url_key],
        open_key.as_mut_slice(),
    )?;
    Ok(Answer { proof, open_key })
}

impl Record {
    /// What the server tells whoever wants to open the link.
    #[must_use]
    pub fn challenge(&self) -> Challenge {
        self.challenge
    }

    /// The record of a link that is not there, for the address `asked`. It looks like any other one, stays
    /// the same each time that somebody asks, and no password opens it. So whoever guesses at an address
    /// hears "wrong password" and does not learn that there is no link.
    ///
    /// `key` belongs to the servers and is never told: with it everybody could make the same record and
    /// see that it is none. All servers of a cluster need the same one, or the salt would change from one
    /// question to the next.
    ///
    /// # Errors
    ///
    /// What azlin-crypto says.
    pub fn of_nobody(key: &[u8; 32], asked: &[u8]) -> Result<Record, PassError> {
        let mut drawn = Zeroizing::new([0u8; 48]);
        kdf(&NOBODY, &[key, asked], drawn.as_mut_slice())?;
        let (mut salt, mut stored) = ([0u8; 16], [0u8; 32]);
        let (front, back) = drawn.split_at(16);
        salt.copy_from_slice(front);
        stored.copy_from_slice(back);
        let cost = COST_LINK;
        Ok(Record {
            challenge: Challenge { salt, cost },
            stored,
        })
    }

    /// Whether `proof` is the one of the right password and the right URL.
    #[must_use]
    pub fn verify(&self, proof: &[u8; 32]) -> bool {
        stored_of(proof).is_ok_and(|stored| ct_eq(&stored, &self.stored))
    }

    /// The bytes a server keeps: the ones of the challenge, and the hash of the proof.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(RECORD_LEN);
        out.extend_from_slice(&self.challenge.to_bytes());
        out.extend_from_slice(&self.stored);
        out
    }

    /// Reads [`Record::to_bytes`] back.
    ///
    /// # Errors
    ///
    /// [`PassError::Record`].
    pub fn from_bytes(bytes: &[u8]) -> Result<Record, PassError> {
        let (challenge, stored) = bytes
            .split_at_checked(CHALLENGE_LEN)
            .ok_or(PassError::Record)?;
        Ok(Record {
            challenge: Challenge::from_bytes(challenge)?,
            stored: stored.try_into().map_err(|_| PassError::Record)?,
        })
    }
}

/// How many wrong passwords a link had, for a program that keeps its links in a folder and sees one
/// visitor at a time. Five an hour, then the link takes none until the hour is over. A server counts
/// with [`guesses::Guesses`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GuessLedger {
    /// When the hour began, in seconds since 1970.
    pub from: u64,
    /// The wrong passwords since.
    pub wrong: u32,
}

impl GuessLedger {
    /// Whether a password is looked at now; else how many seconds to wait.
    ///
    /// # Errors
    ///
    /// The seconds until the next try.
    pub fn admit(&mut self, now: u64) -> Result<(), u64> {
        if now >= self.from.saturating_add(HOUR) || now < self.from {
            *self = GuessLedger {
                from: now,
                wrong: 0,
            };
        }
        if self.wrong >= GUESSES_PER_HOUR {
            return Err((self.from + HOUR).saturating_sub(now).max(1));
        }
        Ok(())
    }

    /// Counts a password that was looked at. A right one does not wipe the wrong ones before it, so
    /// that a visitor who knows the password does not make guesses free for another one.
    pub fn count(&mut self, right: bool) {
        if !right {
            self.wrong = self.wrong.saturating_add(1);
        }
    }
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod lib_test;
