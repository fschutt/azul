//! The writes of one kind of file: one at a time for a key, the newest change waits.

use super::*;

#[test]
fn one_write_of_a_key_runs_at_a_time_and_the_newest_change_waits_for_it() {
    let mut writes = Writes::default();
    assert_eq!(writes.offer("a", String::from("one")), Some(String::from("one")), "nothing runs: write now");
    assert_eq!(writes.offer("a", String::from("two")), None, "a write runs: wait");
    assert_eq!(writes.offer("a", String::from("three")), None);
    assert_eq!(writes.offer("b", String::from("other")), Some(String::from("other")), "another key is free");
    assert_eq!(writes.done("a"), Some(String::from("three")), "only the newest change is written next");
    assert_eq!(writes.done("a"), None, "nothing waits: the key is free");
    assert_eq!(writes.offer("a", String::from("four")), Some(String::from("four")));
    assert_eq!(writes.done("b"), None);
    assert_eq!(writes.done("b"), None, "a write that is over twice is no harm");
}
