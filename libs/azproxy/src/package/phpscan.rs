//! A PHP lexer, just enough to find what the packager needs (DESIGN 2.2, 4.9): the SQL call sites and their first argument, the
//! includes, the functions and classes a file calls, and the short open tags. It reads text and never runs it.
//!
//! The lexer knows the two modes of a PHP file (HTML outside `<?php ... ?>`), the strings (single, double, heredoc, nowdoc, backtick)
//! with their escapes, and the comments. A double-quoted string or heredoc with a `$` in it is interpolated: its value is not known.
//!
//! A call site is classified as:
//! - `Literal`: the SQL is one string written at the call (`->query('SELECT ...', ...)`): it can be rewritten in place;
//! - `VarLiteral`: the SQL is a variable that was given one string in the same function (`$sql = '...'; ->query($sql)`);
//! - `PassThrough`: the SQL is a parameter of the function (the DB layer itself: its callers are the sites);
//! - `Builder`: a query builder call with a table name (`->insert('users', $fields)`): the builder makes the SQL;
//! - `Dynamic`: anything else (concatenation, interpolation, a call): reported with an offered rewrite when one can be made.

/// One token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tok {
    /// `<?php`, `<?=` or `<?`.
    Open,
    /// `?>`.
    Close,
    Ident(String),
    /// `$name`, without the `$`.
    Var(String),
    /// A string: its value when it has no interpolation.
    Str(Option<String>),
    Num,
    /// An operator or a punctuation mark: `->` (also for `?->`), `::`, `=>`, `.=`, `==`, `.`, `=`, `(`, `)`, `,`, `;`, `{`, `}`...
    Op(&'static str),
}

/// A token and where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub tok: Tok,
    /// The byte span in the file.
    pub start: usize,
    pub end: usize,
    /// From 1.
    pub line: usize,
}

/// What the lexer gives.
#[derive(Clone, Debug, Default)]
pub struct Lexed {
    pub tokens: Vec<Token>,
    /// The lines of each short open tag (`<?` with no `php`), when short tags are read.
    pub short_tags: Vec<usize>,
    /// The lexer stopped at the cap of tokens.
    pub capped: bool,
    /// The code inside strings (`{$row['x']}`, without the braces), by its byte span; only from [`lex_full`].
    pub inner: Vec<(usize, usize)>,
    /// The names with an offset inside strings (`${row[name]}`, the part between the braces); only from [`lex_full`].
    pub names: Vec<(usize, usize)>,
    /// The places of `#[` that start a comment of old code (PHP 8 reads an attribute there); only from [`lex_full`].
    pub old_comments: Vec<usize>,
}

/// The most tokens of one file.
pub const MAX_TOKENS: usize = 2_000_000;

static OPS: [&str; 30] = [
    "?->", "->", "::", "=>", ".=", "===", "==", "!==", "!=", "<=", ">=", "&&", "||", "??", "++", "--", "+=", "-=", ".", "=", "(", ")", ",", ";", "{", "}", "[", "]", "\\", "?",
];

/// Reads a file. `short_tags`: whether `<?` opens PHP (the setting `short_open_tag`).
#[must_use]
pub fn lex(bytes: &[u8], short_tags: bool) -> Lexed {
    let mut lexer = Lexer { bytes, at: 0, line: 1, out: Lexed::default(), short_tags, full: false, round: 0, ahead: ahead_of(bytes) };
    lexer.run();
    lexer.out
}

/// [`lex`] for the rewrites of old code: every operator is a token (the scans above it need only some of them), and the code
/// inside strings is listed.
#[must_use]
pub fn lex_full(bytes: &[u8], short_tags: bool) -> Lexed {
    let mut lexer = Lexer { bytes, at: 0, line: 1, out: Lexed::default(), short_tags, full: true, round: 0, ahead: ahead_of(bytes) };
    lexer.run();
    lexer.out
}

/// The tokens of a piece of code without its open tag (a span of [`Lexed::inner`]), from the start of `bytes`.
#[must_use]
pub fn lex_code(bytes: &[u8]) -> Lexed {
    let mut lexer = Lexer { bytes, at: 0, line: 1, out: Lexed::default(), short_tags: false, full: true, round: 0, ahead: ahead_of(bytes) };
    lexer.php();
    lexer.out
}

/// The operators that only [`lex_full`] gives, the longest first; it looks here before [`OPS`].
static MORE_OPS: [&str; 41] = [
    "?->", "...", "===", "!==", "<=>", "**=", "<<=", ">>=", "??=", "->", "::", "=>", "==", "!=", "<>", "<=", ">=", "&&", "||", "??", "++", "--", "+=", "-=", "*=", "/=", ".=", "%=", "&=", "|=", "^=", "<<", ">>", "**", "+", "-", "*", "/",
    "%", "&", "|",
];
static ONE_BYTE_OPS: [&str; 8] = ["^", "~", "!", "<", ">", "@", ":", "$"];

struct Lexer<'a> {
    bytes: &'a [u8],
    at: usize,
    line: usize,
    out: Lexed,
    short_tags: bool,
    full: bool,
    /// How many round brackets are open.
    round: usize,
    /// The bytes that may still be read ahead of the place of the lexer (an attribute, the code in a string): so its time grows with the
    /// length of the file, whatever stands in it. A file that uses it up is not read whole ([`Lexed::capped`]).
    ahead: usize,
}

/// Eight times the file, and a megabyte for small ones.
fn ahead_of(bytes: &[u8]) -> usize {
    bytes.len().saturating_mul(8).saturating_add(1024 * 1024)
}

fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte >= 0x80
}

fn is_ident_byte(byte: u8) -> bool {
    is_ident_start(byte) || byte.is_ascii_digit()
}

impl<'a> Lexer<'a> {
    fn peek(&self, ahead: usize) -> Option<u8> {
        self.bytes.get(self.at + ahead).copied()
    }

    fn rest(&self) -> &'a [u8] {
        let bytes: &'a [u8] = self.bytes;
        &bytes[self.at.min(bytes.len())..]
    }

    fn advance(&mut self, count: usize) {
        let end = (self.at + count).min(self.bytes.len());
        self.line += self.bytes[self.at..end].iter().filter(|&&byte| byte == b'\n').count();
        self.at = end;
    }

    /// Counts bytes that were read ahead; false when there are none left.
    fn spend(&mut self, bytes: usize) -> bool {
        self.ahead = self.ahead.saturating_sub(bytes);
        self.out.capped |= self.ahead == 0;
        self.ahead > 0
    }

    fn push(&mut self, tok: Tok, start: usize, line: usize) -> bool {
        if self.out.tokens.len() >= MAX_TOKENS {
            self.out.capped = true;
            return false;
        }
        self.out.tokens.push(Token { tok, start, end: self.at, line });
        true
    }

    fn run(&mut self) {
        while self.at < self.bytes.len() {
            if !self.html() || !self.php() {
                return;
            }
        }
    }

    /// HTML up to the next open tag; false at the end.
    fn html(&mut self) -> bool {
        while self.at < self.bytes.len() {
            if self.peek(0) == Some(b'<') && self.peek(1) == Some(b'?') {
                let start = self.at;
                let line = self.line;
                let rest = self.rest();
                let long = rest.len() >= 5 && rest[2..5].eq_ignore_ascii_case(b"php") && rest.get(5).map_or(true, |byte| byte.is_ascii_whitespace());
                let echo = rest.get(2) == Some(&b'=');
                let xml = rest.len() >= 5 && rest[2..5].eq_ignore_ascii_case(b"xml");
                if long {
                    self.advance(5);
                } else if echo {
                    self.advance(3);
                } else if self.short_tags && !xml {
                    self.advance(2);
                    self.out.short_tags.push(line);
                } else {
                    self.advance(2);
                    continue;
                }
                return self.push(Tok::Open, start, line);
            }
            self.advance(1);
        }
        false
    }

    /// PHP up to `?>`; false at the cap.
    fn php(&mut self) -> bool {
        while let Some(byte) = self.peek(0) {
            let start = self.at;
            let line = self.line;
            match byte {
                b' ' | b'\t' | b'\r' | b'\n' => self.advance(1),
                b'?' if self.peek(1) == Some(b'>') => {
                    self.advance(2);
                    return self.push(Tok::Close, start, line);
                }
                b'#' if self.full && self.peek(1) == Some(b'[') => {
                    let (attribute, read) = is_attribute(self.bytes, self.at, self.round > 0);
                    if !self.spend(read) {
                        return false;
                    }
                    if attribute {
                        // Its brackets and words are code; the sign is a token, so that its `[` is no offset of what stands before.
                        self.advance(1);
                        if !self.push(Tok::Op("#"), start, line) {
                            return false;
                        }
                    } else {
                        self.out.old_comments.push(self.at);
                        self.line_comment();
                    }
                }
                b'#' => self.line_comment(),
                b'/' if self.peek(1) == Some(b'/') => self.line_comment(),
                b'/' if self.peek(1) == Some(b'*') => {
                    self.advance(2);
                    while self.at < self.bytes.len() && !(self.peek(0) == Some(b'*') && self.peek(1) == Some(b'/')) {
                        self.advance(1);
                    }
                    self.advance(2);
                }
                b'\'' => {
                    let value = self.single();
                    if !self.push(Tok::Str(Some(value)), start, line) {
                        return false;
                    }
                }
                b'"' | b'`' => {
                    let value = self.double(byte);
                    let value = if byte == b'`' { None } else { value };
                    if !self.push(Tok::Str(value), start, line) {
                        return false;
                    }
                }
                b'<' if self.rest().starts_with(b"<<<") => {
                    let value = self.heredoc();
                    if !self.push(Tok::Str(value), start, line) {
                        return false;
                    }
                }
                b'$' if self.peek(1).is_some_and(is_ident_start) => {
                    self.advance(1);
                    let name_start = self.at;
                    while self.peek(0).is_some_and(is_ident_byte) {
                        self.advance(1);
                    }
                    let name = String::from_utf8_lossy(&self.bytes[name_start..self.at]).into_owned();
                    if !self.push(Tok::Var(name), start, line) {
                        return false;
                    }
                }
                _ if is_ident_start(byte) => {
                    while self.peek(0).is_some_and(is_ident_byte) {
                        self.advance(1);
                    }
                    let name = String::from_utf8_lossy(&self.bytes[start..self.at]).into_owned();
                    // What comes after this word is data of the script and no PHP.
                    let ends = self.full && name.eq_ignore_ascii_case("__halt_compiler");
                    if !self.push(Tok::Ident(name), start, line) || ends {
                        return false;
                    }
                }
                b'0'..=b'9' => {
                    while self.peek(0).is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'_') {
                        self.advance(1);
                    }
                    if !self.push(Tok::Num, start, line) {
                        return false;
                    }
                }
                _ => {
                    let rest = self.rest();
                    let more = MORE_OPS.iter().filter(|_| self.full);
                    let last = ONE_BYTE_OPS.iter().filter(|_| self.full);
                    let op = more.chain(OPS.iter()).chain(last).find(|op| rest.starts_with(op.as_bytes())).copied();
                    match op {
                        Some(op) => {
                            self.advance(op.len());
                            let op = if op == "?->" { "->" } else { op };
                            match op {
                                "(" => self.round += 1,
                                ")" => self.round = self.round.saturating_sub(1),
                                _ => {}
                            }
                            if !self.push(Tok::Op(op), start, line) {
                                return false;
                            }
                        }
                        None => self.advance(1),
                    }
                }
            }
        }
        true
    }

    /// `//` or `#` to the end of the line or to `?>` (which it leaves).
    fn line_comment(&mut self) {
        while let Some(byte) = self.peek(0) {
            if byte == b'\n' || (byte == b'?' && self.peek(1) == Some(b'>')) {
                return;
            }
            self.advance(1);
        }
    }

    fn single(&mut self) -> String {
        self.advance(1);
        let mut value = Vec::new();
        while let Some(byte) = self.peek(0) {
            match byte {
                b'\'' => {
                    self.advance(1);
                    break;
                }
                b'\\' if matches!(self.peek(1), Some(b'\'' | b'\\')) => {
                    value.push(self.peek(1).unwrap_or(b'\\'));
                    self.advance(2);
                }
                _ => {
                    value.push(byte);
                    self.advance(1);
                }
            }
        }
        String::from_utf8_lossy(&value).into_owned()
    }

    /// A double-quoted or backtick string; `None` when it interpolates a variable.
    fn double(&mut self, quote: u8) -> Option<String> {
        self.advance(1);
        let mut value = Vec::new();
        let mut interpolated = false;
        while let Some(byte) = self.peek(0) {
            if byte == quote {
                self.advance(1);
                break;
            }
            if byte == b'\\' {
                let next = self.peek(1).unwrap_or(b'\\');
                let (unescaped, used) = unescape(next, &self.bytes[(self.at + 1).min(self.bytes.len())..]);
                value.extend_from_slice(&unescaped);
                self.advance(1 + used);
                continue;
            }
            if byte == b'{' && self.peek(1) == Some(b'$') {
                let end = if self.ahead > 0 { curly_end(self.bytes, self.at) } else { None };
                self.spend(end.map_or(MAX_INNER_BYTES, |end| end - self.at).min(self.bytes.len() - self.at));
                if let Some(end) = end {
                    interpolated = true;
                    if self.full {
                        self.out.inner.push((self.at + 1, end));
                    }
                    self.advance(end + 1 - self.at);
                    continue;
                }
            }
            if self.full && byte == b'$' && self.peek(1) == Some(b'{') {
                self.name_in_braces(self.at, self.bytes.len());
            }
            if byte == b'$' && self.peek(1).is_some_and(|next| is_ident_start(next) || next == b'{') || (byte == b'{' && self.peek(1) == Some(b'$')) {
                interpolated = true;
            }
            value.push(byte);
            self.advance(1);
        }
        (!interpolated).then(|| String::from_utf8_lossy(&value).into_owned())
    }

    /// `${name[...]}` at `at`, before `last`: keeps the part between the braces when it is short and on one line.
    fn name_in_braces(&mut self, at: usize, last: usize) {
        let inside = &self.bytes[at + 2..last.min(at + 2 + 256).max(at + 2)];
        let Some(end) = inside.iter().position(|&byte| byte == b'}' || byte == b'\n').filter(|&end| inside[end] == b'}') else { return };
        if inside.first().is_some_and(|&byte| is_ident_start(byte)) && inside[..end].contains(&b'[') {
            self.out.names.push((at + 2, at + 2 + end));
        }
    }

    /// `<<<ID`, `<<<"ID"` or `<<<'ID'` (nowdoc), up to the line that starts (after spaces) with `ID`.
    fn heredoc(&mut self) -> Option<String> {
        let bytes: &'a [u8] = self.bytes;
        self.advance(3);
        while matches!(self.peek(0), Some(b' ' | b'\t')) {
            self.advance(1);
        }
        let quote = matches!(self.peek(0), Some(b'\'' | b'"')).then(|| self.peek(0).unwrap_or(b'"'));
        if quote.is_some() {
            self.advance(1);
        }
        let name_start = self.at;
        while self.peek(0).is_some_and(is_ident_byte) {
            self.advance(1);
        }
        let name = &bytes[name_start..self.at];
        if quote.is_some() {
            self.advance(1);
        }
        while self.peek(0).is_some_and(|byte| byte != b'\n') {
            self.advance(1);
        }
        self.advance(1);
        let nowdoc = quote == Some(b'\'');
        let body_start = self.at;
        let mut lines: Vec<&[u8]> = Vec::new();
        loop {
            if self.at >= bytes.len() || name.is_empty() {
                break;
            }
            let end = self.rest().iter().position(|&byte| byte == b'\n').map_or(bytes.len(), |at| self.at + at);
            let line = &bytes[self.at..end];
            let trimmed = &line[line.iter().take_while(|byte| matches!(byte, b' ' | b'\t')).count()..];
            if trimmed.starts_with(name) && trimmed.get(name.len()).map_or(true, |&byte| !is_ident_byte(byte)) {
                let indent = line.len() - trimmed.len();
                self.advance(indent + name.len());
                break;
            }
            lines.push(line);
            self.advance(end - self.at + 1);
        }
        if self.full && !nowdoc {
            let mut at = body_start;
            while at + 1 < self.at {
                match (bytes[at], bytes[at + 1]) {
                    (b'\\', _) => at += 2,
                    (b'$', b'{') => {
                        self.name_in_braces(at, self.at);
                        at += 2;
                    }
                    (b'{', b'$') if self.ahead == 0 => at += 1,
                    (b'{', b'$') => match curly_end(&bytes[..self.at], at).inspect(|end| self.ahead = self.ahead.saturating_sub(end - at)) {
                        Some(end) => {
                            self.out.inner.push((at + 1, end));
                            at = end + 1;
                        }
                        None => at += 1,
                    },
                    _ => at += 1,
                }
            }
        }
        let body = lines.join(&b'\n');
        if !nowdoc && body.windows(2).any(|pair| (pair[0] == b'$' && (is_ident_start(pair[1]) || pair[1] == b'{')) || pair == b"{$") {
            return None;
        }
        Some(String::from_utf8_lossy(&body).into_owned())
    }
}

/// Whether `#[` at `at` starts an attribute of PHP 8, and how many bytes were read to know it: names with their arguments, `]`, and a
/// declaration (or one more attribute) after it. Else it is a comment of old code, `#[2005-01-01] changed`, `#[old helpers]`. `in_list`:
/// round brackets are open, so it may be before a parameter.
fn is_attribute(bytes: &[u8], at: usize, in_list: bool) -> (bool, usize) {
    let last = bytes.len().min(at + MAX_INNER_BYTES);
    let bytes = &bytes[..last];
    // Over spaces and comments; `None` for a comment without its end.
    let after = |mut cursor: usize| -> Option<usize> {
        loop {
            while bytes.get(cursor).is_some_and(u8::is_ascii_whitespace) {
                cursor += 1;
            }
            let rest = &bytes[cursor.min(last)..];
            if rest.starts_with(b"/*") {
                cursor += rest.windows(2).position(|pair| pair == b"*/")? + 2;
            } else if rest.starts_with(b"//") || (rest.starts_with(b"#") && !rest.starts_with(b"#[")) {
                cursor += rest.iter().position(|&byte| byte == b'\n')?;
            } else {
                return Some(cursor);
            }
        }
    };
    let mut cursor = at + 2;
    let mut read = || -> Option<bool> {
        cursor = after(cursor)?;
        let first = *bytes.get(cursor)?;
        loop {
            // A name, `\A\B`.
            let start = cursor;
            while bytes.get(cursor).is_some_and(|&byte| is_ident_byte(byte) || byte == b'\\') {
                cursor += 1;
            }
            if cursor == start || bytes[start].is_ascii_digit() {
                return Some(false);
            }
            cursor = after(cursor)?;
            if bytes.get(cursor) == Some(&b'(') {
                let mut depth = 0usize;
                loop {
                    match *bytes.get(cursor)? {
                        quote @ (b'\'' | b'"') => {
                            cursor += 1;
                            while *bytes.get(cursor)? != quote {
                                cursor += if bytes[cursor] == b'\\' { 2 } else { 1 };
                            }
                        }
                        b'(' | b'[' => depth += 1,
                        b')' | b']' => {
                            depth = depth.saturating_sub(1);
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    cursor += 1;
                }
                cursor = after(cursor + 1)?;
            }
            if bytes.get(cursor) == Some(&b',') {
                cursor = after(cursor + 1)?;
            }
            if *bytes.get(cursor)? == b']' {
                break;
            }
        }
        cursor = after(cursor + 1)?;
        let rest = &bytes[cursor.min(last)..];
        let word: Vec<u8> = rest.iter().take(16).take_while(|&&byte| is_ident_byte(byte)).map(u8::to_ascii_lowercase).collect();
        static DECLARES: [&[u8]; 15] = [b"class", b"function", b"fn", b"abstract", b"final", b"public", b"protected", b"private", b"static", b"readonly", b"enum", b"interface", b"trait", b"const", b"case"];
        // Before a parameter comes its type or its variable; the name of a class starts with a capital letter there, a word of a comment seldom.
        let before_parameter = in_list && (first == b'\\' || first.is_ascii_uppercase()) && (rest.starts_with(b"$") || rest.starts_with(b"?") || rest.starts_with(b"&") || rest.starts_with(b"\\") || rest.starts_with(b"...") || !word.is_empty());
        Some(DECLARES.contains(&word.as_slice()) || rest.starts_with(b"#[") || before_parameter)
    };
    let found = read();
    // A look for an end that is not there read up to the cap.
    (found == Some(true), if found.is_some() { cursor - at } else { last - at })
}

/// The longest code inside a string that is read.
const MAX_INNER_BYTES: usize = 64 * 1024;

/// The place of the `}` of the `{$...}` that starts at `at`: quotes and braces inside it belong to it.
fn curly_end(bytes: &[u8], at: usize) -> Option<usize> {
    if !bytes.get(at + 2).is_some_and(|&byte| is_ident_start(byte) || byte == b'{' || byte == b'$') {
        return None;
    }
    let last = bytes.len().min(at + MAX_INNER_BYTES);
    let mut depth = 0usize;
    let mut cursor = at;
    while cursor < last {
        match bytes[cursor] {
            quote @ (b'\'' | b'"') => {
                cursor += 1;
                while cursor < last && bytes[cursor] != quote {
                    cursor += if bytes[cursor] == b'\\' { 2 } else { 1 };
                }
            }
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(cursor);
                }
            }
            _ => {}
        }
        cursor += 1;
    }
    None
}

/// The bytes of the escape `\next...` of a double-quoted string, and how many bytes after the backslash it used.
fn unescape(next: u8, after: &[u8]) -> (Vec<u8>, usize) {
    match next {
        b'n' => (vec![b'\n'], 1),
        b't' => (vec![b'\t'], 1),
        b'r' => (vec![b'\r'], 1),
        b'v' => (vec![0x0b], 1),
        b'e' => (vec![0x1b], 1),
        b'f' => (vec![0x0c], 1),
        b'\\' | b'$' | b'"' | b'`' => (vec![next], 1),
        b'0'..=b'7' => {
            let digits = after.iter().take(3).take_while(|byte| (b'0'..=b'7').contains(*byte)).count();
            let value = after[..digits].iter().fold(0u32, |sum, byte| sum * 8 + u32::from(byte - b'0'));
            (vec![(value & 0xff) as u8], digits)
        }
        b'x' if after.get(1).is_some_and(u8::is_ascii_hexdigit) => {
            let digits = after[1..].iter().take(2).take_while(|byte| byte.is_ascii_hexdigit()).count();
            let text = std::str::from_utf8(&after[1..=digits]).unwrap_or("0");
            (vec![u8::from_str_radix(text, 16).unwrap_or(0)], 1 + digits)
        }
        other => (vec![b'\\', other], 1),
    }
}

/// How the SQL of a call site is given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Class {
    /// The string token at this index of the tokens.
    Literal { token: usize },
    /// The variable, and the index of the string it was given.
    VarLiteral { var: String, token: usize },
    PassThrough { var: String },
    Builder,
    Dynamic { reason: &'static str, offer: Option<Offer> },
}

/// A rewrite offered for a dynamic site: the text with `?` for the values, the expressions that give them, and the names that are
/// not values (`FROM ".$table."`), which need a list of the values they may take.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub text: String,
    pub params: Vec<String>,
    pub names: Vec<String>,
}

/// One place where SQL is sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Site {
    pub line: usize,
    /// `->query`, `mysqli_query`, `DB::select`.
    pub call: String,
    pub class: Class,
    /// The SQL, when it is known.
    pub sql: Option<String>,
}

/// The methods that take SQL as their first argument.
static SQL_METHODS: [&str; 11] = ["query", "prepare", "exec", "multi_query", "real_query", "select", "statement", "unprepared", "selectOne", "affectingStatement", "cursor"];
/// The methods of a query builder that take a table name.
static BUILDER_METHODS: [&str; 4] = ["insert", "update", "delete", "get"];
/// The functions that take SQL, and the index of the SQL argument.
static SQL_FUNCTIONS: [(&str, usize); 8] =
    [("mysqli_query", 1), ("mysqli_prepare", 1), ("mysqli_real_query", 1), ("mysqli_multi_query", 1), ("mysql_query", 0), ("mysql_unbuffered_query", 0), ("pg_query", 1), ("pg_prepare", 2)];
/// The words a statement starts with.
static SQL_WORDS: [&str; 22] = [
    "SELECT", "INSERT", "UPDATE", "DELETE", "REPLACE", "WITH", "SHOW", "SET", "CALL", "CREATE", "ALTER", "DROP", "TRUNCATE", "DESCRIBE", "EXPLAIN", "LOCK", "UNLOCK",
    "START", "BEGIN", "COMMIT", "ROLLBACK", "GRANT",
];

/// Whether a text starts like a statement.
#[must_use]
pub fn looks_like_sql(text: &str) -> bool {
    let first = text.trim_start_matches(|c: char| c.is_whitespace() || c == '(').split(|c: char| !c.is_ascii_alphabetic()).next().unwrap_or("");
    SQL_WORDS.iter().any(|word| first.eq_ignore_ascii_case(word))
}

fn op(tokens: &[Token], at: usize, text: &str) -> bool {
    matches!(tokens.get(at), Some(Token { tok: Tok::Op(found), .. }) if *found == text)
}

fn ident(tokens: &[Token], at: usize) -> Option<&str> {
    match tokens.get(at) {
        Some(Token { tok: Tok::Ident(name), .. }) => Some(name),
        _ => None,
    }
}

/// The tokens of the argument number `index` of the call whose `(` is at `open`: from..to (exclusive).
#[must_use]
pub fn argument(tokens: &[Token], open: usize, index: usize) -> Option<(usize, usize)> {
    let mut depth = 0usize;
    let mut count = 0;
    let mut start = open + 1;
    for at in open + 1..tokens.len() {
        match &tokens[at].tok {
            Tok::Op("(" | "[" | "{") => depth += 1,
            Tok::Op(")" | "]" | "}") if depth > 0 => depth -= 1,
            Tok::Op(")") => return (count == index && at > start).then_some((start, at)),
            Tok::Op(",") if depth == 0 => {
                if count == index {
                    return (at > start).then_some((start, at));
                }
                count += 1;
                start = at + 1;
            }
            Tok::Op(";") | Tok::Close => return None,
            _ => {}
        }
    }
    None
}

/// A function body: its parameters, and the token range of its body.
#[derive(Clone, Debug)]
struct Scope {
    params: Vec<String>,
    start: usize,
    end: usize,
}

/// The function bodies of a file.
fn scopes(tokens: &[Token]) -> Vec<Scope> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        if ident(tokens, at).is_some_and(|name| name.eq_ignore_ascii_case("function")) {
            let Some(open) = (at + 1..tokens.len().min(at + 4)).find(|&index| op(tokens, index, "(")) else {
                at += 1;
                continue;
            };
            let mut params = Vec::new();
            let mut depth = 0usize;
            let mut close = open;
            for index in open..tokens.len() {
                match &tokens[index].tok {
                    Tok::Op("(") => depth += 1,
                    Tok::Op(")") => {
                        depth -= 1;
                        if depth == 0 {
                            close = index;
                            break;
                        }
                    }
                    Tok::Var(name) if depth == 1 => params.push(name.clone()),
                    _ => {}
                }
            }
            let Some(body) = (close + 1..tokens.len()).find(|&index| op(tokens, index, "{") || op(tokens, index, ";")) else { break };
            if op(tokens, body, "{") {
                let mut depth = 0usize;
                let mut end = tokens.len();
                for (index, token) in tokens.iter().enumerate().skip(body) {
                    match token.tok {
                        Tok::Op("{") => depth += 1,
                        Tok::Op("}") => {
                            depth = depth.saturating_sub(1);
                            if depth == 0 {
                                end = index;
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                out.push(Scope { params, start: body, end });
            }
            at = body + 1;
            continue;
        }
        at += 1;
    }
    out
}

/// The innermost function body that holds the token `at` (its start and its parameters); the whole file when none does.
fn scope_of(scopes: &[Scope], at: usize) -> (usize, &[String]) {
    scopes.iter().filter(|scope| scope.start < at && at < scope.end).max_by_key(|scope| scope.start).map_or((0, &[][..]), |scope| (scope.start, &scope.params[..]))
}

/// The SQL call sites of a lexed file.
#[must_use]
pub fn sites(source: &[u8], lexed: &Lexed) -> Vec<Site> {
    let tokens = &lexed.tokens;
    let scopes = scopes(tokens);
    let mut out = Vec::new();
    for at in 0..tokens.len() {
        let Some(name) = ident(tokens, at) else { continue };
        if !op(tokens, at + 1, "(") {
            continue;
        }
        let before = at.checked_sub(1).map(|index| &tokens[index].tok);
        let (call, index, builder) = match before {
            Some(Tok::Op("->")) if SQL_METHODS.contains(&name) => (format!("->{name}"), 0, false),
            Some(Tok::Op("->")) if BUILDER_METHODS.contains(&name) && argument(tokens, at + 1, 1).is_some() => (format!("->{name}"), 0, true),
            Some(Tok::Op("::")) if SQL_METHODS.contains(&name) && at >= 2 && ident(tokens, at - 2) == Some("DB") => (format!("DB::{name}"), 0, false),
            Some(Tok::Op("->" | "::")) => continue,
            Some(Tok::Ident(word)) if word.eq_ignore_ascii_case("function") => continue,
            _ => match SQL_FUNCTIONS.iter().find(|(function, _)| name.eq_ignore_ascii_case(function)) {
                Some((function, index)) => ((*function).to_string(), *index, false),
                None => continue,
            },
        };
        let Some((from, to)) = argument(tokens, at + 1, index) else { continue };
        let line = tokens[at].line;
        let (start, params) = scope_of(&scopes, at);
        let (class, sql) = classify(source, tokens, (from, to), (start, at), params, builder);
        let Some(class) = class else { continue };
        out.push(Site { line, call, class, sql });
    }
    out
}

/// The class of the argument `from..to` of a call at `call`, whose function body starts at `scope`.
fn classify(source: &[u8], tokens: &[Token], (from, to): (usize, usize), (scope, call): (usize, usize), params: &[String], builder: bool) -> (Option<Class>, Option<String>) {
    let arg = &tokens[from..to];
    if let [Token { tok: Tok::Str(value), .. }] = arg {
        return match value {
            Some(text) if looks_like_sql(text) && !builder => (Some(Class::Literal { token: from }), Some(text.clone())),
            Some(_) if builder => (Some(Class::Builder), None),
            Some(_) => (None, None),
            None => (Some(Class::Dynamic { reason: "a string with a variable in it", offer: offer_interpolated(source, &arg[0]) }), None),
        };
    }
    // An array is never SQL: `->select(['a', 'b'])` of a query builder.
    if builder || op(arg, 0, "[") || ident(arg, 0).is_some_and(|word| word.eq_ignore_ascii_case("array")) {
        return (None, None);
    }
    if let [Token { tok: Tok::Var(var), .. }] = arg {
        // The last assignment of the variable before the call, in the same function.
        let assigned = (scope..call).rev().find(|&index| matches!(&tokens[index].tok, Tok::Var(name) if name == var) && (op(tokens, index + 1, "=") || op(tokens, index + 1, ".=")));
        let Some(assigned) = assigned else {
            if params.contains(var) {
                return (Some(Class::PassThrough { var: var.clone() }), None);
            }
            return (Some(Class::Dynamic { reason: "a variable that is not given in this function", offer: None }), None);
        };
        if op(tokens, assigned + 1, ".=") {
            return (Some(Class::Dynamic { reason: "a text that is appended to (.=)", offer: None }), None);
        }
        let end = (assigned + 2..call).find(|&index| op(tokens, index, ";")).unwrap_or(call);
        let expression = &tokens[assigned + 2..end];
        if let [Token { tok: Tok::Str(Some(text)), .. }] = expression {
            if looks_like_sql(text) {
                return (Some(Class::VarLiteral { var: var.clone(), token: assigned + 2 }), Some(text.clone()));
            }
            return (None, None);
        }
        if params.contains(var) {
            return (Some(Class::PassThrough { var: var.clone() }), None);
        }
        return (dynamic(source, expression), None);
    }
    (dynamic(source, arg), None)
}

fn dynamic(source: &[u8], tokens: &[Token]) -> Option<Class> {
    if tokens.iter().any(|token| token.tok == Tok::Op(".")) {
        let offer = offer_concatenated(source, tokens);
        if offer.as_ref().is_some_and(|offer| !looks_like_sql(&offer.text)) {
            return None;
        }
        return Some(Class::Dynamic { reason: "a text that is put together with .", offer });
    }
    if let [Token { tok: Tok::Str(None), .. }] = tokens {
        return Some(Class::Dynamic { reason: "a string with a variable in it", offer: offer_interpolated(source, &tokens[0]) });
    }
    Some(Class::Dynamic { reason: "an expression", offer: None })
}

fn text_of(source: &[u8], tokens: &[Token]) -> String {
    match (tokens.first(), tokens.last()) {
        (Some(first), Some(last)) => String::from_utf8_lossy(&source[first.start..last.end]).into_owned(),
        _ => String::new(),
    }
}

/// Whether a part that is not a string stands for a name (`FROM ".$table."`, `".$t.".id`) and not for a value.
fn is_name_position(before: &str, after: &str) -> bool {
    let word = before.trim_end().rsplit(|c: char| !c.is_ascii_alphabetic()).next().unwrap_or("").to_ascii_uppercase();
    after.starts_with('.') || ["FROM", "JOIN", "INTO", "UPDATE", "TABLE", "BY"].contains(&word.as_str()) || before.ends_with('.') || before.ends_with('`')
}

/// `'SELECT ... WHERE a = ' . $a . ' AND b = "' . $b . '"'` becomes `SELECT ... WHERE a = ? AND b = ?` with params `$a`, `$b`.
fn offer_concatenated(source: &[u8], tokens: &[Token]) -> Option<Offer> {
    let mut parts: Vec<Result<String, String>> = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    for (index, token) in tokens.iter().enumerate() {
        match token.tok {
            Tok::Op("(" | "[") => depth += 1,
            Tok::Op(")" | "]") => depth = depth.saturating_sub(1),
            Tok::Op(".") if depth == 0 => {
                parts.push(part(source, &tokens[start..index])?);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(part(source, &tokens[start..])?);
    let mut offer = Offer { text: String::new(), params: Vec::new(), names: Vec::new() };
    for at in 0..parts.len() {
        let expression = match &parts[at] {
            Ok(text) => {
                offer.text.push_str(text);
                continue;
            }
            Err(expression) => expression.clone(),
        };
        let after = match parts.get(at + 1) {
            Some(Ok(text)) => text.clone(),
            _ => String::new(),
        };
        if is_name_position(&offer.text, &after) {
            offer.text.push_str(&format!("{{{expression}}}"));
            offer.names.push(expression);
            continue;
        }
        // A value in quotes: the quotes go, the value is one `?`.
        let quote = offer.text.chars().last().filter(|c| *c == '\'' || *c == '"');
        if let Some(quote) = quote {
            if after.starts_with(quote) {
                offer.text.pop();
                if let Some(Ok(next)) = parts.get_mut(at + 1) {
                    next.remove(0);
                }
            }
        }
        offer.text.push('?');
        offer.params.push(expression);
    }
    Some(offer)
}

/// One part of a concatenation: `Ok(text)` for a string without variables, `Err(expression)` for anything else.
fn part(source: &[u8], tokens: &[Token]) -> Option<Result<String, String>> {
    match tokens {
        [] => None,
        [Token { tok: Tok::Str(Some(text)), .. }] => Some(Ok(text.clone())),
        _ => Some(Err(text_of(source, tokens))),
    }
}

/// `"SELECT * FROM t WHERE id = $id"` becomes `SELECT * FROM t WHERE id = ?` with the param `$id`.
fn offer_interpolated(source: &[u8], token: &Token) -> Option<Offer> {
    let raw = std::str::from_utf8(source.get(token.start + 1..token.end.checked_sub(1)?)?).ok()?;
    let mut offer = Offer { text: String::new(), params: Vec::new(), names: Vec::new() };
    let bytes = raw.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        let braced = bytes[at] == b'{' && bytes.get(at + 1) == Some(&b'$');
        if bytes[at] == b'$' && bytes.get(at + 1).is_some_and(|&byte| is_ident_start(byte)) || braced {
            let end = if braced {
                raw[at..].find('}').map_or(bytes.len(), |close| at + close + 1)
            } else {
                let mut end = at + 1;
                while end < bytes.len() && (is_ident_byte(bytes[end]) || (bytes[end] == b'-' && bytes.get(end + 1) == Some(&b'>'))) {
                    end += if bytes[end] == b'-' { 2 } else { 1 };
                }
                end
            };
            let expression = raw[at..end].trim_start_matches('{').trim_end_matches('}').to_string();
            let after = &raw[end..];
            if is_name_position(&offer.text, after) {
                offer.text.push_str(&format!("{{{expression}}}"));
                offer.names.push(expression);
            } else {
                if offer.text.ends_with('\'') && after.starts_with('\'') {
                    offer.text.pop();
                    at = end + 1;
                } else {
                    at = end;
                }
                offer.text.push('?');
                offer.params.push(expression);
                continue;
            }
            at = end;
            continue;
        }
        let next = raw[at..].chars().next().map_or(1, char::len_utf8);
        offer.text.push_str(&raw[at..at + next]);
        at += next;
    }
    Some(offer)
}

/// One `include`/`require` with a target that can be read: the target as written, whether it is relative to the file's folder
/// (`__DIR__ . '/x'`) or to the root (`$_SERVER['DOCUMENT_ROOT'] . '/x'`), and its line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Include {
    pub target: String,
    pub base: Base,
    pub line: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Base {
    /// A plain relative path: the include path (`.`, the folder of the script that runs) and then the folder of the file.
    Search,
    File,
    Root,
}

/// The includes of a file whose target is written out.
#[must_use]
pub fn includes(source: &[u8], lexed: &Lexed) -> Vec<Include> {
    let tokens = &lexed.tokens;
    let mut out = Vec::new();
    for (at, token) in tokens.iter().enumerate() {
        let Tok::Ident(word) = &token.tok else { continue };
        if !["include", "include_once", "require", "require_once"].iter().any(|known| word.eq_ignore_ascii_case(known)) {
            continue;
        }
        let (from, end) = if op(tokens, at + 1, "(") {
            let Some(span) = argument(tokens, at + 1, 0) else { continue };
            span
        } else {
            (at + 1, (at + 1..tokens.len()).find(|&index| op(tokens, index, ";") || tokens[index].tok == Tok::Close).unwrap_or(tokens.len()))
        };
        let expression = &tokens[from..end];
        let found = match expression {
            [Token { tok: Tok::Str(Some(target)), .. }] => Some((target.clone(), Base::Search)),
            [head @ .., Token { tok: Tok::Op("."), .. }, Token { tok: Tok::Str(Some(target)), .. }] if !head.is_empty() => {
                let head = text_of(source, head).replace(' ', "");
                if head == "__DIR__" || head.eq_ignore_ascii_case("dirname(__FILE__)") {
                    Some((target.clone(), Base::File))
                } else if head == "$_SERVER['DOCUMENT_ROOT']" || head == "$_SERVER[\"DOCUMENT_ROOT\"]" {
                    Some((target.clone(), Base::Root))
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some((target, base)) = found {
            out.push(Include { target, base, line: token.line });
        }
    }
    out
}

/// The names a file calls as functions (`name(` that is no method and no definition), and the classes it makes (`new Name`).
#[must_use]
pub fn called(lexed: &Lexed) -> (Vec<(String, usize)>, Vec<(String, usize)>) {
    let tokens = &lexed.tokens;
    let mut functions = Vec::new();
    let mut classes = Vec::new();
    for (at, token) in tokens.iter().enumerate() {
        let Tok::Ident(name) = &token.tok else { continue };
        let before = at.checked_sub(1).map(|index| &tokens[index].tok);
        if name.eq_ignore_ascii_case("new") {
            let mut next = at + 1;
            while op(tokens, next, "\\") || ident(tokens, next).is_some() && op(tokens, next + 1, "\\") {
                next += 1;
            }
            if let Some(class) = ident(tokens, next) {
                classes.push((class.to_string(), token.line));
            }
            continue;
        }
        let after_new = (1..=2).any(|back| at >= back && ident(tokens, at - back).is_some_and(|word| word.eq_ignore_ascii_case("new")));
        if op(tokens, at + 1, "(") && !after_new && !matches!(before, Some(Tok::Op("->" | "::")) | Some(Tok::Ident(_))) {
            functions.push((name.to_ascii_lowercase(), token.line));
        }
    }
    (functions, classes)
}

#[cfg(test)]
#[path = "phpscan_test.rs"]
mod tests;
