//! What a person reads whose account is not paid for much longer, and what her script gets.

use azlin_regbase::{DayStart, LeaderTime};

use super::*;

fn day(secs: u64) -> DayStart {
    DayStart::from_start(LeaderTime::from_secs(secs)).expect("the first second of a day")
}

/// The days are those of the servers, in UTC. RED when a line names another day than the one that the servers sent, or when it leaves out from which
/// day on nobody can store anything.
#[test]
fn each_line_names_the_days_that_the_servers_sent() {
    let (january, february) = (day(1_799_884_800), day(1_802_563_200));
    for (notice, days, value) in [
        (
            AccountNotice::EndsSoon { ends_on: january },
            vec!["2027-01-14"],
            json!({"kind": "ends_soon", "ends_on": "2027-01-14"}),
        ),
        (
            AccountNotice::Ended {
                ended_on: january,
                read_only_from: february,
            },
            vec!["2027-01-14", "2027-02-14"],
            json!({"kind": "ended", "ended_on": "2027-01-14", "read_only_from": "2027-02-14"}),
        ),
        (
            AccountNotice::ReadOnly { ended_on: january },
            vec!["2027-01-14"],
            json!({"kind": "read_only", "ended_on": "2027-01-14"}),
        ),
        (
            AccountNotice::Banned { closes_on: february },
            vec!["2027-02-14"],
            json!({"kind": "banned", "closes_on": "2027-02-14"}),
        ),
    ] {
        let text = text_of(notice);
        for day in days {
            assert!(text.contains(day), "{text}");
        }
        assert_eq!(value_of(notice), value);
    }
}
