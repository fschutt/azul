//! The sizes, hidden rows, merged cells, frozen panes, grid lines and tab colour of an Excel sheet, changed without writing the file again.
//!
//! [`crate::xlsx_patch`] changes the cells of a sheet. What the engine keeps about the sheet itself has its own places in the sheet part: the
//! widths in `<cols>`, the heights and the hidden state as attributes of `<row>`, the merged areas in `<mergeCells>`, the panes and the grid lines in
//! `<sheetViews>`, the colour of the tab in `<sheetPr>`. [`apply`] writes the state the engine has now into those places and leaves the rest of the part as it is.
//!
//! A width or a height that is not named keeps what the file says, and so does everything between the elements this touches.

use std::collections::BTreeMap;

use crate::{
    xlsx_patch::{apply_splices, attributes, escape, reference, scan, strip_attribute, Attrs, Kind, Splice, Unpatchable},
    xlsx_style::argb,
};

/// The width of one column, in the units Excel writes (the width of a digit of the default font).
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnSize {
    /// 1-based.
    pub col: u32,
    pub width: f64,
}

/// The height of one row, in points.
#[derive(Debug, Clone, PartialEq)]
pub struct RowSize {
    /// 1-based.
    pub row: u32,
    pub height: f64,
}

/// Whether one row is hidden, as a filter or the person leaves it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowHidden {
    /// 1-based.
    pub row: u32,
    pub hidden: bool,
}

/// A merged area: its first and last cell, 1-based.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Merge {
    pub row: u32,
    pub col: u32,
    pub last_row: u32,
    pub last_col: u32,
}

/// What is written into one sheet.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Layout {
    /// The name of the sheet.
    pub sheet: String,
    /// The columns that have these widths now.
    pub columns: Vec<ColumnSize>,
    /// The rows that have these heights now.
    pub rows: Vec<RowSize>,
    /// The rows that are hidden or shown now. A row the file does not hold and that is shown needs no element.
    pub hidden_rows: Vec<RowHidden>,
    /// The merged areas the sheet has now, all of them: `Some(vec![])` leaves none; `None` keeps what the file says.
    pub merges: Option<Vec<Merge>>,
    /// The rows and columns that are frozen now; `(0, 0)` is none. `None` keeps what the file says.
    pub frozen: Option<(u32, u32)>,
    /// Whether the grid lines show. `None` keeps what the file says.
    pub grid_lines: Option<bool>,
    /// The colour of the tab, `#RRGGBB`: `Some(None)` leaves the tab without one. `None` keeps what the file says.
    pub tab_color: Option<Option<String>>,
}

/// The elements of a sheet that come after `<mergeCells>` in the order the standard gives.
static AFTER_MERGES: [&str; 24] = [
    "phoneticPr",
    "conditionalFormatting",
    "dataValidations",
    "hyperlinks",
    "printOptions",
    "pageMargins",
    "pageSetup",
    "headerFooter",
    "rowBreaks",
    "colBreaks",
    "customProperties",
    "cellWatches",
    "ignoredErrors",
    "smartTags",
    "drawing",
    "legacyDrawing",
    "legacyDrawingHF",
    "drawingHF",
    "picture",
    "oleObjects",
    "controls",
    "webPublishItems",
    "tableParts",
    "extLst",
];

/// A child of the sheet: its place in the text.
struct Top {
    local: String,
    start: usize,
    /// The end of the start tag.
    open_end: usize,
    /// The end of the element.
    end: usize,
}

struct ColAt {
    min: u32,
    max: u32,
    /// Every attribute but `min` and `max`, in the order of the file.
    attrs: Attrs,
}

struct RowAt {
    r: u32,
    start: usize,
    open_end: usize,
    /// The row says `hidden="1"`.
    hidden: bool,
}

struct ViewAt {
    start: usize,
    open_end: usize,
    self_closing: bool,
    /// The places of its `<pane>` and `<selection>` children.
    children: Vec<(usize, usize)>,
}

#[derive(Default)]
struct Seen {
    /// The namespace prefix of the sheet's elements with its colon, empty for the usual default namespace.
    prefix: String,
    tops: Vec<Top>,
    cols: Vec<ColAt>,
    rows: Vec<RowAt>,
    view: Option<ViewAt>,
    /// The end of the start tag of `<worksheet>`.
    root_open_end: Option<usize>,
    /// The place of the `<tabColor/>` inside `<sheetPr>`.
    tab_color: Option<(usize, usize)>,
    /// The start of `</worksheet>`.
    root_close: Option<usize>,
}

fn read(xml: &str, wants_rows: bool) -> Result<Seen, Unpatchable> {
    let mut seen = Seen::default();
    // the open elements: local name, start, end of the start tag
    let mut stack: Vec<(String, usize, usize)> = Vec::new();
    let mut child_start: Option<usize> = None;
    scan(xml, |t| {
        let local = t.local().to_string();
        match t.kind {
            Kind::Open | Kind::SelfClosing => {
                let depth = stack.len();
                let under = |name: &str, at: usize| stack.get(at).is_some_and(|(n, _, _)| n == name);
                if local == "sheetData" && depth == 1 {
                    seen.prefix = t.name.strip_suffix("sheetData").unwrap_or_default().to_string();
                }
                if depth == 0 && t.kind == Kind::Open && seen.root_open_end.is_none() {
                    seen.root_open_end = Some(t.end);
                }
                if depth == 1 && t.kind == Kind::SelfClosing {
                    seen.tops.push(Top { local: local.clone(), start: t.start, open_end: t.end, end: t.end });
                }
                if depth == 2 && under("sheetPr", 1) && local == "tabColor" && t.kind == Kind::SelfClosing {
                    seen.tab_color = Some((t.start, t.end));
                }
                if depth == 2 && under("cols", 1) && local == "col" {
                    let mut attrs = attributes(t.attrs);
                    let number = |attrs: &Attrs, key: &str| attrs.iter().find(|(k, _)| k == key).and_then(|(_, v)| v.parse::<u32>().ok());
                    if let (Some(min), Some(max)) = (number(&attrs, "min"), number(&attrs, "max")) {
                        attrs.retain(|(k, _)| k != "min" && k != "max");
                        seen.cols.push(ColAt { min, max, attrs });
                    }
                }
                if depth == 2 && under("sheetData", 1) && local == "row" && wants_rows {
                    let attrs = attributes(t.attrs);
                    let r = attrs.iter().find(|(k, _)| k == "r").and_then(|(_, v)| v.parse().ok());
                    let r = r.unwrap_or_else(|| seen.rows.last().map_or(1, |x: &RowAt| x.r + 1));
                    let hidden = attrs.iter().any(|(k, v)| k == "hidden" && matches!(v.as_str(), "1" | "true"));
                    seen.rows.push(RowAt { r, start: t.start, open_end: t.end, hidden });
                }
                if depth == 2 && under("sheetViews", 1) && local == "sheetView" && seen.view.is_none() {
                    seen.view = Some(ViewAt { start: t.start, open_end: t.end, self_closing: t.kind == Kind::SelfClosing, children: Vec::new() });
                }
                if depth == 3 && under("sheetView", 2) && (local == "pane" || local == "selection") {
                    if t.kind == Kind::SelfClosing {
                        if let Some(view) = seen.view.as_mut().filter(|v| v.start == stack[2].1) {
                            view.children.push((t.start, t.end));
                        }
                    } else {
                        child_start = Some(t.start);
                    }
                }
                if t.kind == Kind::Open {
                    stack.push((local, t.start, t.end));
                }
            }
            Kind::Close => {
                let Some((name, start, open_end)) = stack.pop() else { return };
                let depth = stack.len();
                if depth == 1 {
                    seen.tops.push(Top { local: name.clone(), start, open_end, end: t.end });
                }
                if depth == 0 {
                    seen.root_close = Some(t.start);
                }
                if depth == 3 && (name == "pane" || name == "selection") {
                    if let (Some(from), Some(view)) = (child_start.take(), seen.view.as_mut()) {
                        view.children.push((from, t.end));
                    }
                }
            }
        }
    })?;
    Ok(seen)
}

/// A number the way a sheet writes it: no exponent, no trailing zeros.
fn number(n: f64) -> String {
    let text = format!("{n:.6}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn quoted(value: &str) -> String {
    escape(value).replace('"', "&quot;")
}

/// The start tag `tag` (`<row r="3">`, `<sheetView/>`) with the attribute `name` set to `value`, or without it when `value` is `None`.
pub(crate) fn with_attribute(tag: &str, name: &str, value: Option<&str>) -> String {
    let (core, tail) = match tag.strip_suffix("/>") {
        Some(core) => (core, "/>"),
        None => (tag.strip_suffix('>').unwrap_or(tag), ">"),
    };
    let core = strip_attribute(core.trim_end(), name);
    match value {
        Some(value) => format!("{core} {name}=\"{}\"{tail}", quoted(value)),
        None => format!("{core}{tail}"),
    }
}

/// The text of the columns after the changes: entries are split where a column of its own gets a width, and neighbours that have the same
/// settings are one entry again.
fn column_entries(existing: &[ColAt], sizes: &[ColumnSize]) -> Vec<(u32, u32, Attrs)> {
    let mut entries: Vec<(u32, u32, Attrs)> = existing.iter().map(|c| (c.min, c.max, c.attrs.clone())).collect();
    let sized = |mut attrs: Attrs, width: f64| {
        attrs.retain(|(k, _)| !matches!(k.as_str(), "width" | "customWidth" | "bestFit"));
        attrs.push(("width".to_string(), number(width)));
        attrs.push(("customWidth".to_string(), "1".to_string()));
        attrs
    };
    let mut last_wins: BTreeMap<u32, f64> = BTreeMap::new();
    for size in sizes {
        last_wins.insert(size.col, size.width);
    }
    for (col, width) in last_wins {
        let mut next = Vec::with_capacity(entries.len() + 2);
        let mut covered = false;
        for (min, max, attrs) in entries {
            if col < min || col > max {
                next.push((min, max, attrs));
                continue;
            }
            covered = true;
            if min < col {
                next.push((min, col - 1, attrs.clone()));
            }
            next.push((col, col, sized(attrs.clone(), width)));
            if col < max {
                next.push((col + 1, max, attrs));
            }
        }
        if !covered {
            next.push((col, col, sized(Vec::new(), width)));
        }
        next.sort_by_key(|e| e.0);
        entries = next;
    }
    let mut joined: Vec<(u32, u32, Attrs)> = Vec::with_capacity(entries.len());
    for (min, max, attrs) in entries {
        match joined.last_mut() {
            Some(last) if last.1 + 1 == min && last.2 == attrs => last.1 = max,
            _ => joined.push((min, max, attrs)),
        }
    }
    joined
}

fn columns_xml(p: &str, entries: &[(u32, u32, Attrs)]) -> String {
    let mut out = format!("<{p}cols>");
    for (min, max, attrs) in entries {
        out.push_str(&format!("<{p}col min=\"{min}\" max=\"{max}\""));
        for (key, value) in attrs {
            out.push_str(&format!(" {key}=\"{}\"", quoted(value)));
        }
        out.push_str("/>");
    }
    out.push_str(&format!("</{p}cols>"));
    out
}

/// The `<pane>` and the `<selection>`s of a sheet view with `rows` and `columns` frozen, as Excel writes them; nothing when none is.
fn panes_xml(p: &str, rows: u32, columns: u32) -> String {
    if rows == 0 && columns == 0 {
        return String::new();
    }
    let top_left = reference(rows + 1, columns + 1);
    let active = match (rows > 0, columns > 0) {
        (true, true) => "bottomRight",
        (true, false) => "bottomLeft",
        _ => "topRight",
    };
    let mut pane = format!("<{p}pane");
    if columns > 0 {
        pane.push_str(&format!(" xSplit=\"{columns}\""));
    }
    if rows > 0 {
        pane.push_str(&format!(" ySplit=\"{rows}\""));
    }
    pane.push_str(&format!(" topLeftCell=\"{top_left}\" activePane=\"{active}\" state=\"frozen\"/>"));
    if rows > 0 && columns > 0 {
        pane.push_str(&format!("<{p}selection pane=\"topRight\"/><{p}selection pane=\"bottomLeft\"/>"));
    }
    pane.push_str(&format!("<{p}selection pane=\"{active}\" activeCell=\"{top_left}\" sqref=\"{top_left}\"/>"));
    pane
}

fn views(xml: &str, seen: &Seen, layout: &Layout, splices: &mut Vec<Splice>) {
    let p = seen.prefix.as_str();
    let panes = layout.frozen.map(|(rows, columns)| panes_xml(p, rows, columns));
    let grid = layout.grid_lines.map(|show| (!show).then_some("0"));
    match &seen.view {
        None => {
            let mut view = format!("<{p}sheetView");
            if let Some(Some(value)) = grid {
                view.push_str(&format!(" showGridLines=\"{value}\""));
            }
            view.push_str(" workbookViewId=\"0\"");
            let element = match panes.as_deref() {
                Some(panes) if !panes.is_empty() => format!("<{p}sheetViews>{view}>{panes}</{p}sheetView></{p}sheetViews>"),
                _ => format!("<{p}sheetViews>{view}/></{p}sheetViews>"),
            };
            // a `<sheetViews>` without a view is replaced, else the element goes before the first element that follows it
            if let Some(empty) = seen.tops.iter().find(|t| t.local == "sheetViews") {
                splices.push(Splice { start: empty.start, end: empty.end, text: element });
            } else if let Some(next) = seen.tops.iter().find(|t| matches!(t.local.as_str(), "sheetFormatPr" | "cols" | "sheetData")) {
                splices.push(Splice { start: next.start, end: next.start, text: element });
            }
        }
        Some(view) => {
            let mut tag = xml[view.start..view.open_end].to_string();
            if let Some(value) = grid {
                tag = with_attribute(&tag, "showGridLines", value);
            }
            if panes.is_some() {
                // the scroll position of the first pane belongs to the panes that were there
                tag = with_attribute(&tag, "topLeftCell", None);
                for &(start, end) in &view.children {
                    splices.push(Splice { start, end, text: String::new() });
                }
            }
            let inside = panes.unwrap_or_default();
            if view.self_closing && !inside.is_empty() {
                let open = tag.strip_suffix("/>").unwrap_or(&tag).trim_end();
                tag = format!("{open}>{inside}</{p}sheetView>");
            } else {
                tag.push_str(&inside);
            }
            splices.push(Splice { start: view.start, end: view.open_end, text: tag });
        }
    }
}

fn merges_xml(p: &str, merges: &[Merge]) -> String {
    if merges.is_empty() {
        return String::new();
    }
    let mut out = format!("<{p}mergeCells count=\"{}\">", merges.len());
    for m in merges {
        out.push_str(&format!("<{p}mergeCell ref=\"{}:{}\"/>", reference(m.row, m.col), reference(m.last_row, m.last_col)));
    }
    out.push_str(&format!("</{p}mergeCells>"));
    out
}

/// The sheet part `xml` with the state of `layout` written into it.
///
/// # Errors
/// [`Unpatchable::Malformed`] when the part is no sheet this reads (no `sheetData`, a tag that is not closed).
pub(crate) fn apply(xml: &str, layout: &Layout) -> Result<String, Unpatchable> {
    let wants_rows = !layout.rows.is_empty() || !layout.hidden_rows.is_empty();
    let seen = read(xml, wants_rows)?;
    let p = seen.prefix.as_str();
    let data = seen.tops.iter().find(|t| t.local == "sheetData").ok_or_else(|| Unpatchable::Malformed("the sheet has no sheetData".into()))?;
    let mut splices: Vec<Splice> = Vec::new();
    // the views come first: where a sheet has no columns, both go before `<sheetData>`, in the order of the standard
    if layout.frozen.is_some() || layout.grid_lines.is_some() {
        views(xml, &seen, layout, &mut splices);
    }
    if let Some(color) = &layout.tab_color {
        tab_color(xml, &seen, color.as_deref(), &mut splices)?;
    }
    if !layout.columns.is_empty() {
        let text = columns_xml(p, &column_entries(&seen.cols, &layout.columns));
        match seen.tops.iter().find(|t| t.local == "cols") {
            Some(cols) => splices.push(Splice { start: cols.start, end: cols.end, text }),
            None => splices.push(Splice { start: data.start, end: data.start, text }),
        }
    }
    if wants_rows {
        rows(xml, &seen, data, layout, &mut splices);
    }
    if let Some(merges) = &layout.merges {
        let text = merges_xml(p, merges);
        match seen.tops.iter().find(|t| t.local == "mergeCells") {
            Some(old) => splices.push(Splice { start: old.start, end: old.end, text }),
            None if text.is_empty() => {}
            None => {
                let after = seen.tops.iter().filter(|t| t.start >= data.end).find(|t| AFTER_MERGES.contains(&t.local.as_str())).map(|t| t.start);
                let at = after.or(seen.root_close).ok_or_else(|| Unpatchable::Malformed("the sheet is not closed".into()))?;
                splices.push(Splice { start: at, end: at, text });
            }
        }
    }
    apply_splices(xml, &splices)
}

/// The colour of the tab: `<tabColor/>` is the first child of `<sheetPr>`, which is the first element of the sheet.
fn tab_color(xml: &str, seen: &Seen, color: Option<&str>, splices: &mut Vec<Splice>) -> Result<(), Unpatchable> {
    let p = seen.prefix.as_str();
    let element = match color {
        Some(color) => Some(format!("<{p}tabColor rgb=\"{}\"/>", argb(color)?)),
        None => None,
    };
    match (seen.tops.iter().find(|t| t.local == "sheetPr"), element) {
        (Some(pr), element) if pr.open_end == pr.end => {
            // `<sheetPr/>` with no children: it gets the colour as its child
            if let Some(element) = element {
                let open = xml[pr.start..pr.end].strip_suffix("/>").unwrap_or(&xml[pr.start..pr.end]).trim_end();
                splices.push(Splice { start: pr.start, end: pr.end, text: format!("{open}>{element}</{p}sheetPr>") });
            }
        }
        (Some(pr), element) => match (seen.tab_color, element) {
            (Some((start, end)), element) => splices.push(Splice { start, end, text: element.unwrap_or_default() }),
            (None, Some(element)) => splices.push(Splice { start: pr.open_end, end: pr.open_end, text: element }),
            (None, None) => {}
        },
        (None, Some(element)) => {
            let at = seen.root_open_end.ok_or_else(|| Unpatchable::Malformed("the sheet has no root element".into()))?;
            splices.push(Splice { start: at, end: at, text: format!("<{p}sheetPr>{element}</{p}sheetPr>") });
        }
        (None, None) => {}
    }
    Ok(())
}

/// The heights and the hidden state of rows: the start tag of a row that is there gets them, a row that is not there is added in its place.
fn rows(xml: &str, seen: &Seen, data: &Top, layout: &Layout, splices: &mut Vec<Splice>) {
    let p = seen.prefix.as_str();
    // the height and the hidden state each row gets; the last of two settings of one row wins
    let mut settings: BTreeMap<u32, (Option<f64>, Option<bool>)> = BTreeMap::new();
    for size in &layout.rows {
        settings.entry(size.row).or_default().0 = Some(size.height);
    }
    for state in &layout.hidden_rows {
        settings.entry(state.row).or_default().1 = Some(state.hidden);
    }
    let have: BTreeMap<u32, &RowAt> = seen.rows.iter().map(|r| (r.r, r)).collect();
    let mut tail = String::new();
    for (row, (height, hidden)) in settings {
        match have.get(&row) {
            Some(at) => {
                let old = &xml[at.start..at.open_end];
                let mut tag = old.to_string();
                if let Some(height) = height {
                    tag = with_attribute(&tag, "ht", Some(&number(height)));
                    tag = with_attribute(&tag, "customHeight", Some("1"));
                }
                match hidden {
                    Some(true) if !at.hidden => tag = with_attribute(&tag, "hidden", Some("1")),
                    Some(false) if at.hidden => tag = with_attribute(&tag, "hidden", None),
                    _ => {}
                }
                if tag != old {
                    splices.push(Splice { start: at.start, end: at.open_end, text: tag });
                }
            }
            None => {
                let mut element = format!("<{p}row r=\"{row}\"");
                if let Some(height) = height {
                    element.push_str(&format!(" ht=\"{}\" customHeight=\"1\"", quoted(&number(height))));
                }
                if hidden == Some(true) {
                    element.push_str(" hidden=\"1\"");
                }
                if height.is_none() && hidden != Some(true) {
                    continue;
                }
                element.push_str("/>");
                match have.range(row + 1..).next() {
                    Some((_, later)) => splices.push(Splice { start: later.start, end: later.start, text: element }),
                    None => tail.push_str(&element),
                }
            }
        }
    }
    if tail.is_empty() {
        return;
    }
    if data.open_end == data.end {
        // `<sheetData/>` becomes an element with rows
        let open = xml[data.start..data.open_end].strip_suffix("/>").unwrap_or(&xml[data.start..data.open_end]).trim_end().to_string();
        splices.push(Splice { start: data.start, end: data.end, text: format!("{open}>{tail}</{p}sheetData>") });
    } else {
        let close = xml[..data.end].rfind("</").unwrap_or(data.end);
        splices.push(Splice { start: close, end: close, text: tail });
    }
}

#[cfg(test)]
#[path = "xlsx_layout_test.rs"]
mod xlsx_layout_test;

#[cfg(test)]
#[path = "xlsx_layout_tab_test.rs"]
mod xlsx_layout_tab_test;

#[cfg(test)]
#[path = "xlsx_layout_hidden_test.rs"]
mod xlsx_layout_hidden_test;
