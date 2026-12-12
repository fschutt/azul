//! The fixture of the fake company, packed into the binary: what `--sample` loads and what a test
//! of another crate reads without a path into this crate's folders.
//!
//! The file is written by `scripts/azerp_fixtures.py` (lane L5); this module only holds its text.

/// `fixtures/mustermann.json`: a map `{ "<table>": [ { "<column>": <value>, ... }, ... ] }`, the
/// form [`crate::scene_tables::load_tables`] takes.
pub const MUSTERMANN_JSON: &str = include_str!("../fixtures/mustermann.json");
