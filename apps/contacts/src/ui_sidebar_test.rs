//! What the sidebar's buttons run and what a click on a row shows: the plain mapping on a state
//! with the sample book, no window.

use super::*;
use crate::{nav::Smart, ui::ui_test::sample_app};

#[test]
fn every_quick_button_runs_its_own_command_and_the_last_one_is_new() {
    let ran: Vec<Action> = nav::QUICK.iter().map(|q| quick_command(*q)).collect();
    assert_eq!(ran, vec![Action::Call(0), Action::Edit, Action::New]);
}

#[test]
fn a_click_on_a_smart_list_shows_it_and_a_click_on_duplicates_opens_the_merge_screen() {
    let mut app = sample_app();
    assert!(choose(&mut app, nav::tag_of(NavTarget::Smart(Smart::Favorites))));
    assert_eq!(app.shown, Shown::Favorites);
    assert!(choose(&mut app, nav::tag_of(NavTarget::Smart(Smart::Recent))));
    assert_eq!(app.shown, Shown::Recent);
    assert!(choose(&mut app, nav::tag_of(NavTarget::Smart(Smart::Duplicates))));
    assert!(matches!(app.reading, Reading::Merge(_)));
    // the list is shown again by a click on a list
    assert!(choose(&mut app, nav::tag_of(NavTarget::Smart(Smart::All))));
    assert_eq!(app.shown, Shown::All);
    assert!(matches!(app.reading, Reading::Card));
}

#[test]
fn a_click_on_a_group_shows_that_group() {
    let mut app = sample_app();
    let groups = book::group_counts(&app.book);
    assert!(!groups.is_empty(), "the sample has groups");
    let (name, _) = groups[0].clone();
    assert!(choose(&mut app, nav::tag_of(NavTarget::Group(0))));
    assert_eq!(app.shown, Shown::Group(name.clone()));
    assert!(app.view().iter().all(|&i| app.book[i].groups.contains(&name)));
}

#[test]
fn a_tag_no_row_has_shows_nothing() {
    let mut app = sample_app();
    assert!(!choose(&mut app, 0));
    assert!(!choose(&mut app, nav::tag_of(NavTarget::Group(900))));
    assert_eq!(app.shown, Shown::All);
}

#[test]
fn no_command_means_a_contact_that_a_form_hides() {
    let mut app = sample_app();
    let uid = app.book[0].uid.clone();
    app.select(Some(uid));
    assert_eq!(app.at_hand(), app.selected_index());
    assert!(app.at_hand().is_some());
    app.reading = Reading::edit(None);
    assert_eq!(app.at_hand(), None, "Delete beside \"New contact\" would take somebody out of sight");
    assert_eq!(app.reachable(), (false, false), "Call and Mail too");
    assert!(tools(&app).iter().filter(|t| t.state == ToolState::Disabled).count() == 2, "Call and Edit wait, New does not");
}
