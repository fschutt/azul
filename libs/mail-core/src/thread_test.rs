//! Which messages are one conversation.

use super::*;

fn entry(uid: u32, id: &str, subject: &str, date: &str, references: &[&str]) -> IndexEntry {
    IndexEntry {
        uid,
        message_id: id.to_string(),
        subject: subject.to_string(),
        date: date.to_string(),
        references: references.iter().map(|r| r.to_string()).collect(),
        ..IndexEntry::default()
    }
}

#[test]
fn the_marks_of_an_answer_are_taken_off_the_subject_in_every_language() {
    assert_eq!(base_subject("Re: Plan"), (String::from("plan"), true));
    assert_eq!(base_subject("AW: WG: Re[2]:  Grüße"), (String::from("grusse"), true));
    assert_eq!(base_subject("Fwd: Garden   plan"), (String::from("garden plan"), true));
    assert_eq!(base_subject("Meeting: Plan"), (String::from("meeting: plan"), false), "a colon is no mark");
    assert_eq!(base_subject("Plan"), (String::from("plan"), false));
    assert_eq!(base_subject("Re:"), (String::new(), true));
}

#[test]
fn messages_that_name_each_other_are_one_conversation_through_the_ones_in_between() {
    let entries = [
        entry(1, "a", "Where do we meet?", "2026-09-09T07:00:00Z", &[]),
        entry(2, "b", "something else entirely", "2026-09-09T07:30:00Z", &["a"]),
        entry(3, "c", "no connection of words", "2026-09-09T08:00:00Z", &["a", "b"]),
        entry(4, "d", "Lunch", "2026-09-09T08:30:00Z", &[]),
    ];
    assert_eq!(conversations(&entries), vec![vec![4], vec![1, 2, 3]], "newest conversation first, oldest message first");
}

#[test]
fn an_answer_without_references_joins_by_its_subject_and_two_first_messages_do_not() {
    let entries = [
        entry(1, "a", "Garden plan", "2026-09-01T07:00:00Z", &[]),
        entry(2, "b", "Re: Garden plan", "2026-09-02T07:00:00Z", &[]),
        entry(3, "c", "Hello", "2026-09-03T07:00:00Z", &[]),
        entry(4, "d", "Hello", "2026-09-04T07:00:00Z", &[]),
        entry(5, "e", "AW: GARDEN   plan", "2026-09-05T07:00:00Z", &[]),
    ];
    let found = conversations(&entries);
    assert_eq!(found, vec![vec![1, 2, 5], vec![4], vec![3]]);
}

#[test]
fn a_reference_to_a_message_that_is_not_here_joins_nothing_and_the_order_never_changes_the_result() {
    let entries = [
        entry(1, "a", "One", "2026-09-01T07:00:00Z", &["not-here@example.org"]),
        entry(2, "b", "Two", "2026-09-02T07:00:00Z", &["x", "y"]),
    ];
    assert_eq!(conversations(&entries), vec![vec![2], vec![1]]);
    let reversed = [entries[1].clone(), entries[0].clone()];
    assert_eq!(conversations(&reversed), vec![vec![2], vec![1]]);
    assert!(conversations(&[]).is_empty());
}

#[test]
fn a_big_folder_is_grouped_in_one_pass() {
    // 5000 messages, a thousand conversations of five: fast, and nothing is lost or counted twice.
    let entries: Vec<IndexEntry> = (0..5000u32)
        .map(|n| {
            let root = n / 5;
            let refs: Vec<String> = if n % 5 == 0 { Vec::new() } else { vec![format!("m{}", root * 5)] };
            let refs: Vec<&str> = refs.iter().map(String::as_str).collect();
            entry(n + 1, &format!("m{n}"), &format!("Topic {root}"), &format!("2026-01-01T00:{:02}:{:02}Z", (n / 60) % 60, n % 60), &refs)
        })
        .collect();
    let groups = conversations(&entries);
    assert_eq!(groups.len(), 1000);
    assert!(groups.iter().all(|g| g.len() == 5));
    let mut all: Vec<u32> = groups.into_iter().flatten().collect();
    all.sort_unstable();
    assert_eq!(all, (1..=5000).collect::<Vec<u32>>());
}
