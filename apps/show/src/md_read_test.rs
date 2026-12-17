//! Lines of Markdown read into the items of a slide, and what the writer writes read back.

use super::*;
use crate::md_text::{escape_line_start, heading_markdown, inline_markdown};

fn items(text: &str) -> (Vec<Item>, Tally) {
    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    let mut tally = Tally::default();
    let items = read(&lines, &mut tally);
    (items, tally)
}

fn text_of(p: &Paragraph) -> String {
    p.runs.iter().map(|r| r.text.as_str()).collect()
}

/// The items as short lines: `# Title`, `P text`, `B1 text`, `IMG src`...
fn shape(text: &str) -> Vec<String> {
    items(text)
        .0
        .iter()
        .map(|item| match item {
            Item::Heading { level, paragraphs, .. } => {
                format!("H{level} {}", paragraphs.iter().map(text_of).collect::<Vec<_>>().join(" / "))
            }
            Item::Para(p) => format!("P {}", text_of(p)),
            Item::Bullet(p) => format!("B{} {}", p.level, text_of(p)),
            Item::Image { src, alt } => format!("IMG {src} [{alt}]"),
            Item::Embed { app, key } => format!("EMBED {app}/{key}"),
            Item::Table { rows, header } => format!("TABLE {rows:?} header={header}"),
            Item::Code { lang, text } => format!("CODE {lang}: {text}"),
            Item::Comment(c) => format!("COMMENT {c:?}"),
        })
        .collect()
}

#[test]
fn headings_paragraphs_and_lists_are_read_with_their_levels() {
    assert_eq!(
        shape("# Title\n\nA paragraph\nof two lines.\n\n- one\n  - two\n    - three\n- four\n\n1. numbered\n2. items\n"),
        [
            "H1 Title",
            "P A paragraph of two lines.",
            "B0 one",
            "B1 two",
            "B2 three",
            "B0 four",
            "B0 numbered",
            "B0 items",
        ]
    );
}

#[test]
fn a_loose_list_and_an_item_with_two_paragraphs_become_items() {
    assert_eq!(shape("- one\n\n- two\n\n  more of two\n"), ["B0 one", "B0 two", "B0 more of two"]);
}

#[test]
fn a_setext_heading_and_deeper_headings_are_headings() {
    assert_eq!(shape("Title\n=====\n\n### Third\n"), ["H1 Title", "H3 Third"]);
}

#[test]
fn emphasis_strike_and_underline_are_the_runs_formats() {
    let (items, _) = items("plain **bold** *italic* ~~gone~~ <u>under</u> ***both***\n");
    let Item::Para(p) = &items[0] else { panic!("a paragraph") };
    let formats: Vec<(String, bool, bool, bool, bool)> =
        p.runs.iter().map(|r| (r.text.clone(), r.bold, r.italic, r.underline, r.strike)).collect();
    assert_eq!(
        formats,
        vec![
            ("plain ".to_string(), false, false, false, false),
            ("bold".to_string(), true, false, false, false),
            (" ".to_string(), false, false, false, false),
            ("italic".to_string(), false, true, false, false),
            (" ".to_string(), false, false, false, false),
            ("gone".to_string(), false, false, false, true),
            (" ".to_string(), false, false, false, false),
            ("under".to_string(), false, false, true, false),
            (" ".to_string(), false, false, false, false),
            ("both".to_string(), true, true, false, false),
        ]
    );
}

#[test]
fn a_hard_break_in_a_paragraph_starts_another_paragraph_and_in_a_heading_another_line() {
    assert_eq!(shape("one  \ntwo\\\nthree\n"), ["P one", "P two", "P three"]);
    assert_eq!(shape("# Line one<br>line two\n"), ["H1 Line one / line two"]);
    assert_eq!(shape("# Line one<br/>line two<BR />three\n"), ["H1 Line one / line two / three"]);
}

#[test]
fn a_picture_is_an_item_on_its_own_and_ends_the_text_before_it() {
    assert_eq!(
        shape("![a chart](media/x.png)\n\ntext ![](media/y.png) more\n"),
        ["IMG media/x.png [a chart]", "P text", "IMG media/y.png []", "P more"]
    );
}

#[test]
fn a_link_keeps_its_text_and_shows_its_address_when_the_text_is_not_the_address() {
    let (list, tally) = items("see [the site](https://example.com) now\n");
    let Item::Para(p) = &list[0] else { panic!("a paragraph") };
    assert_eq!(text_of(p), "see the site (https://example.com) now");
    assert_eq!(tally.plain, 1);
    let (list, tally) = items("<https://example.com> and [mail@x.org](mailto:mail@x.org)\n");
    let Item::Para(p) = &list[0] else { panic!("a paragraph") };
    assert_eq!(text_of(p), "https://example.com and mail@x.org");
    assert_eq!(tally.plain, 0);
}

#[test]
fn a_link_alone_to_another_document_is_an_embedded_block() {
    assert_eq!(shape("[Budget](azlin:writer/doc-42)\n"), ["EMBED writer/doc-42"]);
    // not alone: it is a link in a text, which keeps its words
    assert_eq!(shape("see [Budget](azlin:writer/doc-42) here\n"), ["P see Budget here"]);
    assert_eq!(shape("[Budget](azlin:writer/doc-42) here\n"), ["P Budget here"]);
    assert_eq!(shape("[Budget](azlin:writer) and [x](azlin:/k)\n"), ["P Budget (azlin:writer) and x (azlin:/k)"]);
}

#[test]
fn a_table_is_rows_of_cells_with_its_header_flag() {
    assert_eq!(
        shape("| a | b |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |\n"),
        ["TABLE [[\"a\", \"b\"], [\"1\", \"2\"], [\"3\", \"4\"]] header=true"]
    );
    // a header row of empty cells is no header
    assert_eq!(shape("|  |  |\n| --- | --- |\n| 1 | 2 |\n"), ["TABLE [[\"1\", \"2\"]] header=false"]);
    // formatting in a cell is text
    assert_eq!(shape("| **a** | `b` |\n| --- | --- |\n"), ["TABLE [[\"a\", \"b\"]] header=true"]);
    // an escaped bar is a bar
    assert_eq!(shape("| a \\| b |\n| --- |\n"), ["TABLE [[\"a | b\"]] header=true"]);
}

#[test]
fn a_table_over_the_caps_is_cut_and_counted() {
    let mut text = String::from("|");
    for c in 0..(MAX_TABLE_COLUMNS + 10) {
        text.push_str(&format!(" h{c} |"));
    }
    text.push_str("\n|");
    for _ in 0..(MAX_TABLE_COLUMNS + 10) {
        text.push_str(" --- |");
    }
    text.push('\n');
    for r in 0..(MAX_TABLE_ROWS + 20) {
        text.push_str(&format!("| r{r} |\n"));
    }
    let (list, tally) = items(&text);
    let Item::Table { rows, .. } = &list[0] else { panic!("a table") };
    assert_eq!(rows.len(), MAX_TABLE_ROWS);
    assert!(rows.iter().all(|r| r.len() <= MAX_TABLE_COLUMNS));
    assert_eq!(rows[0].len(), MAX_TABLE_COLUMNS);
    assert!(tally.cells_cut >= 10, "{tally:?}");
    assert!(tally.rows_cut >= 20, "{tally:?}");
}

#[test]
fn a_header_row_of_ten_thousand_cells_is_capped_and_never_a_crash() {
    let cells = 10_000;
    let head = format!("|{}\n", " h |".repeat(cells));
    let rule = format!("|{}\n", " --- |".repeat(cells));
    let (list, tally) = items(&format!("{head}{rule}{}\n", format!("|{}", " x |".repeat(cells))));
    let Item::Table { rows, .. } = &list[0] else { panic!("a table") };
    assert!(rows.iter().all(|r| r.len() == MAX_TABLE_COLUMNS));
    assert_eq!(tally.cells_cut, 2 * (cells - MAX_TABLE_COLUMNS));
}

#[test]
fn a_code_block_keeps_its_text_and_its_language() {
    assert_eq!(shape("```chart\nkind: bar\ntitle: Sales\n```\n"), ["CODE chart: kind: bar\ntitle: Sales"]);
    assert_eq!(shape("```\nlet x = 1;\n    indented\n```\n"), ["CODE : let x = 1;\n    indented"]);
    assert_eq!(shape("    four blanks\n"), ["CODE : four blanks"]);
}

#[test]
fn comments_are_items_in_their_place_and_other_html_is_plain_text() {
    let (list, tally) = items("<!-- layout: two-content -->\n\ntext\n\n<!--\nnotes\nmore\n-->\n\n<div>raw</div>\n");
    let shaped: Vec<String> = list
        .iter()
        .map(|i| match i {
            Item::Comment(c) => format!("C{c:?}"),
            Item::Para(p) => format!("P{}", text_of(p)),
            other => format!("{other:?}"),
        })
        .collect();
    assert_eq!(shaped[0], "C\" layout: two-content \"");
    assert_eq!(shaped[1], "Ptext");
    assert_eq!(shaped[2], "C\"\\nnotes\\nmore\\n\"");
    assert_eq!(shaped[3], "P<div>raw</div>");
    assert_eq!(tally.plain, 1);
}

#[test]
fn two_comments_on_neighbouring_lines_are_two_items() {
    let (list, _) = items("<!-- a: 1 -->\n<!-- b: 2 -->\n");
    assert_eq!(list.len(), 2);
}

#[test]
fn a_quote_is_text_and_counted() {
    let (list, tally) = items("> said someone\n");
    assert_eq!(shape("> said someone\n"), ["P said someone"]);
    assert_eq!(list.len(), 1);
    assert_eq!(tally.plain, 1);
}

#[test]
fn code_spans_and_inline_html_are_plain_text() {
    let (list, tally) = items("use `cargo` <span>here</span> now\n");
    let Item::Para(p) = &list[0] else { panic!("a paragraph") };
    assert_eq!(text_of(p), "use cargo here now");
    assert_eq!(tally.plain, 3);
}

#[test]
fn list_items_deeper_than_the_cap_are_read_at_the_deepest_level_and_counted() {
    let mut text = String::new();
    for level in 0..(MAX_LIST_LEVEL as usize + 4) {
        text.push_str(&format!("{}- level {level}\n", "  ".repeat(level)));
    }
    let (list, tally) = items(&text);
    let levels: Vec<u8> = list
        .iter()
        .map(|i| if let Item::Bullet(p) = i { p.level } else { 99 })
        .collect();
    assert_eq!(levels.len(), MAX_LIST_LEVEL as usize + 4);
    assert!(levels.iter().all(|l| *l <= MAX_LIST_LEVEL));
    assert_eq!(levels.last(), Some(&MAX_LIST_LEVEL));
    assert_eq!(tally.level_cut, 3);
}

#[test]
fn a_hundred_levels_of_list_are_not_a_crash() {
    let mut text = String::new();
    for level in 0..100 {
        text.push_str(&format!("{}- x\n", "  ".repeat(level)));
    }
    let (list, tally) = items(&text);
    assert_eq!(list.len(), 100);
    assert!(tally.level_cut > 90);
}

#[test]
fn a_heading_may_end_in_attributes_that_are_read_and_cut() {
    let (list, _) = items("# Title {#intro .big background-image=\"bg.png\"}\n");
    let Item::Heading { paragraphs, attrs, .. } = &list[0] else { panic!("a heading") };
    assert_eq!(text_of(&paragraphs[0]), "Title");
    assert_eq!(attrs.get("background-image"), Some("bg.png"));
    assert!(attrs.has_class("big"));
    // braces that are text stay
    assert_eq!(shape("# The {set} of x\n"), ["H1 The {set} of x"]);
    assert_eq!(shape("# Ends {with braces}\n"), ["H1 Ends {with braces}"]);
}

#[test]
fn nothing_in_the_text_makes_the_reader_fail() {
    for text in [
        "",
        "\n\n\n",
        "<!-- never closed",
        "```\nnever closed",
        "![](",
        "[a](b",
        "| a |\n| --- |\n| b | c | d |\n",
        "- \n- \n-\n",
        "####### seven\n",
        "\u{0}\u{1}\u{2}",
        "<<<<>>>>",
        "*** **** *** ***\n",
        "[]()[]()[]()",
        "&#0; &#xFFFFFFFF; &bogus;",
    ] {
        let _ = items(text);
    }
}

// ==== what the writer writes is read back ====

fn one(runs: &[Run]) -> Vec<Run> {
    // the writer's text for a paragraph, read back
    let line = escape_line_start(&inline_markdown(runs));
    match items(&line).0.first() {
        Some(Item::Para(p)) => p.runs.clone(),
        None => Vec::new(),
        other => panic!("{line:?} was read as {other:?}"),
    }
}

/// Merges neighbours of one format and trims, as the reader's result is.
fn normal(runs: &[Run]) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for r in runs.iter().filter(|r| !r.text.is_empty()) {
        match out.last_mut() {
            Some(l) if (l.bold, l.italic, l.underline, l.strike) == (r.bold, r.italic, r.underline, r.strike) => l.text.push_str(&r.text),
            _ => out.push(r.clone()),
        }
    }
    if let Some(f) = out.first_mut() {
        f.text = f.text.trim_start().to_string();
    }
    if let Some(l) = out.last_mut() {
        l.text = l.text.trim_end().to_string();
    }
    out.retain(|r| !r.text.is_empty());
    out
}

fn r(text: &str, bold: bool, italic: bool, underline: bool, strike: bool) -> Run {
    Run { text: text.to_string(), bold, italic, underline, strike }
}

#[test]
fn text_that_looks_like_markdown_is_written_so_that_it_reads_back_as_the_same_text() {
    for text in [
        "*not italic*",
        "**not bold**",
        "_under_ and __more__",
        "# not a heading",
        "- not a bullet",
        "+ plus",
        "1. not numbered",
        "2) either",
        "> not a quote",
        "`not code`",
        "[not](a link)",
        "![not](a picture)",
        "<u>not underline</u>",
        "<!-- not a comment -->",
        "<div>not html</div>",
        "~~not strike~~",
        "a | b | c",
        "| leading bar",
        "R&D &amp; &copy; &#169;",
        "back\\slash \\* and \\\\",
        "trailing backslash\\",
        "::: not a div",
        "--- not a rule",
        "=== not setext",
        "***",
        "___",
        "Note: not a note",
        "layout: not a directive",
        "line  with   spaces",
        "tabs\there",
        "\u{e4}\u{f6}\u{fc}\u{df} \u{1f600} \u{4e2d}\u{6587}",
        "100% (really) [maybe] {yes}",
        "$math$ and ^sup^ and ~sub~",
        "https://example.com/a_b_c",
        "a--b -- c --- d",
    ] {
        let runs = [r(text, false, false, false, false)];
        assert_eq!(one(&runs), normal(&runs), "{text:?}");
    }
}

#[test]
fn every_combination_of_formats_reads_back() {
    let words = ["alpha", "be ta", " gamma ", "d", "ep silon."];
    for mask in 0u32..(1 << 4) {
        let fmt = |i: usize| ((mask >> (i % 4)) & 1 == 1, (mask >> ((i + 1) % 4)) & 1 == 1);
        let runs: Vec<Run> = words
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let (a, b) = fmt(i);
                r(w, a, b, (mask + i as u32) % 3 == 0, (mask + i as u32) % 5 == 0)
            })
            .collect();
        assert_eq!(one(&runs), normal(&runs), "mask {mask}: {}", inline_markdown(&runs));
    }
}

#[test]
fn bold_text_next_to_punctuation_reads_back() {
    for runs in [
        vec![r("one", false, false, false, false), r(", two", true, false, false, false), r(".", false, false, false, false)],
        vec![r("\u{201c}quoted\u{201d}", true, false, false, false)],
        vec![r("a", true, false, false, false), r("b", false, true, false, false), r("c", true, false, false, false)],
        vec![r("(bold)", true, false, false, false)],
        vec![r("x", false, false, false, false), r("y", true, true, false, false), r("z", false, false, false, false)],
    ] {
        assert_eq!(one(&runs), normal(&runs), "{}", inline_markdown(&runs));
    }
}

#[test]
fn a_heading_with_a_hash_or_a_break_reads_back() {
    for text in ["C#", "Issue #", "Plain", "*star*", "A # B"] {
        let line = format!("# {}", heading_markdown(&[r(text, false, false, false, false)]));
        let (list, _) = items(&line);
        let Item::Heading { paragraphs, .. } = &list[0] else { panic!("{line}") };
        assert_eq!(text_of(&paragraphs[0]), text, "{line}");
    }
}
