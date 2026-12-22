use super::*;

#[test]
fn enter_sends_and_shift_enter_begins_a_line() {
    let enter = Some(VirtualKeyCode::Return);
    assert_eq!(field_key(enter, false), FieldKey::Send);
    assert_eq!(field_key(enter, true), FieldKey::NewLine);
    assert_eq!(field_key(Some(VirtualKeyCode::Up), false), FieldKey::Other);
    assert_eq!(field_key(None, false), FieldKey::Other);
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
