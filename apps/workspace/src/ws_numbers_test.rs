use azworkspace_core::site_numbers::sample;

use super::*;

const NOW: u64 = 1_797_944_700;

#[test]
fn each_time_is_asked_once_and_again_after_a_minute() {
    let mut st = NumbersUi::default();
    assert!(st.is_due("a.example", NOW) && st.shown("a.example").is_none());
    assert_eq!(st.ask("a.example", NOW), 30);
    assert!(!st.is_due("a.example", NOW + 59) && st.is_due("a.example", NOW + 60) && st.is_due("b.example", NOW));
    st.take("a.example".to_string(), 30, Ok(sample(30, NOW)));
    assert_eq!(st.shown("a.example").unwrap().all.rows.len(), 30);
    st.range(7);
    assert!(st.is_due("a.example", NOW) && st.shown("a.example").is_none(), "another time is another question");
    st.range(8);
    assert_eq!(st.days, 7, "no button has eight days");
}

#[test]
fn an_answer_that_comes_after_another_time_was_chosen_is_not_shown_for_it() {
    let mut st = NumbersUi::default();
    let days = st.ask("a.example", NOW);
    st.range(1);
    st.take("a.example".to_string(), days, Ok(sample(days, NOW)));
    assert!(st.shown("a.example").is_none());
    st.range(30);
    assert!(st.shown("a.example").is_some());
}

#[test]
fn a_failure_leaves_the_last_numbers() {
    let mut st = NumbersUi::default();
    st.take("a.example".to_string(), 30, Ok(sample(30, NOW)));
    st.take("a.example".to_string(), 30, Err(Words::new("azworkspace-pages-backend-unreachable")));
    assert!(st.shown("a.example").is_some() && st.problem.contains_key("a.example"));
    st.take("a.example".to_string(), 30, Ok(sample(30, NOW)));
    assert!(st.problem.is_empty());
}

#[test]
fn many_sites_do_not_fill_the_memory() {
    let mut st = NumbersUi::default();
    let view = sample(7, NOW);
    for at in 0..40u64 {
        let host = format!("s{at}.example");
        st.ask(&host, NOW + at);
        st.take(host, 30, Ok(view.clone()));
    }
    assert_eq!(st.views.len(), MOST_KEPT);
    assert!(st.shown("s39.example").is_some() && st.shown("s0.example").is_none());
}

#[test]
fn the_files_are_named_by_the_site_and_the_time() {
    let mut st = NumbersUi::default();
    assert!(st.export("a.example", File::Rows).is_none());
    st.take("a.example".to_string(), 30, Ok(sample(30, NOW)));
    let rows = st.export("a.example", File::Rows).unwrap();
    assert_eq!(rows.file, "a.example-numbers-30d.csv");
    assert!(rows.text.starts_with("start_utc,server,visitors,") && rows.text.contains("2026-12-16,,,,"), "the day nobody counted has empty fields");
    assert!(st.export("a.example", File::Pages).unwrap().text.starts_with("page,count,"));
    assert_eq!(st.export("a.example", File::Sites).unwrap().file, "a.example-sites-30d.csv");
}
