//! The recovery kit against a WebDAV server on this computer, with keys that are made up here. No test opens a keychain or a secrets
//! repository.

use std::path::Path;
use std::sync::Arc;

use azlin_clusterkeys::kit::Part;
use azlin_clusterkeys::root::GAP_AFTER_A_COPY;
use azlin_proto::backup::{file_name, TableDump, FORMAT};
use azlin_proto::placement::fixture;
use azlin_proto::placement::map::Rule;
use azlin_proto::placement::sign::{key_trust, verify_row, MapKey};
use azlin_proto::sealed_file::Recipients;
use azlin_proto::units::ByteSize;

use super::*;
use crate::davmock::{serve_listener, Dav};

pub(super) const SERVER: (&str, &str) = ("server", "stand-in-writes");
pub(super) const READER: (&str, &str) = ("reader", "stand-in-reads");
/// The 30th of December 2026, 04:00.
pub(super) const MADE_AT: i64 = 1_798_603_200;
pub(super) const LATER: i64 = MADE_AT + 5 * 86_400;
const SEAL: [u8; 32] = [0x33; 32];
const CURSOR: &str = "groups/000001-ab/offsite.json";

/// A provider that keeps its files in `dir`: one login writes, the other one only reads. Its address.
pub(super) async fn provider(dir: &Path) -> String {
    azinit::util::install_crypto_provider();
    std::fs::create_dir_all(dir.join("azlin")).unwrap();
    let dav = Dav::new(dir, Some(&format!("{}:{}", SERVER.0, SERVER.1)))
        .unwrap()
        .with_reader(&format!("{}:{}", READER.0, READER.1));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/azlin/", listener.local_addr().unwrap());
    tokio::spawn(serve_listener(Arc::new(dav), listener));
    url
}

/// What the secrets repository says about the copy: the login of the servers, which writes.
pub(super) fn target(url: &str) -> OffsiteToml {
    OffsiteToml {
        url: Some(url.to_string()),
        user: Some(SERVER.0.to_string()),
        password: Some(SERVER.1.into()),
        key: Some(azlin_proto::b64(&SEAL).into()),
        ..OffsiteToml::default()
    }
}

pub(super) fn login((user, password): (&str, &str)) -> Asked {
    Asked::Copy(Login {
        user: user.to_string(),
        password: Zeroizing::new(password.to_string()),
    })
}

pub(super) fn kit(copy: OffSite, identity: &Identity) -> RecoveryKit {
    let about = About {
        cluster: ClusterName::parse(fixture::CLUSTER).unwrap(),
        made: UnixSecs::new(MADE_AT),
        copy,
        export: ExportKey::parse(&identity.text()).unwrap(),
    };
    RecoveryKit::make(about, fixture::root(), &mut OsRng).unwrap()
}

/// The databases as a server exports them: the map keys, and one row that a person would miss.
pub(super) fn databases(env: &str, made_at: i64, map_keys: &[KeyRow]) -> Export {
    let text = |t: &str| Value::Text(t.to_string());
    let keys: Vec<Vec<Value>> = map_keys
        .iter()
        .map(|row| {
            vec![
                Value::Integer(row.gen.into()),
                text(&row.pubkey),
                text(&row.vouch),
                Value::Integer(row.activated_at),
                Value::Integer(row.activated_at),
                text(&row.cluster),
                text(&row.uses),
                Value::Integer(row.lowest.into()),
            ]
        })
        .collect();
    let columns =
        |names: &[&str]| -> Vec<String> { names.iter().map(ToString::to_string).collect() };
    Export {
        format: FORMAT.to_string(),
        env: env.to_string(),
        made_at,
        tables: vec![
            TableDump::new(
                "map_keys",
                columns(&[
                    "gen",
                    "pubkey",
                    "vouch",
                    "activated_at",
                    "created_at",
                    "cluster",
                    "uses",
                    "lowest",
                ]),
                &keys,
            ),
            TableDump::new(
                "service_status",
                columns(&["service", "reported_at", "token_until"]),
                &[vec![
                    text("token-server"),
                    Value::Integer(made_at),
                    Value::Integer(LATER),
                ]],
            ),
        ],
    }
}

/// A server puts its export into the copy, sealed to `identity`, under `name`.
pub(super) async fn put_export(copy: &DavClient, export: &Export, identity: &Identity, name: &str) {
    let to = Recipients::parse(std::iter::once(identity.public().as_str())).unwrap();
    let key = ed25519_dalek::SigningKey::from_bytes(&[21; 32]);
    let file = azinit::s3d::turso_export::seal(export, &to, &key).unwrap();
    copy.put_bytes(&format!("{OFFSITE_DIR}{name}"), file.into())
        .await
        .unwrap();
}

/// The servers, the databases and the computer of the operator are gone. What is left is the sheet in the safe, the copy at the provider,
/// and the apps of the customers, which know the name of the root key and the map keys they have seen.
#[tokio::test]
async fn the_kit_and_an_empty_mac_are_enough() {
    let dir = tempfile::tempdir().unwrap();
    let url = provider(dir.path()).await;
    let old_key = fixture::map_key(0);
    let first_row = fixture::vouched(&old_key, MADE_AT);

    // the first day: the kit is made and printed
    let paper = {
        let identity = Identity::generate();
        let copy = off_site(Some(&target(&url)), login(READER)).await.unwrap();
        let kit = kit(copy, &identity);
        // the servers work: sealed metadata, and an export every day
        let server = client(&target(&url)).unwrap();
        server.put_meta(CURSOR, b"up to 4711").await.unwrap();
        for day in [MADE_AT - 86_400, MADE_AT] {
            let export = databases("live", day, std::slice::from_ref(&first_row));
            put_export(&server, &export, &identity, &file_name("live", day)).await;
        }
        kit.to_text()
    };
    // a customer's app, from before
    let app_knows = key_trust(Some(&fixture::issuer()), &[], &[first_row]);

    // the new computer: the sheet, and nobody to ask
    let kit = RecoveryKit::from_text(&paper).unwrap();
    let back = regain(&kit, None, Gone::Stolen, UnixSecs::new(LATER))
        .await
        .unwrap();

    // the databases of the last day, whole
    let named = &back.newest.named;
    assert_eq!(
        (named.env.as_str(), named.name.as_str()),
        ("live", "turso-live-2026-12-30.azlb")
    );
    let expected = databases("live", MADE_AT, app_knows.rows());
    let export: &Export = &back.newest.export;
    assert_eq!(*export, expected);

    // the files: the settings for the new server open the metadata, and that is all they may do
    let OffSite::At(copy) = kit.copy() else {
        panic!("the kit names no copy")
    };
    let restores = client(&settings(copy)).unwrap();
    let cursor = restores
        .get_meta(CURSOR, ByteSize::kib(1))
        .await
        .unwrap()
        .expect("the cursor");
    assert_eq!(&cursor[..], b"up to 4711");
    assert!(restores.put_bytes("x", bytes::Bytes::new()).await.is_err());
    assert!(restores.delete(CURSOR).await.is_err());

    // the apps: they take the maps of the new key without a new connection text, and no longer those of the stolen one
    let NewMapKey { key, row, .. } = &back.map_key;
    let trust = key_trust(
        Some(&fixture::issuer()),
        app_knows.rows(),
        std::slice::from_ref(row),
    );
    let map = fixture::first(fixture::CLUSTER, Rule::ONE_SERVER, LATER);
    let signed = |key: &MapKey| key.sign(&map).unwrap();
    assert_eq!(key.gen, GAP_AFTER_A_COPY);
    assert!(verify_row(&trust, &signed(key), LATER).is_ok());
    assert!(verify_row(&trust, &signed(&old_key), LATER).is_err());

    // the secrets repository: the identity for the keychain is the one of the old computer
    assert_eq!(back.identity.text(), kit.export().entry());
}

/// Without a line of the kit something stays shut, so the kit of the first test holds no more than it needs. Here: the key of the
/// metadata and the identity are those of another cluster.
#[tokio::test]
async fn a_kit_of_another_cluster_opens_neither_the_metadata_nor_the_databases() {
    let dir = tempfile::tempdir().unwrap();
    let url = provider(dir.path()).await;
    let ours = Identity::generate();
    let server = client(&target(&url)).unwrap();
    server.put_meta(CURSOR, b"up to 4711").await.unwrap();
    let export = databases(
        "live",
        MADE_AT,
        &[fixture::vouched(&fixture::map_key(0), MADE_AT)],
    );
    put_export(&server, &export, &ours, &file_name("live", MADE_AT)).await;

    let other_seal = OffsiteToml {
        key: Some(azlin_proto::b64(&[0x44; 32]).into()),
        ..target(&url)
    };
    let copy = off_site(Some(&other_seal), login(READER)).await.unwrap();
    let kit = kit(copy, &Identity::generate());
    let OffSite::At(copy) = kit.copy() else {
        panic!("the kit names no copy")
    };
    let restores = client(&settings(copy)).unwrap();
    assert!(restores.get_meta(CURSOR, ByteSize::kib(1)).await.is_err());
    assert!(regain(&kit, None, Gone::Lost, UnixSecs::new(LATER))
        .await
        .is_err());
}

/// Whoever finds the sheet must not be able to delete the copy.
#[tokio::test]
async fn a_login_that_can_write_does_not_go_into_the_kit() {
    let dir = tempfile::tempdir().unwrap();
    let url = provider(dir.path()).await;
    let writes = off_site(Some(&target(&url)), login(SERVER)).await;
    assert_eq!(
        writes.unwrap_err().to_string(),
        KitError::LoginWrites.to_string()
    );
    // the file with which that was tried is gone again
    let left = std::fs::read_dir(dir.path().join("azlin")).unwrap();
    assert_eq!(left.count(), 0);
    // a provider refuses a wrong password too: that is no login that can only read
    let mistyped = off_site(Some(&target(&url)), login((READER.0, "stand-in-typo"))).await;
    let why = mistyped.unwrap_err().to_string();
    assert!(why.contains("does not read the copy"), "{why}");
    assert!(!why.contains("stand-in-typo"), "{why}");
}

/// A kit without the copy is made only for a cluster that has none.
#[tokio::test]
async fn the_kit_says_no_copy_only_where_there_is_none() {
    let there = target("http://127.0.0.1:9/azlin/");
    assert!(off_site(Some(&there), Asked::NoCopy).await.is_err());
    assert!(off_site(None, login(READER)).await.is_err());
    let none = off_site(None, Asked::NoCopy).await.unwrap();
    assert_eq!(none, OffSite::None);
    let without_key = OffsiteToml { key: None, ..there };
    assert!(off_site(Some(&without_key), login(READER)).await.is_err());

    let kit = kit(none, &Identity::generate());
    let why = regain(&kit, None, Gone::Lost, UnixSecs::new(LATER))
        .await
        .unwrap_err();
    assert!(why.to_string().contains("no file to bring back"), "{why}");
}

/// The provider puts an old export in the place of the newest one. The day inside is signed.
#[tokio::test]
async fn an_older_export_under_a_newer_name_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let url = provider(dir.path()).await;
    let identity = Identity::generate();
    let copy = off_site(Some(&target(&url)), login(READER)).await.unwrap();
    let kit = kit(copy, &identity);
    let server = client(&target(&url)).unwrap();
    let rows = [fixture::vouched(&fixture::map_key(0), MADE_AT)];
    let old = databases("live", MADE_AT - 30 * 86_400, &rows);
    let trial = databases("trial", MADE_AT, &rows);
    for swapped in [old, trial] {
        put_export(&server, &swapped, &identity, &file_name("live", MADE_AT)).await;
        let why = regain(&kit, None, Gone::Lost, UnixSecs::new(LATER))
            .await
            .unwrap_err();
        assert!(why.to_string().contains("another name"), "{why}");
    }
}

#[test]
fn the_newest_export_is_found_by_its_name() {
    let names = |names: &[&str]| -> Vec<String> { names.iter().map(ToString::to_string).collect() };
    let live = names(&[
        "turso-live-2026-12-29.azlb",
        "turso-live-2026-12-30.azlb",
        "turso-live-2026-12-31.azlb.part",
        "turso-live-2026-13-31.azlb",
        "turso-2026-12-31.azlb",
        "notes.txt",
    ]);
    let newest = newest_of(&live, None).unwrap();
    assert_eq!(newest.name, "turso-live-2026-12-30.azlb");
    assert_eq!(newest.day, MADE_AT - MADE_AT % 86_400);

    let two = names(&[
        "turso-live-2026-12-30.azlb",
        "turso-live-eu-2026-12-31.azlb",
    ]);
    let why = newest_of(&two, None).unwrap_err().to_string();
    assert!(why.contains("live, live-eu"), "{why}");
    for (env, day) in [("live", "2026-12-30"), ("live-eu", "2026-12-31")] {
        let one = newest_of(&two, Some(env)).unwrap();
        assert_eq!(one.name, format!("turso-{env}-{day}.azlb"));
    }
    assert!(newest_of(&two, Some("trial")).is_err());
    assert!(newest_of(&[], None).is_err());
}

/// At the founding the provider has no folder for the copy yet, and an answer to a write says neither yes nor no.
#[tokio::test]
async fn a_folder_that_is_missing_is_made_before_the_login_is_tried() {
    let dir = tempfile::tempdir().unwrap();
    let url = provider(dir.path()).await;
    std::fs::remove_dir(dir.path().join("azlin")).unwrap();
    let why = off_site(Some(&target(&url)), login(SERVER)).await;
    let why = why.unwrap_err().to_string();
    assert!(why.contains("make this folder"), "{why}");
}

/// Once a year the operator holds the sheet against the cluster.
#[tokio::test]
async fn an_old_sheet_is_told_what_no_longer_fits() {
    let dir = tempfile::tempdir().unwrap();
    let url = provider(dir.path()).await;
    let identity = Identity::generate();
    let copy = off_site(Some(&target(&url)), login(READER)).await.unwrap();
    let kit = kit(copy, &identity);
    let server = client(&target(&url)).unwrap();
    let rows = [fixture::vouched(&fixture::map_key(0), MADE_AT)];
    let trust = key_trust(Some(&fixture::issuer()), &[], &rows);
    let now = target(&url);
    let check = |target| check(&kit, fixture::issuer(), &trust, target);

    // no server has made an export yet: that is no "fits"
    assert_eq!(check(Some(&now)).await.unwrap(), [Misfit::ExportNotTried]);
    let export = databases("live", MADE_AT, &rows);
    put_export(&server, &export, &identity, &file_name("live", MADE_AT)).await;
    let fits = check(Some(&now)).await.unwrap();
    assert!(fits.is_empty(), "{fits:?}");

    // the servers seal the next export to another computer, and their copy got another key
    let export = databases("live", LATER, &rows);
    let stranger = Identity::generate();
    put_export(&server, &export, &stranger, &file_name("live", LATER)).await;
    let changed = OffsiteToml {
        key: Some(azlin_proto::b64(&[0x44; 32]).into()),
        ..target(&url)
    };
    assert_eq!(
        check(Some(&changed)).await.unwrap(),
        [Misfit::OtherSeal, Misfit::ExportStaysClosed]
    );
    assert_eq!(
        check(None).await.unwrap(),
        [Misfit::CopyGone, Misfit::ExportStaysClosed]
    );
}

/// The servers seal to a list of keys. A kit of a computer that is not in it would open no export.
#[test]
fn a_computer_that_the_servers_do_not_seal_to_makes_no_kit() {
    let ours = Identity::generate();
    let other = Identity::generate();
    let lines = [other.public(), format!("age1stand-in {}", ours.public())];
    assert!(opens_the_exports(&ours, &lines).is_ok());
    assert!(opens_the_exports(&ours, &lines[..1]).is_err());
    assert!(opens_the_exports(&ours, &[]).is_err());
}

/// What the window sends. A mistake in it is not repeated in the answer: it would be a piece of the password.
#[test]
fn the_window_hands_over_a_password_and_a_sheet() {
    let typed = Typed::parse(r#"{"password":"stand-in-reads"}"#).unwrap();
    assert_eq!(typed.password.unwrap().expose(), "stand-in-reads");
    assert!(typed.sheet.is_none());
    let none = Typed::parse(" ").unwrap();
    assert!(none.password.is_none() && none.sheet.is_none());
    for wrong in [r#"{"passwort":"stand-in-reads"}"#, r#""stand-in-reads""#] {
        let why = Typed::parse(wrong).unwrap_err().to_string();
        assert!(!why.contains("stand-in-reads"), "{why}");
    }
}

/// The old sheet of another cluster would give this one a second root key, and no app would know its maps.
#[test]
fn a_new_sheet_is_made_from_the_sheet_of_the_same_cluster() {
    let ours = kit(OffSite::None, &Identity::generate());
    assert!(of_this_cluster(&ours, Some(fixture::issuer())).is_ok());
    // a computer that has no map key yet
    assert!(of_this_cluster(&ours, None).is_ok());
    let other_root = fixture::issuer_for(&fixture::root_of(2), fixture::CLUSTER);
    let other_name = fixture::issuer_for(&fixture::root(), "eu2");
    for other in [other_root, other_name] {
        assert!(of_this_cluster(&ours, Some(other)).is_err());
    }
}

/// The window prints the sheet, and a log shows its names only.
#[test]
fn a_sheet_reads_back_and_shows_no_key_in_a_log() {
    let kit = kit(OffSite::None, &Identity::generate());
    let sheet = Sheet::of(&kit);
    let codes: Vec<&str> = sheet.codes().iter().map(|code| code.as_str()).collect();
    for again in [read(sheet.text()), read(&codes.join("\n"))] {
        assert_eq!(*again.unwrap().to_text(), *kit.to_text());
    }
    assert_eq!(Sheet::read(&codes.join("\n")), Ok(sheet.clone()));
    assert_eq!(format!("{sheet:?}"), format!("Sheet(eu1, {})", kit.root()));
    let why = read("azlin-recovery-kit-1 cluster: eu1").unwrap_err();
    assert!(!why.to_string().contains("eu1"), "{why}");
}

/// The parts without which the first test ends early: the root key, address and login of the copy, its key, and the key of the exports.
#[tokio::test]
async fn the_sheet_has_a_line_for_each_part_of_the_way_back() {
    let dir = tempfile::tempdir().unwrap();
    let url = provider(dir.path()).await;
    let copy = off_site(Some(&target(&url)), login(READER)).await.unwrap();
    let text = kit(copy, &Identity::generate()).to_text();
    for part in [
        Part::Root,
        Part::CopyUrl,
        Part::CopyUser,
        Part::CopyPassword,
        Part::CopySeal,
        Part::Export,
    ] {
        assert!(text.contains(&format!("\n{}: ", part.name())), "{part:?}");
    }
    // the login of the servers, which can write, is not on it
    assert!(!text.contains(SERVER.1));
}
