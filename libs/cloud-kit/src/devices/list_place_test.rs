//! The entries are real ones. Who is heard and who is not is tested where the log is read (`enroll/app_entry_test.rs` in `azlin-client`).

use std::collections::BTreeSet;

use azlin_client::{
    enroll::{NewAccount, WithKey},
    new_keys::names::{EntryNames, Name},
};
use azlin_keys::strong::recovery::WayForm;
use azlin_seams::{AccountKind, Stamp};
use azlin_teamlog::TrustedKeys;
use azlin_wire::verbs::{TeamChange, TeamRow};

use super::*;

fn at(minute: u64) -> Stamp {
    Stamp::from_secs(1_800_000_000 + 60 * minute)
}

fn takes(team: &mut TeamLog, change: &TeamChange, time: Stamp) {
    for entry in change.entries.as_slice() {
        let row = TeamRow {
            seq: team.next().unwrap(),
            time,
            entry: entry.clone(),
        };
        team.take(&[row], time).unwrap();
    }
}

/// Everybody in the account reads the same log. The newest entry counts, and one of a newer version is never taken for "there is none".
#[test]
fn a_colleague_finds_the_space_of_the_list() {
    let who = EntryNames::Person {
        name: Name::new("Anna").unwrap(),
        mail: None,
        device: None,
    };
    let anna = NewAccount::draw(AccountKind::Team, &who, at(0), &mut OsEntropy).unwrap();
    let mut team = TeamLog::new(anna.account(), TrustedKeys::none());
    let opens = anna.first_change(WayForm::ForTests, &mut OsEntropy);
    takes(&mut team, &opens.unwrap(), at(0));
    let name = name().unwrap();
    assert_eq!(place_in(&team, &name), ListPlace::Nowhere);

    let mut tells = |body: Vec<u8>, now: Stamp| {
        let stored = BTreeSet::new();
        let inside = WithKey::of(&team, anna.first_device(), anna.person(), &stored, now);
        let told = tell_the_team(&inside.unwrap(), &name, body, &mut OsEntropy);
        takes(&mut team, &told.unwrap(), now);
        place_in(&team, &name)
    };
    let (first, second) = (SpaceId::from_bytes([1; 16]), SpaceId::from_bytes([2; 16]));
    assert_eq!(tells(written(first), at(1)), ListPlace::In(first));
    assert_eq!(tells(written(second), at(2)), ListPlace::In(second));
    assert_eq!(tells(vec![FORM + 1, 7], at(3)), ListPlace::NotReadable);
    assert_eq!(tells(Vec::new(), at(4)), ListPlace::Nowhere);
}

#[test]
fn a_number_that_is_cut_off_is_no_space() {
    let whole = written(SpaceId::from_bytes([3; 16]));
    for cut in 1..whole.len() {
        assert_eq!(read(&whole[..cut]), ListPlace::NotReadable, "{cut}");
    }
    let mut longer = whole;
    longer.push(0);
    assert_eq!(read(&longer), ListPlace::NotReadable);
}
