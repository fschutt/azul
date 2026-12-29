use super::*;

const A: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";
const B: &str = "b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2";

fn there<'a>(files: &[(&'a str, u64, u64)]) -> BTreeMap<&'a str, (u64, u64)> {
    files.iter().map(|(path, size, date)| (*path, (*size, date * 1_000_000))).collect()
}

fn stamp(index: &Index, path: &str) -> (u64, String, bool) {
    let entry = &index.entries[path];
    (entry.stamp, entry.by.clone(), entry.file.is_some())
}

#[test]
fn a_look_finds_what_is_new_changed_and_gone() {
    assert_eq!(A.len(), crate::records::FINGERPRINT_DIGITS);
    let mut index = Index::default();
    // Until the others were heard whatever they have is worth more, and then each file is as old as its date.
    assert_eq!(index.see("1", &there(&[("a", 1, 500), ("b", 2, 600)]), A, 9_000, true).changed, ["a", "b"]);
    assert_eq!((stamp(&index, "a"), stamp(&index, "b")), ((NOT_HEARD, A.into(), true), (NOT_HEARD, A.into(), true)));
    assert!(index.count_own(A, 9_000) && !index.count_own(A, 9_000));
    assert_eq!((stamp(&index, "a"), stamp(&index, "b")), ((500, A.into(), true), (600, A.into(), true)));
    assert_eq!(index.see("1", &there(&[("a", 1, 500), ("b", 2, 600)]), A, 9_100, false), Seen::default());
    let mut seen = index.see("1", &there(&[("a", 3, 501), ("c", 1, 1)]), A, 9_200, false);
    seen.changed.sort();
    assert_eq!(seen.changed, ["a", "b", "c"]);
    assert_eq!((stamp(&index, "a"), stamp(&index, "b"), stamp(&index, "c")), ((9_200, A.into(), true), (9_200, A.into(), false), (9_200, A.into(), true)));
    // A clock that goes back: the change is later all the same.
    index.see("1", &there(&[("a", 4, 502), ("c", 1, 1)]), A, 100, false);
    assert_eq!(stamp(&index, "a").0, 9_201);
}

#[test]
fn a_change_found_at_the_first_look_after_a_start_is_as_old_as_the_file() {
    let mut index = Index::default();
    index.see("1", &there(&[("a", 1, 500)]), A, 1_000, true);
    index.see("1", &there(&[("a", 1, 500), ("new", 1, 800)]), A, 9_000, true);
    assert_eq!(stamp(&index, "new").0, 800, "not the time of the start: a file that was fetched before the end of the program would win over a later one");
}

#[test]
fn another_mark_is_a_new_folder_and_many_files_that_are_gone_are_not_taken_away_elsewhere() {
    let names: Vec<String> = (0..100).map(|number| format!("f{number}")).collect();
    let full: Vec<(&str, u64, u64)> = names.iter().map(|name| (name.as_str(), 1, 500)).collect();
    let mut index = Index::default();
    index.see("1", &there(&full), A, 9_000, false);
    index.count_own(A, 9_000);
    let theirs = index.clone();
    let seen = index.see("2", &there(&[("f3", 9, 700)]), A, 9_500, false);
    assert_eq!((seen.changed.as_slice(), seen.lost, index.entries.len()), (&["f3".to_string()][..], 0, 1));
    assert_eq!(index.later_in(&theirs).len(), 100, "all of them come back, the one that is new here too");
    // The same files under another mark (0.3.3 makes the marks in another way): the server takes only the dates of the changes, and fetches,
    // replaces and takes away no file ([`Files::take`] passes by what is the same).
    let mut index = theirs.clone();
    index.see("2", &there(&full), A, 9_500, true);
    let later = index.later_in(&theirs);
    assert_eq!((later.len(), later.iter().filter(|(path, entry)| entry.file == index.entries[path].file).count()), (100, 100));
    let mut index = theirs.clone();
    let seen = index.see("1", &there(&full[..40]), A, 9_500, false);
    assert_eq!((seen.changed.len(), seen.lost), (0, 60));
    assert_eq!(index.later_in(&theirs).len(), 60);
    // Fewer are the work of the app.
    let mut index = theirs.clone();
    let seen = index.see("1", &there(&full[..80]), A, 9_500, false);
    assert_eq!((seen.changed.len(), seen.lost, theirs.later_in(&index).len()), (20, 0, 20));
}

#[test]
fn the_later_change_holds_and_of_two_at_the_same_moment_the_one_with_the_higher_id() {
    let of = |stamp: u64, by: &str, file: Option<(u64, u64)>| Index { mark: "1".into(), entries: BTreeMap::from([("x".to_string(), Entry { stamp, by: by.to_string(), file })]) };
    let work = |own: &Index, theirs: &Index| own.later_in(theirs).len();
    assert_eq!((work(&of(5, A, Some((1, 1))), &of(6, B, None)), work(&of(6, A, None), &of(5, B, Some((1, 1))))), (1, 0));
    assert_eq!((work(&of(5, A, Some((1, 1))), &of(5, B, Some((2, 2)))), work(&of(5, B, Some((2, 2))), &of(5, A, Some((1, 1))))), (1, 0));
    assert_eq!((work(&Index::default(), &of(5, B, None)), work(&Index::default(), &of(5, B, Some((1, 1))))), (0, 1));
}

#[test]
fn an_index_reads_back_and_one_with_a_line_that_is_none_is_refused() {
    let mut index = Index::default();
    index.see("18af-1", &there(&[("2026/12/a%20b.png", 5, 500), ("c", 1, 1)]), A, 9_000, false);
    index.see("18af-1", &there(&[("2026/12/a%20b.png", 5, 500)]), A, 9_100, false);
    assert_eq!(Index::parse(&index.to_text(), 9_100), Some(index.clone()));
    assert_eq!(Index::parse(&Index::default().to_text(), 0), Some(Index::default()));
    let good = format!("{HEADER}\nmark 1\n5 {A} 1 1 x\n");
    assert!(Index::parse(&good, 0).is_some());
    for (from, to) in [("azproxy-files 2", "azproxy-files 1"), ("mark 1", "mork 1"), ("1 1 x", "1 1 ../x"), ("1 1 x", "1 1 x.php"), ("1 1 x", "1 1 a b"), ("1 1 x", "1 x"), (A, "a1"), ("5 a1", "99999999999999 a1")] {
        assert!(Index::parse(&good.replace(from, to), 0).is_none(), "{to}");
    }
    let (one, mut two) = (index.clone(), index.clone());
    two.entries.remove("c");
    assert_eq!(one.digest(), two.digest(), "what is gone is forgotten after a while, not everywhere at once");
    two.see("18af-1", &there(&[("2026/12/a%20b.png", 6, 501)]), A, 9_200, false);
    assert_ne!(one.digest(), two.digest());
}

#[test]
fn a_listing_leaves_out_what_runs_as_code_and_a_path_that_leads_out() {
    let (mark, files) = read_listing("mark 1-2\n5 7 2026/a.png\n5 7 x.php\n5 7 2026/shell.PHTML\n5 7 ../y\n5 7 a%2Fb\n").unwrap();
    assert_eq!((mark, files), ("1-2", BTreeMap::from([("2026/a.png", (5, 7))])));
    for bad in ["", "5 7 a\n", "mark \n", "mark 1\n5 a\n", "mark 1\nx 7 a\n"] {
        assert!(read_listing(bad).is_none(), "{bad:?}");
    }
}
