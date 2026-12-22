//! A changed table written into the table of a Word file.
//!
//! The editor has a table as rows of texts. The file has widths, borders, merged cells, shading, and paragraphs with runs in every cell.
//! [`change`] finds which rows and columns are the old ones, and changes the text of a cell only where it is another text. A new row is
//! made like the row above it, a new column like the column beside it.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::{
    docx::Table,
    docx_keep::change_lines,
    docx_read::{places_of, MAX_SPAN},
    keep_diff::{likeness, script, Ids, Op},
    keep_parts::Parts,
    text_patch::Unpatchable,
    wml::{self, children_of, element_of, put, Children, Flow, Para, Tree},
    xlsx_patch::{escape, Kind},
};

/// The most old rows times new rows that are compared with each other.
const MAX_PAIRS: usize = 250_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Merge {
    No,
    /// The first of cells that are one downwards.
    Restart,
    /// One of the cells below it.
    Continue,
}

struct Cell {
    start: usize,
    end: usize,
    /// How many columns of the file's grid it covers.
    span: usize,
    /// How many columns of the editor it covers: a cell that goes on from above as many as that one, whatever it says itself.
    covers: usize,
    merge: Merge,
    /// The first column it covers, as the editor counts; `None` for a cell the editor has no column for (a tracked deletion).
    at: Option<usize>,
}

struct Row {
    start: usize,
    end: usize,
    cells: Vec<Cell>,
    /// How many columns the editor shows of it.
    width: usize,
}

static WRAPPERS: [&str; 5] = ["sdt", "sdtContent", "customXml", "ins", "moveTo"];

/// The children `local` of the element `at`, also inside content controls and insertions.
fn inside(tree: &Tree<'_>, at: usize, local: &str, depth: usize, out: &mut Vec<usize>) {
    if depth > 16 {
        return;
    }
    for c in tree.children(at) {
        let name = tree.local(c);
        if name == local {
            out.push(c);
        } else if WRAPPERS.contains(&name) {
            inside(tree, c, local, depth + 1, out);
        }
    }
}

/// A piece of the content of a table or a row.
enum Piece<'a> {
    /// What stands between rows or cells: a bookmark, a space.
    Text(&'a str),
    /// The start of a content control or an insertion around rows or cells: which one, and everything before its content.
    Open(usize, &'a str),
    Close(usize, &'a str),
    /// A row or a cell, by its number.
    Item(usize),
}

/// The content of the element `at` from the byte `from` on, cut at its rows or cells (`local`) and at the wrappers around them.
fn pieces<'a>(tree: &Tree<'a>, at: usize, from: usize, local: &str) -> Vec<Piece<'a>> {
    struct Walk<'t, 'a> {
        tree: &'t Tree<'a>,
        local: &'t str,
        out: Vec<Piece<'a>>,
        items: usize,
        wraps: usize,
    }
    impl Walk<'_, '_> {
        fn go(&mut self, at: usize, from: usize, depth: usize) {
            let xml = self.tree.xml;
            let to = self.tree.span(at).0 + self.tree.outer(at).rfind("</").unwrap_or(0);
            let mut cursor = from;
            for c in self.tree.children(at) {
                let (start, end) = self.tree.span(c);
                if start < cursor {
                    continue;
                }
                let name = self.tree.local(c);
                let mut found = Vec::new();
                if name != self.local && WRAPPERS.contains(&name) {
                    inside(self.tree, c, self.local, depth + 1, &mut found);
                }
                if name != self.local && found.is_empty() {
                    continue;
                }
                if cursor < start {
                    self.out.push(Piece::Text(&xml[cursor..start]));
                }
                cursor = end;
                if name == self.local {
                    self.out.push(Piece::Item(self.items));
                    self.items += 1;
                    continue;
                }
                let holder = if name == "sdt" { self.tree.child(c, "sdtContent").unwrap_or(c) } else { c };
                // the properties of the wrapper belong to its start
                let first = self.tree.children(holder).into_iter().find(|&x| !matches!(self.tree.local(x), "customXmlPr" | "sdtPr" | "sdtEndPr"));
                let content = first.map_or(self.tree.tags[holder].end, |x| self.tree.span(x).0);
                let close = self.tree.span(holder).0 + self.tree.outer(holder).rfind("</").unwrap_or(0);
                let id = self.wraps;
                self.wraps += 1;
                self.out.push(Piece::Open(id, &xml[start..content]));
                self.go(holder, content, depth + 1);
                self.out.push(Piece::Close(id, &xml[close..end]));
            }
            if cursor < to {
                self.out.push(Piece::Text(&xml[cursor..to]));
            }
        }
    }
    let mut walk = Walk { tree, local, out: Vec::new(), items: 0, wraps: 0 };
    walk.go(at, from, 0);
    walk.out
}

/// What is written of the rows of a table or the cells of a row.
#[derive(Default)]
struct Written {
    /// The old ones that stay at their place, and whether they have another text now.
    here: HashMap<usize, (String, bool)>,
    /// The new and the moved ones behind each old one that stays (`None`: before all of them).
    after: HashMap<Option<usize>, Vec<String>>,
}

/// Puts the rows or cells back between the pieces. A wrapper whose rows are all gone goes with them; new ones stand outside of wrappers, unless
/// both their neighbours are inside. A wrapper around a changed text holds that text from now on.
fn arrange(pieces: &[Piece<'_>], mut written: Written) -> String {
    let mut full: HashSet<usize> = HashSet::new();
    let mut touched: HashSet<usize> = HashSet::new();
    let mut open: Vec<usize> = Vec::new();
    for piece in pieces {
        match piece {
            Piece::Open(id, _) => open.push(*id),
            Piece::Close(..) => {
                open.pop();
            }
            Piece::Item(n) => {
                if let Some((_, changed)) = written.here.get(n) {
                    full.extend(&open);
                    if *changed {
                        touched.extend(&open);
                    }
                }
            }
            Piece::Text(_) => {}
        }
    }
    let kept: Vec<&Piece<'_>> = pieces
        .iter()
        .filter(|p| match p {
            Piece::Open(id, _) | Piece::Close(id, _) => full.contains(id),
            Piece::Item(n) => written.here.contains_key(n),
            Piece::Text(_) => true,
        })
        .collect();
    // the best place for what is new behind the piece `from`: the first one that is in the fewest wrappers
    let place = |from: usize| -> usize {
        let (mut best, mut least, mut level) = (from, 0i32, 0i32);
        for (n, piece) in kept.iter().enumerate().skip(from) {
            match piece {
                Piece::Item(_) => break,
                Piece::Open(..) => level += 1,
                Piece::Close(..) => level -= 1,
                Piece::Text(_) => {}
            }
            if level < least {
                (best, least) = (n + 1, level);
            }
        }
        best
    };
    let mut fresh: HashMap<usize, Vec<String>> = HashMap::new();
    if let Some(list) = written.after.remove(&None) {
        fresh.entry(place(0)).or_default().extend(list);
    }
    for (n, piece) in kept.iter().enumerate() {
        if let Piece::Item(item) = piece {
            if let Some(list) = written.after.remove(&Some(*item)) {
                fresh.entry(place(n + 1)).or_default().extend(list);
            }
        }
    }
    let mut out = String::new();
    for n in 0..=kept.len() {
        out.extend(fresh.remove(&n).into_iter().flatten());
        match kept.get(n) {
            Some(Piece::Text(text) | Piece::Close(_, text)) => out.push_str(text),
            Some(Piece::Open(id, text)) => out.push_str(&if touched.contains(id) { wml::unbound(text) } else { (*text).to_string() }),
            Some(Piece::Item(item)) => out.push_str(written.here.get(item).map_or("", |(text, _)| text.as_str())),
            None => {}
        }
    }
    out
}

fn rows_of(tree: &Tree<'_>) -> Result<Vec<Row>, Unpatchable> {
    let root = tree.roots().first().copied().filter(|&r| tree.local(r) == "tbl").ok_or(Unpatchable::NoMain)?;
    let mut found = Vec::new();
    inside(tree, root, "tr", 0, &mut found);
    let mut rows: Vec<Row> = Vec::new();
    // the place of every cell in the grid, as the reader counts it
    let mut grid: Vec<Vec<usize>> = Vec::new();
    let mut gone: Vec<Vec<bool>> = Vec::new();
    for r in found {
        let mut list = Vec::new();
        inside(tree, r, "tc", 0, &mut list);
        let (start, end) = tree.span(r);
        let mut row = Row { start, end, cells: Vec::new(), width: 0 };
        let (mut places, mut deleted, mut column) = (Vec::new(), Vec::new(), 0usize);
        for c in list {
            let pr = tree.child(c, "tcPr");
            let of = |name: &str| pr.and_then(|p| tree.child(p, name));
            let span = of("gridSpan").and_then(|g| tree.attr(g, "val")).and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).clamp(1, MAX_SPAN);
            let merge = match of("vMerge").map(|m| tree.attr(m, "val")) {
                None => Merge::No,
                Some(Some(v)) if v == "restart" => Merge::Restart,
                Some(_) => Merge::Continue,
            };
            let (start, end) = tree.span(c);
            row.cells.push(Cell { start, end, span, covers: span, merge, at: None });
            places.push(column);
            deleted.push(of("cellDel").is_some());
            column += span;
        }
        rows.push(row);
        grid.push(places);
        gone.push(deleted);
    }
    // the cells that go on from each cell downwards
    let below = |r: usize, n: usize| -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        if rows[r].cells[n].merge != Merge::Restart {
            return out;
        }
        for next in r + 1..rows.len() {
            match grid[next].iter().position(|g| *g == grid[r][n]).filter(|&x| rows[next].cells[x].merge == Merge::Continue) {
                Some(x) => out.push((next, x)),
                None => break,
            }
        }
        out
    };
    // the cells the editor has a text for, and the columns it puts them in
    let shown: Vec<Vec<usize>> = rows.iter().zip(&gone).map(|(row, gone)| (0..row.cells.len()).filter(|&n| row.cells[n].merge != Merge::Continue && !gone[n]).collect()).collect();
    let sizes: Vec<Vec<(usize, usize)>> = shown.iter().enumerate().map(|(r, list)| list.iter().map(|&n| (rows[r].cells[n].span, 1 + below(r, n).len())).collect()).collect();
    let places = places_of(&sizes);
    let mut at: Vec<((usize, usize), usize)> = Vec::new();
    let mut wide: Vec<((usize, usize), usize)> = Vec::new();
    for (r, place) in places.iter().enumerate() {
        at.extend(place.first.iter().zip(&shown[r]).map(|(column, n)| ((r, *n), *column)));
        for (column, (from, number)) in &place.above {
            let cell = below(*from, shown[*from][*number]).into_iter().find(|(row, _)| *row == r);
            at.extend(cell.map(|c| (c, *column)));
            if let Some((row, n)) = cell {
                wide.push(((row, n), rows[*from].cells[shown[*from][*number]].span));
            }
        }
    }
    for ((r, n), covers) in wide {
        rows[r].cells[n].covers = covers;
    }
    for ((r, n), column) in at {
        rows[r].cells[n].at = Some(column);
    }
    for (row, place) in rows.iter_mut().zip(places) {
        row.width = place.width;
    }
    Ok(rows)
}

/// The flow of a cell, without its properties.
fn cell_flow(xml: &str) -> Result<Flow, Unpatchable> {
    let mut flow = wml::flow(xml, "tc")?;
    let tree = Tree::parse(xml)?;
    if let Some(pr) = tree.roots().first().and_then(|&r| tree.child(r, "tcPr")) {
        flow.start = tree.span(pr).1;
    }
    Ok(flow)
}

/// The text of a cell: its paragraphs, one line each. Tables in it are not shown.
fn cell_text(xml: &str) -> Result<String, Unpatchable> {
    let flow = cell_flow(xml)?;
    let mut lines = Vec::new();
    for unit in flow.units.iter().filter(|u| u.is_paragraph()) {
        lines.push(Para::parse(&xml[unit.start..unit.end])?.whole().text.into_iter().collect::<String>());
    }
    Ok(lines.join("\n"))
}

/// The text of a table, cell after cell: for finding it again.
pub(crate) fn text_of(xml: &str) -> Result<String, Unpatchable> {
    let tree = Tree::parse(xml)?;
    let mut out = Vec::new();
    for row in rows_of(&tree)? {
        for cell in row.cells.iter().filter(|c| c.at.is_some() && c.merge != Merge::Continue) {
            out.push(cell_text(&xml[cell.start..cell.end])?);
        }
    }
    Ok(out.join("\n"))
}

fn cell_of(rows: &[Vec<String>], r: usize, c: usize) -> &str {
    rows.get(r).and_then(|row| row.get(c)).map_or("", String::as_str)
}

/// Which old column each new column is, when columns were added or removed side by side.
fn columns(old: &[Vec<String>], new: &[Vec<String>], from: usize, to: usize) -> Vec<Option<usize>> {
    let few = from.min(to);
    let many = from.abs_diff(to);
    let map = |p: usize| -> Vec<Option<usize>> {
        (0..to).map(|c| if c < p { Some(c) } else if to >= from { c.checked_sub(p + many).map(|rest| p + rest) } else { Some(c + many) }).collect()
    };
    let score = |p: usize| -> usize {
        let map = map(p);
        let same = |o: usize, n: usize| map.iter().enumerate().filter(|(c, m)| m.is_some_and(|m| cell_of(old, o, m) == cell_of(new, n, *c))).count();
        let height = old.len().min(new.len());
        // the rows from the top, and from the bottom when rows changed too
        (0..height).map(|r| same(r, r) + if old.len() == new.len() { 0 } else { same(old.len() - 1 - r, new.len() - 1 - r) }).sum()
    };
    let best = (0..=few).max_by_key(|&p| score(p)).unwrap_or(few);
    map(best)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    Old(usize),
    /// An old row that stood elsewhere.
    Moved(usize),
    New,
}

/// Which old row each new row is.
fn row_sources(old: &[Vec<String>], new: &[Vec<String>], free: impl Fn(usize) -> bool) -> Vec<Source> {
    let mut ids = Ids::default();
    let key = |row: &Vec<String>| row.join("\u{1}");
    let a: Vec<u32> = old.iter().map(|r| ids.of(&key(r))).collect();
    let b: Vec<u32> = new.iter().map(|r| ids.of(&key(r))).collect();
    let mut out = vec![Source::New; new.len()];
    let mut rest: Vec<(Vec<usize>, Vec<usize>)> = vec![(Vec::new(), Vec::new())];
    for op in script(&a, &b) {
        let last = rest.len() - 1;
        match op {
            Op::Keep(i, k) => {
                out[k] = Source::Old(i);
                rest.push((Vec::new(), Vec::new()));
            }
            Op::Del(i) => rest[last].0.push(i),
            Op::Ins(k) => rest[last].1.push(k),
        }
    }
    // a row that is gone here and stands there
    let mut gone: HashMap<String, VecDeque<usize>> = HashMap::new();
    for &i in rest.iter().flat_map(|(o, _)| o).filter(|&&i| free(i) && old[i].iter().any(|c| !c.trim().is_empty())) {
        gone.entry(key(&old[i])).or_default().push_back(i);
    }
    let mut taken = HashSet::new();
    for (_, news) in &mut rest {
        news.retain(|&k| match gone.get_mut(&key(&new[k])).and_then(VecDeque::pop_front) {
            Some(i) => {
                out[k] = Source::Moved(i);
                taken.insert(i);
                false
            }
            None => true,
        });
    }
    for (olds, news) in &mut rest {
        olds.retain(|i| !taken.contains(i));
        for (i, k) in pairs(old, new, olds, news) {
            out[k] = Source::Old(i);
            taken.insert(i);
        }
    }
    // a row that was moved and changed
    let left: Vec<usize> = rest.iter().flat_map(|(o, _)| o).copied().filter(|i| !taken.contains(i) && free(*i)).collect();
    let fresh: Vec<usize> = (0..new.len()).filter(|&k| out[k] == Source::New).collect();
    if left.len().saturating_mul(fresh.len()) <= MAX_PAIRS {
        for k in fresh {
            let alike = |i: usize| likeness(&old[i].join(" "), &new[k].join(" "));
            let best = left.iter().copied().filter(|i| !taken.contains(i)).map(|i| (i, alike(i))).filter(|(_, score)| *score >= 0.5).max_by(|x, y| x.1.total_cmp(&y.1));
            if let Some((i, _)) = best {
                out[k] = Source::Moved(i);
                taken.insert(i);
            }
        }
    }
    out
}

/// The changed rows of one stretch, each old one with the new one it is most like, in their order.
fn pairs(old: &[Vec<String>], new: &[Vec<String>], olds: &[usize], news: &[usize]) -> Vec<(usize, usize)> {
    if olds.len() == news.len() || olds.len().saturating_mul(news.len()) > MAX_PAIRS {
        return olds.iter().copied().zip(news.iter().copied()).collect();
    }
    let (n, m) = (olds.len(), news.len());
    let score = |i: usize, k: usize| {
        let (x, y) = (&old[olds[i]], &new[news[k]]);
        let same = x.iter().zip(y).filter(|(a, b)| a == b && !a.trim().is_empty()).count();
        0.05 + same as f64 + likeness(&x.join(" "), &y.join(" "))
    };
    let mut best = vec![vec![0.0f64; m + 1]; n + 1];
    for i in 1..=n {
        for k in 1..=m {
            best[i][k] = best[i - 1][k].max(best[i][k - 1]).max(best[i - 1][k - 1] + score(i - 1, k - 1));
        }
    }
    let (mut i, mut k, mut out) = (n, m, Vec::new());
    while i > 0 && k > 0 {
        if (best[i][k] - (best[i - 1][k - 1] + score(i - 1, k - 1))).abs() < 1e-9 {
            out.push((olds[i - 1], news[k - 1]));
            i -= 1;
            k -= 1;
        } else if (best[i][k] - best[i - 1][k]).abs() < 1e-9 {
            i -= 1;
        } else {
            k -= 1;
        }
    }
    out.reverse();
    out
}

static TCPR_ORDER: [&str; 17] = [
    "cnfStyle", "tcW", "gridSpan", "hMerge", "vMerge", "tcBorders", "shd", "noWrap", "tcMar", "textDirection", "tcFitText", "vAlign", "hideMark", "headers", "cellIns", "cellDel", "tcPrChange",
];

struct Change<'a, 'p, 'o> {
    xml: &'a str,
    prefix: String,
    rows: Vec<Row>,
    old: &'a [Vec<String>],
    new: &'a [Vec<String>],
    /// The old column of each new one.
    map: Vec<Option<usize>>,
    parts: &'p mut Parts<'o>,
    root: &'a str,
}

/// The table `xml` of the file, which the editor showed as `old`, with the rows and texts of `new`.
pub(crate) fn change(xml: &str, old: &Table, new: &Table, parts: &mut Parts<'_>, root: &str) -> Result<String, Unpatchable> {
    let tree = Tree::parse(xml)?;
    let rows = rows_of(&tree)?;
    // Markdown reads no empty head row: a head with a logo alone is there, though the document that was opened again has it not
    let shows = |row: &Row| row.cells.iter().filter(|c| c.at.is_some()).any(|c| cell_text(&xml[c.start..c.end]).is_ok_and(|t| !t.trim().is_empty()));
    let (mut old, mut new) = (old.clone(), new.clone());
    if rows.len() == old.rows.len() + 1 && !shows(&rows[0]) {
        for table in [&mut old, &mut new] {
            let width = table.rows.iter().map(Vec::len).max().unwrap_or(0);
            table.rows.insert(0, vec![String::new(); width]);
        }
    }
    let (old, new) = (&old, &new);
    // a short row may have empty cells at its end in the editor: they are no cells of the file
    let fits = |r: &Row, o: &[String]| r.width <= o.len() && o[r.width..].iter().all(|c| c.trim().is_empty());
    if rows.is_empty() || new.rows.is_empty() || rows.len() != old.rows.len() || rows.iter().zip(&old.rows).any(|(r, o)| !fits(r, o)) {
        return Err(Unpatchable::Moved("the table of the file has other rows".into()));
    }
    let table = tree.roots()[0];
    let prefix = tree.tags[table].name.strip_suffix("tbl").unwrap_or_default().to_string();
    let wide = |rows: &[Vec<String>]| rows.iter().map(Vec::len).max().unwrap_or(0);
    let (from, to) = (wide(&old.rows), wide(&new.rows));
    let map: Vec<Option<usize>> = if from == to { (0..to).map(Some).collect() } else { columns(&old.rows, &new.rows, from, to) };
    // the rows in the new columns, without what is new in them
    let before: Vec<Vec<String>> = old.rows.iter().map(|r| map.iter().map(|m| m.and_then(|m| r.get(m)).cloned().unwrap_or_default()).collect()).collect();
    let after: Vec<Vec<String>> = new.rows.iter().map(|r| map.iter().enumerate().map(|(c, m)| if m.is_some() { r.get(c).cloned().unwrap_or_default() } else { String::new() }).collect()).collect();
    let sources = row_sources(&before, &after, |i| rows[i].cells.iter().all(|c| c.merge == Merge::No));
    let grid = grid(&tree, table, from, &map, &prefix);
    let mut job = Change { xml, prefix, rows, old: &old.rows, new: &new.rows, map, parts, root };
    let mut text = job.write(&sources)?;
    if let Some((start, end, new_grid)) = grid {
        text.replace_range(start..end, &new_grid);
    }
    if old.header != new.header {
        text = headed(&text, new.header)?;
    }
    Ok(text)
}

/// The grid of the table with the new columns: its place before the first row, and its new text.
fn grid(tree: &Tree<'_>, table: usize, from: usize, map: &[Option<usize>], prefix: &str) -> Option<(usize, usize, String)> {
    let grid = tree.child(table, "tblGrid")?;
    let columns: Vec<&str> = tree.children(grid).into_iter().filter(|&c| tree.local(c) == "gridCol").map(|c| tree.outer(c)).collect();
    if columns.len() != from || (map.len() == from && map.iter().enumerate().all(|(c, m)| *m == Some(c))) || columns.is_empty() {
        return None;
    }
    let mut last = map.iter().flatten().next().copied().unwrap_or(0);
    let mut inner = String::new();
    for m in map {
        last = m.unwrap_or(last);
        inner.push_str(columns.get(last).copied().unwrap_or_default());
    }
    let (start, end) = tree.span(grid);
    Some((start, end, format!("<{prefix}tblGrid>{inner}</{prefix}tblGrid>")))
}

/// Says of the first row whether it is the head of the table.
fn headed(xml: &str, header: bool) -> Result<String, Unpatchable> {
    let tree = Tree::parse(xml)?;
    let mut rows = Vec::new();
    inside(&tree, tree.roots()[0], "tr", 0, &mut rows);
    let Some(&row) = rows.first() else { return Ok(xml.to_string()) };
    let p = tree.tags[row].name.strip_suffix("tr").unwrap_or_default().to_string();
    let mut children: Children = match tree.child(row, "trPr") {
        Some(pr) => children_of(tree.outer(pr))?,
        None => Vec::new(),
    };
    children.retain(|(n, _)| n != "tblHeader");
    if header {
        children.insert(0, ("tblHeader".into(), format!("<{p}tblHeader/>")));
    }
    let text = element_of(&p, "trPr", &children);
    let (start, end) = match tree.child(row, "trPr") {
        Some(pr) => tree.span(pr),
        None => {
            let at = tree.child(row, "tblPrEx").map_or(tree.tags[row].end, |e| tree.span(e).1);
            (at, at)
        }
    };
    Ok(format!("{}{text}{}", &xml[..start], &xml[end..]))
}

impl Change<'_, '_, '_> {
    fn write(&mut self, sources: &[Source]) -> Result<String, Unpatchable> {
        let tree = Tree::parse(self.xml)?;
        let table = tree.roots()[0];
        // the properties and the grid stand before everything else
        let from = tree.children(table).into_iter().filter(|&c| matches!(tree.local(c), "tblPr" | "tblGrid")).map(|c| tree.span(c).1).max().unwrap_or(tree.tags[table].end);
        let pieces = pieces(&tree, table, from, "tr");
        let mut written = Written::default();
        // the columns in which a cell of the last row goes on downwards
        let mut open: HashSet<usize> = HashSet::new();
        let mut last: Option<usize> = None;
        for (n, source) in sources.iter().enumerate() {
            let (text, changed) = match *source {
                Source::Old(r) | Source::Moved(r) => self.row(r, n, &mut open)?,
                Source::New => (self.new_row(sources, n, &mut open)?, true),
            };
            match *source {
                Source::Old(r) if last.is_none_or(|l| r > l) => {
                    written.here.insert(r, (text, changed));
                    last = Some(r);
                }
                _ => written.after.entry(last).or_default().push(text),
            }
        }
        let end = self.xml.rfind("</").unwrap_or(self.xml.len());
        Ok(format!("{}{}{}", &self.xml[..from], arrange(&pieces, written), &self.xml[end..]))
    }

    /// The new columns that the columns `at` to `at + span` of an old row are now.
    fn covered(&self, at: usize, span: usize) -> Vec<usize> {
        let old: Vec<usize> = (0..self.map.len()).filter(|&c| self.map[c].is_some_and(|m| (at..at + span).contains(&m))).collect();
        match (old.first(), old.last()) {
            // a column that was put into the middle of a wide cell makes it wider
            (Some(&a), Some(&b)) => (a..=b).collect(),
            _ => old,
        }
    }

    /// The columns `list` of the new row `n`, cut before every column but the first that has a text.
    fn parts_of(&self, n: usize, list: &[usize]) -> Vec<Vec<usize>> {
        let mut out: Vec<Vec<usize>> = Vec::new();
        for &c in list {
            match out.last_mut() {
                Some(last) if cell_of(self.new, n, c).trim().is_empty() => last.push(c),
                _ => out.push(vec![c]),
            }
        }
        out
    }

    /// The texts of the new row `n` in the columns `list`, as the text of one cell.
    fn text(&self, n: usize, list: &[usize]) -> String {
        let first = list.first().map_or("", |&c| cell_of(self.new, n, c));
        let mut out = first.to_string();
        for extra in list.iter().skip(1).map(|&c| cell_of(self.new, n, c)).filter(|t| !t.is_empty()) {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(extra);
        }
        out
    }

    /// The old row `r` as the new row `n`, and whether anything in it is another text.
    fn row(&mut self, r: usize, n: usize, open: &mut HashSet<usize>) -> Result<(String, bool), Unpatchable> {
        let xml = &self.xml[self.rows[r].start..self.rows[r].end];
        let tree = Tree::parse(xml)?;
        let row = tree.roots()[0];
        let from = tree.children(row).into_iter().filter(|&c| matches!(tree.local(c), "trPr" | "tblPrEx")).map(|c| tree.span(c).1).max().unwrap_or(tree.tags[row].end);
        let mut written = Written::default();
        let mut now: HashSet<usize> = HashSet::new();
        let mut any = false;
        // the columns that have a cell
        let mut done: HashSet<usize> = HashSet::new();
        // the first column of each cell that stays, for the new ones beside them
        let mut stays: Vec<(usize, usize)> = Vec::new();
        for c in 0..self.rows[r].cells.len() {
            let (start, end, span, covers, merge, at) = {
                let cell = &self.rows[r].cells[c];
                (cell.start, cell.end, cell.span, cell.covers, cell.merge, cell.at)
            };
            let cell = &self.xml[start..end];
            // a cell the editor has no column for stays
            let Some(column) = at else {
                written.here.insert(c, (cell.to_string(), false));
                continue;
            };
            // text in a column that a wide cell covered makes a cell of its own there
            let mut parts = self.parts_of(n, &self.covered(column, covers));
            if parts.is_empty() {
                any = true;
                continue;
            }
            let columns = parts.remove(0);
            let first = columns[0];
            let text = self.text(n, &columns);
            let had = if merge == Merge::Continue { String::new() } else { cell_of(self.old, r, column).to_string() };
            let goes_on = open.contains(&first);
            let becomes = match merge {
                Merge::Continue if text.is_empty() && goes_on => Merge::Continue,
                // typed into, or the cell it went on from is gone
                Merge::Continue if text.is_empty() => Merge::Restart,
                Merge::Continue => Merge::No,
                other => other,
            };
            if becomes != Merge::No {
                now.insert(first);
            }
            let changed = text != had;
            let mut new = if changed { self.retext(cell, if merge == Merge::Continue { None } else { Some(&had) }, &text)? } else { cell.to_string() };
            if becomes != merge || columns.len() != covers {
                new = shaped(&new, (span + columns.len()).saturating_sub(covers).max(1), becomes)?;
            }
            any |= changed;
            done.extend(columns);
            written.here.insert(c, (new, changed));
            stays.push((first, c));
            for part in parts {
                any = true;
                let text = self.text(n, &part);
                let copy = self.copy_cell(start, end, &text, Some((part.len(), Merge::No)))?;
                done.extend(part);
                written.after.entry(Some(c)).or_default().push(copy);
            }
        }
        // new columns, and text behind the end of a short row
        let short = self.rows[r].width;
        for column in 0..self.new.get(n).map_or(0, Vec::len) {
            let text = cell_of(self.new, n, column).to_string();
            let is_new = self.map[column].is_none_or(|m| m < short);
            if done.contains(&column) || (!is_new && text.trim().is_empty()) {
                continue;
            }
            any = true;
            let beside = stays.iter().filter(|(first, _)| *first < column).max().map(|x| x.1);
            let model = beside.or_else(|| stays.first().map(|x| x.1)).unwrap_or(0);
            if let Some((start, end)) = self.rows[r].cells.get(model).map(|c| (c.start, c.end)) {
                let copy = self.copy_cell(start, end, &text, None)?;
                written.after.entry(beside).or_default().push(copy);
            }
        }
        // a row has a cell
        if written.here.is_empty() && written.after.is_empty() {
            if let Some((start, end)) = self.rows[r].cells.first().map(|c| (c.start, c.end)) {
                let copy = self.copy_cell(start, end, "", None)?;
                written.after.entry(None).or_default().push(copy);
            }
        }
        *open = now;
        let pieces = pieces(&tree, row, from, "tc");
        let end = xml.rfind("</").unwrap_or(xml.len());
        Ok((format!("{}{}{}", &xml[..from], arrange(&pieces, written), &xml[end..]), any))
    }

    /// A row that is new, made like the row above it, or below it when that is the head.
    fn new_row(&mut self, sources: &[Source], n: usize, open: &mut HashSet<usize>) -> Result<String, Unpatchable> {
        let old_at = |i: usize| match sources[i] {
            Source::Old(r) | Source::Moved(r) => Some(r),
            Source::New => None,
        };
        let above = (0..n).rev().find_map(old_at);
        let below = (n + 1..sources.len()).find_map(old_at);
        let next = match (above, below) {
            (Some(0), Some(b)) => b,
            (Some(a), _) => a,
            (None, Some(b)) => b,
            (None, None) => 0,
        };
        // the nearest row without wide cells, and the head only when there is no other
        let simple = |r: &usize| self.rows[*r].cells.iter().all(|c| c.span == 1);
        let model = (0..self.rows.len()).filter(simple).min_by_key(|&r| (r == 0 && next != 0, r.abs_diff(next))).filter(|&r| r != 0 || next == 0).unwrap_or(next);
        let xml = &self.xml[self.rows[model].start..self.rows[model].end];
        let tree = Tree::parse(xml)?;
        let root = tree.roots()[0];
        let p = self.prefix.clone();
        let mut pr: Children = match tree.child(root, "trPr") {
            Some(pr) => children_of(tree.outer(pr))?,
            None => Vec::new(),
        };
        pr.retain(|(name, _)| !matches!(name.as_str(), "tblHeader" | "ins" | "del" | "trPrChange" | "cnfStyle"));
        let mut out = wml::without_ids(&wml::opened(tree.start_tag(root)));
        if let Some(ex) = tree.child(root, "tblPrEx") {
            out.push_str(tree.outer(ex));
        }
        out.push_str(&element_of(&p, "trPr", &pr));
        let mut now = HashSet::new();
        let mut written = 0;
        let width = self.new.get(n).map_or(0, Vec::len).max(1);
        // in the order of the columns, which is not always the order of the file
        let mut order: Vec<(usize, usize)> = self.rows[model].cells.iter().enumerate().filter_map(|(c, cell)| Some((cell.at?, c))).collect();
        order.sort_unstable();
        for (column, c) in order {
            let (start, end, span) = {
                let cell = &self.rows[model].cells[c];
                (cell.start, cell.end, cell.covers)
            };
            let columns = self.covered(column, span);
            let Some(&first) = columns.first() else { continue };
            while written < first {
                let text = cell_of(self.new, n, written).to_string();
                out.push_str(&self.copy_cell(start, end, &text, None)?);
                written += 1;
            }
            let mut parts = self.parts_of(n, &columns);
            let columns = if parts.is_empty() { columns } else { parts.remove(0) };
            let text = self.text(n, &columns);
            // in the middle of cells that are one downwards
            let through = text.is_empty() && open.contains(&first) && below.is_some_and(|b| self.rows[b].cells.iter().any(|x| x.at == Some(column) && x.merge == Merge::Continue));
            if through {
                now.insert(first);
            }
            out.push_str(&self.copy_cell(start, end, &text, Some((columns.len(), if through { Merge::Continue } else { Merge::No })))?);
            written = columns.last().map_or(written, |c| c + 1);
            for part in parts {
                let text = self.text(n, &part);
                out.push_str(&self.copy_cell(start, end, &text, Some((part.len(), Merge::No)))?);
                written = part.last().map_or(written, |c| c + 1);
            }
        }
        if let Some((start, end)) = self.rows[model].cells.last().map(|c| (c.start, c.end)) {
            while written < width {
                let text = cell_of(self.new, n, written).to_string();
                out.push_str(&self.copy_cell(start, end, &text, None)?);
                written += 1;
            }
        }
        if !out.contains(&format!("</{p}tc>")) {
            out.push_str(&format!("<{p}tc><{p}p></{p}p></{p}tc>"));
        }
        out.push_str(&format!("</{p}tr>"));
        *open = now;
        Ok(out)
    }

    /// A new cell that looks like the cell at `start`.
    fn copy_cell(&self, start: usize, end: usize, text: &str, shape: Option<(usize, Merge)>) -> Result<String, Unpatchable> {
        let xml = &self.xml[start..end];
        let tree = Tree::parse(xml)?;
        let root = tree.roots()[0];
        let p = &self.prefix;
        let mut pr: Children = match tree.child(root, "tcPr") {
            Some(pr) => children_of(tree.outer(pr))?,
            None => Vec::new(),
        };
        pr.retain(|(n, _)| !matches!(n.as_str(), "gridSpan" | "vMerge" | "hMerge" | "cellIns" | "cellDel" | "tcPrChange" | "cnfStyle"));
        let flow = cell_flow(xml)?;
        let paragraph = match flow.units.iter().find(|u| u.is_paragraph()) {
            Some(u) => like_paragraph(&xml[u.start..u.end], text, p)?,
            None => lines(text, "", "", p),
        };
        let cell = format!("<{p}tc>{}{paragraph}</{p}tc>", element_of(p, "tcPr", &pr));
        match shape {
            Some((span, merge)) => shaped(&cell, span, merge),
            None => Ok(cell),
        }
    }

    /// The cell with another text.
    fn retext(&mut self, cell: &str, had: Option<&str>, text: &str) -> Result<String, Unpatchable> {
        let flow = cell_flow(cell)?;
        if let Some(had) = had {
            let content = change_lines(cell, &flow, had, text, self.parts, self.root)?;
            return Ok(format!("{}{content}{}", &cell[..flow.start], &cell[flow.end..]));
        }
        // the hidden part of a merged cell gets a text of its own
        let p = self.prefix.clone();
        let paragraph = match flow.units.iter().find(|u| u.is_paragraph()) {
            Some(u) => like_paragraph(&cell[u.start..u.end], text, &p)?,
            None => lines(text, "", "", &p),
        };
        Ok(format!("{}{paragraph}{}", &cell[..flow.start], &cell[flow.end..]))
    }
}

/// Paragraphs with the lines of `text` that look like the paragraph `xml`.
fn like_paragraph(xml: &str, text: &str, prefix: &str) -> Result<String, Unpatchable> {
    let para = Para::parse(xml)?;
    let mut ppr = children_of(para.ppr.unwrap_or_default())?;
    ppr.retain(|(n, _)| !matches!(n.as_str(), "sectPr" | "pPrChange" | "pageBreakBefore" | "cnfStyle"));
    let marks: Children = ppr.iter().find(|(n, _)| n == "rPr").map(|(_, x)| children_of(x)).transpose()?.unwrap_or_default();
    let mut marks: Children = marks.into_iter().filter(|(n, _)| !matches!(n.as_str(), "ins" | "del" | "moveFrom" | "moveTo" | "rPrChange")).collect();
    if let Some(at) = ppr.iter().position(|(n, _)| n == "rPr") {
        ppr[at].1 = element_of(prefix, "rPr", &marks);
    }
    // the run with the text, or the mark at the end of an empty paragraph
    let rpr = para.atoms.iter().find(|a| matches!(a.what, wml::What::Char(_))).and_then(|a| a.run).and_then(|r| para.runs[r].rpr);
    let rpr = match rpr {
        Some(rpr) => rpr.to_string(),
        None => {
            marks.retain(|(n, _)| n != "rStyle");
            element_of(prefix, "rPr", &marks)
        }
    };
    Ok(lines(text, &element_of(prefix, "pPr", &ppr), &rpr, prefix))
}

/// A paragraph for each line of `text`.
fn lines(text: &str, ppr: &str, rpr: &str, p: &str) -> String {
    let mut out = String::new();
    for line in text.split('\n') {
        out.push_str(&format!("<{p}p>{ppr}"));
        for (n, piece) in line.trim_end_matches('\r').split('\t').enumerate() {
            if n > 0 {
                out.push_str(&format!("<{p}r>{rpr}<{p}tab/></{p}r>"));
            }
            if !piece.is_empty() {
                out.push_str(&format!("<{p}r>{rpr}<{p}t xml:space=\"preserve\">{}</{p}t></{p}r>", escape(piece)));
            }
        }
        out.push_str(&format!("</{p}p>"));
    }
    out
}

/// The cell with another width and another part in a merge downwards.
fn shaped(xml: &str, span: usize, merge: Merge) -> Result<String, Unpatchable> {
    let tree = Tree::parse(xml)?;
    let root = tree.roots()[0];
    let p = tree.tags[root].name.strip_suffix("tc").unwrap_or_default().to_string();
    let pr = tree.child(root, "tcPr");
    let mut children: Children = match pr {
        Some(pr) => children_of(tree.outer(pr))?,
        None => Vec::new(),
    };
    children.retain(|(n, _)| !matches!(n.as_str(), "gridSpan" | "vMerge"));
    if span > 1 {
        put(&mut children, &TCPR_ORDER, &["gridSpan"], "gridSpan", format!("<{p}gridSpan {p}val=\"{span}\"/>"));
    }
    match merge {
        Merge::No => {}
        Merge::Restart => put(&mut children, &TCPR_ORDER, &["vMerge"], "vMerge", format!("<{p}vMerge {p}val=\"restart\"/>")),
        Merge::Continue => put(&mut children, &TCPR_ORDER, &["vMerge"], "vMerge", format!("<{p}vMerge/>")),
    }
    let text = element_of(&p, "tcPr", &children);
    let (start, end) = pr.map_or((tree.tags[root].end, tree.tags[root].end), |pr| tree.span(pr));
    if tree.tags[root].kind == Kind::SelfClosing {
        return Ok(format!("<{p}tc>{text}<{p}p></{p}p></{p}tc>"));
    }
    Ok(format!("{}{text}{}", &xml[..start], &xml[end..]))
}

/// A table that is new in the file. `style`: the id of the style with the lines.
pub(crate) fn fresh(table: &Table, style: &str, p: &str) -> String {
    let columns = table.rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
    let width = 9_026 / columns.max(1);
    let mut out = format!(
        "<{p}tbl><{p}tblPr><{p}tblStyle {p}val=\"{}\"/><{p}tblW {p}w=\"0\" {p}type=\"auto\"/><{p}tblLook {p}val=\"04A0\"/></{p}tblPr><{p}tblGrid>",
        crate::keep_parts::quoted(style)
    );
    for _ in 0..columns {
        out.push_str(&format!("<{p}gridCol {p}w=\"{width}\"/>"));
    }
    out.push_str(&format!("</{p}tblGrid>"));
    for (r, row) in table.rows.iter().enumerate() {
        let head = table.header && r == 0;
        out.push_str(&format!("<{p}tr>"));
        if head {
            out.push_str(&format!("<{p}trPr><{p}tblHeader/></{p}trPr>"));
        }
        let bold = if head { format!("<{p}rPr><{p}b/><{p}bCs/></{p}rPr>") } else { String::new() };
        for c in 0..columns {
            out.push_str(&format!("<{p}tc><{p}tcPr><{p}tcW {p}w=\"{width}\" {p}type=\"dxa\"/></{p}tcPr>{}</{p}tc>", lines(row.get(c).map_or("", String::as_str), "", &bold, p)));
        }
        out.push_str(&format!("</{p}tr>"));
    }
    out.push_str(&format!("</{p}tbl>"));
    out
}

#[cfg(test)]
#[path = "keep_table_test.rs"]
mod keep_table_test;
