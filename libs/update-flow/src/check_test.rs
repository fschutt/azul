use super::*;

fn one(finding: Finding) -> Findings {
    let mut out = Findings::default();
    out.note("a", finding);
    out
}

fn page(status: u16, bytes: u64) -> Finding {
    Finding::Page { status, bytes }
}

#[test]
fn only_what_worked_before_counts_against_the_update() {
    let worse = |before: Finding, after: Finding| compare(&one(before), &one(after), Sides::Both).worse.len();
    assert_eq!(worse(Finding::Works, Finding::Bad("no".into())), 1);
    assert_eq!(worse(Finding::Bad("no".into()), Finding::Bad("no".into())), 0);
    assert_eq!(worse(Finding::NotTested("x".into()), Finding::Bad("no".into())), 0);
    assert_eq!(worse(page(200, 1000), page(500, 1000)), 1);
    assert_eq!(worse(page(200, 1000), page(301, 1000)), 0);
    assert_eq!(worse(page(200, 1000), page(404, 1000)), 1);
    assert_eq!(worse(page(500, 1000), page(502, 10)), 0);
    // a door that was shut and is open now is a fault as well
    assert_eq!(worse(page(403, 100), page(200, 1000)), 1);
    assert_eq!(worse(page(0, 0), page(200, 1000)), 0);
}

#[test]
fn a_page_that_lost_more_than_a_quarter_is_worse() {
    let how = |after: u64| compare(&one(page(200, 1000)), &one(page(200, after)), Sides::Both).worse;
    assert!(how(750).is_empty());
    assert_eq!(how(749), vec![Worse { name: "a".into(), how: How::Shorter { before: 1000, after: 749 } }]);
    assert_eq!(how(0).len(), 1);
    assert!(how(u64::MAX).is_empty());
}

#[test]
fn what_nobody_looked_at_is_not_good() {
    let blind = || one(Finding::NotTested("no other member".into()));
    let got = compare(&one(Finding::Works), &blind(), Sides::Both);
    assert_eq!((got.good, got.worse), (0, vec![Worse { name: "a".into(), how: How::NotTested("no other member".into()) }]));
    let never = compare(&blind(), &blind(), Sides::Both);
    assert_eq!((never.good, never.worse.len(), never.not_tested.len()), (0, 0, 1));
    let gone = compare(&one(Finding::Works), &Findings::default(), Sides::Both);
    assert_eq!(gone.worse, vec![Worse { name: "a".into(), how: How::Gone }]);
    let new = compare(&Findings::default(), &one(Finding::Bad("no".into())), Sides::Both);
    assert_eq!((new.good, new.worse.len(), new.not_tested.len()), (0, 0, 1));
}

#[test]
fn a_closed_part_is_not_asked_from_outside() {
    let both = |outside: Finding| {
        let mut out = one(Finding::Works);
        out.note_at(Side::Outside, "a", outside);
        out
    };
    let (before, shut) = (both(Finding::Works), both(Finding::Bad("no way in".into())));
    assert!(compare(&before, &shut, Sides::Inside).worse.is_empty());
    assert_eq!(compare(&before, &shut, Sides::Both).worse.len(), 1);
    // the same name on both sides is two tests
    assert_eq!(compare(&before, &before, Sides::Both).good, 2);
    assert_eq!(compare(&before, &one(Finding::Works), Sides::Both).worse.len(), 1);
}

#[test]
fn a_fact_is_kept_whole_or_not() {
    let mut out = Findings::default();
    assert!(out.keep_fact("key", &"x".repeat(MOST_FACT)));
    assert!(!out.keep_fact("key", &"x".repeat(MOST_FACT + 1)));
    assert_eq!(out.fact("key").map(str::len), Some(MOST_FACT));
    for at in 1..MOST_FACTS {
        assert!(out.keep_fact(&at.to_string(), ""));
    }
    assert!(!out.keep_fact("one more", ""));
    assert_eq!(out.fact("one more"), None);
}

#[test]
fn a_test_that_was_bad_before_is_named() {
    let got = compare(&one(Finding::Bad("x".into())), &one(Finding::Bad("y".into())), Sides::Both);
    assert_eq!(got.bad_before, vec!["a".to_string()]);
}

#[test]
fn the_list_has_an_end_and_text_no_control_characters() {
    let mut out = Findings::default();
    for at in 0..MOST_FINDINGS + 5 {
        out.note(&at.to_string(), Finding::Works);
    }
    assert_eq!(out.iter().count(), MOST_FINDINGS);
    assert!(out.is_full());
    assert_eq!(short("a\u{1b}[2Jb\n"), "a [2Jb");
    assert_eq!(short(&"x".repeat(5_000)).len(), MOST_WHY);
}
