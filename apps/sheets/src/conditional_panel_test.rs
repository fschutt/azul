//! The drawer of a rule: the function of the simple form is the comparison rule it says, any other text is not one, the name it returns is
//! the style, an edit of the code field changes the text, the texts are kept per range and the list says what each rule is.

use std::path::PathBuf;

use azul::callbacks::RefAny;

use super::*;
use crate::engine::{CellArea, CondRule};

fn area(row: i32, column: i32, last_row: i32, last_column: i32) -> CellArea {
    CellArea::spanning(0, row, column, last_row, last_column)
}

#[test]
fn the_starting_text_is_the_rule_greater_than_250_named_warning() {
    assert_eq!(rule_of(TEMPLATE), Some((CondRule::GreaterThan(String::from("250")), String::from("Warning"))));
    assert_eq!(style_name(TEMPLATE).as_deref(), Some("Warning"));
}

#[test]
fn every_comparison_of_the_simple_form_is_a_rule() {
    let one_line = |op: &str| format!("def style(value):\n    if value {op} 3.5: return \"Low\"\n    return None");
    assert_eq!(rule_of(&one_line("<")).map(|r| r.0), Some(CondRule::LessThan(String::from("3.5"))));
    assert_eq!(rule_of(&one_line("<=")).map(|r| r.0), Some(CondRule::LessOrEqual(String::from("3.5"))));
    assert_eq!(rule_of(&one_line(">=")).map(|r| r.0), Some(CondRule::GreaterOrEqual(String::from("3.5"))));
    assert_eq!(rule_of(&one_line("==")).map(|r| r.0), Some(CondRule::EqualTo(String::from("3.5"))));
    assert_eq!(rule_of(&one_line(">")).map(|r| r.0), Some(CondRule::GreaterThan(String::from("3.5"))));
    assert_eq!(rule_of("def style(value):\n  if value > -2:\n    return 'Low'").map(|r| r.1), Some(String::from("Low")));
}

#[test]
fn a_text_that_is_not_the_simple_form_is_no_rule() {
    for text in [
        "",
        "if value > 5: return \"A\"",
        "def style(value):\n    if value > five:\n        return \"A\"",
        "def style(value):\n    if value > 5 and value < 9:\n        return \"A\"",
        "def style(value):\n    if value > 5:\n        return \"A\"\n    return \"B\"",
        "def style(value):\n    if value > 5:\n        return A",
        "def style(value):\n    if value != 5:\n        return \"A\"",
        "def style(value):\n    return \"A\"",
        "def style(value):\n    if value > 5:\n        return \"A\"\n    return None\nprint(1)",
    ] {
        assert_eq!(rule_of(text), None, "{text}");
    }
}

#[test]
fn the_heading_names_the_style_the_function_returns() {
    assert_eq!(style_name("def f(value):\n    return None\n    return \"Late\"").as_deref(), Some("Late"));
    assert_eq!(style_name("def f(value):\n    return None"), None);
}

#[test]
fn the_list_shows_the_line_that_says_what_the_function_tests() {
    assert_eq!(first_line(TEMPLATE), "if value > 250:");
    assert_eq!(first_line("x = 1"), "x = 1");
    assert_eq!(first_line("def f(value):"), "def f(value):");
    assert_eq!(first_line(""), "");
}

#[test]
fn an_edit_of_the_code_field_replaces_the_text_between_its_places() {
    let mut text = String::from("abc\ndef\nghi");
    replace(&mut text, (1, 1), (1, 2), "XY");
    assert_eq!(text, "abc\ndXYf\nghi");
    replace(&mut text, (0, 3), (1, 0), "");
    assert_eq!(text, "abcdXYf\nghi", "the line break between two lines is deleted");
    replace(&mut text, (1, 3), (1, 3), "\nj");
    assert_eq!(text, "abcdXYf\nghi\nj", "a new line at the end of a line");
    replace(&mut text, (9, 9), (9, 9), "!");
    assert_eq!(text, "abcdXYf\nghi\nj!", "a place past the end is the end");
    let mut accent = String::from("é");
    replace(&mut accent, (0, 1), (0, 1), "x");
    assert_eq!(accent, "xé", "a place inside a letter is the place before it");
}

#[test]
fn the_text_never_grows_past_its_limit() {
    let mut text = String::new();
    replace(&mut text, (0, 0), (0, 0), &"é".repeat(CODE_MAX));
    assert!(text.len() <= CODE_MAX);
    assert!(text.is_char_boundary(text.len()));
}

#[test]
fn a_text_is_kept_per_range_and_forgotten_with_its_rule() {
    let mut texts = Vec::new();
    keep(&mut texts, RuleText::of(area(3, 2, 12, 2), "one", true));
    keep(&mut texts, RuleText::of(area(3, 2, 12, 2), "two", true));
    keep(&mut texts, RuleText::of(area(1, 1, 1, 1), "three", false));
    assert_eq!(texts.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(), ["two", "three"], "the same range keeps the newer text");
    forget(&mut texts, area(5, 2, 6, 3));
    assert_eq!(texts.len(), 1, "the rule over B3:B12 overlaps B5:C6");
    for n in 0..TEXTS_MAX + 5 {
        keep(&mut texts, RuleText::of(area(1, 1 + i32::try_from(n).unwrap(), 1, 1 + i32::try_from(n).unwrap()), "x", false));
    }
    assert_eq!(texts.len(), TEXTS_MAX);
}

#[test]
fn the_list_has_the_engines_rules_with_their_functions_and_then_the_functions_that_are_not_evaluated() {
    let _words = crate::l10n::in_english();
    let rule = |index: usize, a: CellArea, rule: &CondRule| ConditionalFormat { index, area: a, description: rule.describe() };
    let conditional = [rule(0, area(3, 2, 12, 2), &CondRule::GreaterThan(String::from("250"))), rule(1, area(1, 4, 5, 4), &CondRule::Duplicates)];
    let texts = [RuleText::of(area(3, 2, 12, 2), TEMPLATE, true), RuleText::of(area(7, 1, 7, 1), "x = 1", false)];
    let list = listed(&conditional, &texts, 0);
    assert_eq!(list.len(), 3);
    assert_eq!((list[0].area, list[0].detail.as_str()), (area(3, 2, 12, 2), "if value > 250:"));
    assert_eq!(list[1].detail, "Duplicate values", "a rule the file has: what the engine says");
    assert_eq!(list[1].text, None);
    assert_eq!((list[2].area, list[2].detail.as_str()), (area(7, 1, 7, 1), "x = 1"));
}

#[test]
fn the_swatches_make_the_look_and_the_drawer_is_built() {
    let _words = crate::l10n::in_english();
    let mut s = AppState::new(PathBuf::from("data"));
    assert_eq!(s.cond.look(), CondLook::of(0, 0));
    s.cond.fill = 2;
    s.cond.ink = 9;
    assert_eq!(s.cond.look().colors(), ("#C6EFCE", "#404040"), "a place past the end is the last one");
    let app = RefAny::new(());
    let dom = panel(&s, &app);
    assert_eq!(dom.children.as_ref().len(), 2, "the body and the foot");
}
