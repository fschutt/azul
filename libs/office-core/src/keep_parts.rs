//! The parts of a Word file beside its body, as far as a change of the body needs something new in them: the target of a link, a style, a
//! list, a picture. Everything that is there stays. New things are added behind it, under names nothing else has.

use std::collections::HashSet;

use crate::{
    docx::{self, Image},
    package::{read_part, Package},
    patch::Patch,
    wml::{attr_in, Tree},
    xlsx_patch::escape,
};

/// The most bytes of a part that is read here.
const PART_BYTES: u64 = 64 << 20;
const XML_HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const REL_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const TYPES_NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
/// The relationship types of the two editions of the standard (transitional, strict).
const REL_TYPES: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const REL_TYPES_STRICT: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";
const NS_W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const WML_TYPE: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";

/// `text` as the value of an attribute.
pub(crate) fn quoted(text: &str) -> String {
    escape(text).replace('"', "&quot;")
}

/// Our own markup with the prefix the part uses. It holds no text of the person.
fn with_prefix(xml: &str, prefix: &str) -> String {
    if prefix == "w:" {
        return xml.to_string();
    }
    xml.replace("<w:", &format!("<{prefix}")).replace("</w:", &format!("</{prefix}")).replace(" w:", &format!(" {prefix}"))
}

/// A relationship of the main part.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Rel {
    id: String,
    kind: String,
    target: String,
    external: bool,
}

/// A style of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Style {
    id: String,
    /// Its name in small letters (`heading 1` in a file of any language).
    name: String,
    default: bool,
    kind: String,
    /// Its paragraphs are items of a list.
    numbered: bool,
}

/// A style the changes may need.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Need {
    Heading(u8),
    List,
    Quote,
    Code,
    Link,
    Table,
}

impl Need {
    /// The style's name in every file, and its id in ours.
    fn names(self) -> (String, String) {
        let (name, id) = match self {
            Self::Heading(n) => return (format!("heading {n}"), format!("Heading{n}")),
            Self::List => ("list paragraph", "ListParagraph"),
            Self::Quote => ("quote", "Quote"),
            Self::Code => ("code block", "CodeBlock"),
            Self::Link => ("hyperlink", "Hyperlink"),
            Self::Table => ("table grid", "TableGrid"),
        };
        (name.to_string(), id.to_string())
    }
}

/// A list a new item can be in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ListKind {
    Bullet,
    Numbered,
    Open,
    Done,
}

/// A part of the package that may get an addition.
#[derive(Debug, Clone, Default)]
struct Part {
    name: String,
    xml: String,
    changed: bool,
}

impl Part {
    /// The prefix of the elements of the part.
    fn prefix(&self) -> String {
        let Ok(tree) = Tree::parse(&self.xml) else { return "w:".into() };
        tree.roots().first().map_or_else(|| "w:".into(), |&r| tree.tags[r].name.strip_suffix(tree.local(r)).unwrap_or_default().to_string())
    }

    /// Puts `addition` at `at`.
    fn insert(&mut self, at: usize, addition: &str) {
        self.xml.insert_str(at, addition);
        self.changed = true;
    }

    /// The place before the end of the root element. A root without content is opened.
    fn end(&mut self) -> Option<usize> {
        let (start, end, name) = {
            let tree = Tree::parse(&self.xml).ok()?;
            let root = *tree.roots().first()?;
            (tree.span(root).0, tree.span(root).1, tree.tags[root].name.to_string())
        };
        if self.xml[start..end].ends_with("/>") {
            self.xml.replace_range(end - 2..end, &format!("></{name}>"));
            return Some(end - 1);
        }
        self.xml[..end].rfind("</")
    }
}

/// The parts of the package that a change of the body may add to.
pub(crate) struct Parts<'a> {
    original: &'a [u8],
    info: Package,
    /// The name of the main part.
    pub(crate) main: String,
    rels: Part,
    list: Vec<Rel>,
    types: Part,
    styles: Part,
    known: Vec<Style>,
    numbering: Part,
    /// The numbers of the lists that were made, by kind and by the block they were made for.
    made: Vec<(ListKind, u32)>,
    media: Vec<(String, Vec<u8>)>,
    pictures: usize,
}

fn relations(xml: &str) -> Vec<Rel> {
    let Ok(tree) = Tree::parse(xml) else { return Vec::new() };
    let mut out = Vec::new();
    for (i, _) in tree.tags.iter().enumerate().filter(|(_, t)| t.kind != crate::xlsx_patch::Kind::Close && t.local() == "Relationship") {
        out.push(Rel {
            id: tree.attr(i, "Id").unwrap_or_default(),
            kind: tree.attr(i, "Type").unwrap_or_default(),
            target: tree.attr(i, "Target").unwrap_or_default(),
            external: tree.attr(i, "TargetMode").as_deref() == Some("External"),
        });
    }
    out
}

/// The name in the package of the part that `target` means, seen from the folder `dir` (`word/`).
fn resolve(dir: &str, target: &str) -> String {
    if let Some(absolute) = target.strip_prefix('/') {
        return absolute.to_string();
    }
    let mut out: Vec<&str> = dir.split('/').filter(|s| !s.is_empty()).collect();
    for step in target.split('/') {
        match step {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            name => out.push(name),
        }
    }
    out.join("/")
}

impl<'a> Parts<'a> {
    pub(crate) fn of(original: &'a [u8], info: Package, main: &str) -> Self {
        let (dir, file) = main.rsplit_once('/').map_or(("", main), |(d, f)| (d, f));
        let folder = if dir.is_empty() { String::new() } else { format!("{dir}/") };
        let text = |name: &str| read_part(original, name, PART_BYTES).and_then(|b| String::from_utf8(b).ok());
        let rels_name = format!("{folder}_rels/{file}.rels");
        let rels = text(&rels_name).unwrap_or_else(|| format!("{XML_HEAD}<Relationships xmlns=\"{REL_NS}\"></Relationships>"));
        let list = relations(&rels);
        let part_of = |kind: &str| {
            let name = list.iter().find(|r| !r.external && r.kind.ends_with(kind)).map(|r| resolve(&folder, &r.target));
            name.and_then(|name| text(&name).map(|xml| Part { name, xml, changed: false })).unwrap_or_default()
        };
        let styles = part_of("/styles");
        let numbering = part_of("/numbering");
        let known = styles_of(&styles.xml);
        let types = text("[Content_Types].xml").unwrap_or_else(|| format!("{XML_HEAD}<Types xmlns=\"{TYPES_NS}\"></Types>"));
        Self {
            original,
            info,
            main: main.to_string(),
            rels: Part { name: rels_name, xml: rels, changed: false },
            list,
            types: Part { name: "[Content_Types].xml".into(), xml: types, changed: false },
            styles,
            known,
            numbering,
            made: Vec::new(),
            media: Vec::new(),
            pictures: 0,
        }
    }

    fn folder(&self) -> &str {
        self.main.rfind('/').map_or("", |i| &self.main[..=i])
    }

    /// The bytes of the picture that the relationship `id` names.
    pub(crate) fn picture(&self, id: &str) -> Option<Vec<u8>> {
        let rel = self.list.iter().find(|r| r.id == id && !r.external)?;
        read_part(self.original, &resolve(self.folder(), &rel.target), 128 << 20)
    }

    /// The text of the piece of another document that the relationship `id` names, as the reader takes it: by the name of the part, a web page without
    /// its tags and with these six entities read, a text as it stands. `None` for every other piece: the reader shows nothing of it.
    pub(crate) fn piece_text(&self, id: &str) -> Option<String> {
        let rel = self.list.iter().find(|r| r.id == id && !r.external)?;
        let name = resolve(self.folder(), &rel.target);
        let ending = name.rsplit_once('.')?.1.to_ascii_lowercase();
        let web = matches!(ending.as_str(), "html" | "htm" | "xhtml");
        if !web && ending != "txt" {
            return None;
        }
        let bytes = read_part(self.original, &name, 128 << 20)?;
        let text = String::from_utf8_lossy(&bytes);
        if !web {
            return Some(text.into_owned());
        }
        let mut out = String::new();
        let mut rest = &*text;
        while let Some((before, tag)) = rest.split_once('<') {
            out.push_str(before);
            rest = tag.split_once('>').map_or("", |(_, after)| after);
        }
        out.push_str(rest);
        let entities = [("&nbsp;", " "), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&amp;", "&")];
        Some(entities.iter().fold(out, |text, (entity, sign)| text.replace(entity, sign)))
    }

    fn free_id(&self) -> String {
        let used: HashSet<&str> = self.list.iter().map(|r| r.id.as_str()).collect();
        (1..).map(|n| format!("rId{n}")).find(|id| !used.contains(id.as_str())).unwrap_or_default()
    }

    /// Adds a relationship of the main part and gives its id.
    fn relate(&mut self, kind: &str, target: &str, external: bool) -> String {
        let strict = self.list.iter().any(|r| r.kind.starts_with(REL_TYPES_STRICT));
        let kind = format!("{}/{kind}", if strict { REL_TYPES_STRICT } else { REL_TYPES });
        if let Some(known) = self.list.iter().find(|r| r.kind == kind && r.target == target && r.external == external) {
            return known.id.clone();
        }
        let id = self.free_id();
        let mode = if external { " TargetMode=\"External\"" } else { "" };
        let element = format!("<Relationship Id=\"{id}\" Type=\"{kind}\" Target=\"{}\"{mode}/>", quoted(target));
        let prefix = self.rels.prefix();
        let element = if prefix.is_empty() { element } else { element.replacen('<', &format!("<{prefix}"), 1) };
        if let Some(at) = self.rels.end() {
            self.rels.insert(at, &element);
        }
        self.list.push(Rel { id: id.clone(), kind, target: target.to_string(), external });
        id
    }

    /// The attribute of a `<w:hyperlink>` to `url`.
    pub(crate) fn link(&mut self, url: &str, prefix: &str, root: &str) -> String {
        if let Some(anchor) = url.strip_prefix('#') {
            return format!("{prefix}anchor=\"{}\"", quoted(anchor));
        }
        let id = self.relate("hyperlink", url, true);
        // the body names relationships by the prefix `r`; a file that never did says here what it is
        if root.contains("xmlns:r=") {
            format!("r:id=\"{id}\"")
        } else {
            format!("xmlns:r=\"{REL_TYPES}\" r:id=\"{id}\"")
        }
    }

    /// Says in `[Content_Types].xml` what a part is, unless it says so already.
    fn declare(&mut self, element: &str, key: &str) {
        if self.types.xml.contains(key) {
            return;
        }
        let prefix = self.types.prefix();
        let element = if prefix.is_empty() { element.to_string() } else { element.replacen('<', &format!("<{prefix}"), 1) };
        if let Some(at) = self.types.end() {
            self.types.insert(at, &element);
        }
    }

    /// A drawing that shows `image`, which becomes a part of the package.
    pub(crate) fn drawing(&mut self, image: &Image, alt: &str, size: (u32, u32), prefix: &str) -> String {
        self.pictures += 1;
        let ext = image.format.extension();
        let folder = self.folder().to_string();
        let name = (1..).map(|n| format!("media/az{n}.{ext}")).find(|n| !self.info.has(&format!("{folder}{n}")) && !self.media.iter().any(|(m, _)| *m == format!("{folder}{n}"))).unwrap_or_default();
        self.media.push((format!("{folder}{name}"), image.bytes.clone()));
        self.declare(&format!("<Default Extension=\"{ext}\" ContentType=\"{}\"/>", image.format.mime()), &format!("Extension=\"{ext}\""));
        let id = self.relate("image", &name, false);
        let number = 900_000 + u32::try_from(self.pictures).unwrap_or(0);
        docx::drawing_xml(&id, number, alt, size.0, size.1).replace("<w:drawing>", &format!("<{prefix}drawing>")).replace("</w:drawing>", &format!("</{prefix}drawing>"))
    }

    // ---- styles ----

    /// Whether the style with this id is the one links have.
    pub(crate) fn is_link_style(&self, id: &str) -> bool {
        self.known.iter().any(|s| s.id == id && s.name == "hyperlink")
    }

    /// Whether the paragraphs of the style with this id are items of a list.
    pub(crate) fn is_list_style(&self, id: &str) -> bool {
        self.known.iter().any(|s| s.id == id && s.numbered)
    }

    /// The id of the style `need` in the file. A file that has none gets ours.
    pub(crate) fn style(&mut self, need: Need) -> String {
        let (name, id) = need.names();
        let fits = |s: &&Style| s.name == name || (need == Need::Code && s.kind == "paragraph" && (s.name.contains("code") || s.name.contains("preformatted")));
        if let Some(known) = self.known.iter().find(fits) {
            return known.id.clone();
        }
        let ours = docx::own_style(&id);
        if self.styles.xml.is_empty() {
            self.styles = Part { name: format!("{}styles.xml", self.folder()), xml: format!("{XML_HEAD}<w:styles xmlns:w=\"{NS_W}\"></w:styles>"), changed: true };
            let name = self.styles.name.clone();
            self.relate("styles", "styles.xml", false);
            self.declare(&format!("<Override PartName=\"/{name}\" ContentType=\"{WML_TYPE}.styles+xml\"/>"), &format!("PartName=\"/{name}\""));
        }
        let taken = |id: &str| self.known.iter().any(|s| s.id == id);
        let new_id = if taken(&id) { (1..).map(|n| format!("Az{id}{n}")).find(|i| !taken(i)).unwrap_or_default() } else { id.clone() };
        // our style is based on the plain style of the file, whatever the file calls it
        let base = |kind: &str| self.known.iter().find(|s| s.default && s.kind == kind).map(|s| s.id.clone());
        let mut element = ours.replace(&format!("w:styleId=\"{id}\""), &format!("w:styleId=\"{new_id}\""));
        for (ours, kind) in [("Normal", "paragraph"), ("DefaultParagraphFont", "character"), ("TableNormal", "table")] {
            for tag in ["basedOn", "next"] {
                let was = format!("<w:{tag} w:val=\"{ours}\"/>");
                let now = base(kind).map_or_else(String::new, |id| format!("<w:{tag} w:val=\"{}\"/>", quoted(&id)));
                element = element.replace(&was, &now);
            }
        }
        let prefix = self.styles.prefix();
        if let Some(at) = self.styles.end() {
            self.styles.insert(at, &with_prefix(&element, &prefix));
        }
        self.known.push(Style { id: new_id.clone(), name, default: false, kind: "paragraph".into(), numbered: false });
        new_id
    }

    // ---- lists ----

    /// The highest value of `attribute` on the elements `local` of the numbering part.
    fn highest(&self, local: &str, attribute: &str) -> u32 {
        let Ok(tree) = Tree::parse(&self.numbering.xml) else { return 0 };
        (0..tree.tags.len()).filter(|&i| tree.tags[i].kind != crate::xlsx_patch::Kind::Close && tree.local(i) == local).filter_map(|i| tree.attr(i, attribute)?.parse().ok()).max().unwrap_or(0)
    }

    fn numbering_part(&mut self) {
        if self.numbering.xml.is_empty() {
            let name = format!("{}numbering.xml", self.folder());
            self.numbering = Part { name: name.clone(), xml: format!("{XML_HEAD}<w:numbering xmlns:w=\"{NS_W}\"></w:numbering>"), changed: true };
            self.relate("numbering", "numbering.xml", false);
            self.declare(&format!("<Override PartName=\"/{name}\" ContentType=\"{WML_TYPE}.numbering+xml\"/>"), &format!("PartName=\"/{name}\""));
        }
    }

    /// Adds `<w:num>` for the abstract list `kind`, restarted at 1 when `restart`.
    fn add_num(&mut self, of: &str, restart: bool) -> u32 {
        let id = self.highest("num", "numId") + 1;
        let mut element = format!("<w:num w:numId=\"{id}\"><w:abstractNumId w:val=\"{}\"/>", quoted(of));
        if restart {
            for level in 0..9 {
                element.push_str(&format!("<w:lvlOverride w:ilvl=\"{level}\"><w:startOverride w:val=\"1\"/></w:lvlOverride>"));
            }
        }
        element.push_str("</w:num>");
        let prefix = self.numbering.prefix();
        let last = Tree::parse(&self.numbering.xml).ok().and_then(|tree| {
            let root = *tree.roots().first()?;
            tree.children(root).into_iter().filter(|&c| matches!(tree.local(c), "num" | "abstractNum" | "numPicBullet")).last().map(|c| tree.span(c).1)
        });
        if let Some(at) = last.or_else(|| self.numbering.end()) {
            self.numbering.insert(at, &with_prefix(&element, &prefix));
        }
        id
    }

    /// The number of a new list of `kind`. Bullets and check marks are one list each; every numbered list is its own.
    pub(crate) fn new_list(&mut self, kind: ListKind) -> u32 {
        if kind != ListKind::Numbered {
            if let Some((_, id)) = self.made.iter().find(|(k, _)| *k == kind) {
                return *id;
            }
        }
        self.numbering_part();
        let of = self.highest("abstractNum", "abstractNumId") + 1;
        let ours = docx::own_list(match kind {
            ListKind::Bullet => 0,
            ListKind::Numbered => 1,
            ListKind::Open => 2,
            ListKind::Done => 3,
        });
        let element = ours.replacen(&format!("w:abstractNumId=\"{}\"", attr_in(&ours, "abstractNumId").unwrap_or_default()), &format!("w:abstractNumId=\"{of}\""), 1);
        let prefix = self.numbering.prefix();
        // the abstract lists stand before the lists
        let first = Tree::parse(&self.numbering.xml).ok().and_then(|tree| {
            let root = *tree.roots().first()?;
            tree.children(root).into_iter().find(|&c| !matches!(tree.local(c), "abstractNum" | "numPicBullet")).map(|c| tree.span(c).0)
        });
        if let Some(at) = first.or_else(|| self.numbering.end()) {
            self.numbering.insert(at, &with_prefix(&element, &prefix));
        }
        let id = self.add_num(&of.to_string(), false);
        self.made.push((kind, id));
        id
    }

    /// The number of a list that looks like the list `num` and starts at 1 again; `None` when the file does not know `num`.
    pub(crate) fn list_like(&mut self, num: &str) -> Option<u32> {
        let of = {
            let tree = Tree::parse(&self.numbering.xml).ok()?;
            let root = *tree.roots().first()?;
            let list = tree.children(root).into_iter().find(|&c| tree.local(c) == "num" && tree.attr(c, "numId").as_deref() == Some(num))?;
            tree.attr(tree.child(list, "abstractNumId")?, "val")?
        };
        Some(self.add_num(&of, true))
    }

    /// The changes of the package: `body` as the main part, and every part that got something.
    pub(crate) fn finish(self, body: String) -> Patch {
        let mut patch = Patch::default();
        patch.set(&self.main, body.into_bytes(), &self.info);
        for part in [self.rels, self.types, self.styles, self.numbering] {
            if part.changed {
                patch.set(&part.name, part.xml.into_bytes(), &self.info);
            }
        }
        for (name, bytes) in self.media {
            patch.set(&name, bytes, &self.info);
        }
        patch
    }
}

fn styles_of(xml: &str) -> Vec<Style> {
    if xml.is_empty() {
        return Vec::new();
    }
    let Ok(tree) = Tree::parse(xml) else { return Vec::new() };
    let Some(root) = tree.roots().first().copied() else { return Vec::new() };
    tree.children(root)
        .into_iter()
        .filter(|&c| tree.local(c) == "style")
        .map(|c| Style {
            id: tree.attr(c, "styleId").unwrap_or_default(),
            name: tree.child(c, "name").and_then(|n| tree.attr(n, "val")).unwrap_or_default().to_lowercase(),
            default: tree.attr(c, "default").is_some_and(|d| matches!(d.as_str(), "1" | "true" | "on")),
            kind: tree.attr(c, "type").unwrap_or_default(),
            numbered: tree.child(c, "pPr").is_some_and(|p| tree.child(p, "numPr").is_some()),
        })
        .collect()
}

#[cfg(test)]
#[path = "keep_parts_test.rs"]
mod keep_parts_test;
