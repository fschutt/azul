use super::*;

fn d(s: &str) -> Day {
    Day::parse(s).expect("a day")
}

fn month(s: &str) -> Period {
    Period::Month(Month::parse(s).expect("a month"))
}

fn quarter(s: &str) -> Quarter {
    Quarter::parse(s).expect("a quarter")
}

#[test]
fn the_ustva_is_due_on_the_10th_and_moves_off_weekends() {
    assert_eq!(ustva_due(month("2026-10"), false), (d("2026-11-10"), false));
    // 10 October 2026 is a Saturday
    assert_eq!(ustva_due(month("2026-09"), false), (d("2026-10-12"), true));
    let extended = ustva_due(month("2026-09"), true);
    assert_eq!(extended, (d("2026-11-10"), false));
    let q3 = Period::Quarter(quarter("2026-Q3"));
    assert_eq!(ustva_due(q3, false), (d("2026-10-12"), true));
    // 10 January 2027 is a Sunday
    assert_eq!(ustva_due(month("2026-12"), false), (d("2027-01-11"), true));
}

#[test]
fn the_oss_deadline_is_the_end_of_the_month_after_the_quarter_and_never_moves() {
    assert_eq!(oss_due(quarter("2026-Q3")), d("2026-10-31"), "a Saturday");
    assert_eq!(oss_due(quarter("2026-Q4")), d("2027-01-31"), "a Sunday");
    assert_eq!(oss_due(quarter("2027-Q1")), d("2027-04-30"));
    assert_eq!(oss_due(quarter("2027-Q2")), d("2027-07-31"));
}

#[test]
fn the_zm_and_the_annual_return_move_to_the_next_working_day() {
    // 25 October 2026 is a Sunday
    assert_eq!(zm_due(quarter("2026-Q3")), (d("2026-10-26"), true));
    assert_eq!(zm_due(quarter("2026-Q4")), (d("2027-01-25"), false));
    // 31 July 2027 is a Saturday
    assert_eq!(annual_vat_due(2026), (d("2027-08-02"), true));
}

#[test]
fn the_upcoming_deadlines_come_earliest_first() {
    let s = FilingSettings {
        ustva_monthly: true,
        extension: false,
        oss: true,
        zm: false,
        company: false,
        founded: None,
    };
    let all = upcoming(d("2026-10-10"), &s);
    let first: Vec<String> = all
        .iter()
        .take(4)
        .map(|x| format!("{:?} {} {}", x.filing, x.period, x.due))
        .collect();
    assert_eq!(
        first,
        [
            "Ustva 2026-09 2026-10-12",
            "Oss 2026-Q3 2026-10-31",
            "Ustva 2026-10 2026-11-10",
            "Ustva 2026-11 2026-12-10",
        ]
    );
    assert!(all.windows(2).all(|w| w[0].due <= w[1].due));
    assert!(all.iter().all(|x| x.due >= d("2026-10-10")));
    assert!(all.iter().any(|x| x.filing == Filing::AnnualVat));
    let zm = all.iter().any(|x| x.filing == Filing::Zm);
    assert!(!zm, "no ZM without B2B");
    let quarterly = FilingSettings {
        ustva_monthly: false,
        ..s
    };
    let q = upcoming(d("2026-10-13"), &quarterly);
    assert_eq!(q[0].filing, Filing::Oss);
    assert_eq!(q[1].period, Period::Quarter(quarter("2026-Q4")));
}

#[test]
fn a_company_has_the_annual_statements_their_adoption_deposit_and_the_annual_returns() {
    let s = FilingSettings {
        company: true,
        ..FilingSettings::default()
    };
    let all = upcoming(d("2027-01-05"), &s);
    let of = |f: Filing| {
        all.iter()
            .find(|x| x.filing == f && x.period == Period::Year(2026))
            .map(|x| x.due)
    };
    // § 264 (1) Satz 4 HGB: drawn up within six months for a small company
    assert_eq!(of(Filing::AnnualStatements), Some(d("2027-06-30")));
    // § 42a (2) GmbHG: adopted within eleven months
    assert_eq!(of(Filing::Adoption), Some(d("2027-11-30")));
    // § 325 (1a) HGB: deposited within twelve months
    assert_eq!(of(Filing::Deposit), Some(d("2027-12-31")));
    // § 149 (2) AO: the returns by 31 July, moved off the weekend (2027-07-31 is a Saturday)
    assert_eq!(of(Filing::CorporateTax), Some(d("2027-08-02")));
    assert_eq!(of(Filing::TradeTax), Some(d("2027-08-02")));
    // without a company, none of them
    let sole = upcoming(d("2027-01-05"), &FilingSettings::default());
    assert!(!sole.iter().any(|x| x.filing == Filing::Deposit));
}

#[test]
fn the_transparency_register_entry_is_due_right_after_founding_until_it_is_done() {
    let s = FilingSettings {
        company: true,
        founded: Some(d("2026-11-02")),
        ..FilingSettings::default()
    };
    let all = upcoming(d("2026-11-03"), &s);
    let t = all
        .iter()
        .find(|x| x.filing == Filing::Transparency)
        .expect("the entry");
    assert_eq!(t.due, d("2026-11-16"));
    // overdue, it stays on the list
    let later = upcoming(d("2027-02-01"), &s);
    assert!(later.iter().any(|x| x.filing == Filing::Transparency));
}

#[test]
fn a_reminder_grows_more_urgent_as_the_day_comes() {
    let due = d("2026-11-10");
    assert_eq!(urgency(d("2026-10-01"), due), Urgency::Upcoming);
    assert_eq!(urgency(d("2026-10-28"), due), Urgency::Soon);
    assert_eq!(urgency(d("2026-11-10"), due), Urgency::Soon);
    assert_eq!(urgency(d("2026-11-11"), due), Urgency::Overdue);
}
