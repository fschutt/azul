use azul_storage::testing::TempDir;

use super::*;

const NOW: u64 = 1_800_000_000;
const LIFE: u64 = MAX_SESSION_HOURS * 3_600;

fn key(subject: &str, byte: u8, made: u64) -> Passkey {
    Passkey { subject: subject.to_string(), public: vec![byte; 91], made, invite: "-".to_string(), name: "Anna's\nphone".to_string() }
}

#[test]
fn the_facts_of_two_servers_are_joined_in_any_order() {
    let (mut a, mut b) = (Journal::default(), Journal::default());
    a.end_person("anna", NOW - 5, NOW);
    a.end_session("s1", NOW - 5, NOW + 50, NOW);
    a.add_passkey(b"one", key("anna", 1, NOW - 9), NOW).unwrap();
    a.add_passkey(b"two", key("anna", 2, NOW - 8), NOW).unwrap();
    a.remove_passkey(b"one", "anna", NOW).unwrap();
    b.end_person("anna", NOW - 2, NOW);
    b.end_person("bob", NOW - 1, NOW);
    b.end_session("s1", NOW - 7, NOW + 40, NOW);
    b.add_passkey(b"one", key("anna", 1, NOW - 9), NOW).unwrap();
    b.add_passkey(b"three", Passkey { invite: "inv".to_string(), ..key("bob", 3, NOW) }, NOW).unwrap();
    // The same credential id under two keys: the first one stays, on both sides.
    b.add_passkey(b"two", key("mallory", 9, NOW - 3), NOW).unwrap();
    a.end_everybody(NOW - 30);
    b.end_everybody(NOW - 20);
    let (mut ab, mut ba) = (a.clone(), b.clone());
    assert!(ab.merge(&b, NOW) && ba.merge(&a, NOW));
    assert_eq!(ab, ba);
    assert!(!ab.merge(&b, NOW) && !ab.merge(&a, NOW));
    assert!(ab.is_out("x", "anna", NOW - 2) && !ab.is_out("x", "anna", NOW - 1) && ab.is_out("x", "bob", NOW - 1) && ab.is_out("s1", "zoe", NOW));
    assert!(ab.is_out("x", "zoe", NOW - 20) && !ab.is_out("x", "zoe", NOW - 19), "the owner signed everybody out");
    assert_eq!((ab.passkey(b"one"), ab.passkey(b"two").unwrap().subject.as_str(), ab.invite_used("inv")), (None, "anna", true));
    assert_eq!(Journal::parse(&ab.to_text()).unwrap(), ab);
    assert_eq!(ab.passkey(b"two").unwrap().name, "Anna's phone");
}

#[test]
fn a_removed_passkey_does_not_come_back_from_a_peer_or_a_new_registration() {
    let (mut a, mut b) = (Journal::default(), Journal::default());
    for journal in [&mut a, &mut b] {
        journal.add_passkey(b"one", key("anna", 1, NOW), NOW).unwrap();
        journal.add_passkey(b"two", key("anna", 2, NOW), NOW).unwrap();
    }
    a.remove_passkey(b"one", "anna", NOW).unwrap();
    a.merge(&b, NOW);
    assert_eq!(a.passkey(b"one"), None);
    assert_eq!(a.add_passkey(b"one", key("mallory", 9, NOW), NOW), Err("passkey-known"));
    assert_eq!(a.remove_passkey(b"two", "anna", NOW), Err("passkey-last"));
    assert_eq!(a.remove_passkey(b"two", "bob", NOW), Err("passkey-unknown"));
}

#[test]
fn a_server_with_a_wrong_clock_signs_nobody_out_for_the_future_and_nobody_for_ever() {
    let (mut ours, mut theirs) = (Journal::default(), Journal::default());
    theirs.end_person("anna", NOW + 1_000_000, NOW + 1_000_000);
    theirs.end_session("s1", NOW, u64::MAX, u64::MAX);
    ours.merge(&theirs, NOW);
    assert!(ours.is_out("x", "anna", NOW) && !ours.is_out("x", "anna", NOW + 1) && ours.is_out("s1", "x", NOW));
    ours.prune(NOW + LIFE);
    assert!(!ours.is_out("s1", "x", NOW));
}

#[test]
fn an_end_goes_when_the_session_would_have_ended_and_nobody_fills_the_list_for_the_others() {
    let mut journal = Journal::default();
    journal.end_session("old", NOW, NOW + 10, NOW);
    for number in 0..MOST_SESSIONS - 1 {
        assert!(journal.end_session(&format!("s{number}"), NOW, NOW + LIFE, NOW));
    }
    assert!(!journal.end_session("more", NOW, NOW + 100, NOW + 5), "there is no room, and that is said");
    assert!(journal.end_session("s1", NOW, NOW + 100, NOW), "one that is there is there");
    assert!(journal.end_session("more", NOW, NOW + 100, NOW + 10), "the old one has made room");
    assert!(journal.end_person("anna", NOW, NOW), "every session of a person ends still");
    assert!(!journal.end_session("two words", NOW, NOW, NOW) && !journal.end_person("", NOW, NOW) && !journal.end_person(&"x".repeat(65), NOW, NOW));
}

#[test]
fn a_person_who_adds_and_removes_passkeys_comes_to_an_end_and_the_others_do_not() {
    let mut journal = Journal::default();
    journal.add_passkey(b"first", key("mallory", 1, NOW), NOW).unwrap();
    let mut rounds = 0u32;
    while journal.add_passkey(&rounds.to_be_bytes(), key("mallory", 1, NOW), NOW).is_ok() {
        journal.remove_passkey(&rounds.to_be_bytes(), "mallory", NOW).unwrap();
        rounds += 1;
        assert!(rounds < 1_000, "no end");
    }
    assert_eq!(rounds as usize, MOST_KEYS_EVER - 1);
    journal.add_passkey(b"anna", key("anna", 1, NOW), NOW).unwrap();
    for number in 1..MOST_KEYS_EACH {
        journal.add_passkey(&[number as u8; 9], key("anna", 1, NOW), NOW).unwrap();
    }
    assert_eq!(journal.add_passkey(b"more", key("anna", 1, NOW), NOW), Err("passkey-limit"));
    let later = NOW + GONE_SECONDS + 1;
    assert!(journal.add_passkey(b"later", key("mallory", 1, later), later).is_ok(), "what was removed long ago is forgotten");
    assert_eq!(journal.add_passkey(b"", key("bob", 1, NOW), NOW), Err("passkey-form"));
    assert_eq!(journal.add_passkey(&[7; MOST_CREDENTIAL + 1], key("bob", 1, NOW), NOW), Err("passkey-form"));
    let invited = Passkey { invite: "inv".to_string(), ..key("bob", 1, NOW) };
    assert_eq!((journal.add_passkey(b"b1", invited.clone(), NOW), journal.add_passkey(b"b2", invited, NOW)), (Ok(()), Err("invite-old")));
}

#[test]
fn a_list_that_is_full_in_every_part_can_be_read_again() {
    let mut journal = Journal { everybody: u64::MAX, ..Journal::default() };
    let word = |number: usize| format!("{number:0>width$}", width = MOST_WORD);
    let id = |number: usize| [vec![0xee; MOST_CREDENTIAL - 8], (number as u64).to_be_bytes().to_vec()].concat();
    for number in 0..MOST_SESSIONS {
        journal.sessions.insert(word(number), (u64::MAX, u64::MAX));
    }
    for number in 0..MOST_PEOPLE {
        journal.people.insert(word(number), u64::MAX);
    }
    for number in 0..MOST_KEYS {
        journal.keys.insert(id(number), Passkey { subject: word(number), public: vec![0xff; MOST_KEY], made: u64::MAX, invite: word(number), name: "n".repeat(MOST_NAME - 1) });
    }
    for number in 0..MOST_GONE {
        journal.gone.insert(id(number + MOST_KEYS), (word(number), u64::MAX));
        journal.used.insert(word(number), u64::MAX);
    }
    let text = journal.to_text();
    assert!((text.len() as u64) < MOST_BYTES, "{} bytes", text.len());
    assert!(Journal::parse(&text).unwrap() == journal);
}

#[test]
fn a_damaged_file_is_an_error_and_a_change_of_two_writers_keeps_both() {
    let dir = TempDir::new("azproxy-journal");
    let proxy = Store::new(dir.path().join("p"));
    let site = proxy.ensure_site("site.example.org").unwrap();
    assert_eq!(load(&site).unwrap(), Journal::default());
    update(&site, |journal| Ok(journal.end_person("anna", NOW, NOW))).unwrap().0.unwrap();
    let mut theirs = Journal::default();
    theirs.end_person("bob", NOW, NOW);
    assert!(join(&site, &theirs, NOW).unwrap());
    assert!(!join(&site, &theirs, NOW).unwrap());
    assert_eq!(update(&site, |_| Err::<(), _>("no")).unwrap().0, Err("no"));
    let both = load(&site).unwrap();
    assert!(both.is_out("x", "anna", NOW) && both.is_out("x", "bob", NOW));
    for bad in ["", "azproxy-visitors 1\nout anna\n", "azproxy-visitors 1\nwhat 1 2\n", "azproxy-visitors 1\nkey zz a 00 1 - x\n", "azproxy-visitors 1\nall a 1\nall a 1\n", "azproxy-visitors 1\nall a 1 2\n"] {
        std::fs::write(file(&site), bad).unwrap();
        assert!(load(&site).is_err() && update(&site, |_| Ok(())).is_err(), "{bad:?}");
    }
}

#[test]
fn many_writers_at_once_lose_no_sign_out() {
    let dir = TempDir::new("azproxy-journal-writers");
    let site = Store::new(dir.path().join("p")).ensure_site("site.example.org").unwrap();
    std::thread::scope(|scope| {
        for writer in 0..8 {
            let site = &site;
            scope.spawn(move || {
                for number in 0..10 {
                    let name = format!("w{writer}-{number}");
                    if number % 2 == 0 {
                        update(site, |journal| Ok(journal.end_person(&name, NOW, NOW))).unwrap().0.unwrap();
                    } else {
                        let mut theirs = Journal::default();
                        theirs.end_person(&name, NOW, NOW);
                        join(site, &theirs, NOW).unwrap();
                    }
                }
            });
        }
    });
    let all = load(&site).unwrap();
    assert!((0..8).all(|writer| (0..10).all(|number| all.is_out("x", &format!("w{writer}-{number}"), NOW))));
}

#[test]
fn an_invitation_that_was_used_on_two_servers_leaves_one_passkey_and_the_same_one_on_both() {
    let invited = |subject: &str, byte: u8, made: u64| Passkey { invite: "inv".to_string(), ..key(subject, byte, made) };
    let (mut a, mut b) = (Journal::default(), Journal::default());
    a.add_passkey(b"first", invited("p1", 1, NOW - 9), NOW).unwrap();
    b.add_passkey(b"second", invited("p2", 2, NOW - 3), NOW).unwrap();
    b.add_passkey(b"own", key("p3", 3, NOW), NOW).unwrap();
    let (before_a, before_b) = (a.clone(), b.clone());
    a.merge(&before_b, NOW);
    b.merge(&before_a, NOW);
    for journal in [&a, &b] {
        assert!(journal.passkey(b"first").is_some() && journal.passkey(b"second").is_none() && journal.passkey(b"own").is_some());
        assert!(journal.is_out("x", "p2", NOW) && !journal.is_out("x", "p1", NOW), "the session that the late one began has ended");
    }
    a.merge(&b, NOW);
    b.merge(&a, NOW);
    assert_eq!(a, b);
}

/// The phone of a person is lost: the owner of the site takes every passkey of that person away, the last one too, and no server that was off brings one back.
#[test]
fn the_owner_removes_a_person_and_no_other_server_brings_them_back() {
    let mut here = Journal::default();
    here.add_passkey(b"phone", key("anna", 1, NOW - 9), NOW).unwrap();
    here.add_passkey(b"laptop", key("anna", 2, NOW - 8), NOW).unwrap();
    here.add_passkey(b"other", key("bob", 3, NOW - 7), NOW).unwrap();
    let was_off = here.clone();
    assert_eq!(here.remove_passkey(b"other", "bob", NOW), Err("passkey-last"), "a visitor keeps the last one");
    assert_eq!(here.remove_person("anna", NOW), Ok(2));
    assert_eq!(here.remove_person("anna", NOW), Ok(0));
    here.merge(&was_off, NOW);
    assert_eq!(here.passkeys().map(|(_, key)| key.subject.as_str()).collect::<Vec<_>>(), ["bob"]);
    assert!(here.is_out("x", "anna", NOW) && !here.is_out("x", "bob", NOW));
    assert_eq!(Journal::parse(&here.to_text()).unwrap(), here);
}
