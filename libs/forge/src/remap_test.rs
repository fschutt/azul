use super::*;
use crate::diff::parse_patch;

/// Old lines 10 to 14 (a b c d e) become: one line added above, `c` deleted, `d` kept.
const PATCH: &str = "@@ -5,0 +6,2 @@\n+new one\n+new two\n@@ -10,5 +12,5 @@\n a\n b\n-c\n+c2\n d\n e\n@@ -40,2 +42,0 @@\n-gone one\n-gone two\n";

fn anchor(start: u32, end: u32) -> Anchor {
    Anchor {
        commit: String::from("abc1234"),
        path: String::from("src/lib.rs"),
        side: Side::New,
        start_line: Some(start),
        end_line: Some(end),
        context: Vec::new(),
    }
}

#[test]
fn a_line_above_every_hunk_stays() {
    assert_eq!(remap(&anchor(3, 3), &parse_patch(PATCH)), Remap::Same);
    assert_eq!(remap(&anchor(5, 5), &parse_patch(PATCH)), Remap::Same, "the line the insertion follows");
}

#[test]
fn a_line_after_an_insertion_moves_down_by_its_size() {
    assert_eq!(remap(&anchor(6, 6), &parse_patch(PATCH)), Remap::Moved { start: 8, end: 8 });
    assert_eq!(remap(&anchor(8, 9), &parse_patch(PATCH)), Remap::Moved { start: 10, end: 11 });
}

#[test]
fn a_context_row_inside_a_hunk_follows_its_row() {
    let p = parse_patch(PATCH);
    assert_eq!(remap(&anchor(10, 10), &p), Remap::Moved { start: 12, end: 12 });
    assert_eq!(remap(&anchor(13, 14), &p), Remap::Moved { start: 15, end: 16 }, "d and e: c2 replaced c, the count is the same");
}

#[test]
fn a_deleted_line_is_outdated_without_its_text() {
    let p = parse_patch(PATCH);
    assert_eq!(remap(&anchor(12, 12), &p), Remap::Outdated);
    assert_eq!(remap(&anchor(11, 13), &p), Remap::Outdated, "one deleted line in the range");
}

#[test]
fn a_line_after_a_pure_deletion_moves_up() {
    let patch = "@@ -40,2 +39,0 @@\n-gone one\n-gone two\n";
    assert_eq!(remap(&anchor(42, 43), &parse_patch(patch)), Remap::Moved { start: 40, end: 41 });
    assert_eq!(remap(&anchor(39, 39), &parse_patch(patch)), Remap::Same);
}

#[test]
fn an_insertion_and_a_deletion_of_the_same_size_cancel_below_them() {
    assert_eq!(remap(&anchor(50, 50), &parse_patch(PATCH)), Remap::Same);
}

#[test]
fn deleted_lines_of_a_zero_context_hunk_are_gone() {
    let p = parse_patch(PATCH);
    assert_eq!(remap(&anchor(40, 41), &p), Remap::Outdated);
}

#[test]
fn the_old_side_does_not_move() {
    let mut a = anchor(12, 12);
    a.side = Side::Old;
    assert_eq!(remap(&a, &parse_patch(PATCH)), Remap::Same);
}

#[test]
fn a_comment_on_the_whole_file_stays() {
    let mut a = anchor(1, 1);
    a.start_line = None;
    a.end_line = None;
    assert_eq!(remap(&a, &parse_patch(PATCH)), Remap::Same);
}

#[test]
fn text_that_moved_is_found_once_in_the_changed_text() {
    let patch = "@@ -10,3 +10,5 @@\n-fn old() {\n-    work();\n-}\n+// moved\n+fn old() {\n+    work();\n+}\n+\n";
    let mut a = anchor(10, 11);
    a.context = vec![String::from("fn old() {"), String::from("    work();")];
    assert_eq!(remap(&a, &parse_patch(patch)), Remap::Found { start: 11, end: 12 });
}

#[test]
fn text_found_twice_or_not_at_all_is_outdated() {
    let twice = "@@ -10,1 +10,4 @@\n-x\n+same\n+other\n+same\n+tail\n";
    let mut a = anchor(10, 10);
    a.context = vec![String::from("same")];
    assert_eq!(remap(&a, &parse_patch(twice)), Remap::Outdated);
    a.context = vec![String::from("never written")];
    assert_eq!(remap(&a, &parse_patch(twice)), Remap::Outdated);
    a.context = vec![String::new()];
    assert_eq!(remap(&a, &parse_patch(twice)), Remap::Outdated, "blank context proves nothing");
}

#[test]
fn a_range_with_lines_added_inside_is_carried_by_its_ends() {
    let patch = "@@ -10,2 +10,4 @@\n a\n+x\n+y\n b\n";
    assert_eq!(remap(&anchor(10, 11), &parse_patch(patch)), Remap::Moved { start: 10, end: 13 });
}

#[test]
fn a_very_long_range_is_carried_by_its_two_ends() {
    let patch = "@@ -1,1 +1,2 @@\n+top\n a\n";
    assert_eq!(remap(&anchor(5, 5 + MAX_RANGE + 10), &parse_patch(patch)), Remap::Moved { start: 6, end: 6 + MAX_RANGE + 10 });
}

#[test]
fn an_empty_diff_moves_nothing() {
    assert_eq!(remap(&anchor(7, 9), &Parsed::default()), Remap::Same);
}

fn thread(origin: Anchor) -> Thread {
    Thread { id: String::from("t1"), origin: Some(origin), ..Thread::default() }
}

#[test]
fn a_thread_gets_its_new_anchor_and_stays_the_origin_it_was() {
    let p = parse_patch(PATCH);
    let mut t = thread(anchor(10, 10));
    apply(&mut t, &p);
    assert_eq!(t.outdated, Some(false));
    let now = t.anchor.expect("anchor");
    assert_eq!((now.start_line, now.end_line), (Some(12), Some(12)));
    assert_eq!(t.origin.as_ref().and_then(|o| o.start_line), Some(10), "the origin never changes");
}

#[test]
fn a_thread_whose_lines_are_gone_is_outdated_and_keeps_no_new_anchor() {
    let mut t = thread(anchor(12, 12));
    apply(&mut t, &parse_patch(PATCH));
    assert_eq!(t.outdated, Some(true));
    assert!(t.anchor.is_none());
}

#[test]
fn a_thread_without_an_origin_is_left_alone() {
    let mut t = Thread::default();
    apply(&mut t, &parse_patch(PATCH));
    assert_eq!((t.anchor, t.outdated), (None, None));
}
