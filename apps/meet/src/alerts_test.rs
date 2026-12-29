use super::*;

fn room(unread: usize) -> (String, String, usize, String) {
    (String::from("r"), String::from("4k7-29q"), unread, String::from("Ben: Hello"))
}

#[test]
fn a_message_a_knock_and_a_call_are_announced_once_and_only_behind_another_window() {
    let _words = crate::l10n::in_english();
    let mut seen = Announced::default();
    let mut facts = Facts { rooms: vec![room(2)], ..Facts::default() };
    assert!(seen.due(&facts).is_empty(), "what was unread at the start is no news");
    facts.rooms = vec![room(3)];
    facts.knocks = vec![(String::from("r cleo"), String::from("Cleo"), String::from("4k7-29q"))];
    facts.call = Some(Asking {
        id: String::from("Ada one two"),
        title: "azmeet-incoming-title",
        body: String::from("Ada calls you directly"),
    });
    let due = seen.due(&facts);
    let bodies: Vec<&str> = due.iter().map(|a| a.body.as_str()).collect();
    assert_eq!(bodies, ["Ada calls you directly", "Cleo asks to join", "Ben: Hello"]);
    assert!(seen.due(&facts).is_empty(), "once");
    facts.rooms = vec![room(4)];
    facts.focused = true;
    assert!(seen.due(&facts).is_empty(), "the window is in use");
    facts.focused = false;
    assert!(seen.due(&facts).is_empty(), "and it was seen there");
}

#[test]
fn a_long_message_is_cut() {
    let mut seen = Announced::default();
    seen.due(&Facts { rooms: vec![room(0)], ..Facts::default() });
    let mut long = room(1);
    long.3 = "x".repeat(4000);
    assert_eq!(seen.due(&Facts { rooms: vec![long], ..Facts::default() })[0].body.len(), BODY_CHARS);
}

#[test]
fn a_recording_is_announced_once_for_each_recording() {
    let _words = crate::l10n::in_english();
    let mut seen = Announced::default();
    let one = (7, 3, String::from("Ada"));
    let mut facts = Facts { recorders: vec![one.clone()], ..Facts::default() };
    assert_eq!(seen.due(&facts)[0].body, "Ada records this call. Record your voice too?");
    assert!(seen.due(&facts).is_empty(), "once");
    let first = Announced::default().due(&facts).remove(0).id;
    facts.recorders = vec![(7, 4, String::from("Ada"))];
    let second = seen.due(&facts);
    assert_eq!((second.len(), &second[0].id), (1, &first), "it takes the place of the first one");
}
