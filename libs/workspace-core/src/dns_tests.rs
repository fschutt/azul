//! The DNS adapter: names, the stand-in resolver, and the mapping of what microdns answers to the
//! values and words of the seam. The packet reader is microdns 0.2's own now; its answers over a
//! real socket are tested in `azlin-workspace-testbeds` against the test DNS server.

use microdns::{Error, RecordType};

use crate::{
    dns::{cut_text, error_words, record_type, normalize_name, DnsLookup, Kind, MicroDns, StaticDns},
    limits::Limits,
};


fn limits() -> Limits {
    Limits::default()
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


#[test]
fn every_kind_has_its_type_in_microdns() {
    let table = [
        (Kind::A, RecordType::A),
        (Kind::Aaaa, RecordType::AAAA),
        (Kind::Ns, RecordType::NS),
        (Kind::Cname, RecordType::CNAME),
        (Kind::Ptr, RecordType::PTR),
        (Kind::Mx, RecordType::MX),
        (Kind::Txt, RecordType::TXT),
    ];
    for (kind, wanted) in table {
        assert_eq!(record_type(kind), wanted);
        assert_eq!(record_type(kind).code(), kind.code());
    }
}

#[test]
fn text_is_cut_at_a_character_boundary() {
    assert_eq!(cut_text("abcdef", 3), "abc");
    assert_eq!(cut_text("abc", 10), "abc");
    // "ä" is two bytes: a cut inside it goes back to the byte before.
    assert_eq!(cut_text("aä", 2), "a");
    assert_eq!(cut_text("aä", 3), "aä");
    assert_eq!(cut_text("ä", 0), "");
}

#[test]
fn an_error_of_microdns_becomes_its_words() {
    let servers = "1.1.1.1, 9.9.9.9";
    let key = |error: Error| error_words(&error, "example.org", servers).key;
    assert_eq!(key(Error::Timeout), "azworkspace-dns-unreachable");
    assert_eq!(key(Error::NoServers), "azworkspace-dns-unreachable");
    assert_eq!(key(Error::Io(std::io::Error::from(std::io::ErrorKind::ConnectionRefused))), "azworkspace-dns-unreachable");
    assert_eq!(key(Error::MalformedPacket), "azworkspace-dns-answer-malformed");
    assert_eq!(key(Error::Mismatch), "azworkspace-dns-answer-malformed");
    assert_eq!(key(Error::CnameLoop), "azworkspace-dns-answer-malformed");
    assert_eq!(key(Error::CnameChainTooLong), "azworkspace-dns-answer-malformed");
    assert_eq!(key(Error::ServFail), "azworkspace-dns-server-error");
    assert_eq!(key(Error::ServerError(5)), "azworkspace-dns-server-error");
    assert_eq!(key(Error::Truncated), "azworkspace-dns-truncated");
    assert_eq!(key(Error::InvalidName), "azworkspace-dns-name-invalid");
}

#[test]
fn a_missing_name_is_not_an_error_of_the_seam() {
    // `lookup` turns exactly these two into an empty answer; every other error stays an error.
    assert!(Error::NxDomain.is_missing());
    assert!(Error::NoRecordsFound.is_missing());
    assert!(!Error::ServFail.is_missing());
    assert!(!Error::Timeout.is_missing());
}

#[test]
fn servers_that_are_no_address_are_left_out_and_a_port_is_kept() {
    let dns = MicroDns::with_servers(vec!["1.1.1.1".into(), "127.0.0.1:5353".into(), "not an address".into(), "[::1]".into()]);
    let ports: Vec<u16> = dns.addresses().iter().map(|a| a.port()).collect();
    assert_eq!(ports, vec![53, 5353, 53]);
}

#[test]
fn no_usable_server_is_no_answer() {
    let dns = MicroDns::with_servers(vec!["nonsense".into()]);
    let error = dns.lookup("example.org", Kind::Txt).unwrap_err();
    assert_eq!(error.key, "azworkspace-dns-unreachable");
    let bad = dns.lookup("exa mple.org", Kind::Txt).unwrap_err();
    assert_eq!(bad.key, "azworkspace-dns-name-invalid");
}
