//! The HTTP/1.1 of the web backend: the head of a request is read strictly (a request that two
//! servers could read in two ways is refused), and an answer is written with the headers of the
//! connection. Everything here is pure: bytes in, bytes out.

use std::borrow::Cow;

/// The most bytes of a request head (the request line and the headers).
pub static MAX_HEAD_BYTES: usize = 32 * 1024;
/// The most header lines of a request.
pub static MAX_HEADERS: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Head,
    Post,
    /// Any other method: answered with a 404.
    Other,
}

/// The head of a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub method: Method,
    /// The target as it was sent: starts with `/`, visible ASCII only.
    pub path: String,
    /// The `Host` header with its port, lower case.
    pub host: Option<String>,
    pub referer: Option<String>,
    pub authorization: Option<String>,
    pub accept_encoding: Option<String>,
    /// The bytes of the body.
    pub content_length: u64,
    /// Whether the client wants to send another request on this connection.
    pub keep_alive: bool,
    /// Whether the client waits for a word before it sends the body (`Expect: 100-continue`).
    pub expects_continue: bool,
}

/// Why a request is not answered: the status and a sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refusal {
    pub status: u16,
    pub message: &'static str,
}

fn bad(message: &'static str) -> Refusal {
    Refusal {
        status: 400,
        message,
    }
}

/// The offset behind the empty line that ends a head, or `None` while it has not come. The bytes
/// before `from` were looked at already.
#[must_use]
pub fn head_end(buffer: &[u8], from: usize) -> Option<usize> {
    let from = from.saturating_sub(3).min(buffer.len());
    buffer[from..]
        .windows(4)
        .position(|four| four == b"\r\n\r\n")
        .map(|at| from + at + 4)
}

fn is_token(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// Puts a header that may be there once into its place.
fn once(place: &mut Option<String>, value: &str, twice: &'static str) -> Result<(), Refusal> {
    if place.replace(value.to_string()).is_some() {
        return Err(bad(twice));
    }
    Ok(())
}

/// Reads the head of a request (with or without the empty line that ends it).
pub fn parse_head(head: &[u8]) -> Result<Request, Refusal> {
    let text = std::str::from_utf8(head).map_err(|_| bad("The request is not text"))?;
    let text = text.strip_suffix("\r\n\r\n").unwrap_or(text);
    let mut lines = text.split("\r\n");
    let first = lines.next().unwrap_or("");
    let parts: Vec<&str> = first.split(' ').collect();
    let [method, path, version] = parts.as_slice() else {
        return Err(bad("The first line is not METHOD PATH VERSION"));
    };
    if !is_token(method) {
        return Err(bad("The method is not a word"));
    }
    if !path.starts_with('/') || !path.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(bad("The path does not start with /"));
    }
    if !matches!(*version, "HTTP/1.1" | "HTTP/1.0") {
        return Err(Refusal {
            status: 505,
            message: "This server speaks HTTP/1.1",
        });
    }
    let mut request = Request {
        method: match *method {
            "GET" => Method::Get,
            "HEAD" => Method::Head,
            "POST" => Method::Post,
            _ => Method::Other,
        },
        path: (*path).to_string(),
        host: None,
        referer: None,
        authorization: None,
        accept_encoding: None,
        content_length: 0,
        keep_alive: *version == "HTTP/1.1",
        expects_continue: false,
    };
    let mut length: Option<String> = None;
    for (index, line) in lines.enumerate() {
        if index >= MAX_HEADERS {
            return Err(Refusal {
                status: 431,
                message: "Too many headers",
            });
        }
        // A tab is the only control character a value may hold; a line end alone is none.
        if line.bytes().any(|b| b.is_ascii_control() && b != b'\t') {
            return Err(bad("A header holds a control character"));
        }
        let (name, value) = line
            .split_once(':')
            .ok_or(bad("A header line has no colon"))?;
        if !is_token(name) {
            return Err(bad("A header name is not a word"));
        }
        // Blanks and tabs only: `trim` alone would take away more than another server does.
        let value = value.trim_matches([' ', '\t']);
        match name.to_ascii_lowercase().as_str() {
            "host" => once(
                &mut request.host,
                &value.to_ascii_lowercase(),
                "More than one Host header",
            )?,
            "content-length" => once(&mut length, value, "More than one Content-Length header")?,
            "transfer-encoding" => {
                return Err(Refusal {
                    status: 501,
                    message: "Send the body with a Content-Length",
                })
            }
            "authorization" => once(
                &mut request.authorization,
                value,
                "More than one Authorization header",
            )?,
            "referer" => request.referer = Some(value.to_string()),
            "accept-encoding" => {
                // More than one line is one list. The words are the same in upper and lower case.
                let list = request.accept_encoding.get_or_insert_with(String::new);
                if !list.is_empty() {
                    list.push(',');
                }
                list.push_str(&value.to_ascii_lowercase());
            }
            "connection" => {
                if value
                    .split(',')
                    .any(|word| word.trim().eq_ignore_ascii_case("close"))
                {
                    request.keep_alive = false;
                }
            }
            "expect" => {
                if !value.eq_ignore_ascii_case("100-continue") {
                    return Err(Refusal {
                        status: 417,
                        message: "Only 100-continue can be expected",
                    });
                }
                request.expects_continue = *version == "HTTP/1.1";
            }
            _ => {}
        }
    }
    if request.host.as_deref().unwrap_or("").is_empty() && *version == "HTTP/1.1" {
        return Err(bad("The Host header is missing"));
    }
    if let Some(host) = &request.host {
        if !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._:[]".contains(&b))
        {
            return Err(bad("The Host header is not a host"));
        }
    }
    if let Some(length) = length {
        // Digits only: `parse` alone would take a plus sign.
        if length.is_empty() || !length.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad("The Content-Length is not a number"));
        }
        request.content_length = length
            .parse()
            .map_err(|_| bad("The Content-Length is not a number"))?;
    }
    Ok(request)
}

/// The name in a `Host` header: without the port. `None` for an address in brackets or no name.
#[must_use]
pub fn host_name(host: &str) -> Option<&str> {
    let name = match host.rsplit_once(':') {
        Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) => name,
        Some(_) => return None,
        None => host,
    };
    (!name.is_empty() && !name.contains([':', '[', ']'])).then_some(name)
}

/// What a request is answered with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response<'a> {
    pub status: u16,
    pub content_type: &'a str,
    pub body: Cow<'a, [u8]>,
    /// The address names its content, so a browser may keep the answer for good.
    pub immutable: bool,
    /// The `Content-Encoding` the body is in already.
    pub encoding: Option<&'static str>,
    /// Another client may get this address in another encoding.
    pub varies: bool,
    /// The address of a redirect.
    pub location: Option<String>,
}

impl<'a> Response<'a> {
    #[must_use]
    pub fn new(status: u16, content_type: &'a str, body: impl Into<Cow<'a, [u8]>>) -> Self {
        Self {
            status,
            content_type,
            body: body.into(),
            immutable: false,
            encoding: None,
            varies: false,
            location: None,
        }
    }

    /// A line of plain text.
    #[must_use]
    pub fn text(status: u16, message: &'a str) -> Self {
        Self::new(status, "text/plain", message.as_bytes())
    }

    /// An answer that a browser may keep for good.
    #[must_use]
    pub fn cached(content_type: &'a str, body: impl Into<Cow<'a, [u8]>>) -> Self {
        Self {
            immutable: true,
            ..Self::new(200, content_type, body)
        }
    }

    /// The head of the answer. `hsts` is the time a browser remembers that this host speaks HTTPS.
    #[must_use]
    pub fn head(&self, keep_alive: bool, hsts: Option<u64>) -> String {
        use std::fmt::Write;
        let mut head = format!("HTTP/1.1 {} {}\r\n", self.status, reason(self.status));
        // A 204 has no body and says nothing about one.
        if self.status != 204 {
            let _ = write!(
                head,
                "Content-Type: {}\r\nContent-Length: {}\r\n",
                self.content_type,
                self.body.len()
            );
        }
        if self.immutable {
            head.push_str("Cache-Control: public, max-age=31536000, immutable\r\n");
        }
        if let Some(encoding) = self.encoding {
            let _ = write!(head, "Content-Encoding: {encoding}\r\n");
        }
        if self.varies {
            head.push_str("Vary: Accept-Encoding\r\n");
        }
        if let Some(location) = &self.location {
            let _ = write!(head, "Location: {location}\r\n");
        }
        if let Some(seconds) = hsts {
            let _ = write!(head, "Strict-Transport-Security: max-age={seconds}\r\n");
        }
        head.push_str(if keep_alive {
            "Connection: keep-alive\r\n\r\n"
        } else {
            "Connection: close\r\n\r\n"
        });
        head
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        408 => "Request Timeout",
        413 => "Payload Too Large",
        417 => "Expectation Failed",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        505 => "HTTP Version Not Supported",
        _ => "Unknown",
    }
}

#[cfg(test)]
#[path = "http1_test.rs"]
mod tests;
