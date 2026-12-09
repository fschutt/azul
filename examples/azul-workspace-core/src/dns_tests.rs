//! The DNS reader: answer packets built by hand, including the ones a hostile or broken server
//! could send. No network (a local TCP listener stands in for a server that cuts its answers).

use std::{
    io::{Read, Write},
    net::TcpListener,
    time::Duration,
};

use crate::{
    dns::{self, decode, normalize_name, DnsLookup, Kind, StaticDns},
    limits::Limits,
};

/// The name in wire form.
fn name_bytes(name: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for label in name.split('.') {
        out.push(u8::try_from(label.len()).unwrap());
        out.extend_from_slice(label.as_bytes());
    }
    out.push(0);
    out
}

/// One resource record: the owner as written (a name or a pointer), the type, the data.
struct Rr {
    owner: Vec<u8>,
    kind: u16,
    data: Vec<u8>,
}

fn rr(owner: &str, kind: u16, data: Vec<u8>) -> Rr {
    Rr { owner: name_bytes(owner), kind, data }
}

/// An answer packet for the question `qname` / `qtype`.
fn packet_with(rcode: u8, truncated: bool, qname: &str, qtype: u16, answers: &[Rr]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&1u16.to_be_bytes());
    let mut flags: u16 = 0x8180 | u16::from(rcode);
    if truncated {
        flags |= 0x0200;
    }
    out.extend_from_slice(&flags.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&u16::try_from(answers.len()).unwrap().to_be_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(&name_bytes(qname));
    out.extend_from_slice(&qtype.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    for answer in answers {
        out.extend_from_slice(&answer.owner);
        out.extend_from_slice(&answer.kind.to_be_bytes());
        out.extend_from_slice(&1u16.to_be_bytes());
        out.extend_from_slice(&60u32.to_be_bytes());
        out.extend_from_slice(&u16::try_from(answer.data.len()).unwrap().to_be_bytes());
        out.extend_from_slice(&answer.data);
    }
    out
}

fn packet(qname: &str, qtype: u16, answers: &[Rr]) -> Vec<u8> {
    packet_with(0, false, qname, qtype, answers)
}

/// TXT data from strings (each at most 255 bytes).
fn txt(strings: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    for s in strings {
        out.push(u8::try_from(s.len()).unwrap());
        out.extend_from_slice(s.as_bytes());
    }
    out
}

fn limits() -> Limits {
    Limits::default()
}

#[test]
fn an_a_record_is_read_as_an_address() {
    let p = packet("mail.example.org", 1, &[rr("mail.example.org", 1, vec![203, 0, 113, 7])]);
    let got = decode(&p, Kind::A, Some("mail.example.org"), &limits()).unwrap();
    assert_eq!(got.records, vec!["203.0.113.7"]);
    assert!(!got.truncated && !got.nxdomain);
}

#[test]
fn an_aaaa_record_is_read_as_an_address() {
    let mut octets = vec![0x20, 0x01, 0x0d, 0xb8];
    octets.extend_from_slice(&[0; 11]);
    octets.push(1);
    let p = packet("example.org", 28, &[rr("example.org", 28, octets)]);
    let got = decode(&p, Kind::Aaaa, Some("example.org"), &limits()).unwrap();
    assert_eq!(got.records, vec!["2001:db8::1"]);
}

#[test]
fn the_strings_of_a_txt_record_are_joined() {
    let p = packet("sel._domainkey.example.org", 16, &[rr("sel._domainkey.example.org", 16, txt(&["v=DKIM1; k=rsa; ", "p=ABCD"]))]);
    let got = decode(&p, Kind::Txt, Some("sel._domainkey.example.org"), &limits()).unwrap();
    assert_eq!(got.records, vec!["v=DKIM1; k=rsa; p=ABCD"]);
}

#[test]
fn an_mx_record_is_read_with_its_preference() {
    let mut data = 10u16.to_be_bytes().to_vec();
    data.extend_from_slice(&name_bytes("Mail.Example.org"));
    let p = packet("example.org", 15, &[rr("example.org", 15, data)]);
    let got = decode(&p, Kind::Mx, Some("example.org"), &limits()).unwrap();
    assert_eq!(got.records, vec!["10 mail.example.org"]);
}

#[test]
fn a_cname_in_front_of_the_txt_record_is_skipped_when_the_txt_record_is_asked() {
    // GoDaddy: _domainconnect.<zone> is a CNAME to a name that holds the TXT record.
    let answers = [
        rr("_domainconnect.example.org", 5, name_bytes("_domainconnect.gd.domaincontrol.com")),
        rr("_domainconnect.gd.domaincontrol.com", 16, txt(&["domainconnect.api.godaddy.com"])),
    ];
    let p = packet("_domainconnect.example.org", 16, &answers);
    let got = decode(&p, Kind::Txt, Some("_domainconnect.example.org"), &limits()).unwrap();
    assert_eq!(got.records, vec!["domainconnect.api.godaddy.com"]);
    let cname = decode(&p, Kind::Cname, Some("_domainconnect.example.org"), &limits()).unwrap();
    assert_eq!(cname.records, vec!["_domainconnect.gd.domaincontrol.com"]);
}

#[test]
fn names_that_use_compression_pointers_are_followed() {
    // The question's name starts at byte 12; the owner and the NS data point into it.
    let mut p = packet("example.org", 2, &[]);
    let ns_data = [3, b'n', b's', b'1', 0xC0, 12];
    p[6..8].copy_from_slice(&1u16.to_be_bytes());
    p.extend_from_slice(&[0xC0, 12]);
    p.extend_from_slice(&2u16.to_be_bytes());
    p.extend_from_slice(&1u16.to_be_bytes());
    p.extend_from_slice(&60u32.to_be_bytes());
    p.extend_from_slice(&u16::try_from(ns_data.len()).unwrap().to_be_bytes());
    p.extend_from_slice(&ns_data);
    let got = decode(&p, Kind::Ns, Some("example.org"), &limits()).unwrap();
    assert_eq!(got.records, vec!["ns1.example.org"]);
}

#[test]
fn a_pointer_that_points_to_itself_is_an_error_and_ends() {
    let mut p = packet("example.org", 16, &[]);
    p[6..8].copy_from_slice(&1u16.to_be_bytes());
    let here = u16::try_from(p.len()).unwrap();
    p.extend_from_slice(&(0xC000 | here).to_be_bytes());
    p.extend_from_slice(&16u16.to_be_bytes());
    p.extend_from_slice(&1u16.to_be_bytes());
    p.extend_from_slice(&60u32.to_be_bytes());
    p.extend_from_slice(&0u16.to_be_bytes());
    let got = decode(&p, Kind::Txt, Some("example.org"), &limits());
    assert_eq!(got.unwrap_err().key, "azworkspace-dns-answer-malformed");
}

#[test]
fn two_pointers_that_point_to_each_other_end_too() {
    let mut p = packet("example.org", 16, &[]);
    p[6..8].copy_from_slice(&1u16.to_be_bytes());
    let first = u16::try_from(p.len()).unwrap();
    p.extend_from_slice(&(0xC000 | (first + 2)).to_be_bytes());
    p.extend_from_slice(&(0xC000 | first).to_be_bytes());
    let got = decode(&p, Kind::Txt, Some("example.org"), &limits());
    assert!(got.is_err());
}

#[test]
fn a_length_that_runs_past_the_packet_is_an_error() {
    let mut p = packet("example.org", 16, &[rr("example.org", 16, txt(&["v=spf1 mx"]))]);
    let cut = p.len() - 4;
    p.truncate(cut);
    assert!(decode(&p, Kind::Txt, Some("example.org"), &limits()).is_err());
}

#[test]
fn a_txt_string_longer_than_its_record_is_an_error() {
    let p = packet("example.org", 16, &[rr("example.org", 16, vec![50, b'a', b'b'])]);
    assert!(decode(&p, Kind::Txt, Some("example.org"), &limits()).is_err());
}

#[test]
fn a_packet_shorter_than_its_header_is_an_error() {
    for len in 0..12 {
        assert!(decode(&vec![0u8; len], Kind::A, None, &limits()).is_err(), "{len} bytes");
    }
}

#[test]
fn every_prefix_of_an_answer_is_read_without_a_panic() {
    let answers = [
        rr("example.org", 5, name_bytes("x.example.org")),
        rr("example.org", 16, txt(&["v=spf1 mx -all"])),
        rr("example.org", 1, vec![1, 2, 3, 4]),
    ];
    let whole = packet("example.org", 16, &answers);
    for cut in 0..whole.len() {
        let _ = decode(&whole[..cut], Kind::Txt, Some("example.org"), &limits());
    }
}

#[test]
fn no_such_name_is_an_empty_answer_and_a_server_failure_is_an_error() {
    let missing = packet_with(3, false, "nothing.example.org", 1, &[]);
    let got = decode(&missing, Kind::A, Some("nothing.example.org"), &limits()).unwrap();
    assert!(got.records.is_empty() && got.nxdomain);
    let failed = packet_with(2, false, "example.org", 1, &[]);
    let error = decode(&failed, Kind::A, Some("example.org"), &limits()).unwrap_err();
    assert_eq!(error.key, "azworkspace-dns-server-error");
    assert_eq!(error.get("code"), Some("2"));
}

#[test]
fn the_cut_bit_is_reported() {
    let p = packet_with(0, true, "example.org", 16, &[]);
    assert!(decode(&p, Kind::Txt, Some("example.org"), &limits()).unwrap().truncated);
}

#[test]
fn an_answer_to_another_question_is_refused() {
    let p = packet("other.example.org", 1, &[rr("other.example.org", 1, vec![1, 2, 3, 4])]);
    let got = decode(&p, Kind::A, Some("mail.example.org"), &limits());
    assert_eq!(got.unwrap_err().key, "azworkspace-dns-answer-malformed");
}

#[test]
fn an_answer_with_many_records_is_cut_at_the_cap() {
    let many: Vec<Rr> = (0..10u8).map(|n| rr("example.org", 1, vec![10, 0, 0, n])).collect();
    let p = packet("example.org", 1, &many);
    let small = Limits { dns_records_per_answer: 3, ..Limits::default() };
    let got = decode(&p, Kind::A, Some("example.org"), &small).unwrap();
    assert_eq!(got.records.len(), 3);
}

#[test]
fn a_txt_record_over_the_cap_is_cut() {
    let long = "a".repeat(250);
    let p = packet("example.org", 16, &[rr("example.org", 16, txt(&[&long, &long, &long, &long]))]);
    let small = Limits { dns_txt_bytes: 300, ..Limits::default() };
    let got = decode(&p, Kind::Txt, Some("example.org"), &small).unwrap();
    assert_eq!(got.records[0].len(), 300);
}

#[test]
fn a_name_is_normalized_and_a_bad_one_is_refused() {
    let l = limits();
    assert_eq!(normalize_name(" Example.ORG. ", &l).unwrap(), "example.org");
    assert_eq!(normalize_name("_dmarc.example.org", &l).unwrap(), "_dmarc.example.org");
    let long_label = "a".repeat(64);
    let long_name = format!("{}org", "a.".repeat(130));
    for bad in ["", "   ", "a..b", "exa mple.org", "ex/ample.org", "ünï.example.org", long_label.as_str(), long_name.as_str()] {
        let error = normalize_name(bad, &l).unwrap_err();
        assert_eq!(error.key, "azworkspace-dns-name-invalid", "{bad:?}");
    }
}

#[test]
fn a_name_over_the_cap_is_refused_and_the_cap_can_be_raised() {
    let name = format!("{}.example.org", "a".repeat(60));
    let tight = Limits { domain_chars: 40, ..Limits::default() };
    assert!(normalize_name(&name, &tight).is_err());
    assert!(normalize_name(&name, &Limits::default()).is_ok());
}

#[test]
fn an_answer_over_tcp_comes_back_whole() {
    let query = microdns::build_dns_query("example.org", 16).unwrap();
    let answer = packet("example.org", 16, &[rr("example.org", 16, txt(&["v=spf1 mx -all"]))]);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let served = answer.clone();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut size = [0u8; 2];
        stream.read_exact(&mut size).unwrap();
        let mut asked = vec![0u8; usize::from(u16::from_be_bytes(size))];
        stream.read_exact(&mut asked).unwrap();
        stream.write_all(&u16::try_from(served.len()).unwrap().to_be_bytes()).unwrap();
        stream.write_all(&served).unwrap();
        asked
    });
    let got = dns::tcp_exchange(address, &query, Duration::from_secs(5)).unwrap();
    assert_eq!(got, answer);
    assert_eq!(server.join().unwrap(), query);
    let decoded = decode(&got, Kind::Txt, Some("example.org"), &limits()).unwrap();
    assert_eq!(decoded.records, vec!["v=spf1 mx -all"]);
}

#[test]
fn a_tcp_server_that_is_not_there_is_an_error_not_a_hang() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let error = dns::tcp_exchange(address, &[0u8; 12], Duration::from_millis(500)).unwrap_err();
    assert_eq!(error.key, "azworkspace-dns-unreachable");
}

#[test]
fn the_stand_in_resolver_answers_what_was_written_down() {
    let mut dns = StaticDns::new().with("Example.org.", Kind::Ns, &["ns1.example.net"]);
    assert_eq!(dns.lookup("example.org", Kind::Ns).unwrap(), vec!["ns1.example.net"]);
    assert!(dns.lookup("example.org", Kind::Txt).unwrap().is_empty());
    assert_eq!(dns.lookup("bad name", Kind::A).unwrap_err().key, "azworkspace-dns-name-invalid");
    dns.down = true;
    assert_eq!(dns.lookup("example.org", Kind::Ns).unwrap_err().key, "azworkspace-dns-unreachable");
}

#[test]
fn a_kind_has_its_wire_number_and_its_zone_file_name() {
    let table = [
        (Kind::A, 1, "A"),
        (Kind::Ns, 2, "NS"),
        (Kind::Cname, 5, "CNAME"),
        (Kind::Ptr, 12, "PTR"),
        (Kind::Mx, 15, "MX"),
        (Kind::Txt, 16, "TXT"),
        (Kind::Aaaa, 28, "AAAA"),
    ];
    for (kind, code, label) in table {
        assert_eq!((kind.code(), kind.label()), (code, label));
    }
}
