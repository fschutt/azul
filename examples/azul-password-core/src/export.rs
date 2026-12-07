//! Export: the vault as CSV, the columns KeePassXC writes (so that KeePassXC, Bitwarden and the
//! browsers can read it back), and as the text of one item.
//!
//! An export is PLAIN TEXT: every password in it is readable by whoever holds the file. The window
//! says so before it writes one; this module only builds the text, in a buffer that is wiped when
//! dropped.

use zeroize::Zeroizing;

use crate::model::{Item, Kind, Vault};

/// The CSV header: KeePassXC's columns.
pub static CSV_HEADER: [&str; 10] = [
    "Group",
    "Title",
    "Username",
    "Password",
    "URL",
    "Notes",
    "TOTP",
    "Icon",
    "Last Modified",
    "Created",
];

/// One CSV cell: always quoted, quotes doubled (a newline in a note stays inside the cell).
fn cell(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        if c == '"' {
            out.push('"');
        }
        out.push(c);
    }
    out.push('"');
}

/// A UTC date and time of seconds since 1970 as `YYYY-MM-DD HH:MM:SS` (the civil-from-days
/// algorithm; no clock, no time zone).
#[must_use]
pub fn date_text(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64;
    let rest = seconds % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

fn notes_of(item: &Item) -> String {
    let mut notes = item.notes.clone();
    // What a CSV has no column for goes into the notes: a card, custom fields.
    let mut extra = Vec::new();
    if item.kind == Kind::Card {
        extra.push(format!(
            "Card: {} {} {} {} {}",
            item.card.holder, item.card.brand, item.card.number, item.card.expiry, item.card.code
        ));
    }
    for f in &item.fields {
        extra.push(format!("{}: {}", f.name, f.value));
    }
    if !extra.is_empty() {
        if !notes.is_empty() {
            notes.push('\n');
        }
        notes.push_str(&extra.join("\n"));
    }
    notes
}

/// The vault as CSV, one row per item.
#[must_use]
pub fn export_csv(vault: &Vault) -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::new());
    for (n, name) in CSV_HEADER.iter().enumerate() {
        if n > 0 {
            out.push(',');
        }
        cell(name, &mut out);
    }
    out.push_str("\r\n");
    for item in &vault.items {
        let row = [
            item.folder.clone(),
            item.title.clone(),
            item.username.clone(),
            item.password.clone(),
            item.urls.first().cloned().unwrap_or_default(),
            notes_of(item),
            item.totp.clone(),
            String::new(),
            date_text(item.modified),
            date_text(item.created),
        ];
        for (n, text) in row.iter().enumerate() {
            if n > 0 {
                out.push(',');
            }
            cell(text, &mut out);
        }
        out.push_str("\r\n");
    }
    out
}
