//! Which packs a cleaning takes, with packs that exist only in the index.

use std::collections::BTreeSet;

use super::*;
use crate::{
    dedup::Trusted,
    ids::{PackClass, PackId, PackSummary},
    index::{
        samples_test::{chunk, entry, id, index, live, pack, space},
        ChunkIndex,
    },
    units::Percent,
};

fn plan(packs: &[PackSummary], needed: &[u16]) -> Plan {
    let live = live(5, needed.iter().map(|number| chunk(*number)));
    plan_for(&index(5, packs), &live, &knows(&[]), &Rules::default()).unwrap()
}

/// A device that has stored these packs itself.
fn knows(packs: &[PackSummary]) -> Trusted {
    let mut trusted = Trusted::new(space(7));
    for pack in packs {
        trusted.stored(pack);
    }
    trusted
}

fn plan_for(
    index: &ChunkIndex,
    live: &LiveChunks,
    trusted: &Trusted,
    rules: &Rules,
) -> Result<Plan, NoCleaning> {
    Plan::new(index, live, &BTreeSet::new(), trusted, rules)
}

fn old_packs(job: &Job) -> BTreeSet<PackId> {
    job.from.iter().map(|rest| rest.pack.id()).collect()
}

const MIB: u32 = 1024 * 1024;

#[test]
fn a_pack_is_put_together_with_others_below_half() {
    let half = pack(1, 2 * MIB, &[(1, MIB), (2, 1000)]);
    let below = pack(2, 2 * MIB, &[(3, MIB - 1), (4, 1000)]);
    let below_too = pack(3, 2 * MIB, &[(5, 100), (6, 1000)]);
    let plan = plan(&[half, below, below_too], &[1, 3, 5]);
    assert!(plan.emptied.is_empty());
    assert_eq!(plan.jobs.len(), 1);
    assert_eq!(old_packs(&plan.jobs[0]), BTreeSet::from([id(2), id(3)]));
    assert_eq!(plan.jobs[0].why, Why::Room);
}

#[test]
fn a_pack_without_a_needed_chunk_is_taken_out_and_not_copied() {
    let plan = plan(&[pack(1, MIB, &[(1, 500)]), pack(2, MIB, &[(2, 500)])], &[]);
    assert_eq!(plan.emptied, BTreeSet::from([id(1), id(2)]));
    assert!(plan.jobs.is_empty());
}

/// Two devices have stored the same chunk at the same time. One of them cleans up. It knows that its own copy is
/// right, so that one stays, whichever of the two comes first in the index.
#[test]
fn of_two_copies_the_known_one_is_kept() {
    let copies = [1, 2].map(|number| pack(number, 1200, &[(1, 1000)]));
    let live = live(5, [chunk(1)]);
    for own in [0, 1] {
        let trusted = knows(&copies[own..=own]);
        let plan = plan_for(&index(5, &copies), &live, &trusted, &Rules::default()).unwrap();
        assert_eq!(plan.emptied, BTreeSet::from([copies[1 - own].id]));
        assert!(plan.jobs.is_empty());
    }
}

/// A third device knows neither of them. Perhaps one of the lists is false, so both stay. When little is left in
/// their packs, they do not come into the same new one.
#[test]
fn of_two_copies_that_nobody_here_has_opened_none_is_dropped() {
    let copies = [1, 2].map(|number| pack(number, 4 * MIB, &[(1, 1000)]));
    let plan = plan(&copies, &[1]);
    assert!(plan.emptied.is_empty());
    assert_eq!(plan.jobs.len(), 2);
    for job in &plan.jobs {
        assert_eq!(job.from.len(), 1);
    }
}

/// A small pack is mostly padding. Alone it would be copied into one of the same length, at every cleaning.
#[test]
fn a_small_pack_alone_is_left_as_it_is() {
    let small = |number| pack(number, 256 * 1024, &[(number, 1000)]);
    assert!(plan(&[small(1)], &[1]).jobs.is_empty());
    let two = plan(&[small(1), small(2)], &[1, 2]);
    assert_eq!(two.jobs.len(), 1);
    assert_eq!(two.jobs[0].old_len(), 512 * 1024);
}

#[test]
fn packs_of_different_kinds_are_not_put_together() {
    let mut preview = pack(1, MIB, &[(1, 1000)]);
    preview.class = PackClass::Derived;
    let mut packs = vec![preview];
    packs.extend((2..5).map(|number| pack(number, MIB, &[(number, 1000)])));
    let plan = plan(&packs, &[1, 2, 3, 4]);
    let kinds: BTreeSet<PackClass> = plan.jobs.iter().map(|job| job.class).collect();
    assert_eq!(
        kinds,
        BTreeSet::from([PackClass::Content, PackClass::Derived])
    );
    for job in &plan.jobs {
        assert!(job.from.iter().all(|rest| rest.pack.class == job.class));
    }
}

/// Ten packs with 1 MiB each go into new packs of at most 4 MiB.
#[test]
fn a_new_pack_does_not_get_too_long() {
    let packs: Vec<PackSummary> = (1..=10)
        .map(|number| pack(number, 3 * MIB, &[(number, MIB)]))
        .collect();
    let needed: Vec<u16> = (1..=10).collect();
    let plan = plan(&packs, &needed);
    assert_eq!(plan.jobs.len(), 4);
    let all: usize = plan.jobs.iter().map(|job| job.from.len()).sum();
    assert_eq!(all, 10);
    assert!(plan.jobs.iter().all(|job| job.from.len() <= 3));
}

#[test]
fn the_most_room_comes_first_and_the_rest_later() {
    let mut packs = vec![pack(1, MIB, &[(1, 1000)])];
    packs.extend((2..=9).map(|number| pack(number, 4 * MIB, &[(number, MIB + 500_000)])));
    let needed: Vec<u16> = (1..=9).collect();
    let live = live(5, needed.iter().map(|number| chunk(*number)));
    let rules = Rules {
        most_new: 2,
        ..Rules::default()
    };
    let index = index(5, &packs);
    let some = plan_for(&index, &live, &knows(&[]), &rules).unwrap();
    let all = plan_for(&index, &live, &knows(&[]), &Rules::default()).unwrap();
    assert_eq!(some.jobs.len(), 2);
    assert_eq!(some.jobs.len() + some.later, all.jobs.len());
    assert_eq!(all.later, 0);
    assert_eq!(some.jobs[..], all.jobs[..2]);
}

#[test]
fn a_held_pack_is_not_copied() {
    let packs = [1, 2, 3].map(|number| pack(number, MIB, &[(number, 1000)]));
    let live = live(5, [1, 2, 3].map(chunk));
    let held = BTreeSet::from([id(2)]);
    let index = index(5, &packs);
    let plan = Plan::new(&index, &live, &held, &knows(&[]), &Rules::default()).unwrap();
    assert_eq!(old_packs(&plan.jobs[0]), BTreeSet::from([id(1), id(3)]));
}

/// Without a cleaning no pack goes. Each of these states could come from a fault.
#[test]
fn a_doubt_ends_the_cleaning_before_it_begins() {
    let packs = [pack(1, MIB, &[(1, 1000)])];
    let index = index(5, &packs);
    let rules = Rules::default();
    let new = |live: &LiveChunks| plan_for(&index, live, &knows(&[]), &rules);

    // A file has a chunk that no pack has.
    let missing = BTreeSet::from([chunk(77)]);
    let hole = live(5, [chunk(1), chunk(77)]);
    assert_eq!(new(&hole), Err(NoCleaning::Missing(missing.clone())));
    // The person has heard that it is lost.
    assert!(new(&hole.without_the_lost(&missing)).is_ok());

    // The files were read before the entry that wrote the index.
    let old = NoCleaning::OldFiles {
        index: entry(5),
        files: entry(4),
    };
    assert_eq!(new(&live(4, [chunk(1)])), Err(old));

    // The list of the files came out empty.
    let no_versions: [Result<Needs, Unclear>; 0] = [];
    let empty = LiveChunks::of(space(7), entry(5), no_versions).unwrap();
    assert_eq!(new(&empty), Err(NoCleaning::NoFiles));
    // The space really has none any more.
    let removed = LiveChunks::of_no_files(space(7), entry(5));
    assert_eq!(new(&removed).unwrap().emptied, BTreeSet::from([id(1)]));

    let other = LiveChunks::of_no_files(space(8), entry(5));
    assert_eq!(new(&other), Err(NoCleaning::OtherSpace));
}

#[test]
fn the_floor_can_be_changed() {
    let packs = [1, 2].map(|number| pack(number, MIB, &[(number, MIB / 4)]));
    let live = live(5, [1, 2].map(chunk));
    for (floor, jobs) in [(25, 0), (26, 1)] {
        let rules = Rules {
            floor: Percent::new(floor).unwrap(),
            ..Rules::default()
        };
        let plan = plan_for(&index(5, &packs), &live, &knows(&[]), &rules).unwrap();
        assert_eq!(plan.jobs.len(), jobs, "{floor} %");
    }
}
