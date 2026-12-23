use azul_crypto::rng::OsRng;

use super::*;
use crate::help::{id, keys, list, server, signed, NOW};

fn full() -> List {
    let mut second = server("sfo1", id(2));
    second.addresses = vec!["198.51.100.7:443".parse().unwrap(), "[2001:db8::10]:443".parse().unwrap()];
    second.note = "place 37.77,-122.41 San Francisco | west".to_string();
    let mut third = server("ams.2", id(3));
    third.addresses.clear();
    List { before: vec![[0x11; 48], [0x22; 48]], ..list(4, &[server("fra1", id(1)), second, third]) }
}

#[test]
fn a_signed_list_reads_back_as_it_was() {
    let (public, secret) = keys();
    let signed = signed(full(), &secret);
    assert!(signed.text().starts_with("azlin-servers 1\nnetwork main\nserial 4\nissued 1800000000\nbefore 1111"), "{}", signed.text());
    let read = Signed::open(signed.text(), &public).unwrap();
    assert_eq!(read, signed);
    assert_eq!(read.list(), &full());
    assert_eq!(said_serial(signed.text()), Some(4));
    assert_eq!(read.list().server(&id(2)).unwrap().addresses.len(), 2);
    assert!(read.list().server(&id(9)).is_none());
}

#[test]
fn a_list_that_was_changed_or_cut_is_refused() {
    let (public, secret) = keys();
    let text = signed(full(), &secret).text().to_string();
    let bytes = text.as_bytes();
    let body = text.rfind("sig ").unwrap();
    // Every byte of the body, and some of the long signature.
    for at in (0..body).chain((body..bytes.len()).step_by(97)) {
        let mut changed = bytes.to_vec();
        changed[at] ^= 1;
        if let Ok(changed) = String::from_utf8(changed) {
            assert!(Signed::open(&changed, &public).is_err(), "byte {at} was changed");
        }
    }
    for at in (0..text.len()).step_by(61).chain([text.len() - 1]) {
        assert!(Signed::open(&text[..at], &public).is_err(), "cut at {at}");
    }
    let more = format!("{text}server zzz {} 203.0.113.66:443\n", id(7));
    assert!(Signed::open(&more, &public).is_err());
    assert_eq!(Signed::open(&text, &keys().0), Err(Refused::NotSigned));
}

#[test]
fn a_list_that_the_owner_signed_but_no_list_should_look_like_is_refused() {
    let (public, secret) = keys();
    let good = full().body();
    let first = format!("server fra1 {} 203.0.113.10:443\n", id(1));
    let name = |name: &str| name.to_string();
    let bad = [
        (good.replace("serial 4", "serial 04"), Wrong::OtherWriting),
        (good.replace("serial 4", "serial +4"), Wrong::OtherWriting),
        (good.replace("serial 4", "serial 4 "), Wrong::NoNumber("serial")),
        (good.replace("network main\n", ""), Wrong::NoLine("network")),
        (good.replace("before 1111", "before  1111"), Wrong::NoDigest),
        (good.replace("before 1111", "beforex 1111"), Wrong::OtherWriting),
        (good.replace("before 1111", "before 111"), Wrong::NoDigest),
        (good.replace("before", &format!("before{}", format!(" {}", "33".repeat(48)).repeat(7))), Wrong::ManyBefore),
        (good.replace("network main", "network ../main"), Wrong::NetworkName(name("../main"))),
        (good.replace("azlin-servers 1", "azlin-servers 2"), Wrong::Header),
        (good.replace('\n', "\r\n"), Wrong::OtherWriting),
        (good.replace(&first, &format!("{first}{first}")), Wrong::Order),
        (good.replace("server fra1", "server fra1 "), Wrong::ServerId(name("fra1"))),
        (good.replace("203.0.113.10:443", "203.0.113.10"), Wrong::Address { server: name("fra1"), address: name("203.0.113.10") }),
        (good.replace("203.0.113.10:443", "203.0.113.10:0443"), Wrong::OtherWriting),
        (good.replace(&id(1).to_string(), &id(1).to_string().to_uppercase().replace("01", "0A")), Wrong::ServerId(name("fra1"))),
        (good.replace(&id(1).to_string(), &id(2).to_string()), Wrong::SameId(name("fra1"), name("sfo1"))),
        (good.replace("server fra1", "server zzz"), Wrong::Order),
        (good.replace(" | place", " |  place"), Wrong::Note(name("sfo1"))),
        (format!("{good}\n"), Wrong::NoServerLine),
        (good.trim_end().to_string(), Wrong::NoSignature),
    ];
    for (body, wrong) in bad {
        assert_ne!(body, good);
        let set = sig::sign(&Policy::strongest(), &secret, DOMAIN, body.as_bytes(), &mut OsRng).unwrap();
        let text = format!("{body}sig {}\n", hex(&set.to_bytes()));
        assert_eq!(Signed::open(&text, &public), Err(Refused::Malformed(wrong)), "{body}");
    }
}

#[test]
fn nobody_signs_a_list_that_no_server_takes() {
    let secret = keys().1;
    let name = |name: &str| name.to_string();
    let refused = |wrong: Wrong, change: &dyn Fn(&mut List)| {
        let mut list = full();
        change(&mut list);
        assert_eq!(Signed::sign(list.clone(), &secret, &mut OsRng), Err(Refused::Malformed(wrong)), "{list:?}");
    };
    refused(Wrong::NetworkName(name("a b")), &|list| list.network = name("a b"));
    refused(Wrong::ServerName(name("a\nserver b")), &|list| list.servers[0].name = name("a\nserver b"));
    refused(Wrong::Note(name("ams.2")), &|list| list.servers[0].note = name("two\nlines"));
    refused(Wrong::Note(name("ams.2")), &|list| list.servers[0].note = "x".repeat(MOST_NOTE + 1));
    refused(Wrong::SameId(name("ams.2"), name("fra1")), &|list| list.servers[1].id = id(3));
    refused(Wrong::Order, &|list| list.servers.swap(0, 1));
    refused(Wrong::ManyAddresses(name("ams.2")), &|list| list.servers[0].addresses = vec!["203.0.113.10:443".parse().unwrap(); MOST_ADDRESSES + 1]);
    refused(Wrong::ManyServers, &|list| list.servers = (0..=MOST_SERVERS as u8).map(|number| server(&format!("s{number:03}"), id(number))).collect());
}

#[test]
fn the_largest_list_fits() {
    let (public, secret) = keys();
    let servers = (0..MOST_SERVERS as u8).map(|number| Server {
        name: format!("{number:064}"),
        id: id(number),
        addresses: vec!["[2001:db8:ffff:ffff:ffff:ffff:ffff:ffff]:65535".parse().unwrap(); MOST_ADDRESSES],
        note: "x".repeat(MOST_NOTE),
    });
    let signed = signed(list(u64::MAX, &servers.collect::<Vec<_>>()), &secret);
    assert!(Signed::open(signed.text(), &public).is_ok());
}

#[test]
fn only_a_newer_list_of_this_network_is_taken() {
    let (public, secret) = keys();
    let with = |serial, servers: &[Server]| signed(list(serial, servers), &secret);
    let (one, two) = (server("a", id(1)), server("b", id(2)));
    let held = with(4, &[one.clone(), two.clone()]);
    let judged = |offered: &Signed| judge(Some(&held), offered.text(), "main", &public);
    let same = Ok(Taken { held: held.clone(), news: News::Same });

    assert_eq!(judged(&held), same);
    assert_eq!(judged(&with(4, &[one.clone(), two])), same, "the same list signed twice says one thing");
    let newer = signed(List { before: vec![held.list().digest()], ..list(5, &[one.clone()]) }, &secret);
    assert_eq!(judged(&newer), Ok(Taken { held: newer.clone(), news: News::Newer }));
    assert_eq!(judged(&with(3, &[one.clone()])), Err(Refused::Older { serial: 3, held: 4 }));
    assert_eq!(judged(&with(4, &[one.clone()])), Err(Refused::Conflict { serial: 4 }));
    assert_eq!(judge(None, held.text(), "main", &public), Ok(Taken { held: held.clone(), news: News::Newer }));
    assert_eq!(judge(None, held.text(), "other", &public), Err(Refused::OtherNetwork("main".to_string())));
    // The clock of the owner was a year ahead, or this one is behind: that is no reason to stay with an older list.
    let future = signed(List { issued: NOW * 2, before: vec![held.list().digest()], ..list(5, &[one]) }, &secret);
    assert_eq!(judged(&future).unwrap().news, News::Newer);
}

/// Two computers of the owner sign number 5 at the same moment, one of them to take a server out. Number 6 is made from the other one.
#[test]
fn a_change_that_got_lost_is_noticed_by_whoever_had_it() {
    let (public, secret) = keys();
    let (good, thief) = (server("a", id(1)), server("b", id(2)));
    let next = |of: &Signed, servers: &[Server]| {
        let before = std::iter::once(of.list().digest()).chain(of.list().before.iter().copied()).take(MOST_BEFORE).collect();
        signed(List { before, ..list(of.list().serial + 1, servers) }, &secret)
    };
    let both = [good.clone(), thief];
    let four = signed(list(4, &both), &secret);
    let (without, other) = (next(&four, &[good]), next(&four, &both));
    let six = next(&other, &both);
    let news = |held: &Signed, offered: &Signed| judge(Some(held), offered.text(), "main", &public).unwrap().news;
    assert_eq!(news(&without, &six), News::LostChange);
    assert_eq!(news(&other, &six), News::Newer);
    assert_eq!(news(&four, &six), News::Newer);
    // It is noticed some lists later too, as long as they name it.
    let mut last = six;
    for back in 1..=MOST_BEFORE {
        assert_eq!(news(&without, &last), News::LostChange, "{back} lists later");
        last = next(&last, &both);
    }
    assert_eq!(news(&without, &last), News::Newer, "too far back to say");
    // A list that names fewer than it should was not made from this one.
    let bare = signed(list(6, &both), &secret);
    assert_eq!(news(&without, &bare), News::LostChange);
}

/// Whoever hands a list on puts nothing of his own behind the signature.
#[test]
fn a_signature_with_something_behind_it_is_refused() {
    let (public, secret) = keys();
    let text = signed(full(), &secret).text().to_string();
    for more in ["00", "0003000100000000"] {
        assert_eq!(Signed::open(&format!("{}{more}\n", text.trim_end()), &public), Err(Refused::NotSigned));
    }
}

#[test]
fn who_holds_less_is_given_the_list_and_who_says_more_changes_nothing() {
    let secret = keys().1;
    let held = signed(list(4, &[server("a", id(1))]), &secret);
    let again = signed(list(4, &[server("a", id(1))]), &secret);
    let other = signed(list(4, &[server("a", id(2))]), &secret);
    let newer = signed(list(5, &[]), &secret);
    assert_eq!(better(Some(&held), Stand::of(None)), Some(&held));
    assert_eq!(better(Some(&held), Stand::of(Some(&again))), None);
    assert_eq!(better(Some(&held), Stand::of(Some(&other))), Some(&held));
    assert_eq!(better(Some(&held), Stand::of(Some(&newer))), None);
    assert_eq!(better(None, Stand::of(Some(&held))), None);
    assert_eq!(better(None, Stand::of(None)), None);
    let stand = Stand::of(Some(&held));
    assert_eq!(Stand::read(&stand.bytes()), stand);
}

#[test]
fn a_server_is_put_in_once_and_taken_out() {
    let mut list = full();
    list.put(server("fra1", id(8)));
    assert_eq!(list.servers.len(), 3);
    assert!(list.server(&id(1)).is_none());
    assert_eq!(list.take_out("fra1"), TakenOut::Server(server("fra1", id(8))));
    assert_eq!(list.take_out("fra1"), TakenOut::NotThere);
    assert_eq!(list.servers.iter().map(|server| server.name.as_str()).collect::<Vec<_>>(), ["ams.2", "sfo1"]);
}

#[test]
fn an_address_is_known_in_both_ways_of_writing_it() {
    let list = full();
    for (address, known) in [("203.0.113.10", true), ("::ffff:203.0.113.10", true), ("2001:db8::10", true), ("203.0.113.11", false), ("::ffff:203.0.113.11", false)] {
        assert_eq!(list.has_address(address.parse().unwrap()), known, "{address}");
    }
}
