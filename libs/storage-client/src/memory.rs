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
use azlin_space_log::{EntryRef, FilesRoot, Remembered, ShownHead, Unknown};
use azlin_sync_node::{judge, judge_none, NoHead, Seen, Served, Standing, Version};

use crate::head::{At, Ours, UnderWay};

/// The number of this form of the note. Another number is not read.
const FORM: u64 = 1;

/// So many entries that were sent after the same one are kept, the newest. Each time before the next
/// one was sent, a look has shown that the storage still stood where it was. So one that lies further
/// back does not arrive any more.
const MOST_TRIED: usize = 8;

/// The note about one space.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Memory {
    /// The newest head whose entry was checked and accepted. None before the first one.
    newest: Option<At>,
    /// The newest head that another device of the same person has seen: the one that let this device in, and wrote it into its note. It
    /// counts until this device has accepted a head itself.
    ///
    /// Example: Anna's old phone has seen version 90. Her new laptop asks a server that was broken into, and it shows version 40.
    noted: Option<Served>,
    /// How often the storage was set back to a copy, as far as this device has accepted it.
    epoch: RestoreEpoch,
    /// A restore that this device has accepted, and whose loss the caller has not made good yet.
    open: Option<RestoreEpoch>,
    /// What this device has sent. It stands here before it leaves, so a lost answer does not matter:
    /// a later look finds the entry in the history or does not.
    trying: Trying,
}

/// The entries that this device tried to make the head after one and the same entry, the oldest first.
///
/// One is not enough. Example: Anna adds `2.txt`, and no answer comes. She deletes `1.txt`, the
/// storage still shows the old head, and her second entry goes out. Now the first one arrives after
/// all. A device that knew only of the second one would take its own work for that of somebody else,
/// and would merge the two: `1.txt` would be back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Trying {
    /// The entry before all of them. None: each is a first one of the space.
    after: Option<EntryRef>,
    entries: Vec<Tried>,
}

/// An entry of this device that was sent, and the files that it stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Tried {
    pub(crate) entry: Remembered,
    pub(crate) root: FilesRoot,
    pub(crate) told: Told,
}

/// What the caller has heard of an entry that was sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Told {
    /// Nothing yet, or that nobody knows.
    Nothing,
    /// That the storage has it.
    ItIsThere,
}

/// What is right about a head, measured against the note.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Weighed {
    /// How often the storage was set back to a copy.
    pub(crate) epoch: RestoreEpoch,
    /// The restore that is still to be made good.
    pub(crate) open: Option<RestoreEpoch>,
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
    /// There is no head.
    Nothing {
        /// The restore after which there is none any more, as the node says it. 0: there never was one.
        restores: RestoreEpoch,
    },
    Head {
        number: Version,
        value: Hash48,
        restores: RestoreEpoch,
        /// Where its entry lies. A newer program may write heads that this one cannot read.
        head: Result<ShownHead, Unknown>,
    },
}

impl Memory {
    /// The note of a device that begins with a space now. A restore from before this moment
    /// explains nothing that happens afterwards.
    pub(crate) fn fresh(restore: Option<&VerifiedRestore>, space: SpaceId) -> Memory {
        Memory {
            newest: None,
            noted: None,
            epoch: Seen::fresh(restore, space).restore_epoch,
            open: None,
            trying: Trying::default(),
        }
    }

    /// The same, when another device of the person has told how far the space is. Its number of restores counts like one of this device:
    /// it had read the signed record.
    pub(crate) fn noted(
        restore: Option<&VerifiedRestore>,
        space: SpaceId,
        newest: Served,
    ) -> Memory {
        let fresh = Memory::fresh(restore, space);
        Memory {
            noted: Some(newest),
            epoch: fresh.epoch.max(newest.restore_epoch),
            ..fresh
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

    /// The entries that this device tried to make the head after this one, the oldest first. Work
    /// that began after another entry has nothing to do with them.
    pub(crate) fn tried(&self, after: Option<&Remembered>) -> &[Tried] {
        if self.trying.after.as_ref() == after.map(Remembered::entry) {
            &self.trying.entries
        } else {
            &[]
        }
    }

    /// The note when the caller hears that the storage has this entry.
    pub(crate) fn told(&self, entry: &EntryRef) -> Memory {
        let mut memory = self.clone();
        for tried in &mut memory.trying.entries {
            if tried.entry.entry() == entry {
                tried.told = Told::ItIsThere;
            }
        }
        memory
    }

    /// The note when the program says where its files stand. On another entry than the one after which
    /// something was sent, or with nothing under way, it goes by none of what was sent any more. Should
    /// one of those entries arrive later, it is like that of another device, and is merged.
    pub(crate) fn settled(&self, ours: Option<&Ours>) -> Memory {
        let trying = match self.under_way(ours) {
            UnderWay::Maybe => self.trying.clone(),
            UnderWay::Nothing => Trying::default(),
        };
        Memory {
            trying,
            ..self.clone()
        }
    }

    pub(crate) fn under_way(&self, ours: Option<&Ours>) -> UnderWay {
        match ours {
            Some(Ours::Unsent { after, .. }) if !self.tried(after.as_ref()).is_empty() => {
                UnderWay::Maybe
            }
            Some(Ours::Unsent { .. } | Ours::At(_)) | None => UnderWay::Nothing,
        }
    }

    /// Whether this entry was sent before.
    pub(crate) fn has_tried(&self, entry: &EntryRef) -> bool {
        let mut entries = self.trying.entries.iter();
        entries.any(|tried| tried.entry.entry() == entry)
    }

    /// The note before this entry is sent. `after` is the one before it. Those that were sent after
    /// another one are settled: the storage has gone on from there, or the caller would not have
    /// this one.
    pub(crate) fn trying(&self, after: Option<&Remembered>, tried: Tried) -> Memory {
        let mut entries = self.tried(after).to_vec();
        entries.retain(|it| it.entry.entry() != tried.entry.entry());
        entries.push(tried);
        let too_many = entries.len().saturating_sub(MOST_TRIED);
        entries.drain(..too_many);
        Memory {
            trying: Trying {
                after: after.map(|it| *it.entry()),
                entries,
            },
            ..self.clone()
        }
    }

    /// The note without the newest head, because its entry does not count any more.
    pub(crate) fn without_newest(&self) -> Memory {
        Memory {
            newest: None,
            ..self.clone()
        }
    }

    /// The note after this head was accepted.
    pub(crate) fn after(&self, weighed: Weighed, newest: Option<At>) -> Memory {
        Memory {
            newest,
            // What was accepted is at least as new as the noted head, or a signed restore explains it.
            noted: None,
            epoch: weighed.epoch,
            open: weighed.open,
            trying: self.trying.clone(),
        }
    }

    /// The number of the newest head that is known here. A server that has not come so far says so.
    pub(crate) fn number(&self) -> Option<Version> {
        self.last().map(|(number, _)| number)
    }

    /// The newest head that is known here, for the note to another device of the person. With it goes the number of the newest restore that
    /// this device has accepted.
    pub(crate) fn newest_known(&self) -> Option<Served> {
        let (version, value_hash) = self.last()?;
        Some(Served {
            version,
            value_hash,
            restore_epoch: self.epoch,
        })
    }

    /// The number and the hash of the newest head, by this device or by the note of another one.
    fn last(&self) -> Option<(Version, Hash48)> {
        let own = self.newest.as_ref().map(|head| (head.number, head.value));
        own.or_else(|| self.noted.map(|head| (head.version, head.value_hash)))
    }

    fn seen(&self) -> Seen {
        Seen {
            version: self.last().map(|(number, _)| number),
            restore_epoch: self.epoch,
        }
    }

    /// Measures what a node shows.
    ///
    /// # Errors
    ///
    /// The head is not to be taken, and the note stays as it is.
    pub(crate) fn weigh(
        &self,
        shown: &Shown,
        restore: Option<&VerifiedRestore>,
        space: SpaceId,
    ) -> Result<Weighed, BadHead> {
        let seen = self.seen();
        let as_before = Weighed {
            epoch: self.epoch,
            open: self.open,
        };
        let restored = |epoch| Weighed {
            epoch,
            open: Some(epoch),
        };
        let (number, value, restores) = match *shown {
            Shown::Head {
                number,
                value,
                restores,
                ..
            } => (number, value, restores),
            Shown::Nothing { restores } => {
                return match judge_none(&seen, restores, restore, space) {
                    NoHead::NeverSeen => Ok(as_before),
                    NoHead::Vanished => Err(BadHead::Vanished),
                    NoHead::Restored { epoch } => Ok(restored(epoch)),
                    NoHead::Rollback => Err(BadHead::Rollback),
                    NoHead::UnannouncedEpoch => Err(BadHead::UnannouncedRestore { restores }),
                };
            }
        };
        let served = Served {
            version: number,
            restore_epoch: restores,
            value_hash: value,
        };
        let hash = self.last().map(|(_, hash)| hash);
        match judge(&seen, &served, hash, restore, space) {
            Standing::InSync | Standing::Behind => Ok(as_before),
            Standing::Restored { epoch } => Ok(restored(epoch)),
            Standing::Rollback => Err(BadHead::Rollback),
            Standing::Equivocation => Err(BadHead::TwoHeads),
            Standing::UnannouncedEpoch => Err(BadHead::UnannouncedRestore { restores }),
        }
    }

    /// The note after the caller has made good the restore `epoch`. Another one that came meanwhile
    /// stays open.
    pub(crate) fn healed(&self, epoch: RestoreEpoch) -> Memory {
        Memory {
            open: self.open.filter(|open| *open != epoch),
            ..self.clone()
        }
    }

    pub(crate) fn to_bytes(&self) -> Result<Vec<u8>, Why> {
        let mut map = IntMapBuilder::new()
            .put(1, Value::Uint(FORM))
            .put(2, Value::Uint(self.epoch.get()));
        if let Some(At {
            number,
            value,
            entry,
        }) = &self.newest
        {
            map = map
                .put(3, Value::Uint(number.get()))
                .put(4, Value::Bytes(value.as_bytes().to_vec()))
                .put(6, Value::Bytes(entry.to_bytes()));
        }
        if let Some(open) = self.open {
            map = map.put(5, Value::Uint(open.get()));
        }
        let Trying { after, entries } = &self.trying;
        if !entries.is_empty() {
            let entries = entries.iter().map(|Tried { entry, root, told }| {
                Value::Array(vec![
                    Value::Bytes(entry.to_bytes()),
                    Value::Bytes(root.as_bytes().to_vec()),
                    Value::Bool(*told == Told::ItIsThere),
                ])
            });
            map = map.put(7, Value::Array(entries.collect()));
        }
        if let Some(after) = after {
            map = map.put(8, Value::Bytes(after.to_head_value()));
        }
        if let Some(noted) = &self.noted {
            let noted = [
                Value::Uint(noted.version.get()),
                Value::Bytes(noted.value_hash.as_bytes().to_vec()),
                Value::Uint(noted.restore_epoch.get()),
            ];
            map = map.put(9, Value::Array(noted.to_vec()));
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
        let entry = map.opt_bytes(6).ok()?;
        let newest = match (number, value, entry) {
            (Some(number), Some(value), Some(entry)) => Some(At {
                number: Version::new(number)?,
                value: Hash48::from_bytes(value),
                entry: Remembered::from_bytes(entry).ok()?,
            }),
            (None, None, None) => None,
            _ => return None,
        };
        let tried = |value: &Value| match value.as_array()? {
            [entry, root, told] => Some(Tried {
                entry: Remembered::from_bytes(entry.as_bytes()?).ok()?,
                root: FilesRoot::from_bytes(root.as_bytes()?.try_into().ok()?),
                told: if told.as_bool()? {
                    Told::ItIsThere
                } else {
                    Told::Nothing
                },
            }),
            _ => None,
        };
        let entries = map.opt_array(7).ok()?.unwrap_or_default();
        let after = match map.opt_bytes(8).ok()? {
            Some(after) => Some(EntryRef::from_head_value(after).ok()?),
            None => None,
        };
        let trying = Trying {
            after,
            entries: entries.iter().map(tried).collect::<Option<_>>()?,
        };
        let noted = match map.opt_array(9).ok()? {
            Some([number, hash, restores]) => Some(Served {
                version: Version::new(number.as_uint()?)?,
                value_hash: Hash48::from_bytes(hash.as_bytes()?.try_into().ok()?),
                restore_epoch: RestoreEpoch::new(restores.as_uint()?),
            }),
            Some(_) => return None,
            None => None,
        };
        map.finish().ok()?.is_empty().then_some(Memory {
            newest,
            noted,
            epoch,
            open,
            trying,
        })
    }
}
