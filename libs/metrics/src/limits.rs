//! The caps of the metrics: how many series, how long a label, how many points an answer holds.
//! An input over a cap is refused or cut with a diagnostic ([`crate::Refusal`]), never a panic.
//! The defaults are one table, here. The app reads its settings into a [`Limits`] of its own.

/// The caps. Every field says what it caps and its default.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Series in one store: 2000. When they are used up, a server that has fewer than another one still gets new ones.
    pub series: usize,
    /// The name of a metric, in bytes: 64.
    pub name_bytes: usize,
    /// The name of a label, in bytes: 32.
    pub label_key_bytes: usize,
    /// The value of a label, in bytes: 64.
    pub label_bytes: usize,
    /// Labels of one series: 8.
    pub labels: usize,
    /// Points one line of an answer holds: 2000.
    pub points_per_query: usize,
    /// Lines one answer holds: 200.
    pub query_series: usize,
    /// The ring file, in bytes: 64 MiB. A bigger file is put aside, not read.
    pub file_bytes: usize,
    /// Lines of one dump: 200000.
    pub dump_lines: usize,
    /// One line of a dump, in bytes: 4096. A longer line is skipped.
    pub dump_line_bytes: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            series: 2000,
            name_bytes: 64,
            label_key_bytes: 32,
            label_bytes: 64,
            labels: 8,
            points_per_query: 2000,
            query_series: 200,
            file_bytes: 64 * 1024 * 1024,
            dump_lines: 200_000,
            dump_line_bytes: 4096,
        }
    }
}
