//! What the HTML of a mail holds that a person does not see at once: where its links go, whether it asks for a password.
//! A small reader of tags, not of HTML: what is shown is made by the app's own parser, this one only looks.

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
    /// There is more than was read: more links than [`MOST_LINKS`], a longer document.
    pub cut: bool,
}

/// The most characters of a page's text that are kept.
const MOST_PAGE_TEXT: usize = 200_000;

/// The names programs give the box of the message that is answered, and to the sign after which nothing but it follows.
static QUOTES: &[&str] = &["gmail_quote", "yahoo_quoted", "olk_src_body_section"];
static NOTHING_ELSE: &[&str] = &["divrplyfwdmsg", "appendonsend"];

impl Page {
    fn add(&mut self, text: &str, quoted: bool) {
        if self.text.len() < 4 * MOST_PAGE_TEXT {
            let text = decoded(text);
            self.text.push_str(&text);
            if !quoted {
                self.own_text.push_str(&text);
            }
        }
    }

    /// Text that is shown, and that of the open link.
    fn see(&mut self, text: &str, open: &mut Option<Anchor>, quoted: bool) {
        self.letters += text.chars().filter(|c| !c.is_whitespace()).count();
        self.add(text, quoted);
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
        .take(12)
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

static ASKED_FOR: [&str; 6] = ["href", "type", "http-equiv", "alt", "id", "class"];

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

/// What is quoted, from the tag that begins it to its end tag.
struct Quote {
    tag: String,
    depth: usize,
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
        ..Page::default()
    };
    let mut open: Option<Anchor> = None;
    let mut quote: Option<Quote> = None;
    let mut old = false;
    // how deep in drawings and formulas: there a style or a title is a tag like any other
    let mut foreign = 0_usize;
    while let Some(at) = rest.find('<') {
        let (text, behind) = rest.split_at(at);
        let behind = &behind[1..];
        page.see(text, &mut open, quote.is_some() || old);
        if let Some(comment) = behind.strip_prefix("!--") {
            rest = &comment[end_of_comment(comment)..];
            continue;
        }
        if let Some(data) = behind.strip_prefix("![CDATA[").filter(|_| foreign > 0) {
            let (text, after) = data.split_once("]]>").unwrap_or((data, ""));
            page.see(text, &mut open, quote.is_some() || old);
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
            page.see("<", &mut open, quote.is_some() || old);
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
            page.add("\n", quote.is_some() || old);
            if let Some(anchor) = open.as_mut() {
                anchor.text.push(' ');
            }
        }
        follow_quote(&tag, &mut quote);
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
    page.see(rest, &mut open, quote.is_some() || old);
    page.close(&mut open);
    page
}

/// Begins and ends what is quoted. An answer can stand below it: Thunderbird writes it there.
fn follow_quote(tag: &Tag, quote: &mut Option<Quote>) {
    match quote {
        Some(open) if tag.name == open.tag => open.depth += 1,
        Some(open) if tag.name.strip_prefix('/') == Some(open.tag.as_str()) => {
            open.depth -= 1;
            if open.depth == 0 {
                *quote = None;
            }
        }
        Some(_) => {}
        None => {
            let named = || {
                ["id", "class"]
                    .iter()
                    .filter_map(|key| tag.get(key))
                    .any(|value| {
                        QUOTES
                            .iter()
                            .any(|mark| value.to_ascii_lowercase().contains(mark))
                    })
            };
            if !tag.name.starts_with('/') && (tag.name == "blockquote" || named()) {
                *quote = Some(Quote {
                    tag: tag.name.clone(),
                    depth: 1,
                });
            }
        }
    }
}

#[cfg(test)]
#[path = "html_test.rs"]
mod html_test;
