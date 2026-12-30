use super::*;

#[test]
fn each_answer_goes_to_the_window_that_asked() {
    let open = OpenRequests::new();
    let (first, second) = (SharedQueue::new(), SharedQueue::new());
    let of_first = open.start(&first);
    let of_second = open.start(&second);
    assert!(open.answer(of_second, "no"));
    assert!(open.answer(of_first, "yes"));
    assert_eq!((first.drain(), second.drain()), (vec!["yes"], vec!["no"]));
}

/// The sheet for a password is open while the app stores a name.
#[test]
fn a_window_that_asks_twice_gets_two_answers() {
    let open = OpenRequests::new();
    let results = SharedQueue::new();
    let password = open.start(&results);
    let name = open.start(&results);
    assert!(open.answer(name, "stored"));
    assert!(open.answer(password, "retrieved"));
    assert_eq!(results.drain(), ["stored", "retrieved"]);
}

#[test]
fn a_request_has_one_answer() {
    let open = OpenRequests::new();
    let results = SharedQueue::new();
    assert!(!open.answer(1, "to a request that nobody made"));
    let number = open.start(&results);
    assert!(open.answer(number, "cancelled by the button"));
    assert!(!open.answer(number, "closed"));
    assert_eq!(results.drain(), ["cancelled by the button"]);
}
