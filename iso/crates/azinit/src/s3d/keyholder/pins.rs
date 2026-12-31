//! What this server remembers about the keys of the metadata group, in a file beside the database.
//!
//! An example of why: key 5 was stolen and revoked, key 6 took its place. Then the database is set back to last week, where key 5 is the
//! active one. This file still says "keys sign from 6 on", so this server does not open key 5 and lets nobody in who shows a credential
//! of it.
//!
//! The rules for the numbers are in [`azlin_registry::keys::KeyPins`]. This file adds where they lie and when they are written:
//!
//! - **Written first, used second.** [`Pins::looked_at`] and [`Pins::seen_map`] return only when the raised numbers are on a disk. The
//!   state machine calls the first one before an entry about a key counts as applied, and before a snapshot does.
//! - **Two disks where there are two.** The numbers are in every place that the node names (the home of its state and the mirror of the
//!   metadata disk). At the start every copy that is good counts, and of each number the highest.
//! - **No old copy stays.** A place that did not take the newest numbers loses the ones that it has, and gets the newest at the next look
//!   ([`Pins::catch_up`]). An example: the mirror took "key 5" and then breaks, key 5 is revoked, and the first disk burns. The mirror's
//!   copy would be the only one then, and it would bring key 5 back. The older copy gets another name ([`OUTDATED`]). It says nothing
//!   about the keys there, and it still says that this server had numbers, also when a store that was taken over calls the server new.
//! - **Missing is a no.** A server that has the database and no numbers does not begin with zeros ([`Pinned::Missing`]). Only a server that
//!   has taken part in no cluster yet begins, and it writes that down before it reads its first map.
//! - **Only this server writes it.** The file has a tag from the server's seed and its number. A file of another server, or one that
//!   somebody edited, is an unreadable one.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use azlin_proto::ct_eq;
use azlin_proto::keys::Seed;
use azlin_proto::placement::map::KeyNumbers;
use azlin_proto::placement::{ClusterMap, ServerId};
use azlin_regbase::{KeyEpoch, MapMark, MetaGroupId};
use azlin_registry::canon::{from_slice, to_vec};
use azlin_registry::keys::{EpochPin, KeyPins, KeyRows, Pinned};
use serde::{Deserialize, Serialize};

use crate::s3d::map::MapState;
use crate::util::durable::{rename_synced, DurableFile};

/// The name of the file, in each place that keeps one.
pub const FILE: &str = "group-keys.pins";

/// The name that a copy gets when newer numbers are on another disk and not on this one. A disk that is full takes no new file, and still
/// takes a new name.
pub const OUTDATED: &str = "group-keys.pins.outdated";

/// Whether `folder` says that this server had numbers. A folder that cannot be looked at may say so.
#[must_use]
pub fn were_in(folder: &Path) -> bool {
    [FILE, OUTDATED]
        .iter()
        .any(|name| folder.join(name).try_exists().unwrap_or(true))
}

/// The first bytes of the file, and what its tag is for.
const LABEL: &str = "azlin node key pins v1";
/// The byte after the label of a file without numbers, and of one with numbers.
const NOT_NAMED: u8 = 0;
const NUMBERS: u8 = 1;
/// The bytes of the tag at the end of the file.
const TAG: usize = 64;
/// More bytes than the file ever has.
pub const FILE_MAX: u64 = 1024;

/// Whether a map of the cluster has named this server before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Named {
    Yes,
    NotYet,
}

/// What the file `copy` says about that. init asks it before it sets the clock, long before the program with the keys runs. Only the form is looked at, and not
/// the tag: nobody but this program and root writes in the folder of the file. Every copy that does not clearly say "not named" may have had numbers in it.
#[must_use]
pub fn named_by(copy: &[u8]) -> Named {
    let body = copy.len().checked_sub(TAG).and_then(|at| copy.get(..at));
    match body.and_then(|body| body.strip_prefix(LABEL.as_bytes())) {
        Some([NOT_NAMED]) => Named::NotYet,
        Some(_) | None => Named::Yes,
    }
}

/// Whether this server has taken part in the cluster before this start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Before {
    /// It has no log, no database and no map.
    New,
    /// It has at least one of them, so it had its numbers too.
    Known,
}

impl Before {
    /// `has_log`: whether this start found a Raft log. `maps`: what the home of the node's state had of the signed map.
    #[must_use]
    pub fn of(has_log: bool, maps: &MapState) -> Before {
        if has_log || maps.memory().is_some() {
            Before::Known
        } else {
            Before::New
        }
    }
}

/// What stands in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kept {
    /// No map has named this server yet.
    NotNamed,
    Numbers(KeyPins),
}

/// What this server knows now.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Known {
    Kept(Kept),
    /// It had numbers and they are gone. Only the operator can help.
    Lost(String),
}

/// What this server knows, and where that does not lie yet.
struct State {
    known: Known,
    /// The places that did not take the newest numbers.
    behind: Vec<PathBuf>,
}

/// The numbers could not be written in any place, so they do not count and neither does what raised them.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[error("the numbers of the group's keys are not on a disk: {0}")]
pub struct NotKept(String);

impl NotKept {
    /// For somebody who asks for the numbers over a line, or who has rows that do not read.
    #[must_use]
    pub fn because(why: impl std::fmt::Display) -> NotKept {
        NotKept(why.to_string())
    }
}

/// Whoever remembers the numbers of the keys. The state machine says which keys the database has before an entry about one of them counts.
pub trait Remembers: Send + Sync {
    /// The numbers rise to `rows`, and are on a disk when this returns.
    ///
    /// # Errors
    /// They are on no disk. The entry is tried again later.
    fn remember(&self, rows: &KeyRows) -> Result<(), NotKept>;
}

impl Remembers for Pins {
    fn remember(&self, rows: &KeyRows) -> Result<(), NotKept> {
        self.looked_at(rows).map(drop)
    }
}

/// The numbers of this server and the places where they lie.
pub struct Pins {
    places: Vec<PathBuf>,
    seed: Seed,
    me: ServerId,
    now: Mutex<State>,
}

impl Pins {
    /// Reads the numbers from `folders`. A server that is new writes down that no map has named it yet.
    ///
    /// The node calls this before it polls its first map: a map that came earlier would make this server look like one that had its
    /// numbers and lost them.
    pub fn open(folders: &[PathBuf], seed: Seed, me: ServerId, before: Before) -> Pins {
        let places = folders.iter().map(|folder| folder.join(FILE)).collect();
        let mut pins = Pins {
            places,
            seed,
            me,
            now: Mutex::new(State {
                known: Known::Kept(Kept::NotNamed),
                behind: Vec::new(),
            }),
        };
        let now = pins.read_all(before);
        if let Known::Lost(why) = &now.known {
            crate::event!(
                log::Level::Error,
                "group_keys",
                "this server does not know which keys of the metadata group were given out: {why}. It opens no key and lets nobody in. Take it out of the map and let it join as a new server, with another number"
            );
        }
        pins.now = Mutex::new(now);
        pins
    }

    /// The numbers as they are on the disk.
    pub fn now(&self) -> Pinned {
        match &self.held().known {
            Known::Kept(Kept::Numbers(pins)) => Pinned::Known(*pins),
            Known::Kept(Kept::NotNamed) | Known::Lost(_) => Pinned::Missing,
        }
    }

    fn held(&self) -> MutexGuard<'_, State> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Writes the numbers in the places that did not take them before. The server calls this every few seconds, whether it leads or not.
    pub fn catch_up(&self) {
        let mut now = self.held();
        let Known::Kept(kept) = now.known else {
            return;
        };
        let behind = std::mem::take(&mut now.behind);
        for place in behind {
            let bytes = self.bytes(kept);
            let written = bytes.and_then(|bytes| put(&place, &bytes));
            match written {
                Ok(()) => crate::event!(
                    log::Level::Info,
                    "group_keys",
                    "the numbers of the group's keys are in {} again",
                    place.display()
                ),
                Err(why) => {
                    log::debug!(target: "azlin::group_keys", "{why}");
                    now.behind.push(place);
                }
            }
        }
    }

    /// The numbers after a look at `map`, whose signature was checked before. The first map that names this server gives it its numbers,
    /// each later one raises them.
    ///
    /// # Errors
    /// The new numbers are on no disk. The map does not count for the keys then, and this server goes on with the numbers it had.
    pub fn seen_map(&self, map: &ClusterMap, mark: MapMark) -> Result<Pinned, NotKept> {
        let is_named = map.members().any(|server| server.id == self.me);
        let numbers = map
            .key_numbers
            .iter()
            .find(|n| n.group == MetaGroupId::FIRST.get());
        // a map without the numbers of group 0 does not pass its own check
        let Some(numbers) = numbers else {
            return Ok(self.now());
        };
        let pin =
            |n: KeyNumbers| EpochPin::new(KeyEpoch::new(n.given_out), KeyEpoch::new(n.signs_from));
        let named = KeyPins::of(
            MetaGroupId::FIRST,
            mark,
            pin(numbers.identity),
            pin(numbers.credential),
        );
        self.raise(|kept| match kept {
            Kept::NotNamed if is_named => Kept::Numbers(named),
            Kept::NotNamed => Kept::NotNamed,
            Kept::Numbers(pins) => Kept::Numbers(pins.raised_to(&named)),
        })
    }

    /// The numbers after a look at the keys in the database.
    ///
    /// # Errors
    /// The new numbers are on no disk. Whoever applies an entry stops there and tries again: when the entry counted now, a crash would
    /// leave a server that has applied "key 6 was revoked" and does not remember it.
    pub fn looked_at(&self, rows: &KeyRows) -> Result<Pinned, NotKept> {
        self.raise(|kept| match kept {
            Kept::NotNamed => Kept::NotNamed,
            Kept::Numbers(pins) => Kept::Numbers(pins.raised_by(rows)),
        })
    }

    /// Writes what `raised` makes of the numbers and then uses it. The lock is held while it writes, so two raises come one after the
    /// other and the lower one never lands on the disk last.
    fn raise(&self, raised: impl FnOnce(Kept) -> Kept) -> Result<Pinned, NotKept> {
        let mut now = self.held();
        let Known::Kept(kept) = now.known else {
            return Ok(Pinned::Missing);
        };
        let next = raised(kept);
        if next != kept {
            *now = State {
                behind: self.write(next)?,
                known: Known::Kept(next),
            };
        }
        Ok(match next {
            Kept::NotNamed => Pinned::Missing,
            Kept::Numbers(pins) => Pinned::Known(pins),
        })
    }

    /// Writes `kept` in every place, and gives the places that did not take it. One place is enough: a server whose second disk fails goes
    /// on, and says so.
    ///
    /// # Errors
    /// No place took it. Each has what it had before.
    fn write(&self, kept: Kept) -> Result<Vec<PathBuf>, NotKept> {
        let bytes = self.bytes(kept).map_err(NotKept)?;
        let mut failed = Vec::new();
        for place in &self.places {
            if let Err(why) = put(place, &bytes) {
                failed.push((place, why));
            }
        }
        if failed.len() == self.places.len() {
            let whys: Vec<String> = failed.into_iter().map(|(_, why)| why).collect();
            return Err(NotKept(if whys.is_empty() {
                "the node names no place for them".into()
            } else {
                whys.join("; ")
            }));
        }
        let mut behind = Vec::new();
        for (place, why) in failed {
            // the newest numbers are on another disk by now
            let renamed = match kept {
                // a copy there says the same: no map has named this server
                Kept::NotNamed => Ok(()),
                Kept::Numbers(_) => rename_synced(place, &place.with_file_name(OUTDATED)),
            };
            let renamed = match renamed {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                other => other,
            };
            match renamed {
                Ok(()) => crate::event!(
                    log::Level::Warn,
                    "group_keys",
                    "one copy of the numbers of the group's keys is not written, and the older one there does not count any more: {why}"
                ),
                Err(stays) => crate::event!(
                    log::Level::Error,
                    "group_keys",
                    "one copy of the numbers of the group's keys is an old one, and it can be neither written ({why}) nor renamed ({stays}). Replace that disk before the other one"
                ),
            }
            behind.push(place.clone());
        }
        Ok(behind)
    }

    fn bytes(&self, kept: Kept) -> Result<Vec<u8>, String> {
        let mut bytes = LABEL.as_bytes().to_vec();
        match kept {
            Kept::NotNamed => bytes.push(NOT_NAMED),
            Kept::Numbers(pins) => {
                bytes.push(NUMBERS);
                bytes.extend_from_slice(&to_vec(&pins));
            }
        }
        let tag = self.tag(&bytes)?;
        bytes.extend_from_slice(&tag);
        Ok(bytes)
    }

    /// The tag over the number of this server and `body`: the file of server 2 does not count on server 3, also when both have one seed
    /// because a disk was copied.
    fn tag(&self, body: &[u8]) -> Result<[u8; TAG], String> {
        let data = [&self.me.to_be_bytes()[..], body].concat();
        let tag = self.seed.file_tag(LABEL, &data);
        tag.map_err(|why| why.to_string())
    }

    fn read_all(&self, before: Before) -> State {
        let lost = |why: String| State {
            known: Known::Lost(why),
            behind: Vec::new(),
        };
        let mut good = Vec::new();
        let mut bad = Vec::new();
        for place in &self.places {
            match self.read(place) {
                Ok(Some(kept)) => good.push((place, kept)),
                Ok(None) => {}
                Err(why) => bad.push(format!("{}: {why}", place.display())),
            }
        }
        for why in &bad {
            crate::event!(
                log::Level::Error,
                "group_keys",
                "a copy of the numbers of the group's keys does not count: {why}"
            );
        }
        let numbers = good.iter().filter_map(|(_, kept)| match kept {
            Kept::Numbers(pins) => Some(*pins),
            Kept::NotNamed => None,
        });
        let named = numbers.reduce(|so_far, pins| so_far.raised_to(&pins));
        let mut outdated = self.places.iter().map(|p| p.with_file_name(OUTDATED));
        let outdated = outdated.find(|p| p.try_exists().unwrap_or(true));
        let kept = match (named, bad.first(), outdated, good.first(), before) {
            (Some(pins), _, _, _, _) => Kept::Numbers(pins),
            // what stood in it may have been numbers
            (None, Some(why), _, _, _) => return lost(why.clone()),
            (None, None, Some(older), _, _) => {
                return lost(format!(
                    "the newest numbers were on a disk that is gone, and {} is older",
                    older.display()
                ))
            }
            (None, None, None, Some(_), _) => Kept::NotNamed,
            (None, None, None, None, Before::New) => Kept::NotNamed,
            (None, None, None, None, Before::Known) => {
                return lost(format!(
                    "the file {FILE} is gone, and this server was in the cluster before"
                ))
            }
        };
        for (place, _) in good.iter().filter(|(_, older)| *older != kept) {
            crate::event!(
                log::Level::Warn,
                "group_keys",
                "the copy of the numbers of the group's keys in {} is older than another one: that disk was away, or a backup came back",
                place.display()
            );
        }
        // every place has the newest from now on: a new disk, or a copy that was behind
        match self.write(kept) {
            Ok(behind) => State {
                known: Known::Kept(kept),
                behind,
            },
            Err(why) => lost(why.to_string()),
        }
    }

    /// One copy. None: there is no file in this place.
    fn read(&self, place: &Path) -> Result<Option<Kept>, String> {
        let bytes = match std::fs::metadata(place) {
            Ok(meta) if meta.len() > FILE_MAX => return Err("it is too long".into()),
            Ok(_) => std::fs::read(place).map_err(|why| why.to_string())?,
            Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(why) => return Err(why.to_string()),
        };
        let body = bytes.len().checked_sub(TAG);
        let (body, tag) = body
            .and_then(|at| bytes.split_at_checked(at))
            .ok_or("it is too short")?;
        if !ct_eq(&self.tag(body)?, tag) {
            return Err("this server did not write it".into());
        }
        let after = body.strip_prefix(LABEL.as_bytes());
        match after.and_then(<[u8]>::split_first) {
            Some((&NOT_NAMED, [])) => Ok(Some(Kept::NotNamed)),
            Some((&NUMBERS, pins)) => {
                let pins = from_slice::<KeyPins>(pins).map_err(|why| why.to_string())?;
                Ok(Some(Kept::Numbers(pins)))
            }
            Some(_) | None => Err("it has another form".into()),
        }
    }
}

/// Writes `bytes` as the file `place`. The error names the place.
fn put(place: &Path, bytes: &[u8]) -> Result<(), String> {
    let written = DurableFile::secret(place).replace(bytes);
    written.map_err(|why| format!("{}: {why}", place.display()))
}

#[cfg(test)]
#[path = "pins_test.rs"]
mod tests;
