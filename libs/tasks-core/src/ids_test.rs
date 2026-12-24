use super::*;
use crate::fakes_test::Roll;

#[test]
fn an_id_is_read_as_people_write_it() {
    let web = |number| Address { key: Key::read("WEB").unwrap(), number };
    for (text, number) in [("WEB-123", 123), ("web-123", 123), (" Web 7 ", 7), ("WEB-007", 7), ("WEB-999999999", MAX_NUMBER)] {
        assert_eq!(Address::read(text), Ok(web(number)), "{text}");
    }
    for text in ["WEB", "WEB-", "WEB-0", "-1", "WEB--1", "WEB-1a", "WEB-1000000000", "WEB-99999999999999999999", "1WEB-1", "", "WEB-\u{663}"] {
        assert_eq!(Address::read(text), Err(BadId), "{text}");
    }
    assert_eq!(web(123).to_string(), "WEB-123");
}

#[test]
fn a_key_is_what_jira_takes() {
    assert_eq!(Key::read("web").unwrap().as_str(), "WEB");
    assert_eq!(Key::read("A"), Err(BadKey::TooShort));
    assert_eq!(Key::read("ABCDEFGHIJK"), Err(BadKey::TooLong));
    assert_eq!(Key::read("1A"), Err(BadKey::NoLetterFirst));
    assert_eq!(Key::read("A-B"), Err(BadKey::OtherCharacter));
    assert_eq!(Key::read("ÄB"), Err(BadKey::OtherCharacter));
}

#[test]
fn a_key_is_suggested_from_the_name() {
    let suggest = |name: &str, taken: &[&str]| {
        let taken: Vec<Key> = taken.iter().map(|key| Key::read(key).unwrap()).collect();
        Key::suggest(name, &taken).map(String::from)
    };
    assert_eq!(suggest("Website", &[]).as_deref(), Some("WEBS"));
    assert_eq!(suggest("Website", &["WEBS", "WEBS2"]).as_deref(), Some("WEBS3"));
    assert_eq!(suggest("Neue Öffentliche Seite", &[]).as_deref(), Some("NOS"));
    assert_eq!(suggest("X", &[]).as_deref(), Some("XX"));
    assert_eq!(suggest("2026", &[]), None);
    assert_eq!(suggest("  ", &[]), None);
}

#[test]
fn a_link_says_which_task_it_means() {
    let uid = Uid::draw(&mut Roll(7));
    let to = Far { project: ProjectId(0xabc), address: Address::read("WEB-5").unwrap() };
    let link = Link { to: to.clone(), tag: Some(uid.tag()) };
    let text = link.to_string();
    assert_eq!(text, format!("azlin://tasks/0000000000000abc/WEB-5?t={}", uid.tag()));
    assert!(uid.to_string().starts_with(&uid.tag().to_string()));
    assert_eq!(Link::read(&text), Ok(link));
    assert_eq!(Link::read("azlin://tasks/0000000000000abc/web-5"), Ok(Link { to, tag: None }));
    for bad in ["azlin://chat/0000000000000abc/WEB-5", "azlin://tasks/abc/WEB-5", "azlin://tasks/0000000000000abc/", "azlin://tasks/0000000000000abc/WEB-5?t=x"] {
        assert_eq!(Link::read(bad), Err(BadId), "{bad}");
    }
}
