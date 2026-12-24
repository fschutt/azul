//! JSON that a person reads: a file to open, or the answer of a command with `--json`.
//!
//! One form for all programs: two spaces for each level, one entry a line, a line break at the end, and the keys in the order of the object (by the
//! alphabet, unless the program keeps the order in which it wrote them). A stream with one object a line, a message between two programs and a file whose bytes are
//! signed or counted stay as they are written.

use serde_json::Value;

/// `value` as text for a person.
#[must_use]
pub fn pretty(value: &Value) -> String {
    format!("{value:#}\n")
}

#[cfg(test)]
#[path = "json_test.rs"]
mod tests;
