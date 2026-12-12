//! Changing how cells look in an Excel file without writing the file again.
//!
//! The look of a cell is a number in the sheet part (`s="7"`). It points into the cell formats of `xl/styles.xml`, which point into the
//! fonts, fills, borders and number formats. A change of look is a new cell format. [`StyleBook`] adds it to the style sheet: the new font,
//! fill, number format and cell format are written after the ones the file has, so every number that is in the file keeps its meaning. A new
//! entry that equals an old one is not added twice. What a cell format has besides the changed look (borders, protection, the parent format)
//! is copied from the format the cell had.

use std::collections::HashMap;

use crate::xlsx_patch::{attributes, escape, scan, Attrs, Kind, Unpatchable};

/// What to change in the look of a cell. A field that is `None` stays as the cell has it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Look {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    /// The size in points.
    pub font_size: Option<i32>,
    /// `#RRGGBB`; `Some(None)` is the automatic color.
    pub font_color: Option<Option<String>>,
    /// `#RRGGBB`; `Some(None)` is no fill.
    pub fill: Option<Option<String>>,
    /// `general`, `left`, `center` or `right`.
    pub h_align: Option<String>,
    /// `bottom`, `center` or `top`.
    pub v_align: Option<String>,
    pub wrap: Option<bool>,
    /// A number format code (`general`, `0.00`, `#,##0`, `0%`, `yyyy-mm-dd`).
    pub num_fmt: Option<String>,
}

impl Look {
    /// Whether the look changes nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    fn changes_font(&self) -> bool {
        self.bold.is_some() || self.italic.is_some() || self.underline.is_some() || self.strike.is_some() || self.font_size.is_some() || self.font_color.is_some()
    }
}

/// The number formats Excel has built in, by their code.
static BUILT_IN_FORMATS: [(&str, u32); 19] = [
    ("0", 1),
    ("0.00", 2),
    ("#,##0", 3),
    ("#,##0.00", 4),
    ("0%", 9),
    ("0.00%", 10),
    ("0.00E+00", 11),
    ("# ?/?", 12),
    ("# ??/??", 13),
    ("mm-dd-yy", 14),
    ("d-mmm-yy", 15),
    ("d-mmm", 16),
    ("mmm-yy", 17),
    ("h:mm AM/PM", 18),
    ("h:mm:ss AM/PM", 19),
    ("h:mm", 20),
    ("h:mm:ss", 21),
    ("m/d/yy h:mm", 22),
    ("@", 49),
];

/// The order the children of a font have in Excel's own files.
static FONT_ORDER: [&str; 15] = ["b", "i", "strike", "condense", "extend", "outline", "shadow", "u", "vertAlign", "sz", "color", "name", "family", "charset", "scheme"];

fn bad(what: &str) -> Unpatchable {
    Unpatchable::Malformed(format!("the style sheet: {what}"))
}

/// One collection of the style sheet: where its tags are and where its children are.
struct Section {
    /// The start and the end of the open tag (of the whole tag for an empty `<x/>`).
    open: (usize, usize),
    /// The start of the close tag; the end of the open tag for an empty `<x/>`.
    close: usize,
    empty: bool,
    children: Vec<(usize, usize)>,
    /// The namespace prefix of the elements with its colon, empty for the usual default namespace.
    prefix: String,
}

fn section(xml: &str, name: &str) -> Result<Option<Section>, Unpatchable> {
    let mut found: Option<Section> = None;
    let mut inside = false;
    let mut done = false;
    let mut depth = 0usize;
    let mut child_start = 0usize;
    scan(xml, |t| {
        if done {
            return;
        }
        if !inside {
            if t.local() == name && t.kind != Kind::Close {
                let empty = t.kind == Kind::SelfClosing;
                let prefix = t.name.strip_suffix(name).unwrap_or_default().to_string();
                found = Some(Section { open: (t.start, t.end), close: t.end, empty, children: Vec::new(), prefix });
                if empty {
                    done = true;
                } else {
                    inside = true;
                }
            }
            return;
        }
        let Some(section) = found.as_mut() else { return };
        match t.kind {
            Kind::Open => {
                if depth == 0 {
                    child_start = t.start;
                }
                depth += 1;
            }
            Kind::SelfClosing => {
                if depth == 0 {
                    section.children.push((t.start, t.end));
                }
            }
            Kind::Close => {
                if depth == 0 {
                    section.close = t.start;
                    inside = false;
                    done = true;
                } else {
                    depth -= 1;
                    if depth == 0 {
                        section.children.push((child_start, t.end));
                    }
                }
            }
        }
    })?;
    if inside {
        return Err(bad(&format!("{name} is not closed")));
    }
    Ok(found)
}

/// `tag` (an open tag without its closing `>` or `/>`, or with it) with the value of `count` set to `count`.
fn set_count(tag: &str, count: usize) -> String {
    for quote in ['"', '\''] {
        let key = format!(" count={quote}");
        if let Some(at) = tag.find(&key) {
            let from = at + key.len();
            if let Some(len) = tag[from..].find(quote) {
                return format!("{}{count}{}", &tag[..from], &tag[from + len..]);
            }
        }
    }
    let name_end = tag[1..].find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/').map_or(tag.len(), |e| e + 1);
    format!("{} count=\"{count}\"{}", &tag[..name_end], &tag[name_end..])
}

/// The attributes of the first tag of `text`.
fn attrs_of(text: &str) -> Vec<(String, String)> {
    let mut found: Option<Vec<(String, String)>> = None;
    let _ = scan(text, |t| {
        if found.is_none() {
            found = Some(attributes(t.attrs));
        }
    });
    found.unwrap_or_default()
}

/// The attribute `name` in `attrs`, set to `value` (added when it is not there) or removed (`None`).
fn put(attrs: &mut Vec<(String, String)>, name: &str, value: Option<String>) {
    attrs.retain(|(k, _)| k != name);
    if let Some(value) = value {
        attrs.push((name.to_string(), value));
    }
}

fn attr_text(attrs: &[(String, String)]) -> String {
    attrs.iter().map(|(k, v)| format!(" {k}=\"{}\"", escape(v).replace('"', "&quot;"))).collect()
}

/// `#RRGGBB` as the `FFRRGGBB` of the file.
pub(crate) fn argb(color: &str) -> Result<String, Unpatchable> {
    let hex = color.strip_prefix('#').unwrap_or(color);
    if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(format!("FF{}", hex.to_ascii_uppercase()))
    } else {
        Err(Unpatchable::BadValue(format!("the color {color}")))
    }
}

/// The font `base` with the changes of `look`.
fn font_variant(base: &str, look: &Look, p: &str) -> Result<String, Unpatchable> {
    let mut kids: Vec<(String, String)> = Vec::new();
    let mut depth = 0usize;
    let mut nested = false;
    let mut first = true;
    scan(base, |t| {
        if first {
            first = false;
            return;
        }
        match t.kind {
            Kind::SelfClosing if depth == 0 => kids.push((t.local().to_string(), base[t.start..t.end].to_string())),
            Kind::SelfClosing => {}
            Kind::Open => {
                nested = true;
                depth += 1;
            }
            Kind::Close => depth = depth.saturating_sub(1),
        }
    })?;
    if nested {
        return Err(bad("a font with elements inside its elements"));
    }
    fn set(kids: &mut Vec<(String, String)>, name: &str, text: Option<String>) {
        kids.retain(|(n, _)| n != name);
        if let Some(text) = text {
            kids.push((name.to_string(), text));
        }
    }
    if let Some(on) = look.bold {
        set(&mut kids, "b", on.then(|| format!("<{p}b/>")));
    }
    if let Some(on) = look.italic {
        set(&mut kids, "i", on.then(|| format!("<{p}i/>")));
    }
    if let Some(on) = look.strike {
        set(&mut kids, "strike", on.then(|| format!("<{p}strike/>")));
    }
    if let Some(on) = look.underline {
        // an underline the file has (single, double) stays when it is asked for
        if !(on && kids.iter().any(|(n, _)| n == "u")) {
            set(&mut kids, "u", on.then(|| format!("<{p}u/>")));
        }
    }
    if let Some(size) = look.font_size {
        set(&mut kids, "sz", Some(format!("<{p}sz val=\"{size}\"/>")));
    }
    if let Some(color) = &look.font_color {
        let text = match color {
            Some(c) => Some(format!("<{p}color rgb=\"{}\"/>", argb(c)?)),
            None => None,
        };
        set(&mut kids, "color", text);
    }
    kids.sort_by_key(|(n, _)| FONT_ORDER.iter().position(|o| o == n).unwrap_or(FONT_ORDER.len()));
    let body: String = kids.iter().map(|(_, t)| t.as_str()).collect();
    Ok(format!("<{p}font>{body}</{p}font>"))
}

/// The cell format `base` (a whole `<xf>` element) split into its attributes and the elements inside.
fn split_xf(text: &str) -> Result<(Attrs, Vec<String>), Unpatchable> {
    let mut attrs: Option<Attrs> = None;
    let mut kids: Vec<String> = Vec::new();
    let mut depth = 0usize;
    let mut child_start = 0usize;
    scan(text, |t| {
        if attrs.is_none() {
            attrs = Some(attributes(t.attrs));
            return;
        }
        match t.kind {
            Kind::Open => {
                if depth == 0 {
                    child_start = t.start;
                }
                depth += 1;
            }
            Kind::SelfClosing => {
                if depth == 0 {
                    kids.push(text[t.start..t.end].to_string());
                }
            }
            Kind::Close => {
                if depth > 0 {
                    depth -= 1;
                    if depth == 0 {
                        kids.push(text[child_start..t.end].to_string());
                    }
                }
            }
        }
    })?;
    Ok((attrs.ok_or_else(|| bad("a cell format without a tag"))?, kids))
}

/// The style sheet of a workbook, with the cell formats added that the changes of look need.
pub struct StyleBook {
    xml: String,
    fonts: Section,
    fills: Section,
    xfs: Section,
    num_fmts: Option<Section>,
    new_fonts: Vec<String>,
    new_fills: Vec<String>,
    new_xfs: Vec<String>,
    new_num_fmts: Vec<(u32, String)>,
    next_format_id: u32,
    made: HashMap<(Option<u32>, Look), u32>,
}

impl StyleBook {
    /// Reads the style sheet `xml`.
    ///
    /// # Errors
    /// [`Unpatchable::Malformed`] when it is no style sheet this reads (no fonts, fills or cell formats).
    pub fn open(xml: &str) -> Result<Self, Unpatchable> {
        let fonts = section(xml, "fonts")?.ok_or_else(|| bad("there are no fonts"))?;
        let fills = section(xml, "fills")?.ok_or_else(|| bad("there are no fills"))?;
        let xfs = section(xml, "cellXfs")?.ok_or_else(|| bad("there are no cell formats"))?;
        let num_fmts = section(xml, "numFmts")?;
        let mut next_format_id = 164;
        if let Some(sec) = &num_fmts {
            for &(start, end) in &sec.children {
                if let Some(id) = attrs_of(&xml[start..end]).iter().find(|(k, _)| k == "numFmtId").and_then(|(_, v)| v.parse::<u32>().ok()) {
                    next_format_id = next_format_id.max(id.saturating_add(1));
                }
            }
        }
        Ok(Self {
            xml: xml.to_string(),
            fonts,
            fills,
            xfs,
            num_fmts,
            new_fonts: Vec::new(),
            new_fills: Vec::new(),
            new_xfs: Vec::new(),
            new_num_fmts: Vec::new(),
            next_format_id,
            made: HashMap::new(),
        })
    }

    fn text_at<'a>(&'a self, section: &Section, added: &'a [String], index: usize) -> Option<&'a str> {
        match section.children.get(index) {
            Some(&(start, end)) => Some(&self.xml[start..end]),
            None => added.get(index - section.children.len()).map(String::as_str),
        }
    }

    /// The index of `text` among the entries of a collection, added when it is new.
    fn index_of(section: &Section, xml: &str, added: &mut Vec<String>, text: String) -> u32 {
        let found = section.children.iter().position(|&(s, e)| xml[s..e] == text).or_else(|| added.iter().position(|a| *a == text).map(|i| i + section.children.len()));
        let index = match found {
            Some(index) => index,
            None => {
                added.push(text);
                section.children.len() + added.len() - 1
            }
        };
        u32::try_from(index).unwrap_or(u32::MAX)
    }

    fn format_id(&mut self, code: &str) -> u32 {
        if code.eq_ignore_ascii_case("general") {
            return 0;
        }
        if let Some((_, id)) = BUILT_IN_FORMATS.iter().find(|(c, _)| c.eq_ignore_ascii_case(code)) {
            return *id;
        }
        if let Some(sec) = &self.num_fmts {
            for &(start, end) in &sec.children {
                let attrs = attrs_of(&self.xml[start..end]);
                let same = attrs.iter().any(|(k, v)| k == "formatCode" && v == code);
                if let (true, Some(id)) = (same, attrs.iter().find(|(k, _)| k == "numFmtId").and_then(|(_, v)| v.parse::<u32>().ok())) {
                    return id;
                }
            }
        }
        if let Some((id, _)) = self.new_num_fmts.iter().find(|(_, c)| c == code) {
            return *id;
        }
        let id = self.next_format_id;
        self.next_format_id += 1;
        self.new_num_fmts.push((id, code.to_string()));
        id
    }

    /// The index of the cell format that a cell with the format `base` (`None`: the first one) has when `look` is changed.
    ///
    /// # Errors
    /// [`Unpatchable`] when the format `base` is not in the style sheet, or a part of it is not one this reads.
    pub fn style_for(&mut self, base: Option<u32>, look: &Look) -> Result<u32, Unpatchable> {
        let base_index = base.unwrap_or(0);
        if look.is_empty() {
            return Ok(base_index);
        }
        if let Some(&done) = self.made.get(&(base, look.clone())) {
            return Ok(done);
        }
        let base_xf = self.text_at(&self.xfs, &self.new_xfs, base_index as usize).ok_or_else(|| bad("a cell format the file does not have"))?.to_string();
        let (mut attrs, mut kids) = split_xf(&base_xf)?;
        let number = |attrs: &[(String, String)], name: &str| attrs.iter().find(|(k, _)| k == name).and_then(|(_, v)| v.parse::<usize>().ok()).unwrap_or(0);
        let p = self.xfs.prefix.clone();
        if look.changes_font() {
            let font_id = number(&attrs, "fontId");
            let base_font = self.text_at(&self.fonts, &self.new_fonts, font_id).ok_or_else(|| bad("a font the file does not have"))?.to_string();
            let text = font_variant(&base_font, look, &self.fonts.prefix)?;
            let index = Self::index_of(&self.fonts, &self.xml, &mut self.new_fonts, text);
            put(&mut attrs, "fontId", Some(index.to_string()));
            put(&mut attrs, "applyFont", Some("1".to_string()));
        }
        if let Some(fill) = &look.fill {
            let index = match fill {
                None => 0,
                Some(color) => {
                    let fp = self.fills.prefix.clone();
                    let text = format!("<{fp}fill><{fp}patternFill patternType=\"solid\"><{fp}fgColor rgb=\"{}\"/><{fp}bgColor indexed=\"64\"/></{fp}patternFill></{fp}fill>", argb(color)?);
                    Self::index_of(&self.fills, &self.xml, &mut self.new_fills, text)
                }
            };
            put(&mut attrs, "fillId", Some(index.to_string()));
            put(&mut attrs, "applyFill", Some("1".to_string()));
        }
        if let Some(code) = &look.num_fmt {
            let id = self.format_id(code);
            put(&mut attrs, "numFmtId", Some(id.to_string()));
            put(&mut attrs, "applyNumberFormat", Some("1".to_string()));
        }
        if look.h_align.is_some() || look.v_align.is_some() || look.wrap.is_some() {
            let at = kids.iter().position(|k| k.starts_with(&format!("<{p}alignment")));
            let mut align = at.map(|i| attrs_of(&kids[i])).unwrap_or_default();
            if let Some(h) = &look.h_align {
                put(&mut align, "horizontal", (h != "general").then(|| h.clone()));
            }
            if let Some(v) = &look.v_align {
                put(&mut align, "vertical", (v != "bottom").then(|| v.clone()));
            }
            if let Some(wrap) = look.wrap {
                put(&mut align, "wrapText", wrap.then(|| "1".to_string()));
            }
            let element = (!align.is_empty()).then(|| format!("<{p}alignment{}/>", attr_text(&align)));
            match (at, element) {
                (Some(i), Some(e)) => kids[i] = e,
                (Some(i), None) => {
                    kids.remove(i);
                }
                (None, Some(e)) => kids.insert(0, e),
                (None, None) => {}
            }
            put(&mut attrs, "applyAlignment", Some("1".to_string()));
        }
        let text = if kids.is_empty() { format!("<{p}xf{}/>", attr_text(&attrs)) } else { format!("<{p}xf{}>{}</{p}xf>", attr_text(&attrs), kids.concat()) };
        let index = Self::index_of(&self.xfs, &self.xml, &mut self.new_xfs, text);
        self.made.insert((base, look.clone()), index);
        Ok(index)
    }

    /// The style sheet with everything that was added, `None` when nothing was.
    #[must_use]
    pub fn finish(&self) -> Option<String> {
        let mut splices: Vec<Splice> = Vec::new();
        let xml = self.xml.as_str();
        grow(&mut splices, xml, &self.fonts, "fonts", &self.new_fonts.concat(), self.fonts.children.len() + self.new_fonts.len());
        grow(&mut splices, xml, &self.fills, "fills", &self.new_fills.concat(), self.fills.children.len() + self.new_fills.len());
        grow(&mut splices, xml, &self.xfs, "cellXfs", &self.new_xfs.concat(), self.xfs.children.len() + self.new_xfs.len());
        if !self.new_num_fmts.is_empty() {
            let p = &self.fonts.prefix;
            let entries: String = self.new_num_fmts.iter().map(|(id, code)| format!("<{p}numFmt numFmtId=\"{id}\" formatCode=\"{}\"/>", escape(code).replace('"', "&quot;"))).collect();
            match &self.num_fmts {
                Some(section) => grow(&mut splices, xml, section, "numFmts", &entries, section.children.len() + self.new_num_fmts.len()),
                None => splices.push(Splice { start: self.fonts.open.0, end: self.fonts.open.0, text: format!("<{p}numFmts count=\"{}\">{entries}</{p}numFmts>", self.new_num_fmts.len()) }),
            }
        }
        if splices.is_empty() {
            return None;
        }
        // from the end of the text; at one place a replacement goes before an insertion
        let mut order: Vec<usize> = (0..splices.len()).collect();
        order.sort_by_key(|&k| (std::cmp::Reverse(splices[k].start), splices[k].start == splices[k].end, std::cmp::Reverse(k)));
        let mut out = self.xml.clone();
        for k in order {
            let s = &splices[k];
            out.replace_range(s.start..s.end, &s.text);
        }
        Some(out)
    }
}

/// One change of the style sheet's text: the range `start..end` becomes `text`.
struct Splice {
    start: usize,
    end: usize,
    text: String,
}

/// A collection that got entries: its count is set, and the entries go before its close tag (an empty `<x/>` is opened for them).
fn grow(splices: &mut Vec<Splice>, xml: &str, section: &Section, name: &str, added: &str, total: usize) {
    if added.is_empty() {
        return;
    }
    let open = &xml[section.open.0..section.open.1];
    if section.empty {
        let inner = open.strip_suffix("/>").unwrap_or(open).trim_end();
        splices.push(Splice { start: section.open.0, end: section.open.1, text: format!("{}>{added}</{}{name}>", set_count(inner, total), section.prefix) });
    } else {
        splices.push(Splice { start: section.open.0, end: section.open.1, text: set_count(open, total) });
        splices.push(Splice { start: section.close, end: section.close, text: added.to_string() });
    }
}

#[cfg(test)]
#[path = "xlsx_style_test.rs"]
mod xlsx_style_test;
