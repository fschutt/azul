use azlin_proto::placement::address::AzlinText;
use azlin_proto::placement::fixture;
use azlin_proto::placement::map::Rule;

use super::*;

/// Three servers, and the first and the third are seeds. The third has two addresses.
fn a_map() -> ClusterMap {
    let mut map = fixture::first("eu1", Rule::ONE_SERVER, 0);
    map.dcs.push(fixture::dc(1));
    for id in 1..=3 {
        map.servers.push(fixture::server(id, 1));
        map.disks.push(fixture::disk(id, id));
    }
    map.servers[2]
        .udp
        .push("[2001:db8::3]:12611".parse().unwrap());
    map.seeds = vec![1, 3];
    map
}

/// What the operator hands out is what the apps read: the same address, the same key and the same root key as in the map.
#[test]
fn each_line_leads_an_app_to_a_seed_of_the_map() {
    let map = a_map();
    let doc = doc_of(&map).unwrap();
    let read: Vec<StorageAddress> = doc
        .lines
        .iter()
        .map(|line| match AzlinText::read(&line.text) {
            Ok(AzlinText::Storage(address)) => address,
            other => panic!("{}: {other:?}", line.text),
        })
        .collect();
    let wanted = [
        (map.servers[0].udp[0], map.servers[0].link),
        (map.servers[2].udp[0], map.servers[2].link),
        (map.servers[2].udp[1], map.servers[2].link),
    ];
    let got: Vec<_> = read.iter().map(|a| (a.server(), a.key())).collect();
    assert_eq!(got, wanted);
    assert!(read.iter().all(|address| address.root() == map.root));
    assert_eq!(doc.fingerprint, fingerprint(&map.root));

    let records = SeedRecord::read_all(&doc.records);
    let got: Vec<_> = records.iter().map(|r| (r.server(), r.key())).collect();
    assert_eq!(got, wanted);
}

#[test]
fn a_map_without_a_seed_has_no_line() {
    let mut map = a_map();
    map.seeds.clear();
    let why = doc_of(&map).unwrap_err().to_string();
    assert!(why.contains("no server"), "{why}");
}

/// An app reads sixteen records of a name. Nine servers with two addresses have eighteen, and then every server still has one.
#[test]
fn a_name_gets_no_more_records_than_an_app_reads() {
    let mut map = fixture::first("eu1", Rule::ONE_SERVER, 0);
    map.dcs.push(fixture::dc(1));
    for id in 1..=9 {
        let mut server = fixture::server(id, 1);
        let second = format!("[2001:db8::{id}]:12611");
        server.udp.push(second.parse().unwrap());
        map.servers.push(server);
        map.disks.push(fixture::disk(id, id));
        map.seeds.push(id);
    }
    let doc = doc_of(&map).unwrap();
    assert_eq!(
        (doc.lines.len(), doc.records.len(), doc.without_record),
        (18, MOST_RECORDS, 2)
    );

    let read = SeedRecord::read_all(&doc.records);
    assert_eq!(read.len(), MOST_RECORDS);
    for server in &map.servers {
        assert!(
            read.iter().any(|one| one.key() == server.link),
            "{}",
            server.name
        );
    }
    let text = text_of(&doc);
    assert!(
        text.contains("there is none for 2 of the addresses above"),
        "{text}"
    );

    // Somebody added all eighteen. The two that are too many could hide two good ones.
    let mut found = doc.records.clone();
    let last = &map.servers[8];
    let too_many = SeedRecord::new(last.udp[1], last.link).unwrap().to_string();
    found.push(too_many.clone());
    let dns = compare("storage.example.org", &doc.records, &found);
    assert_eq!((dns.add, dns.remove), (vec![], vec![too_many]));

    // Two servers have fewer, and nobody hears a word about it.
    let few = doc_of(&a_map()).unwrap();
    assert_eq!(few.without_record, 0);
    assert!(!text_of(&few).contains("Apps read"));
}

/// A server was taken out of the cluster. A new device that finds it by the name gets an old list from it, with a good signature.
#[test]
fn a_record_of_a_server_that_is_gone_has_to_go() {
    let map = a_map();
    let wanted = doc_of(&map).unwrap().records;
    let mut before = map.clone();
    before.seeds = vec![2];
    let gone = doc_of(&before).unwrap().records;
    let of_others = "v=spf1 -all".to_string();
    let unreadable = "azlin1 s=203.0.113.7:12611 k=5xq7k".to_string();

    let found = [
        of_others.clone(),
        wanted[0].clone(),
        gone[0].clone(),
        unreadable.clone(),
    ];
    let dns = compare("storage.example.org", &wanted, &found);
    assert_eq!(dns.add, wanted[1..]);
    assert_eq!(dns.remove, [gone[0].clone(), unreadable]);
    assert!(!dns.are_right());

    let mut found = wanted.clone();
    found.push(of_others);
    assert!(compare("storage.example.org", &wanted, &found).are_right());
}

#[test]
fn the_text_says_what_to_add_and_what_to_remove() {
    let mut doc = doc_of(&a_map()).unwrap();
    let alone = text_of(&doc);
    assert!(alone.contains("run by Test"), "{alone}");
    assert!(alone.contains(&doc.fingerprint), "{alone}");
    assert!(alone.contains(&doc.lines[0].text), "{alone}");
    assert!(alone.contains("TXT records for a name:"), "{alone}");
    assert!(doc.is_right());

    let old = "azlin1 old".to_string();
    doc.dns = Some(compare("storage.example.org", &doc.records, &[old]));
    let text = text_of(&doc);
    assert!(
        text.contains("Add these TXT records at storage.example.org:"),
        "{text}"
    );
    assert!(
        text.contains("Remove these TXT records at storage.example.org:\n  azlin1 old\n"),
        "{text}"
    );
    assert!(!doc.is_right());

    doc.dns = Some(compare("storage.example.org", &doc.records, &doc.records));
    let text = text_of(&doc);
    assert!(text.contains("storage.example.org is right:"), "{text}");
    assert!(doc.is_right());
}

/// Resolvers write a record in quotes, and a long one in two pieces.
#[test]
fn a_record_is_read_without_its_quotes() {
    for data in [
        "azlin1 s=a k=b",
        "\"azlin1 s=a k=b\"",
        "\"azlin1 s=a\" \" k=b\"",
    ] {
        assert_eq!(unquoted(data), "azlin1 s=a k=b");
    }
}
