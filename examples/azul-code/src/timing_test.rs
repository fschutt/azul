use super::*;

#[test]
fn a_stat_counts_sums_and_keeps_the_maximum() {
    let mut s = Stat::default();
    assert_eq!(s.avg_us(), 0, "no division by nothing");
    s.add(100);
    s.add(300);
    assert_eq!((s.count, s.total_us, s.max_us, s.avg_us()), (2, 400, 300, 200));
}

#[test]
fn the_first_layout_is_said_once() {
    let mut t = Timing::new();
    let line = t.first_layout().expect("the first time");
    assert!(line.starts_with("AZCODE_TIMING first_layout "), "{line}");
    assert!(t.first_layout().is_none());
}

#[test]
fn a_listing_and_a_read_are_said_once_for_the_open_that_began_them() {
    let mut t = Timing::new();
    assert!(t.listed(3).is_none(), "no open began");
    t.begin_open();
    let line = t.listed(3).expect("listed");
    assert!(line.starts_with("AZCODE_TIMING listed ") && line.ends_with("entries=3"), "{line}");
    assert!(t.listed(3).is_none());
    t.begin_read("a.rs");
    let line = t.read("a.rs", 12).expect("read");
    assert!(line.contains("key=a.rs") && line.ends_with("bytes=12"), "{line}");
    assert!(t.read("a.rs", 12).is_none());
}

#[test]
fn reads_never_pile_up_past_the_cap() {
    let mut t = Timing::new();
    for i in 0..(MAX_READS * 3) {
        t.begin_read(&format!("f{i}"));
    }
    assert_eq!(t.reads.len(), MAX_READS);
    assert!(t.read("f0", 1).is_none(), "the oldest was let go");
    assert!(t.read(&format!("f{}", MAX_READS * 3 - 1), 1).is_some());
}

#[test]
fn a_search_is_said_when_it_ends() {
    let mut t = Timing::new();
    assert!(t.searched(1, 1, 1).is_none());
    t.begin_search();
    let line = t.searched(5, 2, 40).expect("search");
    assert!(line.contains("hits=5 files=2 searched=40"), "{line}");
}

#[test]
fn edits_are_said_in_batches() {
    let mut t = Timing::new();
    let said: Vec<String> = (0..EDIT_EVERY * 2).filter_map(|i| t.edit(10 + i, 100)).collect();
    assert_eq!(said.len(), 2);
    assert!(said[0].starts_with("AZCODE_TIMING edit count=50 "), "{}", said[0]);
}

#[test]
fn a_slow_edit_is_said_at_once_with_the_lines_of_the_file() {
    let mut t = Timing::new();
    assert_eq!(t.edit(SLOW_EDIT_US - 1, 7), None);
    let line = t.edit(SLOW_EDIT_US, 100_001).expect("a slow edit is said");
    assert_eq!(line, format!("AZCODE_TIMING slow_edit us={SLOW_EDIT_US} lines=100001"));
    assert_eq!(t.edits.count, 2, "a slow edit is counted too");
}

#[test]
fn the_answer_of_git_status_is_said_once_after_the_ask() {
    let mut t = Timing::new();
    assert_eq!(t.git(), None, "no ask, no answer");
    t.begin_git();
    let line = t.git().expect("the answer");
    assert!(line.starts_with("AZCODE_TIMING git "), "{line}");
    assert_eq!(t.git(), None, "said once");
}
