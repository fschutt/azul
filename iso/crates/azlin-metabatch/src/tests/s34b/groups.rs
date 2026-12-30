use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use azlin_regbase::{AccountId, MetaGroupId, VoterId};
use azlin_registry::{StoreError, REGISTRY_COLUMNS};

use super::support::{account, Draw, A, B, C};
use crate::groups::{
    join_decision, next_delete_group, route, scope_of, validate_new_group, AccountHold, DcKey,
    GroupError, GroupInfo, Join, MetaDisk, Moving, Placed, Placement, PlacementView, RouteAnswer,
    RouteOp, StoredGroup, TableScope, VoterPlacement,
};

/// A map with one account, or one that cannot be read.
struct Map(Result<Placed, StoreError>);

impl PlacementView for Map {
    fn placement(&self, _: &AccountId) -> Result<Placed, StoreError> {
        self.0
    }
}

fn map(group: MetaGroupId, moving: Moving) -> Map {
    Map(Ok(Placed::In(Placement {
        group,
        moving,
        map_epoch: 12,
    })))
}

fn answer(map: &Map, me: MetaGroupId, op: RouteOp, hold: AccountHold) -> RouteAnswer {
    route(map, me, &account(1), op, hold).unwrap()
}

/// The whole table: at no time do two groups take writes, and somebody always answers a read.
#[test]
fn one_group_writes_and_one_reads_at_every_step_of_a_move() {
    use AccountHold::{Free, Held};
    use RouteAnswer::{MapStale, RetryAfter, Serve};
    use RouteOp::{Read, Write};
    let stale = MapStale { epoch: 12 };
    let before = map(A, Moving::No);
    let marked = map(A, Moving::To(B));
    let after = map(B, Moving::No);
    let table = [
        // map, hold of the old group, old: read, write
        (&before, Free, Serve, Serve),
        (&marked, Free, Serve, Serve),
        (&marked, Held, Serve, RetryAfter),
        (&after, Held, stale, stale),
        (&after, Free, stale, stale),
    ];
    for (n, (map, hold, read, write)) in table.into_iter().enumerate() {
        assert_eq!(answer(map, A, Read, hold), read, "line {n}");
        assert_eq!(answer(map, A, Write, hold), write, "line {n}");
    }
    // the new group, with the hold that came along with the rows
    for map in [&before, &marked] {
        for op in [Read, Write] {
            for hold in [Free, Held] {
                assert_eq!(answer(map, B, op, hold), stale);
            }
        }
    }
    assert_eq!(answer(&after, B, Read, Held), Serve);
    assert_eq!(answer(&after, B, Write, Held), RetryAfter);
    assert_eq!(answer(&after, B, Write, Free), Serve);
}

/// "Not in the map" and "the map could not be read" are two answers.
#[test]
fn an_account_without_a_group_is_nobodys() {
    let nowhere = Map(Ok(Placed::Nowhere));
    let asked = |map: &Map| route(map, A, &account(1), RouteOp::Read, AccountHold::Free);
    assert_eq!(asked(&nowhere), Ok(RouteAnswer::NotMine));
    let broken = Map(Err(StoreError::Unavailable));
    assert_eq!(asked(&broken), Err(StoreError::Unavailable));
}

/// Every table of the database is sorted: whoever adds one says whether the second group has it too.
#[test]
fn every_table_has_its_place() {
    let schema = include_str!("../../../../azinit/src/s3d/meta/db.rs");
    let mark = "create table if not exists ";
    let tables: BTreeSet<&str> = schema
        .match_indices(mark)
        .map(|(at, _)| {
            let rest = &schema[at + mark.len()..];
            let end = rest
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .unwrap_or(rest.len());
            &rest[..end]
        })
        .collect();
    assert!(tables.contains("objects"), "the tables were not found");
    for table in tables {
        assert!(scope_of(table).is_some(), "{table} is in no list");
    }
    for column in REGISTRY_COLUMNS {
        assert_eq!(
            scope_of(column.table),
            Some(TableScope::PerGroup),
            "{}",
            column.table
        );
    }
    // the plan's list
    for table in [
        "objects", "sessions", "heads", "logs", "deletes", "degraded",
    ] {
        assert_eq!(scope_of(table), Some(TableScope::PerGroup), "{table}");
    }
    for table in ["bucket_usage", "orphans"] {
        assert_eq!(scope_of(table), Some(TableScope::PerGroup), "{table}");
    }
    for table in ["liveness", "disk_states"] {
        assert_eq!(scope_of(table), Some(TableScope::ClusterWide), "{table}");
    }
    assert_eq!(scope_of("something_new"), None);
}

fn group(id: MetaGroupId, voters: &[(u64, u32, MetaDisk)]) -> GroupInfo {
    GroupInfo {
        id,
        voters: voters
            .iter()
            .map(|(voter, dc, disk)| VoterPlacement {
                voter: VoterId::new(*voter),
                datacenter: DcKey::new(*dc),
                disk: *disk,
            })
            .collect(),
    }
}

fn dcs(n: u32) -> BTreeSet<DcKey> {
    (1..=n).map(DcKey::new).collect()
}

#[test]
fn a_new_group_has_three_or_five_voters_on_ssds() {
    use MetaDisk::{Spinning, Ssd};
    let three = group(B, &[(1, 1, Ssd), (2, 2, Ssd), (3, 3, Ssd)]);
    assert_eq!(validate_new_group(&three, &dcs(3)), Ok(()));
    let five = [1, 2, 3, 4, 5].map(|n| (u64::from(n), n % 3 + 1, Ssd));
    assert_eq!(validate_new_group(&group(B, &five), &dcs(3)), Ok(()));

    let one = [(1, 1, Ssd)];
    assert_eq!(validate_new_group(&group(A, &one), &dcs(1)), Ok(()));
    assert_eq!(
        validate_new_group(&group(B, &one), &dcs(1)),
        Err(GroupError::VoterCount(1)),
        "only the cluster itself begins with one server"
    );
    for count in [0u32, 2, 4, 6] {
        let voters: Vec<_> = (1..=count).map(|n| (u64::from(n), n, Ssd)).collect();
        assert_eq!(
            validate_new_group(&group(B, &voters), &dcs(6)),
            Err(GroupError::VoterCount(voters.len()))
        );
    }
    let twice = group(B, &[(1, 1, Ssd), (2, 2, Ssd), (1, 3, Ssd)]);
    assert_eq!(
        validate_new_group(&twice, &dcs(3)),
        Err(GroupError::NamedTwice(VoterId::new(1)))
    );
    let slow = group(B, &[(1, 1, Ssd), (2, 2, Spinning), (3, 3, Ssd)]);
    assert_eq!(
        validate_new_group(&slow, &dcs(3)),
        Err(GroupError::NoSsd(VoterId::new(2)))
    );
}

/// Three in one building survive the loss of a server. They stand apart where the cluster has the places for it.
#[test]
fn voters_stand_in_as_many_datacenters_as_there_are() {
    use MetaDisk::Ssd;
    let placed = |places: [u32; 3]| {
        let voters = [
            (1, places[0], Ssd),
            (2, places[1], Ssd),
            (3, places[2], Ssd),
        ];
        group(B, &voters)
    };
    let together = |used, possible| Err(GroupError::Together { used, possible });
    assert_eq!(validate_new_group(&placed([1, 1, 1]), &dcs(1)), Ok(()));
    assert_eq!(validate_new_group(&placed([1, 2, 1]), &dcs(2)), Ok(()));
    assert_eq!(
        validate_new_group(&placed([1, 1, 1]), &dcs(2)),
        together(1, 2)
    );
    assert_eq!(
        validate_new_group(&placed([1, 2, 1]), &dcs(4)),
        together(2, 3)
    );
}

/// A server with the metadata of one group never becomes part of another: one of the two would be written over.
#[test]
fn two_groups_never_become_one() {
    assert_eq!(join_decision(StoredGroup::None, B), Ok(Join::New));
    assert_eq!(join_decision(StoredGroup::Was(B), B), Ok(Join::Again));
    assert_eq!(
        join_decision(StoredGroup::Was(A), B),
        Err(GroupError::OtherGroup {
            stored: A,
            asked: B
        })
    );
}

/// Every group that has something to delete gets its turn before one of them gets a second one.
#[test]
fn a_disk_works_for_all_groups_in_turn() {
    let mut draw = Draw::new(3);
    for _ in 0..500 {
        let groups: BTreeSet<MetaGroupId> = (0..1 + draw.below(6) as u16)
            .map(MetaGroupId::new)
            .collect();
        let mut left: BTreeMap<MetaGroupId, u64> =
            groups.iter().map(|g| (*g, draw.below(5))).collect();
        let mut last = Some(MetaGroupId::new(draw.below(8) as u16));
        let mut round = BTreeSet::new();
        let looks = Cell::new(0);
        while let Some(next) = next_delete_group(last, &groups, |g| {
            looks.set(looks.get() + 1);
            left[&g] > 0
        }) {
            if !round.insert(next) {
                let waiting = left.iter().any(|(g, n)| *n > 0 && !round.contains(g));
                assert!(!waiting, "{next} came again before {left:?}");
                round = BTreeSet::from([next]);
            }
            *left.get_mut(&next).unwrap() -= 1;
            last = Some(next);
        }
        assert!(left.values().all(|n| *n == 0), "{left:?} is left");
        assert!(looks.get() < 1_000, "it goes round for ever");
    }
    let none = next_delete_group(None, &BTreeSet::from([A, B, C]), |_| false);
    assert_eq!(none, None);
    let first = next_delete_group(None, &BTreeSet::from([A, B, C]), |_| true);
    assert_eq!(first, Some(A));
}
