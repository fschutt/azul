use azlin_proto::units::{ByteSize, NodeClock, Secs, UnixSecs};

use super::{ServedToday, TodayFull, TodayLimits};

const DAY: i64 = 86_400;

fn at(day: i64, second: i64) -> UnixSecs<NodeClock> {
    UnixSecs::new(day * DAY + second)
}

fn table() -> ServedToday<&'static str, u32> {
    ServedToday::new(TodayLimits {
        accounts: 2,
        links_of_an_account: 3,
    })
}

#[test]
fn f19_a_link_is_counted_for_one_day() {
    let mut today = table();
    let mib = ByteSize::mib(1);
    assert_eq!(today.served(&"anna", &1, at(9, 0)), ByteSize::ZERO);
    assert_eq!(today.count("anna", 1, mib, at(9, 10)), Ok(mib));
    assert_eq!(
        today.count("anna", 1, mib, at(9, DAY - 1)),
        Ok(ByteSize::mib(2))
    );
    assert_eq!(today.served(&"anna", &1, at(9, 20)), ByteSize::mib(2));
    assert_eq!(today.served(&"anna", &2, at(9, 20)), ByteSize::ZERO);

    assert_eq!(today.served(&"anna", &1, at(10, 0)), ByteSize::ZERO);
    assert_eq!(today.count("anna", 1, mib, at(10, 0)), Ok(mib));
    // a clock that goes back opens no second day
    assert_eq!(today.count("anna", 1, mib, at(9, 0)), Ok(ByteSize::mib(2)));
    assert_eq!(today.served(&"anna", &1, at(9, 0)), ByteSize::mib(2));
}

#[test]
fn one_customer_with_many_links_takes_no_place_from_another() {
    let mut today = table();
    let mib = ByteSize::mib(1);
    for link in 0..100_000 {
        assert!(today.count("heavy", link, mib, at(9, 0)).is_ok());
    }
    assert_eq!(today.served(&"heavy", &0, at(9, 1)), mib);
    // three links stand alone, and the others share one limit
    assert_eq!(
        today.served(&"heavy", &99_999, at(9, 1)),
        ByteSize::mib(99_997)
    );
    assert_eq!(today.accounts["heavy"].single.len(), 3);
    assert_eq!(today.count("light", 7, mib, at(9, 1)), Ok(mib));
}

#[test]
fn a_full_table_says_when_to_come_again() {
    let mut today = table();
    let byte = ByteSize::new(1);
    for account in ["anna", "ben"] {
        assert_eq!(today.count(account, 1, byte, at(9, 0)), Ok(byte));
    }
    assert_eq!(
        today.count("carl", 1, byte, at(9, DAY - 60)),
        Err(TodayFull {
            again: Secs::new(60)
        })
    );
    assert_eq!(today.count("carl", 1, byte, at(10, 0)), Ok(byte));
}
