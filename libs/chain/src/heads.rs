//! The two heads that the metadata group signs (planning/architecture.md section 5.9): how far the log of a
//! team goes, and how far the member list and the files of a space go.
//!
//! They are two types, because each says something that has no meaning for the other. The head of a team
//! says who is in the team now ([`TeamHead::state`]), the head of a space says which entry its files are at
//! ([`SpaceHead::log`]).

use core::cmp::Ordering;
use core::num::NonZeroU64;

use azlin_cbor::{Limits, Value};
use azlin_regbase::written::{case, case_of, fields, group, parts};
use azlin_regbase::{Beside, NotRead, OwnNumber, Place, Written};
use azlin_seams::{
    hash48, mutant, AccountId, ChainSeq, Domain, Hash48, RestoreEpoch, SpaceId, Stamp,
};

use crate::entry::{ChainId, Head};
use crate::fresh::Proven;
use crate::signed::{
    Document, DocumentRefusal, DocumentVerifier, NoDocument, Signed, SPACE_HEAD_V1, TEAM_HEAD_V1,
};
use crate::text;

/// The hash domain of the value of a head.
const HEAD_VALUE: &str = "azlin-sync-head-value-v1";

/// The hash of the value of a head, over the bytes as the server keeps them. The device names with it the head on which
/// it has built, and the value of a new head names the one that it replaces.
#[must_use]
pub fn head_value_hash(value: &[u8]) -> Hash48 {
    hash48(HEAD_VALUE, &[value])
}

/// What stands in front of the parts of [`list_times`].
const LIST_TIMES: &str = "azlin-list-times-v1";

/// One hash over the times of all entries of a team log or of a member list, up to the entry `seq`. `before` is the
/// value up to the entry before it, `None` for the first one. `at` is the time that the leader gave the entry.
///
/// Nobody who writes an entry signs the time at which it arrives, because the leader sets it. So the metadata group
/// signs this value in each head ([`TeamHead::times`], [`SpaceHead::times`]), and whoever reads the list works it out
/// again. Example: Anna took her old laptop out this morning. A server that somebody has broken into says that it was a
/// month ago, when the laptop still waited to be let in. With that time everything that Anna wrote on it since would
/// count for nobody. The value of the list with the wrong time is another one than the one in the head.
///
/// After a restore the list goes on from the value up to the last entry that is still there.
///
/// Implements planning/architecture.md section 5.9 (the leader's stamp of an entry).
///
/// Caller: [`crate::Tip::advance`], which a server and a device both go through for each entry.
#[must_use]
pub fn list_times(before: Option<&Hash48>, seq: ChainSeq, entry: &Hash48, at: Stamp) -> Hash48 {
    let before: &[u8] = before.map_or(&[], |hash| hash.as_bytes());
    hash48(
        LIST_TIMES,
        &[
            before,
            &seq.get().to_be_bytes(),
            entry.as_bytes(),
            &at.as_secs().to_be_bytes(),
        ],
    )
}

/// The head of the log of a team.
///
/// In the signed text the fields have the numbers 1 to 7: the account, the number, the hash and the restore
/// of the place, the state, the times of the entries, the time.
///
/// Implements planning/architecture.md section 5.9 (a device wraps a key only after it holds a head that the
/// metadata group signed at most 10 minutes before).
///
/// Caller: `Signed`; the answers of `team_log_get` and `member_get`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TeamHead {
    /// The account that the log belongs to.
    pub account: AccountId,
    /// The newest entry, and the newest restore of the metadata.
    pub place: Place,
    /// The root of the SHA-384 tree over the rows of now: the members, the devices and the groups as they
    /// are after the newest entry. Somebody who may not read the log gets one row and its way to this root.
    /// Example: a guest checks that the device of his host is still in the team.
    pub state: Hash48,
    /// The times of all entries up to the newest one, as [`list_times`] adds them up.
    pub times: Hash48,
    /// The leader's time when it was signed.
    pub signed: Stamp,
}

/// The head of a space: of its member list and of its files.
///
/// In the signed text the fields have the numbers 1 to 8: the account, the space, the number, the hash and
/// the restore of the place, the times of the entries, the files, the time.
///
/// Implements planning/architecture.md section 5.9 and section 5.13 (a head never goes backwards).
///
/// Caller: `Signed`; the answers of `space_chain_get` and `head_get`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SpaceHead {
    /// The account that the space belongs to.
    pub account: AccountId,
    /// The space.
    pub space: SpaceId,
    /// The newest entry of the member list, and the newest restore of the metadata.
    pub place: Place,
    /// The times of all entries of the member list up to the newest one, as [`list_times`] adds them up.
    pub times: Hash48,
    /// How far the files are.
    pub log: SpaceLog,
    /// The leader's time when it was signed.
    pub signed: Stamp,
}

/// How far the files of a space are.
///
/// `restores` is a number of this space and not of the metadata: it counts a restore of this one space too.
///
/// Implements planning/architecture.md section 5.13 (a head never goes backwards; the only way back is a
/// restore).
///
/// Caller: `SpaceHead`; the client, before it says "there is nothing yet".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SpaceLog {
    /// There is no entry. A new laptop begins with an empty folder only when a fresh signed head says so,
    /// because the word of one server could hide the files.
    ///
    /// The first entry of an empty space always gets the number 1, also in a space that a restore set back to
    /// empty. So this case names no number.
    Never {
        /// The newest restore of the space, 0 for none.
        restores: RestoreEpoch,
    },
    /// This is the newest entry.
    At {
        /// The entry.
        entry: LastEntry,
        /// The newest restore of the space, 0 for none.
        restores: RestoreEpoch,
    },
}

/// The newest entry of the files of a space.
///
/// Implements planning/architecture.md section 5.13 (the head of a space).
///
/// Caller: `SpaceLog::At`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LastEntry {
    /// The number that stands in the entry.
    pub number: NonZeroU64,
    /// The hash of the opened entry.
    pub hash: Hash48,
}

impl SpaceLog {
    /// The newest restore of the space, 0 for none.
    #[must_use]
    pub fn restores(&self) -> RestoreEpoch {
        match self {
            SpaceLog::Never { restores } | SpaceLog::At { restores, .. } => *restores,
        }
    }

    /// How these files lie to the ones that this device knows. The number of the restore is compared first.
    ///
    /// Between two restores a space never becomes empty again. So "there is no entry" is the state before every
    /// entry with the same number of the restore. Example: the telephone has seen entry 900, and a server says
    /// that the folder is empty. That is an older state, and the telephone keeps its own.
    #[must_use]
    pub fn beside(&self, known: &SpaceLog) -> Beside {
        match self.restores().cmp(&known.restores()) {
            Ordering::Less => return Beside::EarlierRestore,
            Ordering::Greater => return Beside::LaterRestore,
            Ordering::Equal => {}
        }
        match (self, known) {
            (SpaceLog::At { entry: here, .. }, SpaceLog::At { entry: there, .. }) => {
                match here.number.cmp(&there.number) {
                    Ordering::Less => Beside::Before,
                    Ordering::Greater => Beside::After,
                    Ordering::Equal if here.hash == there.hash => Beside::Same,
                    Ordering::Equal if mutant!("chain_files_other_hash_is_the_same") => {
                        Beside::Same
                    }
                    Ordering::Equal => Beside::OtherHash,
                }
            }
            (SpaceLog::At { .. }, SpaceLog::Never { .. }) => Beside::After,
            (SpaceLog::Never { .. }, SpaceLog::At { .. }) => Beside::Before,
            (SpaceLog::Never { .. }, SpaceLog::Never { .. }) => Beside::Same,
        }
    }

    /// The rules for its values.
    fn obeys(&self) -> Result<(), NoDocument> {
        match self {
            SpaceLog::Never { .. } => Ok(()),
            SpaceLog::At { entry, .. } => text::something(&entry.hash),
        }
    }
}

/// The three fields of a place, which stand among the others in a head.
fn place(seq: &Value, hash: &Value, restores: &Value) -> Result<Place, NotRead> {
    Ok(Place {
        seq: OwnNumber::from_value(seq)?.0,
        hash: Hash48::from_value(hash)?,
        restores: RestoreEpoch::from_value(restores)?,
    })
}

impl Document for TeamHead {
    const DOMAIN: Domain = TEAM_HEAD_V1;
    const LIMITS: Limits = text::SMALL;

    fn signed_at(&self) -> Stamp {
        self.signed
    }

    fn obeys(&self) -> Result<(), NoDocument> {
        text::something(&self.place.hash)?;
        text::something(&self.state)?;
        text::something(&self.times)
    }

    fn to_value(&self) -> Value {
        group([
            text::bytes(self.account.as_bytes()),
            OwnNumber(self.place.seq).to_value(),
            self.place.hash.to_value(),
            self.place.restores.to_value(),
            self.state.to_value(),
            self.times.to_value(),
            Value::Uint(self.signed.as_secs()),
        ])
    }

    fn from_value(value: &Value) -> Result<TeamHead, NoDocument> {
        let [account, seq, hash, restores, state, times, signed] = fields(value)?;
        Ok(TeamHead {
            account: AccountId::from_bytes(text::exactly(account)?),
            place: place(seq, hash, restores)?,
            state: Hash48::from_value(state)?,
            times: Hash48::from_value(times)?,
            signed: Stamp::from_secs(text::number(signed)?),
        })
    }
}

impl Document for SpaceHead {
    const DOMAIN: Domain = SPACE_HEAD_V1;
    const LIMITS: Limits = text::SMALL;

    fn signed_at(&self) -> Stamp {
        self.signed
    }

    fn obeys(&self) -> Result<(), NoDocument> {
        text::something(&self.place.hash)?;
        text::something(&self.times)?;
        self.log.obeys()
    }

    fn to_value(&self) -> Value {
        group([
            text::bytes(self.account.as_bytes()),
            self.space.to_value(),
            OwnNumber(self.place.seq).to_value(),
            self.place.hash.to_value(),
            self.place.restores.to_value(),
            self.times.to_value(),
            self.log.to_value(),
            Value::Uint(self.signed.as_secs()),
        ])
    }

    fn from_value(value: &Value) -> Result<SpaceHead, NoDocument> {
        let [account, space, seq, hash, restores, times, log, signed] = fields(value)?;
        Ok(SpaceHead {
            account: AccountId::from_bytes(text::exactly(account)?),
            space: SpaceId::from_value(space)?,
            place: place(seq, hash, restores)?,
            times: Hash48::from_value(times)?,
            log: SpaceLog::from_value(log)?,
            signed: Stamp::from_secs(text::number(signed)?),
        })
    }
}

/// `[1, restores]` or `[2, entry, restores]`.
impl Written for SpaceLog {
    fn to_value(&self) -> Value {
        match self {
            SpaceLog::Never { restores } => case(1, [restores.to_value()]),
            SpaceLog::At { entry, restores } => case(2, [entry.to_value(), restores.to_value()]),
        }
    }

    fn from_value(value: &Value) -> Result<SpaceLog, NotRead> {
        let (which, rest) = case_of(value)?;
        match which {
            1 => {
                let [restores] = parts(rest)?;
                Ok(SpaceLog::Never {
                    restores: RestoreEpoch::from_value(restores)?,
                })
            }
            2 => {
                let [entry, restores] = parts(rest)?;
                Ok(SpaceLog::At {
                    entry: LastEntry::from_value(entry)?,
                    restores: RestoreEpoch::from_value(restores)?,
                })
            }
            _ => Err(NotRead::UnknownCase),
        }
    }
}

impl Written for LastEntry {
    fn to_value(&self) -> Value {
        group([Value::Uint(self.number.get()), self.hash.to_value()])
    }

    fn from_value(value: &Value) -> Result<LastEntry, NotRead> {
        let [number, hash] = fields(value)?;
        Ok(LastEntry {
            number: text::counted(number)?,
            hash: Hash48::from_value(hash)?,
        })
    }
}

impl TeamHead {
    /// The log that it is the head of.
    #[must_use]
    pub fn chain(&self) -> ChainId {
        ChainId::team_log(self.account)
    }

    /// The newest entry.
    #[must_use]
    pub fn head(&self) -> Head {
        head(self.chain(), &self.place)
    }
}

impl SpaceHead {
    /// The member list that it is the head of.
    #[must_use]
    pub fn chain(&self) -> ChainId {
        ChainId::space(self.space)
    }

    /// The newest entry of the member list.
    #[must_use]
    pub fn head(&self) -> Head {
        head(self.chain(), &self.place)
    }
}

fn head(chain: ChainId, place: &Place) -> Head {
    Head {
        chain,
        seq: place.seq,
        hash: place.hash,
    }
}

impl Signed<TeamHead> {
    /// What it says, when the metadata group signed it for this account. Whether it is new enough is
    /// [`Proven::fresh`], and whether it lies behind what this device remembers is [`crate::HeadPin::offer_team`].
    ///
    /// # Errors
    ///
    /// [`DocumentRefusal`].
    pub fn check(
        &self,
        account: AccountId,
        by: DocumentVerifier<'_>,
    ) -> Result<Proven<'_, TeamHead>, DocumentRefusal> {
        let says = self.told();
        if says.account != account {
            return Err(DocumentRefusal::OtherList);
        }
        by.of_account(&account, self)?;
        Ok(Proven::of(says))
    }
}

impl Signed<SpaceHead> {
    /// What it says, when the metadata group signed it for this space of this account, see
    /// [`Signed::<TeamHead>::check`].
    ///
    /// # Errors
    ///
    /// [`DocumentRefusal`].
    pub fn check(
        &self,
        account: AccountId,
        space: SpaceId,
        by: DocumentVerifier<'_>,
    ) -> Result<Proven<'_, SpaceHead>, DocumentRefusal> {
        let says = self.told();
        if says.account != account || says.space != space {
            return Err(DocumentRefusal::OtherList);
        }
        by.of_account(&account, self)?;
        Ok(Proven::of(says))
    }
}
