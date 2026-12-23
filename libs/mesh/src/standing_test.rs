use super::*;
use crate::fault::Fault;

fn good(watch: &mut Watch, now: u64) -> Change {
    watch.note(Ok(()), now)
}

fn bad(watch: &mut Watch, now: u64) -> Change {
    watch.note(Err(Failed::NoAnswer(Fault::Late)), now)
}

#[test]
fn a_server_is_up_at_the_first_answer_down_after_three_failures_and_back_after_three_answers() {
    let watch = &mut Watch::default();
    assert!(matches!(watch.standing(), Standing::NotAsked) && !watch.standing().is_known());
    assert_eq!(good(watch, 0), Change::Up);
    assert!(matches!(watch.standing(), Standing::Up { since: 0 }));
    assert_eq!([bad(watch, 1), bad(watch, 2)], [Change::Same; 2]);
    assert!(matches!(watch.standing(), Standing::Doubtful { since: 1, tries: 2, .. }));
    assert!(watch.standing().is_up() && watch.is_turning(2), "two failures are a hiccup");
    assert_eq!(bad(watch, 3), Change::Down);
    assert!(matches!(watch.standing(), Standing::Down { since: 1, tries: 3, why } if matches!(**why, Failed::NoAnswer(Fault::Late))));
    assert!(!watch.standing().is_up() && !watch.is_turning(3), "it is down, and asked at the usual pace");
    assert_eq!([good(watch, 4), good(watch, 5)], [Change::Same; 2]);
    assert!(matches!(watch.standing(), Standing::Returning { since: 4, good: 2 }));
    assert!(!watch.standing().is_up() && watch.is_turning(5));
    assert_eq!(good(watch, 6), Change::Up);
    assert!(!watch.is_turning(6));
    assert_eq!([bad(watch, 7), good(watch, 8), bad(watch, 9), bad(watch, 10)], [Change::Same; 4], "failures count in a row");
}

#[test]
fn a_server_that_goes_down_again_and_again_has_to_answer_longer() {
    let watch = &mut Watch::default();
    assert_eq!(good(watch, 0), Change::Up);
    let mut now = 0;
    for _ in 0..FLAPS {
        for left in (0..DOWN_AFTER).rev() {
            now += 1;
            assert_eq!(bad(watch, now), if left == 0 { Change::Down } else { Change::Same });
        }
        let mut answers = 1;
        now += 1;
        while good(watch, now) == Change::Same {
            now += 1;
            answers += 1;
            assert!(!watch.is_turning(now) || watch.drops.len() < FLAPS);
        }
        assert_eq!(answers, if watch.drops.len() < FLAPS { UP_AFTER } else { UP_AFTER_FLAPS });
    }
    now += FLAP_SECONDS;
    assert_eq!([bad(watch, now), bad(watch, now), bad(watch, now)], [Change::Same, Change::Same, Change::Down]);
    // The oldest of the last three drops is long ago by now.
    assert_eq!([good(watch, now), good(watch, now), good(watch, now)], [Change::Same, Change::Same, Change::Up]);
}

#[test]
fn a_server_that_never_answered_is_known_to_be_down_after_three_failures() {
    let watch = &mut Watch::default();
    for at in 0..u64::from(DOWN_AFTER) {
        assert!(!watch.standing().is_known());
        assert_eq!(bad(watch, at), Change::Same);
    }
    assert!(matches!(watch.standing(), Standing::NoWord { since: 0, tries: DOWN_AFTER, .. }));
    assert!(watch.standing().is_known() && !watch.standing().is_up());
    assert_eq!(good(watch, 9), Change::Up, "one answer is enough for one that was never seen");
}
