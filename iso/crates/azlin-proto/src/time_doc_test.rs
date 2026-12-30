//! What an operator and AzCtl read about the clock of a server.

use super::*;

/// The words in the document stay the same: alerts and AzCtl go by them.
#[test]
fn a_clock_that_runs_ahead_reads_as_not_certain() {
    let check = TimeCheck {
        clock: ClockState::NotCertain {
            why: ClockDoubt::TooFarOff,
            text: "the clock is 34560000 seconds from the signed time".into(),
        },
        clock_for: Secs::new(90),
        deletions: Deletions::Waiting {
            why: "clock-untrusted".into(),
            text: "the leader does not trust its clock".into(),
        },
        deletions_for: Secs::new(60),
        asked: vec![TimeServer {
            address: "time.example.com:5319".into(),
            operator: "example".into(),
            said: ServerAnswer::Time {
                clock_ahead_ms: 34_560_000_000,
            },
        }],
        entries: EntryTimes::StandStill {
            text: "the leader does not trust its clock".into(),
        },
        others: vec![
            OtherClock {
                server: 2,
                said: ClockSaid::Fits {
                    ahead_of_mine_ms: -34_560_000_000,
                },
                ago: Secs::new(1),
            },
            OtherClock {
                server: 3,
                said: ClockSaid::Wrong,
                ago: Secs::new(1),
            },
        ],
    };
    let json = serde_json::json!({
        "clock": {
            "state": "not_certain",
            "why": "too_far_off",
            "text": "the clock is 34560000 seconds from the signed time",
        },
        "clock_for": 90,
        "deletions": {
            "state": "waiting",
            "why": "clock-untrusted",
            "text": "the leader does not trust its clock",
        },
        "deletions_for": 60,
        "asked": [{
            "address": "time.example.com:5319",
            "operator": "example",
            "said": { "answer": "time", "clock_ahead_ms": 34_560_000_000_i64 },
        }],
        "entries": {
            "state": "stand_still",
            "text": "the leader does not trust its clock",
        },
        "others": [
            {
                "server": 2,
                "said": { "clock": "fits", "ahead_of_mine_ms": -34_560_000_000_i64 },
                "ago": 1,
            },
            { "server": 3, "said": { "clock": "wrong" }, "ago": 1 },
        ],
    });
    assert_eq!(serde_json::to_value(&check).unwrap(), json);
    assert_eq!(serde_json::from_value::<TimeCheck>(json).unwrap(), check);
}

/// A server that said nothing about its clock is not taken for one whose clock is right.
#[test]
fn a_server_that_says_nothing_about_its_clock_is_not_certain() {
    assert_eq!(TimeCheck::default().clock, ClockState::NotSaid);
    assert_eq!(TimeCheck::default().deletions, Deletions::NoneDue);
    assert_eq!(TimeCheck::default().entries, EntryTimes::NotMade);
}
