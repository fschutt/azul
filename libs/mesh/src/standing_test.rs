use super::*;

#[test]
fn a_server_is_up_at_the_first_answer_down_after_three_failures_and_back_after_three_answers() {
    let mut standing = Standing::default();
    assert!(!standing.is_known());
    assert_eq!(standing.note(true, 0), Some(true));
    assert_eq!([standing.note(false, 1), standing.note(false, 2)], [None, None]);
    assert!(standing.is_up() && standing.is_turning(2), "two failures are a hiccup");
    assert_eq!(standing.note(false, 3), Some(false));
    assert!(!standing.is_turning(3), "it is down, and asked at the usual pace");
    assert_eq!([standing.note(true, 4), standing.note(true, 5)], [None, None]);
    assert!(standing.is_turning(5));
    assert_eq!(standing.note(true, 6), Some(true));
    assert!(!standing.is_turning(6));
    assert_eq!([standing.note(false, 7), standing.note(true, 8), standing.note(false, 9), standing.note(false, 10)], [None; 4], "failures count in a row");
}

#[test]
fn a_server_that_goes_down_again_and_again_has_to_answer_longer() {
    let mut standing = Standing::default();
    standing.note(true, 0);
    let mut now = 0;
    for _ in 0..FLAPS {
        for _ in 0..DOWN_AFTER {
            now += 1;
            standing.note(false, now);
        }
        assert!(!standing.is_up());
        let mut answers = 0;
        while !standing.is_up() {
            now += 1;
            answers += 1;
            standing.note(true, now);
            assert!(!standing.is_turning(now) || standing.drops.len() < FLAPS);
        }
        assert_eq!(answers, if standing.drops.len() < FLAPS { UP_AFTER } else { UP_AFTER_FLAPS });
    }
    now += FLAP_SECONDS;
    for _ in 0..DOWN_AFTER {
        standing.note(false, now);
    }
    assert_eq!([standing.note(true, now), standing.note(true, now)], [None, None]);
    // The oldest of the last three drops is long ago by now.
    assert_eq!(standing.note(true, now), Some(true));
}

#[test]
fn a_server_that_never_answered_is_known_to_be_down_after_three_failures() {
    let mut standing = Standing::default();
    for at in 0..u64::from(DOWN_AFTER) {
        assert!(!standing.is_known());
        assert_eq!(standing.note(false, at), None);
    }
    assert!(standing.is_known() && !standing.is_up());
}
