//! The two heads that the metadata group signs (planning/architecture.md section 5.9): how far the log of a
//! team goes, and how far the member list and the files of a space go.
//!
//! They are two types, because each says something that has no meaning for the other. The head of a team
//! says who is in the team now ([`TeamHead::state`]), the head of a space says which entry its files are at
//! ([`SpaceHead::log`]).

use core::num::NonZeroU64;

use azlin_cbor::Value;
use azlin_regbase::written::{case, case_of, fields, group, parts};
use azlin_regbase::{NotRead, Place, Written};
use azlin_seams::{AccountId, ChainSeq, Domain, Hash48, RestoreEpoch, SpaceId, Span, Stamp};

use crate::entry::{ChainId, Head};
use crate::signed::{
    Document, DocumentRefusal, DocumentVerifier, NoDocument, Signed, SPACE_HEAD_V1, TEAM_HEAD_V1,
};
use crate::text;

/// How old a signed head may be when somebody decides something by it, for example gives a key to a member.
///
/// Implements planning/architecture.md section 5.9 (a head that the metadata group signed at most 10 minutes
/// before).
///
/// Caller: `HeadAge::of`.
pub const HEAD_AGE_MOST: Span = Span::minutes(10);

/// Whether a signed head is new enough to decide by it.
///
/// Implements planning/architecture.md section 5.9 (at most 10 minutes before).
///
/// Caller: the client, before it wraps a key or believes "there is nothing yet".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HeadAge {
    /// It was signed at most [`HEAD_AGE_MOST`] before.
    Fresh,
    /// It is older. That proves no lie: an answer can be held up on its way. The device asks again.
    TooOld {
        /// How old it is.
        by: Span,
    },
}

impl HeadAge {
    /// The age of a head that was signed at `signed`, when it is `now`. `now` is a time that a metadata group
    /// signed ([`crate::TimeAnswer::check`]), or later by a clock that only runs forward, and never the clock on
    /// the wall of the computer. A head that was signed after `now` is fresh: `now` is an old answer then.
    #[must_use]
    pub fn of(signed: Stamp, now: Stamp) -> HeadAge {
        match now.elapsed_since(signed) {
            Some(by) if by > HEAD_AGE_MOST => HeadAge::TooOld { by },
            Some(_) | None => HeadAge::Fresh,
        }
    }
}

/// The head of the log of a team.
///
/// In the signed text the fields have the numbers 1 to 6: the account, the number, the hash and the restore
/// of the place, the state, the time.
///
/// Implements planning/architecture.md section 5.9 (a device wraps a key only after it holds a head that the
/// metadata group signed at most 10 minutes before).
///
/// Caller: `Signed`, `DocumentVerifier::verify_team_head`; the answers of `team_log_get` and `member_get`.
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
    /// The leader's time when it was signed.
    pub signed: Stamp,
}

/// The head of a space: of its member list and of its files.
///
/// In the signed text the fields have the numbers 1 to 7: the account, the space, the number, the hash and
/// the restore of the place, the files, the time.
///
/// Implements planning/architecture.md section 5.9 and section 5.13 (a head never goes backwards).
///
/// Caller: `Signed`, `DocumentVerifier::verify_space_head`; the answers of `space_chain_get` and `head_get`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SpaceHead {
    /// The account that the space belongs to.
    pub account: AccountId,
    /// The space.
    pub space: SpaceId,
    /// The newest entry of the member list, and the newest restore of the metadata.
    pub place: Place,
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
    Never {
        /// The number that the next entry gets. It is above 1 for a space that a restore set back to
        /// empty: the numbers go on.
        next: NonZeroU64,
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

/// The three fields of a place, which stand among the others in a head.
fn place(seq: &Value, hash: &Value, restores: &Value) -> Result<Place, NotRead> {
    Ok(Place {
        seq: ChainSeq::from_value(seq)?,
        hash: text::hash(hash)?,
        restores: RestoreEpoch::from_value(restores)?,
    })
}

impl Document for TeamHead {
    const DOMAIN: Domain = TEAM_HEAD_V1;

    fn text(&self) -> Result<Vec<u8>, NoDocument> {
        let value = group([
            text::bytes(self.account.as_bytes()),
            self.place.seq.to_value(),
            self.place.hash.to_value(),
            self.place.restores.to_value(),
            self.state.to_value(),
            Value::Uint(self.signed.as_secs()),
        ]);
        text::write(&value, &text::SMALL)
    }

    fn read(text: &[u8]) -> Result<TeamHead, NoDocument> {
        let value = text::read(text, &text::SMALL)?;
        let [account, seq, hash, restores, state, signed] = fields(&value)?;
        Ok(TeamHead {
            account: AccountId::from_bytes(text::exactly(account)?),
            place: place(seq, hash, restores)?,
            state: text::hash(state)?,
            signed: Stamp::from_secs(text::number(signed)?),
        })
    }
}

impl Document for SpaceHead {
    const DOMAIN: Domain = SPACE_HEAD_V1;

    fn text(&self) -> Result<Vec<u8>, NoDocument> {
        let value = group([
            text::bytes(self.account.as_bytes()),
            self.space.to_value(),
            self.place.seq.to_value(),
            self.place.hash.to_value(),
            self.place.restores.to_value(),
            self.log.to_value(),
            Value::Uint(self.signed.as_secs()),
        ]);
        text::write(&value, &text::SMALL)
    }

    fn read(text: &[u8]) -> Result<SpaceHead, NoDocument> {
        let value = text::read(text, &text::SMALL)?;
        let [account, space, seq, hash, restores, log, signed] = fields(&value)?;
        Ok(SpaceHead {
            account: AccountId::from_bytes(text::exactly(account)?),
            space: SpaceId::from_value(space)?,
            place: place(seq, hash, restores)?,
            log: SpaceLog::from_value(log)?,
            signed: Stamp::from_secs(text::number(signed)?),
        })
    }
}

/// `[1, next, restores]` or `[2, entry, restores]`.
impl Written for SpaceLog {
    fn to_value(&self) -> Value {
        match self {
            SpaceLog::Never { next, restores } => {
                case(1, [Value::Uint(next.get()), restores.to_value()])
            }
            SpaceLog::At { entry, restores } => case(2, [entry.to_value(), restores.to_value()]),
        }
    }

    fn from_value(value: &Value) -> Result<SpaceLog, NotRead> {
        let (which, rest) = case_of(value)?;
        let [first, restores] = parts(rest)?;
        let restores = RestoreEpoch::from_value(restores)?;
        match which {
            1 => Ok(SpaceLog::Never {
                next: text::counted(first)?,
                restores,
            }),
            2 => Ok(SpaceLog::At {
                entry: LastEntry::from_value(first)?,
                restores,
            }),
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
            hash: text::hash(hash)?,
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
    /// [`HeadAge::of`], and whether it lies behind what this device remembers is [`crate::HeadPin::offer_team`].
    ///
    /// # Errors
    ///
    /// [`DocumentRefusal`].
    pub fn check(
        &self,
        account: AccountId,
        by: &dyn DocumentVerifier,
    ) -> Result<&TeamHead, DocumentRefusal> {
        if self.says.account != account {
            return Err(DocumentRefusal::OtherList);
        }
        by.verify_team_head(self)
            .map_err(DocumentRefusal::BadSignature)?;
        Ok(&self.says)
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
        by: &dyn DocumentVerifier,
    ) -> Result<&SpaceHead, DocumentRefusal> {
        if self.says.account != account || self.says.space != space {
            return Err(DocumentRefusal::OtherList);
        }
        by.verify_space_head(self)
            .map_err(DocumentRefusal::BadSignature)?;
        Ok(&self.says)
    }
}
