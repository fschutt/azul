//! The sheets of a workbook and where their XML lives: the first look at a package, before any engine reads it.
//!
//! [`book_info`] reads `xl/workbook.xml` and its relationships and nothing else. [`part_text`] reads one part up to a cap, so a hostile
//! part cannot make the first look expensive.

use std::io::{Read, Seek};

use zip::ZipArchive;

use crate::{
    package::Refusal,
    xml_lite::{attr, attr_on, attr_text, attr_u32, next_tag},
};

/// The most bytes of `xl/workbook.xml` and of its relationships the first look reads.
pub const BOOK_PART_BYTES: u64 = 4 << 20;

/// One sheet of the workbook.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetRef {
    pub name: String,
    /// The part with the sheet's XML (`xl/worksheets/sheet1.xml`); empty when the workbook points to none.
    pub part: String,
    /// `state="hidden"` or `state="veryHidden"`.
    pub hidden: bool,
}

/// What the workbook says about itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BookInfo {
    pub sheets: Vec<SheetRef>,
    /// The tab the workbook was saved on, clamped to a sheet that exists.
    pub active: usize,
    /// Dates count from 1904 (a workbook made on an old Mac).
    pub date1904: bool,
}

impl BookInfo {
    /// The sheet to show first: the saved one, else the first that is not hidden.
    #[must_use]
    pub fn first_shown(&self) -> usize {
        if self.sheets.get(self.active).is_some_and(|s| !s.hidden) {
            return self.active;
        }
        self.sheets.iter().position(|s| !s.hidden).unwrap_or(0)
    }
}

/// The text of the part `name`, read up to `cap` bytes (the part is cut there; a cut in a multi-byte character is repaired lossily).
/// `None` when the package has no such part.
#[must_use]
pub fn part_text<R: Read + Seek>(zip: &mut ZipArchive<R>, name: &str, cap: u64) -> Option<String> {
    let part = zip.by_name(name).ok()?;
    let mut bytes = Vec::new();
    part.take(cap).read_to_end(&mut bytes).ok()?;
    // a part that is valid UTF-8 (nearly all of them) becomes the text without a second copy
    Some(String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
}

/// The part a relationship target names, from the folder of the part that holds the relationships (`xl/`).
fn resolve(base: &str, target: &str) -> String {
    if let Some(absolute) = target.strip_prefix('/') {
        return absolute.to_string();
    }
    let mut parts: Vec<&str> = base.split('/').filter(|p| !p.is_empty()).collect();
    for step in target.split('/') {
        match step {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

/// Reads the workbook's sheets, in the order of its tabs.
///
/// # Errors
/// [`Refusal::Unreadable`] when `xl/workbook.xml` is not there.
pub fn book_info<R: Read + Seek>(zip: &mut ZipArchive<R>) -> Result<BookInfo, Refusal> {
    let workbook = part_text(zip, "xl/workbook.xml", BOOK_PART_BYTES).ok_or_else(|| Refusal::Unreadable(String::from("xl/workbook.xml")))?;
    let rels = part_text(zip, "xl/_rels/workbook.xml.rels", BOOK_PART_BYTES).unwrap_or_default();
    // relationship id -> target
    let mut targets: Vec<(String, String)> = Vec::new();
    let mut at = 0;
    while let Some(tag) = next_tag(&rels, at) {
        at = tag.end;
        if tag.name == "Relationship" && !tag.closing {
            if let (Some(id), Some(target)) = (attr_text(tag.text, "Id"), attr_text(tag.text, "Target")) {
                targets.push((id, target));
            }
        }
    }
    let mut info = BookInfo { sheets: Vec::new(), active: 0, date1904: false };
    let mut at = 0;
    while let Some(tag) = next_tag(&workbook, at) {
        at = tag.end;
        if tag.closing {
            continue;
        }
        match tag.name {
            "sheet" => {
                let name = attr_text(tag.text, "name").unwrap_or_default();
                let part = attr(tag.text, "r:id")
                    .and_then(|id| targets.iter().find(|(i, _)| i == id))
                    .map(|(_, target)| resolve("xl", target))
                    .unwrap_or_default();
                let hidden = attr(tag.text, "state").is_some_and(|s| s.eq_ignore_ascii_case("hidden") || s.eq_ignore_ascii_case("veryHidden"));
                info.sheets.push(SheetRef { name, part, hidden });
            }
            "workbookPr" => info.date1904 = attr_on(tag.text, "date1904"),
            "workbookView" => info.active = attr_u32(tag.text, "activeTab").map_or(0, |n| n as usize),
            _ => {}
        }
    }
    if info.active >= info.sheets.len() {
        info.active = 0;
    }
    Ok(info)
}

#[cfg(test)]
#[path = "xlsx_book_test.rs"]
mod xlsx_book_test;
