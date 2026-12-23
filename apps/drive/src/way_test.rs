use std::sync::Arc;

use azcloud_kit::operators::test_cluster;
use azul_storage::{
    config::{DriveAuth, DriveEntry, DriveLocation},
    keyring::{KeyringNamespace, MemoryKeyring},
    testing::TempDir,
};

use super::*;

const AZLINS: &str = "https://token.azlin.io";
const THEIRS: &str = "http://127.0.0.1:8081";

fn keyring(dir: &TempDir) -> SharedKeyring {
    SharedKeyring::with_lock_root(Arc::new(MemoryKeyring::new()), KeyringNamespace::azlin_shared(), dir.path())
}

fn drive() -> DriveEntry {
    DriveEntry {
        id: String::from("d_1"),
        name: String::from("Photos"),
        location: DriveLocation::S3 {
            endpoint: String::from("http://127.0.0.1:9000"),
            region: String::from("eu"),
            bucket: String::from("d-1"),
            path_style: true,
            auth: DriveAuth::Azlin {
                drive_id: String::from("d_1"),
                account_url: String::new(),
                encrypted: false,
                key_id: None,
            },
        },
    }
}

#[test]
fn a_drives_way_is_its_operators_or_a_question_and_never_azlins() {
    let dir = TempDir::new("azdrive-way");
    let keyring = keyring(&dir);
    let known = KnownOperators::default();
    let card = test_cluster(THEIRS).unwrap();
    let mut entry = drive();
    let (_, place) = crate::periods::azlin_drive(&entry, Some(AZLINS)).unwrap();
    assert_eq!((place.as_str(), operator_of(&place)), (AZLINS, None));
    assert_eq!(Way::to(&place, &keyring).unwrap().server().unwrap().base(), AZLINS);

    entry.set_operator(card.id());
    let (_, place) = crate::periods::azlin_drive(&entry, Some(AZLINS)).unwrap();
    assert_eq!((place.as_str(), operator_of(&place)), (place_of(card.id()).as_str(), Some(card.id())));
    assert!(Way::to(&place, &keyring).is_err(), "no card here: a question");
    assert!(known.way(&place, &keyring).is_err() && known.get(card.id()).is_none());

    keyring.operators().add(&card).unwrap();
    let way = known.way(&place, &keyring).unwrap();
    let server = way.server().unwrap();
    assert_eq!((server.base(), server.reference()), (THEIRS, place));
    assert_eq!(known.get(card.id()).as_ref(), Some(card.trust()));
}

#[test]
fn an_operator_that_was_taken_off_is_known_no_longer() {
    let dir = TempDir::new("azdrive-way-gone");
    let keyring = keyring(&dir);
    let known = KnownOperators::default();
    let card = test_cluster(THEIRS).unwrap();
    keyring.operators().add(&card).unwrap();
    assert!(known.read(card.id(), &keyring).is_ok() && known.get(card.id()).is_some());
    keyring.operators().remove(card.id()).unwrap();
    let why = known.read(card.id(), &keyring).unwrap_err();
    assert!(matches!(why, OperatorProblem::NotAdded { .. }));
    assert_ne!(problem_text(&why), Text::default());
    assert!(known.get(card.id()).is_none());
}
