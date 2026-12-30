use std::collections::BTreeSet;
use std::sync::Arc;

use azlin_proto::units::UnixSecs;

use super::super::short_test::{over_the_quiet_ones, two_disks_quiet};
use super::super::tests::{write, Stage0};
use super::*;

/// What `look` sees of a stage on which every disk counts as up, also the two that are not open: they do not answer.
async fn counting<T>(s: &Stage0, look: impl AsyncFnOnce(&Ctx<'_>) -> T) -> T {
    let now = crate::util::now() + 300;
    let (at, none) = (UnixSecs::new(now), BTreeSet::new());
    let view = View::build(Arc::clone(&s.map), 1, &[], at, &[], &none);
    let cx = Ctx {
        members: &s.members(),
        view: &view,
        budgets: &Budgets::unlimited(),
        now,
        stop: &AtomicBool::new(false),
        repair: false,
        unreadable: &HashSet::new(),
        unrecoverable: &HashSet::new(),
        catalog: None,
        unsaved: &Unsaved::new(super::super::unsaved::Freshness::MayBeBehind),
        refusing: &Refusing::default(),
    };
    look(&cx).await
}

/// A home does not list what it has, and the others have 3 pieces of a chunk. RED when the count ends at that home:
/// nobody hears of the chunk, neither a warning nor an alarm, however long the home stays like that.
#[tokio::test]
async fn a_home_that_does_not_list_hides_no_short_chunk() {
    let s = two_disks_quiet();
    let (c, quiet, others) = over_the_quiet_ones(&s);
    write(&s, &c, &[quiet[0], quiet[1], others[0]]).await;
    let healed = counting(&s, async |cx| heal_pg(cx, c.pg).await).await;
    assert_eq!((healed.lost, healed.not_asked), (1, 1), "{healed:?}");
    assert!(!healed.listed, "the group was not seen whole");
}

/// The home of a missing piece was asked for it and did not answer. RED when that counts as "it does not have it".
#[tokio::test]
async fn a_home_that_does_not_answer_is_not_a_home_without_the_piece() {
    let s = two_disks_quiet();
    let (c, _, _) = over_the_quiet_ones(&s);
    let homes = s.placement(c.pg).disks;
    let here = |pos: u8| (homes[usize::from(pos)], key(c.pg, c.id, pos));
    let need = Need {
        chunk: c.id,
        present: (0..3).map(|pos| (here(pos).0, pos)).collect(),
        missing: vec![3, 4, 5],
        short: true,
        have: 3,
        counts: Counts::Yes,
    };
    let live = Held::Live {
        len: 1,
        blake3: [0; 32],
        epoch: 1,
        written_at: 1,
    };
    let mut held: HashMap<_, _> = (0..3).map(|pos| (here(pos), live)).collect();
    held.extend([here(3), here(4)].map(|asked| (asked, Held::Absent)));
    let two = held.clone();
    let owed = counting(&s, async |cx| rest_of(cx, c.pg, &need, &two, true)).await;
    assert_eq!(owed, Rest::NotAsked);
    held.insert(here(5), Held::Absent);
    let lost = counting(&s, async |cx| rest_of(cx, c.pg, &need, &held, true)).await;
    assert_eq!(lost, Rest::Lost);
}

/// A shard goes from a substitute to its home while the group is counted: the home was listed before it came, and the
/// substitute after it went. RED when the chunk counts as one with 3 shards, which rings as a loss.
#[test]
fn a_shard_that_moves_while_the_lists_are_read_still_counts() {
    let homes = [11, 12, 13, 14, 15, 16].map(Some);
    let mut need = Need {
        chunk: [1; 16],
        present: vec![(11, 0), (12, 1), (13, 2)],
        missing: vec![3, 4, 5],
        short: true,
        have: 3,
        counts: Counts::Yes,
    };
    need.found_at_home(&[], &homes);
    assert!(need.short);
    need.found_at_home(&[3], &homes);
    assert!(!need.short);
    assert_eq!((need.have, &need.missing[..]), (4, &[4, 5][..]));
    assert!(need.present.contains(&(14, 3)), "a rebuild reads it there");
}
