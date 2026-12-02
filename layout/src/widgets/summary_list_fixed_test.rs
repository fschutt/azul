//! A summary list with FIXED heights: every row and every strip is exactly as tall as declared, in
//! `rem` so it follows the text size, and the spacers over and under the window are what the rows
//! outside it add up to - the list is as tall as a whole list whichever window is drawn.

use azul_css::props::basic::length::SizeMetric;

use super::*;
use crate::widgets::themes::UiTheme;

/// The height a node declares inline: its unit and its number.
fn declared_height(node: &Dom) -> Option<(SizeMetric, f32)> {
    node.root
        .get_style()
        .iter_inline_properties()
        .find_map(|(property, _)| match property {
            CssProperty::Height(value) => match value.get_property() {
                Some(LayoutHeight::Px(px)) => Some((px.metric, px.number.get())),
                _ => None,
            },
            _ => None,
        })
}

fn rem(number: f32) -> Option<(SizeMetric, f32)> {
    Some((SizeMetric::Rem, number))
}

fn near(found: Option<(SizeMetric, f32)>, metric: SizeMetric, number: f32) -> bool {
    matches!(found, Some((m, n)) if m == metric && (n - number).abs() < 1e-3)
}

fn row(id: u64, from: &str) -> SummaryRow {
    SummaryRow::create(id, AzString::from(from), AzString::from("Subject"))
}

/// A strip, two messages, a strip, a message.
fn day_rows() -> SummaryRowVec {
    SummaryRowVec::from_vec(vec![
        SummaryRow::create_group(AzString::from("Today")),
        row(11, "Alice"),
        row(12, "Bob"),
        SummaryRow::create_group(AzString::from("Yesterday")),
        row(13, "Carl"),
    ])
}

/// The children of the rows box: spacer, the window's rows, spacer.
fn kids(dom: &Dom) -> &[Dom] {
    dom.children.as_ref()[2].children.as_ref()
}

#[test]
fn a_fixed_row_and_strip_is_exactly_as_tall_as_declared_in_rem() {
    let dom = SummaryList::create(day_rows())
        .with_theme(UiTheme::Flat)
        .with_fixed_heights(true)
        .with_row_height(64)
        .with_group_height(24)
        .with_group_slots(U64Vec::from_vec(vec![0, 3]))
        .dom();
    let kids = kids(&dom);
    assert_eq!(kids.len(), 7, "spacer, five rows, spacer");
    for at in [1, 4] {
        assert!(near(declared_height(&kids[at]), SizeMetric::Rem, 1.5), "strip {at}");
    }
    for at in [2, 3, 5] {
        assert!(near(declared_height(&kids[at]), SizeMetric::Rem, 4.0), "row {at}");
    }
    assert_eq!(declared_height(&kids[0]), rem(0.0), "the whole list is in the window: nothing above");
    assert_eq!(declared_height(&kids[6]), rem(0.0), "and nothing below");
}

#[test]
fn a_list_without_fixed_heights_keeps_the_heights_of_its_content() {
    let dom = SummaryList::create(day_rows())
        .with_theme(UiTheme::Flat)
        .with_row_height(64)
        .with_group_height(24)
        .with_group_slots(U64Vec::from_vec(vec![0, 3]))
        .dom();
    let kids = kids(&dom);
    for (at, kid) in kids.iter().enumerate().take(6).skip(1) {
        assert_eq!(declared_height(kid), None, "slot {at} is as tall as what is in it");
    }
}

#[test]
fn the_spacers_and_the_window_add_up_to_the_whole_list() {
    // 1000 slots, strips at 0, 3, 40, 101, 500 and 990; the window is the five slots from 100:
    // a message, the strip at 101, three messages
    let window = SummaryRowVec::from_vec(vec![
        row(1, "a"),
        SummaryRow::create_group(AzString::from("Last week")),
        row(2, "b"),
        row(3, "c"),
        row(4, "d"),
    ]);
    let dom = SummaryList::create(window)
        .with_theme(UiTheme::Flat)
        .with_window(100, 1000)
        .with_fixed_heights(true)
        .with_row_height(64)
        .with_group_height(24)
        .with_group_slots(U64Vec::from_vec(vec![0, 3, 40, 101, 500, 990]))
        .dom();
    let kids = kids(&dom);
    // above: 97 messages and 3 strips = 6280 px; below: 57200 px; the window: 4 x 64 + 24
    assert!(near(declared_height(&kids[0]), SizeMetric::Rem, 392.5), "{:?}", declared_height(&kids[0]));
    assert!(near(declared_height(&kids[6]), SizeMetric::Rem, 3575.0), "{:?}", declared_height(&kids[6]));
    let sum: f32 = 392.5 + 4.0 * 4.0 + 1.5 + 3575.0;
    assert!((sum - 63_760.0 / 16.0).abs() < 1e-3, "the whole list is 994 messages and 6 strips");
}

#[test]
fn the_window_slides_without_changing_the_height_of_the_list() {
    // the same 1000 slots with the window at two places: spacers + window = the list, both times
    let slots = U64Vec::from_vec(vec![0, 3, 40, 101, 500, 990]);
    let total_rem = 63_760.0_f32 / 16.0;
    for (first, kinds) in [(100_usize, [false, true, false, false, false]), (200, [false; 5])] {
        let rows: Vec<SummaryRow> = kinds
            .iter()
            .enumerate()
            .map(|(i, group)| {
                if *group {
                    SummaryRow::create_group(AzString::from("Group"))
                } else {
                    row(i as u64, "x")
                }
            })
            .collect();
        let dom = SummaryList::create(SummaryRowVec::from_vec(rows))
            .with_theme(UiTheme::Flat)
            .with_window(first, 1000)
            .with_fixed_heights(true)
            .with_row_height(64)
            .with_group_height(24)
            .with_group_slots(slots.clone())
            .dom();
        let kids = kids(&dom);
        let above = declared_height(&kids[0]).map_or(f32::NAN, |h| h.1);
        let below = declared_height(&kids[kids.len() - 1]).map_or(f32::NAN, |h| h.1);
        let inside: f32 = kinds.iter().map(|group| if *group { 1.5 } else { 4.0 }).sum();
        assert!((above + inside + below - total_rem).abs() < 1e-2, "window at {first}: {above} + {inside} + {below}");
    }
}

#[test]
fn the_new_settings_have_defaults_and_setters() {
    let list = SummaryList::create(day_rows());
    assert!(!list.fixed_heights, "off by default: every list keeps the look it has");
    assert_eq!(list.group_height, 24);
    assert!(list.group_slots.as_ref().is_empty());
    let list = list
        .with_fixed_heights(true)
        .with_group_height(30)
        .with_group_slots(U64Vec::from_vec(vec![2, 9]));
    assert!(list.fixed_heights);
    assert_eq!(list.group_height, 30);
    assert_eq!(list.group_slots.as_ref(), &[2_u64, 9][..]);
}
