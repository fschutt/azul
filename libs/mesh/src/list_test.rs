use azul_crypto::rng::OsRng;

use super::*;
use crate::help::{id, keys, list, server, signed, KIND, NOW};

fn full() -> List {
    let mut second = server("sfo1", id(2));
    second.addresses = vec!["198.51.100.7:443".parse().unwrap(), "[2001:db8::10]:443".parse().unwrap()];
    second.note = "place 37.77,-122.41 San Francisco | west".to_string();
    let mut third = server("ams.2", id(3));
    third.addresses.clear();
    let removed = vec![Removed { id: id(0x40), serial: 2 }, Removed { id: id(0x50), serial: 4 }];
    List { before: vec![[0x11; 48], [0x22; 48]], removed, ..list(4, &[server("fra1", id(1)), second, third]) }
}

#[test]
fn a_signed_list_reads_back_as_it_was() {
    let (public, secret) = keys();
    let signed = signed(full(), &secret);
    assert!(signed.text().starts_with("azlin-servers 2\nkind proxy\nnetwork main\nserial 4\nissued 1800000000\norigin 07070707070707070707070707070707\nbefore 1111"), "{}", signed.text());
    let read = Signed::open(signed.text(), &public).unwrap();
    assert_eq!(read, signed);
    assert_eq!(read.list(), &full());
    assert_eq!((said_serial(signed.text()), said_network(signed.text())), (Some(4), Some("main")));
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
    let last = good.lines().find(|line| line.starts_with("server sfo1 ")).map(|line| format!("{line}\n")).unwrap();
    let name = |name: &str| name.to_string();
    let bad = [
        (good.replace("serial 4", "serial 04"), Wrong::OtherWriting),
        (good.replace("serial 4", "serial +4"), Wrong::OtherWriting),
        (good.replace("serial 4", "serial 4 "), Wrong::NoNumber("serial")),
        (good.replace("network main\n", ""), Wrong::NoLine("network")),
        (good.replace("before 1111", "before  1111"), Wrong::NoDigest),
        (good.replace("origin 07", "origin 7"), Wrong::NoOrigin),
        (good.replace(&"07".repeat(16), &"00".repeat(16)), Wrong::NoOrigin),
        (good.replace("before 1111", "beforex 1111"), Wrong::OtherWriting),
        (good.replace("before 1111", "before 111"), Wrong::NoDigest),
        (good.replace("before", &format!("before{}", format!(" {}", "33".repeat(48)).repeat(7))), Wrong::ManyBefore),
        (good.replace("network main", "network ../main"), Wrong::NetworkName(name("../main"))),
        (good.replace("azlin-servers 2", "azlin-servers 1"), Wrong::Header),
        (good.replace("kind proxy\n", ""), Wrong::NoLine("kind")),
        (good.replace("kind proxy", "kind Proxy"), Wrong::Kind(name("Proxy"))),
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
        (good.replace(&format!("removed {} 2\n", id(0x40)), &format!("removed {} 2\n", id(0x60))), Wrong::NoRemoval),
        (good.replace(&format!("removed {} 2\n", id(0x40)), &format!("removed {} 2\nremoved {} 3\n", id(0x40), id(0x40))), Wrong::NoRemoval),
        (good.replace(&format!("removed {} 2", id(0x40)), &format!("removed {}", id(0x40))), Wrong::NoRemoval),
        (good.replace(&format!("removed {} 2", id(0x40)), &format!("removed {} 02", id(0x40))), Wrong::OtherWriting),
        (good.replace(&id(0x50).to_string(), &id(0x51).to_string()).replace(&id(3).to_string(), &id(0x51).to_string()), Wrong::WasRemoved(name("ams.2"))),
        (format!("{}{first}", good.replace(&first, "")), Wrong::Order),
        (format!("{}{last}", good.replace(&last, "")), Wrong::OtherWriting),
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
    refused(Wrong::WasRemoved(name("fra1")), &|list| list.removed[0].id = id(1));
    refused(Wrong::ManyRemoved, &|list| list.removed = vec![Removed { id: id(0x40), serial: 2 }; MOST_REMOVED + 1]);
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
    let removed = (0..MOST_REMOVED).map(|number| Removed { id: Id::parse(&format!("f{number:03x}").repeat(24)).unwrap(), serial: u64::MAX }).collect();
    let signed = signed(List { removed, before: vec![[0xff; 48]; MOST_BEFORE], ..list(u64::MAX, &servers.collect::<Vec<_>>()) }, &secret);
    assert!(Signed::open(signed.text(), &public).is_ok());
    assert!(signed.text().len() < crate::record::MOST_RECORD - 1024, "it goes with a question to another server");
}

#[test]
fn only_a_newer_list_of_this_network_is_taken() {
    let (public, secret) = keys();
    let with = |serial, servers: &[Server]| signed(list(serial, servers), &secret);
    let (one, two) = (server("a", id(1)), server("b", id(2)));
    let held = Known::alone(with(4, &[one.clone(), two.clone()]));
    let judged = |offered: &Signed| judge(Some(&held), offered.text(), KIND, "main", &public);
    let taken = |held: &Known, news| Ok(Taken { held: held.clone(), news, theirs: held.stand() });

    assert_eq!(judged(held.newest()), taken(&held, News::Same));
    assert_eq!(judged(&with(4, &[one.clone(), two])), taken(&held, News::Same), "the same list signed twice says one thing");
    let newer = signed(List { before: vec![held.list().digest()], ..list(5, &[one.clone()]) }, &secret);
    assert_eq!(judged(&newer), taken(&Known::alone(newer.clone()), News::Newer));
    assert_eq!(judged(&with(3, &[one.clone()])), Err(Refused::Older { serial: 3, held: 4 }));
    let twin = with(4, &[one.clone()]);
    assert_eq!(judged(&twin), Ok(Taken { held: held.clone(), news: News::Conflict { serial: 4 }, theirs: Known::alone(twin.clone()).stand() }));
    let foreign = signed(List { origin: [9; 16], ..list(5, &[one.clone()]) }, &secret);
    assert_eq!(judged(&foreign), Err(Refused::OtherOrigin));
    let again = signed(List { origin: [9; 16], ..list(1, &[one.clone()]) }, &secret);
    assert_eq!(judged(&again), Err(Refused::OtherOrigin), "a network that was founded again is another one and not an older one");
    assert_eq!(judge(None, &held.text(), KIND, "main", &public), taken(&held, News::Newer));
    assert_eq!(judge(None, &held.text(), KIND, "other", &public), Err(Refused::OtherNetwork("main".to_string())));
    // The clock of the owner was a year ahead, or this one is behind: that is no reason to stay with an older list.
    let future = signed(List { issued: NOW * 2, before: vec![held.list().digest()], ..list(5, &[one]) }, &secret);
    assert_eq!(judged(&future).unwrap().news, News::Newer);
}

/// The owner, the name, the servers and the origin are the same: only the kind is another. No number is high enough.
#[test]
fn a_list_of_one_kind_of_network_is_none_for_another_kind() {
    let (public, secret) = keys();
    let of = |kind, serial| Known::alone(signed(List { kind, ..list(serial, &[server("a", id(1))]) }, &secret));
    for held in NetworkKind::ALL {
        for offered in NetworkKind::ALL {
            for have in [None, Some(of(held, 4))] {
                let judged = judge(have.as_ref(), &of(offered, 5).text(), held, "main", &public);
                if held == offered {
                    assert!(judged.is_ok(), "{held}");
                } else {
                    assert_eq!(judged, Err(Refused::OtherKind(offered)), "{offered} offered to {held}");
                }
            }
            if held != offered {
                let renamed = of(offered, 5).text().replacen(&format!("kind {offered}"), &format!("kind {held}"), 1);
                assert_eq!(judge(None, &renamed, held, "main", &public), Err(Refused::NotSigned), "{offered} written as {held}");
            }
        }
    }
}

/// The next list of the owner who knows `held`.
fn next(held: &Known, servers: &[Server], secret: &sig::SigningKeys) -> Known {
    let mut wanted = List::new(KIND, "main");
    servers.iter().for_each(|server| wanted.put(server.clone()));
    Known::alone(signed(List::follow(Some(held), wanted, NOW).unwrap(), secret))
}

#[test]
fn whoever_was_taken_out_stays_out_whatever_order_the_lists_come_in() {
    let (public, secret) = keys();
    let [a, b, c, d] = [1, 2, 3, 4].map(|number| server(&format!("s{number}"), id(number)));
    let one = Known::alone(signed(list(1, &[a.clone(), b.clone(), c.clone(), d.clone()]), &secret));
    // One computer of the owner takes b out, another one that knows nothing of it takes c out and signs one more.
    let without_b = next(&one, &[a.clone(), c.clone(), d.clone()], &secret);
    let without_c = next(&one, &[a.clone(), b.clone(), d.clone()], &secret);
    let later = next(&without_c, &[a.clone(), b.clone(), d.clone()], &secret);
    assert_eq!(later.list().removed, [Removed { id: id(3), serial: 2 }], "the serial of the list that did it");
    let all = [&one, &without_b, &without_c, &later];
    let mut ends = Vec::new();
    for order in [[0, 1, 2, 3], [3, 2, 1, 0], [1, 3, 0, 2], [2, 0, 3, 1], [3, 1, 0, 2], [1, 0, 2, 3]] {
        let mut held: Option<Known> = None;
        for at in order {
            match judge(held.as_ref(), &all[at].text(), KIND, "main", &public) {
                Ok(taken) => held = Some(taken.held),
                Err(why) => assert!(matches!(why, Refused::Older { .. }), "{why:?}"),
            }
        }
        ends.push(held.unwrap());
    }
    for held in &ends {
        assert_eq!(held.newest(), later.newest());
        assert_eq!(held.list().servers, [a.clone(), d.clone()], "both removals count");
        assert_eq!(held.kept_out(), [&b], "the owner hears that his newest list names one that he took out");
        assert_eq!(held.stand(), ends[0].stand());
        assert_ne!(held.stand(), later.stand());
    }
    // Whoever knows less gets all of it in one text, and says then that it knows the same.
    let held = &ends[0];
    let Told::List(text) = tell(Some(held), later.stand()) else { panic!() };
    let taken = judge(Some(&later), &text, KIND, "main", &public).unwrap();
    assert_eq!((taken.news, taken.held.stand(), taken.theirs), (News::Removal, held.stand(), held.stand()));
    assert_eq!(judge(None, &text, KIND, "main", &public).unwrap().held.stand(), held.stand());
    let behind = judge(Some(held), &later.text(), KIND, "main", &public).unwrap();
    assert_eq!((behind.news, behind.theirs), (News::Same, later.stand()), "the other one is behind, and that is seen");
    // The next list of the owner has it all in one, and nobody who was taken out can be named again.
    let healed = next(held, &held.list().servers, &secret);
    assert_eq!(judge(Some(held), &healed.text(), KIND, "main", &public).unwrap().held, healed);
    assert_eq!(healed.list().removed.len(), 2);
    let back = List::follow(Some(&healed), List { servers: vec![a, b], ..List::new(KIND, "main") }, NOW).unwrap();
    assert_eq!(Signed::sign(back, &secret, &mut OsRng), Err(Refused::Malformed(Wrong::WasRemoved("s2".to_string()))));
}

#[test]
fn a_text_that_is_longer_than_a_list_is_refused_by_its_length() {
    let (public, _) = keys();
    assert_eq!(Signed::open(&"x".repeat(MOST_BYTES + 1), &public), Err(Refused::Malformed(Wrong::TooLong)));
    assert_ne!(Signed::open(&"x".repeat(MOST_BYTES), &public), Err(Refused::Malformed(Wrong::TooLong)));
}

/// A server that sends the list of before again and again costs no check of a signature: a true one would change nothing.
#[test]
fn an_older_list_is_refused_before_its_signature_is_looked_at() {
    let (public, secret) = keys();
    let held = Known::alone(signed(list(4, &[server("a", id(1))]), &secret));
    let mut older = signed(list(3, &[server("a", id(1))]), &secret).text().to_string();
    let last = older.len() - 2;
    let other = if older[last..].starts_with('0') { "1" } else { "0" };
    older.replace_range(last..=last, other);
    assert_eq!(Signed::open(&older, &public), Err(Refused::NotSigned));
    assert_eq!(judge(Some(&held), &older, KIND, "main", &public), Err(Refused::Older { serial: 3, held: 4 }));
}

#[test]
fn a_text_of_several_lists_is_taken_whole_or_not() {
    let (public, secret) = keys();
    let one = Known::alone(signed(list(1, &[server("a", id(1))]), &secret));
    let foreign = signed(list(2, &[]), &keys().1);
    for (text, wrong) in [
        (format!("{}{}", foreign.text(), one.text()), Refused::NotSigned),
        (format!("{}server", one.text()), Wrong::NoSignature.into()),
        (format!("{}sig 00", one.text()), Wrong::NoEnd.into()),
        (one.text().repeat(MOST_FORKS + 2), Wrong::TooLong.into()),
        (String::new(), Wrong::NoEnd.into()),
    ] {
        assert_eq!(judge(None, &text, KIND, "main", &public), Err(wrong));
    }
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
    let news = |held: &Signed, offered: &Signed| judge(Some(&Known::alone(held.clone())), offered.text(), KIND, "main", &public).unwrap().news;
    assert_eq!(news(&without, &six), News::LostChange);
    assert_eq!(news(&other, &six), News::Newer);
    assert_eq!(news(&four, &six), News::Newer);
    // It is noticed some lists later too, as long as they name it.
    let mut last = six;
    for back in 1..=MOST_BEFORE {
        assert_eq!(news(&without, &last), News::LostChange, "{back} lists later");
        last = next(&last, &both);
    }
    assert_eq!(news(&without, &last), News::NewerNotKnown, "too far back to say");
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
    let with = |serial, servers: &[Server]| Known::alone(signed(list(serial, servers), &secret));
    let held = with(4, &[server("a", id(1))]);
    let (again, other, newer) = (with(4, &[server("a", id(1))]), with(4, &[server("a", id(2))]), with(5, &[]));
    assert_eq!(tell(Some(&held), Stand::NONE), Told::List(held.text()));
    assert_eq!(tell(Some(&held), again.stand()), Told::Same);
    assert_eq!(tell(Some(&held), other.stand()), Told::List(held.text()));
    assert_eq!(tell(Some(&held), newer.stand()), Told::Older(held.stand()));
    assert_eq!(tell(None, held.stand()), Told::HasNone);
    assert_eq!(tell(None, Stand::NONE), Told::HasNone);
    let stand = held.stand();
    assert_eq!((Stand::read(&stand.bytes()), Stand::parse(&stand.text())), (stand, Some(stand)));
    assert_eq!(Stand::parse("00"), None);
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
