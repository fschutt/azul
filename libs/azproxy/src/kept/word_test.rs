use super::*;

#[test]
fn a_word_is_read_as_it_was_written() {
    for what in [What::All, What::Tables(vec!["wp_posts".to_string(), "wp_terms".to_string()]), What::Paths(vec!["/".to_string(), "/caf%C3%A9/?p=1".to_string()])] {
        let word = Word { name: "blog.example".to_string(), what };
        assert_eq!(Word::parse(&word.text()), Some(word));
    }
    assert_eq!(Word { name: "a.b".to_string(), what: What::Tables(vec!["x".to_string(), "y".to_string()]) }.text(), "stale a.b tables x,y");
}

#[test]
fn what_a_line_cannot_carry_marks_every_page() {
    let text = |what: What| Word { name: "a.b".to_string(), what }.text();
    assert_eq!(text(What::Tables(vec!["a b".to_string()])), "stale a.b all");
    assert_eq!(text(What::Tables(vec!["a,b".to_string()])), "stale a.b all");
    assert_eq!(text(What::Paths((0..=MOST).map(|n| format!("/{n}")).collect())), "stale a.b all");
    assert_eq!(text(What::Paths(Vec::new())), "stale a.b all");
}

#[test]
fn nonsense_is_no_word() {
    for line in ["", "stale", "stale a.b", "stale a.b some", "stale a.b all x", "stale a.b tables", "stale a.b tables a,,b", "stale a.b paths x", "stale ../x all", "changed a.b all", "stale  all", "stale a.b tables a b"] {
        assert_eq!(Word::parse(line), None, "{line:?}");
    }
}
