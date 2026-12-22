use super::*;
use crate::l10n::{langs::Languages, resolve::make_token};

const LANGUAGES: &str = "js_keys = [\"shell-js\"]\n\
    [[language]]\ncode = \"en\"\nnative = \"English\"\nstatus = \"source\"\nplural = [\"one\", \"other\"]\n\
    [[language]]\ncode = \"de\"\nnative = \"Deutsch\"\nstatus = \"released\"\nplural = [\"one\", \"other\"]\n";

const EN_SHELL: &str = "shell-skip = Skip to main content\nshell-js = Copied!\nshell-language = Language\nshell-extra = Never used\n";
const DE_SHELL: &str = "shell-skip = Zum Hauptinhalt springen\nshell-js = Kopiert!\nshell-language = Sprache\n";

fn inputs(offered: &[&str], english_shell: &str) -> Inputs {
    Inputs {
        english: Catalog::from_sources(
            "en",
            &[
                ("brands".to_string(), "-azul = Azul\n".to_string()),
                ("shell".to_string(), english_shell.to_string()),
            ],
        ),
        languages: Languages::parse(LANGUAGES).unwrap(),
        offered: offered.iter().map(|s| s.to_string()).collect(),
        script: "/* script */".to_string(),
    }
}

/// A checkout folder of the translations and a site with one page.
fn site(page: &str, de: &str) -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let l10n = dir.path().join("l10n");
    std::fs::create_dir_all(l10n.join("de")).unwrap();
    std::fs::write(l10n.join("de").join("shell.ftl"), de).unwrap();
    let site = dir.path().join("site");
    std::fs::create_dir_all(&site).unwrap();
    std::fs::write(site.join("index.html"), page).unwrap();
    (dir, l10n, site)
}

fn page(body: &str) -> String {
    format!("<!DOCTYPE html><html lang=\"en\"><head><title>T</title></head><body><main>{body}</main><footer><p>f</p></footer></body></html>")
}

#[test]
fn a_page_with_keys_is_resolved_and_a_page_that_is_offered_gets_the_script() {
    let html = page(&format!("<a href=\"#m\">{}</a>", make_token("shell-skip", &[], &[], None)));
    let (_dir, l10n, site) = site(&html, DE_SHELL);
    let summary = run_with(&site, &l10n, false, &inputs(&["/"], EN_SHELL)).unwrap();
    let out = std::fs::read_to_string(site.join("index.html")).unwrap();
    assert!(out.contains("<a href=\"#m\" data-i18n=\"shell-skip\">Skip to main content</a>"), "{out}");
    assert!(out.contains("data-i18n-areas=\"shell\""), "{out}");
    assert!(out.contains("<p class=\"site-lang\""), "{out}");
    assert!(out.contains("<script src=\"/i18n.js\" defer></script>"), "{out}");
    let dictionary = std::fs::read_to_string(site.join("i18n/de/shell.json")).unwrap();
    assert!(dictionary.contains("\"shell-skip\":\"Zum Hauptinhalt springen\""), "{dictionary}");
    assert_eq!(std::fs::read_to_string(site.join("i18n.js")).unwrap(), "/* script */");
    assert!(summary.lines.iter().any(|l| l.contains("1 offered")), "{:?}", summary.lines);
}

#[test]
fn a_page_that_is_not_offered_is_english_with_markers_and_nothing_else() {
    let html = page(&format!("<a href=\"#m\">{}</a>", make_token("shell-skip", &[], &[], None)));
    let (_dir, l10n, site) = site(&html, DE_SHELL);
    run_with(&site, &l10n, false, &inputs(&[], EN_SHELL)).unwrap();
    let out = std::fs::read_to_string(site.join("index.html")).unwrap();
    assert!(out.contains("data-i18n=\"shell-skip\""), "{out}");
    assert!(!out.contains("i18n.js") && !out.contains("site-lang") && !out.contains("data-i18n-areas"), "{out}");
    // the dictionaries of a released language are written all the same
    assert!(site.join("i18n/de/shell.json").is_file());
}

#[test]
fn an_offered_page_with_a_text_that_is_no_key_is_refused() {
    let html = page(&format!("<a>{}</a><p>This sentence is not a key.</p>", make_token("shell-skip", &[], &[], None)));
    let (_dir, l10n, site) = site(&html, DE_SHELL);
    let error = run_with(&site, &l10n, false, &inputs(&["/"], EN_SHELL)).unwrap_err().to_string();
    assert!(error.contains("offered, and not a key: This sentence is not a key."), "{error}");
}

#[test]
fn an_english_text_can_stay_english_inside_an_island() {
    let html = page(&format!(
        "<a>{}</a><div data-i18n-en=\"\"><p>This long text is not translated yet.</p></div>",
        make_token("shell-skip", &[], &[], None)
    ));
    let (_dir, l10n, site) = site(&html, DE_SHELL);
    run_with(&site, &l10n, false, &inputs(&["/"], EN_SHELL)).unwrap();
}

#[test]
fn an_offered_page_needs_every_key_in_every_released_language() {
    let html = page(&format!("<a>{}</a>", make_token("shell-skip", &[], &[], None)));
    let (_dir, l10n, site) = site(&html, "shell-language = Sprache\n");
    let error = run_with(&site, &l10n, false, &inputs(&["/"], EN_SHELL)).unwrap_err().to_string();
    assert!(error.contains("offered in de, and 1 key(s) are not translated: shell-skip"), "{error}");
}

#[test]
fn a_full_run_finds_a_key_that_nothing_uses() {
    let html = page(&format!("<a>{}</a>", make_token("shell-skip", &[], &[], None)));
    let (_dir, l10n, site) = site(&html, DE_SHELL);
    let error = run_with(&site, &l10n, true, &inputs(&["/"], EN_SHELL)).unwrap_err().to_string();
    assert!(error.contains("shell-extra: defined in doc/l10n/en/ and used by no page"), "{error}");
    assert!(!error.contains("shell-js: defined"), "a key of a script is listed in js_keys: {error}");
    assert!(!error.contains("shell-language: defined"), "the switcher uses it: {error}");
    // the same run passes when the key is gone
    let (_dir2, l10n2, site2) = self::site(&html, DE_SHELL);
    let english = EN_SHELL.replace("shell-extra = Never used\n", "");
    run_with(&site2, &l10n2, true, &inputs(&["/"], &english)).unwrap();
}

#[test]
fn a_key_in_a_script_or_a_json_file_is_found() {
    let html = page("<p>x</p>");
    let (_dir, l10n, site) = site(&html, DE_SHELL);
    std::fs::write(site.join("a.js"), format!("var t = '{}';", make_token("shell-skip", &[], &[], None))).unwrap();
    let english = EN_SHELL.replace("shell-extra = Never used\n", "").replace("shell-skip = Skip to main content\n", "");
    let error = run_with(&site, &l10n, true, &inputs(&[], &english)).unwrap_err().to_string();
    assert!(error.contains("a.js: holds a key"), "{error}");
}

#[test]
fn an_offered_page_that_the_site_does_not_have_is_found_in_a_full_run() {
    let html = page("<p>x</p>");
    let (_dir, l10n, site) = site(&html, DE_SHELL);
    let english = EN_SHELL.replace("shell-extra = Never used\n", "").replace("shell-skip = Skip to main content\n", "");
    let error = run_with(&site, &l10n, true, &inputs(&["/nothing"], &english)).unwrap_err().to_string();
    assert!(error.contains("offered.toml lists /nothing"), "{error}");
}

#[test]
fn a_released_language_without_a_folder_is_an_error() {
    let html = page("<p>x</p>");
    let (_dir, _l10n, site) = site(&html, DE_SHELL);
    let nowhere = site.join("no-such-folder");
    let error = run_with(&site, &nowhere, false, &inputs(&[], EN_SHELL)).unwrap_err().to_string();
    assert!(error.contains("de is released and has no folder"), "{error}");
}

#[test]
fn the_names_of_the_terms_are_words_no_text_needs_a_key_for() {
    let catalog = Catalog::from_sources("en", &[("brands".to_string(), "-azul = Azul\n-drive = Az Drive\n".to_string())]);
    let words = brand_words(&catalog);
    assert!(words.contains("Azul") && words.contains("Az") && words.contains("Drive"), "{words:?}");
}

#[test]
fn a_language_that_is_a_draft_is_not_shipped_only_the_released_ones_are_in_the_site() {
    let languages = format!(
        "{LANGUAGES}[[language]]\ncode = \"fr\"\nnative = \"Francais\"\nstatus = \"draft\"\nplural = [\"one\", \"other\"]\n"
    );
    let html = page(&format!("<a href=\"#m\">{}</a>", make_token("shell-skip", &[], &[], None)));
    let (_dir, l10n, site) = site(&html, DE_SHELL);
    // the draft has a folder with a part of the keys
    std::fs::create_dir_all(l10n.join("fr")).unwrap();
    std::fs::write(l10n.join("fr").join("shell.ftl"), "shell-skip = Aller au contenu\n").unwrap();
    let mut inputs = inputs(&["/"], EN_SHELL);
    inputs.languages = Languages::parse(&languages).unwrap();
    let summary = run_with(&site, &l10n, false, &inputs).unwrap();
    let out = std::fs::read_to_string(site.join("index.html")).unwrap();
    // the switcher holds English and German, and the boot snippet knows German only
    assert!(out.contains("data-site-lang=\"en\"") && out.contains("data-site-lang=\"de\""), "{out}");
    assert!(out.contains(">de</a> / <a href=\"?lang=en\"") && out.contains(">[en]</a></p>"), "the line reads de / [en]: {out}");
    assert!(!out.contains("data-site-lang=\"fr\"") && !out.contains("Francais") && !out.contains("\"fr\""), "{out}");
    assert!(out.contains("C=[\"de\"]") || out.contains("[\"de\"]"), "{out}");
    // the folder of the dictionaries holds only German
    let mut folders: Vec<String> = std::fs::read_dir(site.join("i18n"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    folders.sort();
    assert_eq!(folders, vec!["de".to_string()]);
    // and the lines of the build do not mention the draft
    assert!(summary.lines.iter().all(|l| !l.contains("Francais") && !l.contains(" fr")), "{:?}", summary.lines);
    assert!(summary.lines.iter().any(|l| l.contains("1 language(s) released")), "{:?}", summary.lines);
}

#[test]
fn a_text_that_no_generator_keyed_is_found_by_its_english_and_translated() {
    let key = crate::l10n::autokey::key_of("Read the guide first.");
    let english = format!("{EN_SHELL}{key} = Read the guide first.\n");
    let german = format!("{DE_SHELL}{key} = Lesen Sie zuerst die Anleitung.\n");
    let html = page("<p>Read the guide first.</p>");
    let (_dir, l10n, site) = site(&html, &german);
    run_with(&site, &l10n, false, &inputs(&["/"], &english)).unwrap();
    let out = std::fs::read_to_string(site.join("index.html")).unwrap();
    assert!(out.contains(&format!("<p data-i18n=\"{key}\">Read the guide first.</p>")), "{out}");
    let dictionary = std::fs::read_to_string(site.join("i18n/de/shell.json")).unwrap();
    assert!(dictionary.contains("Lesen Sie zuerst die Anleitung."), "{dictionary}");
}

#[test]
fn a_text_with_no_key_in_the_catalog_refuses_the_offered_page_and_names_the_way() {
    let html = page("<p>Read the guide first.</p>");
    let (_dir, l10n, site) = site(&html, DE_SHELL);
    let error = run_with(&site, &l10n, false, &inputs(&["/"], EN_SHELL)).unwrap_err().to_string();
    assert!(error.contains("offered, and not a key: Read the guide first."), "{error}");
    assert!(error.contains("azul-doc l10n sync-pages --site"), "{error}");
    // a page that is not offered keeps its English and raises no error
    let (_dir2, l10n2, site2) = self::site(&html, DE_SHELL);
    run_with(&site2, &l10n2, false, &inputs(&[], EN_SHELL)).unwrap();
}

#[test]
fn a_prefix_in_the_offer_covers_the_pages_below_it_that_are_pages() {
    let (_dir, l10n, site) = site(&page("<p>x</p>"), DE_SHELL);
    std::fs::create_dir_all(site.join("docs/a")).unwrap();
    std::fs::write(site.join("docs/a/index.html"), page("<p>1234</p>")).unwrap();
    // a stub that forwards an old address has no footer: no page, no switcher to offer
    std::fs::write(site.join("docs/old.html"), "<html><head><meta http-equiv=\"refresh\" content=\"0; url=/docs/a\"></head><body>Moved to a new address of the site</body></html>").unwrap();
    // the blog is no part of the offer, whatever the prefix says
    std::fs::create_dir_all(site.join("blog/post")).unwrap();
    std::fs::write(site.join("blog/post/index.html"), page("<p>Words of a post in English.</p>")).unwrap();
    let summary = run_with(&site, &l10n, false, &inputs(&["/docs/*", "/blog/*"], EN_SHELL)).unwrap();
    assert!(summary.lines.iter().any(|l| l.contains("1 offered")), "{:?}", summary.lines);
    let a = std::fs::read_to_string(site.join("docs/a/index.html")).unwrap();
    assert!(a.contains("data-i18n-areas=\"shell\""), "{a}");
    let post = std::fs::read_to_string(site.join("blog/post/index.html")).unwrap();
    assert!(!post.contains("data-i18n-areas"), "{post}");
}

#[test]
fn a_page_that_a_prefix_covers_shows_english_where_a_language_lacks_a_key() {
    let key = crate::l10n::autokey::key_of("Read the guide first.");
    let english = format!("{EN_SHELL}{key} = Read the guide first.\n");
    let (_dir, l10n, site) = site(&page("<p>x</p>"), DE_SHELL);
    std::fs::create_dir_all(site.join("docs/a")).unwrap();
    std::fs::write(site.join("docs/a/index.html"), page("<p>Read the guide first.</p>")).unwrap();
    // the page is only prepared (a prefix covers it): its key has no German, and the build goes on
    let summary = run_with(&site, &l10n, false, &inputs(&["/docs/*"], &english)).unwrap();
    assert!(summary.lines.iter().any(|l| l.contains("1 page(s) are prepared") && l.contains("de lacks 1 key(s)")), "{:?}", summary.lines);
    let out = std::fs::read_to_string(site.join("docs/a/index.html")).unwrap();
    assert!(out.contains(&format!("<p data-i18n=\"{key}\">Read the guide first.</p>")), "{out}");
    // a text without a key stays English there and is counted: a new page of the docs does not stop the build of the site
    std::fs::write(site.join("docs/a/index.html"), page("<p>Nobody wrote a key for this.</p>")).unwrap();
    let summary = run_with(&site, &l10n, false, &inputs(&["/docs/*"], &english)).unwrap();
    let line = summary.lines.iter().find(|l| l.contains("have no key and stay English")).unwrap_or_else(|| panic!("{:?}", summary.lines));
    assert!(line.contains("1 text(s) of prepared pages") && line.contains("/docs/a: Nobody wrote a key for this."), "{line}");
    let out = std::fs::read_to_string(site.join("docs/a/index.html")).unwrap();
    assert!(out.contains("<p>Nobody wrote a key for this.</p>") && out.contains("data-i18n-areas"), "{out}");
    // a page the offer lists itself needs the German
    let (_dir2, l10n2, site2) = self::site(&page("<p>Read the guide first.</p>"), DE_SHELL);
    let error = run_with(&site2, &l10n2, false, &inputs(&["/"], &english)).unwrap_err().to_string();
    assert!(error.contains("are not translated"), "{error}");
}

#[test]
fn a_long_document_of_an_offered_page_is_english_and_needs_no_key() {
    let skip = crate::l10n::autokey::key_of("Skip.");
    let chrome = crate::l10n::autokey::key_of("Chrome of the API.");
    let english = format!("{EN_SHELL}{skip} = Skip.\n{chrome} = Chrome of the API.\n");
    let german = format!("{DE_SHELL}{skip} = Weiter.\n{chrome} = Rahmen der API.\n");
    let (_dir, l10n, site) = site(&page("<p>Skip.</p>"), &german);
    std::fs::create_dir_all(site.join("ui/guide/a")).unwrap();
    std::fs::write(site.join("ui/guide/a/index.html"), page("<div class=\"docs-content\"><p>The guide.</p></div>")).unwrap();
    std::fs::create_dir_all(site.join("ui/api")).unwrap();
    std::fs::write(
        site.join("ui/api/index.html"),
        page("<div class=\"docs-content\"><p>Chrome of the API.</p><div class=\"x doc-block\"><p>Docs of a field.</p></div></div>"),
    )
    .unwrap();
    // the guide column and the doc blocks are English islands with no key; the chrome of the API page is a key
    run_with(&site, &l10n, false, &inputs(&["/", "/ui/guide/*", "/ui/api/*"], &english)).unwrap();
    let guide = std::fs::read_to_string(site.join("ui/guide/a/index.html")).unwrap();
    assert!(guide.contains("<div class=\"docs-content\" data-i18n-en><p>The guide.</p>"), "{guide}");
    let api = std::fs::read_to_string(site.join("ui/api/index.html")).unwrap();
    assert!(api.contains(&format!("<p data-i18n=\"{chrome}\">Chrome of the API.</p>")), "{api}");
    assert!(api.contains("<div class=\"x doc-block\" data-i18n-en><p>Docs of a field.</p>"), "{api}");
}

#[test]
fn a_page_below_the_code_of_a_language_has_its_menu_in_that_language() {
    let skip = make_token("shell-skip", &[], &[], None);
    let known = make_token("shell-name", &[], &[], Some("Name"));
    let unknown = make_token("nav-x", &[], &[], Some("Only English"));
    let html = page(&format!("<a>{skip}</a><b>{known}</b><i>{unknown}</i><u>{}</u>", make_token("shell-extra", &[], &[], None)));
    let (_dir, l10n, site) = site(&html, &format!("{DE_SHELL}shell-name = Bezeichnung\n"));
    std::fs::create_dir_all(site.join("de/legal")).unwrap();
    std::fs::write(site.join("de/legal/x.html"), &html).unwrap();
    run_with(&site, &l10n, false, &inputs(&[], &format!("{EN_SHELL}shell-name = Name\n"))).unwrap();
    let german = std::fs::read_to_string(site.join("de/legal/x.html")).unwrap();
    for text in [">Zum Hauptinhalt springen</a>", ">Bezeichnung</b>", ">Only English</i>", ">Never used</u>"] {
        assert!(german.contains(text), "{text}: {german}");
    }
    let english = std::fs::read_to_string(site.join("index.html")).unwrap();
    assert!(english.contains(">Skip to main content</a>") && english.contains(">Name</b>"), "{english}");
}

/// The summary goes to the public log of a build, and a legal page holds the imprint.
#[test]
fn the_summary_shows_no_text_of_a_legal_page() {
    let html = page(&format!("<a>{}</a><p>Zirkonweg 1</p>", make_token("shell-skip", &[], &[], None)));
    let (_dir, l10n, site) = site(&html, DE_SHELL);
    for folder in ["legal", "de/legal"] {
        std::fs::create_dir_all(site.join(folder)).unwrap();
        std::fs::write(site.join(folder).join("imprint.html"), &html).unwrap();
    }
    let lines = run_with(&site, &l10n, false, &inputs(&[], EN_SHELL)).unwrap().lines;
    let line = |rel: &str| lines.iter().find(|l| l.contains(&format!("not offered, {rel}:"))).cloned().unwrap_or_default();
    assert!(line("index.html").contains("Zirkonweg"), "a page of another kind shows its texts: {lines:?}");
    assert!(line("legal/imprint.html").contains("text(s) that are no key"), "{lines:?}");
    assert!(!line("legal/imprint.html").contains("Zirkonweg") && !line("de/legal/imprint.html").contains("Zirkonweg"), "{lines:?}");
}
