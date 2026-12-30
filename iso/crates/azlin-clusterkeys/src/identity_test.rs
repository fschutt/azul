use azlin_proto::placement::fixture;
use azlin_proto::placement::map::Rule;

use super::*;

const DAY: i64 = 86_400;
const START: i64 = 1_798_588_800;

fn key(n: u8) -> PublicKeys {
    fixture::map_key_of(&fixture::root(), 0, n).public().clone()
}

fn group(n: u8, from: i64, until: Option<i64>) -> GroupKey {
    GroupKey {
        group: 0,
        key: key(n),
        from: START + from * DAY,
        until: until.map(|day| START + day * DAY),
    }
}

/// The map of day `day`, with these keys of group 0.
fn map(day: i64, groups: Vec<GroupKey>) -> ClusterMap {
    let mut map = fixture::first("eu1", Rule::ONE_SERVER, START + day * DAY);
    map.groups = groups;
    map
}

fn renewal(below: &ClusterMap, next: &ClusterMap) -> Result<(), BadKeys> {
    check_keys(below, next, Reason::Renewal)
}

const OWNER: Owner = Owner::Group(0);

#[test]
fn a_key_is_followed_by_the_next_one_in_its_time() {
    let first = map(0, vec![group(1, 0, None)]);
    let both = map(100, vec![group(1, 0, None), group(2, 100, None)]);
    let ended = map(146, vec![group(1, 0, Some(146)), group(2, 100, None)]);
    let later = map(200, ended.groups.clone());
    assert_eq!(renewal(&map(0, vec![]), &first), Ok(()));
    assert_eq!(renewal(&first, &both), Ok(()));
    assert_eq!(renewal(&both, &ended), Ok(()));
    assert_eq!(renewal(&ended, &later), Ok(()));
}

#[test]
fn a_key_that_was_named_does_not_vanish_or_come_back() {
    let below = map(100, vec![group(1, 0, Some(50)), group(2, 0, None)]);
    let name = |n| key(n).signer_id();
    let dropped = map(101, vec![group(2, 0, None)]);
    assert_eq!(
        renewal(&below, &dropped),
        Err(BadKeys::Dropped {
            owner: OWNER,
            key: name(1)
        })
    );
    for until in [None, Some(51)] {
        let back = map(101, vec![group(1, 0, until), group(2, 0, None)]);
        assert_eq!(
            renewal(&below, &back),
            Err(BadKeys::LivesOn {
                owner: OWNER,
                key: name(1)
            })
        );
    }
    let moved = map(101, vec![group(1, 0, Some(50)), group(2, 1, None)]);
    assert_eq!(
        renewal(&below, &moved),
        Err(BadKeys::OtherBeginning {
            owner: OWNER,
            key: name(2)
        })
    );
    let backdated = map(
        101,
        [below.groups.clone(), vec![group(3, 99, None)]].concat(),
    );
    assert_eq!(
        renewal(&below, &backdated),
        Err(BadKeys::Backdated {
            owner: OWNER,
            key: name(3)
        })
    );
}

/// The slip that locks every device out: the only key ends, or ends before what it certified has ended.
#[test]
fn a_group_is_never_left_without_a_key() {
    let one = map(100, vec![group(1, 0, None)]);
    let none = map(101, vec![group(1, 0, Some(101))]);
    for reason in [Reason::Renewal, Reason::Stolen] {
        assert_eq!(
            check_keys(&one, &none, reason),
            Err(BadKeys::NoneLeft { owner: OWNER })
        );
    }
    let two = map(100, vec![group(1, 0, None), group(2, 100, None)]);
    let too_soon = map(144, vec![group(1, 0, Some(144)), group(2, 100, None)]);
    assert_eq!(
        renewal(&two, &too_soon),
        Err(BadKeys::EndsTooSoon {
            owner: OWNER,
            key: key(1).signer_id()
        })
    );
    // a stolen key ends at once
    assert_eq!(check_keys(&two, &too_soon, Reason::Stolen), Ok(()));
    let three = map(
        101,
        [two.groups.clone(), vec![group(3, 101, None)]].concat(),
    );
    assert_eq!(
        renewal(&two, &three),
        Err(BadKeys::TooMany { owner: OWNER })
    );
}

/// The payments keys follow the same rules, and the keys of one group do not stand in for those of another.
#[test]
fn the_keys_of_each_owner_are_judged_alone() {
    let payments = |n, until: Option<i64>| PaymentsKey {
        key: key(n),
        from: START,
        until: until.map(|day| START + day * DAY),
    };
    let mut below = map(100, vec![group(1, 0, None), group(2, 0, None)]);
    below.groups[1].group = 1;
    below.payments.push(payments(3, None));
    let mut next = map(101, below.groups.clone());
    next.payments.push(payments(3, Some(101)));
    assert_eq!(
        renewal(&below, &next),
        Err(BadKeys::NoneLeft {
            owner: Owner::Payments
        })
    );
    next.payments = below.payments.clone();
    next.groups[0].until = Some(START + 101 * DAY);
    assert_eq!(
        renewal(&below, &next),
        Err(BadKeys::NoneLeft { owner: OWNER })
    );
}
