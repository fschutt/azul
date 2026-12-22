//! The body of a Word file as it stands in the file: where its paragraphs and tables are, and what each paragraph is made of.
//!
//! The reader ([`crate::docx_read`]) gives the editor what it shows. This module gives [`crate::docx_keep`] what is really there. A
//! paragraph is a list of [`Atom`]s in the order of the file: one per character, and one for everything else (a footnote mark, the start of
//! a bookmark, a field, a picture, a text box). An atom knows the run it is in and the wrappers around it (a link, a content control, a
//! tracked insertion), so it can be written again at another place with all of that.
//!
//! What counts as shown text follows the reader: text in insertions, links, fields and content controls is shown. Deleted text, hidden text
//! and the instructions of fields are not.

use crate::{
    text_patch::Unpatchable,
    xlsx_patch::{attributes, scan, Kind, Tag},
    xml_lite::unescape,
};

/// The deepest nesting of wrappers in a paragraph that is followed. No writer comes near it.
const MAX_WRAPS: usize = 48;
/// The deepest nesting of elements in a part.
const MAX_DEPTH: usize = 4_096;

fn malformed(why: &str) -> Unpatchable {
    Unpatchable::Malformed(why.to_string())
}

// ---- elements ----

/// The tags of a piece of XML, each start tag with the place of its end tag.
pub(crate) struct Tree<'a> {
    pub(crate) xml: &'a str,
    pub(crate) tags: Vec<Tag<'a>>,
    mate: Vec<usize>,
}

impl<'a> Tree<'a> {
    pub(crate) fn parse(xml: &'a str) -> Result<Self, Unpatchable> {
        let mut tags = Vec::new();
        scan(xml, |t| tags.push(t))?;
        let mut mate = vec![0usize; tags.len()];
        let mut open: Vec<usize> = Vec::new();
        for (i, tag) in tags.iter().enumerate() {
            match tag.kind {
                Kind::SelfClosing => mate[i] = i,
                Kind::Open => {
                    if open.len() >= MAX_DEPTH {
                        return Err(malformed("the elements are nested too deep"));
                    }
                    open.push(i);
                }
                Kind::Close => {
                    let start = open.pop().ok_or_else(|| malformed("an end tag closes nothing"))?;
                    if tags[start].name != tag.name {
                        return Err(malformed("an end tag closes another element"));
                    }
                    mate[start] = i;
                    mate[i] = start;
                }
            }
        }
        if open.is_empty() {
            Ok(Self { xml, tags, mate })
        } else {
            Err(malformed("an element is not closed"))
        }
    }

    pub(crate) fn local(&self, at: usize) -> &str {
        self.tags[at].local()
    }

    /// The children of the element `at`, by the index of their start tags.
    pub(crate) fn children(&self, at: usize) -> Vec<usize> {
        self.siblings(at + 1, if self.tags[at].kind == Kind::SelfClosing { at + 1 } else { self.mate[at] })
    }

    /// The elements between the tags `from` and `to`.
    fn siblings(&self, from: usize, to: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut i = from;
        while i < to {
            out.push(i);
            i = self.mate[i] + 1;
        }
        out
    }

    /// The elements at the top of the piece.
    pub(crate) fn roots(&self) -> Vec<usize> {
        self.siblings(0, self.tags.len())
    }

    pub(crate) fn child(&self, at: usize, local: &str) -> Option<usize> {
        self.children(at).into_iter().find(|&c| self.local(c) == local)
    }

    /// The bytes of the element with its tags.
    pub(crate) fn span(&self, at: usize) -> (usize, usize) {
        (self.tags[at].start, self.tags[self.mate[at]].end)
    }

    pub(crate) fn outer(&self, at: usize) -> &'a str {
        let (a, b) = self.span(at);
        &self.xml[a..b]
    }

    pub(crate) fn inner(&self, at: usize) -> &'a str {
        if self.tags[at].kind == Kind::SelfClosing {
            ""
        } else {
            &self.xml[self.tags[at].end..self.tags[self.mate[at]].start]
        }
    }

    pub(crate) fn start_tag(&self, at: usize) -> &'a str {
        &self.xml[self.tags[at].start..self.tags[at].end]
    }

    /// The value of the attribute with this local name.
    pub(crate) fn attr(&self, at: usize, local: &str) -> Option<String> {
        attr_of(self.tags[at].attrs, local)
    }
}

/// The value of the attribute with the local name `local` among `attrs`, decoded.
pub(crate) fn attr_of(attrs: &str, local: &str) -> Option<String> {
    attributes(attrs).into_iter().find(|(k, _)| k.rsplit(':').next() == Some(local)).map(|(_, v)| v)
}

/// A start tag that is not self-closing: `<w:p/>` becomes `<w:p>`.
pub(crate) fn opened(tag: &str) -> String {
    match tag.strip_suffix("/>") {
        Some(rest) => format!("{}>", rest.trim_end()),
        None => tag.to_string(),
    }
}

/// The start tag without the attributes that only one element of the file may have (`w14:paraId`, `w14:textId`): for a copy.
pub(crate) fn without_ids(tag: &str) -> String {
    let mut out = tag.to_string();
    for name in ["paraId", "textId"] {
        let mut from = 0;
        while let Some(at) = out[from..].find(name).map(|i| i + from) {
            let bytes = out.as_bytes();
            // the start of the attribute: back over its prefix to the space before it
            let start = out[..at].rfind(|c: char| c.is_ascii_whitespace());
            let Some(start) = start.filter(|&s| !out[s..at].contains(['"', '\'', '='])) else {
                from = at + name.len();
                continue;
            };
            let after = at + name.len();
            let quote = bytes.get(after).filter(|b| **b == b'=').and_then(|_| bytes.get(after + 1)).copied().filter(|q| *q == b'"' || *q == b'\'');
            let Some(end) = quote.and_then(|q| out[after + 2..].find(q as char)).map(|i| after + 2 + i + 1) else {
                from = after;
                continue;
            };
            out.replace_range(start..end, "");
            from = start;
        }
    }
    out
}

/// The characters of a `<w:t>`, with its entities and CDATA sections decoded.
fn text_of(inner: &str) -> String {
    if !inner.contains("<![CDATA[") && !inner.contains("<!--") {
        return unescape(inner).into_owned();
    }
    let mut out = String::new();
    let mut rest = inner;
    while let Some(at) = rest.find('<') {
        out.push_str(&unescape(&rest[..at]));
        let tail = &rest[at..];
        if let Some(data) = tail.strip_prefix("<![CDATA[") {
            let end = data.find("]]>").unwrap_or(data.len());
            out.push_str(&data[..end]);
            rest = data.get(end + 3..).unwrap_or("");
        } else {
            rest = tail.find('>').and_then(|e| tail.get(e + 1..)).unwrap_or("");
        }
    }
    out.push_str(&unescape(rest));
    out
}

// ---- the body ----

/// A paragraph or a table of a flow (the body, a cell): its bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Unit {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) table: bool,
    /// Another document that the file shows here (`altChunk`): the reader gives its text.
    pub(crate) chunk: bool,
}

impl Unit {
    pub(crate) const fn is_paragraph(self) -> bool {
        !self.table && !self.chunk
    }
}

/// The paragraphs and tables of a flow in order, whatever wraps them. What stands between them is the file's own and stays.
#[derive(Debug, Clone)]
pub(crate) struct Flow {
    /// The bytes of the flow: the content of the body or of the cell.
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) units: Vec<Unit>,
    /// The namespace prefix of the elements with the colon (`w:`).
    pub(crate) prefix: String,
}

/// The flow in the first element of `xml` that is called `root` (`body`, `tc`).
pub(crate) fn flow(xml: &str, root: &str) -> Result<Flow, Unpatchable> {
    let mut names: Vec<&str> = Vec::new();
    let mut found: Option<(usize, usize, String)> = None;
    let mut done: Option<usize> = None;
    let mut taking: Option<(usize, usize, String)> = None;
    let mut units = Vec::new();
    let mut wrong: Option<&'static str> = None;
    scan(xml, |t| {
        let local = t.name.rsplit(':').next().unwrap_or(t.name);
        match t.kind {
            Kind::Open | Kind::SelfClosing => {
                if names.len() >= MAX_DEPTH {
                    wrong = Some("the elements are nested too deep");
                    return;
                }
                if found.is_none() && local == root {
                    let prefix = t.name.strip_suffix(local).unwrap_or_default().to_string();
                    found = Some((names.len(), t.end, prefix));
                    if t.kind == Kind::SelfClosing {
                        done = Some(t.end);
                    }
                } else if found.is_some() && done.is_none() && taking.is_none() && matches!(local, "p" | "tbl" | "altChunk") {
                    if t.kind == Kind::SelfClosing {
                        units.push(Unit { start: t.start, end: t.end, table: local == "tbl", chunk: local == "altChunk" });
                    } else {
                        taking = Some((names.len(), t.start, local.to_string()));
                    }
                }
                if t.kind == Kind::Open {
                    names.push(t.name);
                }
            }
            Kind::Close => {
                if names.pop() != Some(t.name) {
                    wrong = Some("an end tag closes another element");
                    return;
                }
                if let Some((_, start, name)) = taking.take_if(|(depth, ..)| names.len() == *depth) {
                    units.push(Unit { start, end: t.end, table: name == "tbl", chunk: name == "altChunk" });
                }
                if done.is_none() && found.as_ref().is_some_and(|(depth, ..)| names.len() == *depth) {
                    done = Some(t.start);
                }
            }
        }
    })?;
    if let Some(why) = wrong {
        return Err(malformed(why));
    }
    if !names.is_empty() {
        return Err(malformed("an element is not closed"));
    }
    match (found, done) {
        (Some((_, start, prefix)), Some(end)) if start <= end => Ok(Flow { start, end, units, prefix }),
        _ => Err(Unpatchable::NoMain),
    }
}

/// Whether the text of a field with this instruction is what somebody typed, and not something a program works out again: the text of a link, a
/// form field, a citation of an add-in. The text of any other field is replaced when the field is updated, a date as soon as the file opens.
pub(crate) fn is_typed_field(instruction: &str) -> bool {
    let name = instruction.trim_start().split(|c: char| c.is_whitespace() || c == '\\').next().unwrap_or_default().to_ascii_uppercase();
    matches!(name.as_str(), "HYPERLINK" | "FORMTEXT" | "FORMCHECKBOX" | "FORMDROPDOWN" | "ADDIN" | "MACROBUTTON" | "GOTOBUTTON")
}

/// The start of a content control without what would replace a text typed into it: the link to stored data, whose text a program puts in when
/// it opens the file, and the mark that the text is only a hint.
pub(crate) fn unbound(open: &str) -> String {
    let mut out = String::with_capacity(open.len());
    let mut from = 0;
    let mut skipping: Option<(String, usize)> = None;
    let mut cuts: Vec<(usize, usize)> = Vec::new();
    let _ = scan(open, |t| {
        let local = t.name.rsplit(':').next().unwrap_or(t.name);
        match (&skipping, t.kind) {
            (None, Kind::SelfClosing) if matches!(local, "dataBinding" | "showingPlcHdr") => cuts.push((t.start, t.end)),
            (None, Kind::Open) if matches!(local, "dataBinding" | "showingPlcHdr") => skipping = Some((t.name.to_string(), t.start)),
            (Some((name, start)), Kind::Close) if name == t.name => {
                cuts.push((*start, t.end));
                skipping = None;
            }
            _ => {}
        }
    });
    for (start, end) in cuts {
        out.push_str(&open[from..start]);
        from = end;
    }
    out.push_str(&open[from..]);
    out
}

// ---- paragraphs ----

/// The part of a complex field an atom is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FieldPart {
    Begin,
    Instr,
    Separate,
    End,
}

/// What an atom is.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum What<'a> {
    /// One character of a `<w:t>`.
    Char(char),
    /// Shown text that is an element: a tab, a line break, a symbol, an equation.
    Fixed { xml: &'a str, text: String },
    /// A page or column break.
    Break { xml: &'a str, page: bool },
    /// A drawing with a picture: the relationship of its first picture, and whether it stands in the line.
    Drawing { xml: &'a str, embed: String, inline: bool },
    Field(FieldPart, &'a str),
    /// The start or the end of a range (a bookmark, a comment, a permission): its kind and its id.
    Range { xml: &'a str, kind: String, id: String, start: bool },
    /// The mark of a footnote, an endnote or a comment (`comment`: its id).
    Note { xml: &'a str, comment: Option<String> },
    /// Something the editor does not show and a person would miss: a text box, a shape, a chart, an embedded object, an unknown element.
    Object { xml: &'a str },
    /// Something that means nothing without the text around it: deleted text, a spelling mark, where a page ended the last time.
    Local { xml: &'a str },
    /// The end of a content control, which stays when its text goes.
    Keeper,
}

/// An atom with the run it is in and the innermost wrapper around it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Atom<'a> {
    pub(crate) what: What<'a>,
    pub(crate) run: Option<usize>,
    pub(crate) wrap: Option<usize>,
}

/// A run: its start tag and its properties.
#[derive(Debug, Clone)]
pub(crate) struct RunOf<'a> {
    pub(crate) open: &'a str,
    pub(crate) rpr: Option<&'a str>,
}

/// What a wrapper is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WrapKind {
    Link,
    Field,
    Control,
    Other,
}

/// An element around runs: everything before its content, and everything after it.
#[derive(Debug, Clone)]
pub(crate) struct Wrap<'a> {
    pub(crate) open: &'a str,
    pub(crate) close: &'a str,
    pub(crate) kind: WrapKind,
    pub(crate) parent: Option<usize>,
}

/// A paragraph of the file.
#[derive(Debug, Clone)]
pub(crate) struct Para<'a> {
    pub(crate) open: &'a str,
    pub(crate) ppr: Option<&'a str>,
    pub(crate) atoms: Vec<Atom<'a>>,
    pub(crate) runs: Vec<RunOf<'a>>,
    pub(crate) wraps: Vec<Wrap<'a>>,
}

/// A stretch of a paragraph between hard breaks, as the reader cuts it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Segment {
    pub(crate) text: Vec<char>,
    /// The atom each character comes from.
    pub(crate) atom: Vec<usize>,
    /// The atoms of the stretch: from, to (exclusive).
    pub(crate) range: (usize, usize),
    /// The break after it, when it is a page break.
    pub(crate) brk: Option<(usize, bool)>,
}

/// The elements that mark a place between runs and come in pairs: name, whether it is the start, the kind.
static RANGES: [(&str, bool, &str); 16] = [
    ("bookmarkStart", true, "bookmark"),
    ("bookmarkEnd", false, "bookmark"),
    ("commentRangeStart", true, "comment"),
    ("commentRangeEnd", false, "comment"),
    ("permStart", true, "perm"),
    ("permEnd", false, "perm"),
    ("moveFromRangeStart", true, "moveFrom"),
    ("moveFromRangeEnd", false, "moveFrom"),
    ("moveToRangeStart", true, "moveTo"),
    ("moveToRangeEnd", false, "moveTo"),
    ("customXmlInsRangeStart", true, "xmlIns"),
    ("customXmlInsRangeEnd", false, "xmlIns"),
    ("customXmlDelRangeStart", true, "xmlDel"),
    ("customXmlDelRangeEnd", false, "xmlDel"),
    ("customXmlMoveToRangeStart", true, "xmlTo"),
    ("customXmlMoveToRangeEnd", false, "xmlTo"),
];

/// The range an element marks, `None` for any other element.
pub(crate) fn range_of(tree: &Tree<'_>, at: usize) -> Option<(String, String, bool)> {
    let local = tree.local(at);
    RANGES.iter().find(|(name, ..)| *name == local).map(|(_, start, kind)| ((*kind).to_string(), tree.attr(at, "id").unwrap_or_default(), *start))
}

/// Whether the toggle element `at` is on.
fn is_on(tree: &Tree<'_>, at: usize) -> bool {
    !tree.attr(at, "val").is_some_and(|v| matches!(v.as_str(), "0" | "false" | "off"))
}

/// The first picture relationship in the piece, and whether the drawing stands in the line.
fn picture_in(xml: &str) -> Option<(String, bool)> {
    let mut embed: Option<String> = None;
    let mut inline = true;
    let mut boxed = false;
    let _ = scan(xml, |t| {
        if t.kind == Kind::Close {
            return;
        }
        match t.local() {
            "anchor" => inline = false,
            "txbxContent" => boxed = true,
            "blip" if embed.is_none() => embed = attr_of(t.attrs, "embed"),
            "imagedata" if embed.is_none() => embed = attr_of(t.attrs, "id"),
            _ => {}
        }
    });
    embed.filter(|_| !boxed).map(|e| (e, inline))
}

struct Reader<'t, 'a> {
    tree: &'t Tree<'a>,
    atoms: Vec<Atom<'a>>,
    runs: Vec<RunOf<'a>>,
    wraps: Vec<Wrap<'a>>,
}

impl<'a> Reader<'_, 'a> {
    fn push(&mut self, what: What<'a>, run: Option<usize>, wrap: Option<usize>) {
        self.atoms.push(Atom { what, run, wrap });
    }

    /// The content of a run.
    fn run(&mut self, at: usize, wrap: Option<usize>) {
        let tree = self.tree;
        let children = tree.children(at);
        let rpr = children.iter().copied().find(|&c| tree.local(c) == "rPr");
        let hidden = rpr.and_then(|r| tree.child(r, "vanish")).is_some_and(|v| is_on(tree, v));
        self.runs.push(RunOf { open: tree.start_tag(at), rpr: rpr.map(|r| tree.outer(r)) });
        let run = Some(self.runs.len() - 1);
        for c in children {
            let xml = tree.outer(c);
            let fixed = |text: &str| What::Fixed { xml, text: text.to_string() };
            let what = match tree.local(c) {
                "rPr" => continue,
                "fldChar" => match tree.attr(c, "fldCharType").as_deref() {
                    Some("begin") => What::Field(FieldPart::Begin, xml),
                    Some("separate") => What::Field(FieldPart::Separate, xml),
                    _ => What::Field(FieldPart::End, xml),
                },
                "instrText" => What::Field(FieldPart::Instr, xml),
                "footnoteReference" | "endnoteReference" => What::Note { xml, comment: None },
                "commentReference" => What::Note { xml, comment: Some(tree.attr(c, "id").unwrap_or_default()) },
                "lastRenderedPageBreak" | "softHyphen" | "delText" | "delInstrText" | "annotationRef" | "footnoteRef" | "endnoteRef" => What::Local { xml },
                "t" if !hidden => {
                    for ch in text_of(tree.inner(c)).chars() {
                        self.push(What::Char(ch), run, wrap);
                    }
                    continue;
                }
                "tab" if !hidden => fixed("\t"),
                "cr" if !hidden => fixed("\n"),
                "noBreakHyphen" if !hidden => fixed("\u{2011}"),
                "sym" if !hidden => {
                    let ch = tree.attr(c, "char").and_then(|v| u32::from_str_radix(&v, 16).ok()).and_then(char::from_u32);
                    What::Fixed { xml, text: ch.map(String::from).unwrap_or_default() }
                }
                "br" => match tree.attr(c, "type").as_deref() {
                    Some("page") => What::Break { xml, page: true },
                    Some("column") => What::Break { xml, page: false },
                    _ if hidden => What::Local { xml },
                    _ => fixed("\n"),
                },
                "t" | "tab" | "cr" | "noBreakHyphen" | "sym" => What::Local { xml },
                "drawing" | "pict" | "AlternateContent" => match picture_in(xml) {
                    Some((embed, inline)) => What::Drawing { xml, embed, inline },
                    None => What::Object { xml },
                },
                _ => match range_of(tree, c) {
                    Some((kind, id, start)) => What::Range { xml, kind, id, start },
                    None => What::Object { xml },
                },
            };
            self.push(what, run, wrap);
        }
    }

    /// The content of a paragraph or of a wrapper in it.
    fn content(&mut self, children: &[usize], wrap: Option<usize>, depth: usize) -> Result<(), Unpatchable> {
        if depth > MAX_WRAPS {
            return Err(malformed("the wrappers of a paragraph are nested too deep"));
        }
        let tree = self.tree;
        for &c in children {
            let xml = tree.outer(c);
            let local = tree.local(c);
            match local {
                "pPr" => {}
                "r" => self.run(c, wrap),
                "hyperlink" | "ins" | "moveTo" | "fldSimple" | "smartTag" | "bdo" | "dir" | "customXml" | "sdt" => {
                    // the element whose children are the content
                    let holder = if local == "sdt" { tree.child(c, "sdtContent") } else { Some(c) };
                    let Some(holder) = holder else {
                        self.push(What::Object { xml }, None, wrap);
                        continue;
                    };
                    let (start, end) = tree.span(c);
                    let inside: Vec<usize> = tree.children(holder).into_iter().filter(|&i| local == "sdt" || !matches!(tree.local(i), "smartTagPr" | "customXmlPr" | "fldData")).collect();
                    // everything up to the first child of the content is the opening
                    let body = tree.tags[holder].end;
                    let content_start = inside.first().map_or_else(|| body + tree.inner(holder).len(), |&i| tree.tags[i].start);
                    let content_end = inside.last().map_or(content_start, |&i| tree.span(i).1);
                    if tree.tags[holder].kind == Kind::SelfClosing {
                        self.push(What::Object { xml }, None, wrap);
                        continue;
                    }
                    let kind = match local {
                        "hyperlink" => WrapKind::Link,
                        "fldSimple" if tree.attr(c, "instr").is_some_and(|i| i.trim_start().to_ascii_uppercase().starts_with("HYPERLINK")) => WrapKind::Link,
                        "fldSimple" if tree.attr(c, "instr").is_some_and(|i| is_typed_field(&i)) => WrapKind::Other,
                        "fldSimple" => WrapKind::Field,
                        "sdt" => WrapKind::Control,
                        _ => WrapKind::Other,
                    };
                    self.wraps.push(Wrap { open: &tree.xml[start..content_start], close: &tree.xml[content_end..end], kind, parent: wrap });
                    let me = Some(self.wraps.len() - 1);
                    self.content(&inside, me, depth + 1)?;
                    if kind == WrapKind::Control {
                        self.push(What::Keeper, None, me);
                    }
                }
                "oMath" | "oMathPara" => {
                    let mut text = String::new();
                    let math = Tree::parse(xml)?;
                    for (i, t) in math.tags.iter().enumerate() {
                        if t.kind == Kind::Open && t.local() == "t" {
                            text.push_str(&text_of(math.inner(i)));
                        }
                    }
                    self.push(What::Fixed { xml, text }, None, wrap);
                }
                "del" | "moveFrom" | "proofErr" => self.push(What::Local { xml }, None, wrap),
                _ => {
                    let what = match range_of(tree, c) {
                        Some((kind, id, start)) => What::Range { xml, kind, id, start },
                        None => What::Object { xml },
                    };
                    self.push(what, None, wrap);
                }
            }
        }
        Ok(())
    }
}

impl Atom<'_> {
    /// Whether it is a sign of a symbol font: the file has its number in the font, and the reader gives the sign that looks like it.
    pub(crate) fn is_sign(&self) -> bool {
        match &self.what {
            What::Fixed { xml, .. } => xml.contains("sym"),
            What::Char(c) => ('\u{F000}'..='\u{F0FF}').contains(c),
            _ => false,
        }
    }
}

impl<'a> Para<'a> {
    /// The paragraph that is the first element of `xml`.
    pub(crate) fn parse(xml: &'a str) -> Result<Self, Unpatchable> {
        let tree = Tree::parse(xml)?;
        let root = tree.roots().into_iter().next().filter(|&r| tree.local(r) == "p").ok_or_else(|| malformed("no paragraph"))?;
        let children = tree.children(root);
        let ppr = children.iter().copied().find(|&c| tree.local(c) == "pPr").map(|c| tree.outer(c));
        let mut reader = Reader { tree: &tree, atoms: Vec::new(), runs: Vec::new(), wraps: Vec::new() };
        reader.content(&children, None, 0)?;
        let Reader { atoms, runs, wraps, .. } = reader;
        Ok(Self { open: tree.start_tag(root), ppr, atoms, runs, wraps })
    }

    /// The paragraph cut at its hard breaks.
    pub(crate) fn segments(&self) -> Vec<Segment> {
        let mut out = vec![Segment::default()];
        for (i, atom) in self.atoms.iter().enumerate() {
            let last = out.len() - 1;
            match &atom.what {
                What::Char(ch) => {
                    out[last].text.push(*ch);
                    out[last].atom.push(i);
                }
                What::Fixed { text, .. } => {
                    for ch in text.chars() {
                        out[last].text.push(ch);
                        out[last].atom.push(i);
                    }
                }
                What::Break { page, .. } => {
                    out[last].range.1 = i;
                    out[last].brk = Some((i, *page));
                    out.push(Segment { range: (i + 1, i + 1), ..Segment::default() });
                    continue;
                }
                _ => {}
            }
            out[last].range.1 = i + 1;
        }
        out
    }

    /// The paragraph as one stretch, its hard breaks things in the text (a heading and a list item are read that way).
    pub(crate) fn whole(&self) -> Segment {
        let mut all = Segment { range: (0, self.atoms.len()), ..Segment::default() };
        for s in self.segments() {
            all.text.extend(s.text);
            all.atom.extend(s.atom);
        }
        all
    }

    /// The complex fields that begin and end in the paragraph, as the places of their first and last atom, inner ones first; and the atoms of
    /// fields that do not.
    pub(crate) fn fields(&self) -> (Vec<(usize, usize)>, Vec<usize>) {
        let mut open: Vec<Vec<usize>> = Vec::new();
        let mut whole = Vec::new();
        let mut parts = Vec::new();
        for (i, atom) in self.atoms.iter().enumerate() {
            let What::Field(part, _) = &atom.what else { continue };
            match part {
                FieldPart::Begin => open.push(vec![i]),
                FieldPart::End => match open.pop() {
                    Some(field) => whole.push((field[0], i)),
                    None => parts.push(i),
                },
                FieldPart::Instr | FieldPart::Separate => match open.last_mut() {
                    Some(field) => field.push(i),
                    None => parts.push(i),
                },
            }
        }
        parts.extend(open.into_iter().flatten());
        parts.sort_unstable();
        (whole, parts)
    }

    /// The instruction of the complex field between the atoms `from` and `to`.
    pub(crate) fn instruction(&self, from: usize, to: usize) -> String {
        let mut depth = 0;
        let mut out = String::new();
        for atom in &self.atoms[from..=to] {
            match &atom.what {
                What::Field(FieldPart::Begin, _) => depth += 1,
                What::Field(FieldPart::End, _) => depth -= 1,
                What::Field(FieldPart::Instr, xml) if depth == 1 => {
                    let inner = xml.find('>').map_or("", |a| &xml[a + 1..]);
                    out.push_str(&text_of(&inner[..inner.rfind("</").unwrap_or(inner.len())]));
                }
                _ => {}
            }
        }
        out
    }

    /// How many fields the paragraph opens more than it closes (below 0: it closes fields of paragraphs before it).
    pub(crate) fn field_balance(&self) -> i32 {
        self.atoms.iter().fold(0, |n, a| match a.what {
            What::Field(FieldPart::Begin, _) => n + 1,
            What::Field(FieldPart::End, _) => n - 1,
            _ => n,
        })
    }
}

/// The children of a properties element (`<w:pPr>`, `<w:rPr>`): local name and text.
pub(crate) type Children = Vec<(String, String)>;

/// The children of the properties element `xml`; none for an empty text.
pub(crate) fn children_of(xml: &str) -> Result<Children, Unpatchable> {
    if xml.is_empty() {
        return Ok(Vec::new());
    }
    let tree = Tree::parse(xml)?;
    let Some(root) = tree.roots().first().copied() else { return Ok(Vec::new()) };
    Ok(tree.children(root).into_iter().map(|c| (tree.local(c).to_string(), tree.outer(c).to_string())).collect())
}

/// `element` in the place of the children called `names`, or in the place that `order` gives `local`.
pub(crate) fn put(children: &mut Children, order: &[&str], names: &[&str], local: &str, element: String) {
    children.retain(|(name, _)| !names.contains(&name.as_str()));
    let rank = |name: &str| order.iter().position(|n| *n == name).unwrap_or(usize::MAX);
    let at = children.iter().position(|(name, _)| rank(name) > rank(local)).unwrap_or(children.len());
    children.insert(at, (local.to_string(), element));
}

/// The properties element called `local` with these children; nothing when there are none.
pub(crate) fn element_of(prefix: &str, local: &str, children: &Children) -> String {
    if children.is_empty() {
        return String::new();
    }
    let inner: String = children.iter().map(|(_, text)| text.as_str()).collect();
    format!("<{prefix}{local}>{inner}</{prefix}{local}>")
}

/// The attribute `name` of the only element of `xml`.
pub(crate) fn attr_in(xml: &str, name: &str) -> Option<String> {
    let mut found = None;
    let _ = scan(xml, |t| {
        if found.is_none() && t.kind != Kind::Close {
            found = Some(attr_of(t.attrs, name));
        }
    });
    found.flatten()
}

#[cfg(test)]
#[path = "wml_test.rs"]
mod wml_test;
