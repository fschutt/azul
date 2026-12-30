//! A mail server that hands a letter to another one, as strangers do it at port 25.

use std::{
    io::{BufRead as _, BufReader, Write as _},
    net::{TcpStream, ToSocketAddrs as _},
    time::Duration,
};

/// How long the other side may take for each answer. A mail server can look at a letter for a while.
const PATIENCE: Duration = Duration::from_secs(60);
/// The name with which this side greets.
const NAME: &str = "trial.example.net";

/// What became of a letter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Handed {
    Taken,
    /// What the other side said instead of yes.
    Refused(String),
}

struct Talk {
    stream: BufReader<TcpStream>,
}

impl Talk {
    /// Reads one answer, which can have several lines, and says whether it is a yes.
    fn answer(&mut self) -> Result<Handed, String> {
        let mut whole = String::new();
        loop {
            let mut line = String::new();
            let read = self.stream.read_line(&mut line).map_err(|error| format!("the mail server did not answer: {error}"))?;
            if read == 0 || whole.len() > 1 << 16 {
                return Err(format!("the mail server hung up after {whole:?}"));
            }
            whole.push_str(&line);
            // `250-SIZE 1000` goes on, `250 HELP` is the last line
            if line.as_bytes().get(3) != Some(&b'-') {
                break;
            }
        }
        Ok(if whole.starts_with(['2', '3']) { Handed::Taken } else { Handed::Refused(whole.trim().to_string()) })
    }

    fn say(&mut self, line: &str) -> Result<Handed, String> {
        self.stream.get_mut().write_all(format!("{line}\r\n").as_bytes()).map_err(|error| format!("the mail server took no more: {error}"))?;
        self.answer()
    }
}

/// The letter as it goes over the line: its lines end with CR LF, and a dot at the beginning of one is doubled (RFC 5321, 4.5.2).
fn lines(letter: &str) -> String {
    letter.lines().map(|line| format!("{}{line}\r\n", if line.starts_with('.') { "." } else { "" })).collect()
}

/// Hands `letter`, its headers and its text, to the mail server at port 25 of `host`.
///
/// # Errors
///
/// Nobody answers there, or it hung up in the middle.
pub fn hand_in(host: &str, from: &str, to: &str, letter: &str) -> Result<Handed, String> {
    hand_in_at((host, 25), from, to, letter)
}

fn hand_in_at(place: (&str, u16), from: &str, to: &str, letter: &str) -> Result<Handed, String> {
    let away = |error: std::io::Error| format!("port {} of {}: {error}", place.1, place.0);
    let address = place.to_socket_addrs().map_err(away)?.next().ok_or("the host has no address")?;
    let stream = TcpStream::connect_timeout(&address, PATIENCE).map_err(away)?;
    stream.set_read_timeout(Some(PATIENCE)).and_then(|()| stream.set_write_timeout(Some(PATIENCE))).map_err(away)?;
    let mut talk = Talk { stream: BufReader::new(stream) };
    let mut said = talk.answer()?;
    for line in [format!("EHLO {NAME}"), format!("MAIL FROM:<{from}>"), format!("RCPT TO:<{to}>"), "DATA".to_string(), format!("{}.", lines(letter))] {
        if said != Handed::Taken {
            return Ok(said);
        }
        said = talk.say(&line)?;
    }
    if said == Handed::Taken {
        // the letter is with the other side already, whatever it says to this
        match talk.say("QUIT") {
            Ok(_) | Err(_) => {}
        }
    }
    Ok(said)
}

#[cfg(test)]
#[path = "hand_in_test.rs"]
mod hand_in_test;
