//! What the folders of the logs and the documents of a space are named by.
//!
//! The drive must not learn that a space has a document "plan". So "plan" lies in `d/3f…/`, a keyed hash of its name. The key of this hash is the name
//! key. It is derived from the first key of the space with a label of its own, and opens no file and no line.
//!
//! The space gets a new key when somebody goes, and "plan" stays in its folder. So the name key stays the same, and the entry of a key change carries it,
//! sealed under the new key. A device that has the newest key finds "plan" with the entry alone, also when the file with the older keys has not arrived
//! yet ([`crate::older`]).
//!
//! | who | reads the name key |
//! |---|---|
//! | a manager, an editor, a viewer | yes, with the newest key |
//! | a member that was added later | yes, in the same way: the space shows its members all that was written before, too |
//! | a member that only sends files, a guest with a link | no: they get no key of the space |
//! | a removed member | yes: it knew this key while it was there. When it still sees the drive, it can tell whether there is a "plan", and how many lines it has. What was written after it went stays closed to it |
//!
//! The entry that makes the space holds a commitment to the name key. A manager who puts another key into the entry of a key change leads nobody into an
//! empty second "plan": that key is not taken.
//!
//! A space that an older version of this library made has no such commitment, and its folders have other names. It says so when somebody opens a log or a
//! document of it: whoever looked for "plan" under the name of today would find an empty one. Its files are found and read as ever.

use azlin_seams::SpaceId;
use azul_crypto::kdf::{blake3_derive_key, blake3_keyed};
use azul_storage::crypto::DriveKey;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    older::{not_arrived, Older},
    util::{b64, denied, hex, key32, seal, unb64, unseal, Result},
};

const NAME_KEY: &str = "azlin-space-kit space key: names v1";
const COMMITMENT: &str = "azlin-space-kit name key commitment v1";
const CARRIED: &str = "azlin-space-kit space key: the name key of a key change v1";
const LOG: &[u8] = b"azlin-space-kit log name v1\0";
const DOCUMENT: &[u8] = b"azlin-space-kit document name v1\0";
const WHAT: &str = "the name key of a space";

/// What the folders of a space are named by. The entry that makes the space says it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NameRule {
    /// The entry says nothing of it: an older version of this library made the space.
    #[default]
    Unsaid,
    /// The name key with this commitment.
    NameKey(String),
}

/// The name key in the entry of a key change.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Carried {
    /// The entry is of a space that an older version of this library made.
    #[default]
    Unsaid,
    /// Sealed under the key of the entry.
    Under(String),
}

impl Carried {
    /// (Such an entry is written without the field.)
    pub(crate) fn is_unsaid(&self) -> bool {
        match self {
            Carried::Unsaid => true,
            Carried::Under(_) => false,
        }
    }
}

/// What has a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Named {
    Log,
    Document,
}

#[derive(Clone)]
pub(crate) struct NameKey(Zeroizing<[u8; 32]>);

impl NameKey {
    pub(crate) fn of(first: &DriveKey) -> NameKey {
        NameKey(blake3_derive_key(NAME_KEY, first.as_bytes()))
    }

    pub(crate) fn commitment(&self) -> String {
        hex(&*blake3_derive_key(COMMITMENT, &*self.0))
    }

    /// The key for the entry that makes `key` the key of `epoch`.
    pub(crate) fn carried(&self, space: &SpaceId, epoch: u32, key: &DriveKey) -> Result<Carried> {
        let sealed = seal(WHAT, &blake3_derive_key(CARRIED, key.as_bytes()), &context(space, epoch), &*self.0)?;
        Ok(Carried::Under(b64(&sealed)))
    }
}

fn context(space: &SpaceId, epoch: u32) -> Vec<u8> {
    format!("space/{}/epoch/{epoch}/names", hex(space.as_bytes())).into_bytes()
}

/// What this device names the folders of a space by.
#[derive(Clone)]
pub(crate) enum Names {
    NameKey(NameKey),
    /// An older version of this library made the space, and named its folders in another way.
    OlderVersion,
    /// It is known when the file `file` with the older keys arrives.
    NotArrived { file: String },
}

impl Names {
    /// The names of `space` in `epoch`, whose key is `key`. `carried` is from the entry of this key.
    pub(crate) fn find((space, epoch): (&SpaceId, u32), key: &DriveKey, older: &Older, rule: &NameRule, carried: &Carried) -> Names {
        match (older, rule) {
            (Older::All(_) | Older::NotArrived { .. }, NameRule::Unsaid) => Names::OlderVersion,
            (Older::All(older), NameRule::NameKey(_)) => Names::NameKey(NameKey::of(older.last().unwrap_or(key))),
            (Older::NotArrived { file }, NameRule::NameKey(commitment)) => match carried {
                Carried::Unsaid => Names::NotArrived { file: file.clone() },
                Carried::Under(sealed) => {
                    let opened = unb64(WHAT, sealed)
                        .and_then(|sealed| unseal(WHAT, &blake3_derive_key(CARRIED, key.as_bytes()), &context(space, epoch), &sealed))
                        .and_then(|plain| key32(WHAT, &plain))
                        .map(NameKey);
                    match opened {
                        Ok(names) if names.commitment() == *commitment => Names::NameKey(names),
                        Ok(_) | Err(_) => Names::NotArrived { file: file.clone() },
                    }
                }
            },
        }
    }

    /// The folder of the log or the document `name`.
    ///
    /// # Errors
    ///
    /// `NotArrived` while the name key is only in the file with the older keys, and that file is still on its way. `Denied` for a space that an older
    /// version of this library made.
    pub(crate) fn folder(&self, what: Named, name: &str) -> Result<[u8; 16]> {
        let tag = match (self, what) {
            (Names::NameKey(key), Named::Log) => blake3_keyed(&key.0, &[LOG, name.as_bytes()].concat()),
            (Names::NameKey(key), Named::Document) => blake3_keyed(&key.0, &[DOCUMENT, name.as_bytes()].concat()),
            (Names::OlderVersion, Named::Log | Named::Document) => {
                return Err(denied("this space was made by an older version: its files open here, its logs and documents do not. Make a new space and copy the files there"))
            }
            (Names::NotArrived { file }, Named::Log | Named::Document) => return Err(not_arrived(file)),
        };
        let mut folder = [0u8; 16];
        folder.iter_mut().zip(tag).for_each(|(to, from)| *to = from);
        Ok(folder)
    }
}

#[cfg(test)]
#[path = "names_test.rs"]
mod names_test;
