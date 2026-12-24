//! The File and settings pages of an app, inside its frame (the leather strip, the tab pills with FILE selected and the gold line stay
//! on screen above them): no window-filling backstage, no title bar of its own.
//!
//! ```text
//!  desktop                                             phone
//! ┌ list, 240 px ─┬─ the selected page ─────────┐     ┌──────────────────────┐
//! │ ⓘ Info        │  at most 640 px wide,        │     │ Open (the selected)  │
//! │ ＋ New         │  24 px of padding            │     │  its rows            │
//! │ ▤ Open        │                              │     │ Info                 │
//! │ ...           │                              │     │  its rows  ...       │
//! └───────────────┴──────────────────────────────┘     └──────────────────────┘
//! ```
//!
//! A desktop shows the list of the pages at the left (rows of 40 px: an 18 px glyph and the name at 14 px, the selected row on
//! `system:selection-background-inactive`) and the selected page beside it; an app with one page has no list. A phone shows every page in
//! one scroll, each under its name (20 dp, weight 400), the selected one first: "New or open" is at the top when a person asked for it.
//! The app builds the content of each page and says what a row does; the kit lays them out.

use azul::{
    callbacks::{ButtonOnClickCallbackType, RefAny},
    dom::Dom,
    str::String as AzString,
};

use crate::{command_bar::BarState, edit_line::plain_key, l10n::label};

/// The width of the list of a desktop's pages, in px.
pub const LIST_PX: u32 = 240;
/// The height of a row of the list, in px.
pub const ROW_PX: u32 = 40;
/// The widest a page's content column grows, in px.
pub const CONTENT_MAX_PX: u32 = 640;
/// What the band's search line says while the pages are shown: it searches the names of the pages and of their settings.
pub const SEARCH_SCOPE: &str = "kit-settings-search";
/// The names of the settings on the kit's settings page, for [`Page::with_terms`] of the page that holds it.
pub const SETTINGS_TERMS: &[&str] =
    &["kit-general-language", "kit-general-mode", "kit-general-text-size", "kit-general-theme", "kit-general-stone", "kit-data-folder"];

/// One page: its name (a key of the resources), its glyph, its content and who hears a click on its row.
pub struct Page {
    pub name: String,
    pub icon: String,
    pub content: Dom,
    pub open: (RefAny, ButtonOnClickCallbackType),
    /// A gap above the row (the last row, Close, stands apart).
    pub gap_before: bool,
    /// The names of the settings on the page (keys of the resources or plain words): a search finds the page by them too.
    pub terms: Vec<String>,
    /// The id of the page's row in a desktop's list (a scenario clicks it by this; none: the row has no id).
    pub row_id: Option<String>,
    /// The only page the app has, and not the only one a search found: it needs no list.
    pub alone: bool,
}

impl Page {
    /// A page named `name` with the glyph `icon` and `content`; a click on its row runs `callback` with `data`.
    #[must_use]
    pub fn create(name: &str, icon: &str, content: Dom, data: RefAny, callback: ButtonOnClickCallbackType) -> Self {
        Self { name: name.to_string(), icon: icon.to_string(), content, open: (data, callback), gap_before: false, terms: Vec::new(), row_id: None, alone: false }
    }

    /// The names of the settings on the page, which a search of the settings also finds it by.
    #[must_use]
    pub fn with_terms(mut self, terms: &[&str]) -> Self {
        self.terms = terms.iter().map(|t| (*t).to_string()).collect();
        self
    }

    /// Whether `needle` (case ignored) is in the page's name or in the name of one of its settings, as the window's language says
    /// them. An empty needle finds every page.
    #[must_use]
    pub fn matches(&self, needle: &str) -> bool {
        let needle = needle.trim().to_lowercase();
        needle.is_empty()
            || core::iter::once(&self.name).chain(self.terms.iter()).any(|key| label(key).to_lowercase().contains(&needle))
    }

    /// The id of the page's row in a desktop's list.
    #[must_use]
    pub fn with_row_id(mut self, id: &str) -> Self {
        self.row_id = Some(id.to_string());
        self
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
pub fn pages_view(mut pages: Vec<Page>, selected: usize, phone: bool) -> Dom {
    if phone {
        if selected < pages.len() {
            let first = pages.remove(selected);
            pages.insert(0, first);
        }
        let mut column = Dom::create_div().with_css(
            "display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; overflow-y: auto; padding: 8px 16px 24px 16px;",
        );
        for page in pages {
            column.add_child(
                Dom::create_h2_with_text(label(&page.name))
                    .with_css("margin: 16px 0px 8px 0px; font-size: 20px; font-weight: 400; flex-shrink: 0; color: system:text;"),
            );
            // each page as tall as it is: the column scrolls, a page that gave way would lie over the next one
            column.add_child(page.content.with_css("flex-grow: 0; flex-shrink: 0; padding: 0px; overflow-y: visible;"));
        }
        return column;
    }
    let mut list = Dom::create_div().with_css(format!(
        "display: flex; flex-direction: column; flex-shrink: 0; width: {LIST_PX}px; min-width: {LIST_PX}px; padding: 8px 0px; \
         border-right: 1px solid system:separator; overflow-y: auto;"
    ));
    let mut shown = None;
    let alone = pages.iter().all(|page| page.alone);
    for (index, page) in pages.into_iter().enumerate() {
        let on = index == selected;
        let (data, callback) = page.open;
        let row = plain_key(
            &row_css(on, page.gap_before),
            label(&page.name),
            data,
            callback,
            vec![
                Dom::create_icon(page.icon.as_str())
                    .with_css("font-size: 18px; margin-right: 12px; color: system:secondary-text;"),
                Dom::create_p_with_text(label(&page.name)).with_css("margin: 0px; font-size: 14px;"),
            ],
        );
        list.add_child(match page.row_id {
            Some(id) => row.with_id(AzString::from(id)),
            None => row,
        });
        if on {
            shown = Some(page.content);
        }
    }
    let page = Dom::create_div()
        .with_css(format!("display: flex; flex-direction: column; flex-grow: 1; min-width: 0px; max-width: {CONTENT_MAX_PX}px;"))
        .with_child(shown.unwrap_or_else(Dom::create_div));
    let mut view = Dom::create_div()
        .with_css("display: flex; flex-direction: row; flex-grow: 1; min-height: 0px; background: system:background;");
    if !alone {
        view.add_child(list);
    }
    view.with_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: column; flex-grow: 1; min-width: 0px; padding: 24px; overflow-y: auto;")
                .with_child(page),
        )
}

/// The block of the FILE tab while the pages are the body: the location block over the band's search line, which then searches the
/// pages and their settings ([`SEARCH_SCOPE`]). The location gives up height first; the search line keeps its own. A phone's band has room for
/// one of the two, and its pages are one scroll: it has the location alone.
#[must_use]
pub fn location_with_search(location: Dom, search_line: Dom) -> Dom {
    if crate::shell::is_phone() {
        return location;
    }
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-width: 0px;")
        .with_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: column; flex: 1 1 0px; min-height: 0px; overflow: hidden;")
                .with_child(location),
        )
        .with_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; flex-grow: 0; flex-shrink: 0; min-width: 0px; padding: 0px 12px 6px 12px;")
                .with_child(search_line),
        )
}

/// What the search line of the FILE tab filters the pages by (for [`found_pages`]): what stands in the bar, and on a phone nothing, because
/// its FILE tab shows no search line ([`location_with_search`]) and nobody could take the word away there.
#[must_use]
pub fn needle_of(bar: &BarState, phone: bool) -> &str {
    if phone {
        ""
    } else {
        bar.needle()
    }
}

/// The pages a search of the settings finds, and where the selected page is among them: the selected page if it is found, else
/// the first page found. A page that is not found is left out of the list; with an empty needle every page stays.
#[must_use]
pub fn found_pages(pages: Vec<Page>, selected: usize, needle: &str) -> (Vec<Page>, usize) {
    let mut kept = Vec::with_capacity(pages.len());
    let mut at = None;
    let alone = pages.len() == 1;
    for (index, mut page) in pages.into_iter().enumerate() {
        page.alone = alone;
        if page.matches(needle) {
            if index == selected {
                at = Some(kept.len());
            }
            kept.push(page);
        }
    }
    (kept, at.unwrap_or(0))
}

#[cfg(test)]
#[path = "pages_view_test.rs"]
mod pages_view_test;
