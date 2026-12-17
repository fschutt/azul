//! A file as lines: the front matter, the blocks between the separators, the fenced divs, the
//! comments. What a code fence or a comment holds is never split.

use super::*;

fn lines(block: &Block) -> Vec<&str> {
    block.lines.iter().map(String::as_str).collect()
}

#[test]
fn the_front_matter_is_the_yaml_between_the_first_two_rules() {
    let scanned = scan("---\ntitle: Quarterly review\nsize: 16:9\n---\n\n# One\n\n---\n\n# Two\n");
    let front = scanned.front.expect("a front matter");
    assert_eq!(front, vec![("title".to_string(), "Quarterly review".to_string()), ("size".to_string(), "16:9".to_string())]);
    assert_eq!(scanned.blocks.len(), 2);
    assert_eq!(lines(&scanned.blocks[0]), ["", "# One", ""]);
    assert!(scanned.has_separators);
}

#[test]
fn a_file_that_starts_with_a_slide_between_rules_has_no_front_matter() {
    let scanned = scan("---\n# One\n\ntext\n---\n# Two\n");
    assert!(scanned.front.is_none());
    assert_eq!(scanned.blocks.len(), 2, "{:?}", scanned.blocks);
    assert_eq!(lines(&scanned.blocks[0]), ["# One", "", "text"]);
    assert_eq!(lines(&scanned.blocks[1]), ["# Two"]);
}

#[test]
fn a_file_without_a_closing_rule_has_no_front_matter() {
    let scanned = scan("---\ntitle: x\n\n# One\n");
    assert!(scanned.front.is_none());
}

#[test]
fn a_front_matter_with_a_list_or_nested_keys_is_read_by_its_top_level() {
    let scanned = scan("---\ntitle: T\nauthors:\n  - A\n  - B\nmarp: true\n---\ntext\n");
    let keys: Vec<String> = scanned.front.expect("front").into_iter().map(|(k, _)| k).collect();
    assert_eq!(keys, ["title", "authors", "marp"]);
}

#[test]
fn an_empty_front_matter_is_one() {
    let scanned = scan("---\n---\n# One\n");
    assert_eq!(scanned.front, Some(Vec::new()));
    assert_eq!(scanned.blocks.len(), 1);
}

#[test]
fn a_front_matter_longer_than_the_cap_is_cut_and_says_so() {
    let mut text = String::from("---\n");
    for n in 0..(MAX_FRONT_MATTER_LINES + 50) {
        text.push_str(&format!("key{n}: v\n"));
    }
    text.push_str("---\n# One\n");
    let scanned = scan(&text);
    assert!(scanned.front_cut);
    assert_eq!(scanned.front.expect("front").len(), MAX_FRONT_MATTER_LINES);
    assert_eq!(scanned.blocks.len(), 1);
}

#[test]
fn every_kind_of_rule_separates_slides() {
    for rule in ["---", "***", "___", "- - -", "-- -", "-----", "  ---", "* * *"] {
        let scanned = scan(&format!("# One\n\n{rule}\n\n# Two\n"));
        assert_eq!(scanned.blocks.len(), 2, "{rule:?}");
    }
    for not_a_rule in ["--", "    ---", "---x", "|---|---|", "=== ", "--- text"] {
        let scanned = scan(&format!("# One\n\n{not_a_rule}\n\n# Two\n"));
        assert_eq!(scanned.blocks.len(), 1, "{not_a_rule:?}");
    }
}

#[test]
fn a_rule_inside_a_code_fence_or_a_comment_does_not_split() {
    let scanned = scan("# One\n\n```\n---\ncode\n```\n\n<!--\nnote\n---\nmore\n-->\n\n~~~\n***\n~~~\n\n---\n\n# Two\n");
    assert_eq!(scanned.blocks.len(), 2);
    assert!(scanned.blocks[0].lines.iter().any(|l| l == "code"));
    assert!(scanned.blocks[0].lines.iter().any(|l| l == "more"));
    assert_eq!(lines(&scanned.blocks[1]), ["", "# Two"]);
}

#[test]
fn a_comment_that_opens_and_closes_on_one_line_does_not_hide_the_rule_after_it() {
    let scanned = scan("<!-- one -->\n---\n<!-- two -->\n");
    assert_eq!(scanned.blocks.len(), 2);
}

#[test]
fn a_fence_that_is_never_closed_runs_to_the_end_of_the_file() {
    let scanned = scan("# One\n```\n---\nstill code\n");
    assert_eq!(scanned.blocks.len(), 1);
}

#[test]
fn a_longer_fence_is_closed_only_by_a_fence_as_long() {
    let scanned = scan("````\n```\n---\n```\n````\n---\nnext\n");
    assert_eq!(scanned.blocks.len(), 2);
}

#[test]
fn blank_blocks_at_the_edges_are_no_slides_and_blank_blocks_between_are() {
    let scanned = scan("\n---\n\n# One\n\n---\n\n---\n\n# Three\n\n---\n\n");
    assert_eq!(scanned.blocks.len(), 3, "{:?}", scanned.blocks);
    assert!(scanned.blocks[1].lines.iter().all(|l| l.trim().is_empty()));
}

#[test]
fn a_file_with_no_text_has_no_block() {
    assert!(scan("").blocks.is_empty());
    assert!(scan("\n\n  \n").blocks.is_empty());
    assert!(scan("---\n").blocks.is_empty());
}

#[test]
fn a_byte_order_mark_and_windows_line_ends_are_no_part_of_the_text() {
    let scanned = scan("\u{feff}---\r\ntitle: T\r\n---\r\n# One\r\n\r\n---\r\n# Two\r\n");
    assert_eq!(scanned.front.expect("front")[0].1, "T");
    assert_eq!(scanned.blocks.len(), 2);
    assert_eq!(lines(&scanned.blocks[0]), ["# One", ""]);
}

#[test]
fn a_block_of_slidevs_own_yaml_belongs_to_the_slide_after_it() {
    let scanned = scan("---\ntheme: seriph\n---\n\n# Cover\n\n---\nlayout: two-cols\nclass: wide\n---\n\n# Two\n\ntext\n");
    assert_eq!(scanned.blocks.len(), 2, "{:?}", scanned.blocks);
    assert_eq!(scanned.blocks[1].yaml, vec![("layout".to_string(), "two-cols".to_string()), ("class".to_string(), "wide".to_string())]);
    assert_eq!(lines(&scanned.blocks[1]), ["", "# Two", "", "text"]);
    assert!(scanned.blocks[0].yaml.is_empty());
}

#[test]
fn a_block_of_lines_with_a_colon_is_text_unless_it_has_a_slide_key() {
    let scanned = scan("# One\n\n---\n\nNote: remember\nTitle: A\n\n---\n\n# Three\n");
    assert_eq!(scanned.blocks.len(), 3);
    let scanned = scan("# One\n\n---\nlayout: cover\n");
    assert_eq!(scanned.blocks.len(), 2, "a last block of YAML is a slide: nothing follows it");
}

#[test]
fn a_rule_is_a_separator_but_a_line_of_a_table_is_not() {
    assert!(is_separator("---"));
    assert!(is_separator("   * * *"));
    assert!(is_separator("______"));
    assert!(!is_separator("| --- | --- |"));
    assert!(!is_separator(""));
    assert!(!is_separator("-"));
    assert!(!is_separator("--"));
    assert!(!is_separator("- a"));
}

#[test]
fn attributes_read_classes_ids_pairs_and_quoted_values() {
    let a = parse_attrs(".pinned #logo x=120 y=300 name=\"two words\" columns");
    assert_eq!(a.classes, ["pinned", "columns"]);
    assert_eq!(a.id.as_deref(), Some("logo"));
    assert_eq!(a.get("x"), Some("120"));
    assert_eq!(a.get("X"), Some("120"), "keys are read without case");
    assert_eq!(a.get("name"), Some("two words"));
    assert_eq!(a.get("missing"), None);
    assert!(a.has_class("PINNED"));
    assert_eq!(parse_attrs(""), Attrs::default());
    assert_eq!(parse_attrs("=x . # ").pairs.len(), 0);
}

fn as_lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_string).collect()
}

#[test]
fn divs_nest_and_the_text_around_them_stays_text() {
    let (segs, cuts) = split_divs(&as_lines("before\n::: columns\n::: column\nleft\n:::\n::: column\nright\n:::\n:::\nafter"));
    assert_eq!(cuts, DivCuts(0));
    assert_eq!(segs.len(), 3);
    assert_eq!(segs[0], Seg::Lines(vec!["before".to_string()]));
    let Seg::Div(columns) = &segs[1] else { panic!("a div") };
    assert!(columns.attrs.has_class("columns"));
    assert_eq!(columns.children.len(), 2);
    let Seg::Div(first) = &columns.children[0] else { panic!("a column") };
    assert_eq!(first.children, vec![Seg::Lines(vec!["left".to_string()])]);
    assert_eq!(segs[2], Seg::Lines(vec!["after".to_string()]));
}

#[test]
fn a_div_with_braces_has_its_attributes() {
    let (segs, _) = split_divs(&as_lines("::: {.pinned x=120 w=640}\n![](a.png)\n:::"));
    let Seg::Div(div) = &segs[0] else { panic!("a div") };
    assert!(div.attrs.has_class("pinned"));
    assert_eq!(div.attrs.get("w"), Some("640"));
}

#[test]
fn a_fence_with_four_colons_and_a_closing_run_after_the_attributes_is_read() {
    let (segs, _) = split_divs(&as_lines(":::: {.shape} ::::\ntext\n::::"));
    let Seg::Div(div) = &segs[0] else { panic!("a div") };
    assert!(div.attrs.has_class("shape"));
}

#[test]
fn a_div_that_is_never_closed_ends_with_the_block_and_a_stray_closing_line_is_text() {
    let (segs, _) = split_divs(&as_lines("::: notes\nsaid aloud"));
    assert!(matches!(&segs[0], Seg::Div(d) if d.attrs.has_class("notes")));
    let (segs, _) = split_divs(&as_lines("text\n:::\nmore"));
    assert_eq!(segs, vec![Seg::Lines(as_lines("text\n:::\nmore"))]);
}

#[test]
fn a_fence_with_a_sentence_after_the_colons_is_text() {
    let (segs, _) = split_divs(&as_lines("::: this is a sentence\ntext"));
    assert_eq!(segs, vec![Seg::Lines(as_lines("::: this is a sentence\ntext"))]);
}

#[test]
fn divs_inside_a_code_fence_or_a_comment_are_text() {
    let (segs, _) = split_divs(&as_lines("```\n::: x\n```\n<!--\n::: y\n-->"));
    assert_eq!(segs.len(), 1);
    assert!(matches!(&segs[0], Seg::Lines(l) if l.len() == 6));
}

#[test]
fn divs_nested_deeper_than_the_cap_are_read_as_part_of_the_div_around_them_and_stay_balanced() {
    let depth = MAX_DIV_DEPTH + 5;
    let mut text = String::new();
    for _ in 0..depth {
        text.push_str("::: {.group}\n");
    }
    text.push_str("deep\n");
    for _ in 0..depth {
        text.push_str(":::\n");
    }
    text.push_str("after\n");
    let (segs, cuts) = split_divs(&as_lines(&text));
    assert_eq!(cuts, DivCuts(5));
    // the text after the last closing line is outside every div
    assert_eq!(segs.last(), Some(&Seg::Lines(vec!["after".to_string()])));
    fn depth_of(segs: &[Seg]) -> usize {
        segs.iter().map(|s| if let Seg::Div(d) = s { 1 + depth_of(&d.children) } else { 0 }).max().unwrap_or(0)
    }
    assert!(depth_of(&segs) <= MAX_DIV_DEPTH + 1);
    // the deep text is still there
    fn find(segs: &[Seg], what: &str) -> bool {
        segs.iter().any(|s| match s {
            Seg::Lines(l) => l.iter().any(|x| x == what),
            Seg::Div(d) => find(&d.children, what),
        })
    }
    assert!(find(&segs, "deep"));
}

#[test]
fn ten_thousand_divs_in_a_row_are_a_list_not_a_stack_overflow() {
    let mut text = String::new();
    for _ in 0..10_000 {
        text.push_str("::: x\ny\n:::\n");
    }
    let (segs, cuts) = split_divs(&as_lines(&text));
    assert_eq!(segs.len(), 10_000);
    assert_eq!(cuts, DivCuts(0));
}

#[test]
fn html_is_split_into_its_comments_and_the_rest() {
    assert_eq!(
        split_html("<!-- one -->\n<div>x</div>\n<!--\ntwo\n-->"),
        vec![Html::Comment(" one ".to_string()), Html::Other("<div>x</div>".to_string()), Html::Comment("\ntwo\n".to_string())]
    );
    assert_eq!(split_html("<!-- never closed"), vec![Html::Comment(" never closed".to_string())]);
    assert_eq!(split_html("<b>x</b>"), vec![Html::Other("<b>x</b>".to_string())]);
    assert_eq!(split_html("   "), Vec::<Html>::new());
    assert_eq!(split_html("<!---->"), vec![Html::Comment(String::new())]);
}

#[test]
fn the_keys_of_a_slides_own_yaml_are_read_without_case_dashes_and_underscores() {
    for key in ["layout", "Layout", "background-color", "background_color", "_class", "backgroundColor", "hide"] {
        assert!(is_slide_key(key), "{key}");
    }
    assert!(!is_slide_key("title"));
    assert!(!is_slide_key("note"));
}

#[test]
fn a_file_of_a_hundred_thousand_blocks_is_split_in_a_blink() {
    let text = "# s\n\n---\n".repeat(100_000);
    let scanned = scan(&text);
    assert_eq!(scanned.blocks.len(), 100_000);
}
