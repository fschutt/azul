//! The initial of a long text: the capital of Capo Ecclesia that opens the first paragraph of a docs page.
//!
//! The generators render their text as html. [`mark_main`] finds the first paragraph of the docs
//! content of a page and puts the initial in it:
//!
//! ```text
//! <p class="has-dropcap dc-R" data-accent="green"><span class="dropcap">R</span>eader ...</p>
//! ```
//!
//! The stylesheet `azul-docs.css` sets the geometry. The initial is sized from the line height of the
//! paragraph, so its capital spans exactly N lines: two on a phone, four from 650 px. The top of the
//! capital is level with the capitals of line 1 and its foot sits on the baseline of line N. The constants
//! of that rule are the metrics of the two fonts, and the tests read them from the font files.
//!
//! Which paragraph gets the initial:
//!
//! - The first paragraph of the text of the page, in the order of the page. A paragraph inside a list,
//!   a quote, a table, a form or a box of the layout is never the one.
//! - Only the paragraph that opens the text gets it. The heading the text opens with (`## Introduction`,
//!   the title of the first section) may stand before it. A list, a nav, a grid of cards or a second `h2`
//!   of the text ends the opening: a paragraph after one of them is never first, and the page has none.
//! - A product page has its paragraphs in sections (`pd-section`), an app page in the wrapper `app-copy`
//!   and the release page in `release-notes`. These wrappers are open, so the first paragraph inside the
//!   first of them is the one.
//! - A link back, a footer or a note under the text is not first, so it never has an initial.
//! - A paragraph that opens with a picture is passed over. A paragraph whose first letter is not a capital
//!   A to Z (a digit, a sign, a lower-case word) has no initial, and the page has none: the next paragraph
//!   is not the first one. The capital may sit inside an `em`, `strong`, link or `code`. The initial then
//!   stands before the opening tag and the rest of the word stays inside: `<em>WIP.</em>` becomes
//!   `<span class="dropcap">W</span><em>IP.</em>`. The initial is always a child of the paragraph, so it
//!   takes its size from the line height of the paragraph, and every initial has the same size.
//! - A page of the reference (`docs-wide`) has no initial.
//!
//! The color is the deep color of the product of the page, and a lighter one at night: `data-accent`
//! names the product, and `flora.css` holds its color in `--dc-color`. The UI Framework and a page of no
//! product have the ultramarine of `--fl-dropcap`.

use super::{
    apps,
    example_block::{esc, escape_text},
};
use crate::l10n::resolve::{lone_token, CLOSE, OPEN};

/// The lines of the initial on a phone and from [`WIDE_FROM_PX`].
pub const LINES_PHONE: u32 = 2;
pub const LINES_WIDE: u32 = 4;

/// The width from which the initial is four lines high, in CSS pixels.
pub const WIDE_FROM_PX: u32 = 650;

/// The font file of the initials, in `doc/fonts`, and its family in `flora.css`.
pub static FONT_FILE: &str = "CapoEcclesia.ttf";
pub static FAMILY: &str = "Capo Ecclesia";

/// The height of the capitals of the initial, in em: the median top of the ink of A to Z in Capo Ecclesia.
pub const INK: f64 = 0.688;

/// How far the letter of the initial is moved down, in em of the initial: `(INK + descent - ascent) / 2`. The
/// face of Capo Ecclesia stands from 0.25 em below the baseline to 0.75 em above it, so its capitals stand high in
/// it, and the shift centres them.
pub const SHIFT: f64 = 0.094;

/// The cap height of the body font (Calmet UI), in em.
pub const CAP: f64 = 0.685;

/// The line height of a paragraph of the docs pages, as a factor of its font size.
pub const LINE_HEIGHT: f64 = 1.38;

/// The tags the capital may sit inside: a paragraph that opens with `<em>WIP.</em>`, a link or a name in
/// code still opens with its capital. The initial is put before the first of these tags.
static INLINE_WRAPPERS: [&str; 6] = ["em", "i", "strong", "b", "a", "code"];

/// The classes of a `div` that holds paragraphs of the page itself, not a box of the layout.
static OPEN_DIV_CLASSES: [&str; 4] = ["pd-section", "app-copy", "app-readme", "release-notes"];

/// The tags that end the opening of a text: a paragraph after a list or a nav is not the opening paragraph.
static OPENING_ENDS: [&str; 3] = ["ul", "ol", "nav"];

/// Elements without a closing tag.
static VOID: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr",
];

/// The class of the paragraph that has the initial.
pub static PARAGRAPH_CLASS: &str = "has-dropcap";

/// The class of the paragraph that names the letter, `dc-R`.
pub fn letter_class(letter: char) -> String {
    format!("dc-{letter}")
}

/// The color name of the product of a page, `None` for a page that belongs to no product.
pub fn accent_of(page_id: &str) -> Option<String> {
    apps::site_map()
        .product_of(page_id)
        .filter(|p| p.is_public())
        .map(|p| p.accent.clone())
}

/// One tag of the html.
struct Tag {
    start: usize,
    end: usize,
    name: String,
    closing: bool,
    self_closing: bool,
    /// The text between the name and the `>`.
    attributes: String,
}

/// The tag that starts at or after `from`, or `None`. Comments, doctypes and the bodies of scripts and
/// styles are passed over.
fn next_tag(html: &str, from: usize) -> Option<Tag> {
    let bytes = html.as_bytes();
    let mut i = from;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        if html[i..].starts_with("<!--") {
            i = html[i..].find("-->").map_or(bytes.len(), |n| i + n + 3);
            continue;
        }
        let closing = bytes.get(i + 1) == Some(&b'/');
        let name_start = i + 1 + usize::from(closing);
        let name_len = bytes[name_start.min(bytes.len())..]
            .iter()
            .take_while(|b| b.is_ascii_alphanumeric())
            .count();
        if name_len == 0 || !bytes[name_start].is_ascii_alphabetic() {
            i += 1;
            continue;
        }
        let name = html[name_start..name_start + name_len].to_ascii_lowercase();
        let mut j = name_start + name_len;
        let mut quote: Option<u8> = None;
        while j < bytes.len() {
            match (quote, bytes[j]) {
                (Some(q), b) if b == q => quote = None,
                (None, b'"') | (None, b'\'') => quote = Some(bytes[j]),
                (None, b'>') => break,
                _ => {}
            }
            j += 1;
        }
        if j >= bytes.len() {
            return None;
        }
        let attributes = html[name_start + name_len..j].to_string();
        let self_closing = attributes.trim_end().ends_with('/');
        let end = j + 1;
        if !closing && (name == "script" || name == "style") {
            let close = format!("</{name}");
            let after = html[end..].find(&close).map_or(bytes.len(), |n| end + n);
            let close_end = html[after..].find('>').map_or(bytes.len(), |n| after + n + 1);
            return Some(Tag { start: i, end: close_end, name, closing: false, self_closing: true, attributes });
        }
        return Some(Tag { start: i, end, name, closing, self_closing, attributes });
    }
    None
}

/// The value of the attribute `name` in the text of a tag.
fn attribute<'a>(attributes: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = attributes;
    while let Some(at) = rest.find(name) {
        let before_ok = at == 0 || rest.as_bytes()[at - 1].is_ascii_whitespace();
        let after = &rest[at + name.len()..];
        let trimmed = after.trim_start();
        if before_ok && trimmed.starts_with('=') {
            let value = trimmed[1..].trim_start();
            let quote = value.chars().next()?;
            if quote == '"' || quote == '\'' {
                let inner = &value[1..];
                return inner.find(quote).map(|n| &inner[..n]);
            }
            return Some(value.split(|c: char| c.is_whitespace() || c == '>').next().unwrap_or(""));
        }
        rest = after;
    }
    None
}

/// True when the class list of a tag holds `class`.
fn has_class(attributes: &str, class: &str) -> bool {
    attribute(attributes, "class").is_some_and(|c| c.split_whitespace().any(|t| t == class))
}

/// True for a container whose paragraphs are paragraphs of the page.
fn is_open(tag: &Tag) -> bool {
    tag.name == "section" || (tag.name == "div" && OPEN_DIV_CLASSES.iter().any(|c| has_class(&tag.attributes, c)))
}

/// True when `tag`, at the level of the text, ends its opening: a list, a nav, a grid of cards (a class that names a
/// grid), or a second `h2`. The first `h2` is the heading the text opens with, and `h2_seen` remembers it.
fn ends_opening(tag: &Tag, h2_seen: &mut bool) -> bool {
    if tag.name == "h2" {
        return std::mem::replace(h2_seen, true);
    }
    let grid = attribute(&tag.attributes, "class").is_some_and(|c| c.split_whitespace().any(|t| t.contains("grid")));
    grid || OPENING_ENDS.contains(&tag.name.as_str())
}

/// True when `html` shows any text outside its tags.
fn has_text(html: &str) -> bool {
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag && !c.is_whitespace() => return true,
            _ => {}
        }
    }
    false
}

/// What the scan found.
enum Scan {
    /// The first paragraph takes the initial. `span_at` is where the initial goes: before the first inline
    /// wrapper, or at the letter when the paragraph opens with the letter.
    Place { span_at: usize, letter_at: usize, letter: char },
    /// The first paragraph cannot have one, so the page has none.
    Refuse,
}

/// Looks at the paragraph that opens at `tag`. `None` means the paragraph has no text yet to judge
/// (it opens with a picture): the scan goes on.
fn judge(html: &str, tag: &Tag) -> Option<Scan> {
    let mut at = tag.end;
    let mut first_wrapper: Option<usize> = None;
    loop {
        let rest = &html[at..];
        let trimmed = rest.trim_start();
        at += rest.len() - trimmed.len();
        if trimmed.starts_with('<') {
            let Some(wrapper) = next_tag(html, at) else {
                return Some(Scan::Refuse);
            };
            if wrapper.start != at {
                return Some(Scan::Refuse);
            }
            if !wrapper.closing && !wrapper.self_closing && INLINE_WRAPPERS.contains(&wrapper.name.as_str()) {
                first_wrapper.get_or_insert(wrapper.start);
                at = wrapper.end;
                continue;
            }
            if !wrapper.closing && matches!(wrapper.name.as_str(), "img" | "picture" | "svg" | "source") {
                // a paragraph that holds only a picture is passed over, one with words after it has none
                let end = html[at..].find("</p>").map_or(html.len(), |n| at + n);
                return if has_text(&html[at..end]) { Some(Scan::Refuse) } else { None };
            }
            return Some(Scan::Refuse);
        }
        let letter = trimmed.chars().next()?;
        if !letter.is_ascii_uppercase() {
            return Some(Scan::Refuse);
        }
        return Some(Scan::Place { span_at: first_wrapper.unwrap_or(at), letter_at: at, letter });
    }
}

/// What [`place`] found in a part of a text.
enum Outcome {
    /// The initial is in the first paragraph.
    Placed(String, char),
    /// The first paragraph cannot have one.
    Refused,
    /// The part has no paragraph of the page.
    NoParagraph,
}

/// The first paragraph is one token (a key the generator asked for, see `l10n`): the English of the key is written here, with the
/// initial in it, and the paragraph says which key it is (`data-i18n-dc`), so that the script puts the initial of the translation
/// in its place. `None` when the paragraph is not a token alone, and [`judge`] looks at it as before.
fn place_token(html: &str, tag: &Tag, accent: Option<&str>) -> Option<Outcome> {
    let start = tag.end + html[tag.end..].find(OPEN).filter(|at| html[tag.end..tag.end + at].trim().is_empty())?;
    let close = start + html[start..].find(CLOSE)?;
    let end = close + CLOSE.len_utf8();
    let after = &html[end..];
    if !after.trim_start().starts_with("</p>") {
        return None;
    }
    let (key, english, quoted) = lone_token(&html[start + OPEN.len_utf8()..close])?;
    let letter = english.chars().next()?;
    if !letter.is_ascii_uppercase() {
        return Some(Outcome::Refused);
    }
    let rest = &english[letter.len_utf8()..];
    let rest = if quoted { esc(rest) } else { escape_text(rest) };
    let accent_attribute = accent.map(|a| format!(" data-accent=\"{a}\"")).unwrap_or_default();
    let mut out = String::with_capacity(html.len() + 160);
    out.push_str(&html[..tag.start]);
    out.push_str(&format!(
        "<p class=\"{PARAGRAPH_CLASS} {}\"{accent_attribute} data-i18n-dc=\"{key}\">",
        letter_class(letter)
    ));
    out.push_str(&html[tag.end..start]);
    out.push_str(&format!("<span class=\"dropcap\">{letter}</span>{rest}"));
    out.push_str(after);
    Some(Outcome::Placed(out, letter))
}

/// Puts the initial in the first paragraph of `html`. `html` starts inside the element that holds the
/// text, and the scan ends where that element ends.
fn place(html: &str, accent: Option<&str>) -> Outcome {
    let mut stack: Vec<bool> = Vec::new();
    let mut from = 0;
    let mut h2_seen = false;
    while let Some(tag) = next_tag(html, from) {
        from = tag.end;
        if tag.closing {
            if stack.pop().is_none() {
                return Outcome::NoParagraph;
            }
            continue;
        }
        if VOID.contains(&tag.name.as_str()) || tag.self_closing {
            continue;
        }
        let text_level = stack.iter().all(|open| *open);
        if text_level && ends_opening(&tag, &mut h2_seen) {
            return Outcome::Refused;
        }
        if tag.name == "p" {
            if text_level && tag.attributes.trim().is_empty() {
                if let Some(outcome) = place_token(html, &tag, accent) {
                    return outcome;
                }
                match judge(html, &tag) {
                    Some(Scan::Place { span_at, letter_at, letter }) => {
                        let accent_attribute = accent
                            .map(|a| format!(" data-accent=\"{a}\""))
                            .unwrap_or_default();
                        let mut out = String::with_capacity(html.len() + 120);
                        out.push_str(&html[..tag.start]);
                        out.push_str(&format!(
                            "<p class=\"{PARAGRAPH_CLASS} {}\"{accent_attribute}>",
                            letter_class(letter)
                        ));
                        out.push_str(&html[tag.end..span_at]);
                        out.push_str(&format!("<span class=\"dropcap\">{letter}</span>"));
                        out.push_str(&html[span_at..letter_at]);
                        out.push_str(&html[letter_at + letter.len_utf8()..]);
                        return Outcome::Placed(out, letter);
                    }
                    Some(Scan::Refuse) => return Outcome::Refused,
                    None => {}
                }
            }
            stack.push(false);
            continue;
        }
        stack.push(is_open(&tag));
    }
    Outcome::NoParagraph
}

/// The html with the initial put in the first paragraph, and its letter. `None` when the first
/// paragraph cannot have one, or when there is none. `html` starts inside the element that holds the
/// text, and the scan ends where that element ends. `accent` names the color of the product.
pub fn mark(html: &str, accent: Option<&str>) -> Option<(String, char)> {
    match place(html, accent) {
        Outcome::Placed(out, letter) => Some((out, letter)),
        Outcome::Refused | Outcome::NoParagraph => None,
    }
}

/// The class list of the first `docs-content` element of `main`, and where its content starts. A
/// `docs-wide` element is passed over: it is a reference, not a text.
fn docs_content(main: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(tag) = next_tag(main, from) {
        from = tag.end;
        if !tag.closing && tag.name == "div" && has_class(&tag.attributes, "docs-content") {
            return if has_class(&tag.attributes, "docs-wide") { None } else { Some(tag.end) };
        }
    }
    None
}

/// `main` with the initial in the first paragraph of its docs content. `page_id` is the id that lights
/// the navigation, which names the product and so the color. A page with no docs content, or a text
/// that cannot have an initial, comes back as it is.
pub fn mark_main(main: &str, page_id: &str) -> String {
    let Some(start) = docs_content(main) else {
        return main.to_string();
    };
    let accent = accent_of(page_id);
    match mark(&main[start..], accent.as_deref()) {
        Some((inner, _)) => format!("{}{}", &main[..start], inner),
        None => main.to_string(),
    }
}

/// The first paragraph of a text that is cut into parts (the sections of a page): the parts in order,
/// and the initial goes into the first part that has a paragraph of the page. Returns the letter, or
/// `None` when that paragraph cannot have one.
pub fn mark_parts(parts: &mut [String], accent: Option<&str>) -> Option<char> {
    for part in parts.iter_mut() {
        match place(part, accent) {
            Outcome::Placed(html, letter) => {
                *part = html;
                return Some(letter);
            }
            Outcome::Refused => return None,
            Outcome::NoParagraph => {}
        }
    }
    None
}

/// The model of the geometry, in lines of the paragraph. The tests check it against the font files
/// and the numbers of the stylesheet.
pub mod geometry {
    /// The metrics of a font that matter here, in em.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct Face {
        pub ascent: f64,
        pub descent: f64,
        pub cap: f64,
    }

    /// Where the ink of the initial lies, from the top of the paragraph, in lines.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct Span {
        pub top: f64,
        pub bottom: f64,
    }

    /// The font size of the initial as a factor of the font size of the paragraph:
    /// `((N - 1) * line_height + cap) / ink`.
    pub fn size_factor(lines: u32, line_height: f64, cap: f64, ink: f64) -> f64 {
        ((f64::from(lines) - 1.0) * line_height + cap) / ink
    }

    /// The baseline of line `n` (counted from 1) of a paragraph with the font `body`, from the top of the
    /// paragraph, in lines. The line box is `line_height` em tall and the glyphs sit in the middle of
    /// it, with half of the leading above and half below.
    pub fn baseline(n: u32, line_height: f64, body: Face) -> f64 {
        let leading = line_height - (body.ascent + body.descent);
        ((f64::from(n) - 1.0) * line_height + leading / 2.0 + body.ascent) / line_height
    }

    /// The ink of the initial. The float is one line box that is `lines` lines tall, the font of the
    /// initial `initial` has the size `size_factor`, and the letter is moved down by `shift_em` em of it.
    pub fn ink(lines: u32, line_height: f64, body: Face, initial: Face, ink_em: f64, shift_em: f64) -> Span {
        let size = size_factor(lines, line_height, body.cap, ink_em);
        let box_height = f64::from(lines) * line_height / size;
        let leading = box_height - (initial.ascent + initial.descent);
        let baseline = (leading / 2.0 + initial.ascent + shift_em) * size / line_height;
        Span { top: baseline - ink_em * size / line_height, bottom: baseline }
    }

    /// The top of the capitals of line 1, from the top of the paragraph, in lines.
    pub fn cap_top(line_height: f64, body: Face) -> f64 {
        baseline(1, line_height, body) - body.cap / line_height
    }

    /// The left margin of the initial, in em of the initial: `margin: 0 0.06em 0 0`. The capitals of Capo Ecclesia
    /// start at the origin, so the initial starts at the edge of the text.
    pub const MARGIN_LEFT: f64 = 0.0;

    /// The right margin of the initial, in lines of the paragraph: `margin-right: calc(0.3lh / var(--dc-lines))`, and
    /// `lh` in a margin is the line height of the float, which is `--dc-lines` lines tall.
    pub const MARGIN_RIGHT_LINES: f64 = 0.3;

    /// The width of the float that holds the initial, in em of the paragraph. `advance` is the width of the capital
    /// in em of its own font. The glyph has the size `size_factor`, and the margins stand left and right of it.
    pub fn float_width(advance: f64, lines: u32, line_height: f64, cap: f64, ink: f64) -> f64 {
        (advance + MARGIN_LEFT) * size_factor(lines, line_height, cap, ink) + MARGIN_RIGHT_LINES * line_height
    }

    /// The number of lines a paragraph takes when its first `beside` lines stand next to the initial. The breaker is
    /// the plain one: a word goes on the line while it fits, and a word wider than a line stands alone on one. A
    /// browser that hyphenates, or breaks a paragraph for the best look, never needs more lines than this.
    ///
    /// All the widths have one unit, em of the paragraph: `words` are the words, `space` is the gap between two of
    /// them, `narrow` is the width of the lines next to the initial and `full` the width of the others.
    pub fn lines_beside(words: &[f64], space: f64, full: f64, narrow: f64, beside: u32) -> u32 {
        let mut lines = 1;
        let mut used: Option<f64> = None;
        for &word in words {
            let width = if lines <= beside { narrow } else { full };
            used = match used {
                None => Some(word),
                Some(so_far) if so_far + space + word <= width => Some(so_far + space + word),
                Some(_) => {
                    lines += 1;
                    Some(word)
                }
            };
        }
        lines
    }
}

#[cfg(test)]
#[path = "dropcap_test.rs"]
mod dropcap_test;
