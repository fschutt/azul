use super::*;

fn lines(text: &str) -> Vec<String> {
    text.split('\n').map(String::from).collect()
}

#[test]
fn the_word_before_the_caret_is_found_in_any_text() {
    assert_eq!(word_before("let value_one = fo", 18), (16, "fo"));
    assert_eq!(word_before("let value_one = fo", 13), (4, "value_one"));
    assert_eq!(word_before("a.b", 3), (2, "b"));
    assert_eq!(word_before("a.", 2), (2, ""));
    assert_eq!(word_before("", 0), (0, ""));
    assert_eq!(word_before("ünï", 3), (0, "ün"));
    assert_eq!(word_before("ünï", 1), (0, ""), "a column inside a character is moved back");
    assert_eq!(word_before("foo", 99), (0, "foo"), "a column past the end is the end");
}

#[test]
fn words_nearest_to_the_caret_come_first() {
    let text = lines("fn far_one() {}\nfn fmid_two() {}\nlet x = f\nfn fnear_three() {}\nfn ffar_four() {}");
    let source = Source { line: &|i| text[i].clone(), count: text.len(), focus: 2 };
    let found = candidates("f", &[], &[source]);
    assert_eq!(found, vec!["fn", "fmid_two", "fnear_three", "far_one", "ffar_four"], "the line above, the line below, then further out");
}

#[test]
fn a_prefix_in_lower_case_matches_any_case_and_keeps_what_was_typed() {
    let text = lines("let FooBar = 1;\nlet foobaz = 2;\nfoo");
    let source = Source { line: &|i| text[i].clone(), count: text.len(), focus: 2 };
    let found = candidates("foo", &[], &[source]);
    assert_eq!(found, vec!["foobaz".to_string(), "fooBar".to_string()], "the nearer line first");
}

#[test]
fn a_capital_in_the_prefix_makes_the_match_exact() {
    let text = lines("let FooBar = 1;\nlet foobaz = 2;\nFoo");
    let source = Source { line: &|i| text[i].clone(), count: text.len(), focus: 2 };
    assert_eq!(candidates("Foo", &[], &[source]), vec!["FooBar".to_string()]);
}

#[test]
fn the_word_typed_is_not_its_own_completion_and_each_word_is_once() {
    let text = lines("pri pri\nprint print println");
    let source = Source { line: &|i| text[i].clone(), count: text.len(), focus: 0 };
    assert_eq!(candidates("pri", &[], &[source]), vec!["print".to_string(), "println".to_string()]);
}

#[test]
fn the_index_follows_the_open_files_and_is_not_repeated() {
    let text = lines("alpha_one\nalp");
    let source = Source { line: &|i| text[i].clone(), count: text.len(), focus: 1 };
    let from_index = vec!["alpha_one".to_string(), "alpha_two".to_string(), "other".to_string()];
    assert_eq!(candidates("alp", &from_index, &[source]), vec!["alpha_one".to_string(), "alpha_two".to_string()]);
}

#[test]
fn the_files_are_looked_at_in_the_order_given() {
    let here = lines("x = ab");
    let other = lines("abcd\nabxy");
    let a = Source { line: &|i| here[i].clone(), count: here.len(), focus: 0 };
    let b = Source { line: &|i| other[i].clone(), count: other.len(), focus: 0 };
    assert_eq!(candidates("ab", &[], &[a, b]), vec!["abcd".to_string(), "abxy".to_string()]);
}

#[test]
fn nothing_is_completed_from_nothing_and_the_list_is_capped() {
    let text = lines("abc");
    let source = Source { line: &|i| text[i].clone(), count: text.len(), focus: 0 };
    assert!(candidates("", &[], &[source]).is_empty());
    let many: Vec<String> = (0..MAX_CANDIDATES * 2).map(|i| format!("w{i}")).collect();
    assert_eq!(candidates("w", &many, &[]).len(), MAX_CANDIDATES);
}

#[test]
fn a_file_is_scanned_outward_from_the_focus_and_cut() {
    assert_eq!(order(5, 2), vec![2, 1, 3, 0, 4]);
    assert_eq!(order(3, 0), vec![0, 1, 2]);
    assert_eq!(order(3, 9), vec![2, 1, 0], "a focus past the end is the last line");
    assert!(order(0, 0).is_empty());
    assert_eq!(order(SCAN_LINES * 3, SCAN_LINES).len(), SCAN_LINES);
}

#[test]
fn pressing_again_goes_through_the_options_and_back_to_the_word_typed() {
    let mut cycle = Cycle::new(3, 4, "fo", vec!["foo".to_string(), "fork".to_string()]);
    assert_eq!(cycle.advance(), "foo");
    assert_eq!(cycle.advance(), "fork");
    assert_eq!(cycle.advance(), "fo");
    assert_eq!(cycle.advance(), "foo");
    let mut empty = Cycle::new(0, 0, "zz", Vec::new());
    assert_eq!(empty.advance(), "zz");
}

#[test]
fn a_completion_holds_while_the_caret_is_where_it_left_it() {
    let mut cycle = Cycle::new(3, 4, "fo", vec!["foo".to_string()]);
    cycle.advance();
    assert!(cycle.holds(3, "let foo", 7));
    assert!(!cycle.holds(3, "let foo", 6), "the caret moved");
    assert!(!cycle.holds(4, "let foo", 7), "another line");
    assert!(!cycle.holds(3, "let fox", 7), "the text changed");
}
