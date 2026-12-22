//! What the File pages of the document apps are made of, one copy for all of them (feature `azul`): AzWriter, AzSheets and AzShow open, save
//! and export in the same words and at the same places. `pages_view` lays the pages out; these draw what is in one.
//!
//! ```text
//!  [Open a File…]                        actions: a row of buttons, the first of them the page's own
//! ----------------------------------
//!  (icon) Budget 2027      3 sheets      rows: a document to open, a format to export to; a click anywhere on the row
//!  (icon) Holidays          1 sheet
//! ----------------------------------
//! ```

use azul::{
    callbacks::{ButtonOnClickCallbackType, RefAny},
    dom::Dom,
    str::String as AzString,
    widgets::{Button, ButtonType},
};

use crate::{
    about::AboutInfo,
    edit_line::plain_key,
    l10n::{app_word, label},
    look::NARROW,
};

/// The key of the button that asks for a file of any folder.
pub const OPEN_FILE_KEY: &str = "kit-file-open";
/// The key of the line that says the document has changes no file has.
pub const CHANGED_KEY: &str = "kit-file-changed";
/// The key of the line that says it has none.
pub const SAVED_KEY: &str = "kit-doc-saved";

/// A row of a page: a document, a format. A click on it runs `callback` with `data`.
pub struct FileRow {
    /// The name of its glyph.
    pub icon: String,
    /// What it is: a key of the resources, or words as they are (a title).
    pub title: String,
    /// What else there is to know, in a few words, at the end of the row; it may be empty.
    pub detail: String,
    /// For scenarios.
    pub id: Option<AzString>,
    pub open: (RefAny, ButtonOnClickCallbackType),
}

impl FileRow {
    #[must_use]
    pub fn create(icon: &str, title: &str, data: RefAny, callback: ButtonOnClickCallbackType) -> Self {
        Self { icon: icon.to_string(), title: title.to_string(), detail: String::new(), id: None, open: (data, callback) }
    }

    #[must_use]
    pub fn with_detail(mut self, detail: &str) -> Self {
        self.detail = detail.to_string();
        self
    }

    #[must_use]
    pub fn with_id(mut self, id: AzString) -> Self {
        self.id = Some(id);
        self
    }
}

fn row_css() -> String {
    format!(
        "display: flex; flex-direction: row; align-items: center; box-sizing: border-box; width: 100%; min-width: 0px; min-height: 44px; \
         padding: 6px 10px; margin: 0px; border: none; border-bottom: 1px solid system:separator; background: transparent; \
         color: system:text; font-size: 14px; text-align: left; :hover {{ background: system:selection-background-inactive; }} \
         {NARROW} {{ min-height: 52px; padding: 8px 4px; font-size: 17px; }}"
    )
}

/// The rows, one under the other.
#[must_use]
pub fn rows(list: Vec<FileRow>) -> Dom {
    let mut column = Dom::create_div()
        .with_css("display: flex; flex-direction: column; min-width: 0px; border-top: 1px solid system:separator;");
    for row in list {
        let mut parts = vec![
            Dom::create_icon(row.icon.as_str())
                .with_css("font-size: 20px; margin-right: 12px; flex-shrink: 0; color: system:secondary-text;"),
            Dom::create_p_with_text(label(&row.title)).with_css(
                "margin: 0px; flex: 1 1 0px; min-width: 0px; font-size: inherit; white-space: nowrap; overflow: hidden; text-overflow: ellipsis;",
            ),
        ];
        if !row.detail.is_empty() {
            parts.push(
                Dom::create_p_with_text(label(&row.detail))
                    .with_css("margin: 0px 0px 0px 12px; flex-shrink: 0; font-size: 12px; white-space: nowrap; color: system:secondary-text;"),
            );
        }
        let (data, callback) = row.open;
        let key = plain_key(&row_css(), label(&row.title), data, callback, parts);
        column.add_child(match row.id {
            Some(id) => key.with_id(id),
            None => key,
        });
    }
    column
}

/// The title of a page about one document.
#[must_use]
pub fn title(text: &str) -> Dom {
    Dom::create_h2_with_text(label(text))
        .with_css("margin: 0px 0px 12px 0px; font-size: 26px; font-weight: 400; overflow-wrap: anywhere;")
}

/// A line of text.
#[must_use]
pub fn line(text: &str) -> Dom {
    Dom::create_p_with_text(label(text))
        .with_css(format!("margin: 0px 0px 6px 0px; font-size: 14px; line-height: 20px; {NARROW} {{ font-size: 16px; line-height: 22px; }}"))
}

/// A button of a page; `primary` is what the page is for.
#[must_use]
pub fn button(text: &str, primary: bool, data: RefAny, callback: ButtonOnClickCallbackType) -> Dom {
    let button = Button::create(label(text));
    let button = if primary { button.with_button_type(ButtonType::Primary) } else { button };
    button.with_on_click(data, callback).dom()
}

/// The buttons of a page, side by side; they wrap in a narrow window.
#[must_use]
pub fn actions(buttons: Vec<Dom>) -> Dom {
    let mut row = Dom::create_div().with_css("display: flex; flex-direction: row; flex-wrap: wrap; flex-shrink: 0; margin: 4px 0px 8px 0px;");
    for button in buttons {
        row.add_child(Dom::create_div().with_css("margin: 0px 8px 8px 0px;").with_child(button));
    }
    row
}

/// The content of a page, one part under the other.
#[must_use]
pub fn page(parts: Vec<Dom>) -> Dom {
    Dom::create_div().with_css("display: flex; flex-direction: column; flex-grow: 1; min-width: 0px;").with_children(parts)
}

/// The About page of an app: its icon, its name and version, what it is, whose it is, and the programs of others in it with their licences.
#[must_use]
pub fn about_app(info: &AboutInfo, icon: &str, copyright: &str, credits: &[(&str, &str)]) -> Dom {
    let quiet = |text: AzString| Dom::create_p_with_text(text).with_css("margin: 0px 0px 6px 0px; font-size: 13px; color: system:secondary-text;");
    let mut list = Dom::create_div()
        .with_css("display: flex; flex-direction: column; margin-top: 12px; border-top: 1px solid system:separator;");
    for (name, licence) in credits {
        list.add_child(
            Dom::create_div()
                .with_css(
                    "display: flex; flex-direction: row; justify-content: space-between; padding: 8px 4px; font-size: 14px; \
                     border-bottom: 1px solid system:separator;",
                )
                .with_child(Dom::create_p_with_text(*name).with_css("margin: 0px;"))
                .with_child(Dom::create_p_with_text(*licence).with_css("margin: 0px 0px 0px 12px; color: system:secondary-text;")),
        );
    }
    page(vec![
        Dom::create_icon(icon).with_css("font-size: 48px; margin-bottom: 8px; color: system:accent;"),
        title(info.name),
        quiet(AzString::from(info.version)),
        line(&app_word(info.name, "about-summary", info.summary)),
        quiet(label(copyright)),
        list,
    ])
}

#[cfg(test)]
#[path = "file_pages_test.rs"]
mod file_pages_test;
