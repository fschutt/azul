use std::time::{Duration, Instant};

use super::links::{Links, Secret, Trade, LINK_LIFE};

/// The word in an address, as somebody reads it out of the list of programs.
fn word_in(address: &str) -> &str {
    address.split_once("?enter=").expect("the address carries a word").1
}

/// Another account reads the address in the list of programs, after the browser was in.
#[test]
fn a_link_that_the_browser_used_lets_nobody_else_in() {
    let (links, now) = (Links::default(), Instant::now());
    let address = links.address(41000, Secret::from_random([7; 16]), now);
    assert_eq!(address, "http://127.0.0.1:41000/?enter=07070707070707070707070707070707");
    assert_eq!(links.trade(word_in(&address), now), Trade::Entered);
    assert_eq!(links.trade(word_in(&address), now), Trade::Refused);
}

/// Somebody finds the address in a log or a terminal that nobody opened.
#[test]
fn a_link_that_nobody_used_stops_working_after_a_minute() {
    let (links, made) = (Links::default(), Instant::now());
    let last = links.address(41000, Secret::from_random([1; 16]), made);
    let late = links.address(41000, Secret::from_random([2; 16]), made);
    assert_eq!(links.trade(word_in(&last), made + LINK_LIFE - Duration::from_millis(1)), Trade::Entered);
    assert_eq!(links.trade(word_in(&late), made + LINK_LIFE), Trade::Refused);
}

#[test]
fn a_word_that_this_run_never_made_lets_nobody_in() {
    let (links, now) = (Links::default(), Instant::now());
    let address = links.address(41000, Secret::from_random([1; 16]), now);
    for word in ["", "01", "00000000000000000000000000000000", &word_in(&address)[..31], &format!("{}0", word_in(&address))] {
        assert_eq!(links.trade(word, now), Trade::Refused, "{word}");
    }
    assert_eq!(links.trade(word_in(&address), now), Trade::Entered, "a wrong guess does not spend the real one");
}

/// The Copy button is pressed again and again: the newest link works, and the list does not grow.
#[test]
fn the_newest_of_many_links_works() {
    let (links, now) = (Links::default(), Instant::now());
    let made: Vec<String> = (0..100).map(|n| links.address(41000, Secret::from_random([n; 16]), now)).collect();
    assert_eq!(links.trade(word_in(&made[99]), now), Trade::Entered);
    assert_eq!(links.trade(word_in(&made[0]), now), Trade::Refused);
}

#[test]
fn a_secret_that_is_written_to_a_log_says_nothing() {
    assert_eq!(format!("{:?}", Secret::from_random([7; 16])), "Secret(..)");
    let links = Links::default();
    let _ = links.address(41000, Secret::from_random([7; 16]), Instant::now());
    assert_eq!(format!("{links:?}"), "Links(..)");
}
