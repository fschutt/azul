//! The tests of the sidebar's plain plan.

use super::*;

/// A page whose views are `views`, counted from 0; the first `skip` of them have no row of their own.
fn page(label: &str, icon: &'static str, id: &str, views: &[&str], skip: usize) -> Page {
    Page {
        row: Row { label: label.to_string(), icon, dom_id: id.to_string(), ..Row::default() },
        subs: views.iter().enumerate().skip(skip).map(|(number, view)| Sub { number, label: (*view).to_string() }).collect(),
    }
}

fn three() -> Vec<Page> {
    vec![
        page("Overview", "dashboard", "nav-overview", &["Overview"], 1),
        page("Servers", "dns", "nav-servers", &["Servers", "Versions", "Keys"], 1),
        page("Mail", "mail", "", &["Mailboxes", "Setup"], 0),
    ]
}

#[test]
fn a_default_row_is_a_rail_button_at_the_top_with_nothing_on_it() {
    let row = Row::default();
    assert!(row.in_rail, "azul's own default: a row with an icon is a button of the rail");
    assert_eq!((row.tag, row.depth, row.selected), (0, 0, false));
    assert!(row.icon.is_empty() && row.badge.is_empty() && row.dom_id.is_empty());
    assert_eq!((row.disclosure, row.mark, row.tint, row.pie), (None, None, None, None));
}

#[test]
fn a_sub_page_is_one_step_in_with_no_icon_and_never_in_the_rail() {
    let sub = Row::sub(7, "Keys");
    assert_eq!((sub.tag, sub.depth, sub.icon, sub.in_rail), (7, 1, "", false));
    assert_eq!(sub.disclosure, None, "a sub page has no triangle: it always shows");
    let page = Row::page(3, "Servers", "dns");
    assert_eq!((page.tag, page.depth, page.icon, page.in_rail), (3, 0, "dns", true));
}

#[test]
fn a_tag_names_its_page_and_sub_page_and_comes_back() {
    for page in [0, 1, 8, 40] {
        assert_eq!(of_tag(page_tag(page, None)), Some((page, None)));
        for sub in [0, 1, 6, MAX_SUBS - 1] {
            assert_eq!(of_tag(page_tag(page, Some(sub))), Some((page, Some(sub))));
        }
    }
    assert_ne!(page_tag(0, None), 0, "a row without a tag is no page");
    assert_eq!(of_tag(0), None);
    assert_eq!(of_tag(MAX_SUBS), None, "a number under the first page's tag is no page");
}

#[test]
fn a_sub_page_past_the_last_is_held_to_the_last_and_stays_in_its_page() {
    assert_eq!(of_tag(page_tag(2, Some(MAX_SUBS + 40))), Some((2, Some(MAX_SUBS - 1))));
}

#[test]
fn every_sub_page_of_every_page_shows_and_nothing_folds() {
    let rows = tree(&three(), (1, 0), false);
    let labels: Vec<&str> = rows.iter().map(|row| row.label.as_str()).collect();
    assert_eq!(labels, ["Overview", "Servers", "Versions", "Keys", "Mail", "Mailboxes", "Setup"]);
    assert!(rows.iter().all(|row| row.disclosure.is_none()), "no triangle anywhere: there is nothing to fold");
    let depths: Vec<usize> = rows.iter().map(|row| row.depth).collect();
    assert_eq!(depths, [0, 0, 1, 1, 0, 1, 1]);
}

#[test]
fn a_page_stands_for_the_view_that_has_no_row_of_its_own() {
    let rows = tree(&three(), (1, 0), false);
    let selected: Vec<&str> = rows.iter().filter(|row| row.selected).map(|row| row.label.as_str()).collect();
    assert_eq!(selected, ["Servers"], "the first view of Servers is the page's own row");
    let rows = tree(&three(), (0, 0), false);
    assert!(rows[0].selected, "a page with one view is its only row");
}

#[test]
fn expanded_the_open_sub_page_is_the_one_selected_row() {
    let rows = tree(&three(), (1, 2), false);
    let selected: Vec<&str> = rows.iter().filter(|row| row.selected).map(|row| row.label.as_str()).collect();
    assert_eq!(selected, ["Keys"]);
    let rows = tree(&three(), (2, 0), false);
    let selected: Vec<&str> = rows.iter().filter(|row| row.selected).map(|row| row.label.as_str()).collect();
    assert_eq!(selected, ["Mailboxes"], "a first view of another name has a row of its own, and the page's row is not selected");
}

#[test]
fn as_a_rail_the_open_page_is_the_one_selected_row() {
    let rows = tree(&three(), (1, 2), true);
    let selected: Vec<(&str, usize)> = rows.iter().filter(|row| row.selected).map(|row| (row.label.as_str(), row.depth)).collect();
    assert_eq!(selected, [("Servers", 0)]);
}

#[test]
fn only_the_pages_are_rail_buttons() {
    let rows = tree(&three(), (2, 1), true);
    for row in &rows {
        assert_eq!(row.in_rail, row.depth == 0, "{}", row.label);
        assert_eq!(row.icon.is_empty(), row.depth == 1, "{}", row.label);
    }
}

#[test]
fn the_tags_of_a_tree_say_which_page_and_view_a_row_is() {
    let rows = tree(&three(), (0, 0), false);
    let named: Vec<Option<(usize, Option<usize>)>> = rows.iter().map(|row| of_tag(row.tag)).collect();
    assert_eq!(
        named,
        [
            Some((0, None)),
            Some((1, None)),
            Some((1, Some(1))),
            Some((1, Some(2))),
            Some((2, None)),
            Some((2, Some(0))),
            Some((2, Some(1))),
        ]
    );
}

#[test]
fn a_sub_page_takes_its_id_from_its_page_and_its_number() {
    let rows = tree(&three(), (0, 0), false);
    assert_eq!(rows[1].dom_id, "nav-servers");
    assert_eq!(rows[2].dom_id, "nav-servers-1");
    assert_eq!(rows[3].dom_id, "nav-servers-2");
    assert_eq!(rows[5].dom_id, "", "a page without an id gives its sub pages none");
}

#[test]
fn a_pie_is_held_to_a_whole_and_compares_exactly() {
    assert_eq!(Pie::of(0.5, Tone::Good).permille, 500);
    assert_eq!(Pie::of(7.0, Tone::Good).permille, 1000);
    assert_eq!(Pie::of(-1.0, Tone::Good).permille, 0);
    assert_eq!(Pie::of(f32::NAN, Tone::Good).permille, 0);
    assert!((Pie::of(0.82, Tone::Busy).fraction() - 0.82).abs() < 0.0005);
}

#[test]
fn a_user_with_no_label_and_no_button_is_no_user_area() {
    assert!(User::default().is_empty());
    assert!(!User { label: "k-4f2a".to_string(), ..User::default() }.is_empty());
    assert!(!User { sign_out: "Sign out".to_string(), ..User::default() }.is_empty());
}

#[test]
fn a_status_is_a_badge_or_a_pie() {
    assert_eq!(Status::badge("Unread", "3", Tone::Accent).pie, None);
    assert_eq!(Status::pie("Sync", 0.82, Tone::Busy).with_text("82 %").pie, Some(820));
}

#[test]
fn a_toggle_is_on_or_off_and_a_section_folds_or_not() {
    assert_eq!((ToolState::toggle(true), ToolState::toggle(false)), (ToolState::On, ToolState::Off));
    assert_eq!(Section::fixed("A", Vec::new()).open, None);
    assert_eq!(Section::folding("A", Vec::new(), false).open, Some(false));
    assert_eq!(Tool::plain(4, "app-new", "add").in_state(ToolState::Disabled).state, ToolState::Disabled);
}
