use std::thread;

use super::*;

const LOGIN: Login = Login { flags: 0, charset: 45, deprecate_eof: false };

fn soon() -> Instant {
    Instant::now() + Duration::from_millis(150)
}

/// Takes a place in the front; a new connection is there at once.
fn take(places: &Places<u32>) -> Option<Option<u32>> {
    let given = places.wait(LOGIN, &[], soon(), Turn::Last)?;
    Some(match given {
        Given::Rested(one) => Some(one.conn),
        Given::Open { instead } => {
            places.opened(Opened::Dialled);
            instead.map(|one| one.conn)
        }
    })
}

fn rest(places: &Places<u32>, conn: u32) {
    places.rest(Resting { login: LOGIN, sets: Vec::new(), conn, since: Instant::now(), most: Duration::from_secs(30) });
    places.leave(Place::Front);
}

#[test]
fn the_app_has_as_many_as_it_uses_up_to_the_word_of_the_owner() {
    let places = Places::<u32>::new(6);
    for _ in 0..6 {
        assert_eq!(take(&places), Some(None));
    }
    assert_eq!(take(&places), None, "the seventh");
    rest(&places, 7);
    assert_eq!(take(&places), Some(Some(7)), "one that rests is taken before a new one");
    // The ones that rest count: with other settings the oldest of them is given for the new one.
    (1..=6).for_each(|conn| rest(&places, conn));
    let other = Login { flags: 2, ..LOGIN };
    assert!(matches!(places.wait(other, &[], soon(), Turn::Last), Some(Given::Open { instead: Some(Resting { conn: 1, .. }) })));
}

/// However many there are, most of them are for the pages.
#[test]
fn the_background_has_less_than_half() {
    for (limit, most) in [(1, 1), (2, 1), (3, 1), (4, 1), (5, 2), (8, 3), (16, 7), (32, 8), (MOST, 8)] {
        let places = Places::<u32>::new(limit);
        let spare = |what| places.spare(what, LOGIN, &[]).inspect(|_| places.opened(Opened::Dialled)).is_some();
        let has = (0..limit).filter(|n| spare(if n % 2 == 0 { Background::Refresh } else { Background::Ahead })).count();
        assert_eq!(has, most, "of {limit}");
        assert_eq!(places.most_ahead(), most.min(AHEAD_MOST));
    }
}

#[test]
fn the_background_leaves_two_free_and_gives_way() {
    let places = Places::<u32>::new(5);
    let spare = |what| places.spare(what, LOGIN, &[]).inspect(|_| places.opened(Opened::Dialled)).is_some();
    assert_eq!([Background::Refresh, Background::Ahead, Background::Refresh].map(spare), [true, true, false]);
    assert!(!places.is_wanted());
    assert_eq!([take(&places), take(&places), take(&places)], [Some(None); 3]);
    thread::scope(|scope| {
        let page = scope.spawn(|| take(&places));
        while !places.is_wanted() {
            thread::yield_now();
        }
        assert!(!spare(Background::Ahead));
        places.leave(Place::Behind(Background::Refresh));
        assert_eq!(page.join().unwrap(), Some(None));
    });
    assert!(!places.is_wanted());
}

#[test]
fn who_came_first_is_the_first_and_one_that_got_nothing_keeps_its_turn() {
    let places = Places::<u32>::new(1);
    assert_eq!(take(&places), Some(None));
    let order = Mutex::new(Vec::new());
    thread::scope(|scope| {
        for (name, turn) in [(1, Turn::Last), (2, Turn::Last), (0, Turn::First)] {
            let (places, order) = (&places, &order);
            scope.spawn(move || {
                let given = places.wait(LOGIN, &[], Instant::now() + Duration::from_secs(5), turn);
                assert!(given.is_some());
                order.lock().unwrap().push(name);
                thread::sleep(Duration::from_millis(20));
                rest(places, 1);
            });
            thread::sleep(Duration::from_millis(50));
        }
        rest(&places, 1);
    });
    assert_eq!(order.into_inner().unwrap(), [0, 1, 2]);
}

#[test]
fn what_the_database_refuses_is_the_most_until_it_takes_more() {
    let places = Places::<u32>::new(64);
    for _ in 0..3 {
        assert_eq!(take(&places), Some(None));
    }
    assert!(matches!(places.wait(LOGIN, &[], soon(), Turn::Last), Some(Given::Open { instead: None })));
    places.refused();
    places.leave(Place::Front);
    let wait_for = |pause: Duration| places.lock().refused.as_mut().unwrap().pause = pause;
    wait_for(PAUSE_MOST);
    assert_eq!(take(&places), None, "three is what it takes");
    assert!(places.spare(Background::Refresh, LOGIN, &[]).is_none());
    rest(&places, 3);
    assert_eq!(take(&places), Some(Some(3)));
    let ago = |time: Duration| places.lock().refused.as_mut().unwrap().at = Instant::now().checked_sub(time).unwrap();
    assert_eq!(take(&places), None);
    ago(PAUSE);
    places.opened(Opened::Renewed);
    assert_eq!(take(&places), None, "one that was made new says nothing about one more");
    wait_for(PAUSE);
    assert_eq!((take(&places), take(&places)), (Some(None), Some(None)), "one more is tried, and the next one at once when it took that");
    for (pause, most) in [(PAUSE * 2, 5), (PAUSE * 4, 5)] {
        assert!(matches!(places.wait(LOGIN, &[], soon(), Turn::Last), Some(Given::Open { instead: None })));
        places.refused();
        places.leave(Place::Front);
        let refused = places.lock().refused.unwrap();
        assert_eq!((refused.pause, refused.most), (pause, most), "a database that stays full is asked less and less often");
        ago(pause);
    }
    places.waited(Duration::ZERO, None);
    assert!(places.words().unwrap().contains("the database refused more than 5 from"), "{:?}", places.words());
    ago(SHORT);
    assert!(places.spare(Background::Refresh, LOGIN, &[]).is_none(), "five is what there is");
    ago(LEARNED);
    assert!(places.spare(Background::Refresh, LOGIN, &[]).is_some(), "it is forgotten");
    assert_eq!(places.most(&places.lock()), 64);
}

/// Nothing of this site is open, so nothing comes free: it is tried again, and not at once.
#[test]
fn a_database_that_is_full_with_others_is_asked_again_after_a_pause() {
    let places = Places::<u32>::new(64);
    assert!(places.wait(LOGIN, &[], soon(), Turn::Last).is_some());
    places.refused();
    places.leave(Place::Front);
    let began = Instant::now();
    assert!(places.wait(LOGIN, &[], began + Duration::from_secs(120), Turn::First).is_some());
    assert!((PAUSE..Duration::from_secs(60)).contains(&(began.elapsed() + Duration::from_millis(5))), "{:?}", began.elapsed());
    for _ in 0..9 {
        places.refused();
        places.leave(Place::Front);
    }
    // However often it refused: with none of its own a page cannot do without. The pause that it has learned by now is a whole minute.
    let began = Instant::now();
    assert!(places.wait(LOGIN, &[], began + Duration::from_secs(120), Turn::First).is_some());
    assert!(began.elapsed() < Duration::from_secs(30), "{:?}", began.elapsed());
}

#[test]
fn the_servers_that_run_the_app_share_what_the_database_takes() {
    let places = Places::<u32>::new(64);
    let most = || places.most(&places.lock());
    assert_eq!(most(), 64);
    places.database_says(151, 0);
    assert_eq!(most(), 64);
    places.set_servers(3);
    assert_eq!(most(), 44);
    places.database_says(151, 25);
    assert_eq!(most(), 7, "25 for this user, and something is left for the owner");
    places.set_servers(1);
    assert_eq!(most(), 22);
    places.database_says(0, 0);
    assert_eq!(most(), 64, "a TiDB says 0");
    assert!(!places.has_to_ask());
}

/// Whether the database counts as away hangs on this: one that is only being opened says nothing about it.
#[test]
fn a_site_has_a_connection_only_when_one_is_open() {
    let places = Places::<u32>::new(4);
    assert!(!places.has_any());
    assert!(matches!(places.wait(LOGIN, &[], soon(), Turn::Last), Some(Given::Open { .. })));
    assert!(!places.has_any(), "it is only being opened");
    places.opened(Opened::Dialled);
    assert!(places.has_any());
    places.leave(Place::Front);
    assert!(!places.has_any());
    assert!(places.spare(Background::Refresh, LOGIN, &[]).is_some());
    assert!(!places.has_any(), "the one of the background is only being opened");
    places.opened(Opened::Dialled);
    assert!(places.has_any(), "one of the background is one too");
}

#[test]
fn no_more_than_a_few_are_opened_at_the_same_time() {
    let places = Places::<u32>::new(64);
    for _ in 0..OPENING_MOST {
        assert!(matches!(places.wait(LOGIN, &[], soon(), Turn::Last), Some(Given::Open { .. })));
    }
    assert!(places.wait(LOGIN, &[], soon(), Turn::Last).is_none());
    places.opened(Opened::Dialled);
    assert!(places.wait(LOGIN, &[], soon(), Turn::Last).is_some());
}

#[test]
fn at_a_tidb_the_background_takes_nothing_from_the_pages() {
    let places = Places::<u32>::new(MOST);
    places.set_tidb(true);
    for _ in 0..AHEAD_AT_TIDB {
        assert!(places.spare(Background::Ahead, LOGIN, &[]).inspect(|_| places.opened(Opened::Dialled)).is_some());
    }
    assert!(places.spare(Background::Ahead, LOGIN, &[]).is_none());
    assert_eq!((0..MOST).filter(|_| take(&places) == Some(None)).count(), MOST);
    assert!(!places.is_wanted());
    let small = Places::<u32>::new(MOST);
    small.set_tidb(true);
    small.database_says(40, 0);
    assert_eq!((0..40).filter(|_| small.spare(Background::Ahead, LOGIN, &[]).inspect(|_| small.opened(Opened::Dialled)).is_some()).count(), AHEAD_MOST, "one that takes few is treated as every other");
    let of_owner = Places::<u32>::new(2);
    of_owner.set_tidb(true);
    let spare = || of_owner.spare(Background::Ahead, LOGIN, &[]).inspect(|_| of_owner.opened(Opened::Dialled)).is_some();
    assert_eq!((spare(), spare()), (true, false), "his number is the whole one");
}
