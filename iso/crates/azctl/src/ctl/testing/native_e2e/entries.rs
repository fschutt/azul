//! The log of the test's space, as one device keeps it.
//!
//! A head names the newest entry of the log, and each entry names the one before it. An entry is signed by
//! the device that made it. So a reader who gets a head also gets proof that a device of the space wrote it,
//! and the number of an entry says how often the head has moved: each move adds one.
//!
//! What an entry stands for is made from the number of a kill, its mark ([`root_of`]). In an app it would be
//! the files of the space.
//!
//! | in the folder of the device | what |
//! |---|---|
//! | `newest.json` | the entry on which the device stands, or work that nobody has confirmed yet |
//! | `log/<number><hash>` | each entry that it has made, before it was sealed |
//!
//! Both are written before anything is sent, as an app does it. A process that was started again sends the
//! same entry again: a second signature would make another entry of the same work.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use azlin_client::{EntryRef, Members, NotDone, Ours, Root, Wrote};
use azlin_known::{bytes_of, Read, Why};
use azlin_regbase::{
    document_verifier, signing_input, Domain, SignatureSet, SignerPublic, SpaceId,
};
use azlin_sync_node::HeadValue;
use azlin_wire::ids::RepositoryName;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use serde::{Deserialize, Serialize};

use super::orders::Head;
use crate::ctl::config::write_private;

/// What the devices of the test sign their entries under. No other program takes such a signature.
pub const ENTRY: Domain = Domain::new("azctl-test-native-entry-v1");
/// More than any entry of the test has, sealed: a key and two signatures are about 8 KB.
pub const ENTRY_MOST: u64 = 64 * 1024;

/// What an entry with this mark stands for.
pub fn root_of(mark: u32) -> Root {
    let what = "azctl test native, what an entry stands for";
    Root(blake3::derive_key(what, &mark.to_le_bytes()))
}

/// An entry by its number and its hash in hexadecimal digits: the name of its file, and of its object in the
/// storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Named(pub EntryRef);

impl From<Named> for String {
    fn from(name: Named) -> String {
        hex::encode(name.0.value().as_bytes())
    }
}

impl TryFrom<String> for Named {
    type Error = String;

    fn try_from(text: String) -> Result<Named, String> {
        let bytes = hex::decode(&text).map_err(|e| format!("{text:?}: {e}"))?;
        let entry = EntryRef::of(&HeadValue::new(bytes));
        entry
            .map(Named)
            .ok_or_else(|| format!("{text:?} names no entry"))
    }
}

impl Named {
    /// Where the storage has the entry.
    ///
    /// # Errors
    /// The storage takes no such name.
    pub fn object(self) -> Result<RepositoryName, String> {
        let name = format!("log/{}", String::from(self));
        RepositoryName::parse(&name).map_err(|e| format!("{name}: {e}"))
    }

    /// The head that names this entry, as the test writes it down.
    pub fn head(self) -> Head {
        Head {
            number: self.0.number.get(),
            hash: hex::encode(self.0.hash.as_bytes()),
        }
    }
}

/// Where a device stands in the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stands {
    /// The storage has confirmed this entry.
    At(Named),
    /// The device has made an entry, and nobody has confirmed that a head names it.
    Unsent(Work),
}

/// Work of a device that was not confirmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Work {
    pub mark: u32,
    /// The entry that it comes after; none for the first one of the space.
    pub after: Option<Named>,
    /// The entry that was made for it.
    pub made: Named,
}

/// What one device knows of the log.
pub struct Newest {
    folder: PathBuf,
    stands: Mutex<Option<Stands>>,
}

impl Newest {
    /// Opens what the last process of this device has left in `folder`.
    ///
    /// # Errors
    /// Something is there and cannot be read. The device must not begin from nothing then.
    pub fn open(folder: &Path) -> Result<Newest, String> {
        let log = folder.join(LOG);
        std::fs::create_dir_all(&log).map_err(|e| format!("{}: {e}", log.display()))?;
        let file = folder.join(NEWEST);
        let stands = match bytes_of(&file, ENTRY_MOST) {
            Read::Known(bytes) => {
                let stands = serde_json::from_slice(&bytes);
                Some(stands.map_err(|e| format!("{}: {e}", file.display()))?)
            }
            Read::NotThere => None,
            Read::NotKnown(why) => return Err(format!("{}: {why}", file.display())),
        };
        Ok(Newest {
            folder: folder.to_path_buf(),
            stands: Mutex::new(stands),
        })
    }

    pub fn stands(&self) -> Option<Stands> {
        *self.stands.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The same as the client library asks for it.
    pub fn ours(&self) -> Read<Ours> {
        match self.stands() {
            None => Read::NotThere,
            Some(Stands::At(entry)) => Read::Known(Ours::At(entry.0)),
            Some(Stands::Unsent(work)) => Read::Known(Ours::Unsent {
                after: work.after.map(|after| after.0),
                root: root_of(work.mark),
            }),
        }
    }

    /// Writes down where the device stands, before anybody else hears of it.
    ///
    /// # Errors
    /// The disk.
    pub fn is_now(&self, stands: Stands) -> Result<(), String> {
        let text = serde_json::to_vec(&stands).map_err(|e| e.to_string())?;
        write_private(&self.folder.join(NEWEST), &text).map_err(|e| format!("{e:#}"))?;
        *self.stands.lock().unwrap_or_else(PoisonError::into_inner) = Some(stands);
        Ok(())
    }

    /// Keeps an entry that this device has made.
    ///
    /// # Errors
    /// The disk.
    pub fn keep(&self, entry: Named, bytes: &[u8]) -> Result<(), String> {
        write_private(&self.file_of(entry), bytes).map_err(|e| format!("{e:#}"))
    }

    /// An entry that this device has made; [`Read::NotThere`] for one of another device.
    pub fn made(&self, entry: Named) -> Read<Vec<u8>> {
        bytes_of(&self.file_of(entry), ENTRY_MOST)
    }

    fn file_of(&self, entry: Named) -> PathBuf {
        self.folder.join(LOG).join(String::from(entry))
    }
}

const NEWEST: &str = "newest.json";
const LOG: &str = "log";

/// The devices whose entries count, by their public keys. In an app the signed chain of the space says who
/// they are.
pub struct Writers(Vec<SignerPublic>);

impl Writers {
    /// Reads the keys as the orders have them, in base64.
    ///
    /// # Errors
    /// One of them is no key.
    pub fn read(keys: &[String]) -> Result<Writers, String> {
        let keys = keys.iter().map(|key| {
            let bytes = BASE64.decode(key).map_err(|e| format!("a key: {e}"))?;
            SignerPublic::from_bytes(&bytes).map_err(|e| format!("a key: {e:?}"))
        });
        keys.collect::<Result<_, _>>().map(Writers)
    }
}

impl Members for Writers {
    /// That the entry is of this space stands in the signed text, and the client library compares it.
    fn wrote(&self, _space: &SpaceId, signer: &[u8], text: &[u8], signature: &[u8]) -> Read<Wrote> {
        let (Ok(signer), Ok(signature)) = (
            SignerPublic::from_bytes(signer),
            SignatureSet::from_bytes(signature),
        ) else {
            return Read::Known(Wrote::ByNobody);
        };
        let text = signing_input(&ENTRY, text);
        let checked = signer.check(&document_verifier(), &text, &signature);
        Read::Known(match checked {
            Err(_) => Wrote::ByNobody,
            Ok(()) if self.0.contains(&signer) => Wrote::ByMember,
            Ok(()) => Wrote::ByStranger,
        })
    }
}

/// What the client library is told when the storage gave no entry.
pub fn no_entry(why: &NotDone) -> Read<Vec<u8>> {
    match why {
        NotDone::Refused(_) | NotDone::NoRightAnyMore => Read::NotKnown(Why::Refused),
        NotDone::NoNode(_)
        | NotDone::Later { .. }
        | NotDone::Unknown(_)
        | NotDone::NoMapYet
        | NotDone::Map(_)
        | NotDone::Stopped
        | NotDone::Disk(_) => Read::NotKnown(Why::NoAnswer),
    }
}

#[cfg(test)]
#[path = "entries_tests.rs"]
mod tests;
