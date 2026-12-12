//! POP3 (RFC 1939) as a client speaks it: the commands, their answers, and what a message looks like on the wire.
//!
//! The extensions a mail client needs are here too: `CAPA` (RFC 2449), `STLS` (RFC 2595), the `AUTH` command with
//! the SASL mechanisms PLAIN and XOAUTH2 (RFC 5034), `UIDL`, `TOP`. The connection is any `Read + Write`: a TCP
//! stream, a TLS stream, or the scripted conversation of a test. Blocking; no state beyond the connection.
//!
//! Every limit is a number in this file, and a server that goes past one gets an error with a sentence, never a
//! panic and never an allocation it chose the size of: a line is at most [`MAX_LINE`] bytes, an answer of many
//! lines at most [`MAX_LISTING`] lines, a message at most the limit the caller names.

use std::io::{BufRead, BufReader, Read, Write};

/// The longest line the client reads: a header line of a real message can be long, a command line never.
pub const MAX_LINE: usize = 1 << 20;
/// The most lines of a listing (`LIST`, `UIDL`, `CAPA`).
pub const MAX_LISTING: usize = 2_000_000;
/// The default cap of one message: a bigger one is refused, not cut short.
pub const MAX_MESSAGE: u64 = 256 << 20;

/// Why a command did not work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pop3Error {
    /// The connection failed (the reason as the system says it).
    Io(String),
    /// The server closed the connection.
    Closed,
    /// The server answered `-ERR` (its text, which may be empty).
    Negative(String),
    /// The server's answer is none a POP3 server gives, or a limit of this client was passed.
    Protocol(String),
}

impl std::fmt::Display for Pop3Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Pop3Error::Io(e) => write!(f, "{e}"),
            Pop3Error::Closed => write!(f, "the server closed the connection"),
            Pop3Error::Negative(text) if text.is_empty() => write!(f, "the server said -ERR"),
            Pop3Error::Negative(text) => write!(f, "the server said -ERR {text}"),
            Pop3Error::Protocol(e) => write!(f, "{e}"),
        }
    }
}

impl From<std::io::Error> for Pop3Error {
    fn from(e: std::io::Error) -> Pop3Error {
        match e.kind() {
            std::io::ErrorKind::UnexpectedEof => Pop3Error::Closed,
            _ => Pop3Error::Io(e.to_string()),
        }
    }
}

/// What `CAPA` says. A server without `CAPA` is taken for one with `USER` alone ([`Capabilities::basic`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub top: bool,
    pub uidl: bool,
    /// `USER`: the USER and PASS commands.
    pub user: bool,
    /// `STLS`: the connection can be encrypted on this port.
    pub stls: bool,
    /// `PIPELINING`.
    pub pipelining: bool,
    /// The SASL mechanisms (`SASL PLAIN XOAUTH2`), in upper case.
    pub sasl: Vec<String>,
}

impl Capabilities {
    /// What a server that does not know `CAPA` has: the commands of RFC 1939.
    pub fn basic() -> Capabilities {
        Capabilities {
            user: true,
            ..Capabilities::default()
        }
    }

    /// Reads the lines of a `CAPA` answer.
    pub fn parse(lines: &[String]) -> Capabilities {
        let mut caps = Capabilities::default();
        for line in lines {
            let mut words = line.split_whitespace();
            let Some(first) = words.next() else { continue };
            match first.to_ascii_uppercase().as_str() {
                "TOP" => caps.top = true,
                "UIDL" => caps.uidl = true,
                "USER" => caps.user = true,
                "STLS" => caps.stls = true,
                "PIPELINING" => caps.pipelining = true,
                "SASL" => caps.sasl.extend(words.map(str::to_ascii_uppercase)),
                _ => {}
            }
        }
        caps
    }

    /// Whether the server offers the SASL mechanism `name`.
    pub fn has_sasl(&self, name: &str) -> bool {
        self.sasl.iter().any(|m| m.eq_ignore_ascii_case(name))
    }
}

/// A POP3 connection.
pub struct Pop3<S: Read + Write> {
    stream: BufReader<S>,
}

/// The base64 of `bytes` (RFC 4648, with padding): the AUTH exchange's only encoding.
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

/// `+OK text` is the text; `-ERR text` is [`Pop3Error::Negative`]; anything else is not an answer.
fn status(line: &str) -> Result<String, Pop3Error> {
    let line = line.trim_end_matches(['\r', '\n']);
    if let Some(rest) = line.strip_prefix("+OK") {
        return Ok(rest.trim_start().to_string());
    }
    if let Some(rest) = line.strip_prefix("-ERR") {
        return Err(Pop3Error::Negative(rest.trim_start().to_string()));
    }
    let shown: String = line.chars().take(60).collect();
    Err(Pop3Error::Protocol(format!(
        "not a POP3 answer (the server said {shown:?})"
    )))
}

/// A command argument that cannot break the line: no line break, no NUL.
fn argument(text: &str) -> Result<&str, Pop3Error> {
    if text.contains(['\r', '\n', '\0']) {
        return Err(Pop3Error::Protocol(String::from(
            "a user name or password with a line break cannot be sent to a POP3 server",
        )));
    }
    Ok(text)
}

impl<S: Read + Write> Pop3<S> {
    pub fn new(stream: S) -> Pop3<S> {
        Pop3 {
            stream: BufReader::new(stream),
        }
    }

    /// The stream back, for the TLS handshake after `STLS`. Nothing the server said is lost: the server says
    /// nothing between its `+OK` to `STLS` and the handshake.
    ///
    /// # Errors
    ///
    /// The server sent bytes after its answer to `STLS`, which would be read as part of the handshake.
    pub fn into_inner(self) -> Result<S, Pop3Error> {
        if !self.stream.buffer().is_empty() {
            return Err(Pop3Error::Protocol(String::from(
                "the server sent more after its answer to STLS",
            )));
        }
        Ok(self.stream.into_inner())
    }

    /// One line, its end included; at most [`MAX_LINE`] bytes.
    fn read_line_bytes(&mut self) -> Result<Vec<u8>, Pop3Error> {
        let mut line = Vec::new();
        loop {
            let available = self.stream.fill_buf()?;
            if available.is_empty() {
                return Err(Pop3Error::Closed);
            }
            let (take, done) = match available.iter().position(|b| *b == b'\n') {
                Some(end) => (end + 1, true),
                None => (available.len(), false),
            };
            if line.len() + take > MAX_LINE {
                return Err(Pop3Error::Protocol(format!(
                    "the server sent a line longer than {MAX_LINE} bytes"
                )));
            }
            line.extend_from_slice(&available[..take]);
            self.stream.consume(take);
            if done {
                return Ok(line);
            }
        }
    }

    fn read_line(&mut self) -> Result<String, Pop3Error> {
        Ok(String::from_utf8_lossy(&self.read_line_bytes()?).into_owned())
    }

    fn send(&mut self, line: &str) -> Result<(), Pop3Error> {
        let inner = self.stream.get_mut();
        inner.write_all(line.as_bytes())?;
        inner.write_all(b"\r\n")?;
        inner.flush()?;
        Ok(())
    }

    /// Sends `command` and reads the status line.
    fn command(&mut self, command: &str) -> Result<String, Pop3Error> {
        self.send(command)?;
        status(&self.read_line()?)
    }

    /// The lines of a multi-line answer after its status line, up to the line with the single dot, with the
    /// stuffed dots taken out; at most `max_bytes` of them. A message past the cap is read to its end and
    /// dropped, so that the connection stays usable, and is an error.
    fn read_body(&mut self, max_bytes: u64, max_lines: usize) -> Result<Vec<u8>, Pop3Error> {
        let mut body = Vec::new();
        let mut size = 0u64;
        let mut lines = 0usize;
        let mut too_big = false;
        loop {
            let line = self.read_line_bytes()?;
            let bare = line.strip_suffix(b"\n").unwrap_or(&line);
            let bare = bare.strip_suffix(b"\r").unwrap_or(bare);
            if bare == b"." {
                break;
            }
            lines += 1;
            if lines > max_lines {
                return Err(Pop3Error::Protocol(String::from(
                    "the server's answer has more lines than this client reads",
                )));
            }
            size += line.len() as u64;
            if size > max_bytes {
                too_big = true;
                body.clear();
                continue;
            }
            if too_big {
                continue;
            }
            // Byte-stuffing: a line that starts with a dot has one dot more.
            match line.strip_prefix(b"..") {
                Some(rest) => {
                    body.push(b'.');
                    body.extend_from_slice(rest);
                }
                None => body.extend_from_slice(&line),
            }
        }
        if too_big {
            return Err(Pop3Error::Protocol(format!(
                "a message is larger than the {} MiB this client downloads",
                max_bytes >> 20
            )));
        }
        Ok(body)
    }

    /// A listing: the lines of the answer as text, each without its end.
    fn listing(&mut self, command: &str) -> Result<Vec<String>, Pop3Error> {
        self.command(command)?;
        let body = self.read_body(MAX_LINE as u64 * 16, MAX_LISTING)?;
        Ok(String::from_utf8_lossy(&body)
            .lines()
            .map(str::to_string)
            .collect())
    }

    /// The server's greeting (its text, which may hold the APOP timestamp).
    ///
    /// # Errors
    ///
    /// The server refused the connection (`-ERR`) or is no POP3 server.
    pub fn greeting(&mut self) -> Result<String, Pop3Error> {
        status(&self.read_line()?)
    }

    /// `CAPA`. A server that answers `-ERR` does not know the command: its capabilities are
    /// [`Capabilities::basic`].
    ///
    /// # Errors
    ///
    /// The connection failed.
    pub fn capabilities(&mut self) -> Result<Capabilities, Pop3Error> {
        match self.listing("CAPA") {
            Ok(lines) => Ok(Capabilities::parse(&lines)),
            Err(Pop3Error::Negative(_)) => Ok(Capabilities::basic()),
            Err(e) => Err(e),
        }
    }

    /// `STLS`: the server is ready for the handshake when this returns; [`Pop3::into_inner`] gives the stream.
    ///
    /// # Errors
    ///
    /// The server refused.
    pub fn stls(&mut self) -> Result<(), Pop3Error> {
        self.command("STLS").map(|_| ())
    }

    /// `USER` and `PASS`.
    ///
    /// # Errors
    ///
    /// The server refused the name or the password.
    pub fn login(&mut self, user: &str, password: &str) -> Result<(), Pop3Error> {
        self.command(&format!("USER {}", argument(user)?))?;
        self.command(&format!("PASS {}", argument(password)?)).map(|_| ())
    }

    /// `AUTH PLAIN` (RFC 5034): the server's empty challenge, then `\0user\0password` in base64.
    ///
    /// # Errors
    ///
    /// The server refused the sign-in.
    pub fn auth_plain(&mut self, user: &str, password: &str) -> Result<(), Pop3Error> {
        let (user, password) = (argument(user)?, argument(password)?);
        self.sasl("PLAIN", format!("\0{user}\0{password}").as_bytes())
    }

    /// `AUTH XOAUTH2`: the response names the user and the bearer token. When the server answers with an error
    /// report (a challenge, which carries a JSON text), an empty line ends the exchange and the server says `-ERR`.
    ///
    /// # Errors
    ///
    /// The server refused the token.
    pub fn auth_xoauth2(&mut self, user: &str, token: &str) -> Result<(), Pop3Error> {
        let (user, token) = (argument(user)?, argument(token)?);
        self.sasl(
            "XOAUTH2",
            format!("user={user}\x01auth=Bearer {token}\x01\x01").as_bytes(),
        )
    }

    fn sasl(&mut self, mechanism: &str, response: &[u8]) -> Result<(), Pop3Error> {
        self.send(&format!("AUTH {mechanism}"))?;
        let line = self.read_line()?;
        let challenge = line.trim_end_matches(['\r', '\n']);
        if !challenge.starts_with('+') || challenge.starts_with("+OK") {
            // `-ERR` (the mechanism is not offered), or an answer that is no challenge.
            return status(challenge).map(|_| ());
        }
        self.send(&base64(response))?;
        let line = self.read_line()?;
        let reply = line.trim_end_matches(['\r', '\n']);
        if reply.starts_with('+') && !reply.starts_with("+OK") {
            // An error report in a challenge: answered with an empty line, after which the server says -ERR.
            self.send("")?;
            return status(&self.read_line()?).map(|_| ());
        }
        status(reply).map(|_| ())
    }

    /// `STAT`: how many messages and how many bytes.
    ///
    /// # Errors
    ///
    /// The answer is not two numbers.
    pub fn stat(&mut self) -> Result<(u32, u64), Pop3Error> {
        let text = self.command("STAT")?;
        let mut words = text.split_whitespace();
        let count = words.next().and_then(|w| w.parse().ok());
        let bytes = words.next().and_then(|w| w.parse().ok());
        match (count, bytes) {
            (Some(count), Some(bytes)) => Ok((count, bytes)),
            _ => Err(Pop3Error::Protocol(format!("STAT answered {text:?}"))),
        }
    }

    /// `LIST`: the number and the size of every message.
    ///
    /// # Errors
    ///
    /// A line that is not two numbers.
    pub fn list(&mut self) -> Result<Vec<(u32, u64)>, Pop3Error> {
        let mut out = Vec::new();
        for line in self.listing("LIST")? {
            let mut words = line.split_whitespace();
            match (
                words.next().and_then(|w| w.parse().ok()),
                words.next().and_then(|w| w.parse().ok()),
            ) {
                (Some(number), Some(size)) => out.push((number, size)),
                _ => {
                    return Err(Pop3Error::Protocol(format!("LIST listed {line:?}")));
                }
            }
        }
        Ok(out)
    }

    /// `UIDL`: the number and the unique id of every message. The id is what stays when the numbers change
    /// (RFC 1939: 1 to 70 printable characters).
    ///
    /// # Errors
    ///
    /// A line that is not a number and an id, or the server has no `UIDL`.
    pub fn uidl(&mut self) -> Result<Vec<(u32, String)>, Pop3Error> {
        let mut out = Vec::new();
        for line in self.listing("UIDL")? {
            let mut words = line.split_whitespace();
            match (words.next().and_then(|w| w.parse().ok()), words.next()) {
                (Some(number), Some(id)) => out.push((number, id.to_string())),
                _ => {
                    return Err(Pop3Error::Protocol(format!("UIDL listed {line:?}")));
                }
            }
        }
        Ok(out)
    }

    /// `TOP n lines`: the header and the first `lines` lines of the text.
    ///
    /// # Errors
    ///
    /// The server refused (it may have no `TOP`).
    pub fn top(&mut self, number: u32, lines: u32) -> Result<Vec<u8>, Pop3Error> {
        self.command(&format!("TOP {number} {lines}"))?;
        self.read_body(MAX_MESSAGE, MAX_LISTING)
    }

    /// `RETR n`: the whole message, as the server has it (CRLF line ends, the stuffed dots taken out); at most
    /// `max_bytes`.
    ///
    /// # Errors
    ///
    /// The server refused, or the message is larger than `max_bytes`: it is read to its end then, and the
    /// connection stays usable.
    pub fn retr(&mut self, number: u32, max_bytes: u64) -> Result<Vec<u8>, Pop3Error> {
        self.command(&format!("RETR {number}"))?;
        self.read_body(max_bytes, MAX_LISTING)
    }

    /// `DELE n`: the message goes when the session ends with [`Pop3::quit`].
    ///
    /// # Errors
    ///
    /// The server refused.
    pub fn dele(&mut self, number: u32) -> Result<(), Pop3Error> {
        self.command(&format!("DELE {number}")).map(|_| ())
    }

    /// `RSET`: the messages marked for deletion are not.
    ///
    /// # Errors
    ///
    /// The server refused.
    pub fn reset(&mut self) -> Result<(), Pop3Error> {
        self.command("RSET").map(|_| ())
    }

    /// `NOOP`.
    ///
    /// # Errors
    ///
    /// The connection failed.
    pub fn noop(&mut self) -> Result<(), Pop3Error> {
        self.command("NOOP").map(|_| ())
    }

    /// `QUIT`: ends the session and carries out the `DELE`s. A server that does not say `+OK` to it has not
    /// necessarily failed to delete: the error says what it said.
    ///
    /// # Errors
    ///
    /// The server's answer was `-ERR` (RFC 1939 §7: some deletions failed) or the connection failed.
    pub fn quit(&mut self) -> Result<(), Pop3Error> {
        self.command("QUIT").map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// A server that says a fixed text and records what the client wrote.
    struct Scripted {
        said: Cursor<Vec<u8>>,
        wrote: Vec<u8>,
    }

    impl Scripted {
        fn new(said: &str) -> Scripted {
            Scripted {
                said: Cursor::new(said.as_bytes().to_vec()),
                wrote: Vec::new(),
            }
        }
    }

    impl Read for Scripted {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.said.read(buf)
        }
    }

    impl Write for Scripted {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.wrote.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn client(said: &str) -> Pop3<Scripted> {
        Pop3::new(Scripted::new(said))
    }

    fn wrote(client: Pop3<Scripted>) -> String {
        String::from_utf8_lossy(&client.stream.into_inner().wrote).into_owned()
    }

    #[test]
    fn base64_matches_the_rfc_vectors() {
        for (plain, coded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(plain.as_bytes()), coded);
        }
    }

    #[test]
    fn a_positive_answer_is_its_text_and_a_negative_one_an_error() {
        assert_eq!(status("+OK 2 320\r\n"), Ok(String::from("2 320")));
        assert_eq!(status("+OK\r\n"), Ok(String::new()));
        assert_eq!(
            status("-ERR no such message\r\n"),
            Err(Pop3Error::Negative(String::from("no such message")))
        );
        assert!(matches!(status("* OK IMAP4\r\n"), Err(Pop3Error::Protocol(_))));
    }

    #[test]
    fn capa_says_what_the_server_offers() {
        let mut pop = client(
            "+OK\r\nTOP\r\nUIDL\r\nUSER\r\nSTLS\r\nPIPELINING\r\nSASL PLAIN xoauth2\r\nIMPLEMENTATION x\r\n.\r\n",
        );
        let caps = pop.capabilities().unwrap();
        assert!(caps.top && caps.uidl && caps.user && caps.stls && caps.pipelining);
        assert!(caps.has_sasl("plain") && caps.has_sasl("XOAUTH2") && !caps.has_sasl("LOGIN"));
        assert_eq!(wrote(pop), "CAPA\r\n");
    }

    #[test]
    fn a_server_without_capa_has_the_commands_of_rfc_1939() {
        let mut pop = client("-ERR unknown command\r\n");
        assert_eq!(pop.capabilities().unwrap(), Capabilities::basic());
    }

    #[test]
    fn user_and_pass_are_two_commands() {
        let mut pop = client("+OK\r\n+OK logged in\r\n");
        pop.login("ada@example.org", "pässword").unwrap();
        assert_eq!(wrote(pop), "USER ada@example.org\r\nPASS pässword\r\n");
    }

    #[test]
    fn a_wrong_password_is_the_servers_word() {
        let mut pop = client("+OK\r\n-ERR [AUTH] invalid credentials\r\n");
        assert_eq!(
            pop.login("ada", "wrong"),
            Err(Pop3Error::Negative(String::from("[AUTH] invalid credentials")))
        );
    }

    #[test]
    fn a_name_with_a_line_break_is_never_sent() {
        let mut pop = client("");
        assert!(matches!(pop.login("ada\r\nDELE 1", "x"), Err(Pop3Error::Protocol(_))));
        assert_eq!(wrote(pop), "");
    }

    #[test]
    fn plain_answers_the_empty_challenge_with_nul_user_nul_password() {
        let mut pop = client("+ \r\n+OK welcome\r\n");
        pop.auth_plain("ada", "pw").unwrap();
        // "\0ada\0pw"
        assert_eq!(wrote(pop), "AUTH PLAIN\r\nAGFkYQBwdw==\r\n");
    }

    #[test]
    fn an_unoffered_mechanism_is_the_servers_refusal() {
        let mut pop = client("-ERR unsupported mechanism\r\n");
        assert_eq!(
            pop.auth_plain("ada", "pw"),
            Err(Pop3Error::Negative(String::from("unsupported mechanism")))
        );
    }

    #[test]
    fn xoauth2_ends_an_error_report_with_an_empty_line() {
        let mut pop = client("+ \r\n+ eyJzdGF0dXMiOiI0MDEifQ==\r\n-ERR [AUTH] token expired\r\n");
        assert_eq!(
            pop.auth_xoauth2("ada", "tok"),
            Err(Pop3Error::Negative(String::from("[AUTH] token expired")))
        );
        let written = wrote(pop);
        assert!(written.starts_with("AUTH XOAUTH2\r\n"), "{written}");
        assert!(written.ends_with("\r\n\r\n"), "an empty line ends the exchange: {written:?}");
    }

    #[test]
    fn stat_list_and_uidl_are_numbers() {
        let mut pop = client("+OK 2 320\r\n+OK\r\n1 120\r\n2 200\r\n.\r\n+OK\r\n1 abc\r\n2 def-2\r\n.\r\n");
        assert_eq!(pop.stat().unwrap(), (2, 320));
        assert_eq!(pop.list().unwrap(), vec![(1, 120), (2, 200)]);
        assert_eq!(
            pop.uidl().unwrap(),
            vec![(1, String::from("abc")), (2, String::from("def-2"))]
        );
        assert_eq!(wrote(pop), "STAT\r\nLIST\r\nUIDL\r\n");
    }

    #[test]
    fn a_listing_with_a_line_that_is_no_pair_is_refused() {
        let mut pop = client("+OK\r\n1 120\r\nnonsense\r\n.\r\n");
        assert!(matches!(pop.list(), Err(Pop3Error::Protocol(_))));
    }

    #[test]
    fn retr_takes_the_stuffed_dots_out_and_keeps_the_line_ends() {
        let mut pop = client(
            "+OK 40 octets\r\nSubject: dots\r\n\r\n..hidden\r\nnot . stuffed\r\n...\r\n.\r\n+OK\r\n",
        );
        let message = pop.retr(1, MAX_MESSAGE).unwrap();
        assert_eq!(
            String::from_utf8_lossy(&message),
            "Subject: dots\r\n\r\n.hidden\r\nnot . stuffed\r\n..\r\n"
        );
        // The connection is at the next answer.
        pop.noop().unwrap();
        assert_eq!(wrote(pop), "RETR 1\r\nNOOP\r\n");
    }

    #[test]
    fn a_message_of_8_bit_bytes_arrives_as_it_is() {
        let mut said = b"+OK\r\nSubject: caf\xe9\r\n\r\nbody\xff\r\n.\r\n".to_vec();
        said.extend_from_slice(b"+OK\r\n");
        let mut pop = Pop3::new(Scripted {
            said: Cursor::new(said),
            wrote: Vec::new(),
        });
        assert_eq!(pop.retr(7, MAX_MESSAGE).unwrap(), b"Subject: caf\xe9\r\n\r\nbody\xff\r\n");
    }

    #[test]
    fn a_message_over_the_cap_is_read_to_its_end_and_refused() {
        let mut pop = client("+OK\r\naaaaaaaaaa\r\nbbbbbbbbbb\r\n.\r\n+OK\r\n");
        let refused = pop.retr(1, 12).unwrap_err();
        assert!(matches!(refused, Pop3Error::Protocol(ref why) if why.contains("larger")), "{refused}");
        // Nothing of the big message is left in front of the next answer.
        pop.noop().unwrap();
    }

    #[test]
    fn a_terminator_with_a_bare_line_feed_ends_the_message_too() {
        let mut pop = client("+OK\nSubject: x\n\nbody\n.\n");
        assert_eq!(pop.retr(1, MAX_MESSAGE).unwrap(), b"Subject: x\n\nbody\n");
    }

    #[test]
    fn a_connection_that_ends_in_a_message_is_closed_not_complete() {
        let mut pop = client("+OK\r\nSubject: cut off\r\n");
        assert_eq!(pop.retr(1, MAX_MESSAGE), Err(Pop3Error::Closed));
    }

    #[test]
    fn a_line_without_an_end_is_cut_at_the_limit() {
        let mut said = b"+OK\r\n".to_vec();
        said.resize(said.len() + MAX_LINE + 10, b'a');
        let mut pop = Pop3::new(Scripted {
            said: Cursor::new(said),
            wrote: Vec::new(),
        });
        assert!(matches!(pop.retr(1, MAX_MESSAGE), Err(Pop3Error::Protocol(_))));
    }

    #[test]
    fn top_and_dele_and_quit_are_their_commands() {
        let mut pop = client("+OK\r\nSubject: s\r\n\r\n.\r\n+OK marked\r\n+OK bye\r\n");
        assert_eq!(pop.top(3, 0).unwrap(), b"Subject: s\r\n\r\n");
        pop.dele(3).unwrap();
        pop.quit().unwrap();
        assert_eq!(wrote(pop), "TOP 3 0\r\nDELE 3\r\nQUIT\r\n");
    }

    #[test]
    fn the_stream_comes_back_after_stls_only_when_the_server_said_nothing_more() {
        let mut pop = client("+OK begin TLS\r\n");
        pop.stls().unwrap();
        assert!(pop.into_inner().is_ok());
        let mut pop = client("+OK begin TLS\r\ntrailing");
        pop.stls().unwrap();
        assert!(pop.into_inner().is_err());
    }

    #[test]
    fn the_greeting_is_the_first_line() {
        let mut pop = client("+OK POP3 ready <1896.697170952@dbc.mtview.ca.us>\r\n");
        assert!(pop.greeting().unwrap().contains("<1896."));
        let mut pop = client("-ERR too many connections\r\n");
        assert!(matches!(pop.greeting(), Err(Pop3Error::Negative(_))));
    }
}
