//! When the window has a Preview and what a dragged size is worth.

use super::*;

#[test]
fn the_preview_shows_only_in_the_mail_view_with_the_reading_pane_on_and_a_mailbox_to_read() {
    assert!(shows(true, 0, true));
    assert!(!shows(false, 0, true), "View > Reading Pane > Off");
    assert!(!shows(true, 1, true), "the Calendar module is no message");
    assert!(!shows(true, 0, false), "no account and no Local Folders: the list says all there is");
}

#[test]
fn a_dragged_size_is_kept_only_where_it_is_a_size() {
    assert_eq!(clamped_preview_size(320.0), 320.0);
    assert_eq!(clamped_preview_size(0.0), 0.0, "0 is the widget's default");
    assert_eq!(clamped_preview_size(-5.0), 0.0);
    assert_eq!(clamped_preview_size(f32::NAN), 0.0);
    assert_eq!(clamped_preview_size(f32::INFINITY), 0.0);
    assert_eq!(clamped_preview_size(1.0e9), PREVIEW_SIZE_MAX, "a size beyond the limit is the limit");
}

#[test]
fn the_reading_pane_opens_480_wide_on_a_desktop_and_keeps_what_the_person_left_it_at() {
    assert_eq!(reading_size(0.0, false), 480.0);
    assert_eq!(reading_size(0.0, true), 0.0, "a phone's pane starts at the widget's own first height");
    assert_eq!(reading_size(600.0, false), 600.0);
    assert_eq!(reading_size(600.0, true), 600.0);
    assert_eq!(reading_size(f32::NAN, false), READING_DEFAULT, "a number that is no size is no kept size");
}

#[test]
fn a_small_window_keeps_its_list_beside_the_reading_pane() {
    assert_eq!(fitted_width(480.0, 1040.0), 480.0, "a window of 1280 px has room for both");
    assert_eq!(fitted_width(480.0, 560.0), 320.0, "800 px less the sidebar: the list keeps 240");
    assert!((fitted_width(4_000.0, 1_600.0) - 960.0).abs() < 0.01, "a kept width from a larger screen");
    assert_eq!(fitted_width(480.0, 300.0), 200.0);
    assert_eq!(fitted_width(300.0, 1040.0), 300.0, "a pane that was made narrow stays so");
}

fn view(from: &str, doubt: Option<Doubt>) -> MessageView {
    MessageView { from: from.to_string(), doubt, ..MessageView::default() }
}

#[test]
fn a_sender_that_is_not_certain_is_named_in_the_warning_and_not_as_the_sender() {
    let _words = crate::l10n::in_english();
    let forged = view("", Some(Doubt::Sender(vec![String::from("news@shop.example"), String::from("boss@bank.example")])));
    let text = doubt_text(&forged).expect("a warning");
    assert!(text.contains("news@shop.example, boss@bank.example"), "{text}");
    assert_eq!(sender_line(&forged), t("azmail-unclear-sender"));
    assert_eq!(doubt_text(&view("", Some(Doubt::Sender(Vec::new())))), Some(t("azmail-doubt-sender")));
    let header = view("Ada <ada@example.org>", Some(Doubt::Header));
    assert_eq!((doubt_text(&header), sender_line(&header)), (Some(t("azmail-doubt-header")), String::from("Ada <ada@example.org>")));
    let plain = view("Ada <ada@example.org>", None);
    assert_eq!((doubt_text(&plain), sender_line(&plain)), (None, String::from("Ada <ada@example.org>")));
    assert_eq!(sender_line(&view("", None)), t("azmail-unclear-sender"));
}

#[test]
fn a_name_in_the_list_is_never_an_address_of_somebody_else() {
    let name = ui_main::display_name;
    assert_eq!(name("\"Lovelace, Ada\" <ada@example.org>"), "Lovelace, Ada");
    assert_eq!(name("Ada <ada@example.org>, Ben <ben@example.org>"), "Ada");
    assert_eq!(name("ada@example.org"), "ada@example.org");
    // A line of the list from before the header was read strictly.
    assert_eq!(name("\"boss@bank.example\" <news@shop.example>"), "news@shop.example");
    assert_eq!(name("boss@bank.example <news@shop.example>"), "news@shop.example");
    assert_eq!(name("The Boss <boss@bank.example> <news@shop.example>"), "news@shop.example");
}
