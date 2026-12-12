use super::*;

/// Two places for one list, the first one nested deeper, as the dark colours of flora.css are.
const TWO_PLACES: &str = "\
@media (prefers-color-scheme: dark) {
    :root:not([data-theme=\"light\"]) {
        /* palette dark: use */
    --fl-last: 1;
    }
}

:root[data-theme=\"dark\"] {
    /* palette dark: begin */
    color-scheme: dark;

    --fl-a: #111;  --fl-b: #222;
    --fl-grain:
        repeating-linear-gradient(0deg, red 0 1px);
    /* palette dark: end */
    --fl-last: 1;
}
";

#[test]
fn a_stylesheet_without_markers_is_returned_as_it_is() {
    let css = ".a { color: red; }\n/* the palette is a word in this comment */\n";
    assert_eq!(expand(css), Ok(None));
    assert_eq!(expanded(css), css);
}

#[test]
fn a_list_is_written_where_it_is_used_with_the_indent_of_the_marker() {
    let want = "\
@media (prefers-color-scheme: dark) {
    :root:not([data-theme=\"light\"]) {
        color-scheme: dark;

        --fl-a: #111;  --fl-b: #222;
        --fl-grain:
            repeating-linear-gradient(0deg, red 0 1px);
    --fl-last: 1;
    }
}

:root[data-theme=\"dark\"] {
    color-scheme: dark;

    --fl-a: #111;  --fl-b: #222;
    --fl-grain:
        repeating-linear-gradient(0deg, red 0 1px);
    --fl-last: 1;
}
";
    assert_eq!(expanded(TWO_PLACES), want);
}

#[test]
fn no_marker_line_is_left_and_the_lines_around_the_list_stay_as_they_are() {
    let text = expanded(TWO_PLACES);
    assert!(!text.contains("palette"), "{text}");
    assert!(text.contains("\n    --fl-last: 1;\n    }\n}"));
    assert!(text.ends_with("    --fl-last: 1;\n}\n"));
}

#[test]
fn the_empty_lines_of_a_list_stay_empty_where_it_is_used_again() {
    let text = expanded(TWO_PLACES);
    assert!(text.contains("color-scheme: dark;\n\n        --fl-a"), "no blanks are added to an empty line: {text:?}");
}

#[test]
fn a_list_may_be_used_above_and_below_the_place_where_it_is_written() {
    let css = "a {\n  /* palette p: use */\n}\nb {\n  /* palette p: begin */\n  x: 1;\n  /* palette p: end */\n}\nc {\n  /* palette p: use */\n}\n";
    assert_eq!(expanded(css), "a {\n  x: 1;\n}\nb {\n  x: 1;\n}\nc {\n  x: 1;\n}\n");
}

#[test]
fn two_lists_do_not_mix() {
    let css = "/* palette a: begin */\nx: 1;\n/* palette a: end */\n/* palette b: begin */\ny: 2;\n/* palette b: end */\n\
               u {\n  /* palette b: use */\n  /* palette a: use */\n}\n";
    assert_eq!(expanded(css), "x: 1;\ny: 2;\nu {\n  y: 2;\n  x: 1;\n}\n");
}

#[test]
fn a_note_after_the_request_is_for_the_reader_of_the_source() {
    let css = "/* palette p: begin - the colours */\n  x: 1;\n/* palette p: end */\n/* palette p: use - and again */\n";
    assert_eq!(expanded(css), "  x: 1;\n  x: 1;\n");
}

#[test]
fn a_note_is_a_line_that_does_not_ship_and_may_stand_inside_a_list() {
    let css = "/* palette p: note why */\n/* palette p: begin */\n/* palette p: note inside */\nx: 1;\n/* palette p: end */\n/* palette p: use */\n";
    assert_eq!(expanded(css), "x: 1;\nx: 1;\n");
}

#[test]
fn a_last_line_without_a_newline_is_kept_so() {
    let css = "/* palette p: begin */\nx: 1;\n/* palette p: end */\n/* palette p: use */";
    assert_eq!(expanded(css), "x: 1;\nx: 1;\n");
    let css = "/* palette p: begin */\nx: 1;\n/* palette p: end */\nb { color: red }";
    assert_eq!(expanded(css), "x: 1;\nb { color: red }");
}

fn why(css: &str) -> String {
    expand(css).expect_err("the markers are wrong")
}

#[test]
fn a_list_that_is_used_and_never_written_is_named() {
    let e = why("a {\n  /* palette gone: use */\n}\n/* palette other: begin */\n/* palette other: end */\n");
    assert!(e.contains("line 2") && e.contains("`gone`") && e.contains("never written"), "{e}");
}

#[test]
fn a_list_that_is_never_ended_is_named_at_its_beginning() {
    let e = why("a {}\n/* palette p: begin */\nx: 1;\n");
    assert!(e.contains("line 2") && e.contains("`p`") && e.contains("never ended"), "{e}");
}

#[test]
fn an_end_without_a_beginning_is_an_error() {
    let e = why("/* palette p: end */\n");
    assert!(e.contains("line 1") && e.contains("never began"), "{e}");
}

#[test]
fn a_list_in_a_list_is_an_error() {
    let e = why("/* palette p: begin */\n/* palette q: begin */\n/* palette q: end */\n/* palette p: end */\n");
    assert!(e.contains("line 2") && e.contains("`q`") && e.contains("inside the list `p`"), "{e}");
}

#[test]
fn an_end_with_another_name_is_an_error() {
    let e = why("/* palette p: begin */\n/* palette q: end */\n");
    assert!(e.contains("`q` ends the list `p`"), "{e}");
}

#[test]
fn a_use_inside_a_list_is_an_error() {
    let e = why("/* palette p: begin */\n/* palette p: use */\n/* palette p: end */\n");
    assert!(e.contains("line 2") && e.contains("used inside the list `p`"), "{e}");
}

#[test]
fn a_list_written_twice_is_an_error() {
    let e = why("/* palette p: begin */\n/* palette p: end */\n/* palette p: begin */\n/* palette p: end */\n");
    assert!(e.contains("line 3") && e.contains("written twice"), "{e}");
}

#[test]
fn a_line_of_a_list_that_is_indented_less_than_its_marker_is_an_error() {
    let e = why("  /* palette p: begin */\n  x: 1;\ny: 2;\n  /* palette p: end */\n");
    assert!(e.contains("line 3") && e.contains("indented less"), "{e}");
}

#[test]
fn a_marker_that_is_not_closed_or_asks_for_nothing_known_is_an_error() {
    assert!(why("/* palette p: begin\n").contains("does not end"));
    assert!(why("/* palette p begin */\n").contains("no `name: request`"));
    assert!(why("/* palette p: copy */\n").contains("none of begin, end, use and note"));
}

#[test]
fn the_stylesheets_of_the_site_have_no_marker_left_once_they_are_expanded() {
    for (name, css) in [
        ("flora.css", include_str!("../templates/flora.css")),
        ("azul-search.css", include_str!("../templates/azul-search.css")),
    ] {
        let text = expand(css).unwrap_or_else(|e| panic!("{name}: {e}")).unwrap_or_else(|| panic!("{name} has no palette"));
        assert!(!text.contains(MARKER), "{name} still has a marker");
        assert_eq!(css.matches("/* palette dark: begin").count(), 1, "{name}: the list is written once");
        assert_eq!(css.matches("/* palette dark: use").count(), 1, "{name}: and used once");
    }
}
