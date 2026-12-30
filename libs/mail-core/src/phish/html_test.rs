use super::*;

fn links(html: &str) -> Vec<(String, String)> {
    read(html)
        .links
        .into_iter()
        .map(|a| (a.text, a.href))
        .collect()
}

fn one(text: &str, href: &str) -> Vec<(String, String)> {
    vec![(text.to_string(), href.to_string())]
}

#[test]
fn a_link_has_its_text_and_its_target() {
    for html in [
        "<a href=\"https://a.example/x\">Go on</a>",
        "<A HREF='https://a.example/x' style=\"color:red\"> Go\n on </A>",
        "<a class=x href=https://a.example/x>Go <b>on</b></a>",
        "<a href = \"https://a.example/x\"><span>Go</span> on",
        "<a title=\"a > b\" href=\"https://a.example/x\">Go on</a>",
        "<a href=\"https://a.example/x\">Go on<a href=>",
        "<p><!-- <a href=\"https://b.example\">no</a> --><a href=\"https:&#47;&#x2F;a.example&sol;x\">Go&nbsp;on</a>",
        "<style>a > b { }</style><script>\"<a href='https://b.example'>\"</script><a href=\"https://a.example/x\">Go on</a>",
    ] {
        assert_eq!(links(html)[0], one("Go on", "https://a.example/x")[0], "{html}");
    }
    assert_eq!(links("<a name=x>No target</a>"), []);
    assert_eq!(
        links("<a href=\"https://a.example\"><img alt=\"www.b.example\" src=x></a>"),
        one("www.b.example", "https://a.example")
    );
    assert_eq!(links("1 < 2 <a href=x>y</a>"), one("y", "x"));
}

#[test]
fn fields_programs_and_pictures_are_seen() {
    let page = read("<form><input type=hidden><input type='PASSWORD'></form>");
    assert!(page.password && page.form);
    assert!(!read("<input type=hidden>").form);
    assert!(
        read("<script>x</script>").active && read("<META http-equiv=Refresh content=0>").active
    );
    assert!(!read("<p>script password form</p>").active);
    let page = read("<img src=x><p>ab c</p>");
    assert_eq!((page.pictures, page.letters), (1, 3));
}

#[test]
fn broken_and_huge_documents_come_to_an_end() {
    for html in [
        "<",
        "<a",
        "<a href",
        "<a href=",
        "<a href=\"",
        "<!--",
        "</",
        "<a href='x'",
        "&",
        "&#;",
        "&#x110000;",
        "&#0;",
        "<ä>",
        "<a ä=ö href=ü>é</a>",
        "<//>",
        "<a / / href=x>",
    ] {
        let _ = read(html);
    }
    let start = azul_storage::testing::Worked::new();
    let _ = read(&"<style>".repeat(200_000));
    let _ = read(&"<a href=x>".repeat(200_000));
    let _ = read(&"<a b='".repeat(200_000));
    let _ = read(&"&".repeat(1_000_000));
    let _ = read(&format!("<a href=x>{}", "&amp;".repeat(400_000)));
    let _ = read(&"é".repeat(3_000_000));
    assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
    let page = read(&"<a href=x>y</a>".repeat(MOST_LINKS + 1));
    assert!(page.links.len() == MOST_LINKS && page.cut);
}

#[test]
fn the_text_of_a_page_is_read_and_what_is_quoted_is_apart() {
    let words = |text: &str| {
        text.split_whitespace()
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    let page = read("<style>x</style><p>Pay to <b>the</b> ac<b>count</b></p><td>A</td><td>B</td><blockquote>old<blockquote>older</blockquote>old</blockquote><p>below</p>");
    assert_eq!(
        words(&page.text),
        ["Pay", "to", "the", "account", "A", "B", "old", "older", "old", "below"]
    );
    assert_eq!(
        words(&page.own_text),
        ["Pay", "to", "the", "account", "A", "B", "below"],
        "an answer can stand below"
    );
    for quote in [
        "<div class=\"gmail_quote\"><div>old</div>old</div>new",
        "<blockquote></blockquote>new",
        "<BLOCKQUOTE>old</BLOCKQUOTE>new",
        "new<div id=divRplyFwdMsg>old</div>old",
        "new<div id=\"appendonsend\"></div>old",
    ] {
        assert_eq!(read(quote).own_text.trim(), "new", "{quote}");
    }
}

#[test]
fn no_sign_hides_a_link_that_the_page_shows() {
    for before in [
        "<svg><style></svg>",
        "<svg><title></svg>",
        "<math><title></math>",
        "<svg><![CDATA[><!--]]></svg>",
        "<svg/><style></style>",
        "<title></titlex><!-- </title>",
        "<iframe></iframex><!-- </iframe>",
        "<!-->",
        "<!--->",
        "<!-- x --!>",
        "<p b=c=\">",
        "<p b=c='>",
        "<p =\">",
        "<!x>",
        "</ >",
        "<?x>",
        "<p a=\"x\"b='>'>",
        "<textarea></textarea>",
        "<p\n/ / x>",
    ] {
        assert_eq!(
            links(&format!(
                "{before}<a href=\"https://a.example\">x</a><!-- -->"
            )),
            one("x", "https://a.example"),
            "{before}"
        );
    }
    // and none is found that the page does not show
    for hidden in [
        "<!-- <a href=x>y</a> -->",
        "<textarea><a href=x>y</a></textarea>",
        "<title><a href=x>y</a></title>",
        "<p title=\"<a href=x>y</a>\">",
        "<script><a href=x>y</a></script>",
    ] {
        assert_eq!(links(hidden), [], "{hidden}");
    }
    assert_eq!(
        links("<a href=x href=y>z</a>"),
        one("z", "x"),
        "the first counts"
    );
}

#[test]
fn a_reference_is_read_as_the_page_reads_it() {
    for href in [
        "https:&#47&#47a.example",
        "https:&#0000000000000047;&#x000000000000002f;a.example",
        "&Tab;https://a.example&NewLine;",
        "https&colon;//a&period;example",
    ] {
        assert_eq!(
            links(&format!("<a href=\"{href}\">x</a>")),
            one("x", "https://a.example"),
            "{href}"
        );
    }
    // the next value of an address is no reference
    assert_eq!(
        links("<a href=\"https://a.example/?a=1&lt=2&amp;b=3&copy=4\">x</a>"),
        one("x", "https://a.example/?a=1&lt=2&b=3&copy=4")
    );
    for odd in ["&#;", "&#x;", "&#0;", "&#99999999999999999999;", "&;", "&"] {
        assert_eq!(decoded(odd), odd);
    }
}

#[test]
fn a_page_of_nothing_but_comments_does_not_take_long() {
    let start = azul_storage::testing::Worked::new();
    for part in [
        "<!-- -->",
        "<!-- --!>",
        "<!--",
        "--!",
        "<title></titlex>",
        "<svg><![CDATA[",
        "&#0",
        "&amp",
        "</",
    ] {
        let _ = read(&part.repeat(300_000));
    }
    assert!(
        start.elapsed().as_secs() < 15,
        "{:?} without optimisation",
        start.elapsed()
    );
}

#[test]
fn what_a_style_hides_is_apart_from_what_is_seen() {
    for html in [
        "a<div style=\"display:none\">x<div>x</div>x</div>b",
        "a<span style='DISPLAY : NONE !important'>x</span>b",
        "a<p style=\"visibility:hidden\">x<p>b",
        "a<div hidden>x</div>b",
        "a<div style=\"max-height:0;overflow:hidden\">x</div>b",
        "a<div style=\"opacity:0\">x</div>b",
        "a<font style=\"font-size:0px\">x</font>b",
        "<style>.pre, #q { display: none } p { color: red }</style>a<div class=\"m pre\">x</div><i id=q>x</i>b",
        // a tag alone, a sheet behind the text, a group for every screen
        "<style>u{display:none}</style>a<u>x</u>b",
        "a<div class=pre>x</div>b<STYLE type=text/css>.pre{display:none}</STYLE>",
        "<style>@media screen { .pre { display:none } }</style>a<div class=pre>x</div>b",
        "<style>@media print, all{#q{visibility:hidden}}</style>a<i id=q>x</i>b",
    ] {
        let page = read(html);
        let seen: String = page.seen.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        assert_eq!(seen, "ab", "{html}");
        assert!(page.hidden.contains('x') && !page.hidden.contains('a') && !page.hidden.contains('b'), "{html}: {}", page.hidden);
        assert!(page.text.contains('x') && page.own_text.contains('x'), "{html}: it is still in the page");
    }
}

#[test]
fn what_a_newsletter_shows_is_not_taken_for_hidden() {
    for html in [
        // the outer table of a builder has no letters of its own
        "<td style=\"font-size:0px;padding:20px 0\"><div style=\"font-size:0\"><table><td style=\"font-size:13px\">x</td></table></div></td>",
        // hidden on a phone only
        "<style>@media (max-width:480px) { .wide { display:none } }</style><div class=wide>x</div>",
        "<style>.a.b { display:none } .a:hover { display:none }</style><div class=a>x</div>",
        // what hides a tag in one place hides it in no other
        "<style>.phone td { display:none } @media print { td { display:none } }</style><td>x</td>",
        // for Outlook, which reads the comment
        "<!--[if mso]><style>.a{display:none}</style><![endif]--><div class=a>x</div>",
        "<img style=\"display:none\">x",
        "<div style=\"overflow:hidden;width:600px\">x</div>",
        "<div style=\"display:block;opacity:1;height:0\">x</div>",
    ] {
        let page = read(html);
        assert!(page.seen.contains('x') && page.hidden.trim().is_empty(), "{html}: {:?}", page.hidden);
    }
}

/// Filler that nobody sees does not keep the text behind it from being read, and what is not read is said.
#[test]
fn what_is_not_read_of_a_long_page_is_said() {
    let hidden = format!("<div style=\"display:none\">{}</div>", "filler ".repeat(200_000));
    let page = read(&format!("{hidden}<p>the end</p>"));
    assert!(page.seen.contains("the end") && page.own_text.contains("the end"));
    assert_eq!(page.extent, Extent::Whole, "all in one piece: read to its end");
    let page = read(&format!("{hidden}<div hidden>more</div><p>the end</p>"));
    assert!(page.seen.contains("the end") && !page.hidden.contains("more"));
    assert_eq!(page.extent, Extent::Part);
    let page = read(&format!("<p>{}</p>  <p>the end</p>", "shown ".repeat(200_000)));
    assert_eq!((page.extent, page.seen.contains("the end")), (Extent::Part, false));
    assert_eq!(read("<p>short</p>").extent, Extent::Whole);
}

#[test]
fn many_names_and_open_style_sheets_take_no_time() {
    let start = azul_storage::testing::Worked::new();
    let _ = read(&"<style ".repeat(200_000));
    let _ = read(&"<style>@media all{".repeat(50_000));
    let names: String = (0..5_000).map(|n| format!(".n{n}{{display:none}}")).collect();
    let classes = "c ".repeat(100_000);
    let _ = read(&format!("<style>{names}</style>{}", format!("<p class=\"{classes}\">x").repeat(20)));
    assert!(start.elapsed().as_secs() < 15, "{:?} without optimisation", start.elapsed());
}

/// The words for a picture are shown while it is not loaded: they are read for numbers, and count for nothing else.
#[test]
fn the_words_for_a_picture_are_read_for_numbers_only() {
    let page = read("<p>a</p><img src=x alt=\"one &amp; two\"><blockquote><img alt=old></blockquote><img style=display:none alt=gone>");
    assert!(page.seen.contains("one & two") && !page.seen.contains("old") && !page.seen.contains("gone"), "{:?}", page.seen);
    assert!(page.quoted.contains("old") && page.hidden.contains("gone"));
    assert_eq!((page.text.contains("one"), page.letters), (false, 1));
    // what stands in two tags is apart, and the text of the page is as it was
    let page = read("KONTO1<span>GB82</span>");
    assert_eq!((page.seen.as_str(), page.text.as_str()), ("KONTO1\u{2063}GB82\u{2063}", "KONTO1GB82"));
}
