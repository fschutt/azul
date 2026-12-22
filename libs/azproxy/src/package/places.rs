//! Where a word stands in a program: in the code, in a text, or beside the code (a comment, the page around PHP). For the detector of
//! secrets: a word without quotes is a name in the code (`$password = SOME_NAME`) and a password in a text
//! (`"host=db password=Sommerurlaub"`) or in a comment (`# password: Sommerurlaub`).

use super::phpscan::{lex, Tok};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// A name, an operator, a call.
    Code,
    /// Inside the quotes of a text.
    Text,
    /// In a comment, or in the page around PHP (a file of settings that ends in `.php` or `.inc` and has no PHP in it is all page).
    Prose,
}

/// How a file is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    /// PHP, read by the lexer.
    Php,
    /// JavaScript and its kin, read line by line.
    Script,
    /// HTML, with or without scripts in it.
    Page,
    /// A style sheet.
    Style,
    /// Anything else: settings, notes, data. A word has no quotes there, and nothing in it is code.
    Plain,
}

impl Lang {
    #[must_use]
    pub fn of(path: &str) -> Lang {
        let lower = path.to_ascii_lowercase();
        let ends = |all: &[&str]| all.iter().any(|end| lower.ends_with(end));
        if super::detect::is_php_path(path) || ends(&[".test"]) {
            Lang::Php
        } else if ends(&[".js", ".mjs", ".cjs", ".jsx", ".ts", ".tsx"]) {
            Lang::Script
        } else if ends(&[".html", ".htm", ".vue", ".svelte"]) {
            Lang::Page
        } else if ends(&[".css", ".scss", ".less"]) {
            Lang::Style
        } else {
            Lang::Plain
        }
    }
}

/// A line that is longer was made by a tool; it is not read from its start for each word in it.
pub const LONG_LINE: usize = 1000;

/// The places of one file. The lexer runs once, when it is asked for the first time.
pub struct Places<'a> {
    bytes: &'a [u8],
    lang: Lang,
    /// The tokens: from, to, and whether it is a text.
    tokens: Option<Vec<(usize, usize, bool)>>,
    /// The insides of the `<script>` elements of a page, also of the page around PHP.
    scripts: Option<Vec<(usize, usize)>>,
}

impl<'a> Places<'a> {
    #[must_use]
    pub fn new(bytes: &'a [u8], lang: Lang) -> Places<'a> {
        Places { bytes, lang, tokens: None, scripts: None }
    }

    /// Whether the byte `at` of a page stands in a script.
    fn is_in_script(&mut self, at: usize) -> bool {
        let bytes = self.bytes;
        let scripts = self.scripts.get_or_insert_with(|| scripts_of(bytes));
        let next = scripts.partition_point(|&(start, _)| start <= at);
        next.checked_sub(1).is_some_and(|index| at < scripts[index].1)
    }

    /// How the byte `at` is read: the page around PHP and a page of HTML have scripts in them.
    fn lang_at(&mut self, at: usize) -> Lang {
        match self.lang {
            Lang::Php if self.token(at).is_none() && self.is_in_script(at) => Lang::Script,
            Lang::Page => if self.is_in_script(at) { Lang::Script } else { Lang::Page },
            lang => lang,
        }
    }

    /// The token that holds the byte `at`.
    fn token(&mut self, at: usize) -> Option<(usize, usize, bool)> {
        let bytes = self.bytes;
        let tokens = self.tokens.get_or_insert_with(|| lex(bytes, true).tokens.iter().map(|token| (token.start, token.end, matches!(token.tok, Tok::Str(_)))).collect());
        let next = tokens.partition_point(|&(start, ..)| start <= at);
        next.checked_sub(1).map(|index| tokens[index]).filter(|&(_, end, _)| at < end)
    }

    /// Where the byte `at` stands; its line is `from..to`.
    pub fn at(&mut self, (from, to): (usize, usize), at: usize) -> Place {
        match self.lang_at(at) {
            Lang::Php => match self.token(at) {
                Some((.., true)) => Place::Text,
                Some(_) => Place::Code,
                None => Place::Prose,
            },
            Lang::Script | Lang::Style if to - from > LONG_LINE => Place::Code,
            Lang::Script | Lang::Style => in_line(&self.bytes[from..to], at - from).0,
            Lang::Page | Lang::Plain => Place::Prose,
        }
    }

    /// Whether the quote at `at` opens a text (or stands inside one that has other quotes): behind the end of a text,
    /// `'...?token=' . $token . '&x=1'`, what looks like a value in quotes is code.
    pub fn opens(&mut self, (from, to): (usize, usize), at: usize) -> bool {
        match self.lang_at(at) {
            Lang::Php => self.token(at).is_none_or(|(start, end, is_text)| !is_text || at == start || at + 1 != end),
            Lang::Script if to - from <= LONG_LINE => {
                let (place, quote) = in_line(&self.bytes[from..to], at - from);
                place != Place::Text || quote != self.bytes[at]
            }
            _ => true,
        }
    }
}

/// The insides of the `<script>` elements.
fn scripts_of(bytes: &[u8]) -> Vec<(usize, usize)> {
    let is_tag = |at: usize, tag: &[u8]| bytes[at..].get(..tag.len()).is_some_and(|start| start.eq_ignore_ascii_case(tag));
    let mut out = Vec::new();
    let mut open: Option<usize> = None;
    for (at, _) in bytes.iter().enumerate().filter(|(_, &byte)| byte == b'<') {
        match open {
            None if is_tag(at, b"<script") => open = bytes[at..].iter().take(4_096).position(|&byte| byte == b'>').map(|end| at + end + 1),
            Some(start) if is_tag(at, b"</script") && at >= start => {
                out.push((start, at));
                open = None;
            }
            _ => {}
        }
    }
    out.extend(open.map(|start| (start, bytes.len())));
    out
}

/// The place of a byte in a line of JavaScript or of a style sheet, and the quote of the text that it stands in.
fn in_line(line: &[u8], at: usize) -> (Place, u8) {
    let start = line.trim_ascii_start();
    // A line of a long comment has a star in front, by custom.
    if start.starts_with(b"*") {
        return (Place::Prose, 0);
    }
    let mut quote = 0u8;
    let mut index = 0;
    while index < at.min(line.len()) {
        let byte = line[index];
        let next = line.get(index + 1).copied();
        if quote != 0 {
            if byte == b'\\' {
                index += 1;
            } else if byte == quote {
                quote = 0;
            }
        } else if matches!(byte, b'\'' | b'"' | b'`') {
            quote = byte;
        } else if byte == b'/' && next == Some(b'/') {
            return (Place::Prose, 0);
        } else if byte == b'/' && next == Some(b'*') {
            match line[index + 2..].windows(2).position(|two| two == b"*/") {
                Some(length) if index + 2 + length + 2 <= at => index += 2 + length + 1,
                _ => return (Place::Prose, 0),
            }
        }
        index += 1;
    }
    (if quote == 0 { Place::Code } else { Place::Text }, quote)
}

#[cfg(test)]
#[path = "places_test.rs"]
mod tests;
