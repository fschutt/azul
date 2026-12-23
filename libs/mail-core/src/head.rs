//! The header of a message, read in one way only.
//!
//! A mail server checks the sender (SPF, DKIM, DMARC) and AzMail shows one. The two are the same person only when both
//! programs find the same `From`. A forger writes a header that programs read differently: `Fr om:` behind `From:`, two
//! `From` fields, a line without a colon after which some programs stop, a carriage return that some take for a line
//! end. So the header is read strictly here (RFC 5322, section 3.6.8), and beside that every place is noted that a more
//! careless reader could take for one of the fields a person is shown ([`SHOWN`]). When the two do not agree, the field
//! is unclear: an unclear sender is not shown as the sender, and the message carries a warning
//! ([`crate::message::Doubt`]).
//!
//! `mail-parser` still reads what stands IN a field (encoded words, dates, addresses), one field at a time, so that
//! nothing in one field reaches into the next.

use std::borrow::Cow;

use azul_pim::mail_address::is_email_any_host;

/// The fields a person is shown, or an answer goes by.
const SHOWN: [&str; 8] = ["from", "sender", "reply-to", "to", "cc", "subject", "date", "message-id"];

/// The fields out of [`SHOWN`] that a person sees. The others name nobody: when they are unclear they are not used, and
/// nothing is said about it.
const SEEN: [&str; 4] = ["to", "cc", "subject", "date"];

/// The fields that mail servers write on top of a message as it arrives.
const BY_SERVERS: [&str; 8] =
    ["received", "return-path", "delivered-to", "authentication-results", "received-spf", "arc-", "x-spam-", "x-azlin-"];

/// The most fields that are kept. Mail servers stop far below; what stands behind is not read.
const MAX_FIELDS: usize = 5_000;

/// The most senders that are named in a warning.
const MAX_NAMED: usize = 5;

/// One field of the header.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Field<'a> {
    /// In lower case.
    name: String,
    /// What stands behind the colon, its folded lines and the last line end included.
    value: &'a [u8],
    /// The field as it stands, its name included: what a signature is over.
    raw: &'a [u8],
}

/// The header of a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head<'a> {
    fields: Vec<Field<'a>>,
    /// Where the body starts.
    body: usize,
    /// The empty line behind the header is there.
    ended: bool,
    /// Nothing was left out and nothing has to be written differently.
    plain: bool,
    /// A line that is no field was left out.
    left_out: bool,
    /// The names out of [`SHOWN`] that programs read differently.
    unclear: Vec<&'static str>,
    /// What stands behind everything that some program could read as a `From`.
    senders: Vec<&'a [u8]>,
}

/// Who the message is from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sender {
    /// There is no `From`.
    Missing,
    /// The one address every program finds.
    One(String),
    /// Every program finds the same text, and no address in it (`MAILER-DAEMON`).
    Name,
    /// One address, and nothing is wrong but the quotes that a name with a comma needs: `Shop, Inc. <news@shop.example>`.
    /// Some servers cannot read that and let the mail pass unchecked.
    Unquoted(String),
    /// Programs find different ones; these are named.
    Unclear(Vec<String>),
}

/// What a folded line belongs to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Open {
    /// To nothing: some programs read it as a line of its own.
    Nothing,
    /// To the last field.
    Field,
    /// To a field that is left out.
    LeftOut,
}

impl<'a> Head<'a> {
    /// Reads the header of a message's bytes.
    #[must_use]
    pub fn read(bytes: &'a [u8]) -> Head<'a> {
        let mut head = Head { fields: Vec::new(), body: bytes.len(), ended: false, plain: true, left_out: false, unclear: Vec::new(), senders: Vec::new() };
        let mut open = Open::Nothing;
        // Where the last field and its value start.
        let (mut field_at, mut value_at) = (0, 0);
        // Behind a line at which some programs end the header.
        let mut broken = false;
        // Where a line without a colon starts, while folded lines may belong to it.
        let mut junk_at = 0;
        // A line before ended with CR LF, or with a bare line feed.
        let (mut returns, mut feeds) = (false, false);
        let mut at = 0;
        while at < bytes.len() {
            let start = at;
            at = bytes[start..].iter().position(|b| *b == b'\n').map_or(bytes.len(), |end| start + end + 1);
            let line = &bytes[start..at];
            let line = line.strip_suffix(b"\n").unwrap_or(line);
            let bare = !line.ends_with(b"\r");
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            if line.is_empty() {
                (head.body, head.ended) = (at, true);
                if (bare && returns) || (!bare && feeds) {
                    head.look_behind(&bytes[at..]);
                }
                break;
            }
            returns |= !bare;
            feeds |= bare;
            if line.iter().any(|b| is_control(*b)) {
                head.plain = false;
                // Some programs end a line at such a byte.
                for piece in line.split(|b| is_control(*b)).skip(1) {
                    head.note(piece, false);
                }
            }
            if line.iter().all(u8::is_ascii_whitespace) {
                head.plain = false;
                // Inside a field it is the old way to fold one (RFC 5322, section 4.2), which programs still use for long
                // subjects. Anywhere else some programs end the header here.
                broken |= open != Open::Field;
                continue;
            }
            if matches!(line.first(), Some(b' ' | b'\t')) {
                match open {
                    Open::Field => {
                        let mut by_server = false;
                        if let Some(field) = head.fields.last_mut() {
                            field.value = &bytes[value_at..at];
                            field.raw = &bytes[field_at..at];
                            by_server = BY_SERVERS.iter().any(|name| if name.ends_with('-') { field.name.starts_with(name) } else { field.name == *name });
                        }
                        // The first line of a message as it was sent may be folded. The server's own line on top then
                        // takes it for a part of itself. An address behind the name tells it from a list of names.
                        if by_server && line.contains(&b'@') {
                            head.note(line, false);
                        }
                    }
                    // A line that is a colon alone is overlooked by some programs, and what is folded under it is not.
                    Open::LeftOut if line.contains(&b'@') => head.note(line, false),
                    Open::LeftOut => {}
                    Open::Nothing => {
                        (head.plain, head.left_out) = (false, true);
                        head.note(line, false);
                        // `From` on one line and `: ...` on the next.
                        head.note(&bytes[junk_at..at], false);
                    }
                }
                continue;
            }
            // The line with which an mbox file starts a message: `From ada@example.org Wed Sep ...`, no `From : ...`.
            let mark = line.strip_prefix(b">").unwrap_or(line).strip_prefix(b"From ");
            if start == 0 && mark.is_some_and(|rest| !rest.trim_ascii_start().starts_with(b":")) {
                head.plain = false;
                continue;
            }
            let Some(colon) = line.iter().position(|b| *b == b':') else {
                (head.plain, head.left_out) = (false, true);
                broken = true;
                (open, junk_at) = (Open::Nothing, start);
                continue;
            };
            let written = &line[..colon];
            let trimmed = written.trim_ascii_end();
            let well_named = !trimmed.is_empty() && trimmed.iter().all(|b| (0x21..=0x7e).contains(b));
            let exact = well_named && trimmed.len() == written.len();
            let full = head.fields.len() >= MAX_FIELDS;
            broken |= full;
            head.note(line, exact && !broken);
            let name = String::from_utf8_lossy(trimmed).to_ascii_lowercase();
            // A blank before the colon is the old way to write a field. It counts for what a person is shown (with a
            // warning) and for how the text is written; a server looks for the others without it.
            let old_way = well_named && !exact && (SHOWN.contains(&name.as_str()) || name.starts_with("content-") || name == "mime-version");
            if full {
                head.plain = false;
                open = Open::LeftOut;
            } else if exact || old_way {
                head.plain &= exact;
                (field_at, value_at) = (start, start + colon + 1);
                head.fields.push(Field { name, value: &bytes[value_at..at], raw: &bytes[field_at..at] });
                open = Open::Field;
            } else {
                (head.plain, head.left_out) = (false, true);
                open = Open::LeftOut;
            }
        }
        head.compare();
        head
    }

    /// Notes what a careless reader finds in `line`: one of [`SHOWN`], when only the visible characters of the name
    /// count. `certain`: every program reads it so.
    fn note(&mut self, line: &'a [u8], certain: bool) {
        // Some programs overlook a colon in front of the name.
        let start = line.iter().position(|b| (0x21..=0x7e).contains(b) && *b != b':').unwrap_or(line.len());
        let line = &line[start..];
        let Some(colon) = line.iter().position(|b| *b == b':') else {
            return;
        };
        let mut seen = line[..colon].iter().filter(|b| (0x21..=0x7e).contains(*b)).map(u8::to_ascii_lowercase);
        // The longest name has ten letters: a longer one is none of them.
        let name: Vec<u8> = seen.by_ref().take(16).collect();
        let Some(name) = SHOWN.into_iter().find(|shown| shown.as_bytes() == name.as_slice()) else {
            return;
        };
        if name == "from" && self.senders.len() < MAX_NAMED {
            self.senders.push(&line[colon + 1..]);
        }
        if !certain && !self.unclear.contains(&name) {
            self.unclear.push(name);
        }
    }

    /// The empty line behind the header ends in another way than lines of it do: some programs know only one of the two and
    /// read on to the first empty line of theirs.
    fn look_behind(&mut self, rest: &'a [u8]) {
        let end = rest.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(rest.len());
        for line in lines(&rest[..end]) {
            self.note(line, false);
        }
    }

    /// A field that stands there twice with different contents is unclear: some programs take the first, some the last.
    /// Of the recipients all are shown.
    fn compare(&mut self) {
        for name in SHOWN.into_iter().filter(|name| !matches!(*name, "to" | "cc")) {
            let mut values = self.fields.iter().filter(|f| f.name == name).map(|f| f.text());
            let first = values.next();
            if values.any(|value| Some(&value) != first.as_ref()) && !self.unclear.contains(&name) {
                self.unclear.push(name);
            }
        }
    }

    /// Whether programs read the field `name` (one of those a person is shown) differently.
    #[must_use]
    pub fn is_unclear(&self, name: &str) -> bool {
        self.unclear.contains(&name)
    }

    /// Whether any field a person is shown is unclear.
    #[must_use]
    pub fn has_unclear(&self) -> bool {
        !self.unclear.is_empty()
    }

    /// Whether a field that a person sees is unclear.
    #[must_use]
    pub fn has_unclear_seen(&self) -> bool {
        self.unclear.iter().any(|name| SEEN.contains(name))
    }

    /// Whether the header is whole: the empty line behind it is there. Of a message that was fetched only up to a number
    /// of bytes, a header that is cut off says nothing certain.
    #[must_use]
    pub fn is_ended(&self) -> bool {
        self.ended
    }

    /// Whether the message's text stands in the header: no empty line ends it, and a line of it is no field. Read by this
    /// header, the message has no text; some programs show one.
    #[must_use]
    pub fn holds_text(&self) -> bool {
        !self.ended && self.left_out
    }

    /// Whether another header says the same: the same sender, and the same fields unclear.
    #[must_use]
    pub fn agrees_with(&self, other: &Head<'_>) -> bool {
        let sorted = |head: &Head<'_>| {
            let mut names = head.unclear.clone();
            names.sort_unstable();
            names
        };
        self.sender() == other.sender() && sorted(self) == sorted(other)
    }

    /// The fields in their order, from the top: the name in lower case and the value in one line.
    pub fn fields(&self) -> impl Iterator<Item = (&str, String)> + '_ {
        self.fields.iter().map(|f| (f.name.as_str(), f.text()))
    }

    /// The fields in their order: the name in lower case and the field as it stands, its line ends included.
    pub fn raw_fields(&self) -> impl Iterator<Item = (&str, &'a [u8])> + '_ {
        self.fields.iter().map(|f| (f.name.as_str(), f.raw))
    }

    /// Where the text starts in the bytes this header was read from.
    #[must_use]
    pub fn body_at(&self) -> usize {
        self.body
    }

    /// The field `name` (lower case) as a message of its own, for the library that reads its contents. Of several the
    /// last, which is the one a DKIM signature covers.
    #[must_use]
    pub fn alone(&self, name: &str) -> Option<Vec<u8>> {
        self.each_alone(name).pop()
    }

    /// Every field `name` (lower case), each as [`Head::alone`] gives one, from the top.
    #[must_use]
    pub fn each_alone(&self, name: &str) -> Vec<Vec<u8>> {
        let alone = |field: &Field<'_>| {
            let mut out = Vec::with_capacity(field.name.len() + field.value.len() + 6);
            field.write(&mut out);
            out.extend_from_slice(b"\r\n");
            out
        };
        self.fields.iter().filter(|f| f.name == name).map(alone).collect()
    }

    /// Who the message is from.
    #[must_use]
    pub fn sender(&self) -> Sender {
        let field = self.fields.iter().find(|f| f.name == "from");
        // A From that says nothing names nobody (a draft without its sender yet).
        if self.senders.iter().chain(field.map(|f| &f.value)).all(|value| one_line(value).is_empty()) {
            return Sender::Missing;
        }
        // A program written in C ends a text at a zero byte; others read on.
        let whole = |f: &&Field<'_>| !lines(f.value).any(|line| line.iter().any(|b| is_control(*b)));
        let certain = field.filter(|_| !self.is_unclear("from")).filter(whole).map(Field::text);
        let one = |commas: bool| certain.as_deref().and_then(|text| one_address(text, commas));
        match (one(false), one(true)) {
            (Some(address), _) => return Sender::One(address),
            (None, Some(address)) => return Sender::Unquoted(address),
            (None, None) => {}
        }
        if certain.is_some_and(|text| !text.contains('@') && text.chars().all(|c| !is_unseen(c) && !is_turning(c))) {
            Sender::Name
        } else {
            Sender::Unclear(self.named_senders())
        }
    }

    /// Every address that stands in something a program could read as the `From`, each once.
    #[must_use]
    pub fn named_senders(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let values = self.fields.iter().filter(|f| f.name == "from").map(|f| f.value);
        for value in self.senders.iter().copied().chain(values) {
            let text = one_line(value);
            for word in text.split(|c: char| c.is_whitespace() || "<>(),;:\"\\".contains(c)) {
                if is_plain_address(word) && !out.iter().any(|a| a.eq_ignore_ascii_case(word)) && out.len() < MAX_NAMED {
                    out.push(word.to_string());
                }
            }
        }
        out
    }

    /// The message (`bytes`, those this header was read from) for the library that reads the body: its fields are the
    /// ones read here. The bytes themselves when there is nothing to mend.
    #[must_use]
    pub fn whole<'b>(&self, bytes: &'b [u8]) -> Cow<'b, [u8]> {
        self.with_fields(bytes, |_| true)
    }

    /// The message without the fields that are unclear, for a reader that takes a header less strictly: what it does not
    /// find it cannot take for the sender or for the address to answer to.
    #[must_use]
    pub fn certain<'b>(&self, bytes: &'b [u8]) -> Cow<'b, [u8]> {
        self.with_fields(bytes, |name| !self.is_unclear(name))
    }

    fn with_fields<'b>(&self, bytes: &'b [u8], keep: impl Fn(&str) -> bool) -> Cow<'b, [u8]> {
        if self.plain && self.fields.iter().all(|f| keep(&f.name)) {
            return Cow::Borrowed(bytes);
        }
        let mut out = Vec::with_capacity(bytes.len() + 32);
        for field in self.fields.iter().filter(|f| keep(&f.name)) {
            field.write(&mut out);
        }
        if out.is_empty() {
            out.extend_from_slice(b"MIME-Version: 1.0\r\n");
        }
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(bytes.get(self.body..).unwrap_or_default());
        Cow::Owned(out)
    }
}

impl Field<'_> {
    /// The value in one line.
    fn text(&self) -> String {
        one_line(self.value)
    }

    /// The field with its folded lines, a blank in place of every control character.
    fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(self.name.as_bytes());
        out.push(b':');
        let mut empty = true;
        for line in lines(self.value) {
            // Only the first line may be empty: another one would end the header.
            if !empty && line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            empty = false;
            out.extend(line.iter().map(|b| if is_control(*b) { b' ' } else { *b }));
            out.extend_from_slice(b"\r\n");
        }
    }
}

/// A byte that has no place in a header. A tab has one, and the escape character too: old Japanese mail switches its
/// letters with it.
fn is_control(b: u8) -> bool {
    (b < 0x20 && b != b'\t' && b != 0x1b) || b == 0x7f
}

/// The lines of a field's value without their line ends; the last one is empty when the value ends with a line end.
fn lines(value: &[u8]) -> impl Iterator<Item = &[u8]> + '_ {
    value.split(|b| *b == b'\n').map(|line| line.strip_suffix(b"\r").unwrap_or(line))
}

/// The value of a field in one line: line ends taken out, a blank in place of every other control character.
fn one_line(value: &[u8]) -> String {
    let mut out = Vec::with_capacity(value.len());
    for line in lines(value) {
        out.extend(line.iter().map(|b| if is_control(*b) { b' ' } else { *b }));
    }
    String::from_utf8_lossy(&out).trim_matches(BLANKS).to_string()
}

/// The blanks of a header. The others that Unicode has are characters like any other to a mail server: an address with
/// one behind it is of another domain there.
const BLANKS: [char; 2] = [' ', '\t'];

/// The one address the value of a `From` names, however it is read; `None` when it names several, or none, or breaks
/// the grammar in a way that hides one. `commas`: they may stand in a name without quotes.
fn one_address(value: &str, commas: bool) -> Option<String> {
    let mut outside = String::new();
    let mut found: Vec<String> = Vec::new();
    // `[` that is still open.
    let mut open = 0usize;
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => {
                            chars.next()?;
                        }
                        _ => {}
                    }
                }
                // Text stood here: `"boss"@example.org` is not the address `@example.org`.
                outside.push('"');
            }
            '(' => {
                let mut depth = 1usize;
                while depth > 0 {
                    match chars.next()? {
                        '(' => depth += 1,
                        ')' => depth -= 1,
                        '\\' => {
                            chars.next()?;
                        }
                        _ => {}
                    }
                }
                outside.push(' ');
            }
            '<' => {
                let mut inside = String::new();
                loop {
                    match chars.next()? {
                        '>' => break,
                        c => inside.push(c),
                    }
                }
                found.push(inside.trim_matches(BLANKS).to_string());
                outside.push(' ');
            }
            '>' => return None,
            // Behind a comma another entry begins. Programs that take the first one find no address in it, and some
            // servers then let the mail pass unchecked.
            ',' | ';' if !commas && found.is_empty() && !outside.contains('@') => return None,
            // `x@:<boss@bank.example>`: a route, or a group that is called `x@`.
            ':' if outside.contains('@') => return None,
            '[' => open += 1,
            ']' => open = open.checked_sub(1)?,
            c => outside.push(c),
        }
    }
    if open > 0 {
        return None;
    }
    let Some(first) = found.first() else {
        // Without brackets the address stands alone: some programs join `boss@bank.example .shop.example`.
        let alone = outside.trim_matches([' ', '\t', ',', ';']);
        return is_plain_address(alone).then(|| alone.to_string());
    };
    let same = found.iter().all(|a| a.eq_ignore_ascii_case(first));
    // A name without quotes that says an address of another house: some programs take that one.
    let other = outside
        .split(char::is_whitespace)
        // An encoded word is a name; what it says is looked at when it is shown.
        .filter(|word| !(word.starts_with("=?") && word.ends_with("?=")))
        .flat_map(|word| word.split(|c: char| SIGNS.contains(c)))
        .any(|word| names_an_address(word) && !same_house(word, first));
    (same && !other && is_plain_address(first)).then(|| first.clone())
}

/// Whether two addresses are of one domain, or of a domain and one below it.
fn same_house(a: &str, b: &str) -> bool {
    let domain = |address: &str| address.rsplit_once('@').map(|(_, domain)| domain.to_ascii_lowercase()).unwrap_or_default();
    let (a, b) = (domain(a), domain(b));
    let below = |low: &str, high: &str| low.strip_suffix(high).is_some_and(|rest| rest.ends_with('.'));
    !a.is_empty() && !b.is_empty() && (a == b || below(&a, &b) || below(&b, &a))
}

/// The signs that stand between the words of an address line.
const SIGNS: &str = "<>()[],;:\"'";

/// An address of characters that every program reads alike and that can be seen.
fn is_plain_address(text: &str) -> bool {
    let plain = |c: char, signs: &str| {
        if c.is_ascii() {
            c.is_ascii_alphanumeric() || signs.contains(c)
        } else {
            c.is_alphanumeric() && !is_unseen(c)
        }
    };
    let Some((local, domain)) = text.split_once('@') else {
        return false;
    };
    is_email_any_host(text)
        && !text.contains("=?")
        && local.chars().all(|c| plain(c, "!#$%&'*+-/=?^_`{|}~."))
        && domain.chars().all(|c| plain(c, "-_."))
}

/// A character that takes no room.
fn is_unseen(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180e}' | '\u{200b}'..='\u{200f}'
        | '\u{180f}' | '\u{2800}' | '\u{61c}' | '\u{2060}'..='\u{2065}' | '\u{206a}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}'
        | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}

/// A character that turns the direction of the text behind it, so that it reads otherwise than it is.
fn is_turning(c: char) -> bool {
    matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Text of a stranger as it is shown: no control characters, nothing that turns the text round. What takes no room goes
/// too, but for the marks that Arabic, Hebrew and Persian text, joined emoji and flags need.
#[must_use]
pub fn shown_text(text: &str) -> String {
    let kept = |c: &char| !is_turning(*c) && (!is_unseen(*c) || matches!(c, '\u{200c}'..='\u{200f}' | '\u{61c}' | '\u{2800}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0020}'..='\u{e007f}'));
    text.chars().filter(kept).map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().trim().to_string()
}

/// The name of a sender as it is shown: [`shown_text`] without anything that looks like the mark of a sender whose domain
/// was checked, and without the characters in which fonts keep their icons.
#[must_use]
pub fn shown_name(name: &str) -> String {
    let is_mark = |c: char| {
        matches!(c, '\u{221a}' | '\u{2611}' | '\u{2705}' | '\u{2713}' | '\u{2714}' | '\u{1f5f8}' | '\u{1f5f9}' | '\u{e000}'..='\u{f8ff}' | '\u{f0000}'..='\u{10ffff}')
    };
    shown_text(name).replace(is_mark, "").trim().to_string()
}

/// Whether a name says an address (`boss@bank.example`, also in wide letters). The list shows the name alone, so such a
/// name would be taken for the sender.
#[must_use]
pub fn names_an_address(name: &str) -> bool {
    let name: String = name
        .chars()
        .filter(|c| !is_unseen(*c) && !is_turning(*c))
        .map(|c| match c {
            '\u{ff20}' | '\u{fe6b}' => '@',
            '\u{3002}' | '\u{ff0e}' | '\u{ff61}' | '\u{2024}' | '\u{fe52}' => '.',
            c => c,
        })
        .collect();
    // "boss @ bank.example" reads as an address too.
    let words: Vec<&str> = name.split('@').map(str::trim).collect();
    words.join("@").split(|c: char| c.is_whitespace() || SIGNS.contains(c)).any(|word| {
        word.rsplit_once('@').is_some_and(|(local, domain)| !local.is_empty() && domain.trim_matches('.').contains('.'))
    })
}

#[cfg(test)]
#[path = "head_test.rs"]
mod head_test;
