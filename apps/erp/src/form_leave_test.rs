//! A form with edits is not lost to one key or one click.

use super::*;

fn typed() -> State {
    let mut s = State::new(NaiveDate::from_ymd_opt(2026, 10, 3).unwrap());
    s.load(&[]);
    s.open("/accounting/assets/new");
    s.set_value("name", "Van");
    s
}

#[test]
fn escape_on_a_form_with_edits_says_so_first_and_drops_them_the_second_time() {
    let _words = crate::l10n::in_english();
    let mut s = typed();
    assert!(!s.leave_form());
    assert_eq!(s.form.as_ref().map(|f| f.values["name"].as_str()), Some("Van"));
    assert!(!s.notice.is_empty());
    s.set_value("name", "Van 2");
    assert!(!s.leave_form(), "typed on: held again");
    assert!(s.leave_form());
    assert!(s.form.is_none());
}

#[test]
fn a_link_waits_for_a_form_with_edits_and_not_for_one_without() {
    let _words = crate::l10n::in_english();
    let mut s = typed();
    assert!(!s.leave_for("/assets/categories"));
    assert_eq!(s.page, HOME);
    assert!(s.leave_for("/assets/categories"));
    assert_eq!(s.page, "/assets/categories");
    s.open("/assets/categories/new");
    assert!(s.form.is_some());
    assert!(s.leave_for(HOME), "nothing was typed");
}
