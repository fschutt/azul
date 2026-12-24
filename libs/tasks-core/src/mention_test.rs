use super::*;

fn people() -> Vec<(String, String)> {
    let person = |id: &str, name: &str| (id.to_owned(), name.to_owned());
    vec![
        person("person-1", "Anna"),
        person("person-2", "Anna Weber"),
        person("person-3", "Jörg"),
        person("person-4", "Max"),
        person("person-5", "Max"),
    ]
}

#[test]
fn a_typed_name_becomes_the_person_and_is_read_as_a_name() {
    let kept = typed("Ask @anna weber, @JÖRG and (@Anna).", &people());
    assert_eq!(kept, "Ask @{person-2}, @{person-3} and (@{person-1}).");
    let name_of = |id: &str| people().into_iter().find(|(of, _)| of == id).map(|(_, name)| name);
    assert_eq!(shown(&kept, &name_of), "Ask @Anna Weber, @Jörg and (@Anna).");
    assert!(names(&kept, &Person::Member("person-3".into())));
    assert!(!names(&kept, &Person::Member("person-4".into())));
    // What is kept already stays as it is, also when it is changed once more.
    assert_eq!(typed(&kept, &people()), kept);
}

#[test]
fn what_is_no_person_stays_text() {
    for text in ["anna@anna", "@Annabel", "@ Anna", "@Max", "@", "@{", "@{}", "@{a b}", "a@{"] {
        assert_eq!(typed(text, &people()), text);
        assert_eq!(shown(text, &|_| None), text);
    }
    // An id that nobody knows any more is still shown.
    assert_eq!(shown("@{person-9}", &|_| None), "@person-9");
}

#[test]
fn a_text_falls_into_its_parts() {
    assert_eq!(pieces(""), vec![]);
    assert_eq!(pieces("@{a}@{b}"), vec![Piece::Person("a"), Piece::Person("b")]);
    assert_eq!(pieces("x @{ y @{a} z"), vec![Piece::Text("x @{ y "), Piece::Person("a"), Piece::Text(" z")]);
}

#[test]
fn a_name_is_offered_while_it_is_typed() {
    assert_eq!(begun("Ask @An"), Some("An"));
    assert_eq!(begun("Ask @"), Some(""));
    assert_eq!(begun("Ask @Anna Web"), Some("Anna Web"));
    assert_eq!(begun("anna@exa"), None);
    assert_eq!(begun("@{person-1} thanks"), None);
    assert_eq!(begun("no name"), None);
}
