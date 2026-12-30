//! The orders and the answers come out of their bytes as they went in. The tests of the orders send each one through its bytes as well (`Bed::gives`),
//! so here are the refusals, the shortened texts, and the numbers of the variants.

use std::fmt::Debug;

use azlin_content::pack::{pack_id, pack_name};
use azlin_contract::ReadOnlyWhy;
use azlin_regbase::{ObjectName, Place, RecordNumber, RecordPlace};
use azlin_seams::{ByteCount, ChainSeq, Epoch, Span};
use azlin_sync_node::Order;
use azlin_wire::ids::HeadHash;

use super::super::bed::{Bed, Who, With};
use super::*;
use crate::check::{AccountSays, Places};
use crate::sync_rows::HeadPlace;

fn written(value: &impl Canon) -> Vec<u8> {
    let mut w = Writer::new();
    value.put(&mut w);
    w.into_bytes()
}

fn read<T: Canon>(bytes: &[u8]) -> Result<T, CanonError> {
    let mut r = Reader::new(bytes);
    let value = T::get(&mut r)?;
    r.finish()?;
    Ok(value)
}

/// What a value was before it is there again, and no shorter or longer text is a value.
fn comes_back<T: Canon + Debug + PartialEq>(value: &T) {
    let bytes = written(value);
    assert_eq!(read::<T>(&bytes).as_ref(), Ok(value));
    for cut in 0..bytes.len() {
        assert!(
            read::<T>(&bytes[..cut]).is_err(),
            "{value:?} without its end"
        );
    }
    let longer = [&bytes[..], &[0]].concat();
    assert!(read::<T>(&longer).is_err(), "{value:?} and one byte more");
}

/// Two values with the same bytes would be one and the same for the other servers.
fn has_bytes_of_its_own<T: Canon + Debug>(values: &[T]) {
    let mut all: Vec<(Vec<u8>, &T)> = values.iter().map(|value| (written(value), value)).collect();
    all.sort_by(|one, next| one.0.cmp(&next.0));
    for two in all.windows(2) {
        assert_ne!(two[0].0, two[1].0, "{:?} and {:?}", two[0].1, two[1].1);
    }
}

fn place(number: u64) -> Place {
    Place {
        seq: ChainSeq::new(number),
        hash: Hash48::from_bytes([3; 48]),
        restores: RestoreEpoch::new(7),
    }
}

/// Every refusal. The `match` tells whoever adds one that it belongs in here.
fn every_refusal() -> Vec<NoSync> {
    let known = |why: &NoSync| match why {
        NoSync::NoSpace
        | NoSync::OtherHead(_)
        | NoSync::OtherKey { .. }
        | NoSync::MissingObjects(_)
        | NoSync::BadHead
        | NoSync::OldPlaces(_)
        | NoSync::NotHis(NotHis::Stranger | NotHis::Role | NotHis::Signature | NotHis::NoPerson)
        | NoSync::Record(
            BadRecord::Text
            | BadRecord::OtherLog
            | BadRecord::OtherMessage
            | BadRecord::NoSuchPlace
            | BadRecord::ByTheGroup
            | BadRecord::Pack
            | BadRecord::LockTime,
        )
        | NoSync::LogsFull { .. }
        | NoSync::LogsOfOne { .. }
        | NoSync::TooManyHeads { .. }
        | NoSync::BeingSetBack { .. }
        | NoSync::TimeNotAgreed
        | NoSync::TooManyLogs
        | NoSync::Account(_)
        | NoSync::NoSuchHead
        | NoSync::NoSuchRestore
        | NoSync::OtherRestore { .. }
        | NoSync::BadRestore
        | NoSync::OnTheWay => (),
    };
    let head = |at, value: &[u8]| {
        NoSync::OtherHead(HeadIs {
            restores: RestoreEpoch::new(5),
            at,
            value: value.to_vec(),
        })
    };
    let first = HeadNumber::new(1).expect("a number from 1 on");
    let mut all = vec![
        NoSync::NoSpace,
        head(None, b""),
        head(Some((first, HeadHash::from_bytes([2; 48]))), b"a head"),
        NoSync::OtherKey {
            newest: Epoch::FIRST,
        },
        NoSync::MissingObjects(vec![ObjectName::Pack {
            id: pack_id(&pack_name(b"a pack")),
        }]),
        NoSync::BadHead,
        NoSync::OldPlaces(Places {
            team: Some(place(9)),
            space: None,
        }),
        NoSync::OldPlaces(Places {
            team: Some(place(9)),
            space: Some(place(4)),
        }),
        NoSync::LogsFull {
            used: ByteCount::new(8),
            most: ByteCount::new(9),
        },
        NoSync::LogsOfOne {
            used: ByteCount::new(8),
            most: ByteCount::new(9),
        },
        NoSync::TooManyHeads {
            wait: Span::secs(30),
        },
        NoSync::BeingSetBack {
            wait: Span::secs(30),
        },
        NoSync::TimeNotAgreed,
        NoSync::TooManyLogs,
        NoSync::Account(AccountSays::Banned),
        NoSync::Account(AccountSays::Closed),
        NoSync::Account(AccountSays::ReadOnly(ReadOnlyWhy::Unpaid)),
        NoSync::Account(AccountSays::ReadOnly(ReadOnlyWhy::Closing)),
        NoSync::NoSuchHead,
        NoSync::NoSuchRestore,
        NoSync::OtherRestore {
            newest: RestoreEpoch::new(6),
        },
        NoSync::BadRestore,
        NoSync::OnTheWay,
    ];
    let not_his = [
        NotHis::Stranger,
        NotHis::Role,
        NotHis::Signature,
        NotHis::NoPerson,
    ];
    all.extend(not_his.map(NoSync::NotHis));
    let records = [
        BadRecord::Text,
        BadRecord::OtherLog,
        BadRecord::OtherMessage,
        BadRecord::NoSuchPlace,
        BadRecord::ByTheGroup,
        BadRecord::Pack,
        BadRecord::LockTime,
    ];
    all.extend(records.map(NoSync::Record));
    all.iter().for_each(known);
    all
}

#[test]
fn every_refusal_comes_back_and_has_bytes_of_its_own() {
    let all = every_refusal();
    for why in &all {
        comes_back(&SyncReply::No(why.clone()));
    }
    has_bytes_of_its_own(&all);
}

/// "Done now" and "that stood there already" are two answers. A program shows the first one as its own work.
#[test]
fn an_answer_says_whether_it_was_done_now() {
    let number = HeadNumber::new(3).expect("a number from 1 on");
    let time = LeaderTime::from_secs(1_800_000_000);
    let at = HeadPlace {
        number,
        hash: HeadHash::from_bytes([4; 48]),
        time,
    };
    let place = RecordPlace {
        number: RecordNumber::at(RestoreEpoch::new(7), 3).expect("a place"),
        running: Hash48::from_bytes([5; 48]),
    };
    let mut all = Vec::new();
    for again in [Again::Now, Again::Already] {
        all.push(SyncReply::Head(HeadDone { again, at }));
        all.push(SyncReply::Appended(Appended { again, place, time }));
    }
    all.push(SyncReply::GoesOn);
    all.iter().for_each(comes_back);
    has_bytes_of_its_own(&all);
}

/// The order to delete and the order to erase are read by the message that they came with. A record that comes with another message is refused, so
/// the group has to read the same message as the server that took it.
#[test]
fn an_order_keeps_the_message_that_it_came_with() {
    let mut bed = Bed::new();
    let names = vec![bed.sends_pack(b"the letters")];
    let given = bed.order(
        Who::Anna,
        With::Device,
        OrderWay::Delete,
        Order::Delete { names },
    );
    let record = given.record;
    let ways = [
        OrderWay::Delete,
        OrderWay::Back,
        OrderWay::Lock,
        OrderWay::Hold,
    ];
    let all = ways.map(|way| {
        SyncCmd::Order(GivenOrder {
            account: bed.account.account,
            space: bed.space.space,
            way,
            record: record.clone(),
        })
    });
    all.iter().for_each(comes_back);
    has_bytes_of_its_own(&all);
    assert_eq!(read::<SyncCmd>(&[99]), Err(CanonError::BadTag("SyncCmd")));
}
