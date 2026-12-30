//! The bytes of the orders about member lists, and of their answers.

use azlin_regbase::{Again, LeaderTime};
use azlin_seams::{ChainSeq, Hash48};
use azlin_wire::refuse::LogNames;
use azlin_wire::verbs::{SpaceChange, WhyUnsound};

use super::keys::KeyRefused;
use super::sealed::Unsound;
use super::sent::NotAnEntry;
use super::{Added, ListSays, Refused, Sent, SpacesCmd, SpacesReply};
use crate::canon::{Canon, Reader, Writer};
use crate::error::CanonError;

messages_in_bytes! { SpaceChange, LogNames }

fields_in_bytes! { Sent { account, space, change } }

variants_in_bytes! { SpacesCmd {
    1 => Create(sent),
    2 => KeyRotate(sent),
    3 => HistorySet(sent),
    4 => GrantSet(sent),
    5 => GrantRevoke(sent),
    6 => RetentionSet(sent),
    7 => RequestCreate(sent),
    8 => RequestRevoke(sent),
} }

variants_in_bytes! { SpacesReply {
    1 => Added(added),
    2 => Refused(why),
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
    1 => NoneFor { to, epoch },
    2 => NoLink { of },
    3 => NotNeeded { epoch },
    4 => OfSomethingElse { epoch },
    5 => NoPublicKey(to),
    6 => NoAddressFor(to),
    7 => NotAnyMore(to),
    8 => Envelope(why),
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
