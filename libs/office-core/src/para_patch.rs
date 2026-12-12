//! Paragraphs added, removed and formatted in a Word file, without writing the file again.
//!
//! [`crate::text_patch`] changes the text inside a run. A person also presses Enter, joins two paragraphs and makes a word bold. Written
//! from the editor's blocks, those changes would drop what the editor does not show (styles, numbering, headers, comments). [`patch`] makes
//! them in the file instead:
//!
//! - [`Change::Runs`]: the runs of a paragraph are other runs now. The paragraph keeps its properties. A run keeps the formatting of the run
//!   it came from, and a format that no run of the paragraph has is made from the nearest run's.
//! - [`Change::Delete`]: a paragraph is gone.
//! - [`Change::Insert`]: a new paragraph, with the properties of a paragraph of the same kind that the file has (a new list item is an item of
//!   the same list).
//!
//! A paragraph is found by its whole text, as in [`crate::text_patch`]. Only a plain paragraph is changed: properties, runs with text and
//! formatting, nothing else. A paragraph with a link, a field, a tab, a picture, a bookmark, a tracked change or a section break is
//! [`Unpatchable`]. So is a change that leaves the body without a last paragraph.
//!
//! [`plan`] makes the changes from the blocks the editor had and the blocks it has.

use std::collections::{BTreeMap, HashMap};

use crate::{
    docx::Run,
    package::read_part,
    patch::{self, Patch},
    text_patch::Unpatchable,
    xlsx_patch::{escape, scan, unescape, Kind},
};

/// A paragraph of the file, named by its whole text: which of the paragraphs with that text it is (0-based), and how many there are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anchor {
    pub paragraph: String,
    pub nth: usize,
    pub of: usize,
}

/// Where a new paragraph goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    After(Anchor),
    Before(Anchor),
}

/// A change of the paragraphs of the main part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// The runs of the paragraph `at`, which were `old` in the editor, are `new` now.
    Runs { at: Anchor, old: Vec<Run>, new: Vec<Run> },
    /// The paragraph is gone.
    Delete { at: Anchor },
    /// A new paragraph with these runs. It has the paragraph properties of `like`, whose runs were `like_runs` in the editor.
    Insert { place: Place, like: Anchor, like_runs: Vec<Run>, runs: Vec<Run> },
}

// ---- reading the main part ----

/// The elements of a run that stand for text in the editor and are no `<w:t>`: a paragraph with one is not found by its text.
static EXOTIC: [&str; 9] = ["tab", "br", "cr", "sym", "noBreakHyphen", "softHyphen", "ptab", "fldSimple", "fld"];

struct XRun {
    /// The place of `<w:rPr>` with its content.
    rpr: Option<(usize, usize)>,
    text: String,
}

#[derive(Default)]
struct Para {
    start: usize,
    end: usize,
    open_end: usize,
    /// The start of the closing tag; the paragraph has none when it is the same as `end`.
    close_start: usize,
    closed: bool,
    /// The namespace prefix of its elements with the colon (`w:`).
    prefix: String,
    /// The place of `<w:pPr>` with its content.
    ppr: Option<(usize, usize)>,
    runs: Vec<XRun>,
    /// The text of every `<w:t>` in it, whatever surrounds them.
    text: String,
    has_text: bool,
    exotic: bool,
    /// Properties, runs and nothing else; the runs hold properties and text and nothing else.
    plain: bool,
    sect: bool,
    /// The paragraph is a child of the body (not in a table or a text box).
    top: bool,
}

enum Role {
    Para(usize),
    Ppr(usize),
    Run(usize, usize),
    Rpr(usize, usize),
    Text,
    Other,
}

struct Frame {
    role: Role,
    local: String,
    start: usize,
    text_start: usize,
}

fn paragraphs(xml: &str) -> Result<Vec<Para>, Unpatchable> {
    let mut list: Vec<Para> = Vec::new();
    let mut frames: Vec<Frame> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    scan(xml, |t| {
        let local = t.local().to_string();
        match t.kind {
            Kind::Open | Kind::SelfClosing => {
                let parent = frames.last().map(|f| (&f.role, f.local.as_str()));
                let mut role = Role::Other;
                if local == "p" {
                    if let Some(&outer) = open.last() {
                        list[outer].plain = false;
                    }
                    let prefix = t.name.strip_suffix('p').unwrap_or_default().to_string();
                    let top = parent.is_some_and(|(_, name)| name == "body");
                    list.push(Para { start: t.start, end: t.end, open_end: t.end, close_start: t.end, prefix, plain: true, top, ..Para::default() });
                    role = Role::Para(list.len() - 1);
                } else {
                    match parent {
                        Some((Role::Para(p), _)) => {
                            let p = *p;
                            match local.as_str() {
                                "pPr" => role = Role::Ppr(p),
                                "r" => {
                                    list[p].runs.push(XRun { rpr: None, text: String::new() });
                                    role = Role::Run(p, list[p].runs.len() - 1);
                                }
                                "proofErr" => {}
                                _ => list[p].plain = false,
                            }
                        }
                        Some((Role::Ppr(p), _)) => {
                            if local == "sectPr" {
                                list[*p].sect = true;
                            }
                        }
                        Some((Role::Run(p, r), _)) => {
                            let (p, r) = (*p, *r);
                            match local.as_str() {
                                "rPr" => role = Role::Rpr(p, r),
                                "t" => role = Role::Text,
                                _ => list[p].plain = false,
                            }
                        }
                        _ => {}
                    }
                    // the text of a `<w:t>` counts for the paragraph it is in, whatever it is a child of
                    if local == "t" {
                        role = match role {
                            Role::Other => Role::Text,
                            other => other,
                        };
                    }
                }
                if EXOTIC.contains(&local.as_str()) {
                    if let Some(&at) = open.last() {
                        list[at].exotic = true;
                    }
                }
                if t.kind == Kind::SelfClosing {
                    match role {
                        Role::Ppr(p) => list[p].ppr = Some((t.start, t.end)),
                        Role::Rpr(p, r) => list[p].runs[r].rpr = Some((t.start, t.end)),
                        Role::Text => {
                            if let Some(&at) = open.last() {
                                list[at].has_text = true;
                            }
                        }
                        _ => {}
                    }
                } else {
                    if let Role::Para(p) = role {
                        open.push(p);
                    }
                    frames.push(Frame { role, local, start: t.start, text_start: t.end });
                }
            }
            Kind::Close => {
                let Some(frame) = frames.pop() else { return };
                match frame.role {
                    Role::Para(p) => {
                        list[p].end = t.end;
                        list[p].close_start = t.start;
                        list[p].closed = true;
                        open.pop();
                    }
                    Role::Ppr(p) => list[p].ppr = Some((frame.start, t.end)),
                    Role::Run(..) => {}
                    Role::Rpr(p, r) => list[p].runs[r].rpr = Some((frame.start, t.end)),
                    Role::Text => {
                        let text = unescape(&xml[frame.text_start..t.start]);
                        if let Some(&at) = open.last() {
                            list[at].text.push_str(&text);
                            list[at].has_text = true;
                        }
                        // the run the text belongs to, when it is a direct child of one
                        if let Some(Frame { role: Role::Run(p, r), .. }) = frames.last() {
                            list[*p].runs[*r].text.push_str(&text);
                        }
                    }
                    Role::Other => {}
                }
            }
        }
    })
    .map_err(|e| Unpatchable::Malformed(e.to_string()))?;
    Ok(list)
}

/// The paragraphs that a text names: every paragraph with text in a `<w:t>` and nothing the editor shows as something else.
fn by_text(list: &[Para]) -> HashMap<&str, Vec<usize>> {
    let mut map: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, p) in list.iter().enumerate() {
        if !p.exotic && p.has_text {
            map.entry(p.text.as_str()).or_default().push(i);
        }
    }
    map
}

fn find<'a>(list: &'a [Para], names: &HashMap<&str, Vec<usize>>, at: &Anchor) -> Result<&'a Para, Unpatchable> {
    let found = names.get(at.paragraph.as_str()).ok_or_else(|| Unpatchable::NotFound(at.paragraph.clone()))?;
    if found.len() != at.of || at.nth >= found.len() {
        return Err(Unpatchable::Ambiguous(at.paragraph.clone()));
    }
    Ok(&list[found[at.nth]])
}

/// A paragraph a change may rewrite: closed, and nothing in it but properties and runs of text.
fn rewritable<'a>(p: &'a Para, text: &str) -> Result<&'a Para, Unpatchable> {
    if p.plain && p.closed {
        Ok(p)
    } else {
        Err(Unpatchable::Moved(text.to_string()))
    }
}

// ---- the properties of runs ----

/// The children of `<w:rPr>` in the order the schema asks for.
static RPR_ORDER: [&str; 38] = [
    "rStyle", "rFonts", "b", "bCs", "i", "iCs", "caps", "smallCaps", "strike", "dstrike", "outline", "shadow", "emboss", "imprint", "noProof", "snapToGrid", "vanish",
    "webHidden", "color", "spacing", "w", "kern", "position", "sz", "szCs", "highlight", "u", "effect", "bdr", "shd", "fitText", "vertAlign", "rtl", "cs", "em", "lang",
    "eastAsianLayout", "specVanish",
];

/// The children of a `<w:rPr>`: local name and text.
type Children = Vec<(String, String)>;

fn rpr_children(rpr: &str) -> Result<Children, Unpatchable> {
    let mut out: Children = Vec::new();
    let mut depth = 0usize;
    let mut open: Option<(String, usize)> = None;
    scan(rpr, |t| {
        match t.kind {
            Kind::Open => {
                if depth == 1 {
                    open = Some((t.local().to_string(), t.start));
                }
                depth += 1;
            }
            Kind::SelfClosing => {
                if depth == 1 {
                    out.push((t.local().to_string(), rpr[t.start..t.end].to_string()));
                }
            }
            Kind::Close => {
                depth = depth.saturating_sub(1);
                if depth == 1 {
                    if let Some((name, start)) = open.take() {
                        out.push((name, rpr[start..t.end].to_string()));
                    }
                }
            }
        }
    })
    .map_err(|e| Unpatchable::Malformed(e.to_string()))?;
    Ok(out)
}

fn remove(children: &mut Children, names: &[&str]) {
    children.retain(|(name, _)| !names.contains(&name.as_str()));
}

/// `element` takes the place of the children with these names, or the place the schema gives it.
fn put(children: &mut Children, names: &[&str], local: &str, element: String) {
    remove(children, names);
    let rank = |name: &str| RPR_ORDER.iter().position(|n| *n == name).unwrap_or(usize::MAX);
    let at = children.iter().position(|(name, _)| rank(name) > rank(local)).unwrap_or(children.len());
    children.insert(at, (local.to_string(), element));
}

fn hex(rgb: [u8; 3]) -> String {
    format!("{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
}

fn quoted(text: &str) -> String {
    escape(text).replace('"', "&quot;")
}

/// The children of the properties of a run that looks like `spec`, made from those of a run that looked like `base`. Only what differs changes.
fn adjusted(prefix: &str, mut children: Children, base: &Run, spec: &Run) -> Children {
    let p = prefix;
    let toggle = |children: &mut Children, names: [&str; 2], now: bool, was: bool| {
        if now {
            put(children, &[names[0], names[1]], names[0], format!("<{p}{}/>", names[0]));
            put(children, &[names[1]], names[1], format!("<{p}{}/>", names[1]));
        } else if was {
            // a style may give the format: the run says it is off
            put(children, &[names[0], names[1]], names[0], format!("<{p}{} {p}val=\"0\"/>", names[0]));
            put(children, &[names[1]], names[1], format!("<{p}{} {p}val=\"0\"/>", names[1]));
        } else {
            remove(children, &names);
        }
    };
    if spec.bold != base.bold {
        toggle(&mut children, ["b", "bCs"], spec.bold, base.bold);
    }
    if spec.italic != base.italic {
        toggle(&mut children, ["i", "iCs"], spec.italic, base.italic);
    }
    if spec.strike != base.strike {
        if spec.strike {
            put(&mut children, &["strike"], "strike", format!("<{p}strike/>"));
        } else if base.strike {
            put(&mut children, &["strike"], "strike", format!("<{p}strike {p}val=\"0\"/>"));
        }
    }
    if spec.underline != base.underline {
        if spec.underline {
            put(&mut children, &["u"], "u", format!("<{p}u {p}val=\"single\"/>"));
        } else {
            put(&mut children, &["u"], "u", format!("<{p}u {p}val=\"none\"/>"));
        }
    }
    if spec.color != base.color {
        match spec.color {
            Some(c) => put(&mut children, &["color"], "color", format!("<{p}color {p}val=\"{}\"/>", hex(c))),
            None => remove(&mut children, &["color"]),
        }
    }
    if spec.half_points != base.half_points {
        if spec.half_points > 0 {
            put(&mut children, &["sz"], "sz", format!("<{p}sz {p}val=\"{}\"/>", spec.half_points));
            put(&mut children, &["szCs"], "szCs", format!("<{p}szCs {p}val=\"{}\"/>", spec.half_points));
        } else {
            remove(&mut children, &["sz", "szCs"]);
        }
    }
    if spec.family != base.family {
        match spec.family.as_deref().filter(|f| !f.is_empty()) {
            Some(family) => {
                let name = quoted(family);
                put(&mut children, &["rFonts"], "rFonts", format!("<{p}rFonts {p}ascii=\"{name}\" {p}hAnsi=\"{name}\" {p}cs=\"{name}\"/>"));
            }
            None => remove(&mut children, &["rFonts"]),
        }
    }
    if spec.highlight != base.highlight {
        remove(&mut children, &["highlight", "shd"]);
        if let Some(c) = spec.highlight {
            put(&mut children, &["shd"], "shd", format!("<{p}shd {p}val=\"clear\" {p}color=\"auto\" {p}fill=\"{}\"/>", hex(c)));
        }
    }
    children
}

/// A run of the file: where its text is among the characters of the paragraph, the formats the editor had for it, and its properties.
struct Cand {
    start: usize,
    end: usize,
    format: Run,
    /// The `<w:rPr>` element as the file has it.
    rpr: Option<String>,
}

fn candidates(xml: &str, p: &Para, old: &[Run]) -> Result<Vec<Cand>, Unpatchable> {
    let editor_text: String = old.iter().map(|r| r.text.as_str()).collect();
    if editor_text != p.text {
        return Err(Unpatchable::Moved(p.text.clone()));
    }
    // the format of the editor's run that holds each character
    let mut spans: Vec<(usize, usize, &Run)> = Vec::with_capacity(old.len());
    let mut at = 0usize;
    for run in old {
        let len = run.text.chars().count();
        spans.push((at, at + len, run));
        at += len;
    }
    let mut out = Vec::new();
    let mut start = 0usize;
    for run in &p.runs {
        let len = run.text.chars().count();
        if len > 0 {
            let format = spans.iter().find(|(from, to, _)| *from <= start && start < *to).map(|(_, _, r)| (*r).clone()).ok_or_else(|| Unpatchable::Moved(p.text.clone()))?;
            out.push(Cand { start, end: start + len, format, rpr: run.rpr.map(|(a, b)| xml[a..b].to_string()) });
        }
        start += len;
    }
    // the runs of a plain paragraph hold all of its text
    if start != at {
        return Err(Unpatchable::Moved(p.text.clone()));
    }
    Ok(out)
}

/// How many of the formats of two runs differ.
fn distance(a: &Run, b: &Run) -> usize {
    usize::from(a.bold != b.bold)
        + usize::from(a.italic != b.italic)
        + usize::from(a.underline != b.underline)
        + usize::from(a.strike != b.strike)
        + usize::from(a.code != b.code)
        + usize::from(a.family != b.family)
        + usize::from(a.half_points != b.half_points)
        + usize::from(a.color != b.color)
        + usize::from(a.highlight != b.highlight)
}

/// The properties element of a run that looks like `spec`, made from the candidate `base` (the run it comes from) or from a candidate that
/// already looks like it.
fn rpr_for(prefix: &str, cands: &[Cand], base: Option<&Cand>, spec: &Run) -> Result<String, Unpatchable> {
    if spec.link.is_some() {
        return Err(Unpatchable::Malformed("a link is an element of its own".into()));
    }
    let exact = base.filter(|c| c.format.same_look(spec)).or_else(|| cands.iter().find(|c| c.format.same_look(spec)));
    if let Some(cand) = exact {
        return Ok(cand.rpr.clone().unwrap_or_default());
    }
    let none = Run::default();
    let (base_format, base_rpr) = base.map_or((&none, None), |c| (&c.format, c.rpr.as_deref()));
    if spec.code != base_format.code {
        return Err(Unpatchable::Malformed("a code look is a style of the file".into()));
    }
    let children = match base_rpr {
        Some(rpr) => rpr_children(rpr)?,
        None => Vec::new(),
    };
    let children = adjusted(prefix, children, base_format, spec);
    if children.is_empty() {
        return Ok(String::new());
    }
    let inner: String = children.iter().map(|(_, text)| text.as_str()).collect();
    Ok(format!("<{prefix}rPr>{inner}</{prefix}rPr>"))
}

/// One run: its properties, then its text, with a tab or a line break as the element Word has for it.
fn run_xml(prefix: &str, rpr: &str, text: &str) -> String {
    let mut out = format!("<{prefix}r>{rpr}");
    let mut first = true;
    for line in text.split('\n') {
        if !first {
            out.push_str(&format!("<{prefix}br/>"));
        }
        first = false;
        let mut tabs = line.split('\t');
        let part = |piece: &str, out: &mut String| {
            if !piece.is_empty() {
                out.push_str(&format!("<{prefix}t xml:space=\"preserve\">{}</{prefix}t>", escape(piece.trim_end_matches('\r'))));
            }
        };
        if let Some(head) = tabs.next() {
            part(head, &mut out);
        }
        for rest in tabs {
            out.push_str(&format!("<{prefix}tab/>"));
            part(rest, &mut out);
        }
    }
    out.push_str(&format!("</{prefix}r>"));
    out
}

/// The old position (in characters) whose run a character of the new text takes its formatting from: the same place in the text that was
/// not changed, and the start of the change for a character inside it.
fn old_place(old: &str, new: &str) -> impl Fn(usize) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    let prefix = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let room = a.len().min(b.len()) - prefix;
    let suffix = a.iter().rev().zip(b.iter().rev()).take(room).take_while(|(x, y)| x == y).count();
    let (old_len, new_len) = (a.len(), b.len());
    move |at: usize| {
        if at < prefix {
            at
        } else if at >= new_len - suffix {
            old_len - (new_len - at)
        } else {
            prefix.min(old_len.saturating_sub(1))
        }
    }
}

/// The runs `new`, as elements. `old_text` is the paragraph's text before: where a character was before says which run it takes its formatting from.
fn runs_xml(prefix: &str, cands: &[Cand], old_text: &str, new: &[Run]) -> Result<String, Unpatchable> {
    let new_text: String = new.iter().map(|r| r.text.as_str()).collect();
    let place = old_place(old_text, &new_text);
    let mut out = String::new();
    let mut at = 0usize;
    for run in new {
        let len = run.text.chars().count();
        if len > 0 {
            let origin = place(at);
            let base = cands.iter().find(|c| c.start <= origin && origin < c.end).or_else(|| cands.iter().min_by_key(|c| distance(&c.format, run)));
            let rpr = rpr_for(prefix, cands, base, run)?;
            out.push_str(&run_xml(prefix, &rpr, &run.text));
        }
        at += len;
    }
    Ok(out)
}

/// The runs of a paragraph that is new: no character of it was in the paragraph it is made like, so the nearest formatting is the closest look.
fn fresh_runs_xml(prefix: &str, cands: &[Cand], new: &[Run]) -> Result<String, Unpatchable> {
    let mut out = String::new();
    for run in new.iter().filter(|r| !r.text.is_empty()) {
        let base = cands.iter().min_by_key(|c| distance(&c.format, run));
        let rpr = rpr_for(prefix, cands, base, run)?;
        out.push_str(&run_xml(prefix, &rpr, &run.text));
    }
    Ok(out)
}

// ---- making the changes ----

struct Splice {
    start: usize,
    end: usize,
    text: String,
}

/// The last child of the body that is no section's properties must be a paragraph: Word refuses a body that ends with a table.
fn ends_with_paragraph(xml: &str) -> Result<bool, Unpatchable> {
    let mut depth = 0usize;
    let mut last: Option<String> = None;
    let mut body_depth: Option<usize> = None;
    scan(xml, |t| {
        match t.kind {
            Kind::Close => depth = depth.saturating_sub(1),
            Kind::Open | Kind::SelfClosing => {
                if body_depth.is_none() && t.local() == "body" {
                    body_depth = Some(depth);
                } else if body_depth.is_some_and(|d| depth == d + 1) && t.local() != "sectPr" {
                    last = Some(t.local().to_string());
                }
            }
        }
        if t.kind == Kind::Open {
            depth += 1;
        }
    })
    .map_err(|e| Unpatchable::Malformed(e.to_string()))?;
    Ok(last.as_deref() == Some("p"))
}

/// The XML text `xml` of the main part with the `changes` made.
///
/// # Errors
/// [`Unpatchable`] when a change cannot be made.
pub fn edit_xml(xml: &str, changes: &[Change]) -> Result<String, Unpatchable> {
    let list = paragraphs(xml)?;
    let names = by_text(&list);
    let mut splices: Vec<Splice> = Vec::new();
    // new paragraphs by the place they go to: after the paragraph that ends there (0), or before the one that starts there (1), in the order given
    let mut inserts: BTreeMap<(usize, u8), String> = BTreeMap::new();
    for change in changes {
        match change {
            Change::Runs { at, old, new } => {
                let p = rewritable(find(&list, &names, at)?, &at.paragraph)?;
                let cands = candidates(xml, p, old)?;
                let inner = runs_xml(&p.prefix, &cands, &p.text, new)?;
                let ppr = p.ppr.map(|(a, b)| &xml[a..b]).unwrap_or_default();
                // the properties first, then the runs: anything else in a plain paragraph is a mark that goes
                splices.push(Splice { start: p.open_end, end: p.close_start, text: format!("{ppr}{inner}") });
            }
            Change::Delete { at } => {
                let p = rewritable(find(&list, &names, at)?, &at.paragraph)?;
                if p.sect {
                    return Err(Unpatchable::Moved(at.paragraph.clone()));
                }
                splices.push(Splice { start: p.start, end: p.end, text: String::new() });
            }
            Change::Insert { place, like, like_runs, runs } => {
                let model = rewritable(find(&list, &names, like)?, &like.paragraph)?;
                if model.sect {
                    return Err(Unpatchable::Moved(like.paragraph.clone()));
                }
                let cands = candidates(xml, model, like_runs)?;
                let inner = fresh_runs_xml(&model.prefix, &cands, runs)?;
                let ppr = model.ppr.map(|(a, b)| &xml[a..b]).unwrap_or_default();
                let element = format!("<{p}p>{ppr}{inner}</{p}p>", p = model.prefix);
                let (anchor, before) = match place {
                    Place::After(a) => (a, false),
                    Place::Before(a) => (a, true),
                };
                let target = find(&list, &names, anchor)?;
                if !target.top || !target.closed {
                    return Err(Unpatchable::Moved(anchor.paragraph.clone()));
                }
                let key = if before { (target.start, 1) } else { (target.end, 0) };
                inserts.entry(key).or_default().push_str(&element);
            }
        }
    }
    for ((at, _), text) in inserts {
        splices.push(Splice { start: at, end: at, text });
    }
    // from the end of the text to its start, so that a change does not move the place of the next; at one place a range goes before the
    // insertion that stands at its start
    splices.sort_by_key(|s| std::cmp::Reverse((s.start, s.end)));
    // two changes of one paragraph would share its characters
    let mut ranges: Vec<(usize, usize)> = splices.iter().filter(|s| s.start < s.end).map(|s| (s.start, s.end)).collect();
    ranges.sort_unstable();
    if ranges.windows(2).any(|pair| pair[1].0 < pair[0].1) {
        return Err(Unpatchable::Moved("two changes of one paragraph".into()));
    }
    let mut out = xml.to_string();
    for s in &splices {
        out.replace_range(s.start..s.end, &s.text);
    }
    if !ends_with_paragraph(&out)? {
        return Err(Unpatchable::Moved("the body would not end with a paragraph".into()));
    }
    Ok(out)
}

/// The original file with the `changes` made in its main part (a Word document). Every part that is not the main part is copied byte for byte.
///
/// # Errors
/// [`Unpatchable`] when a change cannot be made into the file as it is: the caller writes the file from its model instead.
pub fn patch(original: &[u8], changes: &[Change]) -> Result<Vec<u8>, Unpatchable> {
    let info = patch::listing(original).map_err(|_| Unpatchable::NoMain)?;
    let main = info.docx_main().ok_or(Unpatchable::NoMain)?.to_string();
    let bytes = read_part(original, &main, 128 << 20).ok_or(Unpatchable::NoMain)?;
    let xml = String::from_utf8(bytes).map_err(|_| Unpatchable::Malformed(format!("{main} is no UTF-8")))?;
    let out = edit_xml(&xml, changes)?;
    if out == xml {
        return Ok(original.to_vec());
    }
    let mut set = Patch::default();
    set.set(&main, out.into_bytes(), &info);
    patch::apply(original, &set).map_err(Unpatchable::Malformed)
}

// ---- from two lists of blocks to changes ----

/// A block of the editor, as far as the changes care: what makes two blocks of one kind the same kind (the kind, the alignment, the depth of
/// a quote), whether it is a paragraph of text, and its runs. A block that is no paragraph (a table, a picture, a page break) has a `key`
/// that says all of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub key: String,
    pub text_block: bool,
    pub runs: Vec<Run>,
}

impl Block {
    fn text(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }
}

/// One step from the old blocks to the new ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Keep(usize, usize),
    Del(usize),
    Ins(usize),
}

/// The most blocks that differ for the search to go on.
const MAX_DIFFERENT: usize = 600;
/// The most blocks of old times new that are paired in one stretch.
const MAX_PAIRING: usize = 250_000;

/// The shortest script (Myers) from `a` to `b`, or `None` when it needs more than `max_d` steps.
fn myers(a: &[u32], b: &[u32], max_d: usize) -> Option<Vec<Op>> {
    let (n, m) = (isize::try_from(a.len()).ok()?, isize::try_from(b.len()).ok()?);
    let max = usize::try_from(n + m).ok()?.min(max_d);
    let width = 2 * max + 3;
    let offset = isize::try_from(max).ok()? + 1;
    let mut v = vec![0isize; width];
    // after each step d, the furthest x on the diagonals -d..=d
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let at = |k: isize| usize::try_from(k + offset).unwrap_or(0);
    let mut reached = false;
    for d in 0..=isize::try_from(max).ok()? {
        let mut k = -d;
        while k <= d {
            let mut x = if k == -d || (k != d && v[at(k - 1)] < v[at(k + 1)]) { v[at(k + 1)] } else { v[at(k - 1)] + 1 };
            let mut y = x - k;
            while x < n && y < m && a[usize::try_from(x).ok()?] == b[usize::try_from(y).ok()?] {
                x += 1;
                y += 1;
            }
            v[at(k)] = x;
            if x >= n && y >= m {
                reached = true;
            }
            k += 2;
        }
        trace.push((-d..=d).map(|k| v[at(k)]).collect());
        if reached {
            break;
        }
    }
    if !reached {
        return None;
    }
    // back from the end: each step d came from a diagonal next to this one
    let (mut x, mut y) = (n, m);
    let mut ops: Vec<Op> = Vec::new();
    for d in (1..trace.len()).rev() {
        let d = isize::try_from(d).ok()?;
        let prev = &trace[usize::try_from(d - 1).ok()?];
        let value = |k: isize| prev[usize::try_from(k + d - 1).unwrap_or(0)];
        let k = x - y;
        let prev_k = if k == -d || (k != d && value(k - 1) < value(k + 1)) { k + 1 } else { k - 1 };
        let (prev_x, prev_y) = (value(prev_k), value(prev_k) - prev_k);
        while x > prev_x && y > prev_y {
            ops.push(Op::Keep(usize::try_from(x - 1).ok()?, usize::try_from(y - 1).ok()?));
            x -= 1;
            y -= 1;
        }
        if x == prev_x {
            ops.push(Op::Ins(usize::try_from(prev_y).ok()?));
        } else {
            ops.push(Op::Del(usize::try_from(prev_x).ok()?));
        }
        x = prev_x;
        y = prev_y;
    }
    while x > 0 && y > 0 {
        ops.push(Op::Keep(usize::try_from(x - 1).ok()?, usize::try_from(y - 1).ok()?));
        x -= 1;
        y -= 1;
    }
    ops.reverse();
    Some(ops)
}

/// How much of two texts is the same at their starts and their ends, from 0 to 1.
fn similarity(a: &str, b: &str) -> f64 {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let prefix = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let room = a.len().min(b.len()) - prefix;
    let suffix = a.iter().rev().zip(b.iter().rev()).take(room).take_while(|(x, y)| x == y).count();
    let longest = a.len().max(b.len()).max(1);
    (prefix + suffix) as f64 / longest as f64
}

/// What the old paragraphs of one stretch become: paired with a new one, gone, or a new one is made. In the order of the blocks.
fn pair_up(old: &[Block], new: &[Block], olds: &[usize], news: &[usize]) -> Option<Vec<Op>> {
    if olds.len().saturating_mul(news.len()) > MAX_PAIRING {
        return None;
    }
    let (n, m) = (olds.len(), news.len());
    let pairable = |i: usize, k: usize| old[olds[i]].text_block && new[news[k]].text_block && old[olds[i]].key == new[news[k]].key && !old[olds[i]].text().is_empty();
    let score = |i: usize, k: usize| 0.25 + similarity(&old[olds[i]].text(), &new[news[k]].text());
    let mut best = vec![vec![0.0f64; m + 1]; n + 1];
    for i in 1..=n {
        for k in 1..=m {
            let mut here = best[i - 1][k].max(best[i][k - 1]);
            if pairable(i - 1, k - 1) {
                here = here.max(best[i - 1][k - 1] + score(i - 1, k - 1));
            }
            best[i][k] = here;
        }
    }
    let (mut i, mut k) = (n, m);
    let mut ops: Vec<Op> = Vec::new();
    while i > 0 || k > 0 {
        if i > 0 && k > 0 && pairable(i - 1, k - 1) && (best[i][k] - (best[i - 1][k - 1] + score(i - 1, k - 1))).abs() < 1e-9 {
            ops.push(Op::Keep(olds[i - 1], news[k - 1]));
            i -= 1;
            k -= 1;
        } else if i > 0 && (k == 0 || (best[i][k] - best[i - 1][k]).abs() < 1e-9) {
            ops.push(Op::Del(olds[i - 1]));
            i -= 1;
        } else {
            ops.push(Op::Ins(news[k - 1]));
            k -= 1;
        }
    }
    ops.reverse();
    Some(ops)
}

/// The changes that turn the blocks `old` (the editor's blocks as they were made from the file) into `new`. `Some(vec![])` when nothing
/// changed. `None` when a change is not one of the three: a block that is no paragraph is touched, a paragraph kind changed, a paragraph
/// without text would have to be found, or too much changed.
#[must_use]
pub fn plan(old: &[Block], new: &[Block]) -> Option<Vec<Change>> {
    // blocks are equal when everything of them is; the ids make that a number
    let mut ids: HashMap<String, u32> = HashMap::new();
    let mut id_of = |b: &Block| {
        let signature = format!("{}\u{0}{}\u{0}{:?}", b.key, b.text_block, b.runs);
        let next = u32::try_from(ids.len()).unwrap_or(u32::MAX);
        *ids.entry(signature).or_insert(next)
    };
    let (a, b): (Vec<u32>, Vec<u32>) = (old.iter().map(&mut id_of).collect(), new.iter().map(&mut id_of).collect());
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let room = a.len().min(b.len()) - head;
    let tail = a.iter().rev().zip(b.iter().rev()).take(room).take_while(|(x, y)| x == y).count();
    let middle = myers(&a[head..a.len() - tail], &b[head..b.len() - tail], MAX_DIFFERENT)?;
    let mut script: Vec<Op> = (0..head).map(|i| Op::Keep(i, i)).collect();
    script.extend(middle.into_iter().map(|op| match op {
        Op::Keep(i, k) => Op::Keep(i + head, k + head),
        Op::Del(i) => Op::Del(i + head),
        Op::Ins(k) => Op::Ins(k + head),
    }));
    script.extend((0..tail).map(|j| Op::Keep(a.len() - tail + j, b.len() - tail + j)));

    // the stretches between the blocks that stayed
    let mut full: Vec<Op> = Vec::new();
    let (mut olds, mut news): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
    let flush = |full: &mut Vec<Op>, olds: &mut Vec<usize>, news: &mut Vec<usize>| -> Option<()> {
        if olds.is_empty() && news.is_empty() {
            return Some(());
        }
        if olds.iter().any(|&i| !old[i].text_block) || news.iter().any(|&k| !new[k].text_block) {
            return None;
        }
        full.extend(pair_up(old, new, olds, news)?);
        olds.clear();
        news.clear();
        Some(())
    };
    for op in script {
        match op {
            Op::Keep(..) => {
                flush(&mut full, &mut olds, &mut news)?;
                full.push(op);
            }
            Op::Del(i) => olds.push(i),
            Op::Ins(k) => news.push(k),
        }
    }
    flush(&mut full, &mut olds, &mut news)?;

    // which of the paragraphs with a text each old paragraph is
    let mut of: HashMap<String, usize> = HashMap::new();
    let mut nth: Vec<usize> = vec![0; old.len()];
    for (i, b) in old.iter().enumerate().filter(|(_, b)| b.text_block) {
        let n = of.entry(b.text()).or_default();
        nth[i] = *n;
        *n += 1;
    }
    let anchor = |i: usize| -> Option<Anchor> {
        let b = &old[i];
        let text = b.text();
        (b.text_block && !text.is_empty()).then(|| Anchor { of: of.get(&text).copied().unwrap_or(1), paragraph: text, nth: nth[i] })
    };

    let mut changes = Vec::new();
    // the old block before the one an operation is at, and after it
    let mut last_old: Option<usize> = None;
    for (position, op) in full.iter().enumerate() {
        match *op {
            Op::Keep(i, k) => {
                if old[i] != new[k] {
                    changes.push(Change::Runs { at: anchor(i)?, old: old[i].runs.clone(), new: new[k].runs.clone() });
                }
                last_old = Some(i);
            }
            Op::Del(i) => {
                changes.push(Change::Delete { at: anchor(i)? });
                last_old = Some(i);
            }
            Op::Ins(k) => {
                let next_old = full[position + 1..].iter().find_map(|o| match *o {
                    Op::Keep(i, _) | Op::Del(i) => Some(i),
                    Op::Ins(_) => None,
                });
                let place = match (last_old.and_then(anchor), next_old.and_then(anchor)) {
                    (Some(prev), _) => Place::After(prev),
                    (None, Some(next)) => Place::Before(next),
                    (None, None) => return None,
                };
                // the paragraph of the same kind that is nearest to the place
                let near = last_old.or(next_old)?;
                let like = (0..old.len()).filter(|&i| old[i].key == new[k].key && anchor(i).is_some()).min_by_key(|&i| i.abs_diff(near))?;
                changes.push(Change::Insert { place, like: anchor(like)?, like_runs: old[like].runs.clone(), runs: new[k].runs.clone() });
            }
        }
    }
    Some(changes)
}

#[cfg(test)]
#[path = "para_patch_test.rs"]
mod para_patch_test;
