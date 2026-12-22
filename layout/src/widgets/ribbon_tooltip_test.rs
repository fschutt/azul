//! A ribbon button with no label says what it is, fired as the engine fires its handlers: its name shows while the
//! pointer rests on it and on a long press (a finger has no hover), and goes when the pointer leaves. A button with
//! its label shown has nothing to add.

use azul_core::{
    dom::{DomNodeId, EventFilter, HoverEventFilter},
    styled_dom::StyledDom,
};

use super::*;
use crate::widgets::roving::test_support as rv;

fn ribbon_of(button: RibbonButton) -> StyledDom {
    let tab = RibbonTab::new(AzString::from("Home"))
        .with_group(RibbonGroup::new(AzString::from("Font")).with_item(RibbonItem::SmallButton(button)));
    StyledDom::create_from_dom(
        Ribbon::new(RibbonTabVec::from_vec(vec![tab]))
            .with_tab_style(crate::widgets::tabs::TabStyle::Rectangular)
            .with_theme(UiTheme::Flat)
            .dom(),
    )
}

fn hover(event: HoverEventFilter) -> EventFilter {
    EventFilter::Hover(event)
}

/// What each node of the ribbon that carries a handler for `event` shows when `event` reaches it.
fn shown_by(styled: &StyledDom, event: HoverEventFilter) -> Vec<(DomNodeId, Vec<String>)> {
    rv::nodes_with_handler(styled, hover(event))
        .into_iter()
        .filter_map(|node| {
            let (_, changes) = rv::fire(styled, node, hover(event))?;
            Some((node, rv::tooltips(&changes)))
        })
        .filter(|(_, texts)| !texts.is_empty())
        .collect()
}

#[test]
fn an_icon_only_button_shows_its_name_while_the_pointer_rests_on_it_and_on_a_long_press() {
    let styled = ribbon_of(
        RibbonButton::new(AzString::from("format_bold"), AzString::from("")).with_alt(AzString::from("Bold")),
    );
    for event in [HoverEventFilter::MouseEnter, HoverEventFilter::LongPress] {
        let shown = shown_by(&styled, event);
        assert_eq!(shown.len(), 1, "{event:?}: the button alone shows a name");
        assert_eq!(shown[0].1, vec!["Bold".to_string()], "{event:?}");
    }
    let button = shown_by(&styled, HoverEventFilter::MouseEnter)[0].0;
    let (_, leave) = rv::fire(&styled, button, hover(HoverEventFilter::MouseLeave)).expect("the button hides its name");
    assert!(rv::tooltip_hidden(&leave) && rv::tooltips(&leave).is_empty());
}

#[test]
fn a_button_that_shows_its_label_has_no_name_to_add() {
    let styled = ribbon_of(RibbonButton::new(AzString::from("content_paste"), AzString::from("Paste")));
    for event in [HoverEventFilter::MouseEnter, HoverEventFilter::LongPress] {
        assert!(shown_by(&styled, event).is_empty(), "{event:?}");
    }
}

/// The keyboard is on one of the two buttons of a split button, never on the box around them: each says the name when the
/// focus comes, and the box is no tab stop.
#[test]
fn a_split_button_shows_its_name_for_the_keyboard_on_its_two_buttons_alone() {
    extern "C" fn nothing(_data: RefAny, _info: crate::callbacks::CallbackInfo) -> Update {
        Update::DoNothing
    }
    let button = RibbonButton::new(AzString::from("flag"), AzString::from(""))
        .with_alt(AzString::from("Follow up"))
        .with_on_arrow_click(RefAny::new(()), nothing as crate::widgets::button::ButtonOnClickCallbackType);
    let styled = ribbon_of(button);
    let focus = EventFilter::Focus(FocusEventFilter::FocusReceived);
    let shown: Vec<DomNodeId> = rv::nodes_with_handler(&styled, focus)
        .into_iter()
        .filter(|node| {
            rv::fire(&styled, *node, focus)
                .is_some_and(|(_, changes)| rv::tooltips(&changes) == vec!["Follow up".to_string()])
        })
        .collect();
    assert_eq!(shown.len(), 2, "the command and its arrow");
    let nodes = styled.node_data.as_container();
    let classes = |node: &DomNodeId| {
        let id = node.node.into_crate_internal().expect("a node");
        format!("{:?}", nodes[id].get_ids_and_classes())
    };
    assert!(classes(&shown[0]).contains(RIBBON_SPLIT_MAIN_CLASS));
    assert!(classes(&shown[1]).contains(RIBBON_SPLIT_ARROW_CLASS));
}
