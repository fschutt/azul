//! A rule that a stranger wrote is followed in little time, and to the right dates.

use super::*;

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

/// The rule of the finding: every day since 1900, four thousand million times, on the first of the month, said two million times.
#[test]
fn a_list_that_says_the_same_two_million_times_says_it_once() {
    let text = format!("FREQ=DAILY;COUNT=4000000000;BYMONTHDAY={}1", "1,".repeat(2_000_000));
    let rule = Rule::parse(&text).unwrap();
    assert_eq!(rule.by_month_day, [1]);
    let named = Rule::parse("FREQ=YEARLY;BYDAY=1MO,1MO,-1FR,1MO;BYMONTH=3,3").unwrap();
    assert_eq!((named.by_day.len(), named.by_month.as_slice()), (2, [3].as_slice()));
}

/// "Every day" and "every week" with a `COUNT` are worked out and not counted; the dates are the ones that counting gives.
#[test]
fn a_count_that_is_worked_out_ends_where_counting_ends() {
    for (text, first) in [
        ("FREQ=DAILY;COUNT=100", day(2026, 9, 30)),
        ("FREQ=DAILY;INTERVAL=3;COUNT=100", day(2026, 9, 30)),
        ("FREQ=WEEKLY;COUNT=100", day(2026, 9, 30)),
        ("FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,TH,SU;COUNT=100", day(2026, 10, 1)),
        // the first date is none of the rule's own days
        ("FREQ=WEEKLY;BYDAY=TU,FR;COUNT=100;WKST=SU", day(2026, 9, 30)),
    ] {
        let rule = Rule::parse(text).unwrap();
        // asked from the first date on, there is no period before it: each date is counted
        let all = rule.dates(first, &[], first, day(2040, 1, 1));
        assert_eq!(all.len(), 100, "{text}");
        for from in [first + Duration::days(20), all[60], all[98], all[99], all[99] + Duration::days(1)] {
            let to = from + Duration::days(60);
            let expected: Vec<NaiveDate> = all.iter().copied().filter(|d| *d >= from && *d <= to).collect();
            assert_eq!(rule.dates(first, &[], from, to), expected, "{text} from {from}");
        }
    }
}

#[test]
fn the_days_from_the_end_of_the_month_are_found_in_a_daily_rule() {
    let rule = Rule::parse("FREQ=DAILY;BYMONTHDAY=-1,5").unwrap();
    let got = rule.dates(day(2027, 2, 5), &[], day(2027, 2, 1), day(2027, 3, 31));
    assert_eq!(got, [day(2027, 2, 5), day(2027, 2, 28), day(2027, 3, 5), day(2027, 3, 31)]);
}

/// The work is what an import refuses a rule by: the largest honest rules are far below the ones made to stop a calendar.
#[test]
fn the_work_tells_an_honest_rule_from_one_that_stops_the_calendar() {
    let work = |text: &str, first: NaiveDate, days: i64| Rule::parse(text).unwrap().work(first, days);
    let start = day(2020, 1, 1);
    for text in [
        "FREQ=DAILY",
        "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR",
        "FREQ=MONTHLY;BYDAY=-1FR;COUNT=600",
        "FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU",
        "FREQ=DAILY;BYDAY=MO,TU,WE,TH,FR;COUNT=1000",
        "FREQ=DAILY;COUNT=4000000000",
    ] {
        assert!(work(text, start, 0) < 10_000, "{text}: {}", work(text, start, 0));
    }
    // each day has to be looked at, and the count is never reached
    let every_day: Vec<String> = (1..=31).map(|d| d.to_string()).collect();
    let never = format!("FREQ=DAILY;COUNT=4000000000;BYMONTH=2;BYMONTHDAY={}", every_day.join(","));
    assert!(work(&never, day(1900, 1, 1), 0) > 100_000);
    // an event of 27 years that begins again every day lies over itself 10,000 times
    assert!(work("FREQ=DAILY", start, 10_000) > 100_000);
}

#[test]
fn an_error_does_not_repeat_a_part_of_a_million_letters() {
    let text = format!("FREQ=DAILY;X-{}=1", "A".repeat(1_000_000));
    let Err(RuleError::Unsupported(part)) = Rule::parse(&text) else { panic!("a part that no rule has") };
    assert!(part.len() < 100);
}
