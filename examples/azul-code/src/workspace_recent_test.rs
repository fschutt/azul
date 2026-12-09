use super::*;

fn files() -> Vec<String> {
    ["src/zeta.rs", "src/alpha.rs", "src/main.rs", "docs/readme.md", "src/lib.rs"].iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn with_nothing_typed_the_files_used_lately_come_first_latest_first() {
    let recent = vec!["src/lib.rs".to_string(), "docs/readme.md".to_string()];
    let hits = quick_matches_recent(&files(), "", 10, &recent);
    assert_eq!(hits[0], 4, "lib.rs was used last");
    assert_eq!(hits[1], 3, "then the readme");
    assert_eq!(hits.len(), 5, "the others follow");
    assert_eq!(&hits[2..], &[0, 2, 1][..], "shorter paths first among the rest, then the index order");
}

#[test]
fn what_was_typed_still_ranks_before_recency() {
    let recent = vec!["src/zeta.rs".to_string()];
    let hits = quick_matches_recent(&files(), "main", 10, &recent);
    assert_eq!(hits[0], 2, "the name that starts with the query is first, used lately or not");
    let hits = quick_matches_recent(&files(), "rs", 10, &recent);
    assert_eq!(hits[0], 0, "among files of one rank the one used lately is first");
}

#[test]
fn without_a_list_the_order_is_the_old_one() {
    for query in ["", "a", "rs", "main", "xyz"] {
        assert_eq!(quick_matches_recent(&files(), query, 10, &[]), quick_matches(&files(), query, 10), "{query}");
    }
}

#[test]
fn a_file_touched_moves_to_the_front_and_the_list_is_cut() {
    let mut recent: Vec<String> = Vec::new();
    touch_recent(&mut recent, "a");
    touch_recent(&mut recent, "b");
    touch_recent(&mut recent, "a");
    assert_eq!(recent, vec!["a".to_string(), "b".to_string()]);
    for i in 0..RECENT_FILES_MAX + 20 {
        touch_recent(&mut recent, &format!("f{i}"));
    }
    assert_eq!(recent.len(), RECENT_FILES_MAX);
    assert_eq!(recent[0], format!("f{}", RECENT_FILES_MAX + 19));
}
