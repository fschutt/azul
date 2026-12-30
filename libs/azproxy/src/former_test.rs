//! What a server says about its copies from the network before.

use super::*;
use crate::{
    fixtures::HOST,
    sitelist::{list_root, read_server_json_whole},
    store::served::{self, Start},
    takeover::tests::moved,
};

const NOW: u64 = 1_800_000_000;

/// RED when the listing leaves the copy out that visitors get: the owner takes a server for empty that shows a shop.
#[test]
fn a_moved_server_names_its_copies_and_what_they_hold_until_they_are_over() {
    let (bed, now) = moved();
    let listing = list_root(&now, NOW, Some(HOST)).unwrap();
    let formers = listing.formers();
    let [(_, former)] = formers.as_slice() else { panic!("{formers:?}") };
    assert_eq!((former.answers, former.files, former.runs, former.asks, former.keys.as_slice()), (true, true, true, true, ["APP_KEY".to_string()].as_slice()));
    assert_eq!(former.from, bed.old().site().room_name().unwrap());
    let text = listing.show_text(HOST, NOW, "").unwrap();
    assert!(text.contains("get the copy from the network before; it holds files of its visitors and the secret APP_KEY of its app"), "{text}");
    // What the computer of the owner reads is the same.
    let read = read_server_json_whole(&listing.to_json().to_string()).unwrap().before.unwrap();
    assert_eq!(read, [(**former).clone()]);

    served::note_start(&now, HOST, Start::FromBefore).unwrap();
    assert!(!collect(&now, NOW, None).unwrap()[0].asks, "the owner has answered");
    assert_eq!(collect(&now, NOW, Some("other.example.org")).unwrap(), []);
    served::end_before(&now, HOST).unwrap();
    let over = collect(&now, NOW, None).unwrap();
    let [left] = over.as_slice() else { panic!("{over:?}") };
    assert_eq!((left.over, left.answers, left.runs, left.asks), (true, false, true, false), "its time is over, and the files are in no other folder");
    let said = left.line("web1");
    assert!(said.contains("are still there, and no site uses them") && said.contains("--from-before --proxy web1"), "{said}");
    served::note_start(&now, HOST, Start::Brought).unwrap();
    assert_eq!(collect(&now, NOW, None).unwrap(), [], "the site has them");
}

#[test]
fn a_part_that_cannot_be_read_is_not_taken_for_a_server_without_copies() {
    let said = |before: Value| read(&json!({ "before": before }));
    assert_eq!(read(&json!({})), Ok(Vec::new()), "a server of an earlier version has one folder and no copies");
    assert_eq!(said(json!([])), Ok(Vec::new()));
    assert_eq!(said(json!("the folder is damaged")), Err("the folder is damaged".to_string()));
    for bad in [json!({}), json!(null), json!([{ "host": HOST }]), json!([{ "host": "../x", "from": "x", "answers": true, "shut": null, "waits": null, "files": true, "keys": [], "runs": true, "asks": true, "mail": false, "over": false }])] {
        assert!(said(bad.clone()).is_err(), "{bad}");
    }
}

/// RED when nobody tells the owner that the mail login did not come along: the contact form of the new site fails from the first minute.
#[test]
fn a_mail_server_that_did_not_come_along_is_named() {
    use crate::outside::settings;
    let (bed, now) = moved();
    let mail = |store: &crate::store::Store| {
        let value = json!({ "server": { "host": "mail.example.org", "port": 587, "user": "shop", "password": "secret", "from": "shop@example.org" }, "per_hour": 100, "previews": "hold" });
        settings::keep(store, HOST, &settings::MailSettings::from_json(&value, None).unwrap()).unwrap();
    };
    assert!(!collect(&now, NOW, None).unwrap()[0].mail);
    mail(&bed.old().site().proxy());
    let named = &collect(&now, NOW, None).unwrap()[0];
    assert!(named.mail && named.line("web1").contains("azproxy mail set --site"), "{}", named.line("web1"));
    mail(&now);
    assert!(!collect(&now, NOW, None).unwrap()[0].mail);
}
