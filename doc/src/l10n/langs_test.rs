use super::*;

#[test]
fn the_languages_of_the_site_are_read() {
    let languages = Languages::parse(&languages_text()).unwrap();
    let codes: Vec<&str> = languages.list.iter().map(|l| l.code.as_str()).collect();
    assert_eq!(codes, vec!["en", "de", "fr", "pt-BR", "es", "it", "pl"]);
    assert_eq!(languages.get("pl").unwrap().plural, vec!["one", "few", "many", "other"]);
    assert!(languages.get("de").is_some());
    assert!(languages.get("xx").is_none());
}

#[test]
fn a_bad_languages_file_is_refused_with_every_reason() {
    let text = "[[language]]\ncode = \"de\"\nnative = \"Deutsch\"\nstatus = \"draft\"\nplural = [\"one\"]\n\
                [[language]]\ncode = \"de\"\nnative = \"x\"\ndir = \"rtl\"\nstatus = \"live\"\nplural = [\"one\", \"other\"]\n";
    let problems = Languages::parse(text).unwrap_err().join("\n");
    assert!(problems.contains("listed twice"), "{problems}");
    assert!(problems.contains("none of source, draft, released"), "{problems}");
    assert!(problems.contains("right-to-left"), "{problems}");
    assert!(problems.contains("with \"other\""), "{problems}");
    assert!(problems.contains("the first language must be `en`"), "{problems}");
    assert!(Languages::parse("not toml [").is_err());
}

#[test]
fn released_and_translated_languages_are_told_apart() {
    let text = "[[language]]\ncode = \"en\"\nnative = \"English\"\nstatus = \"source\"\nplural = [\"one\", \"other\"]\n\
                [[language]]\ncode = \"de\"\nnative = \"Deutsch\"\nstatus = \"released\"\nplural = [\"one\", \"other\"]\n\
                [[language]]\ncode = \"fr\"\nnative = \"Français\"\nstatus = \"draft\"\nplural = [\"one\", \"other\"]\n";
    let languages = Languages::parse(text).unwrap();
    assert_eq!(languages.released().len(), 1);
    assert_eq!(languages.translated().len(), 2);
}

#[test]
fn the_offered_pages_are_addresses() {
    let pages = parse_offered("pages = [\"/\", \"/storage\", \"/apps/azdrive\"]").unwrap();
    assert_eq!(pages.len(), 3);
    for bad in ["pages = [\"storage\"]", "pages = [\"/storage/\"]", "pages = [\"/a.html\"]", "pages = [\"/a\", \"/a\"]"] {
        assert!(parse_offered(bad).is_err(), "{bad}");
    }
    assert!(parse_offered(&offered_text()).is_ok());
}

#[test]
fn the_stale_keys_are_listed_by_language() {
    let text = "[[group]]\nlanguages = [\"fr\", \"pl\"]\nkeys = [\"pp-ci-f1-text\", \"front-faq-3-a\"]\n\
                [[group]]\nlanguages = [\"fr\"]\nkeys = [\"shell-skip\"]\n";
    let stale = parse_stale(text).unwrap();
    assert_eq!(stale["fr"].len(), 3);
    assert_eq!(stale["pl"].len(), 2);
    assert!(!stale.contains_key("de"));
    assert!(parse_stale("").unwrap().is_empty());
    for bad in [
        "[[group]]\nlanguages = [\"fr\"]\nkeys = [\"Not A Key\"]",
        "[[group]]\nlanguages = [\"fr\", \"fr\"]\nkeys = [\"a-b\"]",
        "group = 3",
    ] {
        assert!(parse_stale(bad).is_err(), "{bad}");
    }
}

#[test]
fn an_address_with_below_offers_it_and_the_pages_under_it() {
    let offered = parse_offered("pages = [\"/\", \"/storage\"]\nbelow = [\"/ui/guide\"]\n").unwrap();
    assert!(is_offered(&offered, "/"));
    assert!(is_offered(&offered, "/storage"));
    assert!(!is_offered(&offered, "/storage/docs"), "a listed page offers itself only");
    assert!(is_offered(&offered, "/ui/guide"));
    assert!(is_offered(&offered, "/ui/guide/install"));
    assert!(!is_offered(&offered, "/ui/guidebook"), "a prefix ends at a slash");
    assert!(!is_offered(&offered, "/ui"));
    let problems = parse_offered("below = [\"/\", \"/ui/\"]\n").unwrap_err();
    assert_eq!(problems.len(), 2, "{problems:?}");
}

#[test]
fn a_prepared_page_is_offered_alone_and_its_neighbours_are_not() {
    let offered = parse_offered("pages = [\"/\"]\nprepared = [\"/ui\"]\n").unwrap();
    assert!(is_offered(&offered, "/ui"));
    assert!(!is_offered(&offered, "/ui/widgets"));
    assert!(!offered.contains("/ui"), "a prepared page is not a page that is translated");
    assert!(parse_offered("prepared = [\"/ui/\"]\n").is_err());
}
