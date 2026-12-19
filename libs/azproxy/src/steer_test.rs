use azul_storage::testing::TempDir;

use super::*;
use crate::{args, help, proxylist::Member};

fn parsed(words: &[&str]) -> Parsed {
    let words: Vec<String> = words.iter().map(|word| (*word).to_string()).collect();
    args::parse(help::find("install").unwrap(), &words).unwrap()
}

fn two() -> ProxyList {
    let member = |name: &str, byte: u8, addresses: &[&str]| Member { name: name.to_string(), id: azlin_sdt::text::hex(&[byte; 16]), addresses: addresses.iter().map(|address| address.parse().unwrap()).collect(), place: None };
    ProxyList { network: "main".to_string(), serial: 2, issued: 1_800_000_000, members: vec![member("fra1", 1, &["203.0.113.10", "2001:db8::10"]), member("sfo1", 2, &["198.51.100.7"])] }
}

#[test]
fn the_dns_name_is_a_host_name_with_a_dot() {
    assert_eq!(DnsAsk::read(&parsed(&["--ssh", "root@h", "--dns", "Main.Pages.Example.org."])).unwrap().name.as_deref(), Some("main.pages.example.org"));
    for bad in ["localhost", "a b.example.org", "-x.example.org"] {
        assert_eq!(DnsAsk::read(&parsed(&["--ssh", "root@h", "--dns", bad])).unwrap_err().exit, 64, "{bad}");
    }
    assert_eq!(DnsAsk::read(&parsed(&["--ssh", "root@h"])).unwrap(), DnsAsk::default());
}

#[test]
fn the_records_line_names_each_address_with_its_server() {
    assert_eq!(records_line("main.pages.example.org", &wanted(&two())), "DNS: main.pages.example.org has A 203.0.113.10 (fra1), AAAA 2001:db8::10 (fra1), A 198.51.100.7 (sfo1); not proxied, TTL 300\n");
    assert_eq!(records_line("x.example.org", &[]), "DNS: x.example.org has no address record: the network has no server with an address\n");
}

#[test]
fn the_name_is_kept_for_the_network_and_printed_after_each_change() {
    let dir = TempDir::new("azproxy-steer");
    let home = Home::new(dir.path().join("home"));
    let mut out = Vec::new();
    after_change(&home, "main", Some(&two()), &DnsAsk::default(), &mut out).unwrap();
    assert!(out.is_empty(), "no name, no line");
    after_change(&home, "main", Some(&two()), &DnsAsk { name: Some("main.pages.example.org".to_string()) }, &mut out).unwrap();
    assert!(String::from_utf8(out.clone()).unwrap().starts_with("DNS: main.pages.example.org has A 203.0.113.10"));
    assert_eq!(name_of(&home, "main").unwrap().as_deref(), Some("main.pages.example.org"));
    assert_eq!(name_of(&home, "other").unwrap(), None);
    out.clear();
    after_change(&home, "main", None, &DnsAsk::default(), &mut out).unwrap();
    assert!(String::from_utf8(out).unwrap().contains("has no address record"));
    std::fs::write(home.dir().join("dns").join("main"), "azproxy-dns 1\nname a b\n").unwrap();
    assert_eq!(name_of(&home, "main").unwrap_err().exit, 78);
}
