//! The File and settings pages of an app, inside its frame (the leather strip, the tab pills with FILE selected and the gold line stay
//! on screen above them): no window-filling backstage, no title bar of its own.
//!
//! ```text
//!  desktop                                             phone
//! ┌ list, 240 px ─┬─ the selected page ─────────┐     ┌──────────────────────┐
//! │ ⓘ Info        │  at most 640 px wide,        │     │ Info                 │
//! │ ＋ New         │  24 px of padding            │     │  its rows            │
//! │ ▤ Open        │                              │     │ New                  │
//! │ ...           │                              │     │  its rows  ...       │
//! └───────────────┴──────────────────────────────┘     └──────────────────────┘
//! ```
//!
//! A desktop shows the list of the pages at the left (rows of 40 px: an 18 px glyph and the name at 14 px, the selected row on
//! `system:selection-background-inactive`) and the selected page beside it. A phone shows every page in one scroll, each under its name
//! (20 dp, weight 400). The app builds the content of each page and says what a row does; the kit lays them out.

use azul::{
    callbacks::{ButtonOnClickCallbackType, RefAny},
    dom::Dom,
};

use crate::{edit_line::plain_key, l10n::label};

/// The width of the list of a desktop's pages, in px.
pub const LIST_PX: u32 = 240;
/// The height of a row of the list, in px.
pub const ROW_PX: u32 = 40;
/// The widest a page's content column grows, in px.
pub const CONTENT_MAX_PX: u32 = 640;

/// One page: its name (a key of the resources), its glyph, its content and who hears a click on its row.
pub struct Page {
    pub name: String,
    pub icon: String,
    pub content: Dom,
    pub open: (RefAny, ButtonOnClickCallbackType),
    /// A gap above the row (the last row, Close, stands apart).
    pub gap_before: bool,
}

impl Page {
    /// A page named `name` with the glyph `icon` and `content`; a click on its row runs `callback` with `data`.
    #[must_use]
    pub fn create(name: &str, icon: &str, content: Dom, data: RefAny, callback: ButtonOnClickCallbackType) -> Self {
        Self { name: name.to_string(), icon: icon.to_string(), content, open: (data, callback), gap_before: false }
    }

    /// The row stands apart from the one above it.
    #[must_use]
    pub fn with_gap_before(mut self) -> Self {
        self.gap_before = true;
        self
    }
}

/// The style of a row of the list; `selected` is the shown page.
#[must_use]
pub fn row_css(selected: bool, gap_before: bool) -> String {
    let ground = if selected { "background: system:selection-background-inactive;" } else { "background: transparent;" };
    let gap = if gap_before { 16 } else { 0 };
    format!(
        "display: flex; flex-direction: row; align-items: center; box-sizing: border-box; height: {ROW_PX}px; min-height: {ROW_PX}px; \
         padding: 0px 16px; margin: {gap}px 0px 0px 0px; border: none; {ground} color: system:text; font-size: 14px; text-align: left;"
    )
}

/// The pages as the body of the frame: the list and the page `selected` on a desktop, every page in one scroll on a phone.
#[must_use]
pub fn pages_view(pages: Vec<Page>, selected: usize, phone: bool) -> Dom {
    if phone {
        let mut column = Dom::create_div().with_css(
            "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; overflow-y: auto; padding: 8px 16px 24px 16px;",
        );
        for page in pages {
            column.add_child(
                Dom::create_h2_with_text(label(&page.name))
                    .with_css("margin: 16px 0px 8px 0px; font-size: 20px; font-weight: 400; color: system:text;"),
            );
            column.add_child(page.content.with_css("flex-grow: 0; padding: 0px; overflow-y: visible;"));
        }
        return column;
    }
    let mut list = Dom::create_div().with_css(format!(
        "display: flex; flex-direction: column; flex-shrink: 0; width: {LIST_PX}px; min-width: {LIST_PX}px; padding: 8px 0px; \
         border-right: 1px solid system:separator; overflow-y: auto;"
    ));
    let mut shown = None;
    for (index, page) in pages.into_iter().enumerate() {
        let on = index == selected;
        let (data, callback) = page.open;
        list.add_child(plain_key(
            &row_css(on, page.gap_before),
            label(&page.name),
            data,
            callback,
            vec![
                Dom::create_icon(page.icon.as_str())
                    .with_css("font-size: 18px; margin-right: 12px; color: system:secondary-text;"),
                Dom::create_p_with_text(label(&page.name)).with_css("margin: 0px; font-size: 14px;"),
            ],
        ));
        if on {
            shown = Some(page.content);
        }
    }
    let page = Dom::create_div()
        .with_css(format!("display: flex; flex-direction: column; flex-grow: 1; min-width: 0px; max-width: {CONTENT_MAX_PX}px;"))
        .with_child(shown.unwrap_or_else(Dom::create_div));
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-grow: 1; min-height: 0px; background: system:background;")
        .with_child(list)
        .with_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: column; flex-grow: 1; min-width: 0px; padding: 24px; overflow-y: auto;")
                .with_child(page),
        )
}

#[cfg(test)]
#[path = "pages_view_test.rs"]
mod pages_view_test;
