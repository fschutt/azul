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
