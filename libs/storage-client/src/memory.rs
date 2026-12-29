//! What this device has seen of the head of a space, and what it makes of the head that a node shows.
//!
//! A server can lose its newest data, be set back to an older copy, or lie. A device that takes any
//! head it is shown would follow it, and files would be gone. So the device writes down the newest
//! head it has ever seen, before anybody hears of it, and measures every later one against that note.
//!
//! The rules themselves stand in `azlin_sync_node::guard`; this file keeps the note.

use azlin_cbor::{decode, encode, IntMap, IntMapBuilder, Limits as Form, Value};
use azlin_chain::VerifiedRestore;
use azlin_known::{Read, Why};
use azlin_seams::{Hash48, RestoreEpoch, SpaceId};
use azlin_sync_node::{judge, judge_none, NoHead, Seen, Served, Standing, Version};

use crate::{entry::EntryRef, head::At};

/// The number of this form of the note. Another number is not read.
const FORM: u64 = 1;

/// The note about one space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Memory {
    /// The newest head whose entry was checked and accepted. None before the first one.
    newest: Option<At>,
    /// How often the storage was set back to a copy, as far as this device has accepted it.
    epoch: RestoreEpoch,
    /// A restore that this device has accepted, and whose loss the caller has not made good yet.
    open: Option<RestoreEpoch>,
}

/// Why a head is not taken. Nothing is changed, here or on the server, and the person has to know:
/// each of these means that the storage lost something or does not tell the truth.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BadHead {
    /// It is older than one that this device has seen, and no signed restore explains it.
    #[error("the storage shows an older state than this device has already seen")]
    Rollback,
    /// The same number as before with another content.
    #[error("the storage shows two different states under one number")]
    TwoHeads,
    /// It says that the storage was set back to a copy, and no signed notice of that has come.
    /// `restores` is the number of the restore that it claims:
    /// [`Client::restore_record`](crate::Client::restore_record) asks for its notice.
    #[error("the storage was restored from a copy, and the signed notice of it is missing")]
    UnannouncedRestore { restores: RestoreEpoch },
    /// This device has seen a head, and the storage says there is none.
    #[error(
        "the storage says that this space is empty, and this device has already seen it filled"
    )]
    Vanished,
}

/// What a node says about the head of a space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shown {
    Nothing,
    Head { at: At, restores: RestoreEpoch },
}

impl Memory {
    /// The note of a device that begins with a space now. A restore from before this moment
    /// explains nothing that happens afterwards.
    pub(crate) fn fresh(restore: Option<&VerifiedRestore>, space: SpaceId) -> Memory {
        Memory {
            newest: None,
            epoch: Seen::fresh(restore, space).restore_epoch,
            open: None,
        }
    }

    pub(crate) const fn newest(&self) -> Option<&At> {
        self.newest.as_ref()
    }

    pub(crate) const fn epoch(&self) -> RestoreEpoch {
        self.epoch
    }

    /// The restore that is still to be made good.
    pub(crate) const fn open(&self) -> Option<RestoreEpoch> {
        self.open
    }

    fn seen(&self) -> Seen {
        Seen {
            version: self.newest.map(|head| head.number),
            restore_epoch: self.epoch,
        }
    }

    /// Measures what a node shows. Gives the note as it is to be from now on.
    ///
    /// # Errors
    ///
    /// The head is not to be taken, and the note stays as it is.
    pub(crate) fn weigh(
        &self,
        shown: &Shown,
        restore: Option<&VerifiedRestore>,
        space: SpaceId,
    ) -> Result<Memory, BadHead> {
        let seen = self.seen();
        let (at, served) = match shown {
            Shown::Head { at, restores } => (
                at,
                Served {
                    version: at.number,
                    restore_epoch: *restores,
                    value_hash: at.value,
                },
            ),
            Shown::Nothing => {
                return match judge_none(&seen, restore, space) {
                    NoHead::NeverSeen => Ok(*self),
                    NoHead::Vanished => Err(BadHead::Vanished),
                    NoHead::Restored { epoch } => Ok(Memory {
                        newest: None,
                        epoch,
                        open: Some(epoch),
                    }),
                };
            }
        };
        let hash = self.newest.map(|head| head.value);
        let standing = judge(&seen, &served, hash, restore, space);
        let open = match standing {
            Standing::InSync | Standing::Behind => self.open,
            Standing::Restored { epoch } => Some(epoch),
            Standing::Rollback => return Err(BadHead::Rollback),
            Standing::Equivocation => return Err(BadHead::TwoHeads),
            Standing::UnannouncedEpoch => {
                return Err(BadHead::UnannouncedRestore {
                    restores: served.restore_epoch,
                });
            }
        };
        Ok(Memory {
            newest: Some(*at),
            epoch: seen.after(&standing, &served).restore_epoch,
            open,
        })
    }

    /// The note after the caller has made good the restore `epoch`. Another one that came meanwhile
    /// stays open.
    pub(crate) fn healed(&self, epoch: RestoreEpoch) -> Memory {
        Memory {
            open: self.open.filter(|open| *open != epoch),
            ..*self
        }
    }

    pub(crate) fn to_bytes(self) -> Result<Vec<u8>, Why> {
        let mut map = IntMapBuilder::new()
            .put(1, Value::Uint(FORM))
            .put(2, Value::Uint(self.epoch.get()));
        if let Some(At {
            number,
            value,
            entry,
        }) = self.newest
        {
            map = map
                .put(3, Value::Uint(number.get()))
                .put(4, Value::Bytes(value.as_bytes().to_vec()))
                .put(6, Value::Uint(entry.number.get()))
                .put(7, Value::Bytes(entry.hash.as_bytes().to_vec()));
        }
        if let Some(open) = self.open {
            map = map.put(5, Value::Uint(open.get()));
        }
        let value = map.build().map_err(|_| Why::Unreadable)?;
        encode(&value, &Form::OBJECT).map_err(|_| Why::Unreadable)
    }

    /// A note with something in it that this program does not know is not read: what it does not
    /// know may be the reason to refuse a head.
    pub(crate) fn from_bytes(bytes: &[u8]) -> Read<Memory> {
        match Memory::read(bytes) {
            Some(memory) => Read::Known(memory),
            None => Read::NotKnown(Why::Unreadable),
        }
    }

    fn read(bytes: &[u8]) -> Option<Memory> {
        let value = decode(bytes, &Form::OBJECT).ok()?;
        let mut map = IntMap::new(&value).ok()?;
        if map.req_u64(1).ok()? != FORM {
            return None;
        }
        let epoch = RestoreEpoch::new(map.req_u64(2).ok()?);
        let number = map.opt_u64(3).ok()?;
        let value = map.opt_bytes_n(4).ok()?;
        let open = map.opt_u64(5).ok()?.map(RestoreEpoch::new);
        let entry = (map.opt_u64(6).ok()?, map.opt_bytes_n(7).ok()?);
        let newest = match (number, value, entry) {
            (Some(number), Some(value), (Some(of_entry), Some(hash))) => Some(At {
                number: Version::new(number)?,
                value: Hash48::from_bytes(value),
                entry: EntryRef {
                    number: Version::new(of_entry)?,
                    hash: Hash48::from_bytes(hash),
                },
            }),
            (None, None, (None, None)) => None,
            _ => return None,
        };
        map.finish().ok()?.is_empty().then_some(Memory {
            newest,
            epoch,
            open,
        })
    }
}
