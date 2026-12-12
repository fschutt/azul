//! The header of a page's version history. The history replaces the frame, so no tab strip stands between the header and the edges
//! of the window: where the system puts its window controls over the content (on a desktop: the traffic lights at the left on macOS,
//! the buttons at the right on Linux and Windows) the header keeps clear of them, as the tab strip of the frame does.

use azul_appkit::ui::TitleInsets;

/// The room the header keeps at the sides of the window beside its buttons, px.
const SIDE_PAD: f32 = 12.0;

/// The style of the header row: Back, the title and Restore, wrapped where the window is narrow. The row keeps the controls' room
/// (`insets`) clear at both ends and is at least as tall as the title bar they sit in.
#[must_use]
pub(crate) fn header_css(insets: TitleInsets) -> String {
    format!(
        "display: flex; flex-direction: row; flex-wrap: wrap; align-items: center; gap: 6px; box-sizing: border-box; \
         min-height: {height}px; padding: 6px {right}px 6px {left}px; flex-shrink: 0;",
        height = insets.height,
        left = SIDE_PAD + insets.left.max(0.0),
        right = SIDE_PAD + insets.right.max(0.0),
    )
}

#[cfg(test)]
#[path = "ui_history_test.rs"]
mod ui_history_test;
