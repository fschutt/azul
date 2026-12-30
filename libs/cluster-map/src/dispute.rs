//! Two valid maps with one number: an error of the operator, or a stolen map key. A reader cannot say which of them counts, so neither
//! wins by itself.
//!
//! **What a server does.** It keeps the map it has, takes no later one and deletes nothing, until the root key says which map counts. It
//! writes the dispute down beside the map ([`crate::sign::MapMemory`]), so a restart does not end it, and neither does a row that has
//! gone from the database. Only maps with a good signature open one, else anybody who writes the database could stop the cluster.
//!
//! **How a server meets it.** It holds 2 and
//!
//! - the database lists 2': the row was replaced;
//! - the database lists 3', which names 2' as the one before it, and 2' itself is not there;
//! - it holds 3, and the newest one listed is 2': the database was set back, and somebody signed a new map there. The server knows it
//!   only for the number right below its own, whose hash stands in its map. Further below it says no more than that the map is old. So it
//!   does when its own map 3 has settled a dispute: then 2' may be the map that lost, and somebody put its row back.
//!
//! **What ends it.** A later map with a word of the root key ([`RootKey::settle`]). The word names each disputed number with the hash
//! that counts, and it names the map it belongs to:
//!
//! ```text
//! epoch 1 -> 2  -> 3
//!         -> 2' -> 3'      4, with the word "2 is <hash of 2>, 3 is <hash of 3>"
//! ```
//!
//! Every server takes map 4, also one that holds 3': nobody goes back to an older number. On a server that holds 2 or 3 map 4 may change
//! only what every next map may. On one that holds 3' it counts against what 3' said, e.g. a server that somebody removed there is back:
//! the root key says that 3' never counted. Two things hold there too, for the sake of the data: no disk that holds pieces is
//! emptied, and the formats do not go back.
//!
//! The word names every number of the history that counts, from the first disputed one on: here 2 and 3. Any other map from 2 on has lost.
//!
//! It also says from when to when the dispute was open ([`Pause`]). No time runs out in between: a file with three days left in the trash
//! still has them afterwards. The times stand in the signed word because every server must count the same ones, also one that was
//! off all the while. A server believes them up to the time at which it takes the map.
//!
//! The root key and not the map key: the map key has signed both maps, so it may be the thing that was stolen.

use std::collections::{BTreeMap, BTreeSet};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};

use crate::keys::{MapTrust, PublicKeys, Purpose, RootKey};
use crate::map::MapError;
use crate::names::MapHash;
use crate::sign::{short, MapRow};

/// So many maps of one number are remembered. More say nothing new, and the list lies on every server.
const MOST_HASHES: usize = 64;

/// A word longer than this is not looked at. The keys and the signature take about 14,000 bytes.
const MAX_WORD: usize = 64 * 1024;

/// A number that two or more valid maps have, and nobody with the right to do so has said which one counts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dispute {
    pub epoch: u64,
    /// When this reader first saw two of them, unix seconds by its own clock. While a dispute is open no time runs out, e.g. for a file
    /// in the trash.
    pub since: i64,
    /// The maps with this number that this reader has seen.
    pub hashes: BTreeSet<MapHash>,
}

impl std::fmt::Display for Dispute {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} signed maps have the number {} (",
            self.hashes.len(),
            self.epoch
        )?;
        for (i, hash) in self.hashes.iter().enumerate() {
            let comma = if i == 0 { "" } else { ", " };
            write!(f, "{comma}{}", short(&hash.to_string()))?;
        }
        write!(f, ")")
    }
}

impl Dispute {
    /// Adds what was seen for `epoch` to an open dispute about it, or opens one. A dispute about another number stays as it is: the
    /// first one stops everything already.
    pub(crate) fn note(open: &mut Option<Dispute>, epoch: u64, hashes: &[MapHash], now: i64) {
        let dispute = open.get_or_insert_with(|| Dispute {
            epoch,
            since: now,
            hashes: BTreeSet::new(),
        });
        if dispute.epoch != epoch {
            return;
        }
        for hash in hashes {
            if dispute.hashes.len() < MOST_HASHES {
                dispute.hashes.insert(*hash);
            }
        }
    }
}

/// From when to when a dispute was open, unix seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pause {
    pub from: i64,
    pub until: i64,
}

/// The longest pause that the root key signs, a leap year.
pub const LONGEST_PAUSE_SECS: i64 = 366 * 86_400;

impl Pause {
    /// The part of it that lies before `now`. The word was signed with the operator's clock, and one that is a month ahead must not
    /// keep the trash for a month longer.
    #[must_use]
    pub(crate) fn before(self, now: i64) -> Pause {
        Pause {
            from: self.from.min(now),
            until: self.until.min(now),
        }
    }

    fn check(self) -> Result<Pause, MapError> {
        let secs = self.until.saturating_sub(self.from);
        if self.from > 0 && (0..=LONGEST_PAUSE_SECS).contains(&secs) {
            Ok(self)
        } else {
            Err(MapError::Invalid(format!(
                "a dispute that was open from {} to {} (unix seconds): it ends after it begins, and within a year",
                self.from, self.until
            )))
        }
    }
}

/// The word of the root key, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settlement {
    counts: BTreeMap<u64, MapHash>,
    pause: Pause,
}

impl Settlement {
    /// Whether it ends `dispute`: it names this number, and one of the maps that were seen for it. A word about another number or about
    /// a map that nobody has seen here says nothing about this dispute.
    ///
    /// Or the history that counts has no map with this number, because it left the other one below it: there are 3 and 3' on top of 2, and
    /// 2' is the one that counts. The word names 2' and no 3, so none of the two counts.
    #[must_use]
    pub fn ends(&self, dispute: &Dispute) -> bool {
        match self.counts.get(&dispute.epoch) {
            Some(hash) => dispute.hashes.contains(hash),
            None => self
                .counts
                .first_key_value()
                .is_some_and(|(first, _)| *first < dispute.epoch),
        }
    }

    /// How long the dispute was open.
    #[must_use]
    pub const fn pause(&self) -> Pause {
        self.pause
    }

    /// Whether the map `hash` with the number `epoch` is one that does not count: it lies at or above the first number that the word
    /// names, and the word does not name it.
    #[must_use]
    pub fn lost(&self, epoch: u64, hash: &MapHash) -> bool {
        self.counts
            .first_key_value()
            .is_some_and(|(first, _)| epoch >= *first && self.counts.get(&epoch) != Some(hash))
    }

    /// Reads the word in `row`; `None` when the row has none, as nearly every row.
    ///
    /// # Errors
    /// There is one, and it is not a word of the cluster's root key about this map.
    pub(crate) fn of(trust: &MapTrust, row: &MapRow) -> Result<Option<Settlement>, NoWord> {
        let Some(text) = row.word() else {
            return Ok(None);
        };
        if text.len() > MAX_WORD {
            return Err(NoWord::Unreadable);
        }
        let bytes = STANDARD.decode(text).map_err(|_| NoWord::Unreadable)?;
        let signed: Signed = serde_json::from_slice(&bytes).map_err(|_| NoWord::Unreadable)?;
        if trust.root() != Some(&signed.root.root_id()) {
            return Err(NoWord::OtherRoot);
        }
        signed
            .root
            .verify(Purpose::Settle, signed.word.as_bytes(), &signed.sig)
            .map_err(|_| NoWord::BadSignature)?;
        let word: Word = serde_json::from_str(&signed.word).map_err(|_| NoWord::Unreadable)?;
        if word.cluster != row.cluster || word.epoch != row.epoch || word.map != row.hash_of_body()
        {
            return Err(NoWord::OtherMap);
        }
        Ok(Some(Settlement {
            counts: word.counts,
            pause: word.pause,
        }))
    }
}

/// Why the word in a row does not count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum NoWord {
    #[error("it cannot be read")]
    Unreadable,
    #[error("another root key signed it")]
    OtherRoot,
    #[error("the signature of the root key does not hold")]
    BadSignature,
    #[error("it belongs to another map")]
    OtherMap,
}

/// What the root key signs.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Word {
    cluster: String,
    /// The map that this word belongs to.
    epoch: u64,
    map: MapHash,
    /// Each disputed number with the map that counts.
    counts: BTreeMap<u64, MapHash>,
    pause: Pause,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Signed {
    /// The text of a [`Word`], as it was signed.
    word: String,
    root: PublicKeys,
    sig: String,
}

impl RootKey {
    /// `row`, a signed map, with the root's word that it settles the numbers in `counts`: those of the history that counts, from the
    /// first disputed one on. A word that the row had before is replaced.
    ///
    /// # Errors
    /// `counts` is empty or names a number that is not below the map's, `pause` ends before it begins or is longer than
    /// [`LONGEST_PAUSE_SECS`], the map is of another root, or the random source fails.
    pub fn settle(
        &self,
        row: &MapRow,
        counts: BTreeMap<u64, MapHash>,
        pause: Pause,
    ) -> Result<MapRow, MapError> {
        let pause = pause.check()?;
        let invalid = |why: &str| MapError::Invalid(why.to_string());
        if row.parse()?.root != self.id() {
            return Err(invalid("the map names another root key"));
        }
        let (over_map, over_seeds) = row
            .signatures()
            .ok_or_else(|| invalid("the map is not signed"))?;
        match counts.last_key_value() {
            Some((newest, _)) if *newest < row.epoch => {}
            Some(_) => return Err(invalid("a map settles only numbers below its own")),
            None => return Err(invalid("the word names no number")),
        }
        let written = |e: serde_json::Error| MapError::Invalid(e.to_string());
        let word = serde_json::to_string(&Word {
            cluster: row.cluster.clone(),
            epoch: row.epoch,
            map: row.hash_of_body(),
            counts,
            pause,
        })
        .map_err(written)?;
        let sig = self
            .sign_settlement(&word)
            .map_err(|e| MapError::Invalid(format!("it cannot be signed: {e}")))?;
        let signed = Signed {
            word,
            root: self.public().clone(),
            sig,
        };
        let word = STANDARD.encode(serde_json::to_vec(&signed).map_err(written)?);
        if word.len() > MAX_WORD {
            return Err(invalid("it names too many numbers"));
        }
        Ok(MapRow {
            sig: format!("{over_map}.{over_seeds}.{word}"),
            ..row.clone()
        })
    }
}
