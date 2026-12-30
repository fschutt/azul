use super::super::tests::map12;
use super::*;

const NOW: UnixSecs<NodeClock> = UnixSecs::new(1_000);

fn away(disks: impl IntoIterator<Item = DiskId>) -> BTreeSet<DiskId> {
    disks.into_iter().collect()
}

/// Disk 3 goes and comes back.
fn blink(returns: &Returns) -> Goes {
    let map = map12();
    let gone = returns.look(away([3]), &map, NOW);
    assert_eq!(gone, Change::Others);
    match returns.look(away([]), &map, NOW) {
        Change::Back(disks, goes) => {
            assert_eq!(disks, [3]);
            goes
        }
        other => panic!("{other:?}"),
    }
}

fn fresh() -> Returns {
    let returns = Returns::default();
    // the first look is no change
    assert_eq!(returns.look(away([]), &map12(), NOW), Change::Nothing);
    returns
}

/// A server comes and goes every few seconds, and a disk of another one is dead. The first return stops the pass
/// that runs. The next ones wait until the groups at 4 of 6 were worked on, and some time for the others. RED when
/// each return stops a pass: with large disks no pass ever gets to its first rebuild.
#[tokio::test(start_paused = true)]
async fn a_server_that_comes_and_goes_does_not_stop_every_pass() {
    let returns = fresh();
    assert_eq!(blink(&returns), Goes::Ends);

    returns.begins(returns.seen());
    for _ in 0..10 {
        tokio::time::advance(Duration::from_secs(600)).await;
        assert_eq!(blink(&returns), Goes::On);
        assert_eq!(returns.give_way(), Goes::On);
    }
    returns.urgent_done();
    assert_eq!(blink(&returns), Goes::On);
    tokio::time::advance(LEAST_REST).await;
    // the ones that had to wait stop it now, once
    assert_eq!(returns.give_way(), Goes::Ends);
    assert_eq!(returns.give_way(), Goes::On);
    assert_eq!(blink(&returns), Goes::On);

    // a pass that went to its end owes nothing
    returns.pass_ended();
    assert_eq!(blink(&returns), Goes::Ends);
}

/// A pass moves one disk full of old shards, which takes hours. A return had to wait, and the loop that reads who is
/// away sees nothing new. RED when only the pass itself asks: it asks between two disks.
#[tokio::test(start_paused = true)]
async fn a_return_that_had_to_wait_gets_its_turn_without_another_change() {
    let returns = fresh();
    assert_eq!(blink(&returns), Goes::Ends);
    returns.begins(returns.seen());
    returns.urgent_done();
    assert_eq!(blink(&returns), Goes::On);
    let look = || returns.look(away([]), &map12(), NOW);
    assert_eq!(look(), Change::Nothing);
    tokio::time::advance(LEAST_REST).await;
    assert_eq!(look(), Change::Waited);
    assert_eq!(look(), Change::Nothing);
}

/// Nobody came back, so there is no reason to end.
#[tokio::test(start_paused = true)]
async fn a_pass_without_a_return_goes_on() {
    let returns = fresh();
    assert_eq!(blink(&returns), Goes::Ends);
    returns.begins(returns.seen());
    returns.urgent_done();
    tokio::time::advance(LEAST_REST).await;
    assert_eq!(returns.give_way(), Goes::On);
}

/// The disk comes back after the pass took its view, in which the disk is away. RED when this pass takes the looks:
/// it finds nothing to bring home, and the next pass does not look.
#[test]
fn a_return_after_the_view_is_for_the_next_pass() {
    let returns = fresh();
    let pass = returns.seen();
    let _ = blink(&returns);
    assert_eq!(returns.take(pass), None);
    let next = returns.seen();
    let first = returns.take(next).unwrap();
    assert_eq!(first.until, NOW.plus(LATE_WRITERS_SECS));

    // it comes back once more while that pass looks: the end of the look does not wipe the new one
    let _ = blink(&returns);
    assert!(returns.looked(next, first, Look::Done));
    assert!(returns.take(returns.seen()).is_some());
}

/// Looks that move something go on, and those that move nothing come to an end.
#[test]
fn looks_that_move_nothing_come_to_an_end() {
    let returns = fresh();
    let _ = blink(&returns);
    let seen = returns.seen();
    for look in 1..=LOOKS {
        for _ in 0..3 {
            let first = returns.take(seen).unwrap();
            assert!(returns.looked(seen, first, Look::Moved));
        }
        let first = returns.take(seen).unwrap();
        assert_eq!(returns.looked(seen, first, Look::Stuck), look < LOOKS);
    }
    assert_eq!(returns.take(seen), None);
}

/// The operator took a disk that was away out of the map. RED when that counts as a return: it stops a pass, and
/// nothing is there to bring home.
#[test]
fn a_disk_that_left_the_map_is_not_back() {
    let returns = fresh();
    let mut map = map12();
    assert_eq!(returns.look(away([3]), &map, NOW), Change::Others);
    map.disks.retain(|disk| disk.id != 3);
    assert_eq!(returns.look(away([]), &map, NOW), Change::Others);
    assert_eq!(returns.take(returns.seen()), None);
}
