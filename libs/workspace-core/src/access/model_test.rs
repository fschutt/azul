use super::*;

#[test]
fn an_empty_book_is_left_out_of_the_file_and_an_old_file_reads() {
    let ws = crate::groups_ops::sample_with_groups();
    let json = serde_json::to_value(&ws).unwrap();
    assert!(json.get("access").is_none(), "an empty book is not saved");
    let back: crate::admin_model::Workspace = serde_json::from_value(json).unwrap();
    assert!(back.access.is_empty());
}

#[test]
fn the_order_of_the_work_is_administration_sessions_keys_memberships_new_keys_by_hand() {
    let server = || "srv-1".to_string();
    let site = Place::Site { host: "a.example".into(), network: "n".into() };
    let order = [
        Work::Take { place: Place::MailAdmin { server: server() }, items: vec![], whole: false }.phase(),
        Work::Take { place: Place::Mail { server: server() }, items: vec![], whole: true }.phase(),
        Work::Take { place: Place::Shell { server: server() }, items: vec![], whole: true }.phase(),
        Work::Take { place: Place::Drive { id: "d".into() }, items: vec![], whole: true }.phase(),
        Work::Hand(Hand::DriveKey { id: "d".into() }).phase(),
        Work::Hand(Hand::Rooms).phase(),
    ];
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}");
    assert_eq!(site.phase(), Phase::Sessions);
    assert_eq!(Place::Mesh.phase(), Phase::Memberships);
}

#[test]
fn what_an_admin_assigned_wins_over_what_the_place_says() {
    let place = Place::Shell { server: "srv-1".into() };
    let item = Ref::new(RefKind::SshKey, "SHA256:abc", "anna laptop");
    let entry = Entry { item: item.clone(), person: Some("ben@example.org".into()), made_at: None };
    let mut book = Book::default();
    assert_eq!(book.owner_of(&place, &entry).as_deref(), Some("ben@example.org"));
    book.assign(&place, item, "person-2", "Laptop", "person-3", 1).unwrap();
    assert_eq!(book.owner_of(&place, &entry).as_deref(), Some("person-2"));
    assert_eq!(book.devices_of("person-2"), ["Laptop"]);
    let other = Place::Shell { server: "srv-2".into() };
    assert_eq!(book.owner_of(&other, &entry).as_deref(), Some("ben@example.org"), "a key is assigned per server");
}

#[test]
fn a_label_from_another_machine_is_plain_and_short() {
    let item = Ref::new(RefKind::SshKey, "x", format!("a\u{202e}b\n{}", "c".repeat(500)));
    assert!(!item.label.contains('\n') && !item.label.contains('\u{202e}'));
    assert!(item.label.chars().count() <= 80);
}

#[test]
fn the_label_of_a_key_begins_with_every_account_that_it_opens() {
    let long = "c".repeat(60);
    let mut item = Ref::new(RefKind::SshKey, "x", format!("clara: ssh-ed25519 {long}@laptop: work"));
    item.opens_too("deploy");
    item.opens_too("root");
    // the same key twice in the files of one account
    item.opens_too("deploy");
    assert!(item.label.starts_with("clara, deploy, root: ssh-ed25519 ccc") && item.label.ends_with('…'), "{item:?}");
    // so many accounts that no room is left for the key: the end says that there are more
    for account in 0..30 {
        item.opens_too(&format!("site-{account}"));
    }
    assert!(item.label.starts_with("clara, deploy, root, site-0, site-1, ") && item.label.ends_with('…'), "{item:?}");
    assert_eq!((item.label.chars().count(), item.id.as_str()), (80, "x"));
}

#[test]
fn what_was_stopped_is_named_for_its_server_and_person() {
    let of = |server: &str, person: &str, programs| Stopped { server: server.into(), account: "clara".into(), programs, person: person.into(), state: StoppedState::Rests };
    let site = Names::Of(vec!["site.service".to_string(), "site.timer".to_string()]);
    let book = Book { stopped: vec![of("srv-1", "p-clara", site), of("srv-2", "p-clara", Names::NotKnown)], ..Book::default() };
    let words = |place: Place, person: &str| book.stopped_words(Some(&place), person);
    let at = |server: &str| Place::Shell { server: server.into() };
    let names = |names: &str| Some(Words::new("azworkspace-access-stopped").arg("names", names));
    assert_eq!(words(at("srv-1"), "p-clara"), names("site.service, site.timer"));
    assert_eq!(words(at("srv-2"), "p-clara"), names("clara"), "the account, when the programs are not known");
    assert_eq!((words(at("srv-1"), "p-ben"), words(Place::Mesh, "p-clara"), book.stopped_words(None, "p-clara")), (None, None, None));
}

/// A start that was under way when this program ended is offered again.
#[test]
fn a_start_does_not_outlive_the_window() {
    let one = Stopped { server: "srv-1".into(), account: "clara".into(), programs: Names::NotKnown, person: "p-clara".into(), state: StoppedState::Starts };
    let book = Book { stopped: vec![one.clone()], ..Book::default() };
    let kept: Book = serde_json::from_str(&serde_json::to_string(&book).unwrap()).unwrap();
    assert_eq!(kept.stopped, [Stopped { state: StoppedState::Rests, ..one }]);
}
