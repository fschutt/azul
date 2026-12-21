use super::*;

use crate::testkit::{FakeHasher, MemRepo, MemServer};

fn hasher() -> FakeHasher {
    FakeHasher::new()
}

fn store() -> ShardStore<MemRepo> {
    ShardStore::new(MemRepo::new())
}

fn person(id: &str, login: &str, name: Option<&str>, at_ms: u64) -> Identity {
    Identity {
        id: id.to_string(),
        kind: IdentityKind::Imported,
        host: String::from("github.com"),
        login: login.to_string(),
        name: name.map(str::to_string),
        at_ms,
    }
}

#[test]
fn an_identity_reads_back_what_was_written_and_the_bytes_are_the_same_every_time() {
    let mut bot = person("import:github.com:9", "ci-bot", None, 5);
    bot.kind = IdentityKind::Bot;
    for p in [
        person(
            "import:github.com:42",
            "alice",
            Some("Alice A."),
            1_700_000_000_000,
        ),
        bot,
        Identity {
            id: String::from("user:7"),
            kind: IdentityKind::User,
            host: String::new(),
            login: String::from("me"),
            name: Some(String::new()),
            at_ms: 0,
        },
    ] {
        let bytes = p.to_bytes().unwrap();
        assert_eq!(Identity::from_bytes(&bytes).unwrap(), p);
        assert_eq!(bytes, p.to_bytes().unwrap());
    }
    assert!(Identity::from_bytes(b"").is_err());
    assert!(
        Identity::from_bytes(b"\xa0").is_err(),
        "an empty map has no fields"
    );
}

#[test]
fn a_person_the_drain_saw_becomes_an_imported_identity_and_a_bot_stays_one() {
    let alice = Person {
        id: String::from("import:github.com:42"),
        login: String::from("alice"),
        name: Some(String::from("Alice A.")),
        bot: false,
        avatar: None,
    };
    let bot = Person {
        id: String::from("import:github.com:9"),
        login: String::from("dependabot"),
        name: None,
        bot: true,
        avatar: None,
    };
    let a = Identity::from_person(&alice, "github.com", 10);
    let b = Identity::from_person(&bot, "github.com", 10);
    assert_eq!(a.kind, IdentityKind::Imported);
    assert_eq!(b.kind, IdentityKind::Bot);
    assert_eq!(a.host, "github.com");
    assert_eq!(a.name.as_deref(), Some("Alice A."));
}

#[test]
fn nothing_but_login_and_name_is_kept_of_a_person() {
    // The type has no field for an address: this is a statement about the shape.
    let p = person("import:github.com:1", "x", Some("X"), 1);
    let bytes = p.to_bytes().unwrap();
    let text = String::from_utf8_lossy(&bytes);
    assert!(!text.contains('@'));
}

#[test]
fn a_text_over_its_bound_is_cut_and_the_cut_is_said() {
    let long = "x".repeat(10_000);
    let p = person(&long, &long, Some(&long), 1);
    let (cut, was_cut) = p.capped();
    assert!(was_cut);
    assert!(cut.id.len() <= MAX_KEY_ID_LEN);
    assert!(cut.login.len() <= MAX_LOGIN_LEN);
    assert!(cut.name.as_ref().unwrap().len() <= MAX_TITLE_LEN);
    let (_, again) = person("import:github.com:1", "a", None, 1).capped();
    assert!(!again);
}

#[test]
fn identities_are_saved_once_and_the_newest_version_wins() {
    let mut st = store();
    let first = person("import:github.com:42", "alice", Some("Alice"), 100);
    let renamed = person("import:github.com:42", "alice", Some("Alice A."), 200);
    let other = person("import:github.com:7", "bob", None, 150);
    let (report, cut) = st
        .save_identities(&[first.clone(), other.clone()], &hasher())
        .unwrap();
    assert_eq!((report.written, cut), (2, false));
    // The same again writes nothing; a new version is one more record.
    let (again, _) = st
        .save_identities(std::slice::from_ref(&first), &hasher())
        .unwrap();
    assert_eq!(again.written, 0);
    let (newer, _) = st
        .save_identities(std::slice::from_ref(&renamed), &hasher())
        .unwrap();
    assert_eq!(newer.written, 1);

    let book = st.identities(&hasher()).unwrap();
    assert_eq!(book.people.len(), 2);
    assert_eq!(book.older_versions, 1);
    assert_eq!(book.get("import:github.com:42"), Some(&renamed));
    assert_eq!(book.get("import:github.com:7"), Some(&other));
    assert!(book.skipped.is_empty());

    // An older version written later does not win.
    st.save_identities(
        &[person("import:github.com:42", "alice", Some("Old"), 50)],
        &hasher(),
    )
    .unwrap();
    let book = st.identities(&hasher()).unwrap();
    assert_eq!(
        book.get("import:github.com:42")
            .and_then(|p| p.name.as_deref()),
        Some("Alice A.")
    );
    assert_eq!(book.older_versions, 2);
}

#[test]
fn a_label_is_the_name_then_the_login_then_the_id() {
    let mut st = store();
    st.save_identities(
        &[
            person("a", "alice", Some("Alice A."), 1),
            person("b", "bob", None, 1),
            person("c", "carol", Some(""), 1),
        ],
        &hasher(),
    )
    .unwrap();
    let book = st.identities(&hasher()).unwrap();
    assert_eq!(book.label("a"), "Alice A.");
    assert_eq!(book.label("b"), "bob");
    assert_eq!(book.label("c"), "carol");
    assert_eq!(book.label("unknown:1"), "unknown:1");
}

#[test]
fn a_record_that_is_no_identity_is_skipped_and_the_rest_is_read() {
    let mut st = store();
    st.save_identities(&[person("a", "alice", None, 1)], &hasher())
        .unwrap();
    st.add_records(
        IDENTITIES_REF,
        IDENTITIES_DIR,
        &[b"\xa0".to_vec()],
        &hasher(),
    )
    .unwrap();
    let book = st.identities(&hasher()).unwrap();
    assert_eq!(book.people.len(), 1);
    assert_eq!(book.skipped.len(), 1);
    assert!(
        book.skipped[0].code.starts_with("ops-"),
        "{:?}",
        book.skipped
    );
}

#[test]
fn two_devices_that_saw_different_people_end_with_all_of_them() {
    let server = MemServer::new();
    let mut a = ShardStore::new(MemRepo::with_remote(&server));
    let mut b = ShardStore::new(MemRepo::with_remote(&server));
    a.save_identities(&[person("a", "alice", None, 1)], &hasher())
        .unwrap();
    b.save_identities(&[person("b", "bob", None, 2)], &hasher())
        .unwrap();
    a.sync("origin").unwrap();
    b.sync("origin").unwrap();
    a.sync("origin").unwrap();
    let from_a = a.identities(&hasher()).unwrap();
    let from_b = b.identities(&hasher()).unwrap();
    assert_eq!(from_a.people.len(), 2);
    assert_eq!(from_a, from_b);
}
