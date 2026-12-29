//! One entry of a space's log, as far as this crate looks into it.
//!
//! A head has no signature. It says where to look, and nothing more. What counts stands in the entry
//! that it names, which the device that moved the head has signed: which space, which number, what
//! came before, which files. The bytes come from a server, so the one way to an entry that anybody
//! can use is [`check`]: it compares the hash, the space and the number with those that were asked
//! for, and asks the caller's [`Members`] who signed.
//!
//! These are the shapes of the crate `azlin-space-log`, which takes the place of this file.

use azlin_cbor::{decode, encode, IntMap, IntMapBuilder, Limits, Value};
use azlin_known::{Read, Why};
use azlin_seams::{hash48, Epoch, Hash48, RestoreEpoch, SpaceId};
use azlin_sync_node::{HeadValue, Version};

const DOMAIN: &str = "azlin-space-log-entry-v1";
const FORM: u64 = 1;

/// Which entry: its number, and the hash of its bytes. It is the whole value of a head.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryRef {
    pub number: Version,
    pub hash: Hash48,
}

impl EntryRef {
    /// The value of a head that names this entry.
    #[must_use]
    pub fn value(&self) -> HeadValue {
        let mut bytes = self.number.get().to_be_bytes().to_vec();
        bytes.extend_from_slice(self.hash.as_bytes());
        HeadValue::new(bytes)
    }

    /// The entry that a head names. None for a value that no device has written.
    #[must_use]
    pub fn of(value: &HeadValue) -> Option<EntryRef> {
        let (number, hash) = value.as_bytes().split_first_chunk::<8>()?;
        Some(EntryRef {
            number: Version::new(u64::from_be_bytes(*number))?,
            hash: Hash48::from_bytes(<[u8; 48]>::try_from(hash).ok()?),
        })
    }
}

/// The files of a space at one moment, by the id of the commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Root(pub [u8; 32]);

/// What stands in an entry before it is signed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Draft {
    pub space: SpaceId,
    /// The number of the head that this entry makes.
    pub number: Version,
    /// The entry before it. None for the first one.
    pub after: Option<EntryRef>,
    pub root: Root,
    /// How often the storage was set back to a copy before this entry was made.
    pub restores: RestoreEpoch,
    /// The key of the space with which this entry is sealed. Each removal of a member makes the
    /// next one.
    pub key: Epoch,
}

impl Draft {
    /// Signs it: `sign` gets the text and gives the signer and the signature. The result is the
    /// entry as it is sealed and stored.
    ///
    /// # Errors
    ///
    /// What `sign` gave is too long for an entry.
    pub fn signed<E>(
        &self,
        sign: impl FnOnce(&[u8]) -> Result<(Vec<u8>, Vec<u8>), E>,
    ) -> Result<Option<(EntryRef, Vec<u8>)>, E> {
        let Some(text) = self.text() else {
            return Ok(None);
        };
        let (signer, signature) = sign(&text)?;
        let whole = IntMapBuilder::new()
            .put(1, Value::Bytes(text))
            .put(2, Value::Bytes(signer))
            .put(3, Value::Bytes(signature))
            .build()
            .ok()
            .and_then(|whole| encode(&whole, &Limits::LOG_RECORD).ok());
        Ok(whole.map(|whole| {
            let hash = hash48(DOMAIN, &[&whole]);
            let entry = EntryRef {
                number: self.number,
                hash,
            };
            (entry, whole)
        }))
    }

    fn text(&self) -> Option<Vec<u8>> {
        let mut map = IntMapBuilder::new()
            .put(1, Value::Uint(FORM))
            .put(2, Value::Bytes(self.space.as_bytes().to_vec()))
            .put(3, Value::Uint(self.number.get()))
            .put(4, Value::Bytes(self.root.0.to_vec()))
            .put(5, Value::Uint(self.restores.get()))
            .put(8, Value::Uint(u64::from(self.key.get())));
        if let Some(after) = self.after {
            map = map
                .put(6, Value::Uint(after.number.get()))
                .put(7, Value::Bytes(after.hash.as_bytes().to_vec()));
        }
        encode(&map.build().ok()?, &Limits::LOG_RECORD).ok()
    }

    fn read(text: &[u8]) -> Option<Draft> {
        let value = decode(text, &Limits::LOG_RECORD).ok()?;
        let mut map = IntMap::new(&value).ok()?;
        if map.req_u64(1).ok()? != FORM {
            return None;
        }
        let draft = Draft {
            space: SpaceId::from_bytes(map.req_bytes_n(2).ok()?),
            number: Version::new(map.req_u64(3).ok()?)?,
            root: Root(map.req_bytes_n(4).ok()?),
            restores: RestoreEpoch::new(map.req_u64(5).ok()?),
            key: Epoch::new(u32::try_from(map.req_u64(8).ok()?).ok()?)?,
            after: match (map.opt_u64(6).ok()?, map.opt_bytes_n(7).ok()?) {
                (None, None) => None,
                (Some(number), Some(hash)) => Some(EntryRef {
                    number: Version::new(number)?,
                    hash: Hash48::from_bytes(hash),
                }),
                (Some(_), None) | (None, Some(_)) => return None,
            },
        };
        map.finish().ok()?.is_empty().then_some(draft)
    }
}

/// Who may write in a space. The caller answers out of the signed chain of the space.
pub trait Members: Sync {
    /// Whether `signature` is one of `signer` over `text`, and `signer` may write in the space.
    fn wrote(&self, space: &SpaceId, signer: &[u8], text: &[u8], signature: &[u8]) -> Read<Wrote>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wrote {
    ByMember,
    /// The signature is good, and whoever made it may not write here.
    ByStranger,
    /// The signature is not one of this signer over this text.
    ByNobody,
}

/// An entry that was checked. [`check`] makes the only ones.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    entry: EntryRef,
    draft: Draft,
}

impl Checked {
    #[must_use]
    pub const fn entry(&self) -> &EntryRef {
        &self.entry
    }

    #[must_use]
    pub const fn root(&self) -> &Root {
        &self.draft.root
    }

    /// The entry before it.
    #[must_use]
    pub const fn after(&self) -> Option<&EntryRef> {
        self.draft.after.as_ref()
    }

    #[must_use]
    pub const fn restores(&self) -> RestoreEpoch {
        self.draft.restores
    }

    /// The key of the space with which it is sealed.
    #[must_use]
    pub const fn key(&self) -> Epoch {
        self.draft.key
    }
}

/// Why an entry is refused. Nobody has to believe a word of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BadEntry {
    #[error("the storage sent something else than the entry that it names")]
    OtherBytes,
    #[error("the newest entry of the storage cannot be read")]
    Unreadable,
    #[error("the entry belongs to another space")]
    OtherSpace,
    /// The head says one thing and the entry that it names another. Neither of the two is right.
    #[error("the storage says {head} for the {field}, and the signed entry says {entry}")]
    Contradiction { field: Field, head: u64, entry: u64 },
    #[error("the entry was written by somebody who may not write in this space")]
    Stranger,
    #[error("the signature of the entry is wrong")]
    NotSigned,
}

/// What a head and its entry both say.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Field {
    #[error("number")]
    Number,
    #[error("count of restores")]
    Restores,
}

/// Why there is no checked entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NotChecked {
    Bad(BadEntry),
    /// Whoever signed it is not known now.
    NotKnown(Why),
}

/// Checks the bytes that somebody gave for the entry `wanted` of `space`.
pub(crate) fn check(
    bytes: &[u8],
    wanted: &EntryRef,
    space: SpaceId,
    members: &impl Members,
) -> Result<Checked, NotChecked> {
    let bad = |why| Err(NotChecked::Bad(why));
    if hash48(DOMAIN, &[bytes]) != wanted.hash {
        return bad(BadEntry::OtherBytes);
    }
    let Some((text, signer, signature)) = parts(bytes) else {
        return bad(BadEntry::Unreadable);
    };
    match members.wrote(&space, &signer, &text, &signature) {
        Read::Known(Wrote::ByMember) => {}
        Read::Known(Wrote::ByStranger) => return bad(BadEntry::Stranger),
        Read::Known(Wrote::ByNobody) => return bad(BadEntry::NotSigned),
        // A signer whom the chain of the space does not name is no member.
        Read::NotThere => return bad(BadEntry::Stranger),
        Read::NotKnown(why) => return Err(NotChecked::NotKnown(why)),
    }
    let Some(draft) = Draft::read(&text) else {
        return bad(BadEntry::Unreadable);
    };
    if draft.space != space {
        return bad(BadEntry::OtherSpace);
    }
    if draft.number != wanted.number {
        return bad(BadEntry::Contradiction {
            field: Field::Number,
            head: wanted.number.get(),
            entry: draft.number.get(),
        });
    }
    Ok(Checked {
        entry: *wanted,
        draft,
    })
}

/// The signed text, the signer and the signature.
fn parts(bytes: &[u8]) -> Option<(Vec<u8>, Vec<u8>, Vec<u8>)> {
    let value = decode(bytes, &Limits::LOG_RECORD).ok()?;
    let mut map = IntMap::new(&value).ok()?;
    let mut part = |key| map.req_bytes(key).map(<[u8]>::to_vec).ok();
    let parts = (part(1)?, part(2)?, part(3)?);
    map.finish().ok()?.is_empty().then_some(parts)
}
