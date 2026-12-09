//! The bar's shell state without a window.

use super::*;

/// A fresh bar has run nothing, shows no output and keeps no history until the file is read.
#[test]
fn a_fresh_bar_runs_nothing() {
    let bar = CommandBar::default();
    assert!(!bar.running());
    assert!(bar.run.is_none());
    assert!(!bar.output_open);
    assert!(bar.notice.is_none());
    assert_eq!(bar.history_file, HistoryFile::Unread);
    assert!(bar.bar.history().entries().is_empty());
}

/// The box around the output's TerminalView is positioned and as tall as the pane, so the absolute view fills that box
/// and not the window.
#[test]
fn the_output_view_sits_in_a_positioned_box_of_the_panes_height() {
    let css = output_body_css();
    assert!(css.contains("position: relative;"), "{css}");
    assert!(css.contains(&format!("height: {OUTPUT_PX}px;")), "{css}");
}
