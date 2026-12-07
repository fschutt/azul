//! What an Excel file needs before IronCalc reads it.
//!
//! IronCalc's importer takes the first element of each style collection of `xl/styles.xml` without asking whether there is one. The
//! standard makes several of them optional (`cellStyleXfs`, `cellStyles`, `dxfs`, `fonts`, `fills`, `borders`, `cellXfs`), and files from other
//! writers leave them out. On real files that was one in a hundred: the importer panics, and a shipped app aborts on a panic. [`repair`] adds the
//! missing collections, each with the one default entry Excel itself writes, and touches nothing else in the file. A file that is whole
//! comes back as `None` and is read as it is.

use std::io::{Cursor, Write};

use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

use crate::package::{read_part, Refusal};

/// The collections of a style sheet in the order the schema asks for, each with the entry that stands in for a missing one.
static COLLECTIONS: [(&str, &str); 8] = [
    ("fonts", "<fonts count=\"1\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts>"),
    ("fills", "<fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills>"),
    ("borders", "<borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders>"),
    ("cellStyleXfs", "<cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>"),
    ("cellXfs", "<cellXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/></cellXfs>"),
    ("cellStyles", "<cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles>"),
    ("dxfs", "<dxfs count=\"0\"/>"),
    ("tableStyles", "<tableStyles count=\"0\"/>"),
];

/// The most bytes of a style sheet the repair reads.
const STYLES_BYTES: u64 = 16 << 20;

/// The position of the element `name` in `xml` (its `<` ), when the file has it.
fn find_element(xml: &str, name: &str) -> Option<usize> {
    let open = format!("<{name}");
    let mut from = 0;
    while let Some(at) = xml[from..].find(&open) {
        let start = from + at;
        match xml[start + open.len()..].chars().next() {
            Some(' ' | '>' | '/' | '\n' | '\r' | '\t') => return Some(start),
            _ => from = start + open.len(),
        }
    }
    None
}

/// The style sheet with its root opened, when the file writes the root as one empty tag (`<styleSheet .../>`).
fn opened_root(xml: &str) -> Option<String> {
    let start = find_element(xml, "styleSheet")?;
    let tag_end = start + xml[start..].find('>')?;
    let tag = xml[..tag_end].strip_suffix('/')?;
    Some(format!("{tag}></styleSheet>{}", &xml[tag_end + 1..]))
}

/// The style sheet with the collections it lacks added, `None` when it has them all (or is no style sheet this repair understands).
fn repaired_styles(xml: &str) -> Option<String> {
    let opened;
    let xml = if xml.contains("</styleSheet>") {
        xml
    } else {
        opened = opened_root(xml)?;
        &opened
    };
    let end = xml.rfind("</styleSheet>")?;
    // the elements the schema puts after a collection decide where a missing one goes
    let order: Vec<&str> = ["numFmts"].into_iter().chain(COLLECTIONS.iter().map(|(n, _)| *n)).chain(["colors", "extLst"]).collect();
    let mut out = xml.to_string();
    let mut changed = false;
    for (name, standin) in &COLLECTIONS {
        if find_element(&out, name).is_some() {
            continue;
        }
        let rank = order.iter().position(|n| n == name).unwrap_or(order.len());
        let at = order.get(rank + 1..).unwrap_or(&[]).iter().find_map(|later| find_element(&out, later)).unwrap_or_else(|| out.rfind("</styleSheet>").unwrap_or(end));
        out.insert_str(at, standin);
        changed = true;
    }
    changed.then_some(out)
}

/// The value of the attribute `name` in the start tag `tag` (`<sheet name="A" r:id="rId1"/>`).
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let key = format!(" {name}=\"");
    let from = tag.find(&key)? + key.len();
    let to = tag[from..].find('"')?;
    Some(&tag[from..from + to])
}

/// Whether every sheet of the workbook names a part the file has. IronCalc's importer indexes the relationships by the sheet's `r:id`
/// and panics on one that is not there.
///
/// # Errors
/// [`Refusal::SheetMissing`] for a sheet whose relationship is not in `xl/_rels/workbook.xml.rels`.
pub fn check_sheets(bytes: &[u8]) -> Result<(), Refusal> {
    let Some(workbook) = read_part(bytes, "xl/workbook.xml", STYLES_BYTES) else {
        // a package without a workbook part is refused by the importer's own error
        return Ok(());
    };
    let workbook = String::from_utf8_lossy(&workbook);
    let rels = read_part(bytes, "xl/_rels/workbook.xml.rels", STYLES_BYTES).map(|r| String::from_utf8_lossy(&r).into_owned()).unwrap_or_default();
    let mut rest: &str = &workbook;
    while let Some(at) = rest.find("<sheet ") {
        let tag_end = rest[at..].find('>').map_or(rest.len(), |e| at + e);
        let tag = &rest[at..tag_end];
        if let Some(id) = attribute(tag, "r:id") {
            if !rels.contains(&format!("Id=\"{id}\"")) {
                return Err(Refusal::SheetMissing);
            }
        }
        rest = &rest[tag_end..];
    }
    Ok(())
}

/// The workbook at `bytes` with its style sheet repaired; `None` when nothing needs it, the file is no zip, or the style sheet is missing
/// (the importer answers those with an error of its own, no panic).
#[must_use]
pub fn repair(bytes: &[u8]) -> Option<Vec<u8>> {
    let styles = String::from_utf8(read_part(bytes, "xl/styles.xml", STYLES_BYTES)?).ok()?;
    let fixed = repaired_styles(&styles)?;
    let mut zip = ZipArchive::new(Cursor::new(bytes)).ok()?;
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..zip.len() {
        let file = zip.by_index_raw(i).ok()?;
        if file.name().is_ok_and(|n| n == "xl/styles.xml") {
            drop(file);
            out.start_file("xl/styles.xml", SimpleFileOptions::default().compression_method(CompressionMethod::Deflated)).ok()?;
            out.write_all(fixed.as_bytes()).ok()?;
        } else {
            out.raw_copy_file(file).ok()?;
        }
    }
    Some(out.finish().ok()?.into_inner())
}

#[cfg(test)]
#[path = "xlsx_test.rs"]
mod xlsx_test;
