//! A filter that is wrong deletes files on every disk of the cluster. So each test here asks for no filter where one group is
//! missing, late, cut short or twice.

use std::collections::BTreeSet;

use azlin_keys::Span;
use azlin_regbase::{LeaderTime, MetaGroupId};

use super::support::{account, Draw, A, B, C};
use crate::bloom::{union, BloomParams, GroupFilter, UnionError};

const PARAMS: BloomParams = BloomParams {
    bits: 64,
    hashes: 4,
    seed: 9,
};
const DAY: Span = Span::days(1);

fn at(hour: u64) -> LeaderTime {
    LeaderTime::from_secs(1_800_000_000 + hour * 3_600)
}

fn filter(group: MetaGroupId, filter: [u8; 8]) -> GroupFilter {
    GroupFilter {
        group,
        params: PARAMS,
        filter: filter.to_vec(),
        taken: at(0),
    }
}

fn groups(of: &[MetaGroupId]) -> BTreeSet<MetaGroupId> {
    of.iter().copied().collect()
}

fn refused(filters: &[GroupFilter], map: &[MetaGroupId]) -> UnionError {
    union(filters, &groups(map), &BTreeSet::new(), at(1), DAY).unwrap_err()
}

/// The map has two groups and one filter came. Without this rule, every disk would drop the files of the other group.
#[test]
fn a_group_without_a_filter_stops_the_sweep() {
    assert_eq!(
        refused(&[filter(A, [1; 8])], &[A, B]),
        UnionError::MissingGroup(B)
    );
    assert_eq!(refused(&[], &[A]), UnionError::Empty);
    assert_eq!(refused(&[], &[]), UnionError::Empty);
}

#[test]
fn a_filter_that_does_not_fit_stops_the_sweep() {
    let a = filter(A, [1; 8]);
    let mut b = filter(B, [2; 8]);
    assert!(union(
        &[a.clone(), b.clone()],
        &groups(&[A, B]),
        &BTreeSet::new(),
        at(1),
        DAY
    )
    .is_ok());

    assert_eq!(
        refused(&[a.clone(), b.clone()], &[A]),
        UnionError::UnknownGroup(B)
    );
    assert_eq!(
        refused(&[a.clone(), b.clone(), b.clone()], &[A, B]),
        UnionError::Duplicate(B)
    );
    for other in [
        BloomParams {
            hashes: 5,
            ..PARAMS
        },
        BloomParams { seed: 1, ..PARAMS },
        BloomParams { bits: 72, ..PARAMS },
    ] {
        b.params = other;
        assert_eq!(
            refused(&[a.clone(), b.clone()], &[A, B]),
            UnionError::ParamMismatch(B)
        );
    }
}

/// A filter that lost its end on the way would say "not needed" for everything at its end.
#[test]
fn a_filter_that_was_cut_short_stops_the_sweep() {
    for keep in [0, 7] {
        let mut b = filter(B, [255; 8]);
        b.filter.truncate(keep);
        // whichever comes first
        assert_eq!(
            refused(&[filter(A, [1; 8]), b.clone()], &[A, B]),
            UnionError::WrongLength(B)
        );
        assert_eq!(
            refused(&[b, filter(A, [1; 8])], &[A, B]),
            UnionError::WrongLength(B)
        );
    }
    let mut none = filter(A, [0; 8]);
    none.filter.clear();
    none.params.bits = 0;
    assert_eq!(refused(&[none], &[A]), UnionError::WrongLength(A));
}

#[test]
fn a_filter_of_another_time_stops_the_sweep() {
    let sweep = |taken: LeaderTime, now: LeaderTime| {
        let mut b = filter(B, [2; 8]);
        b.taken = taken;
        let mut a = filter(A, [1; 8]);
        a.taken = now;
        union(&[a, b], &groups(&[A, B]), &BTreeSet::new(), now, DAY).map(|u| u.oldest())
    };
    assert_eq!(sweep(at(0), at(24)), Ok(at(0)), "just a day old");
    assert_eq!(sweep(at(0), at(25)), Err(UnionError::Stale(B)));
    assert_eq!(sweep(at(2), at(1)), Err(UnionError::FromTheFuture(B)));
}

/// While an account moves, its rows are in two groups or in half of one. The sweep waits for a week.
#[test]
fn a_move_stops_the_sweep() {
    let filters = [filter(A, [1; 8]), filter(B, [2; 8])];
    let moving = BTreeSet::from([account(7)]);
    assert_eq!(
        union(&filters, &groups(&[A, B]), &moving, at(1), DAY),
        Err(UnionError::MoveInProgress(account(7)))
    );
}

/// What one group needs is needed: no bit gets lost, and none comes from nowhere.
#[test]
fn the_union_has_the_bits_of_all() {
    let mut draw = Draw::new(11);
    for _ in 0..300 {
        let mut filters: Vec<GroupFilter> = [A, B, C]
            .into_iter()
            .map(|g| filter(g, draw.next().to_be_bytes()))
            .collect();
        let expected: Vec<u8> = (0..8)
            .map(|n| filters.iter().fold(0, |all, f| all | f.filter[n]))
            .collect();
        let all = groups(&[A, B, C]);
        let one_way = union(&filters, &all, &BTreeSet::new(), at(1), DAY).unwrap();
        filters.reverse();
        let other_way = union(&filters, &all, &BTreeSet::new(), at(1), DAY).unwrap();
        assert_eq!(one_way.filter(), expected);
        assert_eq!(other_way.filter(), expected);
        assert_eq!(one_way.params(), PARAMS);
    }
}
