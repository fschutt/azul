//! The limits as numbers: what fits always fits, what all fill together stays small, a peer's own room is nobody else's.

use super::*;

fn at(seconds: u64) -> (Instant, Instant) {
    let began = Instant::now();
    (began, began + Duration::from_secs(seconds))
}

#[test]
fn the_largest_message_has_room_whatever_the_app_asked_for() {
    for max_frame in [0, 1, 64 * KIB, 256 * KIB, MIB, 16 * MIB, 300 * MIB, u32::MAX as usize] {
        let limits = Limits::of(max_frame);
        for size in [limits.came, limits.goes] {
            let most = limits.max_frame + OVERHEAD;
            assert!(size.own <= MAX_OWN + OVERHEAD && size.own <= size.share, "{limits:?}");
            assert!(most <= size.share && size.share <= size.pool, "{limits:?}");
            assert!(size.pool <= Semaphore::MAX_PERMITS && u32::try_from(size.pool).is_ok(), "{limits:?}");
        }
    }
}

#[test]
fn all_peers_together_fill_little() {
    // the phone companion and a review with others take frames of 256 KiB, the rest 16 MiB
    assert!(Limits::of(256 * KIB).total() <= 200 * MIB, "{} MiB", Limits::of(256 * KIB).total() / MIB);
    assert!(Limits::of(16 * MIB).total() <= 1024 * MIB, "{} MiB", Limits::of(16 * MIB).total() / MIB);
}

#[test]
fn a_peer_keeps_its_own_room_when_others_have_filled_the_rest() {
    let size = Size { own: 100, share: 400, pool: 600 };
    let pool = Arc::new(Semaphore::new(size.pool));
    let strangers: Vec<Room> = (0..3).map(|_| Room::new(size, &pool)).collect();
    let mut held = Vec::new();
    for room in &strangers {
        while let Some(taken) = room.try_take(50) {
            held.push(taken);
        }
        assert!(room.taken() <= size.own + size.share);
    }
    assert_eq!(strangers.iter().map(Room::taken).sum::<usize>(), 3 * size.own + size.pool);
    let member = Room::new(size, &pool);
    assert!(member.is_short(1));
    let mine = member.try_take(100).expect("its own room");
    assert!(member.try_take(1).is_none());
    drop(mine);
    assert!(member.try_take(1).is_some());
    drop(held);
    assert_eq!(pool.available_permits(), size.pool, "and all of it comes back");
}

#[tokio::test]
async fn what_waits_gets_the_first_room_there_is_and_the_impossible_is_said() {
    let size = Size { own: 100, share: 400, pool: 400 };
    let pool = Arc::new(Semaphore::new(size.pool));
    let (one, other) = (Room::new(size, &pool), Room::new(size, &pool));
    assert!(one.take(401).await.is_none(), "it never fits");
    let all = other.take(400).await.expect("it is free");
    let own = one.take(100).await.expect("its own");
    let short = Duration::from_millis(20);
    assert!(tokio::time::timeout(short, one.take(100)).await.is_err(), "nothing is free");
    // its own room, given back, is enough for a small one, and not for a large one
    assert!(tokio::time::timeout(short, one.take(300)).await.is_err());
    drop(own);
    let own = tokio::time::timeout(short, one.take(100)).await.expect("at once").expect("its own");
    drop(all);
    let shared = tokio::time::timeout(short, one.take(300)).await.expect("at once").expect("of all");
    drop((own, shared));
    assert_eq!((one.taken(), other.taken(), pool.available_permits()), (0, 0, 400), "one that gave up waiting holds nothing");
}

#[test]
fn slow_is_not_stuck() {
    let (began, soon) = at(29);
    assert!(!is_stuck(began, soon, 0), "it has a while");
    let (began, now) = at(60);
    assert!(is_stuck(began, now, 0));
    assert!(is_stuck(began, now, 60 * 1024), "a byte now and then");
    assert!(!is_stuck(began, now, 60 * 4 * 1024), "a very slow line");
}

#[test]
fn many_may_come_at_once_and_then_so_many_in_a_second() {
    let begin = Instant::now();
    let mut pace = Pace::new(begin);
    let taken = |pace: &mut Pace, now: Instant| (0..1_000).filter(|_| pace.may(now)).count();
    assert_eq!(taken(&mut pace, begin), BURST as usize);
    assert_eq!(taken(&mut pace, begin + Duration::from_secs(1)), PER_SECOND as usize);
    assert_eq!(taken(&mut pace, begin + Duration::from_secs(3_600)), BURST as usize, "a quiet hour saves up no more");
}

#[tokio::test]
async fn what_has_happened_is_known_before_and_after() {
    let once = Arc::new(Once::default());
    assert!(!once.is_set());
    let waiting = tokio::spawn({
        let once = once.clone();
        async move { once.wait().await }
    });
    tokio::task::yield_now().await;
    once.set();
    waiting.await.expect("it is woken");
    once.wait().await;
    assert!(once.is_set());
}
