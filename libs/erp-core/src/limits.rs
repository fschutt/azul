//! The most of everything. A limit caps and says so with a sentence. It never crashes.
//!
//! lane L1: owns this file. The numbers below are the ones the design names (sections 6.5 and
//! 14.2). The functions say what is said when a cap is hit, and [`clamp_limits`] keeps a limit that
//! a setting raised or lowered inside a range that makes sense.

use crate::db::Limits;

/// The most rows one list query returns.
pub const MAX_ROWS: usize = 100_000;
/// The longest text of one field, in bytes (64 KiB).
pub const MAX_TEXT_BYTES: usize = 65_536;
/// The most parameters one statement takes.
pub const MAX_PARAMS: usize = 64;
/// The longest text of one scene, in bytes (16 MiB, the cap of the e2e runner and of `azlin-appkit`).
pub const MAX_SCENE_BYTES: usize = azul_appkit::app_state::MAX_STATE_BYTES;
/// The largest CSV file the import reads, in bytes (64 MiB).
pub const MAX_CSV_BYTES: usize = 64 << 20;
/// The longest email address, in characters.
pub const MAX_EMAIL_CHARS: usize = 254;
/// The longest name of a person or a company, in characters.
pub const MAX_NAME_CHARS: usize = 200;
/// The shortest password, in characters.
pub const MIN_PASSWORD_CHARS: usize = 12;
/// The longest password, in characters.
pub const MAX_PASSWORD_CHARS: usize = 1_024;

/// The longest array a statement takes (a list of rows as JSON), as a multiple of the text cap: 4 MiB
/// at the default.
pub const ARRAY_FACTOR: usize = 64;

/// One cap, for the list of caps a settings page shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cap {
    /// What the cap is about.
    pub name: &'static str,
    /// The default value.
    pub value: usize,
    /// The unit of the value.
    pub unit: &'static str,
    /// Whether a setting may change it.
    pub settable: bool,
}

/// Every cap of the data layer.
pub static CAPS: [Cap; 9] = [
    Cap { name: "rows per query", value: MAX_ROWS, unit: "rows", settable: true },
    Cap { name: "text of one field", value: MAX_TEXT_BYTES, unit: "bytes", settable: true },
    Cap { name: "parameters of one statement", value: MAX_PARAMS, unit: "parameters", settable: true },
    Cap { name: "scene", value: MAX_SCENE_BYTES, unit: "bytes", settable: false },
    Cap { name: "CSV file", value: MAX_CSV_BYTES, unit: "bytes", settable: false },
    Cap { name: "email address", value: MAX_EMAIL_CHARS, unit: "characters", settable: false },
    Cap { name: "name of a person or a company", value: MAX_NAME_CHARS, unit: "characters", settable: false },
    Cap { name: "shortest password", value: MIN_PASSWORD_CHARS, unit: "characters", settable: false },
    Cap { name: "longest password", value: MAX_PASSWORD_CHARS, unit: "characters", settable: false },
];

/// The lowest and the highest a setting may put the row cap.
pub const ROWS_RANGE: (usize, usize) = (100, 5_000_000);
/// The lowest and the highest a setting may put the text cap, in bytes.
pub const TEXT_RANGE: (usize, usize) = (256, 16 << 20);
/// The lowest and the highest a setting may put the parameter cap.
pub const PARAMS_RANGE: (usize, usize) = (8, 999);

/// The sentence for a text that is too long.
#[must_use]
pub fn text_too_long(len: usize, cap: usize) -> String {
    format!("the text is {len} bytes long and the most is {cap} bytes; shorten it")
}

/// The sentence for a list that is too long.
#[must_use]
pub fn array_too_long(len: usize, cap: usize) -> String {
    format!("the list is {len} bytes long and the most is {cap} bytes; send it in parts")
}

/// The sentence for too many arguments.
#[must_use]
pub fn too_many_params(count: usize, cap: usize) -> String {
    format!("{count} arguments were given and the most is {cap}")
}

/// The sentence for a page size above the row cap.
#[must_use]
pub fn page_too_large(asked: usize, cap: usize) -> String {
    format!("{asked} rows were asked for and the most is {cap}; ask for a smaller page")
}

fn clamp_one(name: &str, value: usize, range: (usize, usize), notes: &mut Vec<String>) -> usize {
    if value < range.0 {
        notes.push(format!("the limit for {name} was {value} and is raised to {}, the lowest that works", range.0));
        range.0
    } else if value > range.1 {
        notes.push(format!("the limit for {name} was {value} and is lowered to {}, the highest that is safe", range.1));
        range.1
    } else {
        value
    }
}

/// The limits a setting asked for, kept inside the ranges above, and one sentence for every value
/// that was changed. A limit is never refused: it is capped and said so.
#[must_use]
pub fn clamp_limits(asked: Limits) -> (Limits, Vec<String>) {
    let mut notes = Vec::new();
    let limits = Limits {
        max_rows: clamp_one("rows per query", asked.max_rows, ROWS_RANGE, &mut notes),
        max_text_bytes: clamp_one("the text of one field", asked.max_text_bytes, TEXT_RANGE, &mut notes),
        max_params: clamp_one("parameters of one statement", asked.max_params, PARAMS_RANGE, &mut notes),
    };
    (limits, notes)
}

#[cfg(test)]
#[path = "limits_test.rs"]
mod limits_test;
