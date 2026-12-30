//! The storage stand-in refuses what a storage refuses. The real S3 client asks it, so a stand-in that let
//! everything through would fail here.

use azdrive_cli::transport::UreqTransport;
use azul_storage::{ops, Credentials, Drive, DriveError, ListRequest, Precondition, S3Config, S3Drive};

use crate::drive_store_sim::{Allow, DriveStore, Rights};

fn store() -> (DriveStore, String) {
    let store = DriveStore::new("d-1");
    let (endpoint, _) = store.serve("127.0.0.1:0").unwrap();
    store.add_key("FULL", "full-secret", Rights::Full);
    store.add_key("ADD", "add-secret", Rights::Add(".azlin/drop/".to_string()));
    store.add_key("READ", "read-secret", Rights::Read);
    (store, endpoint)
}

fn drive(endpoint: &str, id: &str, secret: &str) -> S3Drive {
    let config = S3Config { endpoint: endpoint.to_string(), region: "auto".to_string(), bucket: "d-1".to_string(), path_style: true };
    S3Drive::new(config, Credentials::new(id, secret), Box::new(UreqTransport::new())).unwrap()
}

fn status<T: std::fmt::Debug>(result: Result<T, DriveError>) -> u16 {
    match result.unwrap_err() {
        DriveError::Service(e) => e.status,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_full_key_puts_lists_reads_and_deletes_names_of_every_kind() {
    let (_store, endpoint) = store();
    let full = drive(&endpoint, "FULL", "full-secret");
    let names = ["mail/Inbox/a.eml", "mail/.state/a/box/anna%40example.org", "mail/Kunden & Co/ü b.eml"];
    for name in names {
        full.put(name, name.as_bytes()).unwrap();
        assert_eq!(full.get(name).unwrap(), name.as_bytes());
    }
    let mut found: Vec<String> = ops::list_all(&full, "").unwrap().into_iter().map(|o| o.key).collect();
    found.sort();
    let mut wanted = names.map(str::to_string).to_vec();
    wanted.sort();
    assert_eq!(found, wanted);
    full.delete(names[0]).unwrap();
    assert!(matches!(full.get(names[0]), Err(DriveError::NotFound { .. })));
}

#[test]
fn a_key_that_may_only_add_does_nothing_else() {
    let (store, endpoint) = store();
    drive(&endpoint, "FULL", "full-secret").put("mail/Inbox/a.eml", b"mail").unwrap();
    let add = drive(&endpoint, "ADD", "add-secret");
    add.put_if(".azlin/drop/x", b"one", &Precondition::Absent).unwrap();
    // writing over it: refused by the condition of the request, and by the rights without it
    assert!(matches!(add.put_if(".azlin/drop/x", b"two", &Precondition::Absent), Err(DriveError::Conflict { .. })));
    assert_eq!(status(add.put(".azlin/drop/x", b"two")), 403);
    assert_eq!(store.object(".azlin/drop/x").as_deref(), Some(&b"one"[..]));
    for refused in [status(add.get(".azlin/drop/x")), status(add.head("mail/Inbox/a.eml")), status(add.delete(".azlin/drop/x")), status(add.list(&ListRequest::recursive(".azlin/drop/"))), status(add.put("mail/Inbox/b.eml", b"x")), status(add.copy("mail/Inbox/a.eml", ".azlin/drop/y"))] {
        assert_eq!(refused, 403);
    }
    assert_eq!(store.names("").len(), 2);
}

#[test]
fn a_wrong_secret_a_revoked_key_and_a_reader_who_writes_are_refused() {
    let (store, endpoint) = store();
    assert_eq!(status(drive(&endpoint, "FULL", "wrong").put("a", b"x")), 403);
    assert_eq!(status(drive(&endpoint, "READ", "read-secret").put("a", b"x")), 403);
    let add = drive(&endpoint, "ADD", "add-secret");
    add.put_if(".azlin/drop/1", b"x", &Precondition::Absent).unwrap();
    store.revoke_key("ADD");
    assert_eq!(status(add.put_if(".azlin/drop/2", b"x", &Precondition::Absent)), 403);
    assert_eq!(store.names("").len(), 1);
}

/// What S3 does and a kind stand-in would hide.
#[test]
fn a_plain_right_to_write_writes_over_and_a_missing_object_is_refused_to_who_may_not_list() {
    let (store, endpoint) = store();
    store.add_key("PLAIN", "plain-secret", Rights::Mix(vec![Allow { prefix: ".azlin/drop/".to_string(), write: true, ..Allow::default() }]));
    store.add_key("SEES", "sees-secret", Rights::Mix(vec![Allow { read: true, ..Allow::default() }]));
    let plain = drive(&endpoint, "PLAIN", "plain-secret");
    plain.put(".azlin/drop/x", b"one").unwrap();
    plain.put(".azlin/drop/x", b"two").unwrap();
    assert_eq!(store.object(".azlin/drop/x").as_deref(), Some(&b"two"[..]));
    let sees = drive(&endpoint, "SEES", "sees-secret");
    assert_eq!(sees.get(".azlin/drop/x").unwrap(), b"two");
    assert_eq!(status(sees.head(".azlin/drop/y")), 403);
    store.set_other_etags(true);
    let tag = plain.put_if(".azlin/drop/z", b"three", &Precondition::Absent).unwrap().unwrap();
    assert_ne!(tag, azul_storage::s3::object_etag(b"three"));
}
