//! The frame's decisions the kit does not make: how the sidebar is decided again when the form changes,
//! and when the To-Do bar stands. (Which form a window is, how the sidebar starts and what a choice does
//! to a phone's drawer are `azul_appkit::form`'s.)

use azul::widgets::SidebarState;

use super::*;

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
fn the_todo_bar_needs_a_wide_window_the_mail_and_its_switch() {
    assert!(shows_todo(true, 0, false, 1280.0), "a desktop window");
    assert!(!shows_todo(false, 0, false, 1280.0), "switched off");
    assert!(!shows_todo(true, 1, false, 1280.0), "another module");
    assert!(!shows_todo(true, 0, true, 1280.0), "a phone");
    assert!(!shows_todo(true, 0, false, 915.0), "a phone held sideways has no room for it");
    assert!(shows_todo(true, 0, false, TODO_MIN_WINDOW), "the line itself has");
}
