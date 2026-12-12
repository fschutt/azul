//! ManageSieve (RFC 5804): putting a Sieve script on a mail server over its own port (4190), for the servers that
//! have no Sieve over JMAP. The same few commands every client needs: `CAPABILITY`, `STARTTLS`, `AUTHENTICATE` (PLAIN
//! and XOAUTH2 style bearer by the same call), `CHECKSCRIPT`, `PUTSCRIPT`, `SETACTIVE`, `LISTSCRIPTS`, `LOGOUT`.
//!
//! The connection is any `Read + Write`: a TCP stream, the TLS stream after `STARTTLS`, or the scripted conversation
//! of a test. Blocking; no state beyond the connection. Every line and every literal is capped.

use std::io::{BufRead, BufReader, Read, Write};

/// The longest line the client reads.
pub const MAX_LINE: usize = 64 * 1024;
/// The most bytes of a script, in either direction.
pub const MAX_SCRIPT: usize = 1 << 20;
/// The most lines of a listing.
pub const MAX_LISTING: usize = 10_000;

/// Why a command did not work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SieveError {
    /// The connection failed.
    Io(String),
    /// The server closed the connection (`BYE` or the end of the stream).
    Closed,
    /// The server said `NO`: its code (`(QUOTA)`, `(NONEXISTENT)`; empty without one) and its text.
    No { code: String, text: String },
    /// The server's answer is none a ManageSieve server gives, or a limit of this client was passed.
    Protocol(String),
}

impl std::fmt::Display for SieveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SieveError::Io(e) | SieveError::Protocol(e) => write!(f, "{e}"),
            SieveError::Closed => write!(f, "the server closed the connection"),
            SieveError::No { text, .. } if text.is_empty() => write!(f, "the server said NO"),
            SieveError::No { text, .. } => write!(f, "the server said NO: {text}"),
        }
    }
}

impl From<std::io::Error> for SieveError {
    fn from(e: std::io::Error) -> SieveError {
        match e.kind() {
            std::io::ErrorKind::UnexpectedEof => SieveError::Closed,
            _ => SieveError::Io(e.to_string()),
        }
    }
}

/// What the server offers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub implementation: String,
    /// The Sieve extensions (`fileinto vacation imap4flags ...`), lower case.
    pub sieve: Vec<String>,
    /// The SASL mechanisms, upper case.
    pub sasl: Vec<String>,
    pub starttls: bool,
    /// How many `redirect`s a script may have, when the server says.
    pub max_redirects: Option<u32>,
}

impl Capabilities {
    pub fn has_extension(&self, name: &str) -> bool {
        self.sieve.iter().any(|e| e.eq_ignore_ascii_case(name))
    }
}

/// A ManageSieve connection.
pub struct ManageSieve<S: Read + Write> {
    stream: BufReader<S>,
}

/// The base64 of `bytes` (RFC 4648, with padding).
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk.first().copied().unwrap_or(0),
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        let letter = |shift: u32| char::from(ALPHABET[((n >> shift) & 63) as usize]);
        out.push(letter(18));
        out.push(letter(12));
        out.push(if chunk.len() > 1 { letter(6) } else { '=' });
        out.push(if chunk.len() > 2 { letter(0) } else { '=' });
    }
    out
}

/// A quoted string for a command: `\` and `"` escaped; a value with a line break is refused.
fn quoted(text: &str) -> Result<String, SieveError> {
    if text.contains(['\r', '\n', '\0']) {
        return Err(SieveError::Protocol(String::from("a name or a password with a line break cannot be sent")));
    }
    Ok(format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"")))
}

/// The strings of a response line: `"IMPLEMENTATION" "Stalwart"` is two; a word that is no string (`ACTIVE`) is
/// returned as it is.
fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = line.trim().chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                let mut word = String::new();
                while let Some(c) = chars.next() {
                    match c {
                        '\\' => {
                            if let Some(next) = chars.next() {
                                word.push(next);
                            }
                        }
                        '"' => break,
                        other => word.push(other),
                    }
                }
                out.push(word);
            }
            c if c.is_whitespace() => {}
            c => {
                let mut word = String::from(c);
                while let Some(next) = chars.peek() {
                    if next.is_whitespace() {
                        break;
                    }
                    word.push(*next);
                    chars.next();
                }
                out.push(word);
            }
        }
    }
    out
}

impl<S: Read + Write> ManageSieve<S> {
    pub fn new(stream: S) -> ManageSieve<S> {
        ManageSieve {
            stream: BufReader::new(stream),
        }
    }

    /// The stream back, for the TLS handshake after `STARTTLS`.
    ///
    /// # Errors
    ///
    /// The server sent bytes after its answer, which would be read as part of the handshake.
    pub fn into_inner(self) -> Result<S, SieveError> {
        if !self.stream.buffer().is_empty() {
            return Err(SieveError::Protocol(String::from("the server sent more after its answer to STARTTLS")));
        }
        Ok(self.stream.into_inner())
    }

    fn read_line(&mut self) -> Result<String, SieveError> {
        let mut line = Vec::new();
        loop {
            let available = self.stream.fill_buf()?;
            if available.is_empty() {
                return Err(SieveError::Closed);
            }
            let (take, done) = match available.iter().position(|b| *b == b'\n') {
                Some(end) => (end + 1, true),
                None => (available.len(), false),
            };
            if line.len() + take > MAX_LINE {
                return Err(SieveError::Protocol(format!("the server sent a line longer than {MAX_LINE} bytes")));
            }
            line.extend_from_slice(&available[..take]);
            self.stream.consume(take);
            if done {
                return Ok(String::from_utf8_lossy(&line).trim_end_matches(['\r', '\n']).to_string());
            }
        }
    }

    fn send(&mut self, bytes: &[u8]) -> Result<(), SieveError> {
        let inner = self.stream.get_mut();
        inner.write_all(bytes)?;
        inner.flush()?;
        Ok(())
    }

    /// A literal that starts on this line (`{12}` or `{12+}` at its end): its bytes, read; at most [`MAX_SCRIPT`].
    fn literal(&mut self, length: usize) -> Result<String, SieveError> {
        if length > MAX_SCRIPT {
            return Err(SieveError::Protocol(format!("the server sent {length} bytes: this client reads {MAX_SCRIPT} at most")));
        }
        let mut bytes = vec![0u8; length];
        self.stream.read_exact(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// The lines of a response up to its `OK`: `Ok(lines)` for `OK`, the `NO` as an error, `BYE` as closed. A line that
    /// ends in a literal's size is joined with the literal as a string in quotes.
    fn response(&mut self) -> Result<Vec<String>, SieveError> {
        let mut lines = Vec::new();
        loop {
            let mut line = self.read_line()?;
            // `"name" {12}` then 12 bytes then the rest of the line.
            while let Some(open) = line.rfind('{').filter(|_| line.ends_with('}') || line.ends_with("+}")) {
                let size: String = line[open + 1..].chars().take_while(char::is_ascii_digit).collect();
                let Ok(length) = size.parse::<usize>() else { break };
                let body = self.literal(length)?;
                let rest = self.read_line()?;
                line = format!("{}\"{}\"{rest}", &line[..open], body.replace('\\', "\\\\").replace('"', "\\\""));
            }
            let upper = line.to_ascii_uppercase();
            if upper == "OK" || upper.starts_with("OK ") || upper.starts_with("OK(") {
                return Ok(lines);
            }
            if upper == "NO" || upper.starts_with("NO ") || upper.starts_with("NO(") {
                let rest = line[2..].trim();
                let (code, text) = match rest.strip_prefix('(').and_then(|r| r.split_once(')')) {
                    Some((code, text)) => (code.to_string(), text.trim().to_string()),
                    None => (String::new(), rest.to_string()),
                };
                let text = words(&text).into_iter().next().unwrap_or(text);
                return Err(SieveError::No { code, text });
            }
            if upper.starts_with("BYE") {
                return Err(SieveError::Closed);
            }
            if lines.len() >= MAX_LISTING {
                return Err(SieveError::Protocol(String::from("the server's answer has more lines than this client reads")));
            }
            lines.push(line);
        }
    }

    fn capabilities_from(lines: &[String]) -> Capabilities {
        let mut caps = Capabilities::default();
        for line in lines {
            let w = words(line);
            let (Some(name), value) = (w.first(), w.get(1)) else { continue };
            let value = value.cloned().unwrap_or_default();
            match name.to_ascii_uppercase().as_str() {
                "IMPLEMENTATION" => caps.implementation = value,
                "SIEVE" => caps.sieve = value.to_lowercase().split_whitespace().map(str::to_string).collect(),
                "SASL" => caps.sasl = value.to_ascii_uppercase().split_whitespace().map(str::to_string).collect(),
                "STARTTLS" => caps.starttls = true,
                "MAXREDIRECTS" => caps.max_redirects = value.parse().ok(),
                _ => {}
            }
        }
        caps
    }

    /// The capabilities the server sends when the connection opens.
    ///
    /// # Errors
    ///
    /// The server refused the connection or is no ManageSieve server.
    pub fn greeting(&mut self) -> Result<Capabilities, SieveError> {
        let lines = self.response()?;
        Ok(Self::capabilities_from(&lines))
    }

    /// `CAPABILITY` (after `STARTTLS` and after signing in the server's list may differ).
    ///
    /// # Errors
    ///
    /// The server refused.
    pub fn capabilities(&mut self) -> Result<Capabilities, SieveError> {
        self.send(b"CAPABILITY\r\n")?;
        let lines = self.response()?;
        Ok(Self::capabilities_from(&lines))
    }

    /// `STARTTLS`: the server is ready for the handshake when this returns ([`ManageSieve::into_inner`] gives the
    /// stream); the server's capabilities are asked again over the encrypted connection.
    ///
    /// # Errors
    ///
    /// The server refused.
    pub fn starttls(&mut self) -> Result<(), SieveError> {
        self.send(b"STARTTLS\r\n")?;
        self.response().map(|_| ())
    }

    /// `AUTHENTICATE "PLAIN"` with the first response in the command.
    ///
    /// # Errors
    ///
    /// The server refused the sign-in.
    pub fn authenticate_plain(&mut self, user: &str, password: &str) -> Result<(), SieveError> {
        // The response is bytes in base64; only a line break or a NUL could break it, and those are refused.
        quoted(user)?;
        quoted(password)?;
        let response = base64(format!("\0{user}\0{password}").as_bytes());
        self.send(format!("AUTHENTICATE \"PLAIN\" \"{response}\"\r\n").as_bytes())?;
        self.response().map(|_| ())
    }

    /// `AUTHENTICATE "XOAUTH2"` for a bearer token (the server must offer it).
    ///
    /// # Errors
    ///
    /// The server refused the token.
    pub fn authenticate_xoauth2(&mut self, user: &str, token: &str) -> Result<(), SieveError> {
        quoted(user)?;
        quoted(token)?;
        let response = base64(format!("user={user}\x01auth=Bearer {token}\x01\x01").as_bytes());
        self.send(format!("AUTHENTICATE \"XOAUTH2\" \"{response}\"\r\n").as_bytes())?;
        self.response().map(|_| ())
    }

    /// A command that carries a script as a non-synchronizing literal (`{12+}`).
    fn with_script(&mut self, command: &str, script: &str) -> Result<(), SieveError> {
        if script.len() > MAX_SCRIPT {
            return Err(SieveError::Protocol(format!("a script of {} bytes: at most {MAX_SCRIPT}", script.len())));
        }
        let mut bytes = format!("{command} {{{}+}}\r\n", script.len()).into_bytes();
        bytes.extend_from_slice(script.as_bytes());
        bytes.extend_from_slice(b"\r\n");
        self.send(&bytes)?;
        self.response().map(|_| ())
    }

    /// `CHECKSCRIPT`: whether the server takes the script (its syntax and extensions), without keeping it.
    ///
    /// # Errors
    ///
    /// The server's `NO` says what is wrong.
    pub fn check(&mut self, script: &str) -> Result<(), SieveError> {
        self.with_script("CHECKSCRIPT", script)
    }

    /// `PUTSCRIPT`: the script is kept under `name`, replacing one of the name.
    ///
    /// # Errors
    ///
    /// The server's `NO` says what is wrong (a script it refuses, no room).
    pub fn put(&mut self, name: &str, script: &str) -> Result<(), SieveError> {
        let name = quoted(name)?;
        self.with_script(&format!("PUTSCRIPT {name}"), script)
    }

    /// `SETACTIVE`: the script `name` is the one that runs for new mail.
    ///
    /// # Errors
    ///
    /// The server refused (no such script).
    pub fn set_active(&mut self, name: &str) -> Result<(), SieveError> {
        let name = quoted(name)?;
        self.send(format!("SETACTIVE {name}\r\n").as_bytes())?;
        self.response().map(|_| ())
    }

    /// `LISTSCRIPTS`: the names, and which one is active.
    ///
    /// # Errors
    ///
    /// The server refused.
    pub fn list(&mut self) -> Result<Vec<(String, bool)>, SieveError> {
        self.send(b"LISTSCRIPTS\r\n")?;
        let lines = self.response()?;
        Ok(lines
            .iter()
            .filter_map(|line| {
                let w = words(line);
                let name = w.first()?.clone();
                Some((name, w.get(1).is_some_and(|w| w.eq_ignore_ascii_case("ACTIVE"))))
            })
            .collect())
    }

    /// `GETSCRIPT`: the script `name`.
    ///
    /// # Errors
    ///
    /// The server has no such script.
    pub fn get(&mut self, name: &str) -> Result<String, SieveError> {
        let name = quoted(name)?;
        self.send(format!("GETSCRIPT {name}\r\n").as_bytes())?;
        let lines = self.response()?;
        lines
            .first()
            .map(|line| words(line).into_iter().next().unwrap_or_default())
            .ok_or_else(|| SieveError::Protocol(String::from("GETSCRIPT answered without a script")))
    }

    /// `LOGOUT`: ends the session. The answer does not matter any more.
    pub fn logout(&mut self) {
        // collapse-ok: the session is over; a server that does not answer has nothing left to say.
        let _ = self.send(b"LOGOUT\r\n");
        let _ = self.response();
    }
}

#[cfg(test)]
#[path = "managesieve_test.rs"]
mod managesieve_test;
