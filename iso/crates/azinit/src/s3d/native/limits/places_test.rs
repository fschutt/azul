use std::time::Duration;

use tokio::sync::oneshot::error::TryRecvError;
use tokio::time::Instant;

use super::*;

fn number(number: usize) -> NonZeroUsize {
    NonZeroUsize::new(number).unwrap()
}

fn places(all: usize, part: usize) -> Places<&'static str> {
    Places::new(Size {
        all: number(all),
        part: number(part),
    })
}

/// Takes places for `who` until he gets no more.
fn all_he_gets(places: &Places<&'static str>, who: &'static str) -> Vec<Place<&'static str>> {
    std::iter::from_fn(|| places.take(&who).ok()).collect()
}

/// RED when somebody who is alone gets everything, or when the next one gets nothing.
#[test]
fn one_alone_gets_a_half_and_the_next_one_finds_a_place() {
    let places = places(8, 1);
    let first = all_he_gets(&places, "a");
    assert_eq!(first.len(), 4);
    assert_eq!(places.take(&"a").unwrap_err(), NoPlace::Share);
    let second = all_he_gets(&places, "b");
    assert_eq!(second.len(), 2);
    let third = all_he_gets(&places, "c");
    assert_eq!(third.len(), 1);
    // whoever holds none gets the last one
    let _last = places.take(&"d").unwrap();
    assert_eq!(places.free(), 0);
    assert_eq!(places.take(&"e").unwrap_err(), NoPlace::Full);
    assert_eq!(places.take(&"b").unwrap_err(), NoPlace::Share);
}

/// RED when what is kept for hours is shared out like what is free again after a second.
#[test]
fn whoever_keeps_his_places_gets_a_fifth() {
    let places = places(100, 4);
    let mut kept = Vec::new();
    let mut each = Vec::new();
    for who in ["a", "b", "c", "d", "e"] {
        let his = all_he_gets(&places, who);
        each.push(his.len());
        kept.extend(his);
    }
    assert_eq!(each, [20, 16, 13, 11, 8]);
    assert_eq!(places.free(), 32);
}

/// The places change hands until everybody who wants many has the same number, however many he asks for.
#[test]
fn everybody_ends_with_the_same_number() {
    let places = places(12, 1);
    let mut held = all_he_gets(&places, "a");
    assert_eq!(held.len(), 6);
    // the work of the oldest place ends, and both ask for all that they can get, the greedy one first
    for _ in 0..50 {
        drop(held.remove(0));
        held.extend(all_he_gets(&places, "a"));
        held.extend(all_he_gets(&places, "b"));
    }
    assert_eq!((places.held_by(&"a"), places.held_by(&"b")), (4, 4));
    assert_eq!(places.free(), 4);
}

fn waits<'a>(
    places: &'a Places<&'static str>,
    who: &'static str,
) -> (
    Number<'a, &'static str>,
    oneshot::Receiver<Place<&'static str>>,
) {
    match places.queue(&who).unwrap() {
        Queued::Waits(number, comes) => (number, comes),
        Queued::Place(_) => panic!("{who} got a place"),
    }
}

/// RED when the line is first come, first served: the greedy one stands in it a hundred times.
#[test]
fn whoever_holds_the_fewest_goes_first() {
    let places = places(3, 1);
    let mut first = all_he_gets(&places, "a");
    assert_eq!(first.len(), 2);
    let other = places.take(&"b").unwrap();
    let (_a, mut greedy) = waits(&places, "a");
    let (_b, mut second) = waits(&places, "b");
    let (_c, mut new) = waits(&places, "c");
    // "a" and "b" came before, and each of them still holds one
    drop(first.pop());
    let _new = new.try_recv().unwrap();
    assert_eq!(greedy.try_recv().unwrap_err(), TryRecvError::Empty);
    assert_eq!(second.try_recv().unwrap_err(), TryRecvError::Empty);
    let (_d, mut newer) = waits(&places, "d");
    // now "a" holds none, like "d", and came before him
    drop(first.pop());
    let _greedy = greedy.try_recv().unwrap();
    assert_eq!(newer.try_recv().unwrap_err(), TryRecvError::Empty);
    drop(other);
    let _second = second.try_recv().unwrap();
    assert_eq!(newer.try_recv().unwrap_err(), TryRecvError::Empty);
}

/// RED when a place gets lost with somebody who left: after a day the node would have none.
#[test]
fn whoever_leaves_takes_no_place_with_him() {
    let places = places(1, 1);
    let held = places.take(&"a").unwrap();
    // the first one leaves the line, the second one is gone without a word, the third one is there
    let (number, _comes) = waits(&places, "b");
    drop(number);
    let (_number, comes) = waits(&places, "c");
    drop(comes);
    let (_last, mut last) = waits(&places, "d");
    drop(held);
    let last = last.try_recv().unwrap();
    assert_eq!(places.held_by(&"c"), 0);
    drop(last);
    assert_eq!(places.free(), 1);
}

/// RED when somebody who has no place and waits for none stays in the memory of the node.
#[test]
fn whoever_has_none_is_forgotten() {
    let places = places(1, 1);
    let held = places.take(&"a").unwrap();
    let (number, comes) = waits(&places, "b");
    drop((held, number, comes));
    let now = places.inner.now();
    assert!(now.of.is_empty(), "{:?}", now.of);
    assert!(now.line.is_empty());
    assert_eq!(now.taken, 0);
}

/// RED when somebody can fill the line and so keep the others out of it.
#[test]
fn the_line_is_shared_out_as_well() {
    let places = places(2, 1);
    let _held = [places.take(&"a").unwrap(), places.take(&"b").unwrap()];
    let mut line = Vec::new();
    let mut told = 0;
    for _ in 0..100 {
        match places.queue(&"a") {
            Ok(Queued::Waits(number, comes)) => line.push((number, comes)),
            Ok(Queued::Place(_)) => panic!("there is no place"),
            Err(why) => {
                assert_eq!(why, NoPlace::Share);
                told += 1;
            }
        }
    }
    // eight may wait, and he holds one place
    assert_eq!((line.len(), told), (4, 96));
    let _new = waits(&places, "c");
}

/// RED when the time in the line has no end, or when nobody says why there is no place.
#[tokio::test(start_paused = true)]
async fn whoever_waits_too_long_hears_why() {
    let places = places(2, 1);
    let _held = [places.take(&"a").unwrap(), places.take(&"b").unwrap()];
    let long = Duration::from_secs(5);
    let start = Instant::now();
    assert_eq!(places.wait(&"a", long).await.unwrap_err(), NoPlace::Share);
    assert_eq!(start.elapsed(), long);
    assert_eq!(places.wait(&"c", long).await.unwrap_err(), NoPlace::Full);
    assert_eq!(start.elapsed(), long * 2);
    assert!(places.inner.now().line.is_empty());
}

#[tokio::test(start_paused = true)]
async fn whoever_waits_gets_the_place_that_comes_free() {
    let places = places(1, 1);
    let held = places.take(&"a").unwrap();
    let start = Instant::now();
    let work = async {
        tokio::time::sleep(Duration::from_secs(2)).await;
        drop(held);
    };
    let (place, ()) = tokio::join!(places.wait(&"b", Duration::from_secs(5)), work);
    let _place = place.unwrap();
    assert_eq!(start.elapsed(), Duration::from_secs(2));
    assert_eq!(places.held_by(&"b"), 1);
}

/// Ten thousand steps in any order. RED when the numbers and the places drift apart, or when somebody stays in the line
/// who may have a place.
#[test]
fn the_numbers_hold_in_any_order() {
    const WHO: [&str; 5] = ["a", "b", "c", "d", "e"];
    for seed in 1..=20_u64 {
        let mut state = seed;
        // the steps are the same in every run
        let mut any = |below: usize| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            usize::try_from(state >> 33).unwrap() % below
        };
        let (all, part) = (1 + any(12), 1 + any(4));
        let places = places(all, part);
        let mut held: Vec<Place<&str>> = Vec::new();
        let mut line = Vec::new();
        for _ in 0..500 {
            let who = WHO[any(WHO.len())];
            match any(4) {
                0 => held.extend(places.take(&who)),
                1 => match places.queue(&who) {
                    Ok(Queued::Place(place)) => held.push(place),
                    Ok(Queued::Waits(number, comes)) => line.push((number, comes)),
                    Err(_) => {}
                },
                2 if !held.is_empty() => {
                    let one = any(held.len());
                    drop(held.swap_remove(one));
                }
                3 if !line.is_empty() => {
                    let one = any(line.len());
                    drop(line.swap_remove(one));
                }
                _ => {}
            }
            let mut still = Vec::new();
            for (number, mut comes) in line {
                match comes.try_recv() {
                    Ok(place) => held.push(place),
                    Err(_) => still.push((number, comes)),
                }
            }
            line = still;
            let now = places.inner.now();
            assert_eq!(now.taken, held.len());
            assert!(now.taken <= all);
            assert_eq!(now.line.len(), line.len());
            for who in WHO {
                let own = now.own(&who);
                let his = held.iter().filter(|place| place.who == who).count();
                assert_eq!(own.held, his);
                assert!(
                    own.waiting == 0
                        || !places
                            .inner
                            .size
                            .allows(own.held, now.free(places.inner.size)),
                    "{who} waits for a place that he may have"
                );
            }
        }
    }
}
