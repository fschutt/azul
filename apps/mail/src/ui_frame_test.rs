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
fn the_todo_bar_needs_the_room_for_the_list_and_the_reading_pane_the_mail_and_its_switch() {
    assert!(!shows_todo(true, 0, false, 1040.0, 320.0), "the pictured window: the pane is narrower than 480");
    assert!(shows_todo(true, 0, false, 1100.0, 480.0), "the list keeps 368");
    assert!(!shows_todo(true, 0, false, 1040.0, 480.0), "the list would keep 308");
    assert!(shows_todo(true, 0, false, 700.0, 0.0), "no pane: the list keeps 448");
    assert!(!shows_todo(true, 0, true, 2000.0, 480.0), "a phone");
    assert!(!shows_todo(false, 0, false, 2000.0, 480.0), "switched off");
    assert!(!shows_todo(true, 1, false, 2000.0, 480.0), "another module");
}
