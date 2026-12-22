//! Helpers of the checks: the plan reader (COMMON-W1R R7) and small builders.

use std::env::VarError;
use std::fs;
use std::path::PathBuf;

/// The text of `planning/architecture.md`: the file `AZLIN_PLAN_MD` names, else the copy beside
/// this repository's `iso/`. When it is absent the check prints `SKIPPED: plan not present` and
/// passes, unless `AZLIN_PLAN_MD` is set: then an absent plan is a failure (R7).
pub fn plan() -> Option<String> {
    let (path, named) = match std::env::var("AZLIN_PLAN_MD") {
        Ok(path) => (PathBuf::from(path), true),
        Err(VarError::NotPresent) => (
            PathBuf::from(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../../planning/architecture.md"
            )),
            false,
        ),
        Err(error) => panic!("AZLIN_PLAN_MD is not readable: {error}"),
    };
    match fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(error) => {
            assert!(!named, "AZLIN_PLAN_MD names {}: {error}", path.display());
            println!("SKIPPED: plan not present ({})", path.display());
            None
        }
    }
}

/// The text of `planning/tables.md`: every table of the plan. The clean edition of 2026-11-21 moved the
/// tables out of `architecture.md`, which keeps the text. The file `AZLIN_TABLES_MD` names, else the copy
/// beside this repository's `iso/`. When it is absent the check prints `SKIPPED: tables not present` and
/// passes, unless `AZLIN_TABLES_MD` is set: then an absent file is a failure.
pub fn tables() -> Option<String> {
    let (path, named) = match std::env::var("AZLIN_TABLES_MD") {
        Ok(path) => (PathBuf::from(path), true),
        Err(VarError::NotPresent) => (
            PathBuf::from(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../../planning/tables.md"
            )),
            false,
        ),
        Err(error) => panic!("AZLIN_TABLES_MD is not readable: {error}"),
    };
    match fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(error) => {
            assert!(!named, "AZLIN_TABLES_MD names {}: {error}", path.display());
            println!("SKIPPED: tables not present ({})", path.display());
            None
        }
    }
}

/// The lines of the table block of `tables.md` whose heading starts with `heading` (`### 2.5 table: the
/// status codes`), up to the next heading of any level (a line inside a code fence is no heading).
pub fn table_block(tables: &str, heading: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut inside = false;
    let mut fence = false;
    for line in tables.lines() {
        if line.starts_with("```") {
            fence = !fence;
        }
        if !fence && line.starts_with('#') {
            if inside {
                break;
            }
            inside = line.starts_with(heading);
        }
        if inside {
            out.push(line.to_string());
        }
    }
    assert!(!out.is_empty(), "no table block {heading:?} in tables.md");
    out
}

/// The lines of the section whose heading starts with `heading` (`### 5.3 `), up to the next
/// heading of the same or a higher level.
pub fn section(plan: &str, heading: &str) -> Vec<String> {
    let mut lines = plan.lines();
    let level = heading.chars().take_while(|c| *c == '#').count();
    let mut out = Vec::new();
    for line in lines.by_ref() {
        if line.starts_with(heading) {
            out.push(line.to_string());
            break;
        }
    }
    for line in lines {
        let depth = line.chars().take_while(|c| *c == '#').count();
        if depth > 0 && depth <= level && line.starts_with('#') && line[depth..].starts_with(' ') {
            break;
        }
        out.push(line.to_string());
    }
    assert!(!out.is_empty(), "no section {heading:?} in the plan");
    out
}

/// The backticked words (`[a-z][a-z0-9_]*`) of a text, in order.
pub fn backticked_words(text: &str) -> Vec<String> {
    text.split('`')
        .enumerate()
        .filter(|(i, _)| i % 2 == 1)
        .map(|(_, word)| word.trim())
        .filter(|word| {
            let mut chars = word.chars();
            chars.next().is_some_and(|c| c.is_ascii_lowercase())
                && word
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        })
        .map(str::to_string)
        .collect()
}

/// `text` without its parenthesised parts (`kind (`person`, `app`)` becomes `kind `).
pub fn without_parentheses(text: &str) -> String {
    let mut depth = 0usize;
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

/// The cells of a markdown table row `| a | b |`.
pub fn cells(line: &str) -> Vec<String> {
    line.trim()
        .trim_matches('|')
        .split('|')
        .map(|cell| cell.trim().to_string())
        .collect()
}

/// The rows of the markdown table under `section`'s first line that contains `header` (the data
/// rows only: the header and the separator row are dropped).
pub fn table_rows(section: &[String], header: &str) -> Vec<Vec<String>> {
    let start = section
        .iter()
        .position(|line| line.starts_with('|') && line.contains(header))
        .unwrap_or_else(|| panic!("no table with header {header:?}"));
    section
        .iter()
        .skip(start + 2)
        .take_while(|line| line.starts_with('|'))
        .map(|line| cells(line))
        .collect()
}
