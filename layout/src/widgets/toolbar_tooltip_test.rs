//! A tool of the toolbar says what it is, fired as the engine fires its handlers: an icon-only tool shows its name
//! (or its description) while the pointer rests on it and hides it when the pointer leaves; a tool with its label
//! shown and no description has nothing to add; a disabled tool says why.

use azul_core::{
    dom::{EventFilter, HoverEventFilter},
    styled_dom::StyledDom,
};

use super::*;
use crate::widgets::roving::test_support as rv;

fn styled_with(item: ToolbarItem) -> StyledDom {
    StyledDom::create_from_dom(Toolbar::create(AzString::from("Tools")).with_item(item).dom())
}

fn bold() -> ToolbarItem {
    ToolbarItem::create_button(AzString::from("bold"), AzString::from("Bold"), AzString::from("format_bold"))
}

fn hover(event: HoverEventFilter) -> EventFilter {
    EventFilter::Hover(event)
}

#[test]
fn an_icon_only_tool_shows_its_name_while_the_pointer_rests_on_it() {
    let styled = styled_with(bold());
    let tool = rv::nodes_with_handler(&styled, hover(HoverEventFilter::MouseEnter));
    assert_eq!(tool.len(), 1);
    let (_, enter) = rv::fire(&styled, tool[0], hover(HoverEventFilter::MouseEnter)).expect("the tool is wired");
    assert_eq!(rv::tooltips(&enter), vec!["Bold".to_string()]);
    let (_, leave) = rv::fire(&styled, tool[0], hover(HoverEventFilter::MouseLeave)).expect("the tool is wired");
    assert!(rv::tooltip_hidden(&leave) && rv::tooltips(&leave).is_empty());
}

#[test]
fn a_tool_with_a_description_shows_it_instead_of_the_name() {
    let mut item = bold();
    item.tooltip = AzString::from("Make the text bold");
    let styled = styled_with(item);
    let tool = rv::nodes_with_handler(&styled, hover(HoverEventFilter::MouseEnter))[0];
    let (_, enter) = rv::fire(&styled, tool, hover(HoverEventFilter::MouseEnter)).expect("the tool is wired");
    assert_eq!(rv::tooltips(&enter), vec!["Make the text bold".to_string()]);
}

#[test]
fn a_tool_that_shows_its_label_and_has_no_description_has_nothing_to_add() {
    let mut item = bold();
    item.show_label = true;
    let styled = styled_with(item);
    assert!(rv::nodes_with_handler(&styled, hover(HoverEventFilter::MouseEnter)).is_empty());
}

#[test]
fn a_disabled_tool_says_why_it_cannot_be_used() {
    let mut item = bold();
    item.disabled_reason = AzString::from("Select some text first");
    let styled = styled_with(item);
    let tool = rv::nodes_with_handler(&styled, hover(HoverEventFilter::MouseEnter));
    assert_eq!(tool.len(), 1, "the button's own reason, not a second tip");
    let (_, enter) = rv::fire(&styled, tool[0], hover(HoverEventFilter::MouseEnter)).expect("the tool is wired");
    assert_eq!(rv::tooltips(&enter), vec!["Select some text first".to_string()]);
}
