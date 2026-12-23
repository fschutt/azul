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
    let start = std::time::Instant::now();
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
    let start = std::time::Instant::now();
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
