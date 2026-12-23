//! AzMail's reading pane: a newsletter of 600 px in a pane of 480 px. The box around the mail is as wide as the pane, the
//! mail scrolls inside it, and the bar that says so stays, also where the system's bars show only while something scrolls.

use azul_core::dom::DomId;
use azul_layout::solver3::display_list::DisplayListItem;

use crate::table_markup::{body, rect};

/// The bars the pane draws around a mail `width` px wide (whether each lies flat), and how wide the box around the mail is.
fn pane(width: u32) -> (Vec<bool>, f32) {
    let lw = body(&format!(
        "<div style=\"display: flex; flex-direction: column; width: 480px\">\
         <div style=\"display: flex; flex-direction: column; min-width: 0px\">\
         <div id=\"mail\" style=\"overflow-x: auto; overflow-y: hidden; -azul-scrollbar-visibility: always\">\
         <div style=\"display: inline-block; min-width: 100%; box-sizing: border-box\"><div style=\"padding: 12px\">\
         <table width=\"{width}\"><tr><td>Plant bulbs before the first frost</td></tr></table>\
         </div></div></div></div></div>"
    ));
    let bars = lw.layout_results[&DomId::ROOT_ID]
        .display_list
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayListItem::ScrollBar { bounds, .. } => Some(bounds.0.size.width > bounds.0.size.height),
            DisplayListItem::ScrollBarStyled { info } => Some(info.bounds.0.size.width > info.bounds.0.size.height),
            _ => None,
        })
        .collect();
    (bars, rect(&lw, "mail").size.width)
}

#[test]
fn a_wide_mail_scrolls_in_its_pane_and_a_narrow_one_has_no_bar() {
    let (bars, width) = pane(600);
    assert!((width - 480.0).abs() < 0.5, "the box is the pane's: {width}");
    assert_eq!(bars, [true], "one bar, at the foot of a mail that goes on at the right, none beside it");
    assert!(pane(300).0.is_empty(), "nothing to scroll, no bar");
}
