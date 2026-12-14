//! "Package as page" and `/deploy` without a window: which proxy and where the file goes, the owner key in a keyring, the file the proxy
//! opens, the words for what is wrong, and the folder of a template.

use std::sync::Arc;

use azlin_sdt::{
    keys::public_text,
    reader::{Container, OpenOptions},
    suite::Suite,
    BridgeKey, OwnerKeys,
};
use azul_storage::{
    config::{DriveAuth, DriveLocation},
    keyring::{GatedKeyring, KeyringGate, MemoryKeyring},
    testing::TempDir,
    LocalDrive,
};

use super::*;

/// A keyring that answers every call with one error.
struct Refusing(KeyringError);

impl KeyringStore for Refusing {
    fn get(&self, _key: &str) -> Result<Option<String>, KeyringError> {
        Err(self.0.clone())
    }

    fn set(&self, _key: &str, _secret: &str) -> Result<(), KeyringError> {
        Err(self.0.clone())
    }

    fn delete(&self, _key: &str) -> Result<(), KeyringError> {
        Err(self.0.clone())
    }
}

struct Bench {
    dir: TempDir,
    home: PathBuf,
    drive_root: PathBuf,
    bridge: BridgeKey,
}

/// A folder `site` of a drive, a home folder of azproxy without a proxy, and the key of a proxy.
fn bench() -> Bench {
    let dir = TempDir::new("azdrive-page");
    let home = dir.path().join("home");
    let drive_root = dir.path().join("drive");
    fs::create_dir_all(drive_root.join("site")).unwrap();
    fs::write(drive_root.join("site/index.html"), b"<h1>front</h1>").unwrap();
    Bench { dir, home, drive_root, bridge: BridgeKey::generate(Suite::V1, &mut OsRng).unwrap() }
}

/// The identity of the folder of the drive of the bench, as a record of a proxy that is on this computer spells it.
fn bench_identity(bench: &Bench) -> String {
    azlin_sdt::proxy::folder_drive(azlin_sdt::proxy::THIS_COMPUTER, &bench.drive_root.display().to_string())
}

/// The drive of the bench as AzDrive lists it.
fn bench_drive(bench: &Bench) -> DriveFact {
    fact(0, "Sites", &DriveLocation::Local { root: bench.drive_root.display().to_string() }, false)
}

/// A bucket as AzDrive lists it.
fn bucket_fact(index: usize, name: &str, encrypted: bool) -> DriveFact {
    let location = DriveLocation::S3 { endpoint: String::from("https://s3.example.org"), region: String::from("auto"), bucket: String::from("b"), path_style: true, auth: DriveAuth::Keyring };
    fact(index, name, &location, encrypted)
}

const BUCKET: &str = "bucket https://s3.example.org b";

/// A proxy of this name that follows `object` (when there is one) in the drive of the bench (a link names no drive).
fn install(bench: &Bench, name: &str, object: Option<&str>) {
    let identity = bench_identity(bench);
    let drive = object.filter(|object| !object.starts_with("https://")).map(|_| identity.as_str());
    install_in(bench, name, object, drive);
}

/// A proxy of this name that follows `object` (when there is one) in the drive with this identity (when there is one).
fn install_in(bench: &Bench, name: &str, object: Option<&str>, drive: Option<&str>) {
    let mut text = format!(
        "{}\nlogin deploy@example.org\nssh-port 22\nkey /home/me/.ssh/id_ed25519\nbind 0.0.0.0\nport 8080\nbridge-public {}\nversion azproxy_0.1.0\n",
        azlin_sdt::proxy::RECORD_HEADER,
        public_text(&bench.bridge.slot_public())
    );
    if let Some(object) = object {
        text.push_str(&format!("object {object}\n"));
    }
    if let Some(drive) = drive {
        text.push_str(&format!("drive {drive}\n"));
    }
    fs::create_dir_all(bench.home.join("proxies")).unwrap();
    fs::write(bench.home.join("proxies").join(name), text).unwrap();
}

fn ask(bench: &Bench, deploy: bool) -> Ask {
    Ask { home: bench.home.clone(), folder: bench.drive_root.join("site"), drive_root: bench.drive_root.clone(), drives: vec![bench_drive(bench)], deploy, proxy: None, site: None }
}

fn keys_of(phrase: &Phrase) -> &str {
    phrase.key.as_str()
}

fn arg(phrase: &Phrase, name: &str) -> String {
    phrase.get(name).map(ToString::to_string).unwrap_or_default()
}

#[test]
fn without_a_proxy_the_words_say_how_to_install_one_and_several_say_which() {
    let bench = bench();
    let said = plan(&ask(&bench, false)).unwrap_err();
    assert_eq!(keys_of(&said), "azdrive-page-no-proxy");
    install(&bench, "web", None);
    install(&bench, "blog", None);
    let said = plan(&ask(&bench, false)).unwrap_err();
    assert_eq!(keys_of(&said), "azdrive-page-many-proxies");
    assert_eq!(arg(&said, "names"), "blog, web");
    let said = plan(&Ask { proxy: Some(String::from("shop")), ..ask(&bench, false) }).unwrap_err();
    assert_eq!(keys_of(&said), "azdrive-page-unknown-proxy");
    assert_eq!(arg(&said, "name"), "shop");
    let named = plan(&Ask { proxy: Some(String::from("web")), ..ask(&bench, false) }).unwrap();
    assert_eq!(named.target.name, "web");
    fs::write(bench.home.join("proxies/broken"), "not a record").unwrap();
    let said = plan(&Ask { proxy: Some(String::from("broken")), ..ask(&bench, false) }).unwrap_err();
    assert_eq!(keys_of(&said), "azdrive-page-record-bad");
}

#[test]
fn the_file_goes_next_to_the_folder_or_where_the_proxy_follows() {
    let bench = bench();
    install(&bench, "web", Some("pages/site.sdt"));
    let beside = plan(&ask(&bench, false)).unwrap();
    assert_eq!(beside.delivery, Delivery::NextToFolder);
    assert_eq!(beside.out, bench.drive_root.join("site.sdt"));
    let placed = plan(&ask(&bench, true)).unwrap();
    assert_eq!(placed.delivery, Delivery::Place { object: String::from("pages/site.sdt"), drive: String::from("Sites"), root: bench.drive_root.clone() });
    assert_eq!(placed.out, bench.drive_root.join("pages/site.sdt"));
    install(&bench, "web", Some("https://drive.azlin.io/l/abcdefghijkl"));
    let linked = plan(&ask(&bench, true)).unwrap();
    assert_eq!(linked.delivery, Delivery::Link { link: String::from("https://drive.azlin.io/l/abcdefghijkl") });
    assert_eq!(linked.out, bench.drive_root.join("site.sdt"), "a link is published by hand: the file is made next to the folder");
    install(&bench, "web", None);
    let said = plan(&ask(&bench, true)).unwrap_err();
    assert_eq!(keys_of(&said), "azdrive-page-not-connected");
    assert_eq!(arg(&said, "name"), "web");
    install(&bench, "web", Some("site/page.sdt"));
    let said = plan(&ask(&bench, true)).unwrap_err();
    assert_eq!(keys_of(&said), "azdrive-page-inside", "a page is never written into the folder it packages");
}

#[test]
fn a_page_is_made_for_the_proxy_signed_with_a_key_that_stays_in_the_keyring() {
    let _words = crate::l10n::in_english();
    let bench = bench();
    install(&bench, "web", Some("pages/site.sdt"));
    let keyring = MemoryKeyring::new();
    let planned = plan(&ask(&bench, true)).unwrap();
    let made = package(&planned, &keyring, 1_800_000_000, &mut OsRng).unwrap();
    assert_eq!((made.packaged.files, made.packaged.version), (1, 1_800_000_000));
    let text = keyring.get(OWNER_ITEM).unwrap().expect("the key is in the keyring");
    let owner = OwnerKeys::from_text(&text).unwrap();
    assert_eq!(made.packaged.publisher, owner.signer_public());
    assert!(!bench.home.join("owner.key").exists(), "no key file is made");
    let bytes = fs::read(bench.drive_root.join("pages/site.sdt")).unwrap();
    let opened = Container::open(bytes, &*bench.bridge.slot_secret, &OpenOptions::default()).unwrap();
    assert_eq!(opened.signed_by(), Some(owner.signer_public()), "the proxy opens it and sees the owner's signature");
    assert_eq!(opened.manifest().name, "site");
    let said = made.said();
    assert_eq!(keys_of(&said), "azdrive-page-made");
    assert_eq!((arg(&said, "name"), arg(&said, "files"), arg(&said, "proxy")), ("site".into(), "1".into(), "web".into()));
    assert_eq!(keys_of(&made.next()), "azdrive-page-next-place");
    // The second page has the same key and the same id of the site.
    let again = package(&planned, &keyring, 1_800_000_100, &mut OsRng).unwrap();
    assert_eq!((again.packaged.publisher, again.packaged.site_id), (made.packaged.publisher, made.packaged.site_id));
    assert_eq!(keyring.names(), [OWNER_ITEM]);
}

#[test]
fn a_file_made_next_to_the_folder_says_what_to_do_with_it() {
    let bench = bench();
    install(&bench, "web", None);
    let keyring = MemoryKeyring::new();
    let made = package(&plan(&ask(&bench, false)).unwrap(), &keyring, 1_800_000_000, &mut OsRng).unwrap();
    assert!(bench.drive_root.join("site.sdt").is_file());
    let next = made.next();
    assert_eq!(keys_of(&next), "azdrive-page-next-file");
    assert_eq!(arg(&next, "file"), bench.drive_root.join("site.sdt").display().to_string());
    install(&bench, "web", Some("https://drive.azlin.io/l/abcdefghijkl"));
    let linked = package(&plan(&ask(&bench, true)).unwrap(), &keyring, 1_800_000_000, &mut OsRng).unwrap();
    assert_eq!(keys_of(&linked.next()), "azdrive-page-next-link");
}

#[test]
fn a_key_file_of_an_earlier_azproxy_is_not_passed_over_by_a_new_key() {
    let bench = bench();
    install(&bench, "web", Some("pages/site.sdt"));
    fs::write(bench.home.join("owner.key"), "azproxy-owner-key 1\n").unwrap();
    let keyring = MemoryKeyring::new();
    let said = package(&plan(&ask(&bench, true)).unwrap(), &keyring, 1_800_000_000, &mut OsRng).unwrap_err();
    assert_eq!(said.keys(), ["azdrive-page-old-key-file"]);
    assert!(keyring.names().is_empty(), "no second key is made beside the one of the file");
    assert!(!bench.drive_root.join("pages/site.sdt").exists());
}

#[test]
fn a_keyring_that_does_not_answer_has_words_and_leaves_nothing_behind() {
    let bench = bench();
    install(&bench, "web", Some("pages/site.sdt"));
    let planned = plan(&ask(&bench, true)).unwrap();
    let closed = GatedKeyring::new(MemoryKeyring::new(), KeyringGate::closed());
    let cases: [(&dyn KeyringStore, &str); 5] = [
        (&Refusing(KeyringError::Unavailable), "azdrive-page-no-keyring"),
        (&Refusing(KeyringError::Denied), "azdrive-page-key-denied"),
        (&Refusing(KeyringError::Deferred), "azdrive-page-key-closed"),
        (&Refusing(KeyringError::Failed(String::from("locked"))), "azdrive-page-key-failed"),
        (&closed, "azdrive-page-key-closed"),
    ];
    for (store, key) in cases {
        let said = package(&planned, store, 1_800_000_000, &mut OsRng).unwrap_err();
        assert_eq!(said.keys(), [key]);
    }
    assert!(!bench.drive_root.join("pages").exists(), "nothing was written");
    assert!(!bench.home.join("sites").exists(), "no id of a site was made");
}

#[test]
fn a_folder_the_packager_refuses_has_words_and_no_half_written_file() {
    let bench = bench();
    install(&bench, "web", Some("pages/site.sdt"));
    let keyring = MemoryKeyring::new();
    fs::write(bench.drive_root.join("site/.env"), b"KEY=1").unwrap();
    let said = package(&plan(&ask(&bench, true)).unwrap(), &keyring, 1_800_000_000, &mut OsRng).unwrap_err();
    assert_eq!(said.keys(), ["azdrive-page-err-secret"]);
    assert!(said.phrase("azdrive-page-err-secret").is_some_and(|phrase| arg(phrase, "detail").contains("/.env")));
    assert!(!bench.drive_root.join("pages/site.sdt").exists());
    let leftovers = fs::read_dir(bench.drive_root.join("pages")).map_or(0, |entries| entries.flatten().count());
    assert_eq!(leftovers, 0, "no part file is left");
    fs::remove_file(bench.drive_root.join("site/.env")).unwrap();
    let mut gone = ask(&bench, true);
    gone.folder = bench.drive_root.join("missing");
    let said = package(&plan(&gone).unwrap(), &keyring, 1_800_000_000, &mut OsRng).unwrap_err();
    assert_eq!(said.keys(), ["azdrive-page-err-io"]);
}

#[test]
fn the_folder_of_a_page_is_the_selected_folder_else_the_open_one_and_never_a_whole_drive() {
    assert_eq!(source_prefix(Some("site/"), "docs/").unwrap(), "site/");
    assert_eq!(source_prefix(None, "docs/site/").unwrap(), "docs/site/");
    assert_eq!(source_prefix(None, ""), Err("azdrive-why-page-root"));
    assert_eq!(source_prefix(None, "/"), Err("azdrive-why-page-root"));
    assert_eq!(source_prefix(Some("/"), "docs/"), Err("azdrive-why-page-root"));
}

#[test]
fn the_words_after_deploy_are_the_proxy_and_the_site_and_no_more() {
    assert_eq!(words_of("").unwrap(), (None, None));
    assert_eq!(words_of("  web ").unwrap(), (Some(String::from("web")), None));
    assert_eq!(words_of("web pages.example.org").unwrap(), (Some(String::from("web")), Some(String::from("pages.example.org"))));
    assert_eq!(keys_of(&words_of("a b c").unwrap_err()), "azdrive-page-args-many");
    assert_eq!(keys_of(&words_of(&"x".repeat(ARGS_MAX + 1)).unwrap_err()), "azdrive-page-args-long");
}

#[test]
fn a_template_makes_its_folder_and_its_files_and_overwrites_nothing() {
    let dir = TempDir::new("azdrive-template");
    let drive = LocalDrive::new(dir.path().join("drive"));
    assert_eq!(make_template(&drive, 0, "My page/").unwrap(), "My page/");
    let index = fs::read_to_string(dir.path().join("drive/My page/index.html")).unwrap();
    assert!(index.contains("<h1>"), "{index}");
    assert!(dir.path().join("drive/My page/style.css").is_file());
    fs::write(dir.path().join("drive/My page/index.html"), "mine").unwrap();
    let again = make_template(&drive, 0, "My page/");
    assert!(again.is_err(), "a file that is there is not written over");
    assert_eq!(fs::read_to_string(dir.path().join("drive/My page/index.html")).unwrap(), "mine");
    assert!(make_template(&drive, 99, "Nothing/").is_err(), "a template that is none makes no folder");
    assert!(!dir.path().join("drive/Nothing").exists());
}

#[test]
fn a_job_says_what_it_needs_and_runs_on_its_own() {
    let bench = bench();
    install(&bench, "web", Some("pages/site.sdt"));
    let drive: Arc<dyn Drive> = Arc::new(LocalDrive::new(bench.dir.path().join("templates")));
    let template = PageJob::Template { drive, index: 0, key: String::from("Fresh/") };
    assert!(!template.needs_owner_key(), "a template folder asks no keyring");
    assert!(template.cuts_data());
    let keyring = MemoryKeyring::new();
    assert!(matches!(template.run(&keyring), PageDone::Template(Ok(key)) if key == "Fresh/"));
    assert!(keyring.names().is_empty());
    let package = PageJob::Package { plan: Box::new(plan(&ask(&bench, true)).unwrap()), upload: None, now: 1_800_000_000 };
    assert!(package.needs_owner_key());
    assert!(package.cuts_data());
    match package.run(&keyring) {
        PageDone::Page(made) => assert!(made.is_ok(), "{made:?}"),
        other @ PageDone::Template(_) => panic!("{other:?}"),
    }
    assert_eq!(keyring.names(), [OWNER_ITEM]);
}

#[test]
fn a_proxy_gets_a_file_only_in_the_drive_its_record_names() {
    let bench = bench();
    let said = |ask: &Ask| plan(ask).unwrap_err();
    // A record of an earlier azproxy names no drive: nothing is guessed.
    install_in(&bench, "web", Some("pages/site.sdt"), None);
    let phrase = said(&ask(&bench, true));
    assert_eq!(keys_of(&phrase), "azdrive-page-drive-unrecorded");
    assert_eq!((arg(&phrase, "proxy"), arg(&phrase, "object")), ("web".into(), "pages/site.sdt".into()));
    assert!(plan(&ask(&bench, false)).is_ok(), "a file next to the folder needs no drive");
    // A bucket AzDrive does not have, and the same folder name on another computer, are not the open drive.
    let same_path = format!("folder example.org {}", bench.drive_root.display());
    for other in [BUCKET, "folder example.org /srv/drive", same_path.as_str()] {
        install_in(&bench, "web", Some("pages/site.sdt"), Some(other));
        let phrase = said(&ask(&bench, true));
        assert_eq!(keys_of(&phrase), "azdrive-page-drive-unknown", "{other}");
        assert_eq!(arg(&phrase, "drive"), other);
        assert_eq!(arg(&phrase, "proxy"), "web");
    }
    assert!(!bench.drive_root.join("pages").exists(), "nothing was written");
    // A drive that is encrypted cannot be read by a proxy.
    install_in(&bench, "web", Some("pages/site.sdt"), Some(BUCKET));
    let vault = Ask { drives: vec![bench_drive(&bench), bucket_fact(1, "Vault", true)], ..ask(&bench, true) };
    let phrase = said(&vault);
    assert_eq!(keys_of(&phrase), "azdrive-page-drive-encrypted");
    assert_eq!(arg(&phrase, "drive"), "Vault");
}

#[test]
fn the_drive_of_the_record_is_found_among_the_drives_by_what_it_is_and_not_by_its_name_or_place() {
    let bench = bench();
    install_in(&bench, "web", Some("pages/site.sdt"), Some(BUCKET));
    let with = |drives: Vec<DriveFact>| Ask { drives, ..ask(&bench, true) };
    // A bucket without the encryption: an upload, by the drive that is the second in the list; the file is made next to the folder.
    let planned = plan(&with(vec![bench_drive(&bench), bucket_fact(1, "Shop bucket", false)])).unwrap();
    assert_eq!(planned.delivery, Delivery::Upload { object: String::from("pages/site.sdt"), drive: String::from("Shop bucket"), index: 1 });
    assert_eq!(planned.out, bench.drive_root.join("site.sdt"));
    // The plain drive wins over an encrypted one of the same bucket.
    let both = plan(&with(vec![bucket_fact(0, "Vault", true), bucket_fact(1, "Plain", false)])).unwrap();
    assert!(matches!(&both.delivery, Delivery::Upload { drive, index: 1, .. } if drive == "Plain"), "{:?}", both.delivery);
    // The endpoint is the same bucket in any case and with a closing slash.
    let location = DriveLocation::S3 { endpoint: String::from("HTTPS://S3.Example.org/"), region: String::new(), bucket: String::from("b"), path_style: false, auth: DriveAuth::Keyring };
    let spelled = plan(&with(vec![fact(4, "Spelled", &location, false)])).unwrap();
    assert!(matches!(spelled.delivery, Delivery::Upload { index: 4, .. }));
    // A folder of this computer is found by its folder, wherever it is in the list and whatever it is called; a folder with a
    // trailing slash is the same folder.
    install(&bench, "web", Some("pages/site.sdt"));
    let other = fact(0, "Other", &DriveLocation::Local { root: String::from("/somewhere/else") }, false);
    let named = fact(1, "Work", &DriveLocation::Local { root: format!("{}/", bench.drive_root.display()) }, false);
    let placed = plan(&with(vec![other.clone(), named])).unwrap();
    assert!(matches!(&placed.delivery, Delivery::Place { drive, .. } if drive == "Work"), "{:?}", placed.delivery);
    assert_eq!(placed.out, bench.drive_root.join("pages/site.sdt"));
    let named_like_it = fact(0, "Sites", &DriveLocation::Local { root: String::from("/somewhere/else") }, false);
    assert_eq!(keys_of(&plan(&with(vec![named_like_it, other])).unwrap_err()), "azdrive-page-drive-unknown", "the name of a drive is not its identity");
    // A source that is neither a folder nor a bucket is no drive a proxy follows.
    let source = fact(2, "Database", &DriveLocation::Opendal { scheme: String::from("webdav"), options: Default::default(), keyring: false }, false);
    assert_eq!((source.identity, source.root), (None, None));
}

#[test]
fn a_drive_fact_carries_the_name_capped_the_identity_and_whether_it_is_encrypted() {
    let location = DriveLocation::S3 { endpoint: String::from("https://S3.example.org/"), region: String::new(), bucket: String::from("b"), path_style: false, auth: DriveAuth::Keyring };
    let long = "n".repeat(500);
    let fact = fact(3, &long, &location, true);
    assert_eq!((fact.index, fact.name.chars().count(), fact.identity.as_deref(), fact.root.clone(), fact.encrypted), (3, DRIVE_NAME_MAX, Some(BUCKET), None, true));
    let local = super::fact(0, "Mine", &DriveLocation::Local { root: String::from("/data/pages/") }, false);
    assert_eq!((local.identity.as_deref(), local.root), (Some("folder localhost /data/pages"), Some(PathBuf::from("/data/pages/"))));
}

#[test]
fn a_page_for_a_bucket_is_uploaded_at_its_object_and_the_words_name_the_drive() {
    let bench = bench();
    install_in(&bench, "web", Some("pages/site.sdt"), Some(BUCKET));
    let planned = plan(&Ask { drives: vec![bench_drive(&bench), bucket_fact(1, "Shop bucket", false)], ..ask(&bench, true) }).unwrap();
    let keyring = MemoryKeyring::new();
    let made = package(&planned, &keyring, 1_800_000_000, &mut OsRng).unwrap();
    assert!(!bench.drive_root.join("pages/site.sdt").exists(), "the file is not put in the folder of this computer");
    // The bucket is a drive of its own: a folder stands in for it.
    let bucket = LocalDrive::new(bench.dir.path().join("bucket"));
    assert!(send(&made, None).is_err(), "an upload without a drive says so");
    send(&made, Some(&bucket)).unwrap();
    let there = fs::read(bench.dir.path().join("bucket/pages/site.sdt")).unwrap();
    assert_eq!(there, fs::read(&made.plan.out).unwrap(), "the object is the file that was made");
    let next = made.next();
    assert_eq!(keys_of(&next), "azdrive-page-next-upload");
    assert_eq!((arg(&next, "drive"), arg(&next, "object"), arg(&next, "proxy")), ("Shop bucket".into(), "pages/site.sdt".into(), "web".into()));
    // The same by a job.
    let job = PageJob::Package { plan: Box::new(planned), upload: Some(Arc::new(LocalDrive::new(bench.dir.path().join("bucket2")))), now: 1_800_000_000 };
    match job.run(&keyring) {
        PageDone::Page(made) => assert!(made.is_ok(), "{made:?}"),
        other @ PageDone::Template(_) => panic!("{other:?}"),
    }
    assert!(bench.dir.path().join("bucket2/pages/site.sdt").is_file());
    // A drive that refuses has words with its name.
    let (_folder, refusing) = bucket_that_refuses();
    let refused = send(&made, Some(&refusing)).unwrap_err();
    assert_eq!(refused.keys(), ["azdrive-page-err-upload"]);
    assert!(refused.phrase("azdrive-page-err-upload").is_some_and(|phrase| arg(phrase, "drive") == "Shop bucket"));
}

/// A drive that cannot be written to: a file stands where the folder of the object would be.
fn bucket_that_refuses() -> (TempDir, LocalDrive) {
    let dir = TempDir::new("azdrive-refusing");
    let root = dir.path().join("bucket");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("pages"), b"a file where a folder should be").unwrap();
    (dir, LocalDrive::new(root))
}

#[test]
fn the_name_of_the_drive_is_in_the_words_after_a_deploy_into_a_folder() {
    let bench = bench();
    install(&bench, "web", Some("pages/site.sdt"));
    let keyring = MemoryKeyring::new();
    let made = package(&plan(&ask(&bench, true)).unwrap(), &keyring, 1_800_000_000, &mut OsRng).unwrap();
    let next = made.next();
    assert_eq!(keys_of(&next), "azdrive-page-next-place");
    assert_eq!(arg(&next, "drive"), "Sites", "the drive by its name, not only the path");
    assert!(send(&made, None).is_ok(), "a file in a folder has nothing to upload");
    for key in ["azdrive-page-next-place", "azdrive-page-next-upload", "azdrive-page-drive-unknown", "azdrive-page-drive-encrypted", "azdrive-page-err-upload"] {
        for text in [EN, DE] {
            let line = text.lines().find(|line| line.starts_with(&format!("{key} = "))).unwrap();
            assert!(line.contains("{ $drive }"), "{key} names the drive: {line}");
        }
    }
}

const EN: &str = include_str!("../resources/en.ftl");
const DE: &str = include_str!("../resources/de.ftl");

#[test]
fn without_a_keyring_the_words_point_to_the_command_line_and_no_key_file_is_made() {
    let bench = bench();
    install(&bench, "web", Some("pages/site.sdt"));
    let planned = plan(&ask(&bench, true)).unwrap();
    let said = package(&planned, &Refusing(KeyringError::Unavailable), 1_800_000_000, &mut OsRng).unwrap_err();
    assert_eq!(said.keys(), ["azdrive-page-no-keyring"]);
    assert!(!bench.home.join("owner.key").exists(), "AzDrive keeps no key in a file: keys go through the gate only");
    assert!(!bench.drive_root.join("pages").exists(), "nothing was written");
    let line = |text: &'static str| text.lines().find(|line| line.starts_with("azdrive-page-no-keyring = ")).unwrap();
    assert_eq!(
        line(EN),
        "azdrive-page-no-keyring = This computer has no keyring for the owner key. Package the page with the azproxy command line, which keeps the key in a file."
    );
    assert_eq!(
        line(DE),
        "azdrive-page-no-keyring = Dieser Computer hat keinen Schlüsselbund für den Eigentümerschlüssel. Verpacken Sie die Seite mit der Kommandozeile von azproxy, die den Schlüssel in einer Datei hält."
    );
}
