//! A row's date shows its full text while the pointer rests on it, fired as the engine fires the row's handlers.

use azul_core::{
    dom::{EventFilter, HoverEventFilter},
    styled_dom::StyledDom,
};

use super::*;
use crate::widgets::roving::test_support as rv;

fn list(tooltip: &str) -> StyledDom {
    let rows = SummaryRowVec::from_vec(vec![SummaryRow::create(
        11,
        AzString::from("Alice"),
        AzString::from("Invoice"),
    )
    .with_date(AzString::from("Sat 6"))
    .with_tooltip(AzString::from(tooltip))]);
    StyledDom::create_from_dom(SummaryList::create(rows).dom())
}

#[test]
fn the_date_of_a_row_shows_its_full_text_while_the_pointer_rests_on_it() {
    let styled = list("Saturday, 6 December 2026, 14:03");
    let enter = EventFilter::Hover(HoverEventFilter::MouseEnter);
    let date = rv::nodes_with_handler(&styled, enter);
    assert_eq!(date.len(), 1, "the date's line");
    let (_, shown) = rv::fire(&styled, date[0], enter).expect("the date is wired");
    assert_eq!(rv::tooltips(&shown), vec!["Saturday, 6 December 2026, 14:03".to_string()]);
    let (_, hidden) =
        rv::fire(&styled, date[0], EventFilter::Hover(HoverEventFilter::MouseLeave)).expect("the date is wired");
    assert!(rv::tooltip_hidden(&hidden) && rv::tooltips(&hidden).is_empty());
}

#[test]
fn a_row_with_no_tooltip_shows_nothing() {
    let styled = list("");
    assert!(rv::nodes_with_handler(&styled, EventFilter::Hover(HoverEventFilter::MouseEnter)).is_empty());
}
