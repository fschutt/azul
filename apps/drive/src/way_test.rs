use std::sync::Arc;

use azcloud_kit::{
    operators::{bind, test_cluster},
    DriveToken, Grant,
};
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
    let _words = crate::l10n::in_english();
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

/// This computer's session of the drive `d_1`, of `operator` (`None`: Azlin).
fn session(operator: Option<&str>) -> String {
    AzlinSession {
        drive_id: String::from("d_1"),
        drive_token: DriveToken::new(&bind(operator, "dt_1")),
        access_key_id: String::from("AK"),
        secret_access_key: String::from("SK"),
        session_token: None,
        expires_at: None,
        grant: Grant::default(),
    }
    .to_keyring_secret()
}

/// An issue key and a recovery code's signature name no operator. Whatever drives.json was made to say, they go only where
/// the drive's own token belongs.
#[test]
fn the_drive_list_does_not_choose_who_gets_a_drives_issue_key() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("azdrive-way-list");
    let keyring = keyring(&dir);
    let card = test_cluster(THEIRS).unwrap();
    keyring.operators().add(&card).unwrap();
    let theirs = place_of(card.id());
    let to = |place: &str, without| Way::of_drive("d_1", place, &keyring, without).map(|way| way.url);
    let both = [WithoutToken::Refused, WithoutToken::Told];

    assert!(to(AZLINS, WithoutToken::Refused).is_err(), "no token of the drive here: only a told person sends");
    assert_eq!(to(&theirs, WithoutToken::Told).unwrap(), THEIRS);
    keyring.set(&keyring_key("d_1"), &session(None)).unwrap();
    for without in both {
        assert_eq!(to(AZLINS, without).unwrap(), AZLINS);
        assert!(to(&theirs, without).is_err(), "Azlin's drive, the list names another");
    }
    keyring.set(&keyring_key("d_1"), &session(Some(card.id()))).unwrap();
    for without in both {
        assert_eq!(to(&theirs, without).unwrap(), THEIRS);
        assert!(to(AZLINS, without).is_err(), "another's drive, the list names Azlin");
        assert!(to(&place_of(&"cd".repeat(32)), without).is_err());
    }
}

/// The dialogs that ask for a recovery code always say where its signature goes: to Azlin, or to whom else.
#[test]
fn the_dialog_names_where_a_code_goes() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("azdrive-way-told");
    let known = KnownOperators::default();
    let card = test_cluster(THEIRS).unwrap();
    let mark = azcloud_kit::operators::fingerprint(card.id());
    assert!(t_text(&goes_to(None, &known)).contains("Azlin"));
    assert!(t_text(&goes_to(Some(card.id()), &known)).contains(&mark));
    let keyring = keyring(&dir);
    keyring.operators().add(&card).unwrap();
    known.read(card.id(), &keyring).unwrap();
    let said = t_text(&goes_to(Some(card.id()), &known));
    assert!(said.contains(&mark) && said.contains(card.trust().name()), "{said}");
}
