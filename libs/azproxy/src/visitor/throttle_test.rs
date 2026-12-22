use super::*;

fn ip(text: &str) -> Option<IpAddr> {
    Some(text.parse().unwrap())
}

#[test]
fn a_stranger_who_guesses_does_not_lock_the_owner_of_the_account_out() {
    let mut throttle = Throttle::default();
    for turn in 0..PASSWORD.pair {
        assert!(throttle.enter(&PASSWORD, "anna", ip("203.0.113.1"), None, 100 + u64::from(turn)).is_ok());
    }
    assert_eq!(throttle.enter(&PASSWORD, "anna", ip("203.0.113.1"), None, 110).unwrap_err(), 100 + WINDOW_SECONDS - 110);
    assert!(throttle.enter(&PASSWORD, "anna", ip("198.51.100.1"), None, 110).is_ok());
    assert!(throttle.enter(&MAIL, "anna", ip("203.0.113.1"), None, 110).is_ok(), "another action counts for itself");
    assert!(throttle.enter(&PASSWORD, "anna", ip("203.0.113.1"), None, 100 + WINDOW_SECONDS).is_ok());
}

#[test]
fn one_address_on_many_accounts_and_many_addresses_on_one_account_are_counted_too() {
    let mut throttle = Throttle::default();
    for turn in 0..PASSWORD.address {
        // One subscriber has a whole /64.
        assert!(throttle.enter(&PASSWORD, &format!("user-{turn}"), ip(&format!("2001:db8::{turn:x}")), None, 100).is_ok());
    }
    assert!(throttle.enter(&PASSWORD, "one-more", ip("2001:db8::ffff"), None, 100).is_err());
    assert!(throttle.enter(&PASSWORD, "one-more", ip("2001:db8:0:1::1"), None, 100).is_ok());
    for turn in 0..PASSWORD.account {
        assert!(throttle.enter(&PASSWORD, "anna", ip(&format!("203.0.113.{turn}")), None, 100).is_ok());
    }
    assert!(throttle.enter(&PASSWORD, "anna", ip("198.51.100.77"), None, 100).is_err());
}

#[test]
fn a_right_password_takes_its_count_back() {
    let mut throttle = Throttle::default();
    for turn in 0..200u64 {
        let done = throttle.enter(&PASSWORD, "anna", ip("203.0.113.1"), None, 100 + turn).unwrap();
        throttle.succeeded(&done);
    }
    for turn in 0..200u64 {
        let done = throttle.enter(&PASSWORD, "bob", ip("203.0.113.1"), None, 100 + turn).unwrap();
        throttle.undo(&done);
    }
}

#[test]
fn the_counts_never_grow_past_their_cap() {
    let mut throttle = Throttle::default();
    for turn in 0..PASSWORD.pair {
        let _ = throttle.enter(&PASSWORD, "anna", ip("203.0.113.1"), None, 100 + u64::from(turn));
    }
    for turn in 0..40_000u32 {
        let _ = throttle.enter(&PASSWORD, &format!("user-{turn}"), ip(&format!("10.{}.{}.{}", turn >> 16, (turn >> 8) & 255, turn & 255)), None, 100);
        assert!(throttle.counts.len() <= MOST_COUNTS);
    }
    assert!(throttle.enter(&PASSWORD, "anna", ip("203.0.113.1"), None, 110).is_err(), "a flood of new names does not wash a full count away");
}

#[test]
fn strangers_cannot_shut_a_person_out_of_a_browser_that_is_known() {
    let mut throttle = Throttle::default();
    for turn in 0..PASSWORD.account {
        assert!(throttle.enter(&PASSWORD, "anna", ip(&format!("203.0.113.{turn}")), None, 100).is_ok());
    }
    assert!(throttle.enter(&PASSWORD, "anna", ip("198.51.100.1"), None, 100).is_err());
    for _ in 0..PASSWORD.pair {
        assert!(throttle.enter(&PASSWORD, "anna", ip("198.51.100.1"), Some("laptop"), 100).is_ok());
    }
    assert!(throttle.enter(&PASSWORD, "anna", ip("198.51.100.1"), Some("laptop"), 100).is_err(), "the known browser has a count of its own");
}

#[test]
fn a_look_counts_nothing() {
    let mut throttle = Throttle::default();
    for _ in 0..100 {
        assert!(throttle.look(&PASSWORD, ip("203.0.113.1"), 100).is_ok());
    }
    for turn in 0..PASSWORD.address {
        assert!(throttle.enter(&PASSWORD, &format!("user-{turn}"), ip("203.0.113.1"), None, 100).is_ok());
    }
    assert_eq!(throttle.look(&PASSWORD, ip("203.0.113.1"), 110), Err(100 + WINDOW_SECONDS - 110));
}

#[test]
fn visitors_whose_address_nobody_knows_do_not_share_the_count_of_an_address() {
    let mut throttle = Throttle::default();
    for turn in 0..200 {
        assert!(throttle.enter(&PASSWORD, &format!("user-{turn}"), None, None, 100).is_ok());
        assert!(throttle.look(&PASSWORD, None, 100).is_ok());
    }
    for _ in 0..PASSWORD.account {
        assert!(throttle.enter(&PASSWORD, "anna", None, None, 100).is_ok());
    }
    let full = throttle.enter(&PASSWORD, "anna", None, None, 100);
    assert!(full.is_err(), "the count of the account holds");
    // A success of one visitor does not clear what others tried.
    let mut throttle = Throttle::default();
    for _ in 0..PASSWORD.account - 1 {
        throttle.enter(&PASSWORD, "anna", None, None, 100).unwrap();
    }
    let done = throttle.enter(&PASSWORD, "anna", None, None, 100).unwrap();
    throttle.succeeded(&done);
    assert!(throttle.enter(&PASSWORD, "anna", None, None, 100).is_ok() && throttle.enter(&PASSWORD, "anna", None, None, 100).is_err());
}
