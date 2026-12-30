use super::*;

const LANGUAGES: &str = "[[language]]\ncode = \"en\"\nnative = \"English\"\nstatus = \"source\"\nplural = [\"one\", \"other\"]\n\
    [[language]]\ncode = \"de\"\nnative = \"Deutsch\"\nstatus = \"released\"\nplural = [\"one\", \"other\"]\n\
    [[language]]\ncode = \"fr\"\nnative = \"Francais\"\nstatus = \"draft\"\nplural = [\"one\", \"other\"]\n";

const EN: &str = "shell-skip = Skip to main content\nshell-menu = Open the menu\n";
const DE: &str = "shell-skip = Zum Hauptinhalt springen\nshell-menu = Menue oeffnen\n";

/// A checkout with `doc/l10n/` holding the files given, and its folder.
fn checkout(fr: Option<&str>, stale: Option<&str>) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let l10n = dir.path().join("doc").join("l10n");
    for (code, text) in [("en", Some(EN)), ("de", Some(DE)), ("fr", fr)] {
        if let Some(text) = text {
            std::fs::create_dir_all(l10n.join(code)).unwrap();
            std::fs::write(l10n.join(code).join("shell.ftl"), text).unwrap();
        }
    }
    std::fs::write(l10n.join("languages.toml"), LANGUAGES).unwrap();
    if let Some(stale) = stale {
        std::fs::write(l10n.join("stale.toml"), stale).unwrap();
    }
    dir
}

#[test]
fn a_draft_language_with_missing_keys_does_not_fail_the_check() {
    let dir = checkout(Some("shell-skip = Aller au contenu\n"), None);
    check(dir.path()).unwrap();
    // a draft language with no folder at all is fine too
    let dir = checkout(None, None);
    check(dir.path()).unwrap();
}

#[test]
fn a_stale_value_is_no_error_in_a_draft_language_and_one_in_a_released_language() {
    let stale = "[[group]]\nlanguages = [\"fr\"]\nkeys = [\"shell-menu\"]\n";
    let dir = checkout(Some("shell-skip = Aller au contenu\nshell-menu = Ouvrir le menu\n"), Some(stale));
    check(dir.path()).unwrap();
    let stale = "[[group]]\nlanguages = [\"de\"]\nkeys = [\"shell-menu\"]\n";
    let dir = checkout(None, Some(stale));
    let error = check(dir.path()).unwrap_err().to_string();
    assert!(error.contains("de/shell-menu: stale in a released language"), "{error}");
    // a key that English does not have cannot be stale
    let stale = "[[group]]\nlanguages = [\"fr\"]\nkeys = [\"shell-gone\"]\n";
    let dir = checkout(None, Some(stale));
    let error = check(dir.path()).unwrap_err().to_string();
    assert!(error.contains("`shell-gone` (fr) is no key of English"), "{error}");
}

#[test]
fn a_released_language_must_have_every_key() {
    let dir = checkout(None, None);
    std::fs::write(dir.path().join("doc/l10n/de/shell.ftl"), "shell-skip = Zum Hauptinhalt springen\n").unwrap();
    let error = check(dir.path()).unwrap_err().to_string();
    assert!(error.contains("de/shell-menu: missing in a released language"), "{error}");
}

#[test]
fn a_released_language_may_lack_the_text_of_a_prepared_page_and_no_other_text() {
    let dir = checkout(None, None);
    let l10n = dir.path().join("doc").join("l10n");
    let key = crate::l10n::autokey::key_of("Read the guide first.");
    std::fs::write(l10n.join("en").join("pages-docs.ftl"), format!("{key} = Read the guide first.\n")).unwrap();
    // German has no `pages-docs.ftl`: the page shows English there
    check(dir.path()).unwrap();
    // a key of any other area is still required
    std::fs::write(l10n.join("en").join("extra.ftl"), "extra-key = Another text.\n").unwrap();
    let error = check(dir.path()).unwrap_err().to_string();
    assert!(error.contains("de/extra-key: missing in a released language"), "{error}");
    assert!(!error.contains(&key), "{error}");
}

#[test]
fn a_value_of_a_pages_file_that_was_edited_by_hand_fails_the_check() {
    let dir = checkout(None, None);
    let l10n = dir.path().join("doc").join("l10n");
    std::fs::write(l10n.join("en").join("pages-docs.ftl"), "t-0123456789 = Read the guide first.\n").unwrap();
    let error = check(dir.path()).unwrap_err().to_string();
    assert!(error.contains("t-0123456789 is not the key of its value"), "{error}");
    // the file as `sync-pages` writes it passes
    let key = crate::l10n::autokey::key_of("Read the guide first.");
    std::fs::write(l10n.join("en").join("pages-docs.ftl"), format!("{key} = Read the guide first.\n")).unwrap();
    check(dir.path()).unwrap();
}

#[test]
fn a_relative_site_folder_is_relative_to_the_folder_the_tool_started_in() {
    let start = Path::new("/work/start");
    assert_eq!(site_folder(Some(start), "doc/target/deploy"), Path::new("/work/start/doc/target/deploy"));
    assert_eq!(site_folder(Some(start), "/abs/site"), Path::new("/abs/site"));
    assert_eq!(site_folder(None, "built"), Path::new("built"));
}

#[test]
fn a_site_folder_that_is_missing_is_an_error_with_its_name() {
    let dir = checkout(None, None);
    let start = tempfile::tempdir().unwrap();
    for verb in [&["sync-pages", "--site", "built"][..], &["audit", "--site", "built"][..], &["build", "--site", "built"][..]] {
        let why = run(verb, dir.path(), Some(start.path())).unwrap_err().to_string();
        assert!(why.contains("built") && why.contains("is missing"), "{why}");
    }
}

#[test]
fn a_relative_site_folder_is_read_from_the_start_folder() {
    let dir = checkout(None, None);
    let start = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(start.path().join("built")).unwrap();
    std::fs::write(start.path().join("built/index.html"), "<html><body><main><p>A sentence of the page.</p></main><footer>end</footer></body></html>").unwrap();
    let english = Catalog::load_dir("en", &dir.path().join("doc").join("l10n").join("en")).unwrap();
    let pages = super::super::pages::read_site(&site_folder(Some(start.path()), "built"), &english).unwrap();
    assert_eq!(pages.len(), 1);
}

/// Somebody who changes a name in the site map, or the copy of an app in `api.json`, and does not write the files anew: the
/// English page then has the new text, and the translations go by the old one.
#[test]
fn the_english_files_say_what_their_sources_say() {
    let doc_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let files = mirrors(doc_dir.parent().unwrap()).unwrap();
    assert!(files.len() > 10, "{} files", files.len());
    let mut old = Vec::new();
    for mirror in &files {
        let written = std::fs::read_to_string(mirror.path(doc_dir)).unwrap_or_default();
        if written == mirror.text {
            continue;
        }
        let missing = mirror.text.lines().find(|line| !written.lines().any(|w| w == *line));
        old.push(format!("{}: {}", mirror.area, missing.unwrap_or("a line too many, or another order")));
    }
    assert!(old.is_empty(), "run `azul-doc l10n sync-mirrors`:\n{}", old.join("\n"));
}

#[test]
fn a_mirror_that_cannot_be_read_is_an_error_and_one_that_is_missing_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pages.ftl");
    assert!(!holds(&file, "a = b\n").unwrap());
    std::fs::write(&file, "a = b\n").unwrap();
    assert!(holds(&file, "a = b\n").unwrap() && !holds(&file, "a = c\n").unwrap());
    // a folder in its place
    assert!(holds(dir.path(), "a = b\n").is_err());
}
