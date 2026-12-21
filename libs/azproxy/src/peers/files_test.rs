use super::*;

const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const MS: u64 = 1_000_000;

/// Takes what is later in `from`, as a pull does.
fn merge(into: &mut Index, from: &Index) -> usize {
    let work = into.later_in(from);
    for (path, entry) in &work {
        into.entries.insert(path.clone(), entry.clone());
    }
    work.len()
}

#[test]
fn a_look_finds_new_changed_and_missing_files() {
    let mut index = Index::default();
    assert!(index.see(&format!("5 {} a.png\n6 {} b.png\n", 100 * MS, 200 * MS), A, 1000));
    assert_eq!((index.entries["a.png"].stamp, index.entries["b.png"].stamp), (100, 200), "the first look dates a file by itself");
    let before = index.digest();
    assert!(!index.see(&format!("5 {} a.png\n6 {} b.png\n", 100 * MS, 200 * MS), A, 1500));
    assert_eq!(index.digest(), before);
    // Same size, another date; one file gone; one with an old date that is new here.
    assert!(index.see(&format!("5 {} a.png\n1 {} c.png\n", 101 * MS, 5 * MS), A, 2000));
    assert_eq!((index.entries["a.png"].stamp, index.entries["b.png"].file, index.entries["c.png"].stamp), (2000, None, 2000));
    assert_ne!(index.digest(), before);
    assert_eq!(Index::parse(&index.to_text(), 2000), Some(index.clone()));
    index.see(&format!("5 {} a.png\n1 {} c.png\n", 101 * MS, 5 * MS), A, 2001 + GONE_DAYS * 86_400_000);
    assert!(!index.entries.contains_key("b.png"), "what went is forgotten in the end");
}

#[test]
fn two_servers_that_were_filled_apart_end_with_the_files_of_both_and_the_newer_of_two() {
    let (mut a, mut b) = (Index::default(), Index::default());
    a.see(&format!("1 {} only-a\n1 {} both\n", 10 * MS, 50 * MS), A, 1000);
    b.see(&format!("1 {} only-b\n2 {} both\n", 20 * MS, 60 * MS), B, 1000);
    assert_eq!(merge(&mut a, &b), 2);
    assert_eq!(merge(&mut b, &a), 1);
    assert_eq!(a.digest(), b.digest());
    assert_eq!(a.entries["both"].file, Some((2, 60 * MS)));
    assert_eq!((merge(&mut a, &b), merge(&mut b, &a)), (0, 0));
}

#[test]
fn a_file_that_was_taken_away_goes_everywhere_and_does_not_come_back() {
    let mut a = Index::default();
    a.see(&format!("1 {} x\n", 10 * MS), A, 1000);
    let mut b = a.clone();
    b.see("", B, 2000);
    assert!(a.later_in(&b).iter().all(|(path, entry)| path == "x" && entry.file.is_none()));
    assert_eq!(b.later_in(&a).len(), 0, "the older copy brings nothing back");
    merge(&mut a, &b);
    assert_eq!(a.digest(), b.digest());
    // Put there again, by the other server: that is the latest change.
    a.see(&format!("3 {} x\n", 11 * MS), A, 3000);
    assert_eq!(merge(&mut b, &a), 1);
    let mut never_had_it = Index { seen: true, ..Index::default() };
    a.see("", A, 4000);
    assert_eq!(merge(&mut never_had_it, &a), 0);
}

#[test]
fn the_same_moment_on_two_servers_has_one_winner_on_both() {
    let (mut a, mut b) = (Index { seen: true, ..Index::default() }, Index { seen: true, ..Index::default() });
    a.see(&format!("1 {} x\n", 10 * MS), A, 1000);
    b.see(&format!("2 {} x\n", 10 * MS), B, 1000);
    let (first, second) = (a.clone(), b.clone());
    merge(&mut a, &second);
    merge(&mut b, &first);
    assert_eq!(a.entries, b.entries);
    assert_eq!(a.entries["x"].by, B);
}

#[test]
fn an_index_with_a_path_that_leaves_the_folder_is_refused() {
    for path in ["../x", "a/../x", "/x", "a//x", "a%2F..%2Fx", "a b", "", "%zz"] {
        assert_eq!(Index::parse(&format!("{HEADER}\n1 {A} 1 1 {path}\n"), 10), None, "{path:?}");
        let mut index = Index::default();
        index.see(&format!("1 1 {path}\n"), A, 10);
        assert!(index.entries.is_empty(), "{path:?}");
    }
    assert!(Index::parse("other", 10).is_none());
    assert!(Index::parse(&format!("{HEADER}\n1 short 1 1 x\n"), 10).is_none());
}

#[test]
fn a_change_that_lies_ahead_of_the_clock_is_refused_and_never_wraps() {
    let day = 86_400_000u64;
    let line = |stamp: u64| format!("{HEADER}\n{stamp} {A} 1 1 x\n");
    assert!(Index::parse(&line(day + 10), 10).is_some());
    for stamp in [day + 11, u64::MAX] {
        assert_eq!(Index::parse(&line(stamp), 10), None, "{stamp}");
    }
    // One that is in an index already, from whatever time, stays the highest there is and does not start again at zero.
    let mut index = Index { seen: true, ..Index::default() };
    index.entries.insert("x".to_string(), Entry { stamp: u64::MAX, by: A.to_string(), file: Some((1, 1)) });
    index.see("2 2 x\n", B, 10);
    assert_eq!(index.entries["x"].stamp, u64::MAX);
}
