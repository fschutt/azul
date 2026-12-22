use super::*;

fn md(html: &str) -> String {
    to_markdown(html, &mut |src, _| src.to_string())
}

#[test]
fn the_elements_of_a_note_become_markdown() {
    assert_eq!(md("<div>Milk</div><div>Eggs</div>"), "Milk\n\nEggs");
    assert_eq!(md("<h2>Plan</h2><p>a <b>bold</b> and <i>it</i></p>"), "## Plan\n\na **bold** and *it*");
    assert_eq!(md("<ul><li>a</li><li>b<ul><li>c</li></ul></li></ul><p>x</p>"), "- a\n- b\n    - c\n\nx");
    assert_eq!(md("<ol start=3><li>a<li>b</ol>"), "3. a\n4. b");
    assert_eq!(md("a<br>b"), "a\n\nb");
    assert_eq!(md("<blockquote>q</blockquote>after"), "> q\n\nafter");
    assert_eq!(md("<ul><li class='checked'>done</li><li class='unchecked'>open</li></ul>"), "- [x] done\n- [ ] open");
    assert_eq!(md("<li><input type=checkbox checked>done</li>"), "- [x] done");
}

#[test]
fn a_mark_touches_its_words_and_an_empty_one_goes() {
    assert_eq!(md("<b>a </b>b"), "**a** b");
    assert_eq!(md("<b></b>x<i> </i>y"), "xy");
    assert_eq!(md("<b>a</b><b>b</b>"), "**ab**");
    assert_eq!(md("<i><b>x</b></i>"), "***x***");
    assert_eq!(md("<b>a<br>b</b>"), "**a**\n\n**b**");
    assert_eq!(md("<u>a</u>"), "<u>a</u>");
}

#[test]
fn text_that_looks_like_markdown_stays_text() {
    assert_eq!(md("<p># no heading *x* _y_ [z]</p>"), "\\# no heading \\*x\\* \\_y\\_ \\[z\\]");
    assert_eq!(md("<p>1. no list</p>"), "1\\. no list");
    assert_eq!(md("<p>#tag stays</p>"), "#tag stays");
    assert_eq!(escape("- a\n+ b\n> c\n---\n12) x\n2026 y\n-5 degrees"), "\\- a\n\\+ b\n\\> c\n\\---\n12\\) x\n2026 y\n-5 degrees");
    assert_eq!(escape("a < b & c"), "a \\< b \\& c");
}

#[test]
fn a_link_keeps_its_words_and_only_an_address_a_note_may_open() {
    assert_eq!(md("<a href='https://x.example/a b'>here</a>"), "[here](https://x.example/a%20b)");
    assert_eq!(md("<a href='javascript:alert(1)'>here</a>"), "here");
    assert_eq!(md("<a href='https://x.example'></a>"), "[https://x.example](https://x.example)");
    assert_eq!(md("<a href='https://x.example'>a<br>b</a>"), "a\n\nb (https://x.example)");
}

#[test]
fn scripts_and_comments_are_no_text_and_unknown_elements_keep_theirs() {
    assert_eq!(md("<script>if (a<b) steal()</script><style>p{}</style><!-- c --><custom>x</custom>"), "x");
    assert_eq!(md("a <script>never ends"), "a");
}

#[test]
fn broken_html_gives_the_text_it_holds() {
    assert_eq!(md("a < b and 3<4"), "a \\< b and 3\\<4");
    assert_eq!(md("<p>x<div"), "x");
    assert_eq!(md("</p></ul></b>x"), "x");
    assert_eq!(md("<<<>>>"), "\\<\\<\\<>>>");
    assert_eq!(md("&amp;&#228;&#xE4;&unknown;&#0;&"), "\\&ää\\&unknown;\\&#0;\\&");
    // deep nesting ends
    let deep = "<ul><li>".repeat(5_000) + "x";
    assert!(md(&deep).ends_with('x'));
}

#[test]
fn a_table_becomes_a_pipe_table() {
    assert_eq!(md("<table><tr><th>A</th><th>B|C</th></tr><tr><td><div>1</div></td></tr></table>"), "| A | B\\|C |\n| --- | --- |\n| 1 |  |");
}

#[test]
fn an_image_asks_what_its_address_becomes() {
    let mut asked = Vec::new();
    let out = to_markdown("<img src='data:image/png;base64,AA==' alt='cat'>", &mut |src, name| {
        asked.push((src.to_string(), name.to_string()));
        String::from("x/1.png")
    });
    assert_eq!(out, "![cat](x/1.png)");
    assert_eq!(asked, vec![("data:image/png;base64,AA==".to_string(), "cat".to_string())]);
}

#[test]
fn plain_text_is_one_paragraph_per_line() {
    assert_eq!(paragraphs("milk\neggs\n\n\n- bread"), "milk\n\neggs\n\n\\- bread");
}
