use super::*;
use crate::keys::Key;

const NOW: u64 = 1_797_933_600;

fn list(release: &Key, change: impl FnOnce(&mut NodeList)) -> (String, String) {
    let key = Key::generate().unwrap().public();
    let node = |digit: &str, port: u16| Node {
        id: digit.repeat(64),
        class: "linux-x86-64".into(),
        cores: 16,
        memory_mb: 65_536,
        key: key.clone(),
        addresses: vec![format!("203.0.113.7:{port}").parse().unwrap(), "[2001:db8::7]:7447".parse().unwrap()],
    };
    let mut list = NodeList {
        serial: 7,
        issued_at: NOW - 60,
        expires_at: NOW + 30 * 86_400,
        entry: key.clone(),
        ticket: key.clone(),
        nodes: vec![node("a", 7447), node("b", 7448)],
    };
    change(&mut list);
    let text = list.text();
    let signature = release.sign(DOMAIN_RELEASE, text.as_bytes(), NOW).unwrap();
    (text, signature)
}

#[test]
fn a_list_of_the_release_key_reads_back_and_one_of_another_key_does_not() {
    let release = Key::generate().unwrap();
    let (text, signature) = list(&release, |_| ());
    let read = NodeList::read(&text, &signature, &release.public(), 7, NOW).unwrap();
    assert_eq!((read.nodes.len(), read.text().as_str()), (2, text.as_str()));
    assert_eq!(read.node(&"b".repeat(64)).unwrap().addresses[0].port(), 7448);
    assert!(read.node(&"c".repeat(64)).is_none());
    let other = Key::generate().unwrap();
    assert!(NodeList::read(&text, &signature, &other.public(), 0, NOW).unwrap_err().contains("not signed"));
    // an address changed on the way
    let moved = text.replace("203.0.113.7:7448", "203.0.113.66:7448");
    assert!(NodeList::read(&moved, &signature, &release.public(), 0, NOW).is_err());
    // the same bytes signed for another purpose
    let elsewhere = release.sign("azci-hosted-placement-v1", text.as_bytes(), NOW).unwrap();
    assert!(NodeList::read(&text, &elsewhere, &release.public(), 0, NOW).is_err());
}

#[test]
fn an_older_list_and_one_that_has_ended_are_refused_although_they_are_signed() {
    let release = Key::generate().unwrap();
    let (text, signature) = list(&release, |_| ());
    let read = |floor, now| NodeList::read(&text, &signature, &release.public(), floor, now);
    assert!(read(8, NOW).unwrap_err().contains("older"));
    assert!(read(0, NOW + 30 * 86_400).unwrap_err().contains("ended"));
}

#[test]
fn a_signed_text_that_is_no_list_is_refused_and_never_a_crash() {
    let release = Key::generate().unwrap();
    let (good, _) = list(&release, |_| ());
    let mut bad = vec![
        String::new(),
        good.trim_end().to_string(),
        format!("{good}\n"),
        good.replace("serial 7", "serial 07"),
        good.replace("serial 7", "serial seven"),
        good.replace(" 16 ", " 0 "),
        good.replace(" 16 ", " 99999 "),
        good.replace("linux-x86-64", "Linux x86"),
        good.replace(" 203.0.113.7:7447", " host.example:7447"),
        good.replace("nodes 1", "nodes 2"),
        good.replace(&"b".repeat(64), &"a".repeat(64)),
        good.replace(&"b".repeat(64), "../../etc"),
    ];
    bad.push(list(&release, |l| l.expires_at = l.issued_at).0);
    bad.push(list(&release, |l| l.nodes[0].addresses.clear()).0);
    bad.push(list(&release, |l| {
        let one = l.nodes[0].clone();
        l.nodes = (0..=MAX_NODES).map(|n| Node { id: format!("{n:064x}"), ..one.clone() }).collect();
    }).0);
    for text in bad {
        let signature = release.sign(DOMAIN_RELEASE, text.as_bytes(), NOW).unwrap();
        assert!(NodeList::read(&text, &signature, &release.public(), 0, NOW).is_err(), "{}", &text[..text.len().min(80)]);
    }
    assert!(NodeList::read(&"x".repeat(MAX_LIST_BYTES + 1), "", &release.public(), 0, NOW).is_err());
}

#[test]
fn a_class_is_a_plain_word() {
    assert!(is_class("linux-x86-64") && is_class("linux-arm64"));
    for bad in ["", "x", "-linux", "linux-", "Linux", "linux x", "linux/x", &"a".repeat(41)] {
        assert!(!is_class(bad), "{bad}");
    }
}
