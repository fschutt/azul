use super::*;

const NOW: u64 = 1_800_000_000_000;
const DAY: u64 = 86_400_000;

fn at(boot: u64, number: u64) -> At {
    At { boot, number }
}

/// The room of the tests, and its places.
const ROOM: Room = Room::Service;
const PLACES: u64 = ROOM.places() as u64;

fn short(number: u64, weight: Weight, came_ms: u64) -> Short {
    Short { at: at(1, number), room: ROOM, weight, came_ms, line: None, maker: String::new() }
}

/// An ordinary sign-in from a place.
fn sign_in(number: u64, place: &str) -> Short {
    let at_ms = NOW + number * 1_000;
    let line = Line { name: place.into(), first_ms: at_ms, last_ms: at_ms, times: 1 };
    Short { room: Room::SignIn, line: Some(line), ..short(number, Weight::Note, at_ms) }
}

/// As many alerts as the room has places, one each second.
fn full(weight: Weight) -> Numbers {
    let mut numbers = Numbers::default();
    for number in 1..=PLACES {
        assert_eq!(numbers.take(short(number, weight, NOW + number * 1_000), &|_| false), (How::Kept, None));
    }
    numbers
}

fn is_kept(numbers: &Numbers, number: u64) -> bool {
    numbers.kept.iter().any(|kept| kept.at == at(1, number))
}

#[test]
fn a_number_is_new_once_and_a_lower_one_that_was_never_here_is_late() {
    let mut numbers = Numbers::default();
    assert_eq!(numbers.turn(at(5, 1)), Turn::New);
    for number in [1, 2, 4] {
        numbers.write_down(at(5, number), NOW);
    }
    assert_eq!([1, 2, 3, 4, 5].map(|number| numbers.turn(at(5, number))), [Turn::Before, Turn::Before, Turn::Late, Turn::Before, Turn::New]);
    assert_eq!((numbers.turn(at(6, 1)), numbers.turn(at(4, 9))), (Turn::New, Turn::Late), "a later start is higher, whatever its numbers");
    numbers.write_down(at(5, 3), NOW);
    assert_eq!(numbers.starts[0].seen, [(1, 4)]);
}

#[test]
fn one_very_high_number_does_not_make_the_real_watch_unheard() {
    let mut numbers = Numbers::default();
    numbers.write_down(at(5, 1), NOW);
    numbers.write_down(at(u64::MAX, u64::MAX), NOW);
    assert_eq!(numbers.turn(at(5, 2)), Turn::Late);
    numbers.write_down(at(5, u64::MAX), NOW);
    assert_eq!((numbers.turn(at(5, 2)), numbers.were_here(5, 2)), (Turn::Late, 1));
}

#[test]
fn the_numbers_take_a_limited_room_and_what_is_forgotten_stays_known() {
    let mut numbers = Numbers::default();
    for boot in 1..=MOST_STARTS as u64 + 3 {
        numbers.write_down(at(boot, 1), NOW);
    }
    assert_eq!((numbers.starts.len(), numbers.turn(at(3, 1)), numbers.turn(at(3, 2)), numbers.turn(at(4, 1))), (MOST_STARTS, Turn::Forgotten, Turn::Forgotten, Turn::Before));
    let mut gaps = Numbers::default();
    for number in 1..=MOST_RANGES as u64 + 1 {
        gaps.write_down(at(1, number * 2), NOW);
    }
    assert_eq!(gaps.starts[0].seen.len(), MOST_RANGES);
    assert_eq!((gaps.turn(at(1, 3)), gaps.turn(at(1, 5))), (Turn::Before, Turn::Late), "the oldest gap is given up");
}

#[test]
fn a_room_says_how_many_alerts_still_find_a_place_without_one_that_is_only_counted() {
    let mut numbers = Numbers::default();
    let nobody = |_: At| false;
    assert_eq!(numbers.free(ROOM, NOW, &nobody), ROOM.places());
    for number in 1..=PLACES {
        numbers.take(short(number, Weight::Warning, NOW), &nobody);
    }
    assert_eq!(numbers.free(ROOM, NOW, &nobody), 0);
    // a person has seen all: the first half stays for a week
    let everybody = |_: At| true;
    assert_eq!((numbers.free(ROOM, NOW, &everybody), numbers.free(ROOM, NOW + 7 * DAY, &everybody)), (ROOM.places() - ROOM.places() / 2, ROOM.places()));
    let free = numbers.free(ROOM, NOW, &everybody) as u64;
    for number in 1..=free {
        numbers.take(short(PLACES + number, Weight::Warning, NOW), &|at| at.number <= PLACES);
    }
    assert_eq!((numbers.more().len(), numbers.free(ROOM, NOW, &|at| at.number <= PLACES)), (0, 0));
}

#[test]
fn every_alert_that_can_wait_behind_others_still_counts_when_it_comes() {
    // the other server took nothing for a while, and then what needs more rights went first: all odd numbers still wait
    let (mut numbers, waiting) = (Numbers::default(), MOST_WAITING as u64 / 2);
    (1..=waiting).for_each(|number| numbers.write_down(at(1, number * 2), NOW));
    for number in 1..=waiting {
        assert_eq!(numbers.turn(at(1, number * 2 - 1)), Turn::Late, "{number}");
    }
}

#[test]
fn starts_of_the_far_future_do_not_push_the_real_watch_out() {
    let mut numbers = Numbers::default();
    numbers.write_down(at(NOW, 1), NOW);
    for boot in 0..2 * MOST_STARTS as u64 {
        numbers.write_down(at(u64::MAX - boot, 1), NOW);
    }
    assert_eq!((numbers.turn(at(NOW, 2)), numbers.turn(at(NOW, 1)), numbers.starts.len()), (Turn::Late, Turn::Before, MOST_STARTS));
    // near the clock they do, and that is for as long as they are ahead of it
    for boot in 1..=MOST_STARTS as u64 {
        numbers.write_down(at(NOW + boot, 1), NOW);
    }
    assert_eq!(numbers.turn(at(NOW, 2)), Turn::Forgotten);
    assert_eq!(numbers.turn(at(NOW + AHEAD_MS + 1, 1)), Turn::New);
}

#[test]
fn the_first_critical_alerts_stay_and_the_later_ones_are_counted() {
    let mut numbers = full(Weight::Critical);
    for number in PLACES + 1..=600 {
        assert_eq!(numbers.take(short(number, Weight::Critical, NOW + number * 1_000), &|_| false), (How::Counted, None));
    }
    assert!((1..=PLACES).all(|number| is_kept(&numbers, number)));
    assert_eq!(numbers.more(), [More { count: 600 - PLACES, since_ms: NOW + (PLACES + 1) * 1_000, weight: Weight::Critical }]);
    assert_eq!(numbers.turn(at(1, 600)), Turn::Before, "one that was only counted is known too");
    assert_eq!(numbers.were_here(1, 600), 600);
    assert!(!numbers.see_more(&|at| at.number > 1), "the first one was not seen");
    assert!(numbers.see_more(&|_| true) && !numbers.see_more(&|_| true));
}

#[test]
fn of_600_sign_ins_that_ring_the_first_ones_stay_and_of_ordinary_ones_the_last_and_the_others_are_counted() {
    let places = Room::SignIn.places() as u64;
    let after = |weight: Weight| {
        let mut numbers = Numbers::default();
        for number in 1..=600 {
            numbers.take(Short { room: Room::SignIn, ..short(number, weight, NOW + number * 1_000) }, &|_| false);
        }
        numbers
    };
    let critical = after(Weight::Critical);
    assert!((1..=600).all(|number| is_kept(&critical, number) == (number <= places)));
    assert_eq!(critical.more(), [More { count: 600 - places, since_ms: NOW + (places + 1) * 1_000, weight: Weight::Critical }]);
    let mut ordinary = after(Weight::Note);
    assert!((1..=600).all(|number| is_kept(&ordinary, number) == (number > 600 - places)));
    assert_eq!(ordinary.more(), [More { count: 600 - places, since_ms: NOW + 1_000, weight: Weight::Note }]);
    // one that rings takes the place of an ordinary one
    assert_eq!(ordinary.take(Short { room: Room::SignIn, ..short(601, Weight::Critical, NOW + DAY) }, &|_| false).0, How::Kept);
}

#[test]
fn the_first_sign_in_from_a_place_stays_however_often_it_comes_back() {
    let mut numbers = Numbers::default();
    assert_eq!(numbers.take(sign_in(1, "home"), &|_| false), (How::Kept, None));
    assert_eq!(numbers.take(sign_in(2, "stranger"), &|_| false), (How::Kept, None));
    for number in 3..=102 {
        assert_eq!(numbers.take(sign_in(number, "stranger"), &|_| false), (How::Kept, Some(at(1, number - 1))));
    }
    let line = |name: &str, first: u64, last: u64, times: u64| Line { name: name.into(), first_ms: NOW + first * 1_000, last_ms: NOW + last * 1_000, times };
    assert_eq!(numbers.lines().collect::<Vec<_>>(), [(at(1, 1), &line("home", 1, 1, 1)), (at(1, 102), &line("stranger", 2, 102, 101))]);
    assert!(numbers.more().is_empty());
}

#[test]
fn a_sign_in_that_others_from_many_places_push_out_is_counted() {
    let places = Room::SignIn.places() as u64;
    let mut numbers = Numbers::default();
    numbers.take(sign_in(1, "stranger"), &|_| false);
    numbers.take(sign_in(2, "stranger"), &|_| false);
    for number in 3..=places + 2 {
        numbers.take(sign_in(number, &format!("place {number}")), &|_| false);
    }
    assert!(!is_kept(&numbers, 2) && is_kept(&numbers, 3));
    // the line counts as one, from its first sign-in on
    assert_eq!(numbers.more(), [More { count: 1, since_ms: NOW + 1_000, weight: Weight::Note }]);
    // the count of the notes goes when a person has seen the notes too
    assert!(!numbers.see_more(&|at| at.number > 3) && numbers.see_more(&|_| true));
}

#[test]
fn in_a_full_room_the_loudest_one_gives_places_to_another() {
    let of = |number: u64, maker: &str| Short { maker: maker.into(), ..short(number, Weight::Critical, NOW + number * 1_000) };
    let mut numbers = Numbers::default();
    for number in 1..=600 {
        numbers.take(of(number, "azrun"), &|_| false);
    }
    assert_eq!(numbers.more()[0].count, 600 - PLACES);
    // the newest one of azrun that was kept goes and is counted, the first ones stay
    assert_eq!(numbers.take(of(601, "azci"), &|_| false), (How::Kept, Some(at(1, PLACES))));
    assert!(is_kept(&numbers, 1) && is_kept(&numbers, 601));
    assert_eq!(numbers.more()[0].count, 600 - PLACES + 1);
    // until both have the same: then the first ones stay
    let kept = (602..=700).filter(|number| numbers.take(of(*number, "azci"), &|_| false).0 == How::Kept).count() as u64;
    assert_eq!(kept + 1, PLACES / 2);
    assert_eq!(numbers.take(of(701, "azrun"), &|_| false).0, How::Counted);
    // a warning moves nothing that is critical
    assert_eq!(numbers.take(Short { weight: Weight::Warning, ..of(702, "another") }, &|_| false).0, How::Counted);
}

#[test]
fn notes_and_critical_alerts_are_counted_apart() {
    let mut numbers = full(Weight::Note);
    numbers.take(short(501, Weight::Note, NOW + DAY), &|_| false);
    (502..=501 + PLACES).for_each(|number| {
        numbers.take(short(number, Weight::Critical, NOW + DAY), &|_| false);
    });
    numbers.take(short(600, Weight::Critical, NOW + 2 * DAY), &|_| false);
    let more = [More { count: 1, since_ms: NOW + 2 * DAY, weight: Weight::Critical }, More { count: PLACES + 1, since_ms: NOW + 1_000, weight: Weight::Note }];
    assert_eq!(numbers.more(), more);
}

#[test]
fn a_full_room_leaves_the_places_of_the_others_free() {
    let mut numbers = full(Weight::Critical);
    for (number, room) in (601..).zip([Room::SignIn, Room::Program, Room::Child, Room::Ends]) {
        assert_eq!(numbers.take(Short { room, ..short(number, Weight::Note, NOW + DAY) }, &|_| true), (How::Kept, None), "{room:?}");
    }
    assert!(numbers.more().is_empty());
    // and a critical alert of the full room takes no place of the lighter ones in the others
    assert_eq!(numbers.take(short(700, Weight::Critical, NOW + DAY), &|_| false), (How::Counted, None));
}

#[test]
fn a_critical_alert_takes_the_place_of_the_newest_warning_and_it_is_counted() {
    let mut numbers = full(Weight::Warning);
    assert_eq!(numbers.take(short(501, Weight::Warning, NOW + DAY), &|_| false).0, How::Counted);
    assert_eq!(numbers.take(short(502, Weight::Critical, NOW + DAY), &|_| false), (How::Kept, Some(at(1, PLACES))));
    assert!(is_kept(&numbers, 1) && is_kept(&numbers, 502));
    assert_eq!(numbers.more(), [More { count: 2, since_ms: NOW + PLACES * 1_000, weight: Weight::Warning }]);
}

#[test]
fn the_oldest_note_makes_room_and_is_counted_when_nobody_saw_it_and_a_note_moves_nothing_heavier() {
    let mut numbers = full(Weight::Note);
    assert_eq!(numbers.take(short(501, Weight::Note, NOW + DAY), &|_| true), (How::Kept, Some(at(1, 1))));
    assert!(numbers.more().is_empty(), "a person has seen it");
    assert_eq!(numbers.take(short(502, Weight::Note, NOW + DAY), &|_| false), (How::Kept, Some(at(1, 2))));
    assert_eq!(numbers.more(), [More { count: 1, since_ms: NOW + 2_000, weight: Weight::Note }]);
    let mut numbers = full(Weight::Warning);
    assert_eq!(numbers.take(short(501, Weight::Note, NOW + DAY), &|_| true).0, How::Counted);
}

#[test]
fn what_a_person_has_seen_makes_room_but_the_first_ones_stay_for_a_week() {
    let mut numbers = full(Weight::Critical);
    // the first half stays
    assert_eq!(numbers.take(short(501, Weight::Critical, NOW + DAY), &|_| true), (How::Kept, Some(at(1, PLACES / 2 + 1))));
    assert!(numbers.more().is_empty(), "a person has seen it");
    assert_eq!(numbers.take(short(502, Weight::Critical, NOW + 8 * DAY), &|_| true), (How::Kept, Some(at(1, 1))), "after a week the oldest goes first");
}

#[test]
fn numbers_that_no_watch_gives_are_counted_without_a_fault() {
    let mut numbers = Numbers::default();
    numbers.write_down(at(1, 0), NOW);
    assert_eq!((numbers.were_here(1, 0), numbers.were_here(1, 5), numbers.were_here(1, u64::MAX)), (0, 0, 0));
    numbers.write_down(at(1, u64::MAX), NOW);
    assert_eq!((numbers.were_here(1, 5), numbers.were_here(1, u64::MAX), numbers.were_here(2, 5)), (0, 1, 0));
}

#[test]
fn a_time_reads_as_a_date() {
    assert_eq!(clock(0), "1970-01-01 00:00 UTC");
    assert_eq!(clock(NOW), "2027-01-15 08:00 UTC");
    assert_eq!(clock(1_709_164_800_000 + 8_040_000), "2024-02-29 02:14 UTC");
    assert_eq!(clock(1_735_689_599_000), "2024-12-31 23:59 UTC");
}
