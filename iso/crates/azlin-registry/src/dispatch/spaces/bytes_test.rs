//! The orders and the answers come out of their bytes as they went in.

use std::fmt::Debug;

use azlin_space_log::UpTo;
use azlin_spaces::{GrantRole, HistoryMode, SpaceOp};

use super::super::bed::*;
use super::*;

fn bytes_of(value: &impl Canon) -> Vec<u8> {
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
    let bytes = bytes_of(value);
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

/// A change with its entry and a key, in each of the messages.
#[test]
fn an_order_comes_back() {
    let bed = Bed::new(HistoryMode::Full);
    let op = grant(person(BOB), GrantRole::Viewer);
    let sent = Sent {
        account: account(),
        space: SPACE,
        change: change(bed.entry(ALICE, op), vec![bed.key_for(&person(BOB), 1)]),
    };
    let messages: [fn(Sent) -> SpacesCmd; 8] = [
        SpacesCmd::Create,
        SpacesCmd::KeyRotate,
        SpacesCmd::HistorySet,
        SpacesCmd::GrantSet,
        SpacesCmd::GrantRevoke,
        SpacesCmd::RetentionSet,
        SpacesCmd::RequestCreate,
        SpacesCmd::RequestRevoke,
    ];
    let mut seen = Vec::new();
    for message in messages {
        let bytes = bytes_of(&message(sent.clone()));
        assert_eq!(read::<SpacesCmd>(&bytes), Ok(message(sent.clone())));
        assert!(!seen.contains(&bytes), "two messages with the same bytes");
        seen.push(bytes);
    }
    assert!(read::<SpacesCmd>(&[99]).is_err());
}

/// A server reads an entry that another one has sent, byte by byte. The signature is over these bytes.
#[test]
fn the_signed_bytes_of_an_entry_stay_as_they_are() {
    let bed = Bed::new(HistoryMode::Full);
    let entry = bed.entry(
        ALICE,
        SpaceOp::History {
            mode: HistoryMode::Forward,
        },
    );
    let sent = Sent {
        account: account(),
        space: SPACE,
        change: change(entry.clone(), Vec::new()),
    };
    let back: Sent = read(&bytes_of(&sent)).expect("what was written");
    let (was, is) = (entry.entry.as_bytes(), back.change.entry.entry.as_bytes());
    assert_eq!(was, is);
}

#[test]
fn every_answer_comes_back() {
    let mut bed = Bed::new(HistoryMode::Full);
    let keys = bed.keys_of(2);
    let added = bed.tries(ALICE, rekey(2, UpTo::Nothing), keys);
    let added = added.expect("the change is right");
    for again in [Again::Now, Again::Already] {
        comes_back(&SpacesReply::Added(Added { again, ..added }));
    }
    for refused in every_refusal() {
        comes_back(&SpacesReply::Refused(refused));
    }
}

/// No two refusals are written with the same bytes.
#[test]
fn every_refusal_has_bytes_of_its_own() {
    let mut all: Vec<Vec<u8>> = every_refusal().iter().map(bytes_of).collect();
    all.sort();
    assert!(all.windows(2).all(|two| two[0] != two[1]));
}
