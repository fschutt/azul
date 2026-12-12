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

/// A proxy of this name that follows `object` (when there is one).
fn install(bench: &Bench, name: &str, object: Option<&str>) {
    let mut text = format!(
        "{}\nlogin deploy@example.org\nssh-port 22\nkey /home/me/.ssh/id_ed25519\nbind 0.0.0.0\nport 8080\nbridge-public {}\nversion azproxy_0.1.0\n",
        azlin_sdt::proxy::RECORD_HEADER,
        public_text(&bench.bridge.slot_public())
    );
    if let Some(object) = object {
        text.push_str(&format!("object {object}\n"));
    }
    fs::create_dir_all(bench.home.join("proxies")).unwrap();
    fs::write(bench.home.join("proxies").join(name), text).unwrap();
}

fn ask(bench: &Bench, deploy: bool) -> Ask {
    Ask { home: bench.home.clone(), folder: bench.drive_root.join("site"), drive_root: bench.drive_root.clone(), deploy, proxy: None, site: None }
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
    assert_eq!(placed.delivery, Delivery::Place { object: String::from("pages/site.sdt") });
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
    let package = PageJob::Package { ask: Box::new(ask(&bench, true)), now: 1_800_000_000 };
    assert!(package.needs_owner_key());
    assert!(package.cuts_data());
    match package.run(&keyring) {
        PageDone::Page(made) => assert!(made.is_ok(), "{made:?}"),
        other @ PageDone::Template(_) => panic!("{other:?}"),
    }
    assert_eq!(keyring.names(), [OWNER_ITEM]);
    let nothing = PageJob::Package { ask: Box::new(Ask { home: bench.dir.path().join("empty"), ..ask(&bench, true) }), now: 1 };
    match nothing.run(&keyring) {
        PageDone::Page(made) => assert_eq!((*made).unwrap_err().keys(), ["azdrive-page-no-proxy"]),
        other @ PageDone::Template(_) => panic!("{other:?}"),
    }
}
