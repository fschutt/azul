//! The frame's decisions: the form the widgets are built for and what a choice on a phone does to
//! the drawer. (The phone rule, where a window starts and the pads are the kit's shell, tested next
//! to it.)

use azul::widgets::{FormFactor, SidebarState};

use super::*;

#[test]
fn the_widgets_are_built_for_the_form_the_kits_rule_answered() {
    let _words = crate::l10n::in_english();
    assert_eq!(form_for(true), FormFactor::Phone);
    assert_eq!(form_for(false), FormFactor::Desktop);
}

#[test]
fn the_handlers_hear_what_the_last_layout_pass_said() {
    let _words = crate::l10n::in_english();
    let mut s = crate::fixtures_test::erp();
    s.phone = true;
    assert!(phone_now(&s));
    s.phone = false;
    assert!(!phone_now(&s));
}

#[test]
fn choosing_a_page_closes_a_phones_drawer_and_nothing_else() {
    let _words = crate::l10n::in_english();
    assert_eq!(
        after_choice(SidebarState::Expanded, true),
        SidebarState::Rail
    );
    assert_eq!(
        after_choice(SidebarState::Expanded, false),
        SidebarState::Expanded
    );
    assert_eq!(after_choice(SidebarState::Rail, true), SidebarState::Rail);
    assert_eq!(
        after_choice(SidebarState::Handle, true),
        SidebarState::Handle
    );
}
