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
