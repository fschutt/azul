//! Gives one message to the mail server on this machine, as another mail server does it (SMTP, RFC 5321).
//!
//! ```text
//!                                    220 mail.example.org ready
//! EHLO probe.example.net             250 ...
//! MAIL FROM:<probe@example.net>      250 ...
//! RCPT TO:<anna@example.org>         250 ...
//! DATA                               354 ...
//! the message, and a line with a dot 250 ...
//! ```

use std::{
    io::{self, BufRead, BufReader, Read as _, Write as _},
    net::{Ipv4Addr, SocketAddr},
    time::Instant,
};

use super::link::{Link, Until};
use crate::mail::{Address, No};

/// Where the mail server takes mail from others.
pub fn door() -> SocketAddr {
    SocketAddr::from((Ipv4Addr::LOCALHOST, 25))
}

/// The answers of a whole conversation are a few hundred bytes.
const ANSWERS_MOST: u64 = 64 << 10;

/// What came of the message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandedIn {
    Taken,
    /// It said no, for now or for good.
    NotTaken,
    /// It got the whole message, and the connection ended before its answer.
    NotKnown,
    No(No),
}

/// `message` has lines that end with `\r\n`, and none of them begins with a dot.
pub fn hand_in(link: &Link, to: &Address, message: &str) -> HandedIn {
    let stream = match link.open() {
        Ok(stream) => stream,
        Err(no) => return HandedIn::No(no),
    };
    let mut answers = BufReader::new(Until { stream: &stream, end: Instant::now() + link.patience }.take(ANSWERS_MOST));
    let steps = [
        (String::new(), 220),
        ("EHLO probe.example.net\r\n".to_string(), 250),
        ("MAIL FROM:<probe@example.net>\r\n".to_string(), 250),
        // an address holds no `>` and no end of a line
        (format!("RCPT TO:<{to}>\r\n"), 250),
        ("DATA\r\n".to_string(), 354),
    ];
    for (line, code) in steps {
        match (&stream).write_all(line.as_bytes()).and_then(|()| answer(&mut answers)) {
            Ok(said) if said == code => {}
            Ok(_) => return HandedIn::NotTaken,
            Err(_) => return HandedIn::No(No::Answer),
        }
    }
    match (&stream).write_all(format!("{message}.\r\n").as_bytes()).and_then(|()| answer(&mut answers)) {
        Ok(250) => HandedIn::Taken,
        Ok(_) => HandedIn::NotTaken,
        Err(_) => HandedIn::NotKnown,
    }
}

/// The number of the next answer: `250-one line`, `250 the last line`.
fn answer(from: &mut dyn BufRead) -> io::Result<u16> {
    let bad = || io::Error::from(io::ErrorKind::InvalidData);
    loop {
        let mut line = Vec::new();
        from.read_until(b'\n', &mut line)?;
        let code = line.get(..3).filter(|code| line.ends_with(b"\n") && code.iter().all(u8::is_ascii_digit)).and_then(|code| std::str::from_utf8(code).ok()?.parse().ok()).ok_or_else(bad)?;
        match line[3] {
            b'-' => {}
            b' ' | b'\r' | b'\n' => return Ok(code),
            _ => return Err(bad()),
        }
    }
}

#[cfg(test)]
#[path = "hand_in_test.rs"]
mod hand_in_test;
