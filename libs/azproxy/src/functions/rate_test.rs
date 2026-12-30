use super::*;

const THREE_A_MINUTE: Rate = Rate { count: 3, per_seconds: 60 };

#[test]
fn as_many_calls_as_the_rate_says_and_then_one_when_there_is_room_again() {
    let mut rates = Rates::default();
    for _ in 0..3 {
        rates.take("f", "a", THREE_A_MINUTE, 1, 1_000_000).unwrap();
    }
    assert_eq!(rates.take("f", "a", THREE_A_MINUTE, 1, 1_000_000), Err(20));
    // Another key has its own measure, and a refused call costs nothing.
    rates.take("f", "b", THREE_A_MINUTE, 1, 1_000_000).unwrap();
    assert_eq!(rates.take("f", "a", THREE_A_MINUTE, 1, 1_019_000), Err(1));
    rates.take("f", "a", THREE_A_MINUTE, 1, 1_020_000).unwrap();
    assert!(rates.take("f", "a", THREE_A_MINUTE, 1, 1_020_000).is_err());
}

#[test]
fn an_address_may_use_the_rate_several_times() {
    let mut rates = Rates::default();
    for _ in 0..15 {
        rates.take("f", "a", THREE_A_MINUTE, 5, 0).unwrap();
    }
    assert!(rates.take("f", "a", THREE_A_MINUTE, 5, 0).is_err());
}

#[test]
fn a_flood_of_keys_shares_one_measure_and_makes_no_memory() {
    let mut rates = Rates::default();
    for number in 0..MOST_KEYS {
        rates.take("f", &number.to_string(), THREE_A_MINUTE, 1, 5_000).unwrap();
    }
    let answers: Vec<bool> = (0..10).map(|number| rates.take("f", &format!("new {number}"), THREE_A_MINUTE, 1, 5_000).is_ok()).collect();
    assert_eq!(answers.iter().filter(|ok| **ok).count(), 3);
    // Another function has its own.
    rates.take("g", "new", THREE_A_MINUTE, 1, 5_000).unwrap();
    assert!(rates.full_at.len() <= MOST_KEYS + 2);
    // The keys whose measure is full again make room.
    rates.take("f", "late", THREE_A_MINUTE, 1, 200_000).unwrap();
    assert!(rates.full_at.contains_key("f late") && rates.full_at.len() < 10);
}

/// One customer of a provider has 65,536 blocks of the size that counts as one address.
#[test]
fn a_flood_from_one_network_holds_back_that_network_and_nobody_else() {
    let mut rates = Rates::default();
    for number in 0..MOST_KEYS {
        rates.take("f", &format!("2001:db8:1:{number:x}::/64"), THREE_A_MINUTE, 1, 5_000).unwrap();
    }
    let mut free = |network: &str| (0xf000..0xf00a).filter(|number| rates.take("f", &format!("{network}:{number:x}::/64"), THREE_A_MINUTE, 1, 5_000).is_ok()).count();
    assert_eq!((free("2001:db8:1"), free("2001:db8:2")), (3, 3));
    for guest in ["203.0.113.7", "198.51.100.7", "a 192.0.2.7"] {
        rates.take("f", guest, THREE_A_MINUTE, 1, 5_000).unwrap();
    }
    assert_eq!((network_of("a 203.0.113.7"), network_of("u person")), (Some("203.0.113.0/24".to_string()), None));
}

#[test]
fn an_odd_rate_is_no_panic() {
    let mut rates = Rates::default();
    for rate in [Rate { count: 0, per_seconds: 0 }, Rate { count: u64::MAX, per_seconds: 1 }, Rate { count: 1, per_seconds: u64::MAX }] {
        let _ = rates.take("f", "a", rate, u64::MAX, 0);
        let _ = rates.take("f", "a", rate, 1, u64::MAX / 4);
    }
}
