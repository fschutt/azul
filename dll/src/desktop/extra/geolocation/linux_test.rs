//! An app that lets go of the place is not asked for it again, also when the computer stands still.

use std::{sync::mpsc::channel, time::Duration};

use super::imp::{follow, Word};

#[test]
fn the_end_does_not_wait_for_the_next_place() {
    let (speak, hear) = channel();
    let (ended, end) = channel();
    // the bus is still there, as in the thread that waits for its signals
    let bus = speak.clone();
    std::thread::spawn(move || {
        let mut places = Vec::new();
        follow(&hear, |place| places.push(place));
        drop(hear);
        ended.send(places).expect("the test waits");
    });
    speak.send(Word::Place(1)).expect("a place");
    speak.send(Word::LetGo).expect("the app lets go");
    let places = end
        .recv_timeout(Duration::from_secs(20))
        .expect("the thread ended without a further place");
    assert_eq!(places, [1]);
    assert!(
        bus.send(Word::Place(2)).is_err(),
        "nobody hears a place after the end"
    );
}

#[test]
fn a_bus_that_goes_ends_it_too() {
    let (speak, hear) = channel();
    speak.send(Word::Over).expect("the bus goes");
    follow(&hear, |_: u32| panic!("no place came"));
}
