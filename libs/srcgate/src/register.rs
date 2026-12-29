//! A register: the files that still break a rule, one line for each, with the number of places. The number only falls.
//!
//! A new rule often starts with hundreds of places that break it. A register lets the rule count from the first day: what
//! stands in it may stay for now, one more place is an error, and one less has to be written down. A text file, so that a
//! landing shows each change of a number as one line:
//!
//! ```text
//! # a comment
//! 3 libs/forge/src/main.rs
//! 1 libs/mesh/src/home.rs | the one place that asks for the home folder
//! ```
//!
//! What stands behind `|` is the reason of a place that stays.

use std::collections::BTreeMap;

use crate::gate::{workspace, Hit};

/// One line of a register.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub file: String,
    pub count: usize,
    /// Why the file keeps its places. `None`: they are still to go.
    pub stays: Option<String>,
}

/// The rows of a register, in the order of the alphabet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Register(Vec<Row>);

/// So many lines of a file does a red test print. The number of all places stands in front of them.
const LINES_SHOWN: usize = 20;

/// How the code differs from its register, a sentence for each file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Judgement {
    /// Files with more places than their line allows, with the places.
    pub more: Vec<String>,
    /// Files with fewer places than their line says: the lower number is to be written down.
    pub fewer: Vec<String>,
}

impl Register {
    /// Reads the text of a register.
    ///
    /// # Errors
    ///
    /// The first line that is no row (`0 a.rs`, `a.rs`, `1 a.rs |`), or two files that do not stand in the order of the
    /// alphabet.
    pub fn parse(text: &str) -> Result<Self, String> {
        let rows = text.lines().filter_map(|line| row(line).transpose()).collect::<Result<Vec<_>, String>>()?;
        match rows.windows(2).find(|two| two[0].file >= two[1].file) {
            Some(two) => Err(format!(
                "the files stand in the order of the alphabet, each once: {} and {}",
                two[0].file, two[1].file
            )),
            None => Ok(Self(rows)),
        }
    }

    #[must_use]
    pub fn rows(&self) -> &[Row] {
        &self.0
    }

    fn allowed(&self, file: &str) -> usize {
        self.0.iter().find(|row| row.file == file).map_or(0, |row| row.count)
    }

    /// Compares the register with the places a gate found.
    #[must_use]
    pub fn judge(&self, hits: &[Hit]) -> Judgement {
        let files = by_file(hits);
        let more = files.iter().filter(|(file, hits)| hits.len() > self.allowed(file)).map(|(file, hits)| {
            // a line with a list of names is many places, and is shown once
            let mut lines: Vec<String> = hits.iter().map(|hit| format!("\n    line {}: {}", hit.line, hit.text)).collect();
            lines.dedup();
            let more = lines.len().saturating_sub(LINES_SHOWN);
            lines.truncate(LINES_SHOWN);
            if more > 0 {
                lines.push(format!("\n    and {more} more lines"));
            }
            let places = lines.concat();
            format!("{file}: {} places, and the register allows {}:{places}", hits.len(), self.allowed(file))
        });
        let count = |row: &Row| files.get(row.file.as_str()).map_or(0, Vec::len);
        let fewer = self.0.iter().filter(|row| count(row) < row.count).map(|row| {
            format!("{}: the register says {}, and {} are left", row.file, row.count, count(row))
        });
        Judgement { more: more.collect(), fewer: fewer.collect() }
    }
}

/// The text of a register with the lower numbers written in, and without the files that have no place any more. Comments
/// stay where they are. A number never rises here: a person writes that by hand, with a reason.
///
/// # Errors
///
/// As [`Register::parse`].
pub fn lowered(text: &str, hits: &[Hit]) -> Result<String, String> {
    Register::parse(text)?;
    let files = by_file(hits);
    let mut out = String::new();
    for line in text.lines() {
        match row(line)? {
            None => out.push_str(line),
            Some(row) => {
                let count = files.get(row.file.as_str()).map_or(0, Vec::len).min(row.count);
                if count == 0 {
                    continue;
                }
                out.push_str(&format!("{count} {}", row.file));
                if let Some(reason) = row.stays {
                    out.push_str(&format!(" | {reason}"));
                }
            }
        }
        out.push('\n');
    }
    Ok(out)
}

/// A register beside a gate, and how the gate finds the places.
pub struct Kept {
    /// From the root of the workspace: `libs/srcgate/tests/env_reads.txt`.
    pub file: &'static str,
    pub places: fn() -> Vec<Hit>,
    /// What to do in place of one more: a sentence for the person who reads the red test.
    pub instead: &'static str,
}

impl Kept {
    fn text(&self) -> String {
        std::fs::read_to_string(workspace().join(self.file)).unwrap_or_else(|e| panic!("{}: {e}", self.file))
    }

    /// Compares the code with the register.
    ///
    /// # Errors
    ///
    /// Each file with more or fewer places than its line says.
    pub fn check(&self) -> Result<(), String> {
        let register = Register::parse(&self.text())?;
        let judged = register.judge(&(self.places)());
        let left = || register.rows().iter().filter(|row| row.stays.is_none());
        println!("{}: {} places in {} files are left", self.file, left().map(|row| row.count).sum::<usize>(), left().count());
        let mut wrong = Vec::new();
        if !judged.more.is_empty() {
            wrong.push(format!("{}\n{}", judged.more.join("\n"), self.instead));
        }
        if !judged.fewer.is_empty() {
            wrong.push(format!("{}\nThat is good. Write the lower number down: start the ignored test of this gate, `-- --ignored`.", judged.fewer.join("\n")));
        }
        if wrong.is_empty() {
            Ok(())
        } else {
            Err(format!("{}:\n{}", self.file, wrong.join("\n")))
        }
    }

    /// Writes lower numbers into the register and takes out the files that have no place any more.
    ///
    /// # Panics
    ///
    /// When the register cannot be read or written.
    pub fn write_the_lower_numbers(&self) {
        let text = lowered(&self.text(), &(self.places)()).unwrap_or_else(|line| panic!("{}: {line}", self.file));
        std::fs::write(workspace().join(self.file), text).unwrap_or_else(|e| panic!("{}: {e}", self.file));
    }
}

/// The row of one line; `None` for a comment and an empty line.
fn row(line: &str) -> Result<Option<Row>, String> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return Ok(None);
    }
    let (place, stays) = match line.split_once('|') {
        Some((_, reason)) if reason.trim().is_empty() => return Err(format!("no reason behind `|`: {line}")),
        Some((place, reason)) => (place.trim(), Some(reason.trim().to_string())),
        None => (line, None),
    };
    let (count, file) = place.split_once(' ').ok_or_else(|| format!("no count and file: {line}"))?;
    let count = count.parse().ok().filter(|count| *count > 0).ok_or_else(|| format!("no count above 0: {line}"))?;
    Ok(Some(Row { file: file.trim().to_string(), count, stays }))
}

fn by_file(hits: &[Hit]) -> BTreeMap<&str, Vec<&Hit>> {
    let mut files: BTreeMap<&str, Vec<&Hit>> = BTreeMap::new();
    for hit in hits {
        files.entry(&hit.rel).or_default().push(hit);
    }
    files
}

#[cfg(test)]
#[path = "register_test.rs"]
mod tests;
