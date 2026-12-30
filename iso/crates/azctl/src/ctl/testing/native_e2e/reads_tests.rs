//! Which reads of a client are judged by the clock, and when one is too slow.

use super::*;

#[test]
fn each_answer_has_its_own_time_and_a_read_without_an_answer_has_none() {
    let took = |ms| Told::Took {
        after_ms: Millis::new(ms),
    };
    let told = [
        Told::HeadNotNow {
            why: orders::Failure {
                kind: FailureKind::NotNow,
                text: String::new(),
            },
        },
        Told::Read {
            id: "a".to_string(),
        },
        took(40),
        Told::NotThere {
            id: "b".to_string(),
        },
        took(900),
        Told::Read {
            id: "c".to_string(),
        },
        took(50),
    ];
    let seen = reads(&told);
    let seen: Vec<_> = seen
        .iter()
        .map(|read| (read.number, read.what, read.took.as_millis()))
        .collect();
    assert_eq!(seen, [(1, Some("a"), 40), (3, Some("c"), 50)]);
}

#[test]
fn a_read_with_enough_pieces_is_in_time_or_it_is_an_error() {
    for (first, limit) in [(false, AT_ONCE), (true, FIRST_AT_ONCE)] {
        assert!(at_once(first, true, limit).is_ok());
        assert!(at_once(first, true, limit + Duration::from_millis(1)).is_err());
    }
    let slow = FIRST_AT_ONCE + Duration::from_millis(1);
    // only the first read of a reader that finds two of three ports dead is let off
    assert!(at_once(true, false, slow).is_ok());
    assert!(at_once(false, false, slow).is_err());
}
