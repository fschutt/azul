use super::*;

#[test]
fn the_answer_goes_to_the_window_that_asked_and_only_once() {
    let live = LiveRequest::new();
    let (first, second) = (SharedQueue::new(), SharedQueue::new());
    let number = live.start(&first);
    assert!(live.answer(number, "yes"));
    assert!(!live.answer(number, "again"));
    let number = live.start(&second);
    assert!(live.answer(number, "no"));
    assert_eq!((first.drain(), second.drain()), (vec!["yes"], vec!["no"]));
}

#[test]
fn a_late_answer_to_a_replaced_request_is_dropped() {
    let live = LiveRequest::new();
    let results = SharedQueue::new();
    assert!(!live.answer(0, "no request yet"));
    let replaced = live.start(&results);
    let newest = live.start(&results);
    assert!(!live.answer(replaced, "late"));
    assert!(live.answer(newest, "in time"));
    assert_eq!(results.drain(), ["in time"]);
}
