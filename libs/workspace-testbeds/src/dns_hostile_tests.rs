//! The DNS client of the app (`MicroDns`, on microdns 0.2) against a server that sends what a
//! broken or a hostile one could: packets written byte by byte here, one at a time, on a UDP port
//! of the loopback. The packet reader itself belongs to microdns (its tests are
//! `tests/robustness.rs` and `tests/resolver.rs` of that crate); these tests show what the app sees
//! of it: an error in the words of the seam, never a panic, never an address that was not in the
//! packet, and never a wait that does not end.

use std::{
    net::{SocketAddr, UdpSocket},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use azworkspace_core::dns::{DnsLookup, Kind, MicroDns};

use crate::dns_server::{DnsServer, Rdata, Zone};

/// The flags of an answer: response, recursion desired and available, no error.
const ANSWER: u16 = 0x8180;
/// The same with the bit that says the answer was cut.
const CUT: u16 = 0x8380;
/// The owner of a record when it is the name of the question: a pointer to byte 12.
const QUESTION_NAME: [u8; 2] = [0xC0, 0x0C];
/// The address in the records below.
const ADDRESS: [u8; 4] = [203, 0, 113, 7];
/// The words of an answer that cannot be read.
const MALFORMED: &str = "azworkspace-dns-answer-malformed";
/// The words of a question nobody answered.
const UNREACHABLE: &str = "azworkspace-dns-unreachable";

/// A UDP server on the loopback that answers each question with what `make` builds from it (or
/// with nothing). It stops when it is dropped.
struct Raw {
    address: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Raw {
    fn start(make: impl Fn(&[u8]) -> Option<Vec<u8>> + Send + 'static) -> Raw {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let address = socket.local_addr().unwrap();
        socket.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            while !flag.load(Ordering::Relaxed) {
                let Ok((size, from)) = socket.recv_from(&mut buffer) else { continue };
                if let Some(answer) = make(&buffer[..size]) {
                    let _ = socket.send_to(&answer, from);
                }
            }
        });
        Raw { address, stop, thread: Some(thread) }
    }

    /// The client of the app, asking only this server, one second for each attempt.
    fn dns(&self) -> MicroDns {
        MicroDns { timeout_secs: 1, ..MicroDns::with_servers(vec![self.address.to_string()]) }
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Where the question of a query ends: after its name, its type and its class.
fn question_end(query: &[u8]) -> usize {
    let mut at = 12;
    while at < query.len() && query[at] != 0 {
        at += usize::from(query[at]) + 1;
    }
    at + 5
}

/// An answer that repeats the id and the question of `query`, says it holds `count` records and
/// then holds `records` (which may be more or fewer, or cut).
fn answer(query: &[u8], flags: u16, count: u16, records: &[u8]) -> Vec<u8> {
    let end = question_end(query);
    let mut out = Vec::new();
    out.extend_from_slice(&query[0..2]);
    out.extend_from_slice(&flags.to_be_bytes());
    out.extend_from_slice(&[0, 1]);
    out.extend_from_slice(&count.to_be_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(&query[12..end]);
    out.extend_from_slice(records);
    out
}

/// One record: the owner as written (a name or a pointer), the type, the class IN, a TTL of 60
/// seconds and the data.
fn record(owner: &[u8], kind: u16, data: &[u8]) -> Vec<u8> {
    let mut out = owner.to_vec();
    out.extend_from_slice(&kind.to_be_bytes());
    out.extend_from_slice(&[0, 1, 0, 0, 0, 60]);
    out.extend_from_slice(&u16::try_from(data.len()).unwrap().to_be_bytes());
    out.extend_from_slice(data);
    out
}

/// A pointer to byte `at` of the packet.
fn pointer(at: usize) -> [u8; 2] {
    let at = u16::try_from(at).unwrap();
    (0xC000 | at).to_be_bytes()
}

/// An answer with one A record for the name asked.
fn plain_answer(query: &[u8]) -> Vec<u8> {
    answer(query, ANSWER, 1, &record(&QUESTION_NAME, 1, &ADDRESS))
}

/// Asks the server the question of every case below.
fn ask(dns: &MicroDns, kind: Kind) -> Result<Vec<String>, String> {
    dns.lookup("mail.example.org", kind).map_err(|words| words.key)
}

#[test]
fn the_raw_server_gives_a_plain_answer_that_is_read() {
    // The control of the tests below: without it a failure could be the fault of the server.
    let server = Raw::start(|query| Some(plain_answer(query)));
    assert_eq!(ask(&server.dns(), Kind::A), Ok(vec!["203.0.113.7".to_string()]));
}

/// An answer the packet reader cannot read, for the question it came with.
type Hostile = fn(&[u8]) -> Vec<u8>;

fn a_pointer_that_points_to_itself(query: &[u8]) -> Vec<u8> {
    let owner = pointer(question_end(query));
    answer(query, ANSWER, 1, &record(&owner, 1, &ADDRESS))
}

fn two_pointers_that_point_to_each_other(query: &[u8]) -> Vec<u8> {
    let at = question_end(query);
    let mut records = Vec::new();
    records.extend_from_slice(&pointer(at + 2));
    records.extend_from_slice(&pointer(at));
    records.extend_from_slice(&[0, 1, 0, 1, 0, 0, 0, 60, 0, 4]);
    records.extend_from_slice(&ADDRESS);
    answer(query, ANSWER, 1, &records)
}

fn a_length_that_runs_past_the_packet(query: &[u8]) -> Vec<u8> {
    let mut one = record(&QUESTION_NAME, 1, &ADDRESS);
    let end = one.len();
    one[end - 5] = 0xFF;
    answer(query, ANSWER, 1, &one)
}

fn a_txt_string_longer_than_its_record(query: &[u8]) -> Vec<u8> {
    // The string says ten bytes and the record holds two.
    answer(query, ANSWER, 1, &record(&QUESTION_NAME, 16, &[10, b'a', b'b']))
}

fn one_record_more_than_there_is(query: &[u8]) -> Vec<u8> {
    answer(query, ANSWER, 2, &record(&QUESTION_NAME, 1, &ADDRESS))
}

fn an_answer_cut_inside_the_owner_of_its_record(query: &[u8]) -> Vec<u8> {
    let whole = plain_answer(query);
    whole[..question_end(query) + 1].to_vec()
}

fn an_answer_cut_inside_the_data_of_its_record(query: &[u8]) -> Vec<u8> {
    let whole = plain_answer(query);
    whole[..whole.len() - 2].to_vec()
}

#[test]
fn a_hostile_answer_is_an_error_in_the_words_of_the_seam_and_no_address() {
    let cases: [(&str, Kind, Hostile); 7] = [
        ("a pointer that points to itself", Kind::A, a_pointer_that_points_to_itself),
        ("two pointers that point to each other", Kind::A, two_pointers_that_point_to_each_other),
        ("a length that runs past the packet", Kind::A, a_length_that_runs_past_the_packet),
        ("a TXT string longer than its record", Kind::Txt, a_txt_string_longer_than_its_record),
        ("one record more than there is", Kind::A, one_record_more_than_there_is),
        ("an answer cut inside an owner", Kind::A, an_answer_cut_inside_the_owner_of_its_record),
        ("an answer cut inside the data", Kind::A, an_answer_cut_inside_the_data_of_its_record),
    ];
    for (what, kind, make) in cases {
        let server = Raw::start(move |query| Some(make(query)));
        assert_eq!(ask(&server.dns(), kind), Err(MALFORMED.to_string()), "{what}");
    }
}

#[test]
fn a_name_in_the_data_may_be_a_pointer_to_the_name_of_the_question() {
    // MX data: the preference, then the name as a pointer to byte 12 (the name asked).
    let server = Raw::start(|query| {
        let data = [0, 10, 0xC0, 0x0C];
        Some(answer(query, ANSWER, 1, &record(&QUESTION_NAME, 15, &data)))
    });
    assert_eq!(ask(&server.dns(), Kind::Mx), Ok(vec!["10 mail.example.org".to_string()]));
}

#[test]
fn an_answer_to_another_question_is_no_answer() {
    // The id is right, the name is not: the first letter of the question is changed.
    let other_name = Raw::start(|query| {
        let mut packet = plain_answer(query);
        packet[13] ^= 1;
        Some(packet)
    });
    assert_eq!(ask(&other_name.dns(), Kind::A), Err(UNREACHABLE.to_string()), "another name");
    // The id and the name are right, the type is not: it says AAAA.
    let other_type = Raw::start(|query| {
        let mut packet = plain_answer(query);
        let end = question_end(query);
        packet[end - 4..end - 2].copy_from_slice(&28u16.to_be_bytes());
        Some(packet)
    });
    assert_eq!(ask(&other_type.dns(), Kind::A), Err(UNREACHABLE.to_string()), "another type");
}

#[test]
fn a_packet_shorter_than_its_header_is_no_answer() {
    let server = Raw::start(|query| Some(query[..5].to_vec()));
    assert_eq!(ask(&server.dns(), Kind::A), Err(UNREACHABLE.to_string()));
}

#[test]
fn a_cut_answer_whose_tcp_port_is_closed_is_an_error_and_not_a_hang() {
    // The server only has UDP: it says the answer was cut and nobody listens for the TCP question.
    let server = Raw::start(|query| Some(answer(query, CUT, 0, &[])));
    let started = Instant::now();
    let found = ask(&server.dns(), Kind::A);
    assert_eq!(found, Err(UNREACHABLE.to_string()), "nothing could be asked over TCP");
    assert!(started.elapsed() < Duration::from_secs(5), "the question ends, it does not wait for TCP");
}

#[test]
fn a_txt_record_behind_an_alias_comes_back_as_the_record_of_its_target() {
    // The zone answers a TXT question at the alias with the CNAME and then the TXT of the target.
    let zone = Zone::new(&["example.org"]);
    zone.add("selector.example.org", Rdata::Cname("keys.example.org".to_string()));
    zone.add_txt("keys.example.org", "v=DKIM1; k=rsa; p=QQ");
    let server = DnsServer::start(zone).unwrap();
    let dns = MicroDns { timeout_secs: 1, ..MicroDns::with_servers(vec![server.address().to_string()]) };
    let found = dns.lookup("selector.example.org", Kind::Txt).unwrap();
    assert_eq!(found, vec!["v=DKIM1; k=rsa; p=QQ"], "the alias itself is no text");
}
