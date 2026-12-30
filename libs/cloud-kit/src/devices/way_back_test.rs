//! The team log is a real one, signed with real keys. Only the servers are missing: what they would take is put into the log here.

use std::collections::BTreeSet;

use azlin_client::{
    enroll::{new_ways, NewAccount, NewCards, SignOut},
    new_keys::names::{EntryNames, Name},
};
use azlin_keys::strong::recovery::StrongCode;
use azlin_seams::AccountKind;
use azlin_wire::verbs::{TeamRow, WrappedKey};
use azul_storage::footprint::Allow;

use super::*;
use crate::state::StateDir;

const DAY: u64 = 86_400;

fn at(second: u64) -> Stamp {
    Stamp::from_secs(1_800_000_000 + second)
}

/// The names with which somebody opens an account. Her device has none here.
fn called(person: &str) -> EntryNames {
    EntryNames::Person {
        name: Name::new(person).unwrap(),
        mail: None,
        device: None,
    }
}

/// Anna's account, opened on a laptop, and what the servers have of it: the log, and the keys that came with it.
fn anna_with_keys() -> (NewAccount, TeamLog, Vec<WrappedKey>) {
    let new = NewAccount::draw(
        AccountKind::Personal,
        &called("Anna"),
        at(0),
        &mut OsEntropy,
    )
    .unwrap();
    let mut log = TeamLog::new(new.account(), TrustedKeys::none());
    let opens = new.first_change(WayForm::ForTests, &mut OsEntropy).unwrap();
    takes(&mut log, Some(&opens), at(0));
    (new, log, opens.keys.as_slice().to_vec())
}

fn anna() -> (NewAccount, TeamLog) {
    let (new, log, _) = anna_with_keys();
    (new, log)
}

/// The servers take a change, or say that there is no new one.
fn takes(log: &mut TeamLog, change: Option<&TeamChange>, time: Stamp) {
    let mut seq = log.next();
    let entries = change.map_or(&[][..], |change| change.entries.as_slice());
    let rows = entries.iter().map(|entry| {
        let row = TeamRow {
            seq: seq.unwrap(),
            time,
            entry: entry.clone(),
        };
        seq = row.seq.next();
        row
    });
    let rows: Vec<TeamRow> = rows.collect();
    log.take(&rows, time).unwrap();
}

fn way_of(new: &NewAccount) -> WayBack {
    let owner = WayOwner {
        account: new.account(),
        member: new.member(),
    };
    WayBack::by_code(&owner, new.paper(), WayForm::ForTests, at(0)).unwrap()
}

/// The way lets the computer in and takes the others out.
fn comes_in(way: &WayBack, log: &mut TeamLog, new: &OwnDevice, now: Stamp) {
    let team = log.at(now);
    let old = old_devices(way, &team, Wipe::Keep, now);
    let comes = way.bring_in(&team, new, old, now, &mut OsEntropy);
    takes(log, Some(&comes.unwrap()), now);
}

/// If the new laptop took "it stands in the log" for "it counts", it would ask for the files two days too early, and Anna would hear only that
/// she is signed out. RED when the wait does not count, and when a computer that is out is told to wait.
#[test]
fn a_computer_that_came_with_the_paper_counts_after_two_days_and_the_others_are_out_at_once() {
    let (anna, mut log) = anna();
    let new = OwnDevice::draw(&mut OsEntropy).unwrap();
    assert!(matches!(stands(&log, at(1), &new), Ok(Stands::NotThere)));

    comes_in(&way_of(&anna), &mut log, &new, at(1));

    let two_days = at(1 + 2 * DAY);
    let Ok(Stands::Waits { until }) = stands(&log, at(2), &new) else {
        panic!("the new laptop does not wait");
    };
    assert_eq!(until, two_days);
    let old = stands(&log, at(2), anna.first_device());
    assert!(matches!(old, Err(Fault::Paper(NotByPaper::SaidNo))));

    // The clock of a computer ends no wait: the log was read before, and somebody can have said no since.
    assert!(matches!(
        stands(&log, two_days, &new),
        Ok(Stands::Waits { .. })
    ));
    takes(&mut log, None, two_days);
    assert!(matches!(stands(&log, two_days, &new), Ok(Stands::Counts)));
}

/// Anna has given three cards away. Her laptop burns, nobody finds the paper, and two of the cards bring her back. RED when the new set names only
/// the new paper: then the third friend has a card that opens nothing, and nobody tells him.
#[test]
fn two_cards_bring_her_back_after_two_weeks_and_stay_good_beside_the_new_paper() {
    let (anna, mut log, mut keys) = anna_with_keys();
    let stored = BTreeSet::new();
    let form = WayForm::ForTests;
    let address = address_of(&anna);
    let cards = NewCards::draw(&address, anna.member(), form, at(0), &mut OsEntropy).unwrap();
    let laptop = anna.first_device();
    let inside = WithKey::of(&log, laptop, anna.person(), &stored, at(0)).unwrap();
    let ways = ways_with(&inside, &[cards.way().public().unwrap()]).unwrap();
    let given = new_ways(&inside, &ways, &mut OsEntropy).unwrap();
    takes(&mut log, Some(&given), at(1));
    keys.extend_from_slice(given.keys.as_slice());

    // A set that one device made alone waits a month.
    let burns = at(31 * DAY);
    takes(&mut log, None, burns);
    let two = format!("{}\n{}", *cards.texts()[2], *cards.texts()[0]);
    let read = Cards::read(&two).unwrap();
    let way = WayBack::by_contacts(&read.owner(), &read.secret, form, burns).unwrap();
    assert_eq!(way.standing(&log.at(burns)), WayStanding::Counts);
    let new = OwnDevice::draw(&mut OsEntropy).unwrap();
    comes_in(&way, &mut log, &new, burns);
    let early = at((31 + 13) * DAY);
    takes(&mut log, None, early);
    assert!(matches!(
        stands(&log, early, &new),
        Ok(Stands::Waits { .. })
    ));

    let back = at((31 + 14) * DAY);
    takes(&mut log, None, back);
    assert!(matches!(stands(&log, back, &new), Ok(Stands::Counts)));
    let person = way.person_key(&log.at(back), &keys, back).unwrap();
    let code = StrongCode::generate(&mut OsEntropy).unwrap();
    let paper = WayBack::by_code(&read.owner(), &code, form, back).unwrap();
    let inside = WithKey::of(&log, &new, &person, &stored, back).unwrap();
    let change = next_key(&inside, &paper.public().unwrap()).unwrap();
    takes(&mut log, Some(&change), back);
    let team = log.at(back);
    assert_eq!(paper.standing(&team), WayStanding::Counts);
    assert_eq!(way.standing(&team), WayStanding::Counts);
    assert_eq!(way_of(&anna).standing(&team), WayStanding::NotKnown);
}

/// Anna has signed out on her last computer before she sold it. The log takes no order that takes nobody out, so with "all the others go" she would
/// never come in again.
#[test]
fn somebody_who_signed_out_everywhere_comes_back_with_the_paper() {
    let (anna, mut log) = anna();
    let stored = BTreeSet::new();
    let laptop = anna.first_device();
    let inside = WithKey::of(&log, laptop, anna.person(), &stored, at(0)).unwrap();
    let out = SignOut::make(&inside, Wipe::Keep, &mut OsEntropy).unwrap();
    takes(&mut log, Some(out.change()), at(1));

    let new = OwnDevice::draw(&mut OsEntropy).unwrap();
    comes_in(&way_of(&anna), &mut log, &new, at(2));
    takes(&mut log, None, at(2 + 2 * DAY));
    let counts = stands(&log, at(2 + 2 * DAY), &new);
    assert!(matches!(counts, Ok(Stands::Counts)));
}

/// The program ends after the entry was sent, and the answer is lost. If the next start drew other keys, the account would have a computer that
/// nobody has, and the one that Anna has would wait for ever.
#[test]
fn the_keys_of_the_first_day_are_the_keys_of_the_third_day() {
    let place = std::env::temp_dir().join(format!("azlin-way-back-{}", std::process::id()));
    let state = StateDir::open(&place).unwrap();
    let folder = AccountFolder::of(&state.allowing_plain_secrets(Allow::PlainSecrets));
    let (one, other) = (address_of(&anna().0), address_of(&anna().0));
    let draw = || Ok(OwnDevice::draw(&mut OsEntropy)?);

    let first = folder.begin_back(&one, draw).unwrap().id();
    assert_eq!(folder.begin_back(&one, draw).unwrap().id(), first);
    assert_eq!(here(&folder).unwrap(), Here::Back(one));
    // Somebody else's paper finds the folder taken, and leaves the keys in it alone.
    assert_eq!(
        folder.begin_back(&other, draw).err(),
        Some(Fault::HasAccount)
    );
    assert_eq!(folder.forgets_back(&other), Err(Fault::NoAccount));
    assert_eq!(folder.own_device(&one).unwrap().id(), first);

    // Somebody in the account has said no to these keys. The next try is another computer for everybody.
    folder.forgets_back(&one).unwrap();
    assert_eq!(here(&folder).unwrap(), Here::Nobody);
    assert_ne!(folder.begin_back(&one, draw).unwrap().id(), first);
    std::fs::remove_dir_all(&place).unwrap();
}

fn address_of(new: &NewAccount) -> AccountAddress {
    let (key, root) = ("a1".repeat(48), "5c".repeat(48));
    let account = new.account();
    let line = format!("azlin://203.0.113.7:12611/{key}?map={root}&account={account}");
    match azlin_client::first::AzlinText::read(&line).unwrap() {
        azlin_client::first::AzlinText::Account(address) => address,
        other => panic!("{other:?}"),
    }
}
