//! The bytes of the orders about files and logs, and of their answers.

use azlin_content::PackName;
use azlin_regbase::{AccountId, Again, LeaderTime, SpaceId};
use azlin_seams::{Hash48, RestoreEpoch};
use azlin_wire::ids::HeadNumber;
use azlin_wire::verbs as wire;
use azlin_wire::verbs::{
    Deletions, NewHead, Outcomes, Record, RestoreAsOfAnswer, Returns, SignedRestore,
};

use super::refused::{BadRecord, HeadIs, NoSync, NotHis};
use super::{
    Appended, FilesAreBack, GivenOrder, HeadBy, HeadDone, HeadSet, LogAppend, OrderDone, OrderSays,
    OrderWay, PackRead, RestoreAsOf, SyncCmd, SyncReply, SyncSwept,
};
use crate::canon::{Canon, Reader, Writer};
use crate::error::CanonError;
use crate::sync_rows::{get_head_place, get_place, put_head_place, put_place, Sum};

/// The longest value of a head that is read. The message that brought it is no longer.
const VALUE_MOST: usize = azlin_wire::limits::HEAD_MOST as usize;

messages_in_bytes! {
    Deletions, NewHead, Outcomes, Record, RestoreAsOfAnswer, Returns, SignedRestore,
    wire::HeadSet, wire::LogAppend, wire::RestoreAsOf,
}

// ---- the orders ----

variants_in_bytes! { SyncCmd {
    1 => HeadSet(set),
    2 => LogAppend(append),
    3 => Order(order),
    4 => RestoreAsOf(restore),
    5 => FilesBack(said),
} }

fields_in_bytes! { HeadSet { account, by, ask, new } }

fields_in_bytes! { HeadBy { account, member, device } }

fields_in_bytes! { LogAppend { account, ask, record, pack } }

fields_in_bytes! { RestoreAsOf { account, ask, record } }

variants_in_bytes! { OrderWay {
    1 => Delete,
    2 => Back,
    3 => Lock,
    4 => Hold,
} }

impl Canon for GivenOrder {
    fn put(&self, w: &mut Writer) {
        self.account.put(w);
        w.raw(self.space.as_bytes());
        self.way.put(w);
        self.record.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<GivenOrder, CanonError> {
        Ok(GivenOrder {
            account: AccountId::get(r)?,
            space: SpaceId::from_bytes(r.array::<16>()?),
            way: OrderWay::get(r)?,
            record: Record::get(r)?,
        })
    }
}

impl Canon for FilesAreBack {
    fn put(&self, w: &mut Writer) {
        self.account.put(w);
        w.raw(self.space.as_bytes());
        self.restore.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<FilesAreBack, CanonError> {
        Ok(FilesAreBack {
            account: AccountId::get(r)?,
            space: SpaceId::from_bytes(r.array::<16>()?),
            restore: <RestoreEpoch as Canon>::get(r)?,
        })
    }
}

impl Canon for PackRead {
    fn put(&self, w: &mut Writer) {
        w.raw(self.hash.as_bytes());
        self.sum.put(w);
        self.of_the_older.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<PackRead, CanonError> {
        Ok(PackRead {
            hash: PackName::from_bytes(r.array::<32>()?),
            sum: Sum::get(r)?,
            of_the_older: Sum::get(r)?,
        })
    }
}

// ---- the answers ----

variants_in_bytes! { SyncReply {
    1 => Head(done),
    2 => Appended(appended),
    3 => Ordered(done),
    4 => Restored(answer),
    5 => No(why),
    6 => GoesOn,
    7 => FilesBack,
} }

variants_in_bytes! { OrderSays {
    1 => Deleted(outcomes),
    2 => Returned(outcomes),
    3 => Ordered(outcomes),
} }

fn put_again(w: &mut Writer, again: Again) {
    w.u8(match again {
        Again::Now => 1,
        Again::Already => 2,
    });
}

fn get_again(r: &mut Reader<'_>) -> Result<Again, CanonError> {
    match r.u8()? {
        1 => Ok(Again::Now),
        2 => Ok(Again::Already),
        _ => Err(CanonError::BadTag("Again")),
    }
}

impl Canon for HeadDone {
    fn put(&self, w: &mut Writer) {
        put_again(w, self.again);
        put_head_place(w, &self.at);
    }

    fn get(r: &mut Reader<'_>) -> Result<HeadDone, CanonError> {
        Ok(HeadDone {
            again: get_again(r)?,
            at: get_head_place(r)?,
        })
    }
}

impl Canon for Appended {
    fn put(&self, w: &mut Writer) {
        put_again(w, self.again);
        put_place(w, &self.place);
        self.time.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<Appended, CanonError> {
        Ok(Appended {
            again: get_again(r)?,
            place: get_place(r)?,
            time: LeaderTime::get(r)?,
        })
    }
}

impl Canon for OrderDone {
    fn put(&self, w: &mut Writer) {
        put_again(w, self.again);
        self.says.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<OrderDone, CanonError> {
        Ok(OrderDone {
            again: get_again(r)?,
            says: OrderSays::get(r)?,
        })
    }
}

// ---- the refusals ----

variants_in_bytes! { NoSync {
    1 => NoSpace,
    2 => OtherHead(head),
    3 => OtherKey { newest },
    4 => MissingObjects(names),
    5 => BadHead,
    6 => OldPlaces(places),
    7 => NotHis(why),
    8 => Record(why),
    9 => LogsFull { used, most },
    10 => TooManyLogs,
    11 => Account(says),
    12 => NoSuchHead,
    13 => NoSuchRestore,
    14 => OtherRestore { newest },
    15 => BadRestore,
    16 => LogsOfOne { used, most },
    17 => TooManyHeads { wait },
    18 => BeingSetBack { wait },
    19 => TimeNotAgreed,
    20 => OnTheWay,
} }

variants_in_bytes! { NotHis {
    1 => Stranger,
    2 => Role,
    3 => Signature,
    4 => NoPerson,
} }

variants_in_bytes! { BadRecord {
    1 => Text,
    2 => OtherLog,
    3 => OtherMessage,
    4 => NoSuchPlace,
    5 => ByTheGroup,
    6 => Pack,
    7 => LockTime,
} }

impl Canon for HeadIs {
    fn put(&self, w: &mut Writer) {
        self.restores.put(w);
        self.at.map(|(number, hash)| (number.get(), hash)).put(w);
        w.blob(&self.value);
    }

    fn get(r: &mut Reader<'_>) -> Result<HeadIs, CanonError> {
        const NO_NUMBER: CanonError = CanonError::BadValue("HeadNumber");
        let restores = <RestoreEpoch as Canon>::get(r)?;
        let at = match Option::<(u64, Hash48)>::get(r)? {
            None => None,
            Some((number, hash)) => Some((HeadNumber::new(number).ok_or(NO_NUMBER)?, hash)),
        };
        Ok(HeadIs {
            restores,
            at,
            value: r.blob(VALUE_MOST)?.to_vec(),
        })
    }
}

// ---- the regular work ----

fields_in_bytes! { SyncSwept { heads, objects, orders, without_effect, records, later, lost } }

#[cfg(test)]
#[path = "bytes_test.rs"]
mod tests;
