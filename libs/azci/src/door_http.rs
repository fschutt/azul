//! HTTP/1.1 as the door of a run reads it from a guest and answers it (`door.rs`).
//!
//! The guest runs foreign code, so a request is read strictly: a line ends with CR LF, a name of a header is a token, a value has no control
//! character, a body has one length. What two programs could read in two ways is refused, because the one behind the door reads it again.

use std::io::{self, BufRead, Read, Write};

/// The request line and the headers together.
const MOST_HEAD_BYTES: usize = 64 * 1024;
const MOST_HEADERS: usize = 100;
/// The line in front of a piece of a body, and the lines behind the last one.
const MOST_CHUNK_LINE: usize = 4 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Head {
    pub method: String,
    /// The path and the query, `/repos/o/r?x=1`.
    pub target: String,
    /// In the order they came, names as they were written.
    pub headers: Vec<(String, String)>,
    pub length: Length,
    /// The connection takes another request after this one.
    pub keep: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Length {
    None,
    Known(u64),
    Chunked,
}

/// Why a request is not read: the status of the answer and a sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault(pub u16, pub &'static str);

impl Head {
    /// The first header of a name, whatever its case.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(there, _)| there.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
    }

    pub fn path(&self) -> &str {
        self.target.split('?').next().unwrap_or("")
    }

    pub fn query(&self) -> &str {
        self.target.split_once('?').map_or("", |(_, query)| query)
    }
}

fn is_token(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// One line without its CR LF. `Ok(None)`: the connection ended before the first byte.
fn line(from: &mut impl BufRead, left: &mut usize) -> Result<Option<String>, Fault> {
    let mut bytes = Vec::new();
    let got = from.by_ref().take(*left as u64 + 1).read_until(b'\n', &mut bytes).map_err(|_| Fault(0, "the connection ended"))?;
    if got == 0 {
        return Ok(None);
    }
    if got > *left {
        return Err(Fault(431, "the head of the request is too long"));
    }
    *left -= got;
    let Some(text) = bytes.strip_suffix(b"\r\n") else { return Err(Fault(400, "a line of the request does not end with CR LF")) };
    String::from_utf8(text.to_vec()).map(Some).map_err(|_| Fault(400, "the head of the request is not text"))
}

/// Reads the head of the next request. `Ok(None)`: the guest has closed the connection.
pub fn read_head(from: &mut impl BufRead) -> Result<Option<Head>, Fault> {
    let mut left = MOST_HEAD_BYTES;
    let Some(first) = line(from, &mut left)? else { return Ok(None) };
    let words: Vec<&str> = first.split(' ').collect();
    let [method, target, version] = words[..] else { return Err(Fault(400, "the first line of the request has not three words")) };
    if !is_token(method) || method.len() > 20 {
        return Err(Fault(400, "the method of the request is no word"));
    }
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return Err(Fault(505, "the door speaks HTTP/1.1"));
    }
    if target.is_empty() || target.bytes().any(|b| b <= b' ' || b == 0x7f || b == b'#') {
        return Err(Fault(400, "the address of the request holds a character that has no place there"));
    }
    let mut headers: Vec<(String, String)> = Vec::new();
    loop {
        let text = line(from, &mut left)?.ok_or(Fault(0, "the connection ended"))?;
        if text.is_empty() {
            break;
        }
        // a line that begins with a space belonged to the one before it, long ago
        let Some((name, value)) = text.split_once(':').filter(|(name, _)| is_token(name)) else { return Err(Fault(400, "a header of the request is not one")) };
        let value = value.trim_matches([' ', '\t']);
        if value.bytes().any(|b| (b < b' ' && b != b'\t') || b == 0x7f) {
            return Err(Fault(400, "a header of the request holds a control character"));
        }
        if headers.len() >= MOST_HEADERS {
            return Err(Fault(431, "the request has too many headers"));
        }
        headers.push((name.to_string(), value.to_string()));
    }
    let all = |wanted: &str| headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case(wanted)).map(|(_, value)| value.as_str()).collect::<Vec<_>>();
    let length = match (&all("transfer-encoding")[..], &all("content-length")[..]) {
        ([], []) => Length::None,
        ([coding], []) if coding.eq_ignore_ascii_case("chunked") => Length::Chunked,
        ([], [number]) if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) => Length::Known(number.parse().map_err(|_| Fault(400, "the length of the body is no number"))?),
        _ => return Err(Fault(400, "the length of the body is not clear")),
    };
    let keep = version == "HTTP/1.1" && !all("connection").iter().any(|value| value.to_ascii_lowercase().split(',').any(|word| word.trim() == "close"));
    Ok(Some(Head { method: method.to_string(), target: target.to_string(), headers, length, keep }))
}

/// The body of a request, without the marks of its pieces. A body that ends early is an error and never a shorter body.
pub struct Body<'a, R: BufRead> {
    from: &'a mut R,
    left: Left,
}

enum Left {
    Bytes(u64),
    /// In front of the next piece; `true`: a piece before it has to end first.
    Piece(bool),
    /// In a piece, with so many bytes left.
    InPiece(u64),
    End,
}

impl<'a, R: BufRead> Body<'a, R> {
    pub fn new(from: &'a mut R, length: Length) -> Body<'a, R> {
        let left = match length {
            Length::None | Length::Known(0) => Left::End,
            Length::Known(bytes) => Left::Bytes(bytes),
            Length::Chunked => Left::Piece(false),
        };
        Body { from, left }
    }

    /// Whether all of it was read: only then the connection can carry another request.
    pub fn ended(&self) -> bool {
        matches!(self.left, Left::End)
    }

    /// Reads what is left, at most `most` bytes, and says whether the body has ended.
    pub fn skip(&mut self, most: u64) -> bool {
        let _ = io::copy(&mut self.by_ref().take(most), &mut io::sink());
        self.ended()
    }

    fn short_line(&mut self) -> io::Result<String> {
        let mut left = MOST_CHUNK_LINE;
        line(self.from, &mut left).ok().flatten().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "the body of the request is cut or not in pieces"))
    }
}

impl<R: BufRead> Read for Body<'_, R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if into.is_empty() {
            return Ok(0);
        }
        let cut = || io::Error::new(io::ErrorKind::UnexpectedEof, "the body of the request is cut");
        loop {
            match self.left {
                Left::End => return Ok(0),
                Left::Bytes(left) | Left::InPiece(left) => {
                    let room = into.len().min(usize::try_from(left).unwrap_or(usize::MAX));
                    let got = self.from.read(&mut into[..room])?;
                    if got == 0 {
                        return Err(cut());
                    }
                    let left = left - got as u64;
                    self.left = match (&self.left, left) {
                        (Left::Bytes(_), 0) => Left::End,
                        (Left::Bytes(_), left) => Left::Bytes(left),
                        (_, 0) => Left::Piece(true),
                        (_, left) => Left::InPiece(left),
                    };
                    return Ok(got);
                }
                Left::Piece(behind) => {
                    if behind && !self.short_line()?.is_empty() {
                        return Err(cut());
                    }
                    let text = self.short_line()?;
                    let digits = text.split(';').next().unwrap_or("").trim_end();
                    if digits.is_empty() || digits.len() > 15 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
                        return Err(cut());
                    }
                    let size = u64::from_str_radix(digits, 16).map_err(|_| cut())?;
                    if size > 0 {
                        self.left = Left::InPiece(size);
                        continue;
                    }
                    // the lines behind the last piece are read and not used
                    for _ in 0..MOST_HEADERS {
                        if self.short_line()?.is_empty() {
                            self.left = Left::End;
                            return Ok(0);
                        }
                    }
                    return Err(cut());
                }
            }
        }
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        206 => "Partial Content",
        301 => "Moved Permanently",
        302 => "Found",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        413 => "Content Too Large",
        422 => "Unprocessable Entity",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Answer",
    }
}

/// An answer made here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Answer {
    pub fn json(status: u16, value: &serde_json::Value) -> Answer {
        Answer { status, headers: vec![("Content-Type".to_string(), "application/json; charset=utf-8".to_string())], body: value.to_string().into_bytes() }
    }

    /// An error as the API of GitHub writes one: its clients show the message.
    pub fn error(status: u16, message: &str) -> Answer {
        Answer::json(status, &serde_json::json!({"message": message, "status": status.to_string()}))
    }

    pub fn with(mut self, name: &str, value: impl Into<String>) -> Answer {
        self.headers.push((name.to_string(), value.into()));
        self
    }
}

/// Whether an answer of this status never has a body.
pub fn bodyless(method: &str, status: u16) -> bool {
    method == "HEAD" || matches!(status, 100..=199 | 204 | 304)
}

/// Writes the first line and the headers. A header that could end its line is left out.
pub fn write_head(to: &mut impl Write, status: u16, headers: &[(String, String)]) -> io::Result<()> {
    let mut text = format!("HTTP/1.1 {status} {}\r\n", reason(status));
    for (name, value) in headers.iter().filter(|(name, value)| is_token(name) && !value.contains(['\r', '\n', '\0'])) {
        text.push_str(&format!("{name}: {value}\r\n"));
    }
    text.push_str("\r\n");
    to.write_all(text.as_bytes())
}

/// Writes a whole answer.
pub fn write_answer(to: &mut impl Write, method: &str, answer: &Answer, keep: bool) -> io::Result<()> {
    let mut headers = answer.headers.clone();
    if !matches!(answer.status, 100..=199 | 204 | 304) {
        headers.push(("Content-Length".to_string(), answer.body.len().to_string()));
    }
    headers.push(("Connection".to_string(), if keep { "keep-alive" } else { "close" }.to_string()));
    write_head(to, answer.status, &headers)?;
    if !bodyless(method, answer.status) {
        to.write_all(&answer.body)?;
    }
    to.flush()
}

/// Copies a body of a length nobody knows, piece by piece.
pub fn write_pieces(from: &mut impl Read, to: &mut impl Write) -> io::Result<u64> {
    let mut buffer = vec![0u8; 64 * 1024];
    let mut total = 0;
    loop {
        let got = from.read(&mut buffer)?;
        if got == 0 {
            to.write_all(b"0\r\n\r\n")?;
            to.flush()?;
            return Ok(total);
        }
        total += got as u64;
        to.write_all(format!("{got:x}\r\n").as_bytes())?;
        to.write_all(&buffer[..got])?;
        to.write_all(b"\r\n")?;
        to.flush()?;
    }
}

/// `%2F` and `+` of a path or a query as the text they stand for; `None` for one that is not written right.
pub fn decoded(text: &str, plus: bool) -> Option<String> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        out.push(match byte {
            b'%' => {
                let pair = [bytes.next()?, bytes.next()?];
                let digits = std::str::from_utf8(&pair).ok().filter(|text| text.bytes().all(|b| b.is_ascii_hexdigit()))?;
                u8::from_str_radix(digits, 16).ok()?
            }
            b'+' if plus => b' ',
            other => other,
        });
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
#[path = "door_http_test.rs"]
mod tests;
