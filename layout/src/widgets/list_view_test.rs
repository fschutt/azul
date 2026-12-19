//! The rules between the columns of a list: every column but the last has one on its right, in the header
//! and in every row, and a row carries no vertical padding of its own, so a cell's rule is as tall as the
//! row and meets the rule of the row above and below.

use azul_css::dynamic_selector::DynamicSelector;

use super::*;

fn titles(names: &[&str]) -> StringVec {
    StringVec::from_vec(names.iter().map(|s| AzString::from(*s)).collect::<Vec<_>>())
}

fn row_of(cells: usize) -> ListViewRow {
    ListViewRow {
        cells: DomVec::from_vec(
            (0..cells)
                .map(|i| Dom::create_p_with_text(format!("c{i}")))
                .collect::<Vec<_>>(),
        ),
        height: None.into(),
    }
}

/// The px of the last width the node declares for its right border, at rest.
fn right_rule_px(node: &Dom) -> Option<f32> {
    let mut found = None;
    for (property, conditions) in node.root.style.iter_inline_properties() {
        let at_rest = !conditions
            .as_ref()
            .iter()
            .any(|c| matches!(c, DynamicSelector::PseudoState(_)));
        if !at_rest {
            continue;
        }
        if let CssProperty::BorderRightWidth(value) = property {
            if let Some(width) = value.get_property() {
                found = Some(width.inner.to_pixels_internal(0.0, 16.0, 16.0));
            }
        }
    }
    found
}

/// The px of the last top padding the node declares at rest.
fn top_padding_px(node: &Dom) -> Option<f32> {
    let mut found = None;
    for (property, conditions) in node.root.style.iter_inline_properties() {
        let at_rest = !conditions
            .as_ref()
            .iter()
            .any(|c| matches!(c, DynamicSelector::PseudoState(_)));
        if !at_rest {
            continue;
        }
        if let CssProperty::PaddingTop(value) = property {
            if let Some(padding) = value.get_property() {
                found = Some(padding.inner.to_pixels_internal(0.0, 16.0, 16.0));
            }
        }
    }
    found
}

#[test]
fn every_column_but_the_last_has_a_rule_on_its_right_in_every_look() {
    for theme in [UiTheme::Flat, UiTheme::Flora] {
        let dom = ListView::create(titles(&["Name", "Type", "Size"]))
            .with_rows(ListViewRowVec::from_vec(vec![row_of(3), row_of(3)]))
            .with_theme(theme)
            .dom();
        let [header, rows] = dom.children.as_ref() else {
            panic!("{theme:?}: a list is [header, rows]");
        };
        let titles = header.children.as_ref();
        assert_eq!(titles.len(), 3);
        for title in &titles[..2] {
            assert_eq!(right_rule_px(title), Some(1.0), "{theme:?}: a title has its rule");
        }
        assert_eq!(
            right_rule_px(&titles[2]),
            Some(0.0),
            "{theme:?}: the last title closes the header without a rule"
        );
        for row in rows.children.as_ref() {
            let cells = row.children.as_ref();
            assert_eq!(cells.len(), 3);
            for cell in &cells[..2] {
                assert_eq!(right_rule_px(cell), Some(1.0), "{theme:?}: a cell has its rule");
            }
            assert_eq!(
                right_rule_px(&cells[2]),
                Some(0.0),
                "{theme:?}: the last cell has no rule"
            );
        }
    }
}

#[test]
fn a_row_has_no_vertical_padding_and_its_cells_carry_it() {
    for theme in [UiTheme::Flat, UiTheme::Flora] {
        let dom = ListView::create(titles(&["Name", "Size"]))
            .with_rows(ListViewRowVec::from_vec(vec![row_of(2)]))
            .with_theme(theme)
            .dom();
        let rows = &dom.children.as_ref()[1];
        let row = &rows.children.as_ref()[0];
        assert_eq!(
            top_padding_px(row),
            None,
            "{theme:?}: padding on the row would stop the rules of its cells short of its edges"
        );
        for cell in row.children.as_ref() {
            assert!(
                top_padding_px(cell).is_some_and(|px| px > 0.0),
                "{theme:?}: a cell keeps the room between its text and the row's edge"
            );
        }
    }
}
