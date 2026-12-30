//! Opening all keys of one person or one space that somebody reaches: what is sealed to a key of his own, and,
//! from the newest key down, what a later key opens.
//!
//! **The signature is not asked here.** The signed log or list names each key with an id that fits one key only.
//! So the right key is right whoever has wrapped it, also when his device came later or was taken out since. With
//! a wrong key inside, the signature says whose device made it. The server checked it.
//!
//! **A link is opened although the older key is there already.** *Example.* A thief has the phone that made key 2,
//! and what he sealed to it as "key 1" is rubbish. The laptop still has key 1. It sees that now, says so and seals
//! key 1 to the newest key. A year later, when the laptop is gone, it would be too late.

use std::collections::BTreeMap;

use azul_crypto::kem::KemSecret;
use azul_crypto::policy::Policy;

use super::ctx::{KeyWrap, WrapName};
use super::StrongError;
use crate::ids::{DeviceId, Epoch, KeyId};

/// A key of a person or a space, as the signed log or list names it.
pub(super) trait Named {
    /// The key itself.
    type Key;

    /// Its number.
    fn epoch(&self) -> Epoch;

    /// Opens an envelope with this key inside, and takes no other key.
    fn open(&self, policy: &Policy, wrap: &KeyWrap, me: &KemSecret) -> Result<Self::Key, StrongError>;

    /// The secret that opens what is sealed to this key as a link.
    fn opens_links(key: &Self::Key) -> Result<KemSecret, StrongError>;
}

/// A wrap that is for a key of this device and does not open.
///
/// Caller: [`Opened`]; the window that says so.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WrapFailed {
    /// Its name.
    pub name: WrapName,
    /// The device that made it, as the envelope says.
    pub made_by: DeviceId,
    /// Why it does not open. `Key(BundleMismatch)`: another key is inside than the one that is named.
    pub why: StrongError,
}

/// The keys that somebody has opened, by their numbers.
///
/// Caller: [`open_person_keys`](super::person::open_person_keys), [`open_space_keys`](super::space::open_space_keys).
#[derive(Debug)]
pub struct Opened<K> {
    /// The keys. Each is the one that is named.
    pub keys: BTreeMap<Epoch, K>,
    /// The wraps that did not open. One of them does not stop the others.
    pub failed: Vec<WrapFailed>,
}

impl<K> Opened<K> {
    fn take(&mut self, wrap: &KeyWrap, outcome: Result<K, StrongError>) {
        match outcome {
            Ok(key) => {
                self.keys.entry(wrap.name.epoch()).or_insert(key);
            }
            Err(why) => self.failed.push(WrapFailed { name: wrap.name, made_by: *wrap.envelope.signer(), why }),
        }
    }
}

/// Opens everything that the keys in `mine` reach. A wrap of a key that is not among `named` is left aside.
pub(super) fn open_all<N: Named>(policy: &Policy, named: &[N], stored: &[KeyWrap], mine: &[&KemSecret]) -> Result<Opened<N::Key>, StrongError> {
    let named: BTreeMap<Epoch, &N> = named.iter().map(|key| (key.epoch(), key)).collect();
    let mut opened = Opened { keys: BTreeMap::new(), failed: Vec::new() };
    for me in mine {
        let id = KeyId::of_kem(&me.public()?);
        for wrap in stored {
            match (wrap.name, named.get(&wrap.name.epoch())) {
                (WrapName::Key { epoch, to }, Some(key)) if to == id && !opened.keys.contains_key(&epoch) => {
                    opened.take(wrap, key.open(policy, wrap, me));
                }
                (WrapName::Key { .. } | WrapName::Older { .. }, _) => {}
            }
        }
    }
    let mut next = opened.keys.keys().next_back().copied();
    while let Some(newer) = next {
        let Some(key) = opened.keys.get(&newer) else { break };
        let secret = N::opens_links(key)?;
        let id = KeyId::of_kem(&secret.public()?);
        for wrap in stored {
            match (wrap.name, named.get(&wrap.name.epoch())) {
                (WrapName::Older { epoch, to }, Some(older)) if to == id && epoch < newer => {
                    opened.take(wrap, older.open(policy, wrap, &secret));
                }
                (WrapName::Key { .. } | WrapName::Older { .. }, _) => {}
            }
        }
        next = opened.keys.range(..newer).next_back().map(|(epoch, _)| *epoch);
    }
    Ok(opened)
}
