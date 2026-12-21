use super::*;

#[test]
fn enter_sends_shift_enter_begins_a_line_and_up_edits_only_when_nothing_is_typed() {
    let enter = Some(VirtualKeyCode::Return);
    let up = Some(VirtualKeyCode::Up);
    assert_eq!(field_key(enter, false, false, true), FieldKey::Send);
    assert_eq!(field_key(enter, true, false, false), FieldKey::NewLine);
    assert_eq!(field_key(up, false, false, true), FieldKey::EditLast);
    assert_eq!(field_key(up, false, false, false), FieldKey::Other, "the caret goes up in the text");
    assert_eq!(field_key(up, false, true, true), FieldKey::Other, "Alt+Up is the window's");
    assert_eq!(field_key(None, false, false, true), FieldKey::Other);
}

#[test]
fn the_names_after_an_at_leave_the_writer_out() {
    let people: Vec<Person> = ["Anna", "Alex", "Ben"].iter().map(|n| Person { device: n.to_lowercase(), name: (*n).to_string() }).collect();
    let names = |draft: &str| mention_candidates(draft, &people, "alex").iter().map(|p| p.name.clone()).collect::<Vec<_>>();
    assert_eq!(names("hi @a"), vec!["Anna"]);
    assert_eq!(names("hi @"), vec!["Anna", "Ben"]);
    assert!(names("hi").is_empty());
    assert!(picks_name("hi @an", &people, "alex"));
    assert!(!picks_name("hi @anna", &people, "alex"), "typed out: Enter sends");
    assert!(!picks_name("hi", &people, "alex"));
}
