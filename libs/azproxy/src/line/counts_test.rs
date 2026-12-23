use super::*;

const TEN: Rate = Rate::new(10, 60);

fn address(number: u32) -> Who {
    Who::Address(IpAddr::from(number.to_be_bytes()))
}

#[test]
fn a_rate_holds_in_every_window_and_not_only_between_its_borders() {
    let counts = Counts::default();
    let who = [(address(1), TEN)];
    // Ten at the end of one minute.
    for at in 0..10 {
        assert_eq!(counts.spend("x", 1, &who, 59_000 + at), Ok(()));
    }
    assert!(counts.spend("x", 1, &who, 59_500).is_err());
    // A second later another minute has begun by the clock: nearly all of the ten are still in the last 60 seconds.
    let wait = counts.spend("x", 1, &who, 60_500).unwrap_err();
    assert!((1..=12).contains(&wait), "{wait}");
    // At every moment of two hours no 60 seconds have much more than ten.
    let (counts, mut done) = (Counts::default(), Vec::new());
    for at in (0..7_200_000u64).step_by(250) {
        if counts.spend("x", 1, &who, at).is_ok() {
            done.push(at);
        }
    }
    let most = done.iter().map(|from| done.iter().filter(|at| (*from..from + 60_000).contains(at)).count()).max().unwrap();
    assert!((10..=13).contains(&most), "{most}");
    assert!(done.len() > 1_000, "{}", done.len());
}

#[test]
fn a_refusal_counts_for_nobody_and_says_when_to_come_back() {
    let counts = Counts::default();
    let both = [(address(1), TEN), (Who::Site, Rate::new(15, 60))];
    let other = [(address(2), TEN), (Who::Site, Rate::new(15, 60))];
    counts.spend("x", 10, &both, 0).unwrap();
    // The site has room for five: six are refused, and the address did not pay for them.
    assert!(counts.spend("x", 6, &other, 0).is_err());
    assert_eq!(counts.spend("x", 5, &other, 0), Ok(()));
    let wait = counts.spend("x", 5, &other, 0).unwrap_err();
    assert_eq!(counts.spend("x", 5, &[(address(2), TEN)], 0), Ok(()));
    assert_eq!(wait, 80, "the next minute begins with fifteen, and five of them are out of reach after a third of it");
    assert!(counts.spend("y", 1, &other, 0).is_ok(), "another thing has its own count");
}

#[test]
fn what_was_waited_for_is_given_then() {
    for before in [1u64, 5, 10] {
        for start in [0u64, 7_000, 59_999] {
            let counts = Counts::default();
            let who = [(address(1), TEN)];
            for _ in 0..10 / before {
                counts.spend("x", before, &who, start).unwrap();
            }
            let mut at = start;
            let mut tries = 0;
            while let Err(wait) = counts.spend("x", before, &who, at) {
                at += wait * 1_000;
                tries += 1;
                assert!(tries <= 4, "{before} {start} {at}");
            }
            assert!(at - start <= 121_000);
        }
    }
}

#[test]
fn a_flood_of_keys_shares_one_count_and_pushes_nobody_out() {
    let counts = Counts::default();
    let known = [(address(0xFFFF_FFFF), TEN)];
    counts.spend("x", 10, &known, 0).unwrap();
    let mut let_in = 0;
    for number in 0..MOST_KEYS as u32 + 5_000 {
        let_in += usize::from(counts.spend("x", 1, &[(address(number), TEN)], 10).is_ok());
    }
    assert_eq!(let_in, MOST_KEYS - 1 + 10);
    assert!(counts.spend("x", 1, &known, 20).is_err(), "it is still over");
    assert!(counts.state().windows.len() <= MOST_KEYS + 2);
    // Two windows later there is room again.
    assert_eq!(counts.spend("x", 1, &[(address(u32::MAX - 9), TEN)], 200_000), Ok(()));
    assert!(counts.state().windows.len() < 10);
}

#[test]
fn what_is_held_counts_until_it_is_dropped() {
    let counts = Arc::new(Counts::default());
    let limits = |who: u32| [(address(who), 2), (Who::Site, 3)];
    let (one, two) = (counts.hold("socket", &limits(1)).unwrap(), counts.hold("socket", &limits(1)).unwrap());
    assert!(counts.hold("socket", &limits(1)).is_none());
    let three = counts.hold("socket", &limits(2)).unwrap();
    assert!(counts.hold("socket", &limits(3)).is_none(), "the site is full");
    assert_eq!(counts.held("socket", &Who::Site), 3);
    drop((one, two, three));
    assert_eq!((counts.held("socket", &Who::Site), counts.state().held.len()), (0, 0));
}

#[test]
fn bytes_that_passed_are_counted_afterwards() {
    let counts = Counts::default();
    let limits = [(address(1), Rate::new(1_000, 60))];
    assert!(counts.add("bytes", 900, &limits, 0));
    assert!(!counts.add("bytes", 900, &limits, 1), "it is over now");
    assert!(counts.is_over("bytes", &address(1), Rate::new(1_000, 60), 30_000));
    assert!(!counts.is_over("bytes", &address(1), Rate::new(1_000, 60), 180_000));
}

#[test]
fn a_network_is_the_first_48_bits() {
    let of = |text: &str| network_of(text.parse().unwrap());
    assert_eq!(of("2001:db8:1:2::3"), Some(Who::Network("2001:db8:1::".parse().unwrap())));
    assert_eq!(of("2001:db8:1:ffff::3"), of("2001:db8:1:2::3"));
    assert_ne!(of("2001:db8:2:2::3"), of("2001:db8:1:2::3"));
    assert_eq!((of("192.0.2.1"), of("::ffff:192.0.2.1")), (None, None));
}

#[test]
fn a_part_has_what_its_sockets_have_and_goes_with_the_last() {
    let shares = Shares::default();
    let whose = |site: &str, who: u32| [Part::Site(site.into()), Part::From(address(who))];
    let (one, two) = (whose("a", 1), whose("b", 1));
    shares.enter(&one);
    shares.enter(&two);
    shares.change(&one, 0, 100);
    shares.change(&two, 0, 50);
    shares.change(&one, 100, 30);
    assert_eq!((shares.of(&one[0]), shares.of(&one[1])), (Use { bytes: 30, sockets: 1 }, Use { bytes: 80, sockets: 2 }));
    shares.leave(&one, 30);
    assert_eq!((shares.of(&one[0]), shares.of(&one[1])), (Use::default(), Use { bytes: 50, sockets: 1 }));
    shares.leave(&two, 50);
    assert!(shares.parts().is_empty());
}

#[test]
fn what_cost_nothing_is_given_back_and_a_refusal_says_which_limit_is_full() {
    let counts = Counts::default();
    let ask = |now_ms: u64| counts.spend_or_full(&[("wide", 1, Who::Site, Rate::new(3, 60)), ("narrow", 1, address(1), Rate::new(2, 60))], now_ms);
    let (first, second) = (ask(0).unwrap(), ask(0).unwrap());
    assert_eq!(ask(0), Err(Full { at: 1, who: address(1), wait_s: 90 }));
    counts.give_back(&first);
    let third = ask(0).unwrap();
    assert_eq!(ask(0), Err(Full { at: 1, who: address(1), wait_s: 90 }));
    // The window has ended meanwhile, and what was before counts for the part that is still reached.
    let _fourth = ask(90_000).unwrap();
    counts.give_back(&second);
    counts.give_back(&third);
    let fifth = ask(90_000).unwrap();
    assert!(ask(90_000).is_err());
    // Much later there is nothing left to take back.
    assert!(ask(600_000).is_ok());
    counts.give_back(&fifth);
    assert!(ask(600_000).is_ok() && ask(600_000).is_err());
}

#[test]
fn what_is_given_back_leaves_no_place_behind() {
    let counts = Counts::default();
    for number in 0..MOST_KEYS as u32 + 100 {
        let charged = counts.spend_or_full(&[("x", 1, address(number), TEN), ("x", 1, Who::Site, Rate::new(u64::MAX, 60))], 0).unwrap();
        counts.give_back(&charged);
    }
    assert!(counts.state().windows.is_empty());
}

/// An address and its network that both find no room are the same count: charged once, given back once.
#[test]
fn who_finds_no_room_is_charged_once_and_all_of_them_have_a_rate_of_their_own() {
    let counts = Counts::with_rest(3);
    for number in 0..MOST_KEYS as u32 {
        counts.spend("x", 1, &[(address(number), TEN)], 0).unwrap();
    }
    let network = Who::Network("2001:db8:1::".parse().unwrap());
    let ask = || counts.spend_or_full(&[("x", 1, address(u32::MAX), TEN), ("x", 1, network.clone(), Rate::new(40, 60))], 0);
    let charged: Vec<Charged> = (0..30).map(|_| ask().unwrap()).collect();
    assert!(ask().is_err_and(|full| full.who == Who::Rest), "thirty: three times ten");
    counts.give_back(&charged[0]);
    assert!(ask().is_ok() && ask().is_err());
}
