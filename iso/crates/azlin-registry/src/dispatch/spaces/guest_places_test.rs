//! A new key says how far its author had read the logs of the guests' companies.

use azlin_guest_proof::testkit::Company;
use azlin_regbase::Place;
use azlin_seams::{ChainSeq, Hash48};
use azlin_space_log::UpTo;
use azlin_spaces::{RekeyReason, SpaceOp, TableName, TakenOut};
use azlin_teamlog::Role;
use azlin_wire::body::Body as _;
use azlin_wire::values::{List, Setting};
use azlin_wire::verbs::GuestPlace;

use super::super::bed::*;
use super::super::lists::NoMemory;
use super::super::{Added, Sent, SpacesCmd};
use super::*;
use crate::dispatch::guests::OtherAccounts;
use crate::dispatch::sync::read;
use crate::dispatch::team_log::RecentTeams;
use crate::error::{ApplyError, StoreError};
use crate::testkit::FaultyRead;

fn table(places: &[(AccountId, Place)]) -> GuestPlaces {
    let places = places.iter().copied();
    let places = places.map(|(account, place)| GuestPlace { account, place });
    GuestPlaces {
        places: List::new(places.collect()).expect("one account or a few"),
    }
}

/// How far the log of her company goes now.
fn up_to_now(theirs: &Company) -> GuestPlaces {
    table(&[(theirs.account(), theirs.place())])
}

fn bytes(table: &GuestPlaces) -> Vec<u8> {
    table.write().expect("a short table")
}

/// Alice's key `number`. `named` is the table that her entry names, and `beside` the one that comes with it.
fn key(bed: &Bed, number: u32, named: Option<&GuestPlaces>, beside: Option<&GuestPlaces>) -> Sent {
    let op = SpaceOp::Rekey {
        epoch: epoch(number),
        key_id: id_of_key(number),
        reason: RekeyReason::Manual,
        after: UpTo::Nothing,
        ends: None,
        guests: named.map(|table| TableName::of(&bytes(table))),
    };
    let mut sent = sent(&op, bed.entry(ALICE, op.clone()), bed.keys_of(number));
    sent.change.guests = beside.map_or(Setting::Unset, |table| Setting::Is(table.clone()));
    sent
}

fn makes_a_key(bed: &mut Bed, number: u32, table: &GuestPlaces) -> Result<Added, Refused> {
    let sent = key(bed, number, Some(table), Some(table));
    bed.gives(&sent)
}

/// The table comes back as it was sent, because its hash stands in the entry. A key without one has none.
#[test]
fn the_places_of_a_key_are_kept_as_they_came() {
    let theirs = doras();
    let mut bed = with_dora(&theirs);
    let places = up_to_now(&theirs);
    let said = makes_a_key(&mut bed, 2, &places);
    assert!(said.is_ok(), "{said:?}");
    let without = key(&bed, 3, None, None);
    let said = bed.gives(&without);
    assert!(said.is_ok(), "{said:?}");
    let kept = |number| read::kept_guests(&bed.reg, &account(), &SPACE, epoch(number));
    assert_eq!(kept(2), Ok(Some(bytes(&places))));
    assert_eq!(kept(3), Ok(None));
    // It is no table of the logs of this space.
    let ends = read::kept_ends(&bed.reg, &account(), &SPACE, epoch(2));
    assert_eq!(ends, Ok(None));
}

/// Every device asks for the table that the entry names. So the entry does not come without it, and not with another one.
#[test]
fn the_places_beside_a_key_are_the_ones_that_its_entry_names() {
    let theirs = doras();
    let mut bed = with_dora(&theirs);
    let right = up_to_now(&theirs);
    let first = Place {
        seq: ChainSeq::MIN,
        hash: theirs.first_entry(),
        restores: theirs.place().restores,
    };
    let other = table(&[(theirs.account(), first)]);
    for (named, beside, what) in [
        (Some(&right), None, "it did not come"),
        (None, Some(&right), "the entry names none"),
        (Some(&right), Some(&other), "another one came"),
    ] {
        let sent = key(&bed, 2, named, beside);
        let said = bed.gives(&sent);
        assert_eq!(said, Err(Refused::List(ListSays::NoEntry)), "{what}");
    }
    // Whoever has read less than this server names an older place, and that one counts.
    let said = makes_a_key(&mut bed, 2, &other);
    assert!(said.is_ok(), "{said:?}");
}

/// A manager who wants to keep Dora names the entry 9,000 of her company's log. When she leaves, every device would believe that the key knew of it, and
/// nobody would make the next one. The same goes for an entry that this log does not have.
#[test]
fn a_place_that_the_log_does_not_have_is_not_taken() {
    let theirs = doras();
    let mut bed = with_dora(&theirs);
    let newest = theirs.place();
    let ahead = Place {
        seq: ChainSeq::new(9_000),
        ..newest
    };
    let invented = Place {
        hash: Hash48::from_bytes([0x66; 48]),
        ..newest
    };
    for place in [ahead, invented] {
        let said = makes_a_key(&mut bed, 2, &table(&[(theirs.account(), place)]));
        assert_eq!(said, Err(Refused::ReadOn(bed.places())), "{place:?}");
    }
    let said = makes_a_key(&mut bed, 2, &up_to_now(&theirs));
    assert!(said.is_ok(), "{said:?}");
}

/// The table is for the accounts of the guests, and for no others: it would tell everybody in the space with whom this company works.
#[test]
fn only_the_accounts_of_guests_are_in_the_table() {
    let theirs = doras();
    let mut others = Company::new(5);
    others.lets_in(ALICE, FRED, Role::Member, &[]);
    let mut bed = with_dora(&theirs);
    bed.reads(&others, &[FRED]);
    let own = table(&[(account(), bed.team_place())]);
    let no_guest = Err(Refused::List(ListSays::NoEntry));
    assert_eq!(makes_a_key(&mut bed, 2, &own), no_guest);
    assert_eq!(makes_a_key(&mut bed, 2, &up_to_now(&others)), no_guest);

    // Dora is out of the space, and no other one of her company is in it.
    bed.does(ALICE, revoke(guest(&theirs, DORA)), Vec::new());
    assert_eq!(makes_a_key(&mut bed, 2, &up_to_now(&theirs)), no_guest);
    let without = key(&bed, 2, None, None);
    let said = bed.gives(&without);
    assert!(said.is_ok(), "{said:?}");
}

/// Dora leaves her company after key 2. By the table of that key everybody sees that it went to her, so the space needs another one. Key 3 names a place at
/// which she was out already. By that table nobody has a reason for key 4.
#[test]
fn a_guest_who_left_her_company_makes_the_next_key_due_once() {
    let mut theirs = doras();
    let mut bed = with_dora(&theirs);
    let hers = theirs.account();
    let out_since = |bed: &Bed, number| {
        let kept = read::kept_guests(&bed.reg, &account(), &SPACE, epoch(number));
        let kept = kept.expect("a registry that answers").expect("a table");
        let kept = GuestPlaces::read(&kept).expect("a table in order");
        let [one] = kept.places.as_slice() else {
            panic!("one company: {kept:?}");
        };
        assert_eq!(one.account, hers);
        let now = at(bed.now);
        let guests = OtherAccounts::new(&bed.reg, bed.teams, account(), now);
        guests.taken_out_after(hers, one.place.seq)
    };
    let said = makes_a_key(&mut bed, 2, &up_to_now(&theirs));
    assert!(said.is_ok(), "{said:?}");
    assert_eq!(out_since(&bed, 2), Read::Known(Vec::new()));

    theirs.takes_out(DORA);
    bed.reads(&theirs, &[FRED]);
    let she_is_out = TakenOut {
        at: theirs.place().seq,
        had: vec![guest(&theirs, DORA)],
    };
    assert_eq!(out_since(&bed, 2), Read::Known(vec![she_is_out]));

    let said = makes_a_key(&mut bed, 3, &up_to_now(&theirs));
    assert!(said.is_ok(), "{said:?}");
    assert_eq!(out_since(&bed, 3), Read::Known(Vec::new()));
}

/// "I cannot read the log of her company" is not "there is no such place". A server with a bad disk gives the step up, and the others take the key.
#[test]
fn a_log_that_cannot_be_read_does_not_refuse_a_place() {
    let theirs = doras();
    let mut bed = with_dora(&theirs);
    // Nothing is in the memory of this server.
    bed.teams = Box::leak(Box::new(RecentTeams::new(1)));
    let places = up_to_now(&theirs);
    let cmd = SpacesCmd::Change(key(&bed, 2, Some(&places), Some(&places)));
    let mut nth = 1;
    loop {
        let rows = FaultyRead::new(&bed.reg, nth);
        let said = bed.applies(&rows, &NoMemory, &cmd);
        if rows.calls() < nth {
            let changes = said.expect("a registry that answers").changes;
            assert!(!changes.is_empty(), "the key is not taken");
            break;
        }
        let failed = ApplyError::Store(StoreError::Unavailable);
        assert_eq!(said.err(), Some(failed), "read {nth}");
        nth += 1;
    }
}
