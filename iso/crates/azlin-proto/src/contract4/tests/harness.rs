//! The reader of the plan, for the doc-table tests of contract 4 (build unit S5, planning/architecture.md 11
//! "Keeping the build on this plan" rule 1: the tests parse the plan's own tables, so a table edit or a code
//! drift fails a test, as `local/sync-chaos/test_synchaos.py` reads 6.10's rules).
//!
//! The plan is two files: planning/architecture.md holds the text (bullets and sentences) under the numbered
//! headings, and planning/tables.md holds every table under a `### <section> table: <what it lists>` heading.
//! [`plan`] reads the text and [`plan_tables`] the tables; [`section`] cuts a section of the text and
//! [`section_tables`] gathers every table block of a section.
//!
//! `AZ_PLAN` names a copy of tables.md with a table row edited, and `AZ_PLAN_TEXT` a copy of architecture.md
//! with a sentence edited: the hand mutants of these tests read them, and the plan itself is never touched.

use std::path::PathBuf;

fn read(var: &str, committed: &str) -> String {
    let path = match std::env::var(var) {
        Ok(p) if !p.is_empty() => PathBuf::from(p),
        _ => crate::pins::gate::repo().join(committed),
    };
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// planning/architecture.md, the text, as committed (or the copy `AZ_PLAN_TEXT` names).
pub fn plan() -> String {
    read("AZ_PLAN_TEXT", "planning/architecture.md")
}

/// planning/tables.md, the tables, as committed (or the copy `AZ_PLAN` names).
pub fn plan_tables() -> String {
    read("AZ_PLAN", "planning/tables.md")
}

/// Every table block of section `number` (`"2.5"`) in tables.md, in order: each block runs from its
/// `### 2.5 table: ...` heading to the next heading (a line inside a code fence is no heading).
pub fn section_tables(tables_md: &str, number: &str) -> String {
    let prefix = format!("### {number} table:");
    let mut out = String::new();
    let mut inside = false;
    let mut fence = false;
    for line in tables_md.lines() {
        if line.starts_with("```") {
            fence = !fence;
        }
        if !fence && line.starts_with('#') {
            inside = line.starts_with(&prefix);
        }
        if inside {
            out.push_str(line);
            out.push('\n');
        }
    }
    assert!(!out.is_empty(), "tables.md has no heading {prefix:?}");
    out
}

/// `text` with its footnote markers (`[^key]`) taken out and every run of white space made one space, so a
/// sentence of the plan is found whatever its line breaks.
pub fn squash(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("[^") {
        out.push_str(&rest[..at]);
        match rest[at..].find(']') {
            Some(end) => rest = &rest[at + end + 1..],
            None => {
                rest = &rest[at..];
                break;
            }
        }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The text of the section whose heading line starts with `heading` (`### 2.5 `), up to the next heading
/// of the same or a higher level (a line inside a code fence is no heading).
pub fn section<'a>(plan: &'a str, heading: &str) -> &'a str {
    let level = heading.chars().take_while(|c| *c == '#').count();
    let mut at = 0usize;
    let mut start = None;
    for line in plan.lines() {
        if line.starts_with(heading) {
            start = Some(at);
            break;
        }
        at += line.len() + 1;
    }
    let start = start.unwrap_or_else(|| panic!("the plan has no heading {heading:?}"));
    let mut fence = false;
    let mut pos = start;
    for (n, line) in plan[start..].lines().enumerate() {
        if line.starts_with("```") {
            fence = !fence;
        }
        if n > 0 && !fence {
            let hashes = line.chars().take_while(|c| *c == '#').count();
            if hashes > 0 && hashes <= level && line[hashes..].starts_with(' ') {
                return &plan[start..pos];
            }
        }
        pos += line.len() + 1;
    }
    &plan[start..]
}

/// A markdown table: the header cells and the rows' cells, trimmed.
#[derive(Debug, Clone)]
pub struct Table {
    pub header: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

fn cells(line: &str) -> Vec<String> {
    line.trim()
        .trim_start_matches('|')
        .trim_end_matches('|')
        .split('|')
        .map(|c| c.trim().to_string())
        .collect()
}

/// Every table of `text`, in order. A row with another number of cells than the header is a defect of
/// the plan's table and fails the test that reads it.
pub fn tables(text: &str) -> Vec<Table> {
    let mut out = Vec::new();
    let mut lines = text.lines().peekable();
    let mut fence = false;
    while let Some(line) = lines.next() {
        if line.starts_with("```") {
            fence = !fence;
        }
        if fence || !line.trim_start().starts_with('|') {
            continue;
        }
        let header = cells(line);
        let separator = lines.next().unwrap_or("");
        assert!(
            separator.contains("---"),
            "a table header without a separator: {line:?}"
        );
        let mut rows = Vec::new();
        while let Some(next) = lines.peek() {
            if !next.trim_start().starts_with('|') {
                break;
            }
            let row = cells(next);
            assert_eq!(
                row.len(),
                header.len(),
                "a row with another number of cells than its header {header:?}: {next:?}"
            );
            rows.push(row);
            lines.next();
        }
        out.push(Table { header, rows });
    }
    out
}

/// The table of `text` whose header's first cell is `first`.
pub fn table_with(text: &str, first: &str) -> Table {
    tables(text)
        .into_iter()
        .find(|t| t.header.first().map(String::as_str) == Some(first))
        .unwrap_or_else(|| panic!("no table whose header starts with {first:?}"))
}

/// The `...` spans of a cell, in order.
pub fn ticks(cell: &str) -> Vec<String> {
    cell.split('`')
        .enumerate()
        .filter(|(i, _)| i % 2 == 1)
        .map(|(_, s)| s.to_string())
        .collect()
}

/// A cell without its backticks.
pub fn plain(cell: &str) -> String {
    cell.replace('`', "")
}

/// Whether `AZ_BLESS=1`: write the generated files instead of comparing them.
pub fn blessing() -> bool {
    std::env::var("AZ_BLESS").is_ok_and(|v| v == "1")
}

#[cfg(test)]
mod reader_tests {
    use super::*;

    const SAMPLE: &str = "# T\n\n### 1.1 One\n\n| A | B |\n|---|---|\n| `x`, `y` | 1 |\n| z | 2 |\n\n```\n| not | a table |\n```\n\n### 1.2 Two\n\n| C |\n|---|\n| 3 |\n";

    const TABLES: &str = "# Tables\n\n### 1.1 table: first\n\n| A |\n|---|\n| 1 |\n\n### 1.1 table: second\n\n| B |\n|---|\n| 2 |\n\n### 1.10 table: not 1.1\n\n| C |\n|---|\n| 3 |\n\n### 1.2 table: next\n\n| D |\n|---|\n| 4 |\n";

    #[test]
    fn a_sections_tables_are_every_block_of_that_section_and_no_other() {
        let s = section_tables(TABLES, "1.1");
        let all = tables(&s);
        let firsts: Vec<&str> = all.iter().map(|t| t.header[0].as_str()).collect();
        assert_eq!(firsts, ["A", "B"]);
    }

    #[test]
    #[should_panic(expected = "no heading")]
    fn a_section_without_tables_is_a_defect_of_the_plan() {
        section_tables(TABLES, "9.9");
    }

    #[test]
    fn a_squashed_sentence_has_no_footnote_markers_or_line_breaks() {
        assert_eq!(
            squash("Key 0 (`crit`)[^crit] lists\n  the keys."),
            "Key 0 (`crit`) lists the keys."
        );
    }

    #[test]
    fn a_section_runs_to_the_next_heading_of_its_level() {
        let one = section(SAMPLE, "### 1.1 ");
        assert!(one.starts_with("### 1.1 One") && !one.contains("1.2 Two"));
        assert!(section(SAMPLE, "### 1.2 ").ends_with("| 3 |\n"));
    }

    #[test]
    fn a_table_is_read_by_its_first_header_cell_and_a_fenced_one_is_not_a_table() {
        let all = tables(SAMPLE);
        assert_eq!(all.len(), 2, "{all:?}");
        let a = table_with(SAMPLE, "A");
        assert_eq!(a.header, ["A", "B"]);
        assert_eq!(a.rows[0], ["`x`, `y`", "1"]);
        assert_eq!(ticks(&a.rows[0][0]), ["x", "y"]);
        assert_eq!(plain(&a.rows[0][0]), "x, y");
    }

    #[test]
    #[should_panic(expected = "another number of cells")]
    fn a_row_with_a_cell_too_few_is_a_defect_of_the_plan() {
        tables("| A | B |\n|---|---|\n| only |\n");
    }
}
