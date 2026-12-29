use std::io::{BufReader, Read};

use super::*;
use crate::{
    job::Password,
    outcome::{At, Part, Picture, Stop, Why},
    Text,
};

fn back<T: DeserializeOwned>(line: &[u8]) -> Result<T, Bad> {
    read(&mut &line[..], MOST_ANSWER)
}

fn run() -> Ask {
    let account = Account { user: "Administrator".to_string(), domain: None, password: Password::new("a \"quoted\" \\ one \u{e4}") };
    let job = Job::new("Get-Date", Some(Password::new("the next one")), 60).unwrap();
    Ask::Run { host: "server.example".to_string(), certificate: [7; 32], account, job, limits: Limits::default() }
}

#[test]
fn all_that_is_said_comes_back_as_it_was() {
    let asks = [
        Ask::Look { host: "198.51.100.7".to_string(), limits: Limits::default() }, run(), Ask::Bytes { at: 31, bytes: Bytes(vec![0, 1, 254, 255]) }, Ask::Time { at: u64::MAX }, Ask::Closed, Ask::Cancel,
    ];
    for ask in asks {
        let line = ask.line().unwrap();
        assert_eq!(line.iter().filter(|byte| **byte == b'\n').count(), 1, "one line");
        assert_eq!(back::<Ask>(&line).unwrap(), ask);
    }
    let picture = Picture::new(2, 1, vec![9; 8]).unwrap();
    let ends = [
        Then::Waits { until: 30_000 }, Then::Over(End::Ran(-1)),
        Then::Over(End::Stopped(Stop { at: At::Running, why: Why::Damaged(Part::Session), picture: Some(picture) })),
    ];
    for then in ends {
        let answer = Answer { send: Bytes(b"abc".to_vec()), events: vec![Event::Desktop, Event::Said(Text::of("hello"))], then };
        assert_eq!(back::<Answer>(&answer.line().unwrap()).unwrap(), answer);
    }
    assert_eq!(back::<Ready>(&Ready { lock: Lock::Held }.line().unwrap()).unwrap(), Ready { lock: Lock::Held });
}

#[test]
fn a_line_with_a_password_fits_without_growing() {
    let line = run().line().unwrap();
    assert!(line.capacity() >= MOST_ASK && line.len() < MOST_ASK);
    // the longest one: bytes of the server
    assert!(Ask::Bytes { at: u64::MAX, bytes: Bytes(vec![0; MOST_BYTES]) }.line().unwrap().len() < MOST_ASK);
}

#[test]
fn what_is_no_line_of_ours_is_an_answer_of_its_own() {
    for (line, bad) in [
        ("", Bad::Ended), ("{\"lock\":\"Held\"}", Bad::Ended), ("\n", Bad::Unknown), ("{\"lock\":\"Held\"\n", Bad::Unknown), ("{\"lock\":\"Open\"}\n", Bad::Unknown),
        ("{\"lock\":\"Held\",\"more\":1}\n", Bad::Unknown), ("{\"lock\":\"Held\"} {}\n", Bad::Unknown),
    ] {
        assert_eq!(back::<Ready>(line.as_bytes()), Err(bad), "{line:?}");
    }
    assert_eq!(back::<Ask>(b"{\"Bytes\":{\"at\":1,\"bytes\":\"!\"}}\n"), Err(Bad::Unknown));
    assert_eq!(back::<Ask>(b"{\"Bytes\":{\"at\":-1,\"bytes\":\"\"}}\n"), Err(Bad::Unknown));
    // nesting without end
    assert_eq!(back::<Answer>(&[b"[".repeat(1 << 20), b"\n".to_vec()].concat()), Err(Bad::Unknown));
}

/// Bytes without an end and without a line break.
struct Endless;

impl Read for Endless {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        buffer.fill(b'a');
        Ok(buffer.len())
    }
}

#[test]
fn a_line_without_an_end_is_too_long() {
    assert_eq!(read::<Ready>(&mut BufReader::new(Endless), 1000), Err(Bad::TooLong));
    // a line that has just the length that it may have
    let line = Ready { lock: Lock::NotBuilt }.line().unwrap();
    assert!(read::<Ready>(&mut &line[..], line.len() - 1).is_ok());
    assert_eq!(read::<Ready>(&mut &line[..], line.len() - 2), Err(Bad::TooLong));
}
