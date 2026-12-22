//! Only the servers that are named are asked; a file that names none leads to nobody.

use std::{net::UdpSocket, thread::JoinHandle, time::Instant};

use super::*;

fn txt(name: &str, servers: Vec<SocketAddr>, patience: Duration) -> Result<Vec<String>, NoAnswer> {
    ask(name, Kind::Txt, servers, patience).map(Answer::txt)
}

const PATIENCE: Duration = Duration::from_millis(300);

#[test]
fn a_file_that_names_no_server_leads_to_no_public_one() {
    for text in ["", "# nothing\n", "search example.org\noptions edns0\n", "nameserver nonsense\n"] {
        assert_eq!(servers_of(text), Vec::new(), "{text:?}");
    }
    assert_eq!(txt("shop.example", Vec::new(), PATIENCE), Err(NoAnswer));
    let named = servers_of("nameserver 192.0.2.1\nnameserver 192.0.2.2\nnameserver 192.0.2.3\n");
    assert_eq!(named.iter().map(|s| s.ip().to_string()).collect::<Vec<_>>(), ["192.0.2.1", "192.0.2.2"]);
}

/// A server on this computer that answers one question with `records` and `code`; it gives back the name it was asked.
fn server(records: &'static [&'static str], code: u8) -> (SocketAddr, JoinHandle<Vec<u8>>) {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let at = socket.local_addr().unwrap();
    let thread = std::thread::spawn(move || {
        let mut packet = [0u8; 1500];
        let (_, from) = socket.recv_from(&mut packet).unwrap();
        let end = 12 + packet[12..].iter().position(|b| *b == 0).unwrap() + 1 + 4;
        let question = packet[12..end].to_vec();
        let mut out = packet[..2].to_vec();
        out.extend_from_slice(&[0x81, 0x80 | code, 0, 1, 0, records.len() as u8, 0, 0, 0, 0]);
        out.extend_from_slice(&question);
        for record in records {
            out.extend_from_slice(&[0xc0, 0x0c, 0, 16, 0, 1, 0, 0, 0, 60, 0, record.len() as u8 + 1, record.len() as u8]);
            out.extend_from_slice(record.as_bytes());
        }
        socket.send_to(&out, from).unwrap();
        question
    });
    (at, thread)
}

#[test]
fn the_named_server_is_asked_and_its_answer_read() {
    let (at, asked) = server(&["v=DKIM1; p=abc"], 0);
    assert_eq!(txt("k._domainkey.shop.example", vec![at], Duration::from_secs(5)), Ok(vec![String::from("v=DKIM1; p=abc")]));
    assert!(asked.join().unwrap().windows(4).any(|w| w == b"shop"));
    // No such name is an answer; a server that fails is none.
    let (at, _asked) = server(&[], 3);
    assert_eq!(ask("shop.example", Kind::Mx, vec![at], Duration::from_secs(5)), Ok(Answer { exists: false, records: Vec::new() }));
    let (at, _asked) = server(&[], 0);
    assert_eq!(ask("shop.example", Kind::Mx, vec![at], Duration::from_secs(5)), Ok(Answer { exists: true, records: Vec::new() }));
    let (at, _asked) = server(&[], 2);
    assert_eq!(txt("shop.example", vec![at], Duration::from_secs(5)), Err(NoAnswer));
}

#[test]
fn a_server_that_is_silent_costs_its_patience_once() {
    let silent = UdpSocket::bind("127.0.0.1:0").unwrap();
    let start = Instant::now();
    assert_eq!(txt("shop.example", vec![silent.local_addr().unwrap()], PATIENCE), Err(NoAnswer));
    // Generous: a crowded computer may take its time, a second try of the default length would take longer.
    assert!(start.elapsed() < Duration::from_secs(3), "{:?}", start.elapsed());
}
