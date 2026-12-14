//! A disabled button says why, fired as the engine fires its handlers: the reason shows while the pointer rests on the
//! button, when it is clicked and when it takes the keyboard focus, and goes when the pointer or the focus leaves.

use azul_core::{
    dom::{EventFilter, HoverEventFilter},
    events::FocusEventFilter,
    styled_dom::StyledDom,
};

use super::*;
use crate::widgets::roving::test_support as rv;

const REASON: &str = "Select a file first";

#[test]
fn a_disabled_button_says_why_while_the_pointer_rests_on_it_when_it_is_clicked_and_when_it_takes_the_focus() {
    let styled = StyledDom::create_from_dom(
        Button::create(AzString::from("Save")).with_disabled(AzString::from(REASON)).dom(),
    );
    let on = rv::nodes_with_handler(&styled, EventFilter::Hover(HoverEventFilter::MouseEnter));
    assert_eq!(on.len(), 1, "the button itself");
    for event in [
        EventFilter::Hover(HoverEventFilter::MouseEnter),
        EventFilter::Hover(HoverEventFilter::Click),
        EventFilter::Focus(FocusEventFilter::FocusReceived),
    ] {
        let (_, changes) = rv::fire(&styled, on[0], event).expect("the button is wired for the event");
        assert_eq!(rv::tooltips(&changes), vec![REASON.to_string()], "{event:?}");
    }
}

#[test]
fn the_reason_goes_when_the_pointer_or_the_focus_leaves() {
    let styled = StyledDom::create_from_dom(
        Button::create(AzString::from("Save")).with_disabled(AzString::from(REASON)).dom(),
    );
    let button = rv::nodes_with_handler(&styled, EventFilter::Hover(HoverEventFilter::MouseLeave))[0];
    for event in [
        EventFilter::Hover(HoverEventFilter::MouseLeave),
        EventFilter::Focus(FocusEventFilter::FocusLost),
    ] {
        let (_, changes) = rv::fire(&styled, button, event).expect("the button is wired for the event");
        assert!(rv::tooltip_hidden(&changes) && rv::tooltips(&changes).is_empty(), "{event:?}");
    }
}

#[test]
fn an_enabled_button_has_no_reason_to_show() {
    let styled = StyledDom::create_from_dom(Button::create(AzString::from("Save")).dom());
    assert!(rv::nodes_with_handler(&styled, EventFilter::Hover(HoverEventFilter::MouseEnter)).is_empty());
    assert!(rv::nodes_with_handler(&styled, EventFilter::Hover(HoverEventFilter::MouseLeave)).is_empty());
}
