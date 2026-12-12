//! What an Excel file needs before IronCalc reads it.
//!
//! IronCalc's importer takes the first element of each style collection of `xl/styles.xml` without asking whether there is one. The
//! standard makes several of them optional (`cellStyleXfs`, `cellStyles`, `dxfs`, `fonts`, `fills`, `borders`, `cellXfs`), and files from other
//! writers leave them out. On real files that was one in a hundred: the importer panics, and a shipped app aborts on a panic. [`repair`] adds the
//! missing collections, each with the one default entry Excel itself writes, and touches nothing else in the file. A file that is whole
//! comes back as `None` and is read as it is.
//!
//! The same step reads a file in the Strict variant of the standard (ISO 29500). It names its namespaces and relationship types under
//! `purl.oclc.org`; the importer looks for the ones of the Transitional variant under `schemas.openxmlformats.org` and finds no sheet.
//! [`repair`] writes the Strict names as the Transitional ones in a copy that only the engine reads. The file the person opened stays as it is.
//!
//! The same copy gets what else the importer insists on and the standard does not:
//!
//! - a style sheet (`xl/styles.xml`) when the file has none,
//! - the choice of a fallback where the style sheet holds `mc:AlternateContent` (Hancom Office writes it),
//! - a `name` for a table that has only a `displayName` (LibreOffice once wrote such files),
//! - the references `r` of rows and cells that have none (the standard makes them optional; a row follows the row before it),
//! - the folder `xl/worksheets/` for a sheet that lies somewhere else (the importer cuts the address of a sheet at that folder name).

use std::collections::HashMap;

use crate::{
    package::{read_part, Package, Refusal},
    patch::{self, Patch},
    xlsx_patch::{attributes, escape, parse_ref, reference, scan, worksheet_parts, Attrs, Kind},
};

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

/// The most bytes of one XML part the Strict rewrite reads: the limit of a workbook of AzSheets.
const STRICT_PART_BYTES: u64 = 256 << 20;

/// The size of the pieces in which a sheet is read to see whether its rows and cells carry references.
const PIECE_BYTES: usize = 64 << 10;

/// No tag of a sheet is longer than this: what is left over when a piece is searched for whole tags is dropped when it grows past it.
const MAX_TAG_BYTES: usize = 1 << 20;

/// What the root relationships of a Strict file name: the officeDocument relationship lives at this address.
const STRICT_MARK: &str = "http://purl.oclc.org/ooxml/";

/// The Strict names of the namespaces and relationship types, and the Transitional name of each. A relationship type is the namespace of
/// its family plus a short word, so the replacement of the namespace is also the replacement of the type.
static STRICT_NAMES: [(&str, &str); 14] = [
    ("http://purl.oclc.org/ooxml/officeDocument/relationships", "http://schemas.openxmlformats.org/officeDocument/2006/relationships"),
    ("http://purl.oclc.org/ooxml/officeDocument/docPropsVTypes", "http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes"),
    ("http://purl.oclc.org/ooxml/officeDocument/sharedTypes", "http://schemas.openxmlformats.org/officeDocument/2006/sharedTypes"),
    ("http://purl.oclc.org/ooxml/officeDocument/math", "http://schemas.openxmlformats.org/officeDocument/2006/math"),
    ("http://purl.oclc.org/ooxml/spreadsheetml/main", "http://schemas.openxmlformats.org/spreadsheetml/2006/main"),
    ("http://purl.oclc.org/ooxml/wordprocessingml/main", "http://schemas.openxmlformats.org/wordprocessingml/2006/main"),
    ("http://purl.oclc.org/ooxml/presentationml/main", "http://schemas.openxmlformats.org/presentationml/2006/main"),
    ("http://purl.oclc.org/ooxml/drawingml/main", "http://schemas.openxmlformats.org/drawingml/2006/main"),
    ("http://purl.oclc.org/ooxml/drawingml/chart", "http://schemas.openxmlformats.org/drawingml/2006/chart"),
    ("http://purl.oclc.org/ooxml/drawingml/spreadsheetDrawing", "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing"),
    ("http://purl.oclc.org/ooxml/drawingml/wordprocessingDrawing", "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"),
    ("http://purl.oclc.org/ooxml/drawingml/picture", "http://schemas.openxmlformats.org/drawingml/2006/picture"),
    ("http://purl.oclc.org/ooxml/drawingml/diagram", "http://schemas.openxmlformats.org/drawingml/2006/diagram"),
    ("http://purl.oclc.org/ooxml/drawingml/lockedCanvas", "http://schemas.openxmlformats.org/drawingml/2006/lockedCanvas"),
];

/// `xml` with every Strict name written as the Transitional one; `None` when it has no Strict name.
fn transitional_text(xml: &str) -> Option<String> {
    if !xml.contains(STRICT_MARK) {
        return None;
    }
    let mut out = xml.to_string();
    for (strict, transitional) in &STRICT_NAMES {
        out = out.replace(strict, transitional);
    }
    Some(out)
}

/// The package with the Strict names of its XML parts written as the Transitional ones, `None` for a file that is not Strict. Every part
/// that has no Strict name in it is copied as it is.
fn to_transitional(bytes: &[u8]) -> Option<Vec<u8>> {
    let root = read_part(bytes, "_rels/.rels", STYLES_BYTES)?;
    if !String::from_utf8_lossy(&root).contains(STRICT_MARK) {
        return None;
    }
    let info = crate::patch::listing(bytes).ok()?;
    let mut patch = crate::patch::Patch::default();
    for entry in &info.entries {
        let lower = entry.name.to_ascii_lowercase();
        if !(lower.ends_with(".xml") || lower.ends_with(".rels")) {
            continue;
        }
        let Some(part) = read_part(bytes, &entry.name, STRICT_PART_BYTES) else { continue };
        if part.len() as u64 >= STRICT_PART_BYTES {
            continue;
        }
        let Ok(text) = String::from_utf8(part) else { continue };
        if let Some(changed) = transitional_text(&text) {
            patch.set(&entry.name, changed.into_bytes(), &info);
        }
    }
    if patch.is_empty() {
        return None;
    }
    crate::patch::apply(bytes, &patch).ok()
}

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
fn with_collections(xml: &str) -> Option<String> {
    completed(xml, &|_| true)
}

/// The collections a new cell format needs: `fonts`, `fills` and `cellXfs` are what the format points into, the others stand with them in
/// every style sheet Excel writes.
static CELL_FORMAT_COLLECTIONS: [&str; 6] = ["fonts", "fills", "borders", "cellStyleXfs", "cellXfs", "cellStyles"];

/// The style sheet with the collections added that a cell format needs, `None` when it has `fonts`, `fills` and `cellXfs` (a sheet that
/// leaves out only `dxfs` or the table styles is not touched: the look patch does not need them) or is no style sheet this reads.
pub(crate) fn with_cell_format_collections(xml: &str) -> Option<String> {
    if ["fonts", "fills", "cellXfs"].iter().all(|name| find_element(xml, name).is_some()) {
        return None;
    }
    completed(xml, &|name| CELL_FORMAT_COLLECTIONS.contains(&name))
}

/// `xml` with each collection that `wanted` accepts and the file lacks added, each with its stand-in entry.
fn completed(xml: &str, wanted: &dyn Fn(&str) -> bool) -> Option<String> {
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
        if !wanted(name) || find_element(&out, name).is_some() {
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
    // the importer cuts the address of a sheet before it looks for the part, and panics when the address is no folder of sheets
    let parts = worksheet_parts(&rels);
    if !parts.is_empty() {
        if let Ok(info) = patch::listing(bytes) {
            if parts.iter().any(|part| !info.has(part)) {
                return Err(Refusal::SheetMissing);
            }
        }
    }
    Ok(())
}

/// The style sheet repaired: the choices of `mc:AlternateContent` made, the names of the cell styles given, the collections it lacks added.
/// `None` when it needs none of that.
fn repaired_styles(xml: &str) -> Option<String> {
    let steps: [fn(&str) -> Option<String>; 3] = [without_alternate_content, named_cell_styles, with_collections];
    let mut current: Option<String> = None;
    for step in steps {
        if let Some(next) = step(current.as_deref().unwrap_or(xml)) {
            current = Some(next);
        }
    }
    current
}

/// `xml` with `inserts` (a position and the text that goes there, in the order of the positions) made.
fn spliced(xml: &str, inserts: &[(usize, String)]) -> String {
    let mut out = String::with_capacity(xml.len() + inserts.len() * 12);
    let mut from = 0;
    for (at, text) in inserts {
        out.push_str(&xml[from..*at]);
        out.push_str(text);
        from = *at;
    }
    out.push_str(&xml[from..]);
    out
}

/// The style sheet with a `name` for each cell style that has none (the schema makes it optional, the importer insists on it): "Normal" for
/// the built-in style 0, "Style N" for the others. `None` when every cell style has a name.
fn named_cell_styles(xml: &str) -> Option<String> {
    let mut inserts: Vec<(usize, String)> = Vec::new();
    let scanned = scan(xml, |t| {
        if t.local() == "cellStyle" && t.kind != Kind::Close {
            let attrs = attributes(t.attrs);
            if !attrs.iter().any(|(k, _)| k == "name") {
                let normal = attrs.iter().any(|(k, v)| k == "builtinId" && v == "0");
                let name = if normal { "Normal".to_string() } else { format!("Style {}", inserts.len() + 1) };
                inserts.push((t.start + 1 + t.name.len(), format!(" name=\"{name}\"")));
            }
        }
    });
    (scanned.is_ok() && !inserts.is_empty()).then(|| spliced(xml, &inserts))
}

/// The start and the end of the inside of a `Fallback`.
type Inside = (usize, usize);

/// `xml` with every `mc:AlternateContent` replaced by what its `Fallback` holds (by nothing when it has none): its choices need an extension
/// of the standard that the importer does not know. `None` when the text has none.
fn without_alternate_content(xml: &str) -> Option<String> {
    // (start, end, the inside of the fallback) of each outermost element
    let mut spans: Vec<(usize, usize, Option<Inside>)> = Vec::new();
    let mut depth = 0usize;
    let mut open_at = 0usize;
    let mut fallback: Option<Inside> = None;
    let mut fallback_from: Option<usize> = None;
    let scanned = scan(xml, |t| match (t.local(), t.kind) {
        ("AlternateContent", Kind::Open) => {
            if depth == 0 {
                open_at = t.start;
                fallback = None;
            }
            depth += 1;
        }
        ("AlternateContent", Kind::Close) => {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                spans.push((open_at, t.end, fallback.take()));
            }
        }
        ("AlternateContent", Kind::SelfClosing) => {
            if depth == 0 {
                spans.push((t.start, t.end, None));
            }
        }
        ("Fallback", Kind::Open) if depth == 1 => fallback_from = Some(t.end),
        ("Fallback", Kind::Close) if depth == 1 => {
            if let Some(from) = fallback_from.take() {
                fallback = Some((from, t.start));
            }
        }
        _ => {}
    });
    if scanned.is_err() || spans.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(xml.len());
    let mut at = 0;
    for (start, end, inside) in spans {
        out.push_str(&xml[at..start]);
        if let Some((from, to)) = inside {
            out.push_str(&xml[from..to]);
        }
        at = end;
    }
    out.push_str(&xml[at..]);
    Some(out)
}

/// A style sheet with the one entry of each collection, for a workbook that has none.
pub(crate) fn default_styles() -> String {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">");
    for (_, standin) in &COLLECTIONS {
        out.push_str(standin);
    }
    out.push_str("</styleSheet>");
    out
}

/// The table part with a `name`: Excel writes one, some writers write only the `displayName`. `None` when it has a name (or is no table).
fn named_table(xml: &str, number: usize) -> Option<String> {
    let mut found: Option<(usize, usize, Attrs)> = None;
    let _ = scan(xml, |t| {
        if found.is_none() && t.local() == "table" && t.kind != Kind::Close {
            found = Some((t.start, t.name.len(), attributes(t.attrs)));
        }
    });
    let (start, name_len, attrs) = found?;
    if attrs.iter().any(|(k, _)| k == "name") {
        return None;
    }
    let name = attrs.iter().find(|(k, _)| k == "displayName").map_or_else(|| format!("Table{number}"), |(_, v)| v.clone());
    let at = start + 1 + name_len;
    Some(format!("{} name=\"{}\"{}", &xml[..at], escape(&name).replace('"', "&quot;"), &xml[at..]))
}

/// Whether the text of a start tag has the attribute `r`.
fn has_r(attrs: &str) -> bool {
    attrs.trim_start().starts_with("r=") || attrs.contains(" r=") || attrs.contains("\tr=") || attrs.contains("\nr=") || attrs.contains("\rr=")
}

/// Whether a row or a cell in the text of tags `xml` has no reference.
fn tags_lack_reference(xml: &str) -> bool {
    let mut missing = false;
    let _ = scan(xml, |t| {
        if t.kind != Kind::Close && matches!(t.local(), "row" | "c") && !has_r(t.attrs) {
            missing = true;
        }
    });
    missing
}

/// Whether some row or cell of the sheet part `name` has no reference. The part is read in pieces and not held: the answer is known at the
/// first piece that has such a tag.
fn lacks_references(bytes: &[u8], name: &str) -> bool {
    use std::io::Read;
    let Ok(mut zip) = zip::ZipArchive::new(std::io::Cursor::new(bytes)) else { return false };
    let Ok(mut part) = zip.by_name(name) else { return false };
    let mut piece = vec![0u8; PIECE_BYTES];
    let mut carry: Vec<u8> = Vec::new();
    loop {
        let read = match part.read(&mut piece) {
            Ok(0) | Err(_) => return false,
            Ok(n) => n,
        };
        carry.extend_from_slice(&piece[..read]);
        // the tags that are whole in what is read; the start of one that goes on stays for the next piece
        let whole = carry.iter().rposition(|&b| b == b'>').map_or(0, |at| at + 1);
        if tags_lack_reference(&String::from_utf8_lossy(&carry[..whole])) {
            return true;
        }
        carry.drain(..whole);
        if carry.len() > MAX_TAG_BYTES {
            carry.clear();
        }
    }
}

/// The sheet with the references `r` that it lacks: a row without one is the row after the row before it, a cell without one is the cell
/// after the cell before it. An `r` that is there and means nothing (`B`, `A0`) is left as it is: the file is damaged, and a second `r` would
/// be no XML. `None` when every row and cell has one (or the text is no XML).
fn numbered(xml: &str) -> Option<String> {
    let mut inserts: Vec<(usize, String)> = Vec::new();
    let (mut row, mut col) = (0u32, 0u32);
    let scanned = scan(xml, |t| {
        if t.kind == Kind::Close {
            return;
        }
        let at = t.start + 1 + t.name.len();
        match t.local() {
            "row" => {
                col = 0;
                match attributes(t.attrs).into_iter().find(|(k, _)| k == "r") {
                    Some((_, v)) => row = v.parse::<u32>().unwrap_or(row),
                    None => {
                        row = row.saturating_add(1);
                        inserts.push((at, format!(" r=\"{row}\"")));
                    }
                }
            }
            "c" => match attributes(t.attrs).into_iter().find(|(k, _)| k == "r") {
                Some((_, v)) => col = parse_ref(&v).map_or(col, |(_, given)| given),
                None => {
                    col = col.saturating_add(1);
                    inserts.push((at, format!(" r=\"{}\"", reference(row.max(1), col))));
                }
            },
            _ => {}
        }
    });
    (scanned.is_ok() && !inserts.is_empty()).then(|| spliced(xml, &inserts))
}

/// The folder of a part name (`xl/sheet1.xml` is in `xl`; a part at the top of the package is in the folder `""`).
pub(crate) fn folder(name: &str) -> &str {
    name.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// The name of the part that the `target` of a relationship points to, for a relationship of a part in the folder `dir`: a target that
/// starts with a slash is from the top of the package, any other starts in `dir`.
pub(crate) fn resolve(dir: &str, target: &str) -> String {
    let target = target.replace('\\', "/");
    let joined = match target.strip_prefix('/') {
        Some(absolute) => absolute.to_string(),
        None if dir.is_empty() => target.clone(),
        None => format!("{dir}/{target}"),
    };
    let mut names: Vec<&str> = Vec::new();
    for piece in joined.split('/') {
        match piece {
            "" | "." => {}
            ".." => {
                names.pop();
            }
            name => names.push(name),
        }
    }
    names.join("/")
}

/// One relationship of a relationships part.
struct Rel {
    id: String,
    kind: String,
    target: String,
    external: bool,
}

fn relationships(rels: &str) -> Vec<Rel> {
    let mut list = Vec::new();
    let _ = scan(rels, |t| {
        if t.local() == "Relationship" && t.kind != Kind::Close {
            let attrs = attributes(t.attrs);
            let get = |key: &str| attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
            if let (Some(id), Some(kind), Some(target)) = (get("Id"), get("Type"), get("Target")) {
                list.push(Rel { id, kind, target, external: get("TargetMode").is_some_and(|m| m.eq_ignore_ascii_case("External")) });
            }
        }
    });
    list
}

/// A relationships part written again, each relationship with the target that `address` gives (`None` leaves the relationship out).
fn rewritten(rels: &[Rel], address: impl Fn(&Rel) -> Option<String>) -> String {
    let quoted = |text: &str| escape(text).replace('"', "&quot;");
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">");
    for rel in rels {
        if let Some(target) = address(rel) {
            let mode = if rel.external { " TargetMode=\"External\"" } else { "" };
            out.push_str(&format!("<Relationship Id=\"{}\" Type=\"{}\" Target=\"{}\"{mode}/>", quoted(&rel.id), quoted(&rel.kind), quoted(&target)));
        }
    }
    out.push_str("</Relationships>");
    out
}

/// The new name of each sheet part that does not lie in `xl/worksheets/`. The importer cuts the address of a sheet at that folder name
/// and indexes the pieces, so a sheet anywhere else (a package with its parts at the top, `xl/sheet1.xml`) is a panic.
fn moved_sheets(info: &Package, sheets: &[String]) -> HashMap<String, String> {
    let mut moves: HashMap<String, String> = HashMap::new();
    for name in sheets.iter().filter(|name| !name.contains("/worksheets/")) {
        let file = name.rsplit('/').next().unwrap_or(name);
        let mut new = format!("xl/worksheets/{file}");
        let mut n = 1;
        while info.has(&new) || moves.values().any(|taken| *taken == new) {
            new = format!("xl/worksheets/moved{n}.xml");
            n += 1;
        }
        moves.insert(name.clone(), new);
    }
    moves
}

/// The parts of the workbook that its sheets' new places change: the workbook's relationships name the new places, and the relationships of
/// a sheet name what it points to the way the importer reads them (`../comments1.xml` for a part in `xl/`, the whole name for another).
fn relocation(bytes: &[u8], info: &Package, workbook_rels: &str, moves: &HashMap<String, String>, fixes: &mut Patch) {
    let retarget = |rel: &Rel| match moves.get(&resolve("xl", &rel.target)) {
        Some(new) if !rel.external => Some(new.strip_prefix("xl/").unwrap_or(new).to_string()),
        _ => Some(rel.target.clone()),
    };
    fixes.set("xl/_rels/workbook.xml.rels", rewritten(&relationships(workbook_rels), retarget).into_bytes(), info);
    for (old, new) in moves {
        let (dir, file) = (folder(old), old.rsplit('/').next().unwrap_or(old));
        let old_rels = if dir.is_empty() { format!("_rels/{file}.rels") } else { format!("{dir}/_rels/{file}.rels") };
        let Some(text) = read_part(bytes, &old_rels, STYLES_BYTES).and_then(|b| String::from_utf8(b).ok()) else { continue };
        let address = |rel: &Rel| {
            if rel.external {
                return Some(rel.target.clone());
            }
            let part = resolve(dir, &rel.target);
            match part.strip_prefix("xl/") {
                Some(inside) => Some(format!("../{inside}")),
                // the importer reads a note's address as `../name`: a note outside `xl/` cannot be named
                None if rel.kind.ends_with("comments") => None,
                None => Some(format!("/{part}")),
            }
        };
        let new_rels = format!("xl/worksheets/_rels/{}.rels", new.rsplit('/').next().unwrap_or(new));
        fixes.set(&new_rels, rewritten(&relationships(&text), address).into_bytes(), info);
        fixes.remove(&old_rels);
    }
}

/// The workbook at `bytes` as the engine reads it: the Strict names written as the Transitional ones, the style sheet, the tables and the
/// sheets repaired. `None` when nothing needs it, or the file is no zip.
#[must_use]
pub fn repair(bytes: &[u8]) -> Option<Vec<u8>> {
    let strict = to_transitional(bytes);
    let current = strict.as_deref().unwrap_or(bytes);
    repair_parts(current).or(strict)
}

/// The workbook with the parts that need it repaired; `None` when none does.
fn repair_parts(bytes: &[u8]) -> Option<Vec<u8>> {
    let info = patch::listing(bytes).ok()?;
    if !info.has("xl/workbook.xml") {
        return None;
    }
    let text_of = |name: &str, max: u64| read_part(bytes, name, max).and_then(|b| String::from_utf8(b).ok());
    let mut fixes = Patch::default();
    if info.has("xl/styles.xml") {
        if let Some(fixed) = text_of("xl/styles.xml", STYLES_BYTES).and_then(|styles| repaired_styles(&styles)) {
            fixes.set("xl/styles.xml", fixed.into_bytes(), &info);
        }
    } else {
        fixes.set("xl/styles.xml", default_styles().into_bytes(), &info);
    }
    let tables = info.entries.iter().filter(|e| e.name.starts_with("xl/tables/") && e.name.ends_with(".xml"));
    for (n, entry) in tables.enumerate() {
        if let Some(fixed) = text_of(&entry.name, STYLES_BYTES).and_then(|table| named_table(&table, n + 1)) {
            fixes.set(&entry.name, fixed.into_bytes(), &info);
        }
    }
    let rels = text_of("xl/_rels/workbook.xml.rels", STYLES_BYTES).unwrap_or_default();
    let sheets = worksheet_parts(&rels);
    let moves = moved_sheets(&info, &sheets);
    if !moves.is_empty() {
        relocation(bytes, &info, &rels, &moves, &mut fixes);
    }
    for name in &sheets {
        let numbering = lacks_references(bytes, name);
        let target = moves.get(name).unwrap_or(name);
        if !numbering && target == name {
            continue;
        }
        let Some(sheet) = read_part(bytes, name, STRICT_PART_BYTES).filter(|sheet| (sheet.len() as u64) < STRICT_PART_BYTES) else { continue };
        let content = match (numbering, String::from_utf8(sheet)) {
            (true, Ok(text)) => numbered(&text).map_or_else(|| text.into_bytes(), String::into_bytes),
            (_, Ok(text)) => text.into_bytes(),
            (_, Err(not_text)) => not_text.into_bytes(),
        };
        fixes.set(target, content, &info);
        if target != name {
            fixes.remove(name);
        }
    }
    if fixes.is_empty() {
        return None;
    }
    patch::apply(bytes, &fixes).ok()
}

#[cfg(test)]
#[path = "xlsx_test.rs"]
mod xlsx_test;
