use std::{
    net::TcpListener,
    thread::{self, JoinHandle},
    time::Duration,
};

use azlin_known::Read;
use azlin_orders::server::sockets::OtherEnd;

use super::*;

const MAIL: u32 = 998;
const MESSAGE: &str = "Subject: one\r\n\r\nText.\r\n";

/// A mail server that gives these answers, one for each line, and keeps what it got. An empty answer closes the connection.
fn listens(answers: &'static [&'static str]) -> (SocketAddr, JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = listener.local_addr().unwrap();
    let got = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut lines = BufReader::new(&stream);
        let mut got = Vec::new();
        for (number, answer) in answers.iter().enumerate() {
            if number > 0 {
                let mut said = String::new();
                // the message is the fifth, and it ends with a dot
                while lines.read_line(&mut said).unwrap_or(0) > 0 && number == 5 && !said.ends_with("\r\n.\r\n") {}
                got.push(said);
            }
            if answer.is_empty() || (&stream).write_all(answer.as_bytes()).is_err() {
                break;
            }
        }
        got
    });
    (at, got)
}

fn give(answers: &'static [&'static str], owner: OtherEnd) -> (HandedIn, Vec<String>) {
    let (to, got) = listens(answers);
    let link = Link { to, user: MAIL, other_end: &|_, _| Read::Known(owner), patience: Duration::from_secs(5) };
    let anna = Address::try_from("anna@example.org".to_string()).unwrap();
    let came = hand_in(&link, &anna, MESSAGE);
    (came, got.join().unwrap())
}

#[test]
fn a_message_is_handed_in_line_by_line() {
    let (came, got) = give(&["220-mail\r\n220 ready\r\n", "250-SIZE\r\n250 HELP\r\n", "250 ok\r\n", "250 ok\r\n", "354 go\r\n", "250 queued\r\n"], OtherEnd::User(MAIL));
    assert_eq!(came, HandedIn::Taken);
    assert_eq!(got, ["EHLO probe.example.net\r\n", "MAIL FROM:<probe@example.net>\r\n", "RCPT TO:<anna@example.org>\r\n", "DATA\r\n", "Subject: one\r\n\r\nText.\r\n.\r\n"]);
}

#[test]
fn an_answer_is_a_yes_only_with_its_own_number() {
    for (answers, came) in [
        (&["554 go away\r\n"][..], HandedIn::NotTaken),
        (&["220 a\r\n", "250 a\r\n", "250 a\r\n", "451 later\r\n"], HandedIn::NotTaken),
        (&["220 a\r\n", "250 a\r\n", "250 a\r\n", "250 a\r\n", "354 a\r\n", "550 it is spam\r\n"], HandedIn::NotTaken),
        // the whole message is there, and nobody says what became of it
        (&["220 a\r\n", "250 a\r\n", "250 a\r\n", "250 a\r\n", "354 a\r\n", ""], HandedIn::NotKnown),
        (&["220 a\r\n", ""], HandedIn::No(No::Answer)),
        (&["SSH-2.0-x\r\n"], HandedIn::No(No::Answer)),
        (&["+20 a\r\n"], HandedIn::No(No::Answer)),
        (&["2\r\n"], HandedIn::No(No::Answer)),
        (&["2201 a\r\n"], HandedIn::No(No::Answer)),
    ] {
        assert_eq!(give(answers, OtherEnd::User(MAIL)).0, came, "{answers:?}");
    }
}

#[test]
fn another_program_at_the_port_gets_nothing() {
    let (came, got) = give(&["220 a\r\n", "250 a\r\n"], OtherEnd::User(1000));
    assert_eq!((came, got), (HandedIn::No(No::OtherProgram), vec![String::new()]));
}
