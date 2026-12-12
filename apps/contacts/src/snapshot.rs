//! What the debug server's `azcontacts_state` op answers: the window's state as one JSON object, so
//! that a scenario file checks the STATE it drove the window into (`assert_response` with a path:
//! `result.reading`, `result.selected`, `result.contacts`) and not only the words on the screen.
//! Which contact the list follows, which screen is open, how many contacts the book has after an
//! import are questions the pictures answer badly and a path answers exactly.
//!
//! This file only makes the text (no azul type, so its tests run anywhere); `e2e_ops.rs` fills a
//! [`Snapshot`] from the app.

/// The window's state, as far as a scenario asks for it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Snapshot {
    /// The phone's layout is the one in use.
    pub phone: bool,
    /// The contacts of the book.
    pub contacts: usize,
    /// How many of them are favorites.
    pub favorites: usize,
    /// The possible duplicates the finder sees (pairs).
    pub duplicates: usize,
    /// The contacts the list has rows for (the search, the group and the cap taken into account).
    pub listed: usize,
    /// What the list shows: `all`, `favorites`, `recent` or `group`.
    pub shown: &'static str,
    /// The name of the group while `shown` is `group`.
    pub group: String,
    /// The search field's text.
    pub query: String,
    /// The order: `first` or `last` name.
    pub sort: &'static str,
    /// The shown name of the selected contact; empty where there is none.
    pub selected: String,
    /// Where the selected contact stands among the list's rows (the letters' headers count), `None`
    /// where it is not in the list.
    pub selected_row: Option<usize>,
    /// What the main view shows: `card` (the list), `edit`, `import` or `merge`.
    pub reading: &'static str,
    /// The window has a Preview.
    pub preview: bool,
    /// The Preview is shown open (View > Preview).
    pub preview_open: bool,
    /// `expanded`, `rail` or `handle`.
    pub sidebar: &'static str,
    /// A phone's sheet: `none`, `contact`, `file` or `question`.
    pub sheet: &'static str,
    /// The ribbon's tab (File is 0).
    pub tab: usize,
    /// The status line's notice.
    pub notice: String,
    /// Delete was pressed and the question is open.
    pub confirm_delete: bool,
    /// The rows of the import preview.
    pub import_rows: usize,
    /// What the import preview says is wrong with the file.
    pub import_problems: usize,
    /// What the file field of the import screen says (the name of a file that arrived, else what was typed).
    pub import_field: String,
    /// The pairs the merge screen holds.
    pub merge_pairs: usize,
    /// The settings page replaces the window.
    pub settings: bool,
    /// The batches of writes on their way to the drive (`PendingWrites::in_flight`): a scenario waits for 0 instead of a fixed time.
    pub writes_in_flight: usize,
}

/// `text` as a JSON string, quotes included: the quote and the backslash escaped, the control
/// characters as `\n` / `\t` / `\r` or `\u00xx`.
#[must_use]
pub(crate) fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl Snapshot {
    /// The state as the op's answer: `{"success":true,"phone":false,...}`.
    #[must_use]
    pub(crate) fn to_json(&self) -> String {
        let row = self.selected_row.map_or_else(|| "null".to_string(), |r| r.to_string());
        let parts = [
            "\"success\":true".to_string(),
            format!("\"phone\":{}", self.phone),
            format!("\"contacts\":{}", self.contacts),
            format!("\"favorites\":{}", self.favorites),
            format!("\"duplicates\":{}", self.duplicates),
            format!("\"listed\":{}", self.listed),
            format!("\"shown\":{}", quoted(self.shown)),
            format!("\"group\":{}", quoted(&self.group)),
            format!("\"query\":{}", quoted(&self.query)),
            format!("\"sort\":{}", quoted(self.sort)),
            format!("\"selected\":{}", quoted(&self.selected)),
            format!("\"selected_row\":{row}"),
            format!("\"reading\":{}", quoted(self.reading)),
            format!("\"preview\":{}", self.preview),
            format!("\"preview_open\":{}", self.preview_open),
            format!("\"sidebar\":{}", quoted(self.sidebar)),
            format!("\"sheet\":{}", quoted(self.sheet)),
            format!("\"tab\":{}", self.tab),
            format!("\"notice\":{}", quoted(&self.notice)),
            format!("\"confirm_delete\":{}", self.confirm_delete),
            format!("\"import_rows\":{}", self.import_rows),
            format!("\"import_problems\":{}", self.import_problems),
            format!("\"import_field\":{}", quoted(&self.import_field)),
            format!("\"merge_pairs\":{}", self.merge_pairs),
            format!("\"settings\":{}", self.settings),
            format!("\"writes_in_flight\":{}", self.writes_in_flight),
        ];
        format!("{{{}}}", parts.join(","))
    }
}

#[cfg(test)]
#[path = "snapshot_test.rs"]
mod snapshot_test;
