use super::*;

#[test]
fn a_delete_says_which_event_it_took_and_never_an_empty_title() {
    let _words = crate::l10n::in_english();
    assert_eq!(azul_appkit::l10n::t_text(&deleted_text("Review")), "Deleted \"Review\".");
    assert_eq!(azul_appkit::l10n::t_text(&deleted_text("  ")), "Deleted \"(No title)\".");
}

#[test]
fn a_notice_kept_in_the_state_is_said_in_the_language_of_the_layout_that_shows_it() {
    let _words = crate::l10n::in_english();
    let notice = deleted_text("Review");
    assert_eq!(azul_appkit::l10n::t_text(&notice), "Deleted \"Review\".");
    let _language = azul_appkit::l10n::set_locale("de-DE");
    assert_ne!(azul_appkit::l10n::t_text(&notice), "Deleted \"Review\".", "the same notice, said again, is German");
    let _language = azul_appkit::l10n::set_locale("en-US");
    assert_eq!(azul_appkit::l10n::t_text(&notice), "Deleted \"Review\".");
}

#[test]
fn a_sheet_is_for_file_or_for_one_occurrence_of_one_event() {
    let day = NaiveDate::from_ymd_opt(2026, 11, 28).unwrap();
    let a = SheetFor::Event { id: String::from("x"), date: day };
    assert_eq!(a, SheetFor::Event { id: String::from("x"), date: day });
    assert_ne!(a, SheetFor::Event { id: String::from("x"), date: day.succ_opt().unwrap() });
    assert_ne!(a, SheetFor::File);
}
