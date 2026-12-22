//! MIME as far as signatures and encryption need it: header fields with their exact bytes, the
//! `Content-Type`, and the parts of a multipart with the exact bytes a signature covers (RFC 1847,
//! section 2.1: from the first header of the part to its last character, without the line end that
//! belongs to the boundary).
//!
//! All input has CR LF line ends ([`crate::text::crlf`]). Whatever is doubtful (two `Content-Type`
//! fields, a parameter twice, a boundary written in a rare form) is an error: the caller then shows
//! the message without saying anything about protection.

use base64::{
    alphabet,
    engine::{general_purpose::GeneralPurpose, general_purpose::GeneralPurposeConfig, DecodePaddingMode},
    Engine as _,
};

use crate::{
    error::{cap, Error},
    limits::Limits,
    text::{is_blank, trim_end, Lines},
};

/// A header field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field<'a> {
    /// The name in lower case.
    pub name: String,
    /// The field as it stands, folded lines included, with its last line end.
    pub raw: &'a [u8],
    /// What stands after the colon, folded lines and the last line end included.
    pub raw_value: &'a [u8],
}

impl Field<'_> {
    /// Whether the name is one that every program reads alike (RFC 5322, section 3.6.8): printable ASCII without
    /// blanks, right up to the colon. Some programs overlook a blank or a control character, so `Fr om:` is a sender
    /// for them and nothing for others.
    #[must_use]
    pub fn is_well_named(&self) -> bool {
        self.raw.split(|b| *b == b':').next().is_some_and(|name| !name.is_empty() && name.iter().all(|b| (0x21..=0x7e).contains(b)))
    }

    /// The value in one line: the line ends of folding taken out, blanks at both ends cut.
    #[must_use]
    pub fn value(&self) -> String {
        let mut one = Vec::with_capacity(self.raw_value.len());
        one.extend(self.raw_value.iter().filter(|b| !matches!(b, b'\r' | b'\n')));
        String::from_utf8_lossy(&one).trim_matches([' ', '\t']).to_string()
    }
}

/// A message or a part of one: its header fields and its body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entity<'a> {
    pub raw: &'a [u8],
    pub fields: Vec<Field<'a>>,
    pub body: &'a [u8],
}

/// A `Content-Type` read apart.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContentType {
    /// `type/subtype` in lower case.
    pub kind: String,
    /// The parameters: the name in lower case, the value without its quotes.
    pub params: Vec<(String, String)>,
}

impl ContentType {
    /// The value of a parameter.
    #[must_use]
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    /// Whether the parameter is there with this value, in any case.
    #[must_use]
    pub fn param_is(&self, name: &str, value: &str) -> bool {
        self.param(name).is_some_and(|v| v.eq_ignore_ascii_case(value))
    }

    /// Whether it is `multipart/...`.
    #[must_use]
    pub fn is_multipart(&self) -> bool {
        self.kind.starts_with("multipart/")
    }

    /// Reads the value of a `Content-Type` (or `Content-Disposition`) field.
    ///
    /// # Errors
    ///
    /// `Malformed` for a value that is not of this form, or that names a parameter twice.
    pub fn parse(value: &str) -> Result<ContentType, Error> {
        const BAD: Error = Error::Malformed("content-type");
        let mut rest = skip(value)?;
        let end = rest.find(|c: char| c == ';' || c == '(' || c.is_whitespace()).unwrap_or(rest.len());
        let (kind, after) = rest.split_at(end);
        if kind.is_empty() || !kind.bytes().all(|b| is_token(b) || b == b'/') {
            return Err(BAD);
        }
        let mut out = ContentType { kind: kind.to_ascii_lowercase(), params: Vec::new() };
        rest = skip(after)?;
        while !rest.is_empty() {
            rest = skip(rest.strip_prefix(';').ok_or(BAD)?)?;
            if rest.is_empty() || rest.starts_with(';') {
                continue;
            }
            let end = rest.bytes().position(|b| !is_token(b)).unwrap_or(rest.len());
            let (name, after) = rest.split_at(end);
            let after = skip(after)?.strip_prefix('=').ok_or(BAD)?;
            let after = skip(after)?;
            let (text, left) = match after.strip_prefix('"') {
                Some(quoted) => unquote(quoted).ok_or(BAD)?,
                None => {
                    let end = after.find(|c: char| c == ';' || c == '(' || c.is_whitespace()).unwrap_or(after.len());
                    let (text, left) = after.split_at(end);
                    (text.to_string(), left)
                }
            };
            let name = name.to_ascii_lowercase();
            if name.is_empty() || out.param(&name).is_some() {
                return Err(BAD);
            }
            out.params.push((name, text));
            rest = skip(left)?;
        }
        Ok(out)
    }
}

/// RFC 2045's token characters.
fn is_token(b: u8) -> bool {
    b.is_ascii_graphic() && !b"()<>@,;:\\\"/[]?=".contains(&b)
}

/// The text without blanks and comments in front.
fn skip(text: &str) -> Result<&str, Error> {
    let mut rest = text.trim_start();
    while let Some(comment) = rest.strip_prefix('(') {
        let mut depth = 1usize;
        let mut escaped = false;
        let mut end = None;
        for (at, c) in comment.char_indices() {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                end = Some(at + 1);
                break;
            }
        }
        rest = end.and_then(|at| comment.get(at..)).ok_or(Error::Malformed("comment"))?.trim_start();
    }
    Ok(rest)
}

/// A quoted string whose opening quote is already gone: its text and what follows the closing quote.
fn unquote(quoted: &str) -> Option<(String, &str)> {
    let mut text = String::new();
    let mut escaped = false;
    for (at, c) in quoted.char_indices() {
        match c {
            _ if escaped => {
                escaped = false;
                text.push(c);
            }
            '\\' => escaped = true,
            '"' => return quoted.get(at + 1..).map(|rest| (text, rest)),
            _ => text.push(c),
        }
    }
    None
}

impl<'a> Entity<'a> {
    /// Reads the header block and finds the body.
    ///
    /// # Errors
    ///
    /// `TooLarge` above a cap.
    pub fn parse(raw: &'a [u8], limits: &Limits) -> Result<Entity<'a>, Error> {
        cap("message", raw.len(), limits.message)?;
        let mut fields: Vec<Field<'a>> = Vec::new();
        let mut lines = Lines::new(raw);
        let mut current: Option<core::ops::Range<usize>> = None;
        let mut body_at = raw.len();
        let push = |range: Option<core::ops::Range<usize>>, fields: &mut Vec<Field<'a>>| {
            let bytes = range.and_then(|r| raw.get(r)).unwrap_or_default();
            if let Some(colon) = bytes.iter().position(|b| *b == b':') {
                let (name, value) = bytes.split_at(colon);
                fields.push(Field {
                    name: String::from_utf8_lossy(name).trim_end().to_ascii_lowercase(),
                    raw: bytes,
                    raw_value: value.get(1..).unwrap_or_default(),
                });
            }
        };
        while let Some(line) = lines.next() {
            if line.bytes.is_empty() {
                body_at = line.range.end;
                break;
            }
            cap("head", line.range.end, limits.head)?;
            let folded = matches!(line.bytes.first(), Some(b' ' | b'\t'));
            match (&mut current, folded) {
                (Some(range), true) => range.end = line.range.end,
                _ => {
                    push(current.take(), &mut fields);
                    cap("head-fields", fields.len(), limits.head_fields)?;
                    current = Some(line.range);
                }
            }
        }
        push(current, &mut fields);
        Ok(Entity { raw, fields, body: raw.get(body_at..).unwrap_or_default() })
    }

    /// Every field of this name (lower case).
    pub fn all<'s>(&'s self, name: &'s str) -> impl Iterator<Item = &'s Field<'a>> + 's {
        self.fields.iter().filter(move |f| f.name == name)
    }

    /// The one field of this name; `None` when there is none.
    ///
    /// # Errors
    ///
    /// `Malformed` when there are two: programs differ on which one counts.
    pub fn one<'s>(&'s self, name: &'s str) -> Result<Option<&'s Field<'a>>, Error> {
        let mut found = self.all(name);
        let first = found.next();
        if found.next().is_some() {
            return Err(Error::Malformed("header-twice"));
        }
        Ok(first)
    }

    /// The `Content-Type`; `text/plain` when there is none.
    ///
    /// # Errors
    ///
    /// `Malformed` for two of them or one that cannot be read.
    pub fn content_type(&self) -> Result<ContentType, Error> {
        match self.one("content-type")? {
            Some(field) => ContentType::parse(&field.value()),
            None => Ok(ContentType { kind: String::from("text/plain"), params: Vec::new() }),
        }
    }

    /// The body with its transfer encoding taken off.
    ///
    /// # Errors
    ///
    /// `Malformed` for an unknown encoding or one the body does not keep.
    pub fn decoded(&self) -> Result<Vec<u8>, Error> {
        let encoding = self.one("content-transfer-encoding")?.map(Field::value).unwrap_or_default().to_ascii_lowercase();
        match encoding.as_str() {
            "" | "7bit" | "8bit" | "binary" => Ok(self.body.to_vec()),
            "base64" => from_base64(self.body),
            "quoted-printable" => from_quoted_printable(self.body),
            _ => Err(Error::Malformed("transfer-encoding")),
        }
    }

    /// The parts of a multipart, each with its exact bytes.
    ///
    /// # Errors
    ///
    /// `Malformed` when it is no multipart with a boundary, `TooLarge` above the cap of parts.
    pub fn parts(&self, limits: &Limits) -> Result<Vec<&'a [u8]>, Error> {
        let content_type = self.content_type()?;
        let boundary = content_type.param("boundary").filter(|_| content_type.is_multipart()).ok_or(Error::Malformed("boundary"))?;
        split(self.body, boundary, limits)
    }
}

/// Cuts the body of a multipart at its boundary lines.
///
/// # Errors
///
/// `Malformed` for a boundary no message may use or a body without it; `TooLarge` above the cap of parts.
pub fn split<'a>(body: &'a [u8], boundary: &str, limits: &Limits) -> Result<Vec<&'a [u8]>, Error> {
    if boundary.is_empty() || boundary.len() > 200 || boundary.ends_with(' ') || !boundary.bytes().all(|b| b == b' ' || b.is_ascii_graphic()) {
        return Err(Error::Malformed("boundary"));
    }
    let mut parts = Vec::new();
    let mut start: Option<usize> = None;
    for line in Lines::new(body) {
        let Some(rest) = line.bytes.strip_prefix(b"--").and_then(|l| l.strip_prefix(boundary.as_bytes())) else {
            continue;
        };
        let last = rest.strip_prefix(b"--").is_some_and(is_blank);
        if !last && !is_blank(rest) {
            continue;
        }
        if let Some(from) = start {
            // The line end before the boundary belongs to the boundary.
            let part = body.get(from..line.range.start).unwrap_or_default();
            parts.push(part.strip_suffix(b"\r\n").unwrap_or(part));
        }
        if last {
            return if parts.is_empty() { Err(Error::Malformed("boundary")) } else { Ok(parts) };
        }
        cap("mime-parts", parts.len() + 1, limits.mime_parts)?;
        start = Some(line.range.end);
    }
    // Cut off before the closing boundary: the last part goes to the end.
    let from = start.ok_or(Error::Malformed("boundary"))?;
    parts.push(body.get(from..).unwrap_or_default());
    Ok(parts)
}

/// Base64 as mail has it: blanks and line ends anywhere, the padding there or not.
pub(crate) fn from_base64(text: &[u8]) -> Result<Vec<u8>, Error> {
    let engine = GeneralPurpose::new(&alphabet::STANDARD, GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent));
    let packed: Vec<u8> = text.iter().copied().filter(|b| !b.is_ascii_whitespace()).collect();
    engine.decode(packed).map_err(|_| Error::Malformed("base64"))
}

/// Quoted-printable (RFC 2045, section 6.7).
fn from_quoted_printable(text: &[u8]) -> Result<Vec<u8>, Error> {
    const BAD: Error = Error::Malformed("quoted-printable");
    let hex = |b: Option<&u8>| b.and_then(|b| char::from(*b).to_digit(16)).and_then(|d| u8::try_from(d).ok());
    let mut out = Vec::with_capacity(text.len());
    for line in Lines::new(text) {
        let content = trim_end(line.bytes);
        let (content, soft) = match content.strip_suffix(b"=") {
            Some(content) => (content, true),
            None => (content, false),
        };
        let mut bytes = content.iter();
        while let Some(b) = bytes.next() {
            if *b == b'=' {
                let (high, low) = (hex(bytes.next()).ok_or(BAD)?, hex(bytes.next()).ok_or(BAD)?);
                out.push(high << 4 | low);
            } else {
                out.push(*b);
            }
        }
        if !soft && line.range.len() > line.bytes.len() {
            out.extend_from_slice(b"\r\n");
        }
    }
    Ok(out)
}

#[cfg(test)]
#[path = "mime_test.rs"]
mod mime_test;
