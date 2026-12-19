//! A press whose callbacks stopped it ends its selection gesture, whether or not its pass placed a caret.

use rust_fontconfig::FcFontCache;

use azul_core::{events::SystemChange, geom::LogicalPosition};

use super::end_vetoed_press;
use crate::window::LayoutWindow;

fn latched() -> LayoutWindow {
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    lw.text_selection_drag_anchor = Some(LogicalPosition::new(40.0, 300.0));
    lw
}

/// A table's column border stops the press it takes; on a simulated phone that pass placed no caret, and the
/// drag of the border went on as a text selection from the press point (AzWriter's phone, SHOTS12).
#[test]
fn a_stopped_press_drops_its_anchor_without_a_caret_in_its_pass() {
    let mut lw = latched();
    end_vetoed_press(&mut lw, &[], true, true);
    assert_eq!(lw.text_selection_drag_anchor, None);
}

#[test]
fn a_press_nobody_stopped_keeps_its_anchor() {
    let mut lw = latched();
    end_vetoed_press(&mut lw, &[], false, true);
    assert!(lw.text_selection_drag_anchor.is_some());
}

/// A stopped key or move is no press: the selection gesture under way goes on.
#[test]
fn a_stopped_pass_without_a_press_keeps_the_anchor() {
    let mut lw = latched();
    end_vetoed_press(&mut lw, &[SystemChange::StartAutoScrollTimer], true, false);
    assert!(lw.text_selection_drag_anchor.is_some());
}
