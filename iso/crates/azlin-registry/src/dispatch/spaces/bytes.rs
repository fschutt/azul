//! The bytes of the orders about member lists, and of their answers.

use azlin_regbase::{Again, LeaderTime};
use azlin_seams::{ChainSeq, Hash48};
use azlin_wire::refuse::LogNames;
use azlin_wire::verbs::{NewWraps, SpaceChange, WhyUnsound, WrapsAdded};

use super::keys::KeyRefused;
use super::sealed::Unsound;
use super::sent::NotAnEntry;
use super::{Added, ListSays, Message, NewKeys, Refused, Sent, SpacesCmd, SpacesReply};
use crate::apply::TimeNotAgreed;
use crate::canon::{Canon, Reader, Writer};
use crate::dispatch::sync::shares::SpacesFull;
use crate::error::CanonError;

messages_in_bytes! { SpaceChange, NewWraps, WrapsAdded, LogNames }

fields_in_bytes! { Sent { message, account, space, change } }

fields_in_bytes! { NewKeys { account, member, device, keys } }

variants_in_bytes! { SpacesCmd {
    1 => Change(sent),
    2 => KeysAdd(new),
} }

variants_in_bytes! { Message {
    1 => SpaceCreate,
    2 => SpaceKeyRotate,
    3 => SpaceHistorySet,
    4 => GrantSet,
    5 => GrantRevoke,
    6 => RetentionSet,
    7 => RequestCreate,
    8 => RequestRevoke,
} }

variants_in_bytes! { SpacesReply {
    1 => Added(added),
    2 => Refused(why),
    3 => Keys(added),
} }

impl Canon for Added {
    fn put(&self, w: &mut Writer) {
        w.u64(self.seq.get());
        self.hash.put(w);
        self.time.put(w);
        w.u8(match self.again {
            Again::Now => 1,
            Again::Already => 2,
        });
    }

    fn get(r: &mut Reader<'_>) -> Result<Added, CanonError> {
        Ok(Added {
            seq: ChainSeq::new(r.u64()?),
            hash: Hash48::get(r)?,
            time: LeaderTime::get(r)?,
            again: match r.u8()? {
                1 => Again::Now,
                2 => Again::Already,
                _ => return Err(CanonError::BadTag("Again")),
            },
        })
    }
}

impl Canon for Refused {
    fn put(&self, w: &mut Writer) {
        match self {
            Refused::NotAnEntry(NotAnEntry::Text) => w.u8(1),
            Refused::NotAnEntry(NotAnEntry::SignedByAWayBack) => w.u8(2),
            Refused::OtherSpace => w.u8(3),
            Refused::OtherMessage => w.u8(4),
            Refused::NumberTaken => w.u8(5),
            Refused::NoSpace => w.u8(6),
            Refused::NotNewest { seq, hash } => {
                w.u8(7);
                w.u64(seq.get());
                hash.put(w);
            }
            Refused::ReadOn(places) => {
                w.u8(8);
                places.put(w);
            }
            Refused::OtherAccount => w.u8(9),
            Refused::NotAFamily => w.u8(10),
            Refused::NoTeam => w.u8(11),
            Refused::TablesNotTaken => w.u8(12),
            Refused::List(says) => {
                w.u8(13);
                says.put(w);
            }
            Refused::NamesOldFiles(head) => {
                w.u8(14);
                head.put(w);
            }
            Refused::WriterNotKnown => w.u8(15),
            Refused::Key(why) => {
                w.u8(16);
                why.put(w);
            }
            Refused::Ends(logs) => {
                w.u8(17);
                logs.put(w);
            }
            Refused::Account(says) => {
                w.u8(18);
                says.put(w);
            }
            Refused::TimeNotAgreed(TimeNotAgreed) => w.u8(19),
            Refused::SpacesFull(SpacesFull::OfOne) => w.u8(20),
            Refused::SpacesFull(SpacesFull::OfAll) => w.u8(21),
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<Refused, CanonError> {
        Ok(match r.u8()? {
            1 => Refused::NotAnEntry(NotAnEntry::Text),
            2 => Refused::NotAnEntry(NotAnEntry::SignedByAWayBack),
            3 => Refused::OtherSpace,
            4 => Refused::OtherMessage,
            5 => Refused::NumberTaken,
            6 => Refused::NoSpace,
            7 => Refused::NotNewest {
                seq: ChainSeq::new(r.u64()?),
                hash: Hash48::get(r)?,
            },
            8 => Refused::ReadOn(Canon::get(r)?),
            9 => Refused::OtherAccount,
            10 => Refused::NotAFamily,
            11 => Refused::NoTeam,
            12 => Refused::TablesNotTaken,
            13 => Refused::List(ListSays::get(r)?),
            14 => Refused::NamesOldFiles(Canon::get(r)?),
            15 => Refused::WriterNotKnown,
            16 => Refused::Key(KeyRefused::get(r)?),
            17 => Refused::Ends(Canon::get(r)?),
            18 => Refused::Account(Canon::get(r)?),
            19 => Refused::TimeNotAgreed(TimeNotAgreed),
            20 => Refused::SpacesFull(SpacesFull::OfOne),
            21 => Refused::SpacesFull(SpacesFull::OfAll),
            _ => return Err(CanonError::BadTag("Refused")),
        })
    }
}

variants_in_bytes! { ListSays {
    1 => NoEntry,
    2 => Signature,
    3 => Role,
    4 => Quorum,
    5 => NoPasskey,
    6 => Policy,
    7 => NoSuchPerson,
    8 => LastManager,
    9 => Full,
    10 => Archived,
    11 => NotKnown,
} }

variants_in_bytes! { KeyRefused {
    1 => NotThere { space, to, place },
    2 => NotNeeded { epoch },
    3 => OfSomethingElse { epoch },
    4 => NoPublicKey(to),
    5 => NotAnyMore(to),
    6 => Envelope(why),
    7 => NobodyOpens { epoch },
} }

fields_in_bytes! { Unsound { epoch, why } }

variants_in_bytes! { WhyUnsound {
    1 => Suite,
    2 => Recipient,
    3 => Context,
    4 => Signer,
    5 => Signature,
} }

#[cfg(test)]
#[path = "bytes_test.rs"]
mod tests;
