//! The mail with a sign-in link, handed to the mail server that the owner named: the submission of RFC 6409 with TLS. TLS is not optional:
//! a server that offers no STARTTLS gets neither the login nor the mail. Only a server on this computer (a test bed) is spoken to in plain.

use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    sync::Arc,
    time::Duration,
};

use azlin_sdt::text::base64_std;
use rustls::{pki_types::ServerName, ClientConfig, ClientConnection, StreamOwned};

use super::{access::Mail, words::Words};

/// The seconds a connection and each answer may take.
const SECONDS: u64 = 15;
/// The longest answer line of a server.
const MOST_LINE: u64 = 2_000;
/// The most lines of one answer.
const MOST_LINES: usize = 60;

enum Line {
    Plain(BufReader<TcpStream>),
    Tls(Box<BufReader<StreamOwned<ClientConnection, TcpStream>>>),
}

impl Line {
    fn write(&mut self, text: &str) -> io::Result<()> {
        match self {
            Line::Plain(stream) => stream.get_mut().write_all(text.as_bytes()),
            Line::Tls(stream) => {
                stream.get_mut().write_all(text.as_bytes())?;
                stream.get_mut().flush()
            }
        }
    }

    fn read(&mut self) -> io::Result<String> {
        let mut line = String::new();
        let read = match self {
            Line::Plain(stream) => stream.by_ref().take(MOST_LINE).read_line(&mut line)?,
            Line::Tls(stream) => stream.by_ref().take(MOST_LINE).read_line(&mut line)?,
        };
        if read == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(line.trim_end().to_string())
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

    /// Sends one command and wants an answer of the class of `want` (2 or 3). `what` names the step; the command is never in an error.
    fn step(&mut self, what: &str, command: &str, want: u16) -> Result<Vec<String>, String> {
        self.write(&format!("{command}\r\n")).map_err(|error| format!("{what}: {error}"))?;
        let (code, lines) = self.answer()?;
        if code / 100 == want {
            Ok(lines)
        } else {
            Err(format!("{what}: the mail server answered {code} {}", azlin_sdt::text::plain_words(lines.first().map_or("", String::as_str), 120)))
        }
    }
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

/// Connects to the mail server, with TLS and the login.
fn connected(mail: &Mail, tls: Tls<'_>) -> Result<Line, String> {
    let time = Duration::from_secs(SECONDS);
    let here = matches!(mail.host.as_str(), "127.0.0.1" | "localhost");
    let address = (mail.host.as_str(), mail.port).to_socket_addrs().ok().and_then(|mut all| all.next()).ok_or_else(|| format!("{} has no address", mail.host))?;
    let stream = TcpStream::connect_timeout(&address, time).map_err(|error| format!("{}: {error}", mail.host))?;
    let _ = stream.set_read_timeout(Some(time));
    let _ = stream.set_write_timeout(Some(time));
    let mut line = if mail.implicit_tls { secured(stream, &mail.host, tls()?)? } else { Line::Plain(BufReader::new(stream)) };
    let (code, _) = line.answer()?;
    if code != 220 {
        return Err(format!("the mail server answered {code}"));
    }
    let hello = format!("EHLO {}", mail.from.split_once('@').map_or("localhost", |(_, domain)| domain));
    let mut offers = line.step("EHLO", &hello, 2)?;
    if !mail.implicit_tls {
        if offers.iter().any(|offer| offer.eq_ignore_ascii_case("STARTTLS")) {
            line.step("STARTTLS", "STARTTLS", 2)?;
            let Line::Plain(plain) = line else { return Err("TLS is on already".to_string()) };
            // Bytes that came before the handshake are not from the server we are about to trust.
            if !plain.buffer().is_empty() {
                return Err("the mail server sent text before the TLS handshake".to_string());
            }
            line = secured(plain.into_inner(), &mail.host, tls()?)?;
            offers = line.step("EHLO", &hello, 2)?;
        } else if !here {
            return Err("the mail server offers no STARTTLS".to_string());
        }
    }
    if let (Some(user), Some(password)) = (&mail.user, &mail.password) {
        let login = offers.iter().any(|offer| offer.to_ascii_uppercase().starts_with("AUTH") && offer.to_ascii_uppercase().contains("PLAIN"));
        if login {
            let word = zeroize::Zeroizing::new(base64_std(format!("\0{user}\0{}", password.as_str()).as_bytes()));
            line.step("the login", &format!("AUTH PLAIN {}", *word), 2)?;
        } else {
            line.step("the login", "AUTH LOGIN", 3)?;
            line.step("the login", &base64_std(user.as_bytes()), 3)?;
            line.step("the login", &base64_std(password.as_bytes()), 2)?;
        }
    }
    Ok(line)
}

/// Whether the mail server takes the login of the settings. Nothing is sent.
///
/// # Errors
///
/// The step that failed and what the server said, without the login.
pub fn probe(mail: &Mail, tls: Tls<'_>) -> Result<(), String> {
    let mut line = connected(mail, tls)?;
    let _ = line.write("QUIT\r\n");
    Ok(())
}

/// Hands `text` to the mail server.
///
/// # Errors
///
/// The step that failed and what the server said, without the login and without the address of the visitor.
pub fn send(mail: &Mail, to: &str, text: &str, tls: Tls<'_>) -> Result<(), String> {
    let mut line = connected(mail, tls)?;
    line.step("the sender", &format!("MAIL FROM:<{}>", mail.from), 2)?;
    line.step("the recipient", &format!("RCPT TO:<{to}>"), 2)?;
    line.step("the text", "DATA", 3)?;
    // The body is base64, and no header starts with a dot, so no line needs a second one.
    line.step("the text", &format!("{text}."), 2)?;
    let _ = line.write("QUIT\r\n");
    Ok(())
}

#[cfg(test)]
#[path = "mail_test.rs"]
mod tests;
