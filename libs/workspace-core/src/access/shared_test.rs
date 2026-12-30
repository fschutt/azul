use super::*;
use crate::access::audit::Act;

fn event(seq: u64, person: &str) -> Event {
    Event { seq, at: 100 + seq, by: "person-1".to_string(), person: person.to_string(), act: Act::TakenAway, place: None, items: Vec::new(), why: None }
}

fn said(device: &str, event: &Event) -> Said {
    Said::read(&format!("member of {device}"), device, &line_of(event).unwrap()).unwrap()
}

#[test]
fn an_entry_that_was_taken_out_of_the_file_shows() {
    let [first, second, third] = [event(1, "carla"), event(2, "dora"), event(3, "emil")];
    let all = [&first, &second, &third].map(|event| said("ben", event));
    assert_eq!(beside(&[first.clone(), second.clone(), third.clone()], &all, "ben"), []);
    // the file was written anew without the second one, so the third one has another number
    let changed = [first.clone(), Event { seq: 2, ..third.clone() }];
    let missing = beside(&changed, &all, "ben");
    assert_eq!(missing, [Entry { event: Event { seq: 0, ..second }, source: Source::NotInTheFile }]);
    // on another computer all three are his
    let of_ben = beside(&[], &all, "anna");
    assert!(of_ben.len() == 3 && of_ben.iter().all(|entry| entry.source == Source::Of("member of ben".to_string())));
    assert_eq!(of_ben[0].event.person, "emil", "the newest first");
}

#[test]
fn an_entry_that_was_said_twice_is_shown_once() {
    let one = event(1, "carla");
    assert_eq!(beside(&[], &[said("ben", &one), said("ben", &Event { seq: 9, ..one.clone() })], "anna").len(), 1);
}

#[test]
fn only_what_the_space_does_not_have_is_said() {
    let own = [event(1, "a"), event(2, "b"), event(3, "c")];
    let numbers = |shared: u64| still_to_say(&own, shared).iter().map(|event| event.seq).collect::<Vec<_>>();
    assert_eq!((numbers(0), numbers(2), numbers(3)), (vec![1, 2, 3], vec![3], vec![]));
    assert_eq!(numbers(9), [1, 2, 3], "another file than the one of before");
    assert!(still_to_say(&[], 4).is_empty());
}

#[test]
fn a_line_of_a_newer_form_says_nothing() {
    let newer = line_of(&event(1, "a")).unwrap().replacen("\"v\":1", "\"v\":2", 1);
    assert_eq!(Said::read("m", "d", &newer), None);
    assert_eq!(Said::read("m", "d", ""), None);
}
