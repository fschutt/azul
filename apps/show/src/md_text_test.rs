//! How the text of a slide is written as Markdown: what is escaped, how runs get their markers,
//! how a value of a front matter and a note travel through a comment.

use super::*;

fn run(text: &str, bold: bool, italic: bool, underline: bool, strike: bool) -> Run {
    Run { text: text.to_string(), bold, italic, underline, strike }
}

#[test]
fn the_characters_markdown_reads_as_syntax_are_escaped() {
    assert_eq!(escape_inline("a*b*c_d_ `x` [y] ~z~ <u>"), "a\\*b\\*c\\_d\\_ \\`x\\` \\[y\\] \\~z\\~ \\<u>");
    assert_eq!(escape_inline("back\\slash"), "back\\\\slash");
    assert_eq!(escape_inline("R&D and &amp; and &#35; and a & b"), "R\\&D and \\&amp; and \\&#35; and a & b");
    assert_eq!(escape_inline("two\nlines"), "two lines", "a paragraph of a slide is one line");
    assert_eq!(escape_inline("plain text, 100%: fine!"), "plain text, 100%: fine!");
}

#[test]
fn what_would_start_a_block_at_the_start_of_a_line_is_escaped() {
    for (from, to) in [
        ("# not a heading", "\\# not a heading"),
        ("- not a bullet", "\\- not a bullet"),
        ("+ plus", "\\+ plus"),
        ("> quote", "\\> quote"),
        ("=== underline", "\\=== underline"),
        ("| bar", "\\| bar"),
        ("1. first", "1\\. first"),
        ("12) second", "12\\) second"),
        ("::: div", "\\::: div"),
        ("---", "\\---"),
        ("  indented", "indented"),
        ("2026 was good", "2026 was good"),
        ("3.5 million", "3.5 million"),
        ("plain", "plain"),
    ] {
        assert_eq!(escape_line_start(from), to, "{from}");
    }
}

#[test]
fn runs_get_their_markers_and_the_blanks_stay_outside() {
    let runs = [
        run("plain ", false, false, false, false),
        run("bold", true, false, false, false),
        run(" and ", false, false, false, false),
        run("both", true, true, false, false),
        run(" ", false, false, false, false),
        run("under", false, false, true, false),
        run(" gone ", false, false, false, true),
    ];
    assert_eq!(runs_markdown(&runs), "plain **bold** and ***both*** <u>under</u> ~~gone~~ ");
    // blanks inside a marked run move outside, so the delimiters flank
    assert_eq!(runs_markdown(&[run(" pad ", true, false, false, false)]), " **pad** ");
    // adjacent runs of one format share the marker
    assert_eq!(
        runs_markdown(&[run("a ", true, false, false, false), run("b", true, false, false, false)]),
        "**a b**"
    );
    assert_eq!(runs_markdown(&[]), "");
    assert_eq!(runs_markdown(&[run("   ", true, false, false, false)]), "   ");
}

#[test]
fn a_heading_that_ends_in_a_hash_keeps_it() {
    assert_eq!(heading_markdown(&[run("C#", false, false, false, false)]), "C\\#");
    assert_eq!(heading_markdown(&[run("Issue #", false, false, false, false)]), "Issue \\#");
    assert_eq!(heading_markdown(&[run("A", false, false, false, false)]), "A");
}

#[test]
fn a_table_cell_is_one_line_and_its_bars_are_escaped() {
    assert_eq!(cell_markdown("a | b\nc"), "a \\| b c");
}

#[test]
fn a_destination_with_blanks_or_brackets_is_in_angle_brackets() {
    assert_eq!(destination("media/a.png"), "media/a.png");
    assert_eq!(destination("media/a b.png"), "<media/a b.png>");
    assert_eq!(destination("a(1).png"), "<a(1).png>");
    assert_eq!(destination(""), "<>");
}

#[test]
fn a_front_matter_value_is_plain_when_safe_and_quoted_when_not() {
    assert_eq!(yaml_value("Quarterly review"), "Quarterly review");
    assert_eq!(yaml_value("16:9"), "16:9");
    assert_eq!(yaml_value("Q3: the plan"), "\"Q3: the plan\"");
    assert_eq!(yaml_value("a #tag"), "\"a #tag\"");
    assert_eq!(yaml_value(" padded "), "\" padded \"");
    assert_eq!(yaml_value("- dash"), "\"- dash\"");
    assert_eq!(yaml_value(""), "\"\"");
    assert_eq!(yaml_value("say \"hi\""), "say \"hi\"", "a quote inside is no problem");
    assert_eq!(yaml_value("\"hi\" said"), "\"\\\"hi\\\" said\"");
    assert_eq!(yaml_value("two\nlines"), "two lines");
}

#[test]
fn a_value_that_is_written_is_read_back() {
    for text in [
        "Quarterly review",
        "Q3: the plan",
        "a #tag",
        " padded ",
        "- dash",
        "",
        "say \"hi\"",
        "back\\slash",
        "it's",
        "'quoted'",
        "{braces}",
        "[list]",
        "100%",
        "\u{e4}\u{f6}\u{fc} \u{1f600}",
        "key: value: more",
        "ends with colon:",
        "*star",
        "!bang",
        "@at",
        "trailing #",
        "#hash",
    ] {
        assert_eq!(read_yaml_value(&yaml_value(text)), text, "{text:?}");
    }
}

#[test]
fn another_tools_values_are_read_as_they_mean_them() {
    assert_eq!(read_yaml_value("'it''s'"), "it's");
    assert_eq!(read_yaml_value("\"tab\\there\""), "tab\there");
    assert_eq!(read_yaml_value("plain   # a comment"), "plain");
    assert_eq!(read_yaml_value("  spaced  "), "spaced");
    assert_eq!(read_yaml_value("\"unterminated"), "unterminated");
    assert_eq!(read_yaml_value("#112233"), "#112233", "a colour is no comment");
}

#[test]
fn a_directive_value_keeps_its_hashes() {
    assert_eq!(read_directive_value(" #112233 #445566 "), "#112233 #445566");
    assert_eq!(read_directive_value("\"two words\""), "two words");
}

#[test]
fn a_key_value_line_is_a_key_a_colon_and_a_blank_or_the_end() {
    for line in ["layout: cover", "a-b_c.d: 1", "key:", "  key: x  ", "Title: A: B"] {
        assert!(looks_like_key_value(line), "{line}");
    }
    for line in ["plain text", "http://x.y", "a b: c", ": x", "", "# Title: x", "- item: x", "10:30 meeting"] {
        assert!(!looks_like_key_value(line), "{line}");
    }
}

#[test]
fn notes_travel_through_a_comment_and_back() {
    for text in ["", "a --> b", "&gt;", "&amp;", "&amp;gt;", "--&gt;", "-->>", "--->", "a&b", "--", "->", "\u{e4}-->\u{f6}", "<!-- x -->"] {
        let escaped = notes_escape(text);
        assert!(!escaped.contains("-->"), "{text:?} -> {escaped:?}");
        assert_eq!(notes_unescape(&escaped), text, "{text:?}");
    }
}

#[test]
fn every_short_note_over_the_awkward_characters_travels_through_a_comment_and_back() {
    let alphabet = ['-', '>', '&', 'a', 'm', 'p', ';', 'g', 't'];
    let mut stack: Vec<Vec<char>> = vec![Vec::new()];
    let mut seen = 0usize;
    while let Some(word) = stack.pop() {
        let text: String = word.iter().collect();
        let escaped = notes_escape(&text);
        assert!(!escaped.contains("-->"), "{text:?} -> {escaped:?}");
        assert_eq!(notes_unescape(&escaped), text, "{text:?}");
        seen += 1;
        if word.len() < 6 {
            for c in alphabet {
                let mut next = word.clone();
                next.push(c);
                stack.push(next);
            }
        }
    }
    assert!(seen > 500_000);
}

#[test]
fn a_number_is_whole_without_a_fraction_and_short_with_one() {
    assert_eq!(number(120.0), "120");
    assert_eq!(number(-5.0), "-5");
    assert_eq!(number(12.5), "12.5");
    assert_eq!(number(0.1), "0.1");
    assert_eq!(number(1.0 / 3.0), "0.333");
    assert_eq!(number(f32::NAN), "0");
    assert_eq!(number(f32::INFINITY), "0");
}
