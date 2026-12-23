//! What the HTML of a mail holds that a person does not see at once: where its links go, whether it asks for a password.
//! A small reader of tags, not of HTML: what is shown is made by the app's own parser, this one only looks.

use std::collections::HashSet;

/// The most links that are read of one mail.
pub const MOST_LINKS: usize = 5_000;
/// The most of a document that is read, in bytes. A newsletter has 100 KB.
const MOST_BYTES: usize = 32 * 1024 * 1024;
/// The most characters of a link's text that are kept.
const MOST_TEXT: usize = 300;

/// A link: what it shows and where it goes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Anchor {
    pub text: String,
    pub href: String,
    /// It stands in what is quoted.
    pub quoted: bool,
}

/// How much of a text was looked at.
#[must_use]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Extent {
    #[default]
    Whole,
    /// It is longer than what is read of one mail.
    Part,
}

/// What was found in a document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Page {
    pub links: Vec<Anchor>,
    /// It has a field for a password.
    pub password: bool,
    /// It has a form or fields of its own.
    pub form: bool,
    /// It runs a program or leads on by itself.
    pub active: bool,
    /// Characters of text a person sees, and pictures.
    pub letters: usize,
    pub pictures: usize,
    /// The text of the page, and the part of it that is not quoted.
    pub text: String,
    pub own_text: String,
    /// The part of it that is neither quoted nor hidden by its style, and the part that is hidden.
    pub seen: String,
    pub hidden: String,
    /// The quoted part that is not hidden. These three are for finding numbers: a mark that shows nothing stands at each tag,
    /// and the words for a picture are in them.
    pub quoted: String,
    /// How much of `text` is hidden, quoted or not.
    hidden_length: usize,
    /// There is more than was read: more links than [`MOST_LINKS`], a longer document.
    pub cut: bool,
    /// Whether all of its text is in the fields above.
    pub extent: Extent,
}

/// The most of a page's text that is kept, in bytes: of what is hidden, and of everything.
const MOST_HIDDEN_TEXT: usize = 200_000;
const MOST_PAGE_TEXT: usize = 800_000;

/// The names programs give the box of the message that is answered, and to the sign after which nothing but it follows.
static QUOTES: &[&str] = &["gmail_quote", "yahoo_quoted", "olk_src_body_section"];
static NOTHING_ELSE: &[&str] = &["divrplyfwdmsg", "appendonsend"];

/// Where a text stands.
#[derive(Clone, Copy)]
struct Place {
    quoted: bool,
    hidden: bool,
}

impl Page {
    fn add(&mut self, text: &str, place: Place) {
        // what is hidden has a room of its own: filler that nobody sees pushes nothing out
        let shown = self.text.len() - self.hidden_length;
        let has_room = if place.hidden { self.hidden_length < MOST_HIDDEN_TEXT } else { shown < MOST_PAGE_TEXT };
        if has_room {
            let text = decoded(text);
            if place.hidden {
                self.hidden_length += text.len();
            }
            self.text.push_str(&text);
            if !place.quoted {
                self.own_text.push_str(&text);
            }
            self.part(place).push_str(&text);
        } else if !text.trim().is_empty() {
            self.extent = Extent::Part;
        }
    }

    fn part(&mut self, place: Place) -> &mut String {
        match place {
            Place { hidden: true, .. } => &mut self.hidden,
            Place { quoted: true, .. } => &mut self.quoted,
            Place { .. } => &mut self.seen,
        }
    }

    /// The words for a picture: they are shown in its place while it is not loaded.
    fn describe(&mut self, words: &str, place: Place) {
        if words.trim().is_empty() {
            return;
        }
        if self.part(place).len() < MOST_PAGE_TEXT {
            self.part(place).push_str(&format!(" {} ", decoded(words)));
        } else {
            self.extent = Extent::Part;
        }
    }

    /// Text of the page, and that of the open link.
    fn see(&mut self, text: &str, open: &mut Option<Anchor>, place: Place) {
        self.letters += text.chars().filter(|c| !c.is_whitespace()).count();
        self.add(text, place);
        if let Some(anchor) = open.as_mut().filter(|a| a.text.len() < 4 * MOST_TEXT) {
            anchor.text.extend(text.chars().take(4 * MOST_TEXT));
        }
    }

    /// The open link has ended.
    fn close(&mut self, open: &mut Option<Anchor>) {
        if let Some(mut anchor) = open.take() {
            if self.links.len() >= MOST_LINKS {
                self.cut = true;
                return;
            }
            anchor.text = decoded(&anchor.text)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(MOST_TEXT)
                .collect();
            self.links.push(anchor);
        }
    }
}

/// The characters the common references stand for; everything else stays as it is written.
fn decoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        if let Some((c, length)) = reference(rest) {
            out.push(c);
            rest = &rest[length..];
        } else {
            out.push('&');
        }
    }
    out.push_str(rest);
    out
}

/// The character a reference stands for whose text begins behind its `&`, and how long it is. As in a page, a number needs no
/// `;` and may begin with any number of zeros.
fn reference(text: &str) -> Option<(char, usize)> {
    let bytes = text.as_bytes();
    let ends = |at: usize| at + usize::from(bytes.get(at) == Some(&b';'));
    if bytes.first() == Some(&b'#') {
        let hex = matches!(bytes.get(1), Some(b'x' | b'X'));
        let (from, radix) = if hex { (2, 16) } else { (1, 10) };
        let mut code = 0_u32;
        let mut at = from;
        while let Some(digit) = bytes.get(at).and_then(|b| char::from(*b).to_digit(radix)) {
            code = code.saturating_mul(radix).saturating_add(digit);
            at += 1;
        }
        let c = char::from_u32(code).filter(|c| at > from && *c != '\0')?;
        return Some((c, ends(at)));
    }
    let length = bytes
        .iter()
        .take(24)
        .take_while(|b| b.is_ascii_alphanumeric())
        .count();
    let (c, old) = match &text[..length] {
        "amp" => ('&', true),
        "lt" => ('<', true),
        "gt" => ('>', true),
        "quot" => ('"', true),
        "nbsp" => (' ', true),
        "shy" => ('\u{ad}', true),
        "apos" => ('\'', false),
        "zwnj" => ('\u{200c}', false),
        "zwj" => ('\u{200d}', false),
        "period" => ('.', false),
        "colon" => (':', false),
        "sol" => ('/', false),
        "commat" => ('@', false),
        "Tab" => ('\t', false),
        "NewLine" => ('\n', false),
        "thinsp" | "ThinSpace" | "ensp" | "emsp" | "emsp13" | "emsp14" | "numsp" | "puncsp" | "hairsp" | "VeryThinSpace"
        | "MediumSpace" | "NonBreakingSpace" => (' ', false),
        "ZeroWidthSpace" | "NoBreak" => ('\u{200b}', false),
        "hyphen" | "dash" | "ndash" | "mdash" | "horbar" | "minus" => ('-', false),
        "middot" => ('\u{b7}', true),
        "bull" | "bullet" | "sdot" | "centerdot" => ('\u{b7}', false),
        "vert" | "verbar" | "VerticalLine" => ('|', false),
        "lowbar" | "UnderBar" => ('_', false),
        _ => return None,
    };
    // the oldest names go without the `;`, unless the word goes on like the next value of an address
    let whole = bytes.get(length) == Some(&b';') || (old && bytes.get(length) != Some(&b'='));
    whole.then(|| (c, ends(length)))
}

/// A tag, read by the rules of the HTML Standard (tokenization), so that no quote or sign hides a link from this reader
/// that the parser of the page sees.
struct Tag {
    /// Lower case, an end tag with its `/`.
    name: String,
    /// The attributes this module asks for, each once: the first counts.
    attributes: Vec<(&'static str, String)>,
    /// Where the tag ends in the text, behind its `>`.
    end: usize,
    /// It ends with `/>`.
    closed: bool,
}

static ASKED_FOR: [&str; 8] = ["href", "type", "http-equiv", "alt", "id", "class", "style", "hidden"];

impl Tag {
    /// The tag whose name begins at the start of `text`. `None`: it has no end.
    fn read(text: &str) -> Option<Tag> {
        let bytes = text.as_bytes();
        let blank = |at: usize| bytes.get(at).is_some_and(u8::is_ascii_whitespace);
        let mut at = usize::from(bytes.first() == Some(&b'/'));
        while at < bytes.len() && !blank(at) && !matches!(bytes[at], b'/' | b'>') {
            at += 1;
        }
        let name = text[..at]
            .chars()
            .take(24)
            .collect::<String>()
            .to_ascii_lowercase();
        let mut tag = Tag {
            name,
            attributes: Vec::new(),
            end: 0,
            closed: false,
        };
        loop {
            while blank(at) || bytes.get(at) == Some(&b'/') {
                at += 1;
            }
            if *bytes.get(at)? == b'>' {
                tag.end = at + 1;
                tag.closed = at > 0 && bytes[at - 1] == b'/';
                return Some(tag);
            }
            let key_at = at;
            // a `=` at its start belongs to the name
            at += 1;
            while at < bytes.len() && !blank(at) && !matches!(bytes[at], b'/' | b'>' | b'=') {
                at += 1;
            }
            let key = ASKED_FOR
                .iter()
                .find(|key| text.as_bytes()[key_at..at].eq_ignore_ascii_case(key.as_bytes()));
            while blank(at) {
                at += 1;
            }
            let mut value = (at, at);
            if bytes.get(at) == Some(&b'=') {
                at += 1;
                while blank(at) {
                    at += 1;
                }
                let first = *bytes.get(at)?;
                if first == b'"' || first == b'\'' {
                    let from = at + 1;
                    let length = bytes[from..].iter().position(|b| *b == first)?;
                    value = (from, from + length);
                    at = from + length + 1;
                } else {
                    let from = at;
                    while at < bytes.len() && !blank(at) && bytes[at] != b'>' {
                        at += 1;
                    }
                    value = (from, at);
                }
            }
            if let Some(key) =
                key.filter(|key| !tag.attributes.iter().any(|(known, _)| known == *key))
            {
                tag.attributes.push((key, decoded(&text[value.0..value.1])));
            }
        }
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(known, _)| *known == key)
            .map(|(_, value)| value.as_str())
    }
}

/// Where a comment ends that begins at the start of `text` (behind `<!--`): `<!-->` and `<!--->` are whole ones.
fn end_of_comment(text: &str) -> usize {
    for short in [">", "->"] {
        if text.starts_with(short) {
            return short.len();
        }
    }
    let bytes = text.as_bytes();
    let mut from = 0;
    while let Some(found) = text[from..].find("--") {
        let at = from + found;
        match (bytes.get(at + 2), bytes.get(at + 3)) {
            (Some(b'>'), _) => return at + 3,
            (Some(b'!'), Some(b'>')) => return at + 4,
            _ => from = at + 1,
        }
    }
    text.len()
}

/// A part of the page, from the tag that begins it to its end tag: what is quoted, or what is hidden.
struct Part {
    tag: String,
    depth: usize,
}

/// Whether a part goes on behind a tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Counted {
    GoesOn,
    Over,
}

impl Part {
    fn count(&mut self, tag: &Tag) -> Counted {
        if tag.name == self.tag {
            self.depth += 1;
        } else if tag.name.strip_prefix('/') == Some(self.tag.as_str()) {
            self.depth -= 1;
        }
        if self.depth == 0 {
            Counted::Over
        } else {
            Counted::GoesOn
        }
    }
}

/// The tags that have no end tag, and those that end a paragraph which has none.
static WITHOUT_END: &[&str] =
    &["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];
static ENDS_A_PARAGRAPH: &[&str] = &[
    "address", "article", "aside", "blockquote", "center", "details", "dialog", "dir", "div", "dl", "fieldset", "figure",
    "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "header", "hr", "main", "menu", "nav", "ol", "p", "pre", "section",
    "table", "ul",
];
/// The most names of a page's own style sheet that are kept.
const MOST_NAMES: usize = 500;

/// The declarations of a style, lower case.
fn declarations(style: &str) -> impl Iterator<Item = (String, String)> + '_ {
    style.split(';').filter_map(|one| one.split_once(':')).map(|(name, value)| {
        let value = value.to_ascii_lowercase().replace("!important", "");
        (name.trim().to_ascii_lowercase(), value.trim().to_string())
    })
}

/// A number of a style and its unit.
fn measure(value: &str) -> Option<(f32, &str)> {
    let end = value.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(value.len());
    Some((value[..end].parse().ok()?, value[end..].trim()))
}

/// Whether a style shows nothing of a text. What has the colour of its paper is not found.
fn hides(style: &str) -> bool {
    let below = |value: &str, least: f32| measure(value).is_some_and(|(size, _)| size < least);
    let mut no_size = false;
    let mut cut_off = false;
    for (name, value) in declarations(style) {
        match name.as_str() {
            "display" if value == "none" => return true,
            "visibility" if value == "hidden" || value == "collapse" => return true,
            "opacity" if below(&value, 0.1) => return true,
            "color" if value == "transparent" => return true,
            "height" | "max-height" | "width" | "max-width" => no_size |= below(&value, 2.0),
            "overflow" => cut_off |= value.starts_with("hidden"),
            _ => {}
        }
    }
    no_size && cut_off
}

/// How large the letters of a tag are, when it says so. A builder of newsletters gives the outer table none and each text its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Letters {
    Seen,
    /// Too small for anybody.
    Tiny,
}

fn letters_of(tag: &Tag) -> Option<Letters> {
    let (_, value) = declarations(tag.get("style")?).filter(|(name, _)| name == "font-size").last()?;
    let (size, unit) = measure(&value)?;
    let least = match unit {
        "em" | "rem" => 0.2,
        "%" => 15.0,
        _ => 2.0,
    };
    Some(if size < least { Letters::Tiny } else { Letters::Seen })
}

/// The tags around a text that say how large its letters are: the innermost counts.
#[derive(Default)]
struct Sizes(Vec<(Part, Letters)>);

impl Sizes {
    fn follow(&mut self, tag: &Tag) {
        if let Some(letters) = letters_of(tag).filter(|_| opens(tag) && self.0.len() < MOST_NAMES) {
            self.0.push((Part { tag: tag.name.clone(), depth: 1 }, letters));
        } else if let Some((part, _)) = self.0.last_mut() {
            if part.count(tag) == Counted::Over {
                self.0.pop();
            }
        }
    }

    fn are_tiny(&self) -> bool {
        matches!(self.0.last(), Some((_, Letters::Tiny)))
    }
}

/// Whether something can stand in a tag.
fn opens(tag: &Tag) -> bool {
    !tag.name.starts_with('/') && !tag.closed && !WITHOUT_END.contains(&tag.name.as_str())
}

/// Whether a group of rules (`@media screen`) holds on every screen. What it says for one size of screen is left out.
fn is_for_every_screen(head: &str) -> bool {
    let head = head.to_ascii_lowercase();
    head.strip_prefix("@media").is_some_and(|kinds| {
        !kinds.contains('(') && kinds.split(',').any(|kind| matches!(kind.trim(), "" | "all" | "screen" | "only screen"))
    })
}

/// What the style sheets of a page hide on every screen, wherever they stand in it: classes and ids (`.x`, `#x`), and tags.
fn hidden_names(html: &str) -> HashSet<String> {
    let mut names = HashSet::new();
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        let behind = &rest[at + 1..];
        if let Some(comment) = behind.strip_prefix("!--") {
            rest = &comment[end_of_comment(comment)..];
            continue;
        }
        let is_style = behind.as_bytes().get(..5).is_some_and(|name| name.eq_ignore_ascii_case(b"style"))
            && behind.as_bytes().get(5).is_some_and(|b| b.is_ascii_whitespace() || matches!(b, b'/' | b'>'));
        rest = behind;
        if is_style {
            // one without an end: nothing behind it is a tag either
            let Some(tag) = Tag::read(behind) else { break };
            let sheet = &behind[tag.end..];
            let (sheet, after) = end_tag_of(sheet, "style").map_or((sheet, ""), |at| sheet.split_at(at));
            hidden_in(sheet, &mut names, Rules::OfThePage);
            rest = after;
        }
    }
    names
}

/// Where rules stand.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rules {
    OfThePage,
    /// In a group of rules: one in it is not read.
    OfAGroup,
}

fn hidden_in(sheet: &str, names: &mut HashSet<String>, rules: Rules) {
    let mut rest = sheet;
    while let Some(at) = rest.find('{') {
        let head = rest[..at].rsplit("*/").next().unwrap_or_default().trim();
        let mut depth = 0_usize;
        let end = rest[at..].char_indices().find_map(|(place, c)| {
            depth = match c {
                '{' => depth + 1,
                '}' => depth - 1,
                _ => return None,
            };
            (depth == 0).then_some(at + place)
        });
        let Some(end) = end else { return };
        let inside = &rest[at + 1..end];
        if head.starts_with('@') {
            if rules == Rules::OfThePage && is_for_every_screen(head) {
                hidden_in(inside, names, Rules::OfAGroup);
            }
        } else if hides(inside) {
            for selector in head.split(',').map(str::trim) {
                let last = selector.split_whitespace().next_back().unwrap_or_default();
                let name = match last.find(['.', '#']) {
                    Some(from) => last[from..].to_string(),
                    // a tag alone: what `td.phone span` hides is not every `span`
                    None if last == selector && last.bytes().all(|b| b.is_ascii_alphanumeric()) => last.to_ascii_lowercase(),
                    None => continue,
                };
                if names.len() < MOST_NAMES && !name.is_empty() && !name[1..].contains(['.', '#', ':', '[']) {
                    names.insert(name);
                }
            }
        }
        rest = &rest[end + 1..];
    }
}

/// Whether a tag hides what stands in it.
fn is_hidden(tag: &Tag, names: &HashSet<String>) -> bool {
    let named = |sign: char, name: &str| !names.is_empty() && names.contains(&format!("{sign}{name}"));
    names.contains(&tag.name)
        || tag.get("hidden").is_some()
        || tag.get("style").is_some_and(hides)
        || tag.get("id").is_some_and(|id| named('#', id.trim()))
        || tag.get("class").is_some_and(|classes| classes.split_whitespace().any(|class| named('.', class)))
}

/// Where `</tag` stands, in capitals or not.
fn end_tag_of(text: &str, tag: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    text.match_indices("</").map(|(at, _)| at).find(|at| {
        let end = at + 2 + tag.len();
        bytes
            .get(at + 2..end)
            .is_some_and(|name| name.eq_ignore_ascii_case(tag.as_bytes()))
            && bytes
                .get(end)
                .is_some_and(|b| b.is_ascii_whitespace() || matches!(b, b'/' | b'>'))
    })
}

/// Reads a document.
#[must_use]
pub fn read(html: &str) -> Page {
    let mut cut = html.len().min(MOST_BYTES);
    while !html.is_char_boundary(cut) {
        cut -= 1;
    }
    let mut rest = &html[..cut];
    let mut page = Page {
        cut: cut < html.len(),
        extent: if cut < html.len() { Extent::Part } else { Extent::Whole },
        ..Page::default()
    };
    let mut open: Option<Anchor> = None;
    let mut quote: Option<Part> = None;
    let mut old = false;
    let mut hidden: Option<Part> = None;
    let names = hidden_names(rest);
    let mut sizes = Sizes::default();
    // how deep in drawings and formulas: there a style or a title is a tag like any other
    let mut foreign = 0_usize;
    while let Some(at) = rest.find('<') {
        let (text, behind) = rest.split_at(at);
        let behind = &behind[1..];
        let place = Place { quoted: quote.is_some() || old, hidden: hidden.is_some() || sizes.are_tiny() };
        page.see(text, &mut open, place);
        if let Some(comment) = behind.strip_prefix("!--") {
            rest = &comment[end_of_comment(comment)..];
            continue;
        }
        if let Some(data) = behind.strip_prefix("![CDATA[").filter(|_| foreign > 0) {
            let (text, after) = data.split_once("]]>").unwrap_or((data, ""));
            page.see(text, &mut open, place);
            rest = after;
            continue;
        }
        let first = behind.as_bytes().first().copied().unwrap_or(b' ');
        let second = behind.as_bytes().get(1).copied().unwrap_or(b' ');
        if matches!(first, b'!' | b'?') || (first == b'/' && !second.is_ascii_alphabetic()) {
            rest = behind.find('>').map_or("", |end| &behind[end + 1..]);
            continue;
        }
        if first != b'/' && !first.is_ascii_alphabetic() {
            // a sign, no tag
            page.see("<", &mut open, place);
            rest = behind;
            continue;
        }
        let Some(tag) = Tag::read(behind) else {
            rest = "";
            break;
        };
        rest = &behind[tag.end..];
        // words of two cells or lines do not grow together; the bold part of a word stays in it
        if !matches!(
            tag.name.trim_start_matches('/'),
            "b" | "i"
                | "u"
                | "em"
                | "strong"
                | "span"
                | "font"
                | "a"
                | "wbr"
                | "small"
                | "sup"
                | "sub"
        ) {
            page.add("\n", place);
            if let Some(anchor) = open.as_mut() {
                anchor.text.push(' ');
            }
        } else if !page.part(place).ends_with(super::iban::APART) {
            if page.part(place).len() < MOST_PAGE_TEXT {
                page.part(place).push(super::iban::APART);
            } else {
                page.extent = Extent::Part;
            }
        }
        follow_quote(&tag, &mut quote);
        if hidden.as_ref().is_some_and(|part| part.tag == "p") && ENDS_A_PARAGRAPH.contains(&tag.name.as_str()) {
            hidden = None;
        }
        follow(&tag, &mut hidden, || opens(&tag) && is_hidden(&tag, &names));
        sizes.follow(&tag);
        old |= NOTHING_ELSE.iter().any(|mark| {
            tag.get("id")
                .is_some_and(|id| id.to_ascii_lowercase().contains(mark))
        });
        match tag.name.as_str() {
            "svg" | "math" => foreign += usize::from(!tag.closed),
            "/svg" | "/math" => foreign = foreign.saturating_sub(1),
            "a" | "area" => {
                page.close(&mut open);
                if let Some(href) = tag.get("href") {
                    open = Some(Anchor {
                        text: String::new(),
                        href: href.trim().to_string(),
                        quoted: quote.is_some() || old,
                    });
                }
            }
            "/a" => page.close(&mut open),
            "img" => {
                page.pictures += 1;
                if let Some(words) = tag.get("alt") {
                    page.describe(words, Place { hidden: place.hidden || is_hidden(&tag, &names), ..place });
                }
                if let Some(anchor) = open.as_mut().filter(|a| a.text.len() < 4 * MOST_TEXT) {
                    anchor.text.push_str(tag.get("alt").unwrap_or_default());
                    anchor.text.push(' ');
                }
            }
            "form" | "select" => page.form = true,
            "input" => {
                let kind = tag
                    .get("type")
                    .unwrap_or_default()
                    .trim()
                    .to_ascii_lowercase();
                page.form |= kind != "hidden";
                page.password |= kind == "password";
            }
            "meta" => {
                page.active |= tag
                    .get("http-equiv")
                    .is_some_and(|v| v.trim().eq_ignore_ascii_case("refresh"))
            }
            // to its own end tag: what stands inside is read as text, or not at all
            name @ ("script" | "style" | "title" | "textarea" | "xmp" | "iframe" | "noembed"
            | "noframes")
                if foreign == 0 =>
            {
                page.active |= name == "script";
                page.form |= name == "textarea";
                rest = end_tag_of(rest, name).map_or("", |at| &rest[at..]);
            }
            _ => {}
        }
    }
    page.see(rest, &mut open, Place { quoted: quote.is_some() || old, hidden: hidden.is_some() || sizes.are_tiny() });
    page.close(&mut open);
    page
}

/// Begins and ends what is quoted. An answer can stand below it: Thunderbird writes it there.
fn follow_quote(tag: &Tag, quote: &mut Option<Part>) {
    follow(tag, quote, || {
        let named = ["id", "class"].iter().filter_map(|key| tag.get(key)).any(|value| {
            let value = value.to_ascii_lowercase();
            QUOTES.iter().any(|mark| value.contains(mark))
        });
        tag.name == "blockquote" || named
    });
}

/// Counts the tags of an open part down to its end, and begins one at a start tag for which `begins` says so.
fn follow(tag: &Tag, part: &mut Option<Part>, begins: impl Fn() -> bool) {
    match part {
        Some(open) => {
            if open.count(tag) == Counted::Over {
                *part = None;
            }
        }
        None if !tag.name.starts_with('/') && begins() => *part = Some(Part { tag: tag.name.clone(), depth: 1 }),
        None => {}
    }
}

#[cfg(test)]
#[path = "html_test.rs"]
mod html_test;
