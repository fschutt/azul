use super::*;

const T: u64 = 1_800_000_000 / WINDOW_SECONDS * WINDOW_SECONDS;

/// A visitor of whom the test says where he falls: the place, and the zeros behind it.
fn visitor(place: u64, zeros: u32) -> Visitor {
    Visitor(place + (1 << zeros) * PLACES as u64)
}

/// The visitor number `number`, spread as a hash spreads them.
fn any(number: u64) -> Visitor {
    let mixed = (number + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    Visitor((mixed ^ (mixed >> 31)).wrapping_mul(0xbf58_476d_1ce4_e5b9) ^ (mixed >> 29))
}

fn address(number: u64) -> u64 {
    any(number + 1_000_000).0
}

#[test]
fn one_visitor_counts_once_however_often_he_asks() {
    let crowd = Crowd::new(T);
    (0..10_000).for_each(|second| crowd.saw(any(7), T + second / 10));
    assert_eq!((crowd.visitors(T), crowd.standing(T)), (1, Standing::Rare));
    (0..5).for_each(|place| crowd.saw(visitor(place, 0), T));
    assert_eq!(crowd.standing(T), Standing::Shared);
    // The network of one customer is one visitor, and an address of IPv4 is the same in both spellings.
    let lot = Lot::default();
    let of = |address: &str| lot.visitor(address.parse().unwrap());
    assert_eq!((of("2001:db8:1::1"), of("192.0.2.1")), (of("2001:db8:1:ffff::2"), of("::ffff:192.0.2.1")));
    assert_ne!(of("192.0.2.1"), of("192.0.2.2"));
    assert_ne!(of("192.0.2.1"), Lot::default().visitor("192.0.2.1".parse().unwrap()), "each site draws its own key");
}

#[test]
fn many_visitors_are_counted_about_right() {
    for (many, least, most) in [(10u64, 7, 14), (100, 60, 150), (1_000, 600, 1_500), (100_000, 60_000, 150_000)] {
        let crowd = Crowd::new(T);
        (0..many).for_each(|number| crowd.saw(any(number), T));
        let found = crowd.visitors(T);
        assert!((least..=most).contains(&found), "{many}: {found}");
    }
}

#[test]
fn whoever_asked_an_hour_ago_counts_no_more() {
    let crowd = Crowd::new(T);
    (0..30).for_each(|place| crowd.saw(visitor(place, 0), T + 5));
    assert_eq!(crowd.standing(T + WINDOW_SECONDS + 5), Standing::Popular, "the window before counts");
    (0..6).for_each(|place| crowd.saw(visitor(place, 0), T + WINDOW_SECONDS + 5));
    assert_eq!(crowd.standing(T + WINDOW_SECONDS + 5), Standing::Popular);
    assert_eq!(crowd.standing(T + 2 * WINDOW_SECONDS), Standing::Shared, "of the newer window alone, though nobody asked since");
    crowd.saw(visitor(1, 0), T + 2 * WINDOW_SECONDS);
    assert_eq!(crowd.visitors(T + 2 * WINDOW_SECONDS), 6);
    crowd.saw(visitor(1, 0), T + 9 * WINDOW_SECONDS);
    assert_eq!(crowd.visitors(T + 9 * WINDOW_SECONDS), 1, "after a long rest both windows are empty");
    crowd.saw(visitor(2, 0), T + 8 * WINDOW_SECONDS);
    assert_eq!(crowd.visitors(T + 8 * WINDOW_SECONDS), 2, "a clock that was set back a little takes nothing away");
    assert_eq!(crowd.visitors(T), 0, "one that was far ahead counts for nothing");
    crowd.saw(visitor(2, 0), T);
    assert_eq!(crowd.visitors(T), 1);
}

#[test]
fn the_sketch_gives_the_visitors_of_each_address_and_an_address_that_others_vouch_for_has_enough() {
    let mut strangers = Strangers::default();
    assert_eq!((0..4).map(|place| visitors_of(strangers.saw(address(1), visitor(place, 0), T))).collect::<Vec<_>>(), [1, 2, 3, 4]);
    assert_eq!(visitors_of(strangers.saw(address(1), visitor(0, 0), T)), 4, "the same one again");
    assert_eq!(visitors_of(strangers.saw(address(2), visitor(9, 0), T)), 1);
    let bits = strangers.saw(address(1), visitor(9, 0), T + WINDOW_SECONDS);
    assert_eq!((visitors_of(bits), Crowd::of(bits, T).visitors(T), Crowd::of(bits, T).standing(T)), (5, 5, Standing::Shared));
    assert_eq!(visitors_of(strangers.saw(address(1), visitor(10, 0), T + 2 * WINDOW_SECONDS)), 2, "the first window is gone");
    assert_eq!(visitors_of(strangers.saw(address(1), visitor(11, 0), T + 9 * WINDOW_SECONDS)), 1, "and both are after a long rest");
    assert_eq!(Crowd::vouched(T).standing(T), Standing::Shared);
    let gone = Crowd::of(1, T);
    gone.vouch(T + 9 * WINDOW_SECONDS);
    assert_eq!(gone.standing(T + 9 * WINDOW_SECONDS), Standing::Shared);
}

/// Visitors with many addresses fill the sketch so that it forgets: they have no new ones left after that.
#[test]
fn a_sketch_that_forgets_early_forgets_nobody_who_brought_addresses() {
    let mut strangers = Strangers::default();
    let mut brought = 0;
    for round in 0..200u64 {
        for number in 0..40u64 {
            let before = strangers.new;
            _ = strangers.saw(address(1_000 * number + round), Visitor((number << 32) + number), T + round);
            brought += u32::from(strangers.new != before);
        }
    }
    assert_eq!(brought, 40 * u32::from(MOST_OF_A_VISITOR));
    _ = strangers.saw(address(7), Visitor(1 << 32), T + 200 + WINDOW_SECONDS);
    assert_eq!(strangers.new, 1, "the next window counts anew");
}

/// One visitor who makes up addresses: he brings so many, and the ones of the others are counted as before.
#[test]
fn a_visitor_who_makes_up_addresses_fills_nothing() {
    let mut strangers = Strangers::default();
    let one = any(1);
    let taken = (0..100_000).filter(|number| strangers.saw(address(*number), one, T) != 0).count();
    // Some of the rest are taken for asked, by himself: that is one visitor, whatever falls together.
    assert!(taken >= usize::from(MOST_OF_A_VISITOR) && strangers.new == u32::from(MOST_OF_A_VISITOR), "{taken} {}", strangers.new);
    assert!((0..100_000).all(|number| visitors_of(strangers.saw(address(number), one, T)) <= 1));
    let of_others = (2..40).map(|number| visitors_of(strangers.saw(address(200_000), any(number), T))).max().unwrap();
    assert!(of_others >= SHARED_FROM, "{of_others}");
}

/// Many visitors, each with addresses of his own: none of them becomes one that people share, and the memory stays what it is.
#[test]
fn many_visitors_who_make_up_addresses_make_none_of_them_a_shared_one() {
    let mut strangers = Strangers::default();
    let mut shared = 0;
    for number in 0..200_000u64 {
        let bits = strangers.saw(address(number), any(number % 5_000), T + number / 1_000);
        shared += u32::from(visitors_of(bits) >= SHARED_FROM);
    }
    assert_eq!(shared, 0);
    assert_eq!((strangers.cells.len(), strangers.givers.len()), (2 * HALF, GIVERS));
    assert!(strangers.new <= MOST_NEW);
}
