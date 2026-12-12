//! The sheets and the defined names of an Excel file, changed without writing the file again.
//!
//! [`crate::xlsx_patch`] changes what stands in a sheet. This changes what stands around the sheets, in `xl/workbook.xml`: which sheets
//! there are and in which order, what they are called, and the defined names. [`apply`] takes the file the workbook was read from and the
//! structure it has now, and writes exactly that: a new sheet is a new part with its content type and relationship, a deleted one goes with
//! both, a sheet that is renamed or moved changes only its `<sheet>` element, and the `localSheetId` of the names and the active tab follow
//! the sheets. Every other part is copied as it is. The cells of the sheets are written afterwards by [`crate::xlsx_patch::patch_all`], by the
//! names the sheets have now.
//!
//! What it does not do, it says: a sheet that is renamed or deleted is named by formulas of other parts (a chart, a validation, a conditional
//! format, a name the caller did not give a new formula, a hyperlink). Those would point at a sheet that is not there, so the change is
//! [`Unpatchable`], and so is the deletion of a sheet that has parts of its own (a chart, a table, notes).

use std::collections::BTreeSet;

use crate::{
    package::{read_part, Package},
    patch::{self, Patch},
    xlsx_layout::with_attribute,
    xlsx_patch::{apply_splices, attributes, escape, part_name, scan, worksheet_parts, Kind, Splice, Unpatchable},
};

/// The content type of a sheet part, and the relationship from the workbook to it.
const SHEET_CONTENT_TYPE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml";
const SHEET_RELATIONSHIP: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet";

/// The most bytes of a part that is searched for the name of a sheet.
const SEARCH_BYTES: u64 = 64 << 20;

/// A sheet of the workbook as it is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetPlan {
    /// The name the sheet has now.
    pub name: String,
    /// The place the sheet had when the file was read (an index into [`Structure::original`]); `None` for a sheet that is new.
    pub from: Option<usize>,
}

/// A defined name that is new or has another formula now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameSet {
    pub name: String,
    /// The place of the sheet the name belongs to among the sheets now; `None` for a name of the workbook.
    pub scope: Option<usize>,
    /// The formula without a leading `=`.
    pub formula: String,
}

/// A defined name that was in the file and is not any more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameDrop {
    pub name: String,
    /// The place of the sheet the name belonged to among the sheets of the file; `None` for a name of the workbook.
    pub scope: Option<usize>,
}

/// What the workbook is now, as far as the sheets and the names go.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Structure {
    /// The names the sheets had when the file was read, in order. The file must have exactly these.
    pub original: Vec<String>,
    /// The sheets now, in order.
    pub sheets: Vec<SheetPlan>,
    /// The names that are new or changed.
    pub set: Vec<NameSet>,
    /// The names that are gone.
    pub drop: Vec<NameDrop>,
}

impl Structure {
    /// Whether the sheets are the sheets of the file, in its order, with its names.
    #[must_use]
    pub fn keeps_sheets(&self) -> bool {
        self.sheets.len() == self.original.len() && self.sheets.iter().enumerate().all(|(at, s)| s.from == Some(at) && self.original.get(at) == Some(&s.name))
    }

    /// Whether nothing of the structure changed.
    #[must_use]
    pub fn is_unchanged(&self) -> bool {
        self.keeps_sheets() && self.set.is_empty() && self.drop.is_empty()
    }
}

struct SheetEl {
    start: usize,
    end: usize,
    name: String,
    id: Option<String>,
    /// The key of the relationship attribute (`r:id`).
    id_key: String,
    sheet_id: u64,
}

struct NameEl {
    start: usize,
    end: usize,
    /// The end of the start tag; the same as `end` for an empty element.
    open_end: usize,
    name: String,
    local: Option<usize>,
}

#[derive(Default)]
struct Book {
    /// The namespace prefix of the elements with its colon.
    prefix: String,
    sheets: Vec<SheetEl>,
    /// Inside `<sheets>`: after its start tag, before its close tag.
    sheets_inner: Option<(usize, usize)>,
    /// The whole `<definedNames>` element (start, end), and the start of its close tag; `None` when the file has none.
    names: Option<(usize, usize, usize)>,
    entries: Vec<NameEl>,
    /// The start tag of the first `<workbookView>`.
    view: Option<(usize, usize)>,
    /// Where a `<definedNames>` goes when the file has none.
    names_at: usize,
}

/// The children of `<workbook>` that the standard puts after `<definedNames>`.
static AFTER_NAMES: [&str; 10] = ["calcPr", "oleSize", "customWorkbookViews", "pivotCaches", "smartTagPr", "smartTagTypes", "webPublishing", "fileRecoveryPr", "webPublishObjects", "extLst"];

fn bad(what: &str) -> Unpatchable {
    Unpatchable::Malformed(format!("the workbook: {what}"))
}

fn read_book(xml: &str) -> Result<Book, Unpatchable> {
    let mut book = Book::default();
    let mut depth = 0usize;
    let mut names_open: Option<usize> = None;
    let mut entry_open: Option<(usize, usize, String, Option<usize>)> = None;
    let mut after: Option<usize> = None;
    let mut root_close: Option<usize> = None;
    scan(xml, |t| {
        let local = t.local();
        match t.kind {
            Kind::Open | Kind::SelfClosing => {
                if depth == 1 && after.is_none() && AFTER_NAMES.contains(&local) {
                    after = Some(t.start);
                }
                if depth == 1 && local == "sheets" {
                    book.prefix = t.name.strip_suffix("sheets").unwrap_or_default().to_string();
                    if t.kind == Kind::Open {
                        book.sheets_inner = Some((t.end, t.end));
                    }
                }
                if depth == 2 && local == "sheet" {
                    let attrs = attributes(t.attrs);
                    let get = |key: &str| attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone());
                    let id = attrs.iter().find(|(k, _)| k == "r:id" || k.ends_with(":id")).cloned();
                    book.sheets.push(SheetEl {
                        start: t.start,
                        end: t.end,
                        name: get("name").unwrap_or_default(),
                        id: id.as_ref().map(|(_, v)| v.clone()),
                        id_key: id.map_or_else(|| "r:id".to_string(), |(k, _)| k),
                        sheet_id: get("sheetId").and_then(|v| v.parse().ok()).unwrap_or(0),
                    });
                }
                if depth == 1 && local == "definedNames" && t.kind == Kind::Open {
                    names_open = Some(t.start);
                }
                if depth == 2 && local == "definedName" && names_open.is_some() {
                    let attrs = attributes(t.attrs);
                    let name = attrs.iter().find(|(k, _)| k == "name").map(|(_, v)| v.clone()).unwrap_or_default();
                    let local_id = attrs.iter().find(|(k, _)| k == "localSheetId").and_then(|(_, v)| v.parse::<usize>().ok());
                    if t.kind == Kind::SelfClosing {
                        book.entries.push(NameEl { start: t.start, end: t.end, open_end: t.end, name, local: local_id });
                    } else {
                        entry_open = Some((t.start, t.end, name, local_id));
                    }
                }
                if local == "workbookView" && book.view.is_none() {
                    book.view = Some((t.start, t.end));
                }
                if t.kind == Kind::Open {
                    depth += 1;
                }
            }
            Kind::Close => {
                depth = depth.saturating_sub(1);
                if depth == 1 && local == "sheets" {
                    if let Some(inner) = book.sheets_inner.as_mut() {
                        inner.1 = t.start;
                    }
                }
                if depth == 1 && local == "definedNames" {
                    if let Some(start) = names_open.take() {
                        book.names = Some((start, t.end, t.start));
                    }
                }
                if depth == 2 && local == "definedName" {
                    if let Some((start, open_end, name, local_id)) = entry_open.take() {
                        book.entries.push(NameEl { start, end: t.end, open_end, name, local: local_id });
                    }
                }
                if depth == 0 {
                    root_close = Some(t.start);
                }
            }
        }
    })?;
    book.names_at = after.or(root_close).ok_or_else(|| bad("it is not closed"))?;
    if book.sheets_inner.is_none() {
        return Err(bad("it has no sheets"));
    }
    Ok(book)
}

/// A relationship of the workbook: its text and its place.
struct Rel {
    start: usize,
    end: usize,
    id: String,
    target: String,
}

fn read_rels(xml: &str) -> Result<Vec<Rel>, Unpatchable> {
    let mut out = Vec::new();
    scan(xml, |t| {
        if t.local() == "Relationship" {
            let attrs = attributes(t.attrs);
            let get = |key: &str| attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone()).unwrap_or_default();
            out.push(Rel { start: t.start, end: t.end, id: get("Id"), target: get("Target") });
        }
    })?;
    Ok(out)
}

/// The attributes of the start tag `tag` (`<workbookView activeTab="2"/>`).
fn tag_attributes(tag: &str) -> Vec<(String, String)> {
    match tag.trim_start_matches('<').split_once(|c: char| c.is_ascii_whitespace()) {
        Some((_, rest)) => attributes(rest),
        None => Vec::new(),
    }
}

fn quoted(value: &str) -> String {
    escape(value).replace('"', "&quot;")
}

/// Whether `lower` (a text in lower case) holds a reference to the sheet `name`: `name!` or `'name'!`, in the way XML holds it. A name that
/// is only the end of a longer one (`MySheet1!` for `Sheet1`) is not a reference to it.
fn names_the_sheet(lower: &str, name: &str) -> bool {
    let name = name.to_lowercase();
    let xml_forms = |text: &str| {
        let plain = escape(text);
        let apostrophe = plain.replace('\'', "&apos;");
        [plain, apostrophe]
    };
    let found = |needle: String, quoted: bool| {
        let mut from = 0;
        while let Some(at) = lower[from..].find(&needle) {
            let position = from + at;
            let before = lower[..position].chars().next_back();
            if quoted || !before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.') {
                return true;
            }
            from = position + needle.len();
        }
        false
    };
    let doubled = name.replace('\'', "''");
    xml_forms(&name).into_iter().any(|form| found(format!("{form}!"), false)) || xml_forms(&doubled).into_iter().any(|form| found(format!("'{form}'!"), true))
}

/// The text of a sheet part without its `<sheetData>`: the cells are written again from the engine, which has changed their formulas.
fn without_cells(xml: &str) -> String {
    let (mut from, mut to) = (None, None);
    let mut depth = 0usize;
    let _ = scan(xml, |t| {
        if t.kind == Kind::Close {
            depth = depth.saturating_sub(1);
        }
        if t.local() == "sheetData" && depth == 1 {
            match t.kind {
                Kind::SelfClosing => (from, to) = (Some(t.start), Some(t.end)),
                Kind::Open => from = Some(t.start),
                Kind::Close => to = Some(t.end),
            }
        }
        if t.kind == Kind::Open {
            depth += 1;
        }
    });
    match (from, to) {
        (Some(from), Some(to)) if from <= to => format!("{}{}", &xml[..from], &xml[to..]),
        _ => xml.to_string(),
    }
}

/// Fails when a part other than the cells of a sheet names one of `gone`: it would point at a sheet that is no longer called that. The
/// workbook part is searched in the text `workbook`; with `None` it is left to the caller.
fn check_references(original: &[u8], info: &Package, workbook: Option<&str>, sheet_parts: &BTreeSet<String>, gone: &[&str]) -> Result<(), Unpatchable> {
    if gone.is_empty() {
        return Ok(());
    }
    for entry in &info.entries {
        let lower_name = entry.name.to_ascii_lowercase();
        if !(lower_name.ends_with(".xml") || lower_name.ends_with(".vml")) || entry.name == "[Content_Types].xml" {
            continue;
        }
        let text = if entry.name == "xl/workbook.xml" {
            let Some(workbook) = workbook else { continue };
            workbook.to_string()
        } else {
            let Some(bytes) = read_part(original, &entry.name, SEARCH_BYTES) else { continue };
            if bytes.len() as u64 >= SEARCH_BYTES {
                return Err(bad(&format!("{} is too large to look for the names of sheets in it", entry.name)));
            }
            let Ok(text) = String::from_utf8(bytes) else { continue };
            if sheet_parts.contains(&entry.name) {
                without_cells(&text)
            } else {
                text
            }
        };
        let lower = text.to_lowercase();
        if let Some(name) = gone.iter().find(|name| names_the_sheet(&lower, name)) {
            return Err(bad(&format!("{} names the sheet {name}", entry.name)));
        }
    }
    Ok(())
}

/// The empty sheet a new sheet starts as.
fn new_sheet_xml() -> String {
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><dimension ref=\"A1\"/><sheetViews><sheetView workbookViewId=\"0\"/></sheetViews><sheetFormatPr defaultRowHeight=\"15\"/><sheetData/></worksheet>".to_string()
}

/// The children of `<worksheet>` that hold no reference to rows of their own: a shift of rows leaves them as they are.
static SHIFT_SAFE: [&str; 12] = ["sheetPr", "dimension", "sheetViews", "sheetFormatPr", "cols", "sheetData", "sheetProtection", "mergeCells", "printOptions", "pageMargins", "pageSetup", "headerFooter"];

/// Checks that rows can be inserted into or deleted from the sheets `names` (as the file calls them) by writing the cells again, which is all
/// the cell patch does. Excel moves more than the cells: the heights and hidden state of rows, conditional formats, validations, links,
/// filters, tables, notes, pictures and charts, and every formula of another part that names the sheet. The file has none of those, or
/// this fails with the first it has.
///
/// # Errors
/// [`Unpatchable::Malformed`] naming what stands in the way.
pub fn check_row_shift(original: &[u8], plan: &Structure, names: &[&str]) -> Result<(), Unpatchable> {
    if names.is_empty() {
        return Ok(());
    }
    let info = patch::listing(original).map_err(|_| Unpatchable::NoWorkbook)?;
    let text_of = |name: &str| read_part(original, name, 64 << 20).and_then(|bytes| String::from_utf8(bytes).ok());
    let workbook = text_of("xl/workbook.xml").ok_or(Unpatchable::NoWorkbook)?;
    let book = read_book(&workbook)?;
    let rels_text = text_of("xl/_rels/workbook.xml.rels").ok_or_else(|| bad("it has no relationships"))?;
    let rels = read_rels(&rels_text)?;
    for name in names {
        let sheet = book.sheets.iter().find(|s| s.name == *name).ok_or_else(|| bad(&format!("it has no sheet {name}")))?;
        let rel = sheet.id.as_ref().and_then(|id| rels.iter().find(|r| &r.id == id)).ok_or_else(|| bad("a sheet has no relationship"))?;
        let part = text_of(&part_name(&rel.target)).ok_or_else(|| bad(&format!("the part of the sheet {name} cannot be read")))?;
        let mut depth = 0usize;
        let mut found: Option<String> = None;
        scan(&part, |t| {
            if t.kind == Kind::Close {
                depth = depth.saturating_sub(1);
            }
            if found.is_none() {
                if depth == 1 && !SHIFT_SAFE.contains(&t.local()) && t.kind != Kind::Close {
                    found = Some(format!("the sheet {name} has {}, which names rows", t.local()));
                }
                // a row with a height, a style, a level or a hidden state: those would have to move with it
                if depth == 2 && t.local() == "row" && t.kind != Kind::Close {
                    if let Some((key, _)) = attributes(t.attrs).into_iter().find(|(k, _)| !(k == "r" || k == "spans" || k.ends_with(":dyDescent"))) {
                        found = Some(format!("a row of the sheet {name} has the setting {key}, which would have to move with it"));
                    }
                }
            }
            if t.kind == Kind::Open {
                depth += 1;
            }
        })?;
        if let Some(reason) = found {
            return Err(bad(&reason));
        }
    }
    // a name that is not given a new formula keeps naming rows that are not there
    let lower_workbook_names: Vec<(String, String)> = book.entries.iter().map(|e| (e.name.to_lowercase(), workbook[e.open_end..e.end].to_lowercase())).collect();
    let mut final_of: Vec<Option<usize>> = vec![None; book.sheets.len()];
    for (at, sheet) in plan.sheets.iter().enumerate() {
        if let Some(slot) = sheet.from.and_then(|from| final_of.get_mut(from)) {
            *slot = Some(at);
        }
    }
    for (entry, (lower_name, lower_text)) in book.entries.iter().zip(&lower_workbook_names) {
        if !names.iter().any(|name| names_the_sheet(lower_text, name)) {
            continue;
        }
        let local = match entry.local {
            None => Some(None),
            Some(i) => final_of.get(i).copied().flatten().map(Some),
        };
        let given = plan.set.iter().any(|set| Some(set.scope) == local && set.name.to_lowercase() == *lower_name);
        let dropped = plan.drop.iter().any(|gone| gone.scope == entry.local && gone.name.to_lowercase() == *lower_name);
        if !given && !dropped {
            return Err(bad(&format!("the name {} names the sheet, and its rows would move", entry.name)));
        }
    }
    let sheet_parts: BTreeSet<String> = worksheet_parts(&rels_text).into_iter().collect();
    check_references(original, &info, None, &sheet_parts, names)
}

/// The file with the sheets and names of `plan` written into its workbook.
///
/// # Errors
/// [`Unpatchable`] when the file is not the one the plan was made from, or a change would leave something pointing at a sheet that is not
/// there.
pub fn apply(original: &[u8], plan: &Structure) -> Result<Vec<u8>, Unpatchable> {
    if plan.is_unchanged() {
        return Ok(original.to_vec());
    }
    let info = patch::listing(original).map_err(|_| Unpatchable::NoWorkbook)?;
    let text_of = |name: &str| read_part(original, name, 64 << 20).and_then(|bytes| String::from_utf8(bytes).ok());
    let workbook = text_of("xl/workbook.xml").ok_or(Unpatchable::NoWorkbook)?;
    let book = read_book(&workbook)?;
    if book.sheets.iter().map(|s| s.name.as_str()).ne(plan.original.iter().map(String::as_str)) {
        return Err(bad("its sheets are not the sheets it was read with"));
    }
    // the sheets that stay, each once; the others of the file are deleted
    let mut final_of: Vec<Option<usize>> = vec![None; book.sheets.len()];
    for (at, sheet) in plan.sheets.iter().enumerate() {
        if let Some(from) = sheet.from {
            let slot = final_of.get_mut(from).ok_or_else(|| bad("a sheet of the plan is not in the file"))?;
            if slot.is_some() {
                return Err(bad("a sheet of the file is used twice"));
            }
            *slot = Some(at);
        }
    }
    if plan.sheets.is_empty() {
        return Err(bad("a workbook needs a sheet"));
    }
    let deleted: Vec<usize> = (0..book.sheets.len()).filter(|&i| final_of[i].is_none()).collect();
    let renamed: Vec<usize> = plan.sheets.iter().filter_map(|s| s.from.filter(|&i| book.sheets[i].name != s.name)).collect();
    let rels_text = text_of("xl/_rels/workbook.xml.rels").ok_or_else(|| bad("it has no relationships"))?;
    let rels = read_rels(&rels_text)?;
    let types = text_of("[Content_Types].xml").ok_or_else(|| bad("the file has no content types"))?;
    // every sheet of the workbook is a worksheet: a chart sheet has no place in the plan
    let worksheets = worksheet_parts(&rels_text);
    for sheet in &book.sheets {
        let is_worksheet = sheet.id.as_ref().and_then(|id| rels.iter().find(|r| &r.id == id)).is_some_and(|r| worksheets.contains(&part_name(&r.target)));
        if !is_worksheet {
            return Err(bad(&format!("the sheet {} is not a worksheet", sheet.name)));
        }
    }
    let mut patch = Patch::default();
    let mut splices: Vec<Splice> = Vec::new();
    let mut rel_splices: Vec<Splice> = Vec::new();
    let mut type_splices: Vec<Splice> = Vec::new();
    let p = book.prefix.as_str();
    // ---- the sheets
    let mut used_parts: BTreeSet<String> = info.entries.iter().map(|e| e.name.clone()).collect();
    let mut used_ids: BTreeSet<String> = rels.iter().map(|r| r.id.clone()).collect();
    let mut next_sheet_id = book.sheets.iter().map(|s| s.sheet_id).max().unwrap_or(0) + 1;
    let id_key = book.sheets.first().map_or_else(|| "r:id".to_string(), |s| s.id_key.clone());
    let mut inner = String::new();
    let mut new_rels = String::new();
    let mut new_types = String::new();
    for sheet in &plan.sheets {
        match sheet.from {
            Some(from) => {
                let el = &book.sheets[from];
                let tag = &workbook[el.start..el.end];
                inner.push_str(&if el.name == sheet.name { tag.to_string() } else { with_attribute(tag, "name", Some(&sheet.name)) });
            }
            None => {
                let part = (1..).map(|k| format!("xl/worksheets/sheet{k}.xml")).find(|part| !used_parts.contains(part)).unwrap_or_default();
                used_parts.insert(part.clone());
                let id = (1..).map(|k| format!("rId{k}")).find(|id| !used_ids.contains(id)).unwrap_or_default();
                used_ids.insert(id.clone());
                inner.push_str(&format!("<{p}sheet name=\"{}\" sheetId=\"{next_sheet_id}\" {id_key}=\"{id}\"/>", quoted(&sheet.name)));
                next_sheet_id += 1;
                let target = part.strip_prefix("xl/").unwrap_or(&part);
                new_rels.push_str(&format!("<Relationship Id=\"{id}\" Type=\"{SHEET_RELATIONSHIP}\" Target=\"{target}\"/>"));
                new_types.push_str(&format!("<Override PartName=\"/{part}\" ContentType=\"{SHEET_CONTENT_TYPE}\"/>"));
                patch.set(&part, new_sheet_xml().into_bytes(), &info);
            }
        }
    }
    let (inner_start, inner_end) = book.sheets_inner.unwrap_or_default();
    splices.push(Splice { start: inner_start, end: inner_end, text: inner });
    // a sheet that is deleted: its relationship, its content type and its part go; a part of its own is a reason to refuse
    for &at in &deleted {
        let sheet = &book.sheets[at];
        let rel = sheet.id.as_ref().and_then(|id| rels.iter().find(|r| &r.id == id)).ok_or_else(|| bad("a sheet has no relationship"))?;
        let part = part_name(&rel.target);
        let (folder, file) = part.rsplit_once('/').unwrap_or(("", part.as_str()));
        let own = format!("{folder}/_rels/{file}.rels");
        if info.has(&own) {
            let own_text = text_of(&own).unwrap_or_default();
            let mut internal = false;
            let _ = scan(&own_text, |t| {
                if t.local() == "Relationship" && !attributes(t.attrs).iter().any(|(k, v)| k == "TargetMode" && v == "External") {
                    internal = true;
                }
            });
            if internal {
                return Err(bad(&format!("the sheet {} has parts of its own (a chart, a table or notes)", sheet.name)));
            }
            patch.remove(&own);
        }
        patch.remove(&part);
        rel_splices.push(Splice { start: rel.start, end: rel.end, text: String::new() });
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        let key = format!("/{part}");
        let _ = scan(&types, |t| {
            if t.local() == "Override" && attributes(t.attrs).iter().any(|(k, v)| k == "PartName" && *v == key) {
                ranges.push((t.start, t.end));
            }
        });
        type_splices.extend(ranges.into_iter().map(|(start, end)| Splice { start, end, text: String::new() }));
    }
    if !deleted.is_empty() && info.has("xl/calcChain.xml") {
        // the chain lists the cells of every sheet by the id of the sheet: Excel builds it again
        patch.remove("xl/calcChain.xml");
        rel_splices.extend(rels.iter().filter(|r| r.target.ends_with("calcChain.xml")).map(|r| Splice { start: r.start, end: r.end, text: String::new() }));
        let _ = scan(&types, |t| {
            if t.local() == "Override" && attributes(t.attrs).iter().any(|(k, v)| k == "PartName" && v.ends_with("calcChain.xml")) {
                type_splices.push(Splice { start: t.start, end: t.end, text: String::new() });
            }
        });
    }
    // ---- the names
    let local_of = |local: Option<usize>| -> Option<Option<usize>> {
        match local {
            None => Some(None),
            Some(i) => final_of.get(i).copied().flatten().map(Some),
        }
    };
    let mut used: BTreeSet<usize> = BTreeSet::new();
    let mut kept_entries = 0usize;
    let mut name_splices: Vec<Splice> = Vec::new();
    for entry in &book.entries {
        let Some(now_local) = local_of(entry.local) else {
            // a name of a sheet that is deleted goes with it
            name_splices.push(Splice { start: entry.start, end: entry.end, text: String::new() });
            continue;
        };
        if plan.drop.iter().any(|d| d.scope == entry.local && d.name.eq_ignore_ascii_case(&entry.name)) {
            name_splices.push(Splice { start: entry.start, end: entry.end, text: String::new() });
            continue;
        }
        kept_entries += 1;
        let open_tag = &workbook[entry.start..entry.open_end];
        let open_tag = if now_local == entry.local { open_tag.to_string() } else { with_attribute(open_tag, "localSheetId", now_local.map(|n| n.to_string()).as_deref()) };
        let set = plan.set.iter().enumerate().find(|(_, s)| s.scope == now_local && s.name.eq_ignore_ascii_case(&entry.name));
        if let Some((k, set)) = set {
            used.insert(k);
            let open = open_tag.strip_suffix("/>").map_or(open_tag.as_str(), str::trim_end);
            let open = open.strip_suffix('>').unwrap_or(open);
            let tag_name = workbook[entry.start + 1..entry.open_end].split(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/').next().unwrap_or("definedName");
            name_splices.push(Splice { start: entry.start, end: entry.end, text: format!("{open}>{}</{tag_name}>", escape(&set.formula)) });
        } else if now_local != entry.local {
            name_splices.push(Splice { start: entry.start, end: entry.open_end, text: open_tag });
        }
    }
    let fresh: Vec<String> = plan
        .set
        .iter()
        .enumerate()
        .filter(|(k, _)| !used.contains(k))
        .map(|(_, s)| {
            let scope = s.scope.map_or_else(String::new, |n| format!(" localSheetId=\"{n}\""));
            format!("<{p}definedName name=\"{}\"{scope}>{}</{p}definedName>", quoted(&s.name), escape(&s.formula))
        })
        .collect();
    match book.names {
        Some((start, end, close)) => {
            if kept_entries == 0 && fresh.is_empty() {
                // the standard asks for at least one name in `<definedNames>`
                splices.push(Splice { start, end, text: String::new() });
            } else {
                splices.extend(name_splices);
                if !fresh.is_empty() {
                    splices.push(Splice { start: close, end: close, text: fresh.concat() });
                }
            }
        }
        None if !fresh.is_empty() => {
            splices.push(Splice { start: book.names_at, end: book.names_at, text: format!("<{p}definedNames>{}</{p}definedNames>", fresh.concat()) });
        }
        None => {}
    }
    // ---- the tab the workbook opens on follows its sheet
    if !plan.keeps_sheets() {
        if let Some((start, end)) = book.view {
            let mut tag = workbook[start..end].to_string();
            for key in ["activeTab", "firstSheet"] {
                let old = tag_attributes(&tag).iter().find(|(k, _)| k == key).and_then(|(_, v)| v.parse::<usize>().ok());
                if let Some(old) = old {
                    let now = final_of.get(old).copied().flatten().unwrap_or(0);
                    if now != old {
                        tag = with_attribute(&tag, key, Some(&now.to_string()));
                    }
                }
            }
            if tag != workbook[start..end] {
                splices.push(Splice { start, end, text: tag });
            }
        }
    }
    let new_workbook = apply_splices(&workbook, &splices)?;
    // ---- the names of sheets that are gone or called otherwise must not stay in other parts
    let sheet_parts: BTreeSet<String> = worksheets.iter().cloned().collect();
    let gone: Vec<&str> = deleted.iter().map(|&i| book.sheets[i].name.as_str()).chain(renamed.iter().map(|&i| book.sheets[i].name.as_str())).collect();
    check_references(original, &info, Some(&new_workbook), &sheet_parts, &gone)?;
    patch.set("xl/workbook.xml", new_workbook.into_bytes(), &info);
    if !rel_splices.is_empty() || !new_rels.is_empty() {
        let end = rels_text.rfind("</Relationships>").ok_or_else(|| bad("its relationships are not closed"))?;
        rel_splices.push(Splice { start: end, end, text: new_rels });
        patch.set("xl/_rels/workbook.xml.rels", apply_splices(&rels_text, &rel_splices)?.into_bytes(), &info);
    }
    if !type_splices.is_empty() || !new_types.is_empty() {
        let end = types.rfind("</Types>").ok_or_else(|| bad("the content types are not closed"))?;
        type_splices.push(Splice { start: end, end, text: new_types });
        patch.set("[Content_Types].xml", apply_splices(&types, &type_splices)?.into_bytes(), &info);
    }
    patch::apply(original, &patch).map_err(Unpatchable::Malformed)
}

#[cfg(test)]
#[path = "xlsx_structure_test.rs"]
mod xlsx_structure_test;

#[cfg(test)]
#[path = "xlsx_structure_shift_test.rs"]
mod xlsx_structure_shift_test;
