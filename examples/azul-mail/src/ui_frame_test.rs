//! The frame's decisions: which form the window is, how the sidebar starts and what a choice on a
//! phone does to it.

use azul::widgets::{FormFactor, SidebarState};

use super::*;

#[test]
fn the_form_variable_asks_for_a_phone_or_a_desktop_in_any_case_and_otherwise_the_window_decides() {
    assert_eq!(form_of(Some("phone")), FormFactor::Phone);
    assert_eq!(form_of(Some(" Phone ")), FormFactor::Phone);
    assert_eq!(form_of(Some("DESKTOP")), FormFactor::Desktop);
    assert_eq!(form_of(Some("tablet")), FormFactor::Auto);
    assert_eq!(form_of(Some("")), FormFactor::Auto);
    assert_eq!(form_of(None), FormFactor::Auto);
}

#[test]
fn a_chosen_form_is_the_form_whatever_the_window_is() {
    assert!(phone_of(FormFactor::Phone));
    assert!(!phone_of(FormFactor::Desktop));
}

#[test]
fn a_window_that_is_no_window_is_no_phone() {
    // `Auto` is the engine's rule, asked of the window being built: outside a layout there is none
    assert!(!phone_of(FormFactor::Auto));
}

#[test]
fn the_sidebar_is_decided_at_the_first_layout_and_again_when_the_form_changes() {
    let mut seen = None;
    let mut sidebar = SidebarState::Expanded;
    // the first layout of a phone: the drawer is shut
    assert!(follow_form(&mut seen, &mut sidebar, true, false));
    assert_eq!(sidebar, SidebarState::Rail);
    assert_eq!(seen, Some(true));
    // the person opens it: that stays while the form stays
    sidebar = SidebarState::Expanded;
    assert!(!follow_form(&mut seen, &mut sidebar, true, false));
    assert_eq!(sidebar, SidebarState::Expanded);
    // the window is widened to a desktop's: open as it was left
    assert!(follow_form(&mut seen, &mut sidebar, false, false));
    assert_eq!(sidebar, SidebarState::Expanded);
    // and the sidebar the person had collapsed stays collapsed
    sidebar = SidebarState::Rail;
    assert!(follow_form(&mut seen, &mut sidebar, true, true));
    assert!(follow_form(&mut seen, &mut sidebar, false, true));
    assert_eq!(sidebar, SidebarState::Rail);
}

#[test]
fn a_phone_starts_with_the_drawer_shut_and_a_desktop_as_it_was_left() {
    assert_eq!(initial_sidebar(FormFactor::Phone, true, false), SidebarState::Rail);
    assert_eq!(initial_sidebar(FormFactor::Phone, false, false), SidebarState::Rail);
    assert_eq!(initial_sidebar(FormFactor::Desktop, false, false), SidebarState::Expanded);
    assert_eq!(initial_sidebar(FormFactor::Desktop, false, true), SidebarState::Rail);
    assert_eq!(initial_sidebar(FormFactor::Desktop, true, false), SidebarState::Expanded, "a chosen desktop is one");
    assert_eq!(initial_sidebar(FormFactor::Auto, false, false), SidebarState::Expanded);
    assert_eq!(initial_sidebar(FormFactor::Auto, false, true), SidebarState::Rail);
    assert_eq!(initial_sidebar(FormFactor::Auto, true, false), SidebarState::Rail, "a touch platform: the rail until measured");
}

#[test]
fn choosing_a_folder_closes_a_phones_drawer_and_nothing_else() {
    assert_eq!(after_choice(SidebarState::Expanded, true), SidebarState::Rail);
    assert_eq!(after_choice(SidebarState::Expanded, false), SidebarState::Expanded);
    assert_eq!(after_choice(SidebarState::Rail, true), SidebarState::Rail);
    assert_eq!(after_choice(SidebarState::Handle, true), SidebarState::Handle);
}

#[test]
fn a_phone_starts_on_the_location_and_a_desktop_on_home() {
    assert_eq!(start_tab(true), 0, "File is the location");
    assert_eq!(start_tab(false), 1, "Home has the commands");
}

#[test]
fn the_todo_bar_needs_a_wide_window_the_mail_and_its_switch() {
    assert!(shows_todo(true, 0, false, 1280.0), "a desktop window");
    assert!(!shows_todo(false, 0, false, 1280.0), "switched off");
    assert!(!shows_todo(true, 1, false, 1280.0), "another module");
    assert!(!shows_todo(true, 0, true, 1280.0), "a phone");
    assert!(!shows_todo(true, 0, false, 915.0), "a phone held sideways has no room for it");
    assert!(shows_todo(true, 0, false, TODO_MIN_WINDOW), "the line itself has");
}
