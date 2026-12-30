use azlin_sdt::{
    fate::{Failure as Broken, Fate, Step, Why},
    limits::Limits as SdtLimits,
    pack::Ledger,
    sitemeta::{self, Mode, Options, SiteMeta},
};
use azul_storage::testing::TempDir;

use super::*;

fn meta(host: &str) -> SiteMeta {
    let text = format!("format = 2\n[site]\nname = \"T\"\nhosts = [\"{host}\"]\nkind = \"static\"\n");
    sitemeta::parse(&text, &Options { mode: Mode::Author, program_version: "0.2.0".to_string() }, &SdtLimits::default()).unwrap()
}

fn hosts(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_string()).collect()
}

#[test]
fn a_count_is_said_with_its_word_in_the_singular_or_the_plural() {
    assert_eq!(count_text(0, "file"), "0 files");
    assert_eq!(count_text(1, "file"), "1 file");
    assert_eq!(count_text(3, "variant"), "3 variants");
}

#[test]
fn the_lines_that_say_what_was_made_name_the_folder_the_counts_the_root_the_key_and_the_next_command() {
    let mut fates = Fates::default();
    let mut made = Made { from: "docs", to: "docs.sdt", files: 4, variants: 3, size: 10_240, version: 1, root: &[0x7d; 32], publisher: &[0x9f; 32], fates: &Fates::default(), places: 0, sent: Sent::default(), years: Years::default() };
    let text = made_lines(&made, true);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "packaged docs: 4 files, 3 variants, 10 KiB, version 1, root 7d7d7d7d7d7d7d7d");
    assert_eq!(lines[1], format!("a link to this page ends with #pk={}", "9f".repeat(32)));
    assert_eq!(lines[2], "Next: azproxy preview docs.sdt   (then: azproxy deploy docs.sdt)");
    assert_eq!(lines.len(), 3);
    for (step, path, fate) in [
        (Step::Pictures, "/a.jpg", Fate::Smaller),
        (Step::Pictures, "/b.gif", Fate::Left(Why::Kind)),
        (Step::Pictures, "/c.png", Fate::Failed(Broken::Stopped)),
        (Step::Copies, "/index.html", Fate::Smaller),
    ] {
        fates.add(step, path, fate);
    }
    made.fates = &fates;
    made.places = 1;
    made.years = Years { by_name: 1, listed: 12 };
    made.sent = Sent { all: Bytes { before: 12_288, after: 3_072 }, page: Some(Bytes { before: 4_096, after: 1_024 }) };
    let text = made_lines(&made, true);
    assert_eq!(
        text.lines().skip(2).collect::<Vec<_>>(),
        [
            "sent to a visitor: 12 KiB to 3 KiB, first page 4 KiB to 1 KiB",
            "pictures: 1 smaller, 0 already small, 1 left as they are (1 nothing to do for the kind), 0 not understood, 1 failed (1 the decoder stopped)",
            "  not understood or failed: /c.png",
            "compressed copies: 1 smaller, 0 already small, 0 left as they are, 0 not understood, 0 failed",
            "the place where it was taken is out of 1 photo",
            "kept by a browser for a year: 1 file with a hash in the name, 12 files on the list hashed_names",
            "Next: azproxy preview docs.sdt   (then: azproxy deploy docs.sdt)",
        ]
    );
}

#[test]
fn the_number_of_a_migrated_file_is_above_the_old_file_and_above_every_build_of_the_host() {
    let names = hosts(&["a.test"]);
    assert_eq!(migrated_version(None, 5, None, &names).unwrap(), 6, "one above the old file");
    assert_eq!(migrated_version(None, 5, Some(9), &names).unwrap(), 10, "one above the highest build");
    assert_eq!(migrated_version(None, 12, Some(9), &names).unwrap(), 13);
    assert_eq!(migrated_version(Some(3), 5, None, &names).unwrap(), 3, "a number that is asked for stands when no build is above it");
    assert_eq!(migrated_version(Some(12), 5, Some(9), &names).unwrap(), 12);
    let error = migrated_version(Some(9), 5, Some(9), &names).unwrap_err();
    assert_eq!((error.exit, error.code.as_str()), (exit::REFUSED, "sdt-pack-version"));
    assert!(error.message.contains("version 9 is the highest build of a.test on this computer; this build is 9"), "{}", error.message);
    assert_eq!(migrated_version(None, u64::MAX, None, &names).unwrap_err().exit, exit::REFUSED, "the last number is the end of the counting");
}

/// N85: the statements go out with the PHP that asks them, so a site for the browser is not packaged with one that shows its settings, and the
/// person reads what the others show.
#[test]
fn the_approved_statements_of_a_folder_are_shown_and_one_with_the_settings_of_the_site_is_refused() {
    use crate::{relay::{backend::BackendKind, store}, sqlgate::{allowlist::Entry, normalize::{normalize, Dialect, Limits as NormLimits}}};
    let dir = TempDir::new("azproxy-packager-statements");
    assert_eq!(statements_shown(dir.path()).unwrap(), Vec::<String>::new());
    let entry = |sql: &str, name: &str| Entry::from_source(&normalize(sql, Dialect::default(), NormLimits::default()).unwrap(), name, "main", "test", b"0123456789abcdef0123456789abcdef").unwrap();
    let write = |entries: &[Entry]| {
        let (list, texts) = store::halves_of(entries, BackendKind::MySql);
        fs::write(dir.path().join(azlin_sdt::statements::FILE), list).unwrap();
        fs::write(dir.path().join(azlin_sdt::statements::TEXT_FILE), texts).unwrap();
    };
    let posts = entry("SELECT ID, title FROM posts WHERE ID = ?", "posts");
    write(&[posts.clone(), entry("SELECT * FROM maps", "maps"), entry("INSERT INTO comments (text) VALUES (?)", "comment")]);
    assert_eq!(statements_shown(dir.path()).unwrap(), ["posts (read): ID, title", "maps (read): ALL columns: *", "comment (write): no columns (write)"]);
    write(&[posts, entry("SELECT option_name, option_value FROM wp_options", "settings")]);
    let refused = statements_shown(dir.path()).unwrap_err();
    assert!(refused.exit == exit::REFUSED && refused.message.contains("the statement settings") && refused.message.contains("wp_options is a table with settings or sessions"), "{}", refused.message);
    fs::remove_file(dir.path().join(azlin_sdt::statements::TEXT_FILE)).unwrap();
    assert!(statements_shown(dir.path()).unwrap_err().message.contains("nobody can see what they show"));
}

#[test]
fn the_ledger_keeps_one_id_for_a_host_and_counts_the_builds_of_the_host() {
    let dir = TempDir::new("azproxy-packager");
    let home = Home::new(dir.path().join("home"));
    let mut ledger = LocalLedger { home: home.dir() };
    let first = ledger.site_id(&meta("a.test")).unwrap();
    assert_eq!(ledger.site_id(&meta("a.test")).unwrap(), first, "the id of a host stays");
    assert_ne!(ledger.site_id(&meta("b.test")).unwrap(), first, "each host has its own id");
    assert_eq!(ledger.highest_version(&meta("a.test")).unwrap(), None, "a new host has no build");
    for version in [3, 9, 4] {
        builds::record(&home, "a.test", Build { version, root: [version as u8; 32], time: 1_800_000_000 }).unwrap();
    }
    assert_eq!(ledger.highest_version(&meta("a.test")).unwrap(), Some(9));
    assert_eq!(ledger.highest_version(&meta("b.test")).unwrap(), None, "the builds of another host do not count");
}

#[test]
fn a_list_of_builds_that_is_damaged_is_said_with_its_file_by_the_ledger() {
    let dir = TempDir::new("azproxy-packager");
    let home = Home::new(dir.path().join("home"));
    let path = home.builds_file("a.test");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "not a list\n").unwrap();
    let error = LocalLedger { home: home.dir() }.highest_version(&meta("a.test")).unwrap_err();
    assert_eq!(error.code, "sdt-builds-file");
    assert!(error.detail.contains("builds"), "{}", error.detail);
}

#[test]
fn an_error_of_a_file_starts_with_the_path_and_the_disk_is_74() {
    let refused = failure_of("old.sdt", &SdtError::input("sdt-x", "this is wrong"));
    assert_eq!((refused.exit, refused.code.as_str()), (exit::REFUSED, "sdt-x"));
    assert!(refused.message.starts_with("old.sdt: "), "{}", refused.message);
    assert_eq!(failure_of("old.sdt", &SdtError::io("the disk")).exit, exit::IO);
}

#[cfg(unix)]
#[test]
fn init_leaves_a_link_that_is_in_the_way_as_it_is() {
    let dir = TempDir::new("azproxy-packager");
    let target = dir.path().join("elsewhere.txt");
    std::fs::write(&target, b"keep").unwrap();
    let folder = dir.path().join("site");
    std::fs::create_dir_all(&folder).unwrap();
    std::os::unix::fs::symlink(&target, folder.join("index.html")).unwrap();
    let mut out = Vec::new();
    init(templates::find("static").unwrap(), &folder.display().to_string(), &Start { host: None, download: false, language: "en_US".to_string(), small: true }, &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains(&format!("kept {} (it is there already)", folder.join("index.html").display())), "{text}");
    assert_eq!(std::fs::read(&target).unwrap(), b"keep", "nothing was written through the link");
    assert!(folder.join("azproxy.json").is_file());
}

#[test]
fn the_version_that_the_packager_checks_min_azproxy_against_is_the_one_of_this_program() {
    assert_eq!(PROGRAM_VERSION, azlin_sdt::pack::AZPROXY_VERSION, "AzDrive packs with the constant of the file crate: the two move together");
}

/// A PHP site that asks for the browser, with `more` in its azproxy.json, packaged with `runtime`.
fn for_the_browser(dir: &TempDir, more: &str, files: &[(&str, &str)], runtime: Runtime) -> Result<Built, Failure> {
    let folder = dir.path().join("site");
    let sha = "ab".repeat(32);
    let text = format!(
        r#"{{ "format": 3, "site": {{ "name": "P", "hosts": ["p.test"], "kind": "php", "php": {{ "runs": "browser" }} }}, "package": {{ "root": "app" }},
  "run": {{ "runtime": {{ "tool": "php", "version": "8.3.38", "sha256": "sha256-{sha}" }}, "command": ["php", "-S", "127.0.0.1:${{PORT}}", "-t", "/app"], "workdir": "/app",
    "mounts": [{{ "guest": "/app", "from": "tree" }}] }}{more} }}"#
    );
    fs::create_dir_all(folder.join("app")).unwrap();
    fs::write(folder.join(sitefile::FILE), text).unwrap();
    for (path, text) in files {
        let path = folder.join("app").join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let out = dir.path().join("x.sdt");
    let request = FolderRequest { folder: &folder, out: &out, version: None, allow: &[], now: 1_800_000_000, valid_days: None, php: PhpRequest { runtime, public: &[], agreed: None } };
    let keys = OwnerKeys::generate(azlin_sdt::Suite::DEFAULT, &mut OsRng).unwrap();
    package_with(&Home::new(dir.path().join("home")), &request, &SdtLimits::default(), &keys, &mut azlin_sdt::pack::FixedLedger { site_id: [7; 16], highest: None }, &mut OsRng)
}

const PAGE: (&str, &str) = ("index.php", "<?php echo 'front';");

/// A folder that is not there stands for a runtime that cannot be had.
#[test]
fn the_runtime_is_asked_for_only_when_the_pages_can_run_in_a_browser() {
    let dir = TempDir::new("azproxy-packager-browser");
    let gone = || Runtime::Folder(dir.path().join("gone"));
    let failed = for_the_browser(&dir, "", &[PAGE], gone()).unwrap_err();
    assert_eq!(failed.exit, exit::IO, "the failure keeps its exit status: {}", failed.message);

    let other = TempDir::new("azproxy-packager-browser-cms");
    let built = for_the_browser(&other, "", &[PAGE, ("wp-includes/version.php", "<?php")], gone()).unwrap();
    assert!(built.made.warnings.iter().any(|warning| warning.contains("runs on the server: ")), "{:?}", built.made.warnings);
}

#[test]
fn a_site_whose_php_stays_on_the_server_says_why() {
    for (runtime, why) in [(Runtime::Nowhere, "this program can check no release"), (Runtime::NobodyToAsk, "a deploy key cannot say yes")] {
        let dir = TempDir::new("azproxy-packager-browser-why");
        let built = for_the_browser(&dir, "", &[PAGE], runtime).unwrap();
        assert!(built.made.warnings.iter().any(|warning| warning.contains("runs on the server: ") && warning.contains(why)), "{:?}", built.made.warnings);
    }
}

#[cfg(feature = "install")]
mod release {
    use super::*;
    use crate::server_program::ServerSource;

    fn source(base: &str, release: Option<String>) -> ServerSource {
        ServerSource { base: base.to_string(), cache: PathBuf::from("/nowhere"), release, now: 1_800_000_000 }
    }

    #[test]
    fn the_named_folder_wins_and_a_release_needs_the_key_that_checks_it() {
        let home = Home::new(PathBuf::from("/nowhere"));
        assert!(matches!(Runtime::of(Some("kit"), &home, &Env::default()), Runtime::Folder(folder) if folder == Path::new("kit")));
        assert!(matches!(Runtime::of_source(source("https://tools.test", None)), Runtime::Nowhere));
        assert!(matches!(Runtime::of_source(source("https://tools.test", Some("ab".to_string()))), Runtime::Release(from) if from.base == "https://tools.test"));
    }

    /// Nothing listens on port 1 of this computer.
    #[test]
    fn a_source_that_cannot_be_reached_stops_the_command_and_names_the_way_out() {
        let dir = TempDir::new("azproxy-packager-browser-off");
        let keys = azul_crypto::sig::sig_keygen(azul_crypto::registry::SUITE_STRONG_1024, &mut OsRng).unwrap().1;
        let from = source("https://127.0.0.1:1", Some(hex(&keys.verify_keys().to_bytes())));
        let failed = for_the_browser(&dir, "", &[PAGE], Runtime::Release(from)).unwrap_err();
        assert_eq!((failed.exit, failed.code.as_str()), (exit::TRY_LATER, "source-unreachable"), "{}", failed.message);
        assert!(failed.message.contains("cannot be reached") && failed.message.contains("--php-runtime DIR"), "{}", failed.message);
    }
}
