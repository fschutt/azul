//! The items: their JSON, that no secret prints, subtitles and hosts, the password history, the
//! wipe and the tags.

use crate::model::{host_of, Field, Item, Kind, Vault, HISTORY_KEPT};

fn login(title: &str, user: &str, password: &str) -> Item {
    let mut item = Item::new(Kind::Login, title, 100);
    item.username = user.to_string();
    item.password = password.to_string();
    item
}

fn sample() -> Vault {
    let mut v = Vault::new("Personal", 100);
    let mut a = login("CodeHost (example)", "dev@example.org", "q7#Rt!vW2m");
    a.urls.push("https://code.example.org/login".to_string());
    a.tags = vec!["dev".to_string(), "work".to_string()];
    a.favorite = true;
    let mut b = login("Müller Bank", "anna", "hunter2");
    b.tags = vec!["Home".to_string()];
    let mut c = Item::new(Kind::Card, "Bank (card)", 100);
    c.card.number = "4242 4242 4242 4242".to_string();
    c.card.expiry = "09/2028".to_string();
    let mut d = Item::new(Kind::Note, "2FA recovery", 100);
    d.notes = "\n  Recovery codes for CodeHost\nabc-def".to_string();
    v.items = vec![a, b, c, d];
    v
}

#[test]
fn a_vault_round_trips_through_its_json() {
    let v = sample();
    let json = v.to_json();
    let back = Vault::from_json(&json).expect("readable");
    assert_eq!(back, v);
    assert!(Vault::from_json(b"{ not json").is_err());
}

#[test]
fn the_debug_form_of_an_item_or_a_vault_shows_no_secret() {
    let v = sample();
    let text = format!("{v:?} {:?} {:?}", v.items[0], v.items[2]);
    for secret in ["q7#Rt!vW2m", "hunter2", "4242 4242", "dev@example.org"] {
        assert!(!text.contains(secret), "{secret} leaked into {text}");
    }
}

#[test]
fn subtitles_show_the_user_the_card_digits_or_the_note() {
    let v = sample();
    assert_eq!(v.items[0].subtitle(), "dev@example.org");
    assert_eq!(v.items[2].subtitle(), "**** 4242, 09/2028");
    assert_eq!(v.items[3].subtitle(), "Recovery codes for CodeHost");
    let mut bare = Item::new(Kind::Login, "Router", 1);
    bare.urls.push("http://admin@192.168.1.1:8080/".to_string());
    assert_eq!(bare.subtitle(), "192.168.1.1");
}

#[test]
fn hosts_are_read_from_urls_and_bare_domains() {
    assert_eq!(
        host_of("https://www.Example.org/x?y").as_deref(),
        Some("example.org")
    );
    assert_eq!(
        host_of("code.example.org").as_deref(),
        Some("code.example.org")
    );
    assert_eq!(
        host_of("android://abc@com.example.app/").as_deref(),
        Some("com.example.app")
    );
    assert_eq!(
        host_of("http://localhost:3000").as_deref(),
        Some("localhost")
    );
    assert_eq!(host_of("not a url"), None);
    assert_eq!(host_of("a b.c"), None);
    assert_eq!(host_of(""), None);
}

#[test]
fn a_new_password_keeps_the_old_one_in_the_history() {
    let mut item = login("Shop", "me", "first");
    for (n, p) in ["second", "third"].iter().enumerate() {
        item.set_password(p, 200 + n as u64);
    }
    assert_eq!(item.password, "third");
    let old: Vec<&str> = item.history.iter().map(|p| p.password.as_str()).collect();
    assert_eq!(old, vec!["second", "first"]);
    assert_eq!(item.password_changed, 201);
    item.set_password("third", 300);
    assert_eq!(
        item.history.len(),
        2,
        "the same password again is no change"
    );
    for n in 0..20 {
        item.set_password(&format!("p{n}"), 400 + n);
    }
    assert_eq!(item.history.len(), HISTORY_KEPT);
}

#[test]
fn locking_wipes_every_string_of_the_vault() {
    let mut v = sample();
    v.wipe();
    assert!(v.items.is_empty());
    assert!(v.name.is_empty());
    let mut item = login("A", "b", "c");
    item.fields.push(Field {
        name: "PIN".into(),
        value: "1234".into(),
        hidden: true,
    });
    item.wipe();
    assert!(item.password.is_empty() && item.fields.is_empty() && item.title.is_empty());
}

#[test]
fn tags_are_added_once_without_a_hash() {
    let mut item = login("A", "", "");
    item.add_tag(" #Work ");
    item.add_tag("work");
    item.add_tag("  ");
    assert_eq!(item.tags, vec!["Work"]);
}

#[test]
fn the_tags_of_a_vault_are_counted_by_name_and_its_kinds_by_number() {
    let mut v = sample();
    v.items[1].totp = "JBSWY3DPEHPK3PXP".to_string();
    assert_eq!(v.kind_counts(), [2, 1, 1, 0, 0]);
    assert_eq!(
        v.tags(),
        vec![
            ("dev".to_string(), 1),
            ("Home".to_string(), 1),
            ("work".to_string(), 1)
        ]
    );
}
