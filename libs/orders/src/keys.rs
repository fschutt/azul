//! Whose orders a machine takes: a short list of keys, each with a name and a role.
//!
//! ```text
//! Owner  "Anna, laptop"
//! Owner  "Anna, desktop"      a second computer of the same person has a key and a line of its own
//! Admin  "Clara, laptop"
//! ```
//!
//! What an admin may not order is said by each list of orders ([`crate::OrderSet::least`]). The list changes as a whole
//! ([`crate::frame::Order::SetKeys`]): what is not in the new one is gone, so a key that nobody knows cannot be overlooked and stay.
//!
//! The roles hold only where the SSH key of a person may start just this program. As long as an SSH key opens a shell of root, its holder is root: they
//! can write this list themselves, whatever role it gives them.

use azul_crypto::{
    ids::SuiteId,
    limits::Limits,
    policy::Policy,
    rng::Rng,
    sig::{self, SigSet, SigningKeys, Verdict, VerifyKeys},
};
use serde::{Deserialize, Serialize};

use crate::{frame::No, Digest, HexBytes, ServerId, Shown};

/// The most computers that one machine listens to. An answer with the whole list stays below 100 KiB with it.
pub const KEYS_MOST: usize = 16;
const PROOF: &str = "azlin-orders-key/1";

/// What a key may order. An owner may do everything that an admin may.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Role {
    /// Runs the machine. Cannot say who else does, and cannot put a program of their choice there.
    Admin,
    Owner,
}

impl Role {
    /// As it stands in signed bytes.
    fn byte(self) -> u8 {
        match self {
            Role::Admin => 1,
            Role::Owner => 2,
        }
    }
}

/// The public key of one computer: the number of the kind of key in `azlin-crypto`, for example 3 for Ed25519 together with ML-DSA-87, and its bytes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublicKey {
    pub suite: u16,
    pub key: HexBytes,
}

/// Why these bytes are no key that can give orders.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NoKey {
    /// A kind of key that is too weak today, or that this program does not know.
    Kind,
    /// Another length than a key of this kind has.
    Length,
}

impl PublicKey {
    #[must_use]
    pub fn of(keys: &VerifyKeys) -> PublicKey {
        PublicKey { suite: keys.suite.0, key: HexBytes(keys.to_bytes()) }
    }

    /// # Errors
    ///
    /// [`NoKey`].
    pub fn read(&self) -> Result<VerifyKeys, NoKey> {
        let suite = SuiteId(self.suite);
        if !Policy::strongest().accept.contains(&suite) {
            return Err(NoKey::Kind);
        }
        VerifyKeys::from_bytes(suite, &self.key.0).map_err(|_| NoKey::Length)
    }

    /// The short form, for a record and for a person who compares two of them.
    #[must_use]
    pub fn print(&self) -> Digest {
        Digest::of(&[&self.suite.to_be_bytes()[..], &self.key.0].concat())
    }
}

/// One computer that may give orders.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// For people, for example `Anna, laptop`. The machine decides by the key alone.
    pub name: Shown,
    pub role: Role,
    pub key: PublicKey,
}

/// Which computer gave an order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signer {
    pub name: Shown,
    /// [`PublicKey::print`].
    pub key: Digest,
}

impl Entry {
    #[must_use]
    pub fn signer(&self) -> Signer {
        Signer { name: self.name.clone(), key: self.key.print() }
    }
}

/// The list. One that breaks a rule of [`NoKeys`] cannot be made, and none can be read from a file or an answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<Entry>", into = "Vec<Entry>")]
pub struct Keys(Vec<Entry>);

/// Why this is no list of keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NoKeys {
    /// More than [`KEYS_MOST`].
    TooMany,
    /// Nobody could change the list any more.
    NoOwner,
    /// One key stands there twice, perhaps with two roles.
    Twice,
    Key(NoKey),
}

impl std::fmt::Display for NoKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            NoKeys::TooMany => "more keys than a machine takes",
            NoKeys::NoOwner => "no key of an owner",
            NoKeys::Twice => "one key twice",
            NoKeys::Key(NoKey::Kind) => "a key of a kind that is not taken",
            NoKeys::Key(NoKey::Length) => "a key with a wrong length",
        })
    }
}

impl std::error::Error for NoKeys {}

impl TryFrom<Vec<Entry>> for Keys {
    type Error = NoKeys;

    fn try_from(entries: Vec<Entry>) -> Result<Keys, NoKeys> {
        if entries.len() > KEYS_MOST {
            return Err(NoKeys::TooMany);
        }
        for (at, entry) in entries.iter().enumerate() {
            entry.key.read().map_err(NoKeys::Key)?;
            if entries[..at].iter().any(|before| before.key == entry.key) {
                return Err(NoKeys::Twice);
            }
        }
        if entries.iter().any(|entry| entry.role == Role::Owner) { Ok(Keys(entries)) } else { Err(NoKeys::NoOwner) }
    }
}

impl From<Keys> for Vec<Entry> {
    fn from(keys: Keys) -> Vec<Entry> {
        keys.0
    }
}

impl Keys {
    /// The list of a new machine: the computer that set it up, as its owner.
    ///
    /// # Errors
    ///
    /// [`NoKey`].
    pub fn first(name: Shown, key: PublicKey) -> Result<Keys, NoKey> {
        key.read()?;
        Ok(Keys(vec![Entry { name, role: Role::Owner, key }]))
    }

    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.0
    }

    /// The line of this key, when it has one.
    #[must_use]
    pub fn entry(&self, key: &PublicKey) -> Option<&Entry> {
        self.0.iter().find(|entry| entry.key == *key)
    }

    /// The digest of the whole list, for [`crate::frame::Order::SetKeys`]. Both sides reckon it from the list that they have. In front of each name and
    /// each key stands its length, so no letter can move from one line into the next.
    #[must_use]
    pub fn digest(&self) -> Digest {
        let mut bytes = b"azlin-orders-keys/1".to_vec();
        for Entry { name, role, key } in &self.0 {
            let name = name.as_str().as_bytes();
            bytes.push(role.byte());
            bytes.extend_from_slice(&(name.len() as u64).to_be_bytes());
            bytes.extend_from_slice(name);
            bytes.extend_from_slice(&key.suite.to_be_bytes());
            bytes.extend_from_slice(&(key.key.0.len() as u64).to_be_bytes());
            bytes.extend_from_slice(&key.key.0);
        }
        Digest::of(&bytes)
    }

    /// The list after an order of an owner. Each key that is new in it brings its proof. One that was there already needs none, also with another role:
    /// the machine has seen that its private half exists.
    pub(crate) fn changed(&self, server: ServerId, lines: &[Line]) -> Result<Keys, No> {
        let entries = lines.iter().map(|line| line.entry.clone()).collect::<Vec<Entry>>();
        let new = Keys::try_from(entries).map_err(No::Keys)?;
        for Line { entry, proof } in lines {
            match proof {
                Proof::WasThere if self.entry(&entry.key).is_some() => {}
                Proof::WasThere => return Err(No::NoProof),
                Proof::Signed(proof) => check_proof(server, entry.role, &entry.key, proof).map_err(|NoProof| No::NoProof)?,
            }
        }
        Ok(new)
    }
}



/// A line of a new list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Line {
    pub entry: Entry,
    pub proof: Proof,
}

/// How the machine knows that a key of a new list is a key that works.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Proof {
    /// It is in the list already.
    WasThere,
    /// The key signed that it wants this role on this machine ([`prove`]).
    Signed(HexBytes),
}

fn proof_text(server: ServerId, role: Role, key: &PublicKey) -> Vec<u8> {
    [&server.0[..], &[role.byte()], &key.suite.to_be_bytes(), &key.key.0].concat()
}

/// A computer shows that it has the private half of its key, for one machine and one role. A key with a typing error in it, or one whose private half is
/// lost, would otherwise stand in the list as an owner who can never sign. `None` when the key cannot sign.
#[must_use]
pub fn prove(server: ServerId, role: Role, keys: &SigningKeys, rng: &mut dyn Rng) -> Option<HexBytes> {
    let text = proof_text(server, role, &PublicKey::of(&keys.verify_keys()));
    let set = sig::sign(&Policy::strongest(), keys, PROOF, &text, rng).ok()?;
    Some(HexBytes(set.to_bytes()))
}

/// The bytes are no proof for this key, this machine and this role.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoProof;

/// The app does this too before an owner signs the new list, so a person hears at once that the proof is one for something else.
///
/// # Errors
///
/// [`NoProof`].
pub fn check_proof(server: ServerId, role: Role, key: &PublicKey, proof: &HexBytes) -> Result<(), NoProof> {
    let keys = key.read().map_err(|_| NoProof)?;
    let set = SigSet::from_bytes(&proof.0, &Limits::default()).map_err(|_| NoProof)?;
    if set.suite != keys.suite {
        return Err(NoProof);
    }
    match sig::verify(&Policy::strongest(), &keys, PROOF, &proof_text(server, role, key), &set) {
        Verdict::Verified(_) => Ok(()),
        Verdict::Unverified(_) => Err(NoProof),
    }
}

#[cfg(test)]
#[path = "keys_test.rs"]
mod keys_test;
