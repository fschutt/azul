//! `column-rule`: the line between two columns, painted as the left side of a `Border` item.
//!
//! The declaration was read and nothing was drawn, so the two-column article of the guide had no line.

use azul_css::props::{basic::color::ColorU, style::border::BorderStyle};
use azul_layout::solver3::display_list::DisplayListItem;

use crate::outline_in_the_display_list::run_layout;

/// A line: the middle of it, how wide and how tall it is, its style and its colour.
#[derive(Debug, Clone, PartialEq)]
struct Line {
    middle: f32,
    width: f32,
    height: f32,
    style: BorderStyle,
    color: ColorU,
}

fn lines(html: &str) -> Vec<Line> {
    run_layout(html)
        .into_iter()
        .filter_map(|item| match item {
            DisplayListItem::Border { bounds, colors, styles, .. } => {
                let rect = bounds.0;
                Some(Line {
                    middle: rect.origin.x + rect.size.width / 2.0,
                    width: rect.size.width,
                    height: rect.size.height,
                    style: styles.left?.get_property()?.inner,
                    color: colors.left?.get_property()?.inner,
                })
            }
            _ => None,
        })
        .collect()
}

/// Boxes of 40px in a container 320px wide at the left edge of the page.
fn columns(style: &str, boxes: usize) -> String {
    let boxes = "<div style=\"height: 40px;\"></div>".repeat(boxes);
    format!(
        "<html><head><style>* {{ margin: 0; padding: 0; }}</style></head><body>\
         <div style=\"width: 320px; column-gap: 20px; {style}\">{boxes}</div></body></html>"
    )
}

#[test]
fn a_line_stands_in_the_middle_of_the_gap() {
    let found = lines(&columns("column-count: 2; column-rule: 2px dashed #ff0000;", 4));
    let red = ColorU { r: 255, g: 0, b: 0, a: 255 };
    assert_eq!(
        found,
        [Line { middle: 160.0, width: 2.0, height: 80.0, style: BorderStyle::Dashed, color: red }]
    );
}

#[test]
fn a_column_with_nothing_in_it_has_no_line_in_front() {
    let middles = |boxes| -> Vec<f32> {
        lines(&columns("column-count: 3; column-rule: 1px solid #ccc;", boxes)).iter().map(|l| l.middle.round()).collect()
    };
    assert_eq!(middles(3), [103.0, 217.0]);
    assert_eq!(middles(2), [103.0]);
    assert!(middles(1).is_empty());
}

#[test]
fn text_directly_in_the_container_has_its_line() {
    let html = "<html><body><article style=\"width: 300px; column-count: 2; column-gap: 24px; column-rule: 1px solid #ccc;\">\
                Long-form prose that flows naturally across two balanced columns. Content splits evenly between columns.\
                </article></body></html>";
    assert_eq!(lines(html).len(), 1);
}

#[test]
fn a_rule_without_a_style_paints_nothing() {
    assert!(lines(&columns("column-count: 2; column-rule-width: 4px;", 4)).is_empty());
    assert!(lines(&columns("column-count: 2;", 4)).is_empty());
    // Without columns there is no gap.
    assert!(lines(&columns("column-rule: 1px solid #ccc;", 4)).is_empty());
}
