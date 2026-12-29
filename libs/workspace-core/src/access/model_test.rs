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
fn a_step_says_what_was_stopped() {
    let step = |kept| Step { id: 1, work: Work::Look { place: Place::Mesh, items: Vec::new() }, state: StepState::Waiting, tries: 0, more: false, kept };
    let words = |kept| step(kept).kept_words();
    assert_eq!(words(Vec::new()), None);
    let account = |stopped| Aside::Account { name: "clara".to_string(), stopped };
    let site = Names::Of(vec!["site.service".to_string(), "site.timer".to_string()]);
    assert_eq!(words(vec![account(site)]), Some(Words::new("azworkspace-access-stopped").arg("names", "site.service, site.timer")));
    assert_eq!(words(vec![account(Names::NotKnown)]), Some(Words::new("azworkspace-access-stopped").arg("names", "clara")));
    let folder = words(vec![Aside::Folder("/var/lib/azlin-ended/clara".to_string())]).unwrap();
    assert_eq!(folder.get("commands"), Some("sudo sh /var/lib/azlin-ended/clara/back.sh"));
}
