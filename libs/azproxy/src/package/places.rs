//! Where a word stands in a program: in the code, in a text, or beside the code (a comment, the page around PHP). For the detector of
//! secrets: a word without quotes is a name in the code (`$password = SOME_NAME`) and a password in a text
//! (`"host=db password=Sommerurlaub"`) or in a comment (`# password: Sommerurlaub`). PHP is read by its lexer. A script is read from its
//! start to its end, so that a comment and a text in backticks go on over their lines; where the quotes of a line do not come in pairs,
//! the answer is that nobody knows.

use super::phpscan::{lex, Tok};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// A name, an operator, a call.
    Code,
    /// Inside the quotes of a text.
    Text,
    /// In a comment, or in the page around PHP (a file of settings that ends in `.php` or `.inc` and has no PHP in it is all page).
    Prose,
    /// In a line of a script whose quotes do not come in pairs (`<p>Don't ask</p>` of a `.jsx`): it may be any of the three.
    Unknown,
}

/// What a quote in front of a value is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opening {
    /// It opens a text, or stands inside one that has other quotes: the value is one.
    Opens,
    /// It ends a text: what follows is code between two texts, `'...?token=' . $token . '&x=1'`.
    Ends,
    /// It ends a text as far as a script can be read without running it.
    MayEnd,
}

/// How a file is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    /// PHP, read by the lexer.
    Php,
    /// JavaScript and its kin.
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

/// A line that is longer was made by a tool.
pub const LONG_LINE: usize = 1000;

/// What a piece of a script is; everything between the pieces is code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Piece {
    /// A text, with its quote.
    Text(u8),
    Comment,
    /// The quotes of the line do not come in pairs.
    Unknown,
}

/// The tokens of a PHP file.
struct Php {
    /// From, to, and whether it is a text.
    tokens: Vec<(usize, usize, bool)>,
    /// From each `<?php` to the end of its `?>`.
    inside: Vec<(usize, usize)>,
}

/// The scripts of a file and what they are made of.
#[derive(Default)]
struct Scripts {
    /// The whole file, or the insides of the `<script>` elements of a page (also of the page around PHP).
    inside: Vec<(usize, usize)>,
    pieces: Vec<(usize, usize, Piece)>,
}

/// The places of one file. Each reader runs once, when it is asked for the first time.
pub struct Places<'a> {
    bytes: &'a [u8],
    lang: Lang,
    php: Option<Php>,
    scripts: Option<Scripts>,
}

/// The one of `ranges` (in order, none over another) that holds `at`.
fn holds(ranges: &[(usize, usize)], at: usize) -> bool {
    ranges.partition_point(|&(start, _)| start <= at).checked_sub(1).is_some_and(|index| at < ranges[index].1)
}

impl<'a> Places<'a> {
    #[must_use]
    pub fn new(bytes: &'a [u8], lang: Lang) -> Places<'a> {
        Places { bytes, lang, php: None, scripts: None }
    }

    fn php(&mut self) -> &Php {
        let bytes = self.bytes;
        self.php.get_or_insert_with(|| {
            let tokens = lex(bytes, true).tokens;
            let mut inside: Vec<(usize, usize)> = Vec::new();
            let mut open: Option<usize> = None;
            for token in &tokens {
                match &token.tok {
                    Tok::Open => open = open.or(Some(token.start)),
                    Tok::Close => inside.extend(open.take().map(|start| (start, token.end))),
                    // PHP reads nothing behind it: `<?php exit; __halt_compiler();` over a file of settings.
                    Tok::Ident(name) if name.eq_ignore_ascii_case("__halt_compiler") => {
                        inside.extend(open.take().map(|start| (start, token.end)));
                        break;
                    }
                    _ => {}
                }
            }
            inside.extend(open.map(|start| (start, bytes.len())));
            Php { tokens: tokens.iter().map(|token| (token.start, token.end, matches!(token.tok, Tok::Str(_)))).collect(), inside }
        })
    }

    fn scripts(&mut self) -> &Scripts {
        if self.scripts.is_none() {
            let read = match self.lang {
                Lang::Script | Lang::Style => Scripts::read(self.bytes, vec![(0, self.bytes.len())], self.lang),
                Lang::Page | Lang::Plain => Scripts::read(self.bytes, scripts_of(self.bytes), Lang::Script),
                Lang::Php => {
                    // The page alone: a `<script` in a text of PHP opens none, and a quote in PHP is none of the script.
                    let mut page = self.bytes.to_vec();
                    for &(start, end) in &self.php().inside {
                        page[start..end].iter_mut().filter(|byte| **byte != b'\n').for_each(|byte| *byte = b' ');
                    }
                    let inside = scripts_of(&page);
                    Scripts::read(&page, inside, Lang::Script)
                }
            };
            self.scripts = Some(read);
        }
        self.scripts.get_or_insert_with(Scripts::default)
    }

    /// How the byte `at` is read: a page of HTML and the page around PHP have scripts in them.
    pub fn lang_at(&mut self, at: usize) -> Lang {
        let lang = self.lang;
        match lang {
            Lang::Php if holds(&self.php().inside, at) => Lang::Php,
            Lang::Php | Lang::Page => {
                if holds(&self.scripts().inside, at) {
                    Lang::Script
                } else {
                    Lang::Page
                }
            }
            Lang::Script | Lang::Style | Lang::Plain => lang,
        }
    }

    /// The token of PHP that holds the byte `at`; none in a comment.
    fn token(&mut self, at: usize) -> Option<(usize, usize, bool)> {
        let tokens = &self.php().tokens;
        let next = tokens.partition_point(|&(start, ..)| start <= at);
        next.checked_sub(1).map(|index| tokens[index]).filter(|&(_, end, _)| at < end)
    }

    /// The piece of a script that holds the byte `at`; none in its code.
    fn piece(&mut self, at: usize) -> Option<(usize, usize, Piece)> {
        let pieces = &self.scripts().pieces;
        let next = pieces.partition_point(|&(start, ..)| start <= at);
        next.checked_sub(1).map(|index| pieces[index]).filter(|&(_, end, _)| at < end)
    }

    /// Where the byte `at` stands; its line is `from..to`.
    pub fn at(&mut self, (from, to): (usize, usize), at: usize) -> Place {
        let lang = self.lang_at(at);
        match lang {
            Lang::Php => match self.token(at) {
                Some((.., true)) => Place::Text,
                Some(_) => Place::Code,
                None => Place::Prose,
            },
            Lang::Script | Lang::Style => match self.piece(at) {
                Some((.., Piece::Text(_))) => Place::Text,
                Some((.., Piece::Comment)) => Place::Prose,
                // `// Don't share` of a `.scss`: a style sheet has no code that such a line could be.
                Some((.., Piece::Unknown)) if lang == Lang::Style => Place::Prose,
                Some((.., Piece::Unknown)) => Place::Unknown,
                // A line of a long comment has a star in front, by custom; its start may stand in another part of a large file.
                None if self.bytes[from..to.min(from + LONG_LINE)].trim_ascii_start().starts_with(b"*") => Place::Prose,
                // `//` is a comment in `.scss` and `.less` and none in `.css` (`url(//a.test/b); /*`), so it ends nothing for the reader.
                None if lang == Lang::Style && self.bytes[from.max(at.saturating_sub(LONG_LINE))..at].windows(2).any(|two| two == b"//") => Place::Prose,
                None => Place::Code,
            },
            Lang::Page | Lang::Plain => Place::Prose,
        }
    }

    /// What the quote at `at` is.
    pub fn quote(&mut self, at: usize) -> Opening {
        match self.lang_at(at) {
            Lang::Php => match self.token(at) {
                Some((start, end, true)) if at != start && at + 1 == end => Opening::Ends,
                _ => Opening::Opens,
            },
            Lang::Script => match self.piece(at) {
                Some((start, end, Piece::Text(quote))) if at != start && at + 1 == end && self.bytes[at] == quote => Opening::MayEnd,
                _ => Opening::Opens,
            },
            Lang::Style | Lang::Page | Lang::Plain => Opening::Opens,
        }
    }
}

/// The insides of the `<script>` elements.
fn scripts_of(bytes: &[u8]) -> Vec<(usize, usize)> {
    let is_tag = |at: usize, tag: &[u8]| bytes[at..].get(..tag.len()).is_some_and(|start| start.eq_ignore_ascii_case(tag));
    let mut out = Vec::new();
    let mut open: Option<usize> = None;
    // `<!-- <script> -->` opens none.
    let mut comment_end = 0;
    for (at, _) in bytes.iter().enumerate().filter(|(_, &byte)| byte == b'<') {
        if at < comment_end {
            continue;
        }
        match open {
            None if is_tag(at, b"<!--") => comment_end = bytes[at + 2..].windows(3).position(|three| three == b"-->").map_or(bytes.len(), |length| at + 2 + length + 3),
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

/// The most `${` that stand open in each other in one script.
const MAX_NESTED: usize = 100;

/// How a text in backticks goes on.
enum Backtick {
    /// Its last backtick is before this place.
    Ends(usize),
    /// A `${` ends before this place: code follows.
    Code(usize),
    /// The script ends in it.
    Open,
}

fn backtick(bytes: &[u8], mut at: usize, to: usize) -> Backtick {
    while at < to {
        match bytes[at] {
            b'\\' => at += 1,
            b'`' => return Backtick::Ends(at + 1),
            b'$' if bytes[..to].get(at + 1) == Some(&b'{') => return Backtick::Code(at + 2),
            _ => {}
        }
        at += 1;
    }
    Backtick::Open
}

/// The end of the text in quotes that starts at `at`, or none when its line ends first.
fn text_end(bytes: &[u8], at: usize, to: usize) -> Option<usize> {
    let mut end = at + 1;
    while end < to {
        match bytes[end] {
            // A text goes on behind a `\` at the end of a line.
            b'\\' if bytes[..to].get(end + 1..end + 3) == Some(&b"\r\n"[..]) => end += 2,
            b'\\' => end += 1,
            b'\n' => return None,
            byte if byte == bytes[at] => return Some(end + 1),
            _ => {}
        }
        end += 1;
    }
    None
}

/// The longest regular expression that is read: each `/` of a long line would be read to the end of it.
const MAX_REGEX: usize = 4_096;

/// The end of the regular expression that starts with the `/` at `at`, or none when its line ends first: then the sign divides.
fn regex_end(bytes: &[u8], at: usize, to: usize) -> Option<usize> {
    let to = to.min(at + MAX_REGEX);
    let (mut end, mut in_class) = (at + 1, false);
    while end < to {
        match bytes[end] {
            b'\\' => end += 1,
            b'\n' => return None,
            b'[' => in_class = true,
            b']' => in_class = false,
            b'/' if !in_class => return Some(end + 1),
            _ => {}
        }
        end += 1;
    }
    None
}

/// Whether a `/` behind the code that ends with the byte `last` opens a regular expression. Behind a value it divides, and behind `<` it is
/// a tag of a `.jsx`.
fn opens_regex(bytes: &[u8], from: usize, last: Option<usize>) -> bool {
    let Some(last) = last else { return true };
    match bytes[last] {
        sign @ (b'+' | b'-') => last == from || bytes[last - 1] != sign,
        b'(' | b'[' | b'{' | b',' | b';' | b'=' | b':' | b'!' | b'&' | b'|' | b'?' | b'*' | b'%' | b'~' | b'^' | b'>' => true,
        byte if byte.is_ascii_alphabetic() => {
            let is_name = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'_' || *byte == b'$' || *byte == b'.';
            let length = bytes[from..=last].iter().rev().take(12).take_while(|byte| is_name(byte)).count();
            [&b"return"[..], b"typeof", b"case", b"in", b"of", b"delete", b"void", b"throw", b"new", b"do", b"else", b"yield", b"await", b"instanceof"].contains(&&bytes[last + 1 - length..=last])
        }
        _ => false,
    }
}

impl Scripts {
    fn read(bytes: &[u8], inside: Vec<(usize, usize)>, lang: Lang) -> Scripts {
        let mut pieces = Vec::new();
        for &(from, to) in &inside {
            let first = pieces.len();
            match read_script(bytes, (from, to), lang, &mut pieces) {
                Read::Whole => {}
                Read::Lost => {
                    pieces.truncate(first);
                    pieces.push((from, to, Piece::Unknown));
                }
            }
        }
        Scripts { inside, pieces }
    }
}

/// How the reading of a script ended.
#[must_use]
enum Read {
    Whole,
    /// A text in backticks has no end, so nobody knows which of them open one.
    Lost,
}

/// Reads the script `from..to` and writes down its texts and comments.
fn read_script(bytes: &[u8], (from, to): (usize, usize), lang: Lang, pieces: &mut Vec<(usize, usize, Piece)>) -> Read {
    let mut at = from;
    // The start of the line, or the end of the piece that reaches into it.
    let mut line = from;
    let mut last: Option<usize> = None;
    // For each `${` that is open, the braces that are open in it.
    let mut nested: Vec<usize> = Vec::new();
    while at < to {
        let byte = bytes[at];
        let next = bytes[..to].get(at + 1).copied();
        // A text in backticks starts here, or goes on behind the `}` of its code.
        let goes_on = byte == b'}' && nested.last() == Some(&0);
        let (end, piece) = match (byte, next) {
            (b'`', _) | (b'}', _) if lang == Lang::Script && (byte == b'`' || goes_on) => {
                if goes_on {
                    nested.pop();
                }
                match backtick(bytes, at + 1, to) {
                    Backtick::Ends(end) => (end, Piece::Text(b'`')),
                    Backtick::Code(end) if nested.len() < MAX_NESTED => {
                        nested.push(0);
                        (end, Piece::Text(b'`'))
                    }
                    Backtick::Code(_) | Backtick::Open => return Read::Lost,
                }
            }
            (b'\'' | b'"', _) => match text_end(bytes, at, to) {
                Some(end) => (end, Piece::Text(byte)),
                // The braces of this line were counted, and nobody knows which of them are real.
                None if !nested.is_empty() => return Read::Lost,
                None => {
                    while pieces.last().is_some_and(|&(start, ..)| start >= line) {
                        pieces.pop();
                    }
                    at = line;
                    (bytes[line..to].iter().position(|&byte| byte == b'\n').map_or(to, |length| line + length), Piece::Unknown)
                }
            },
            (b'/', Some(b'/')) if lang == Lang::Script => (bytes[at..to].iter().position(|&byte| byte == b'\n').map_or(to, |length| at + length), Piece::Comment),
            (b'/', Some(b'*')) => (bytes[at + 2..to].windows(2).position(|two| two == b"*/").map_or(to, |length| at + 2 + length + 2), Piece::Comment),
            _ => {
                let regex = (byte == b'/' && lang == Lang::Script && opens_regex(bytes, from, last)).then(|| regex_end(bytes, at, to)).flatten();
                match (byte, nested.last_mut()) {
                    (b'{', Some(open)) => *open += 1,
                    (b'}', Some(open)) => *open = open.saturating_sub(1),
                    _ => {}
                }
                if byte == b'\n' {
                    line = at + 1;
                } else if !byte.is_ascii_whitespace() {
                    last = Some(regex.map_or(at, |end| end - 1));
                }
                at = regex.unwrap_or(at + 1);
                continue;
            }
        };
        pieces.push((at, end, piece));
        // A comment is no value: what stands before it decides about a `/` behind it.
        if piece != Piece::Comment {
            last = Some(end - 1);
        }
        if bytes[at..end].contains(&b'\n') {
            line = end;
        }
        at = end;
    }
    Read::Whole
}

#[cfg(test)]
#[path = "places_test.rs"]
mod tests;
