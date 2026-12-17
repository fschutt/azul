use super::*;

fn brands() -> BTreeSet<String> {
    ["Azul", "Azlin", "Rust"].iter().map(|s| s.to_string()).collect()
}

#[test]
fn a_file_is_a_page_at_an_address() {
    for (file, address) in [
        ("index.html", "/"),
        ("storage.html", "/storage"),
        ("storage/index.html", "/storage"),
        ("ui/guide/intro.html", "/ui/guide/intro"),
        ("ui/index.html", "/ui"),
        ("a\\b\\index.html", "/a/b"),
    ] {
        assert_eq!(page_address(file), address, "{file}");
    }
}

#[test]
fn names_numbers_and_acronyms_are_no_words() {
    let b = brands();
    for none in ["Azul", "AzDrive 0.2.0", "CPU / GPU", "iOS", "v1.2", "&middot;", "  ", "A.M.D.G.", "2026", "Rust"] {
        assert!(!has_words(none, &b), "{none}");
    }
    for some in ["Download", "Beta notice", "Download Azul", "Fast &amp; small", "é ç"] {
        assert!(has_words(some, &b) || some == "é ç", "{some}");
    }
    assert!(!has_words("é ç", &b));
}

#[test]
fn what_no_marker_covers_is_listed() {
    let page = "<html lang=\"en\"><head><title>Home page</title></head><body>\
        <a class=\"skip\" data-i18n=\"k\">Skip <b>now</b></a>\
        <p>Plain words here</p>\
        <p data-i18n-t=\"k2\">First text <b>second text</b></p>\
        <img src=\"a.png\" alt=\"A picture of things\">\
        <button aria-label=\"Close it\" data-i18n-attr=\"aria-label:k3\">x</button>\
        <div data-i18n-en=\"\"><p>Stays English</p><img alt=\"English alt\"></div>\
        <code>cargo build</code><pre>run the thing</pre>\
        <script>var words = 'in a script';</script><style>.a{content:'x'}</style>\
        <p lang=\"de\">Deutscher Text</p>\
        <span>Azul</span> <span>12</span>\
        </body></html>";
    let left = unmarked(page, &brands());
    assert_eq!(
        left,
        vec![
            "Home page".to_string(),
            "Plain words here".to_string(),
            "second text".to_string(),
            "<img alt=\"A picture of things\">".to_string(),
        ],
        "{left:?}"
    );
}

#[test]
fn a_marked_element_covers_what_is_inside_it() {
    let page = "<p data-i18n=\"k\">Some <a href=\"/x\">linked words</a> here</p><p data-i18n-dc=\"d\"><span>S</span>ome more words</p>";
    assert!(unmarked(page, &brands()).is_empty());
}

#[test]
fn a_command_of_a_terminal_panel_is_no_text_of_the_page() {
    let panel = "<div class=\"install-step\"><span class=\"command\">azci run -- echo hello</span><button data-copy=\"x\" data-i18n=\"shell-copy\">Copy</button></div>";
    assert!(unmarked(panel, &brands()).is_empty());
    let other = "<span class=\"commander\">azci run echo hello</span>";
    assert_eq!(unmarked(other, &brands()).len(), 1);
}

#[test]
fn a_meta_description_is_a_text() {
    let page = "<meta name=\"description\" content=\"Azul is a GUI library\"><meta name=\"description\" content=\"Azul is a GUI library\" data-i18n-attr=\"content:k\">";
    assert_eq!(unmarked(page, &brands()), vec!["<meta description=\"Azul is a GUI library\">".to_string()]);
}

fn german() -> Language {
    Language {
        code: "de".to_string(),
        native: "Deutsch".to_string(),
        dir: "ltr".to_string(),
        status: "released".to_string(),
        plural: vec!["one".to_string(), "other".to_string()],
    }
}

fn english() -> Language {
    Language {
        code: "en".to_string(),
        native: "English".to_string(),
        dir: "ltr".to_string(),
        status: "source".to_string(),
        plural: vec!["one".to_string(), "other".to_string()],
    }
}

#[test]
fn a_page_that_is_offered_gets_areas_script_and_switcher() {
    let page = "<!DOCTYPE html><html lang=\"en\"><head><title>x</title></head><body><main>m</main><footer><p>f</p></footer></body></html>";
    let de = german();
    let out = add_runtime(page, &["shell".to_string(), "front".to_string()], &[&de], &english()).unwrap();
    assert!(out.contains("<html lang=\"en\" data-i18n-areas=\"shell,front\">"), "{out}");
    assert!(out.contains("<!--i18n--><script>(function(){"), "{out}");
    assert!(out.contains("C=[\"de\"]"), "{out}");
    assert!(out.contains("<script src=\"/i18n.js\" defer></script><!--/i18n--></head>"), "{out}");
    // one line after the paragraph of the footer: the codes, alphabetical, the language of the page in brackets
    assert!(out.contains("<p>f</p><!--i18n--><p class=\"site-lang\" role=\"group\""), "{out}");
    assert!(
        out.contains("<a href=\"?lang=de\" lang=\"de\" hreflang=\"de\" translate=\"no\" data-site-lang=\"de\" title=\"Deutsch\">de</a> / <a href=\"?lang=en\" lang=\"en\" hreflang=\"en\" translate=\"no\" data-site-lang=\"en\" title=\"English\" aria-current=\"true\">[en]</a></p><!--/i18n--></footer>"),
        "{out}"
    );
    assert!(!out.contains("<button") && !out.contains("<nav") && !out.contains("aria-pressed"), "{out}");
    // once is enough
    assert_eq!(add_runtime(&out, &["shell".to_string()], &[&de], &english()).unwrap(), out);
    // a page without a footer cannot be offered
    assert!(add_runtime("<html><head></head><body></body></html>", &[], &[&de], &english()).is_err());
}

fn language(code: &str, native: &str) -> Language {
    Language {
        code: code.to_string(),
        native: native.to_string(),
        dir: "ltr".to_string(),
        status: "released".to_string(),
        plural: vec!["one".to_string(), "other".to_string()],
    }
}

/// The text of the line as a reader sees it: the codes and the separators.
fn read_line(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

#[test]
fn the_switcher_is_one_line_of_codes_alphabetical_with_the_language_of_the_page_in_brackets() {
    let de = german();
    assert_eq!(read_line(&switcher_html(&[&de], &english())), "de / [en]");
    // later languages join in alphabetical order, whatever the order of the list
    let fr = language("fr", "Francais");
    let pt = language("pt-BR", "Portugues");
    assert_eq!(read_line(&switcher_html(&[&pt, &fr, &de], &english())), "de / [en] / fr / pt-BR");
    // the name of each language in the language is its title, and every code is a link
    let line = switcher_html(&[&fr, &de], &english());
    assert!(line.contains("title=\"Francais\"") && line.contains("title=\"Deutsch\"") && line.contains("title=\"English\""), "{line}");
    assert_eq!(line.matches("<a href=\"?lang=").count(), 3, "{line}");
    // no dropdown, no flag, no button
    for old in ["<select", "<button", "flag", "<nav", "aria-pressed"] {
        assert!(!line.contains(old), "{old}: {line}");
    }
    // the line is there when the footer has no paragraph, and follows the last paragraph when it has
    let bare = "<html lang=\"en\"><head></head><body><footer><div class=\"container\"><p>credit</p></div></footer></body></html>";
    let out = add_runtime(bare, &["shell".to_string()], &[&de], &english()).unwrap();
    assert!(out.contains("<p>credit</p><!--i18n--><p class=\"site-lang\""), "{out}");
    assert!(out.contains("</p><!--/i18n--></div></footer>"), "the line stays in the container: {out}");
    let none = "<html lang=\"en\"><head></head><body><p>above</p><footer>x</footer></body></html>";
    let out = add_runtime(none, &["shell".to_string()], &[&de], &english()).unwrap();
    assert!(out.contains("x<!--i18n--><p class=\"site-lang\"") && out.contains("</p><!--/i18n--></footer>"), "{out}");
}

#[test]
fn the_snippets_can_be_taken_out_again_by_their_comments() {
    let page = "<html lang=\"en\"><head></head><body><footer></footer></body></html>";
    let de = german();
    let out = add_runtime(page, &["shell".to_string()], &[&de], &english()).unwrap();
    let mut stripped = out.clone();
    while let Some(a) = stripped.find("<!--i18n-->") {
        let b = stripped.find("<!--/i18n-->").unwrap() + "<!--/i18n-->".len();
        stripped.replace_range(a..b, "");
    }
    assert_eq!(stripped.replace(" data-i18n-areas=\"shell\"", ""), page);
}

#[test]
fn the_boot_snippet_fits_its_budget() {
    let snippet = BOOT.replace("__CODES__", "[\"de\",\"fr\",\"pt-BR\",\"es\",\"it\",\"pl\"]");
    assert!(snippet.len() <= 700, "{} bytes", snippet.len());
    assert!(snippet.contains("azlin-site-lang"));
    assert!(!snippet.contains("azul-lang"), "the picker of the programming languages has its own key");
}
