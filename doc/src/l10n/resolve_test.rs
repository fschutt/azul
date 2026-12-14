use super::*;
use crate::l10n::catalog::Catalog;

fn catalog() -> Catalog {
    let shell = "shell-skip = Skip to main content\n\
                 shell-count = { $n } things\n\
                 shell-credit = <a n=\"amdg\">A.M.D.G.</a> - { -azul } Project 2026\n\
                 shell-lamp = Light / dark\n\
                 shell-note = Use <code>azul</code> now\n\
                 shell-files =\n    { $n ->\n        [one] { $n } file\n       *[other] { $n } files\n    }\n";
    let catalog = Catalog::from_sources(
        "en",
        &[
            ("brands".to_string(), "-azul = Azul\n".to_string()),
            ("shell".to_string(), shell.to_string()),
        ],
    );
    assert!(catalog.problems.is_empty(), "{:?}", catalog.problems);
    catalog
}

fn token(key: &str) -> String {
    make_token(key, &[], &[], None)
}

fn resolved(html: &str) -> Resolved {
    resolve_page(html, &catalog())
}

#[test]
fn a_token_is_the_whole_text_of_its_element() {
    let r = resolved(&format!("<a href=\"#main\" class=\"skip\">{}</a>", token("shell-skip")));
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    assert_eq!(
        r.html,
        "<a href=\"#main\" class=\"skip\" data-i18n=\"shell-skip\">Skip to main content</a>"
    );
    assert!(r.used.keys.contains("shell-skip"));
}

#[test]
fn whitespace_around_the_token_stays() {
    let r = resolved(&format!("<p>\n  {}\n</p>", token("shell-skip")));
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    assert_eq!(r.html, "<p data-i18n=\"shell-skip\">\n  Skip to main content\n</p>");
}

#[test]
fn an_element_with_other_elements_marks_its_first_text() {
    let r = resolved(&format!("<button><svg></svg>{}</button>", token("shell-skip")));
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    assert_eq!(r.html, "<button data-i18n-t=\"shell-skip\"><svg></svg>Skip to main content</button>");
}

#[test]
fn an_attribute_is_a_key_too() {
    let html = format!(
        "<button class=\"fl-lamp\" aria-label=\"{0}\" title=\"{0}\"><svg></svg></button>",
        token("shell-lamp")
    );
    let r = resolved(&html);
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    assert_eq!(
        r.html,
        "<button class=\"fl-lamp\" aria-label=\"Light / dark\" title=\"Light / dark\" data-i18n-attr=\"aria-label:shell-lamp,title:shell-lamp\"><svg></svg></button>"
    );
}

#[test]
fn text_and_attribute_of_one_element_both_are_marked() {
    let html = format!("<a aria-label=\"{}\">{}</a>", token("shell-lamp"), token("shell-skip"));
    let r = resolved(&html);
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    assert!(r.html.contains(" data-i18n=\"shell-skip\" data-i18n-attr=\"aria-label:shell-lamp\">"), "{}", r.html);
}

#[test]
fn a_void_tag_gets_its_marker_before_the_end() {
    let r = resolved(&format!("<img src=\"a.png\" alt=\"{}\"><meta name=\"description\" content=\"{}\">", token("shell-lamp"), token("shell-skip")));
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    assert_eq!(
        r.html,
        "<img src=\"a.png\" alt=\"Light / dark\" data-i18n-attr=\"alt:shell-lamp\"><meta name=\"description\" content=\"Skip to main content\" data-i18n-attr=\"content:shell-skip\">"
    );
}

#[test]
fn variables_are_written_in_and_kept_for_the_script() {
    let r = resolved(&format!(
        "<span>{}</span><i title=\"{}\"></i>",
        make_token("shell-count", &[("n", "34")], &[], None),
        make_token("shell-count", &[("n", "A<'B")], &[], None)
    ));
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    assert_eq!(
        r.html,
        "<span data-i18n=\"shell-count\" data-i18n-args='{\"\":{\"n\":\"34\"}}'>34 things</span><i title=\"A&lt;'B things\" data-i18n-attr=\"title:shell-count\" data-i18n-args='{\"title\":{\"n\":\"A&lt;&#39;B\"}}'></i>"
    );
}

#[test]
fn a_plural_is_chosen_for_english() {
    let one = resolved(&format!("<b>{}</b>", make_token("shell-files", &[("n", "1")], &[], None)));
    let many = resolved(&format!("<b>{}</b>", make_token("shell-files", &[("n", "34")], &[], None)));
    assert!(one.html.contains(">1 file</b>"), "{}", one.html);
    assert!(many.html.contains(">34 files</b>"), "{}", many.html);
}

#[test]
fn a_rich_text_keeps_the_attributes_of_its_anchors() {
    let html = format!(
        "<p>{}</p>",
        make_token("shell-credit", &[], &[("amdg", "href=\"https://x.example/\" target=\"_blank\"")], None)
    );
    let r = resolved(&html);
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    assert_eq!(
        r.html,
        "<p data-i18n=\"shell-credit\"><a data-n=\"amdg\" href=\"https://x.example/\" target=\"_blank\">A.M.D.G.</a> - Azul Project 2026</p>"
    );
    let plain = resolved(&format!("<p>{}</p>", make_token("shell-note", &[], &[], None)));
    assert_eq!(plain.html, "<p data-i18n=\"shell-note\">Use <code>azul</code> now</p>");
}

#[test]
fn a_mirrored_key_carries_its_own_english() {
    let r = resolved(&format!("<p>{}</p>", make_token("app-x-card", &[], &[], Some("Fast & small"))));
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    assert_eq!(r.html, "<p data-i18n=\"app-x-card\">Fast &amp; small</p>");
    assert_eq!(r.used.mirrors.get("app-x-card").map(String::as_str), Some("Fast & small"));
    assert!(r.used.keys.is_empty());
}

#[test]
fn english_that_passed_a_markdown_renderer_is_carried_as_hex_and_escaped_as_that_renderer_escapes() {
    let t = make_token_md("app-x-card-1", "Say \"hi\" & go <now>\nand 日本");
    assert!(!t.contains("hi") && !t.contains('&'), "the words are not in the token as they are: {t}");
    let r = resolved(&format!("<p>{t}</p>"));
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    assert_eq!(r.html, "<p data-i18n=\"app-x-card-1\">Say &quot;hi&quot; &amp; go &lt;now&gt;\nand 日本</p>");
    assert_eq!(r.used.mirrors.get("app-x-card-1").map(String::as_str), Some("Say \"hi\" & go <now>\nand 日本"));
    // in an attribute the same escape is the one of an attribute
    let r = resolved(&format!("<img alt=\"{}\">", make_token_md("app-x-alt-1", "A \"b\"")));
    assert_eq!(r.html, "<img alt=\"A &quot;b&quot;\" data-i18n-attr=\"alt:app-x-alt-1\">");
}

#[test]
fn a_token_that_stands_alone_gives_its_english_for_a_drop_cap() {
    let inner = |t: &str| t.strip_prefix(OPEN).and_then(|t| t.strip_suffix(CLOSE)).unwrap().to_string();
    let (key, english, quoted) = lone_token(&inner(&make_token("app-x-card", &[], &[], Some("Fast & small")))).unwrap();
    assert_eq!((key.as_str(), english.as_str(), quoted), ("app-x-card", "Fast & small", false));
    let (_, english, quoted) = lone_token(&inner(&make_token_md("app-x-card", "Say \"hi\""))).unwrap();
    assert_eq!((english.as_str(), quoted), ("Say \"hi\"", true));
    // the English of a key of the files, when it is words and nothing else
    let (_, english, _) = lone_token(&inner(&token("shell-skip"))).unwrap();
    assert_eq!(english, "Skip to main content");
    assert!(lone_token(&inner(&make_token("shell-count", &[("n", "3")], &[], None))).is_none(), "a variable: no");
    assert!(lone_token(&inner(&token("shell-footer"))).is_none(), "markup: no");
}

#[test]
fn a_value_with_markup_goes_through_the_scanner_of_the_html() {
    // the English of a mirror, a value and the attributes of an anchor hold what an HTML scanner would read as markup
    let inner = |t: &str| t.strip_prefix(OPEN).and_then(|t| t.strip_suffix(CLOSE)).unwrap().to_string();
    let english = "--network fake:<file> reads \"a\" file & 50%2F of 'x'";
    let attrs = "href=\"/ui/\"";
    let text = make_token("app-x-card", &[("command", "a \"b\" <c>")], &[("docs", attrs)], Some(english));
    assert!(!text.contains(['<', '>', '"', '\'']), "{text:?}");
    let token = parse_token(&inner(&text)).unwrap();
    assert_eq!(token.english.as_deref(), Some(english));
    assert_eq!(token.vars, vec![("command".to_string(), "a \"b\" <c>".to_string())]);
    assert_eq!(token.anchors, vec![("docs".to_string(), attrs.to_string())]);
    // a page whose text holds such a token is resolved
    let r = resolved(&format!("<p>{text}</p>"));
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    assert!(r.html.contains("fake:&lt;file&gt; reads"), "{}", r.html);
}

#[test]
fn a_page_without_keys_is_not_changed() {
    let page = "<!DOCTYPE html><html lang=\"en\"><body><p class=\"a\">Text &amp; more</p><script>var a = '<b>';</script></body></html>";
    let r = resolved(page);
    assert_eq!(r.html, page);
    assert!(r.problems.is_empty());
}

#[test]
fn a_dropcap_marker_of_the_generator_counts_as_a_use() {
    let r = resolved("<p class=\"dropcap-kanzlei dc-S\" data-i18n-dc=\"shell-skip\"><span class=\"dropcap\">S</span>kip</p>");
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    assert!(r.used.keys.contains("shell-skip"));
    // a key that the files do not define is a mirror whose line is not written yet: the pass says so for an offered page
    let unwritten = resolved("<p data-i18n-dc=\"shell-nothing\">x</p>");
    assert!(unwritten.problems.is_empty(), "{:?}", unwritten.problems);
    assert!(unwritten.used.mirrors.contains_key("shell-nothing"));
    assert!(!unwritten.used.keys.contains("shell-nothing"));
}

#[test]
fn what_a_generator_may_not_do_is_an_error() {
    let t = token("shell-skip");
    let cases: Vec<(String, &str)> = vec![
        (format!("<script>var a = '{t}';</script>"), "inside a <script>"),
        (format!("<a href=\"{t}\">x</a>"), "not a text a reader sees"),
        (format!("<a class=\"{t}\">x</a>"), "not a text a reader sees"),
        (format!("<p>Hello {t}</p>"), "other text"),
        (format!("<p>{t}{t}</p>"), "key(s)"),
        (format!("<p>{t}<b>x</b>{t}</p>"), "two texts"),
        (format!("<p title=\"a {t}\">x</p>"), "one key and nothing else"),
        (token("shell-nothing") + "x", "outside every element"),
        (format!("<p>{}</p>", token("shell-nothing")), "not defined"),
        (format!("<p>{}</p>", token("Not A Key")), "is not a key"),
        (format!("<p>{}</p>", make_token("shell-count", &[], &[], None)), "not given"),
        (format!("<p>{}</p>", make_token("shell-credit", &[], &[], None)), "anchor"),
        (format!("<p title=\"{}\">x</p>", token("shell-note")), "markup in an attribute"),
        (
            format!("<p><b>x</b>{}</p>", make_token("shell-credit", &[], &[("amdg", "href=\"/x\"")], None)),
            "rich text",
        ),
        (format!("<!-- {t} --><p>x</p>"), "comment"),
    ];
    for (html, word) in cases {
        let r = resolved(&html);
        assert!(
            r.problems.iter().any(|p| p.contains(word)),
            "{html:?} gave {:?}, wanted a problem with `{word}`",
            r.problems
        );
    }
}

#[test]
fn a_token_and_its_fields_read_back() {
    let text = make_token("shell-count", &[("n", "3"), ("name", "A")], &[("docs", "href=\"/ui/\"")], Some("English"));
    let inner = text.strip_prefix(OPEN).unwrap().strip_suffix(CLOSE).unwrap();
    let token = parse_token(inner).unwrap();
    assert_eq!(token.key, "shell-count");
    assert_eq!(token.vars, vec![("n".to_string(), "3".to_string()), ("name".to_string(), "A".to_string())]);
    assert_eq!(token.anchors, vec![("docs".to_string(), "href=\"/ui/\"".to_string())]);
    assert_eq!(token.english.as_deref(), Some("English"));
    assert!(parse_token("shell-count\u{E002}x").is_err());
    assert!(parse_token("Bad Key").is_err());
}

#[test]
fn edits_that_overlap_are_reported() {
    let mut problems = Vec::new();
    let out = apply("abcdef", vec![(0, 3, "X".to_string()), (2, 4, "Y".to_string())], &mut problems);
    assert_eq!(out, "Xdef");
    assert_eq!(problems.len(), 1);
}
