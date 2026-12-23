use super::*;

const ADA: &str = "aa11";
const NOW: u64 = 1_000_000;

#[test]
fn a_newer_key_of_somebody_else_ends_the_wish_and_an_older_one_does_not() {
    let mut wish = NewKey::NotAsked.after_a_broken_copy(7);
    assert_eq!(wish.look(ADA, 2, Some(6), NOW + 10_000), Due::NotYet, "the wait begins with the first look");
    assert_eq!(wish.look(ADA, 2, Some(7), NOW + 20_000), Due::Make);
    assert_eq!(wish.look(ADA, 2, Some(8), NOW + 20_000), Due::NotYet);
    assert_eq!(wish, NewKey::NotAsked);
}

#[test]
fn a_hundred_devices_do_not_all_make_a_key_at_once() {
    let first_half_second = (0..100)
        .filter(|n| {
            let mut wish = NewKey::NotAsked.after_a_broken_copy(7);
            let device = format!("{n:064x}");
            let _ = wish.look(&device, 100, None, NOW); // drop: this look only begins the wait
            wish.look(&device, 100, None, NOW + 500) == Due::Make
        })
        .count();
    assert!((1..30).contains(&first_half_second), "{first_half_second}");
}

#[test]
fn when_the_service_takes_no_more_keys_the_one_at_hand_is_used_for_a_minute() {
    let wish = NewKey::NotAsked.after_a_broken_copy(7);
    let mut later = wish.after_too_many(true, NOW);
    assert_eq!(later.look(ADA, 2, Some(3), NOW + REFUSED_PAUSE_MS - 1), Due::NotYet);
    assert_eq!(later.look(ADA, 2, Some(3), NOW + REFUSED_PAUSE_MS), Due::Make);
    assert_eq!(wish.after_too_many(false, NOW), wish, "without a key nothing can be written: ask again");
    assert_eq!(NewKey::Now.after_too_many(true, NOW), NewKey::Now);
}

#[test]
fn a_second_broken_copy_keeps_the_wait_and_the_higher_epoch() {
    let wish = NewKey::UnlessNewer { bad: 9, from_ms: Some(NOW) };
    assert_eq!(wish.after_a_broken_copy(4), wish);
    assert_eq!(wish.after_a_broken_copy(12), NewKey::UnlessNewer { bad: 12, from_ms: Some(NOW) });
    assert_eq!(NewKey::Now.after_a_broken_copy(12), NewKey::Now);
}
