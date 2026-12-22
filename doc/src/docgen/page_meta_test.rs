// Tests of the pass that gives each page its description, its address and its card (page_meta.rs).
use super::*;

const LONG: &str = "Storage Server turns your servers into encrypted storage that you can use yourself or sell.";

fn page(head: &str, main: &str) -> String {
    format!("<!DOCTYPE html>\n<html lang=\"en\" data-accent=\"pink\">\n<head>\n<title data-i18n=\"t\">Storage Server - Azlin</title>\n{head}</head>\n<body><nav><p>The navigation has words of its own, and they say nothing about this page.</p></nav>\n<main id=\"main-content\">{main}</main></body></html>\n")
}

fn site(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (name, html) in files {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, html).unwrap();
    }
    dir
}

fn texts(toml: &str) -> Texts {
    Texts::parse(toml).unwrap()
}

#[test]
fn the_description_is_the_first_paragraph_of_the_page_that_says_something() {
    let html = page("", &format!("<h1>Storage</h1><p class=\"docs-meta\">A line about the date and the author of the page.</p><p>Short.</p><p class=\"x\" data-i18n=\"k1\"><span class=\"dropcap\">S</span>{}</p><p>Another paragraph that comes later on the page.</p>", &LONG[1..]));
    let about = Reader::new().read(&html).unwrap();
    assert_eq!(about.lead.as_deref(), Some(LONG));
    assert_eq!(about.lead_key.as_deref(), Some("k1"));
    assert_eq!((about.title.as_str(), about.name.as_str()), ("Storage Server - Azlin", "Storage Server"));
    assert_eq!(about.description, None);
}

#[test]
fn markup_and_entities_are_read_as_words() {
    let html = page("", "<p>Files &amp; folders<br>of <code>your</code>\n   team <svg><title>x</title></svg>stay on <a href=\"/a\">your own</a> servers.</p>");
    assert_eq!(Reader::new().read(&html).unwrap().lead.as_deref(), Some("Files & folders of your team stay on your own servers."));
}

#[test]
fn a_stub_that_forwards_and_a_file_without_a_main_part_are_no_pages() {
    let reader = Reader::new();
    assert!(reader.read("<html><head><title>Moved</title><meta http-equiv=\"refresh\" content=\"0; url=/x\"></head><body><main></main></body></html>").is_none());
    assert!(reader.read("<html><head><title>Placeholder</title></head><body>x</body></html>").is_none());
}

#[test]
fn a_long_text_is_cut_after_a_sentence_or_after_a_word() {
    let two = "The first sentence is about as long as a sentence is. The second one goes on and on until nobody reads it.";
    assert_eq!(cut(two, 200), two);
    assert_eq!(cut(two, 80), "The first sentence is about as long as a sentence is.");
    // a sentence that ends too early would say too little
    let early = "Yes. This text goes on for a long time without a full stop, so that it has to be cut somewhere";
    assert_eq!(cut(early, 40), "Yes. This text goes on for a long time\u{2026}");
    // the version number is no end of a sentence, and a letter of more than one byte is not cut in two
    assert_eq!(cut("Version 0.2.0 läuft überall und für jeden, der möchte", 30), "Version 0.2.0 läuft überall\u{2026}");
}

#[test]
fn a_description_does_not_end_in_the_colon_before_a_list() {
    assert_eq!(cut("There are two ways to make text editable:", 200), "There are two ways to make text editable\u{2026}");
    assert_eq!(cut("The layout of a page is a tree of boxes that lie in each other. Two rules hold:", 200), "The layout of a page is a tree of boxes that lie in each other.");
}

#[test]
fn the_most_literal_line_of_the_file_wins_and_a_star_is_one_part() {
    let texts = texts("[[page]]\naddress = \"/apps/*/releases\"\ntext = \"{name}: any\"\n[[page]]\naddress = \"/apps/mail/releases\"\ntext = \"mail\"\n");
    assert_eq!(texts.of("/apps/mail/releases", "x").as_deref(), Some("mail"));
    assert_eq!(texts.of("/apps/drive/releases", "Drive releases").as_deref(), Some("Drive releases: any"));
    assert_eq!(texts.of("/apps/drive/a/releases", "x"), None);
    assert_eq!(texts.of("/apps//releases", "x"), None);
    assert!(Texts::parse("[[page]]\naddress = \"apps/\"\ntext = \"x\"\n").is_err());
}

#[test]
fn two_pages_with_one_description_stop_the_build_and_so_does_a_page_without_one() {
    let html = page("", &format!("<p>{LONG}</p>"));
    let dir = site(&[("a.html", &html), ("a/index.html", &html), ("b.html", &html), ("c.html", &page("", "<h1>Nothing</h1>"))]);
    let problems = read_pages(dir.path(), &texts("")).err().unwrap();
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(problems[0].starts_with("/c has no paragraph"), "{problems:?}");
    assert!(problems[1].starts_with("/a, /b have the same description"), "{problems:?}");
    let pages = read_pages(dir.path(), &texts("[[page]]\naddress = \"/b\"\ntext = \"b\"\n[[page]]\naddress = \"/c\"\ntext = \"c\"\n")).ok().unwrap();
    assert_eq!(pages["/a"].files.len(), 2, "the two files of a page are one page");
}

#[test]
fn the_address_of_a_page_is_the_one_that_answers_without_a_detour() {
    let dir = site(&[("a.html", ""), ("a/index.html", ""), ("b/index.html", ""), ("index.html", "")]);
    assert_eq!(served(dir.path(), "/a"), "/a");
    assert_eq!(served(dir.path(), "/b"), "/b/");
    assert_eq!(served(dir.path(), "/b/"), "/b/");
    assert_eq!(served(dir.path(), "/"), "/");
}

#[test]
fn a_page_shows_the_card_of_the_nearest_page_above_it() {
    let cards = card_pages(&apps::site_map());
    for (address, owner) in [
        ("/", "/"),
        ("/storage", "/storage"),
        ("/storage/docs/backups", "/storage"),
        ("/storagebox", "/"),
        ("/ui/guide/dom", "/ui"),
        ("/apps", "/apps"),
        ("/apps/mail/docs", "/apps/mail"),
        ("/blog/hello-world", "/blog"),
        ("/de/legal/imprint", "/"),
    ] {
        assert_eq!(card_owner(&cards, address), owner, "{address}");
    }
    assert_eq!(cards["/blog"], None, "the blog has an orb of its own");
    assert_eq!(card_path("/"), "/cards/front.png");
    assert_eq!(card_path("/apps/mail"), "/cards/apps-mail.png");
}

#[test]
fn the_tags_name_the_page_its_address_and_its_card() {
    let html = page("", &format!("<p data-i18n=\"k1\">{LONG}</p>"));
    let dir = site(&[("storage.html", &html), ("storage/index.html", &html)]);
    let pages = read_pages(dir.path(), &texts("")).ok().unwrap();
    let block = tags(&pages["/storage"], "/storage", "https://azul.rs/storage", "/cards/storage.png");
    for line in [
        &format!("<meta name=\"description\" content=\"{LONG}\" data-i18n-attr=\"content:k1\">"),
        "<link rel=\"canonical\" href=\"https://azul.rs/storage\">",
        "<meta property=\"og:site_name\" content=\"Azlin\">",
        "<meta property=\"og:title\" content=\"Storage Server\">",
        &format!("<meta property=\"og:description\" content=\"{LONG}\">"),
        "<meta property=\"og:image\" content=\"https://azul.rs/cards/storage.png\">",
        "<meta name=\"twitter:card\" content=\"summary_large_image\">",
    ] {
        assert!(block.contains(line), "{line}\n{block}");
    }
    assert_eq!(super::super::site_urls::lint_page(&format!("<head>{block}</head>")), Vec::<String>::new(), "the lint of the addresses takes them");
}

#[test]
fn a_description_that_the_page_has_already_stays_and_is_not_written_twice() {
    let html = page("<meta name=\"description\" content=\"Azlin &amp; its own words.\">\n", &format!("<p>{LONG}</p>"));
    let dir = site(&[("index.html", &html)]);
    let pages = read_pages(dir.path(), &texts("")).ok().unwrap();
    let block = tags(&pages["/"], "/", "https://azul.rs/", "/cards/front.png");
    assert!(!block.contains("name=\"description\""), "{block}");
    assert!(block.contains("<meta property=\"og:description\" content=\"Azlin &amp; its own words.\">"), "{block}");
}

#[test]
fn a_whole_run_draws_the_card_writes_both_files_and_a_second_run_changes_nothing() {
    let html = page("", &format!("<p>{LONG}</p>"));
    let below = page("", "<p>Two kinds of backup belong to Storage Server, and this page tells you about both.</p>");
    let dir = site(&[("storage.html", &html), ("storage/index.html", &html), ("storage/docs.html", &below)]);
    let doc = Path::new(env!("CARGO_MANIFEST_DIR"));
    let report = run(dir.path(), doc, &ToolSettings::default()).unwrap();
    assert_eq!(report, Report { pages: 2, cards: 1 });
    let card = image::open(dir.path().join("cards/storage.png")).unwrap();
    assert_eq!((card.width(), card.height()), (share_card::WIDTH, share_card::HEIGHT));
    let first = fs::read_to_string(dir.path().join("storage/index.html")).unwrap();
    assert_eq!(first, fs::read_to_string(dir.path().join("storage.html")).unwrap());
    assert!(fs::read_to_string(dir.path().join("storage/docs.html")).unwrap().contains("/cards/storage.png"));
    assert_eq!(run(dir.path(), doc, &ToolSettings::default()).unwrap(), Report::default());
    assert_eq!(first, fs::read_to_string(dir.path().join("storage.html")).unwrap());
}

#[test]
fn the_file_of_the_descriptions_is_valid_and_says_nothing_twice() {
    let Texts(entries) = Texts::embedded().unwrap();
    for (n, entry) in entries.iter().enumerate() {
        let length = entry.text.chars().count();
        assert!((DESCRIPTION_MIN..=DESCRIPTION_MAX).contains(&length), "{}: {length} characters", entry.address);
        assert!(entries[..n].iter().all(|e| e.address != entry.address && e.text != entry.text), "{}", entry.address);
    }
}
