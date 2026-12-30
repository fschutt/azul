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
    let seen = reads(&told).unwrap();
    let seen: Vec<_> = seen
        .iter()
        .map(|read| (read.number, read.what, read.took.as_millis()))
        .collect();
    let expected = [(1, Some("a"), 40), (2, Some("b"), 900), (3, Some("c"), 50)];
    assert_eq!(seen, expected);
}

#[test]
fn an_answer_without_its_time_is_an_error() {
    let read = Told::Read {
        id: "a".to_string(),
    };
    let took = Told::Took {
        after_ms: Millis::new(40),
    };
    assert!(reads(&[read.clone(), took.clone()]).is_ok());
    for told in [
        vec![read.clone()],
        vec![read.clone(), read.clone(), took.clone()],
        vec![took],
    ] {
        assert!(reads(&told).is_err(), "{told:?}");
    }
}

/// The limit does not ask how many nodes the client may reach: one that runs is enough for an answer.
#[test]
fn every_kind_of_read_has_a_limit() {
    let patience = Duration::from_secs(30);
    let limits = [
        (ReadKind::of(0, true), FIRST_AT_ONCE),
        (ReadKind::of(1, true), AT_ONCE),
        (ReadKind::of(0, false), patience + FIRST_AT_ONCE),
        (ReadKind::of(1, false), patience + FIRST_AT_ONCE),
    ];
    for (kind, limit) in limits {
        assert!(in_time(kind, patience, limit).is_ok(), "{kind:?}");
        let late = limit + Duration::from_millis(1);
        assert!(in_time(kind, patience, late).is_err(), "{kind:?}");
    }
}
