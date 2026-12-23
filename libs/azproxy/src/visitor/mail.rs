//! A mail, handed to the mail server that the owner named: the submission of RFC 6409 with TLS. TLS is not optional: a server that offers no
//! STARTTLS gets neither the login nor the mail. Only a server on this computer (a test bed) is spoken to in plain.
//!
//! The mail with a sign-in link goes out here in one call ([`send`]), and the mails of the app of a site step by step ([`Handing`], for
//! [`crate::outside::smtp`]).

use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    sync::Arc,
    time::{Duration, Instant},
};

use azlin_sdt::text::base64_std;
use rustls::{pki_types::ServerName, ClientConfig, ClientConnection, StreamOwned};

use super::{access::Mail, words::Words};

/// The seconds that the connection may take, over all addresses of the server, and the ones for each answer.
const CONNECT_SECONDS: u64 = 10;
const SECONDS: u64 = 15;
/// The longest answer line of a server.
const MOST_LINE: u64 = 2_000;
/// The most lines of one answer.
const MOST_LINES: usize = 60;
/// The seconds that a server may take to say what it does with a mail that it has: it may look at it for a while first. An app waits for the
/// answer inside of a request, which has 60 seconds in a WordPress.
const LAST_SECONDS: u64 = 40;
/// The most addresses of a server that are tried.
const MOST_ADDRESSES: usize = 4;

/// A step on the way of a mail to its server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Connect,
    Hello,
    Tls,
    Login,
    Sender,
    Recipient,
    Text,
}

impl Step {
    /// How a sentence names it, with the two points; nothing for the connection itself.
    fn words(self) -> &'static str {
        match self {
            Step::Connect => "",
            Step::Hello => "EHLO: ",
            Step::Tls => "STARTTLS: ",
            Step::Login => "the login: ",
            Step::Sender => "the sender: ",
            Step::Recipient => "the recipient: ",
            Step::Text => "the text: ",
        }
    }
}

/// Why a mail server did not do what it was asked for. No login is ever in it; `words` are the server's, and may name a recipient.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Fault {
    /// The server is not reached, says nothing, speaks no SMTP or has no TLS. It has no mail of ours.
    Away { step: Step, why: String },
    /// The server said no. It has no mail of ours.
    Refused { step: Step, code: u16, words: String },
    /// The server had the whole mail when the connection broke: it may have sent it or not.
    Unknown { why: String },
}

impl std::fmt::Display for Fault {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fault::Away { why, .. } => out.write_str(why),
            Fault::Refused { step, code, words } => write!(out, "{}the mail server answered {code}{}{words}", step.words(), if words.is_empty() { "" } else { " " }),
            Fault::Unknown { why } => write!(out, "the mail server had the mail and did not say what it did with it: {why}"),
        }
    }
}

fn away(step: Step, why: impl Into<String>) -> Fault {
    Fault::Away { step, why: why.into() }
}

enum Line {
    Plain(BufReader<TcpStream>),
    Tls(Box<BufReader<StreamOwned<ClientConnection, TcpStream>>>),
}

impl Line {
    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        match self {
            Line::Plain(stream) => stream.get_mut().write_all(bytes),
            Line::Tls(stream) => {
                stream.get_mut().write_all(bytes)?;
                stream.get_mut().flush()
            }
        }
    }

    /// The end of a session. The mail is where it is, so a server that is gone already changes nothing.
    fn quit(mut self) {
        // drop: the answer to the mail is known, and QUIT is only a good-bye
        let _ = self.write(b"QUIT\r\n");
    }

    fn wait(&self, time: Duration) -> io::Result<()> {
        match self {
            Line::Plain(stream) => stream.get_ref().set_read_timeout(Some(time)),
            Line::Tls(stream) => stream.get_ref().sock.set_read_timeout(Some(time)),
        }
    }

    fn read(&mut self) -> io::Result<String> {
        // The code counts, and it is ASCII. The words may be in any letters.
        let mut line = Vec::new();
        let read = match self {
            Line::Plain(stream) => stream.by_ref().take(MOST_LINE).read_until(b'\n', &mut line)?,
            Line::Tls(stream) => stream.by_ref().take(MOST_LINE).read_until(b'\n', &mut line)?,
        };
        if read == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(String::from_utf8_lossy(&line).trim_end().to_string())
    }

    /// The status of the next answer and its lines.
    fn answer(&mut self) -> Result<(u16, Vec<String>), String> {
        let mut lines = Vec::new();
        loop {
            let line = self.read().map_err(|error| format!("the mail server did not answer: {error}"))?;
            let code = line.get(..3).and_then(|code| code.parse::<u16>().ok()).ok_or("the mail server speaks no SMTP")?;
            let more = line.as_bytes().get(3) == Some(&b'-');
            lines.push(line.get(4..).unwrap_or("").to_string());
            if !more {
                return Ok((code, lines));
            }
            if lines.len() >= MOST_LINES {
                return Err("the answer of the mail server is too long".to_string());
            }
        }
    }

    /// Sends one command and wants an answer of the class of `want` (2 or 3). The command is never in a fault.
    fn step(&mut self, step: Step, command: &str, want: u16) -> Result<Vec<String>, Fault> {
        self.write(format!("{command}\r\n").as_bytes()).map_err(|error| away(step, format!("{}{error}", step.words())))?;
        let (code, lines) = self.answer().map_err(|why| away(step, why))?;
        if code / 100 == want {
            Ok(lines)
        } else {
            Err(Fault::Refused { step, code, words: said(&lines) })
        }
    }
}

/// The first line of an answer, short and without anything that is no letter.
fn said(lines: &[String]) -> String {
    azlin_sdt::text::plain_words(lines.first().map_or("", String::as_str), 120)
}

fn secured(stream: TcpStream, host: &str, tls: Arc<ClientConfig>) -> Result<Line, String> {
    let name = ServerName::try_from(host.to_string()).map_err(|_| format!("{host} is no name for TLS"))?;
    let connection = ClientConnection::new(tls, name).map_err(|error| format!("TLS: {error}"))?;
    Ok(Line::Tls(Box::new(BufReader::new(StreamOwned::new(connection, stream)))))
}

/// The text of the mail: plain text, the subject and the body in base64, so that every character arrives.
#[must_use]
pub fn message(mail: &Mail, to: &str, site: &str, link: &str, words: &Words, id: &str, now: u64) -> String {
    let subject = words.with("mail-subject", site);
    let body = format!("{}\r\n\r\n{link}\r\n\r\n{}\r\n", words.with("mail-text", site), words.get("mail-ignore"));
    let coded = base64_std(body.as_bytes());
    let lines: Vec<&str> = coded.as_bytes().chunks(76).filter_map(|chunk| std::str::from_utf8(chunk).ok()).collect();
    let date = crate::http::http_date(now).replace("GMT", "+0000");
    format!(
        "Date: {date}\r\nFrom: <{}>\r\nTo: <{to}>\r\nSubject: =?utf-8?B?{}?=\r\nMessage-ID: <{id}@{site}>\r\nAuto-Submitted: auto-generated\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n",
        mail.from,
        base64_std(subject.as_bytes()),
        lines.join("\r\n"),
    )
}

/// How the TLS of a connection is made: only when it is needed.
pub type Tls<'a> = &'a dyn Fn() -> Result<Arc<ClientConfig>, String>;

/// A connection to the server at the first of its addresses that answers in this time.
fn reached(mail: &Mail, time: Duration) -> Result<TcpStream, String> {
    let until = Instant::now() + time;
    let all: Vec<_> = (mail.host.as_str(), mail.port).to_socket_addrs().map_err(|_| format!("{} has no address", mail.host))?.take(MOST_ADDRESSES).collect();
    let mut last = format!("{} has no address", mail.host);
    for (address, others) in all.iter().zip((1..=all.len()).rev()) {
        // An address that is silent leaves the others their part of the time.
        let left = until.saturating_duration_since(Instant::now()) / u32::try_from(others).unwrap_or(u32::MAX);
        if left.is_zero() {
            break;
        }
        match TcpStream::connect_timeout(address, left) {
            Ok(stream) => return Ok(stream),
            Err(error) => last = format!("{}: {error}", mail.host),
        }
    }
    Err(last)
}

/// Connects to the mail server, with TLS and the login. With the connection comes what the server offers.
fn connected(mail: &Mail, tls: Tls<'_>) -> Result<(Line, Vec<String>), Fault> {
    let time = Duration::from_secs(SECONDS);
    let here = matches!(mail.host.as_str(), "127.0.0.1" | "localhost");
    let no_tls = |why: String| away(Step::Tls, why);
    let stream = reached(mail, Duration::from_secs(CONNECT_SECONDS)).map_err(|why| away(Step::Connect, why))?;
    stream.set_read_timeout(Some(time)).and_then(|()| stream.set_write_timeout(Some(time))).map_err(|error| away(Step::Connect, format!("{}: {error}", mail.host)))?;
    let mut line = if mail.implicit_tls { secured(stream, &mail.host, tls().map_err(no_tls)?).map_err(no_tls)? } else { Line::Plain(BufReader::new(stream)) };
    let (code, lines) = line.answer().map_err(|why| away(Step::Connect, why))?;
    if code != 220 {
        return Err(Fault::Refused { step: Step::Connect, code, words: said(&lines) });
    }
    let hello = format!("EHLO {}", mail.from.split_once('@').map_or("localhost", |(_, domain)| domain));
    let mut offers = line.step(Step::Hello, &hello, 2)?;
    if !mail.implicit_tls {
        if offers.iter().any(|offer| offer.eq_ignore_ascii_case("STARTTLS")) {
            line.step(Step::Tls, "STARTTLS", 2)?;
            let Line::Plain(plain) = line else { return Err(away(Step::Tls, "TLS is on already")) };
            // Bytes that came before the handshake are not from the server we are about to trust.
            if !plain.buffer().is_empty() {
                return Err(away(Step::Tls, "the mail server sent text before the TLS handshake"));
            }
            line = secured(plain.into_inner(), &mail.host, tls().map_err(no_tls)?).map_err(no_tls)?;
            offers = line.step(Step::Hello, &hello, 2)?;
        } else if !here {
            return Err(away(Step::Tls, "the mail server offers no STARTTLS"));
        }
    }
    if let (Some(user), Some(password)) = (&mail.user, &mail.password) {
        let login = offers.iter().any(|offer| offer.to_ascii_uppercase().starts_with("AUTH") && offer.to_ascii_uppercase().contains("PLAIN"));
        if login {
            let word = zeroize::Zeroizing::new(base64_std(format!("\0{user}\0{}", password.as_str()).as_bytes()));
            line.step(Step::Login, &format!("AUTH PLAIN {}", *word), 2)?;
        } else {
            line.step(Step::Login, "AUTH LOGIN", 3)?;
            line.step(Step::Login, &base64_std(user.as_bytes()), 3)?;
            line.step(Step::Login, &base64_std(password.as_bytes()), 2)?;
        }
    }
    Ok((line, offers))
}

/// Whether the mail server takes the login of the settings. Nothing is sent.
///
/// # Errors
///
/// The step that failed and what the server said, without the login.
pub fn probe(mail: &Mail, tls: Tls<'_>) -> Result<(), Fault> {
    let (line, _) = connected(mail, tls)?;
    line.quit();
    Ok(())
}

/// A mail on its way to the server: the sender is said, then come the recipients one by one, then the text in parts. Dropped before
/// [`Handing::end`], it was never sent: a server throws away a text without its end.
pub struct Handing {
    line: Line,
}

impl Handing {
    /// Connects and says the sender of the settings.
    ///
    /// # Errors
    ///
    /// The step that failed and what the server said, without the login.
    pub fn open(mail: &Mail, tls: Tls<'_>) -> Result<Handing, Fault> {
        let (mut line, offers) = connected(mail, tls)?;
        // What an app sends may have letters above ASCII in it.
        let eight = if offers.iter().any(|offer| offer.eq_ignore_ascii_case("8BITMIME")) { " BODY=8BITMIME" } else { "" };
        line.step(Step::Sender, &format!("MAIL FROM:<{}>{eight}", mail.from), 2)?;
        Ok(Handing { line })
    }

    /// One recipient. The caller has looked at the address: nothing in it ends the command.
    ///
    /// # Errors
    ///
    /// What the server said. The mail can still go to the others.
    pub fn recipient(&mut self, to: &str) -> Result<(), Fault> {
        self.line.step(Step::Recipient, &format!("RCPT TO:<{to}>"), 2).map(|_| ())
    }

    /// The text comes next.
    ///
    /// # Errors
    ///
    /// What the server said.
    pub fn text(&mut self) -> Result<(), Fault> {
        self.line.step(Step::Text, "DATA", 3).map(|_| ())
    }

    /// A part of the text: whole lines that end with CR LF, and one that begins with a point begins with two.
    ///
    /// # Errors
    ///
    /// A connection that broke. The mail is not sent then.
    pub fn part(&mut self, bytes: &[u8]) -> Result<(), Fault> {
        self.line.write(bytes).map_err(|error| away(Step::Text, format!("{}{error}", Step::Text.words())))
    }

    /// The end of the text: from here on the mail is the server's.
    ///
    /// # Errors
    ///
    /// [`Fault::Refused`] when the server did not take it, [`Fault::Unknown`] when it did not say.
    pub fn end(mut self) -> Result<String, Fault> {
        let unknown = |why: String| Fault::Unknown { why };
        self.line.wait(Duration::from_secs(LAST_SECONDS)).map_err(|error| away(Step::Text, error.to_string()))?;
        self.line.write(b".\r\n").map_err(|error| unknown(error.to_string()))?;
        let (code, lines) = self.line.answer().map_err(unknown)?;
        let words = said(&lines);
        match code / 100 {
            2 => {
                self.line.quit();
                Ok(format!("{code} {words}").trim_end().to_string())
            }
            4 | 5 => Err(Fault::Refused { step: Step::Text, code, words }),
            _ => Err(unknown(format!("it answered {code} {words}"))),
        }
    }
}

/// Hands `text` to the mail server and gives its answer.
///
/// # Errors
///
/// The step that failed and what the server said, without the login and without the address of the visitor.
pub fn send(mail: &Mail, to: &str, text: &str, tls: Tls<'_>) -> Result<String, Fault> {
    let mut handing = Handing::open(mail, tls)?;
    handing.recipient(to)?;
    handing.text()?;
    // The body is base64, and no header starts with a dot, so no line needs a second one.
    handing.part(text.as_bytes())?;
    handing.end()
}

#[cfg(test)]
#[path = "mail_test.rs"]
mod tests;
