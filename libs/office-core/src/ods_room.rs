//! What an OpenDocument spreadsheet (`.ods`) makes its reader take of the memory, counted before the reader starts.
//!
//! A row and a cell say how often they are repeated, so a line of a few hundred bytes stands for a million rows of 16,384 cells, each with
//! a copy of its text. The reader (calamine) writes them all out, up to a hundred million places for each sheet: three gigabytes, and a file
//! has as many sheets as it likes. Here the tags are walked first and the places counted, without making one. All sheets together have to
//! fit into one [`Room`].

use crate::{
    package::Refusal,
    sheet_room::{Extent, Room, FORMULA_BYTES, VALUE_BYTES},
    xml_lite::{attr, next_tag, Tag},
};

/// The rows and the columns after which the reader takes no more of a sheet.
const MAX_ROWS: u64 = 1_048_576;
const MAX_COLUMNS: u64 = 16_384;

static CELLS: [&str; 2] = ["table:table-cell", "table:covered-table-cell"];

/// What is in a cell, as far as its places and its bytes go.
struct Content {
    value: Holds,
    formula: Holds,
    text: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Holds {
    Something,
    Nothing,
}

/// The row that is being read.
#[derive(Default)]
struct Row {
    /// How often it is repeated.
    times: u64,
    /// The places it has so far.
    columns: u64,
    /// The empty cells behind them, which count only when a cell with something in it follows.
    empty: u64,
    values: Option<(u64, u64)>,
    formulas: Option<(u64, u64)>,
    text: u64,
}

impl Row {
    fn add(&mut self, times: u64, content: &Content) {
        if content.value == Holds::Nothing && content.formula == Holds::Nothing {
            self.empty = self.empty.saturating_add(times);
            return;
        }
        let from = self.columns.saturating_add(self.empty).min(MAX_COLUMNS);
        let to = from.saturating_add(times).min(MAX_COLUMNS);
        self.empty = 0;
        self.columns = to;
        if to == from {
            return;
        }
        for (holds, span) in [(content.value, &mut self.values), (content.formula, &mut self.formulas)] {
            if holds == Holds::Something {
                *span = Some((span.map_or(from, |(first, _)| first), to - 1));
            }
        }
        self.text = self.text.saturating_add(content.text.saturating_mul(to - from));
    }
}

/// The sheet that is being read.
#[derive(Default)]
struct Sheet {
    rows: u64,
    values: Extent,
    formulas: Extent,
    /// The places of its rows, each row written out once: the reader has them all before it repeats the rows.
    places: u64,
    text: u64,
}

impl Sheet {
    fn add(&mut self, row: &Row) {
        let from = self.rows;
        self.rows = from.saturating_add(row.times).min(MAX_ROWS);
        self.places = self.places.saturating_add(row.columns);
        if self.rows == from {
            return;
        }
        for (span, extent) in [(row.values, &mut self.values), (row.formulas, &mut self.formulas)] {
            if let Some((first, last)) = span {
                // both are below the two limits above
                extent.add(from as u32, first as u32);
                extent.add((self.rows - 1) as u32, last as u32);
            }
        }
        self.text = self.text.saturating_add(row.text.saturating_mul(self.rows - from));
    }

    fn take(&self, room: &mut Room) -> Result<(), Refusal> {
        room.has(self.places.saturating_mul(VALUE_BYTES + FORMULA_BYTES))?;
        room.take_sheet(&self.values, &self.formulas, self.text)
    }
}

fn times(tag: &Tag<'_>, name: &str) -> u64 {
    // a number the reader cannot read ends its work, so it need not be known here
    attr(tag.text, name).and_then(|n| n.parse().ok()).unwrap_or(1)
}

/// The cell that begins with `tag`, and where the walk goes on behind it.
fn content_of(xml: &str, tag: &Tag<'_>) -> (Content, usize) {
    static VALUES: [&str; 5] = ["office:value", "office:string-value", "office:date-value", "office:time-value", "office:boolean-value"];
    let formula = attr(tag.text, "table:formula").unwrap_or_default();
    let value = VALUES.iter().find_map(|name| attr(tag.text, name));
    let words = attr(tag.text, "office:value-type") == Some("string") || attr(tag.text, "calcext:value-type") == Some("error");
    let mut text = (formula.len() + value.map_or(0, str::len)) as u64;
    // to the end of the cell; a cell that has a table inside has cells inside
    let mut at = tag.end;
    let mut depth = u32::from(!tag.empty);
    while depth > 0 {
        let Some(inner) = next_tag(xml, at) else { break };
        text = text.saturating_add((inner.start - at) as u64);
        at = inner.end;
        if inner.name == tag.name && !inner.empty {
            depth = if inner.closing { depth - 1 } else { depth + 1 };
        } else if inner.name == "text:s" {
            // so many spaces
            text = text.saturating_add(times(&inner, "text:c"));
        } else {
            // a line break, a tab, the next paragraph
            text = text.saturating_add(1);
        }
    }
    let holds = |something: bool| if something { Holds::Something } else { Holds::Nothing };
    (Content { value: holds(value.is_some() || words), formula: holds(!formula.is_empty()), text }, at)
}

/// Refuses a spreadsheet whose sheets do not fit into `room`. `xml` is its `content.xml`, with every element closed.
///
/// # Errors
/// [`Refusal::SheetTooBig`] or [`Refusal::TotalTooLarge`].
pub(crate) fn check(xml: &str, room: &mut Room) -> Result<(), Refusal> {
    let mut sheet = Sheet::default();
    let mut row = Row::default();
    let mut at = 0;
    while let Some(tag) = next_tag(xml, at) {
        at = tag.end;
        match (tag.name, tag.closing) {
            ("table:table", false) => sheet = Sheet::default(),
            ("table:table", true) => std::mem::take(&mut sheet).take(room)?,
            ("table:table-row", false) => {
                row = Row { times: times(&tag, "table:number-rows-repeated"), ..Row::default() };
                if tag.empty {
                    sheet.add(&row);
                }
            }
            ("table:table-row", true) => sheet.add(&std::mem::take(&mut row)),
            (name, false) if CELLS.contains(&name) => {
                let (content, behind) = content_of(xml, &tag);
                row.add(times(&tag, "table:number-columns-repeated"), &content);
                at = behind;
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "ods_room_test.rs"]
mod ods_room_test;
