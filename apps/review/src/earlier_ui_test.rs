//! The question about the marks of an earlier version, and the line that says they are here.


use super::*;
use crate::lib_test::app_with_file;

fn nodes(dom: &Dom) -> Vec<&Dom> {
    let mut out = vec![dom];
    for child in dom.children.as_slice() {
        out.extend(nodes(child));
    }
    out
}

fn has(dom: &Dom, id: &str) -> bool {
    nodes(dom).into_iter().any(|n| n.root.has_id(AzString::from(format!("__azreview_earlier-{id}"))))
}

fn words(dom: &Dom) -> String {
    nodes(dom).into_iter().find_map(|n| n.root.node_type.get_text().into_option()).map(|t| t.as_str().to_string()).unwrap_or_default()
}

#[test]
fn the_bar_asks_and_then_says_what_is_here() {
    let _words = crate::l10n::in_english();
    let mut s = app_with_file();
    let app = RefAny::new(0u8);
    assert!(bar(&s, &app).is_none(), "nothing was found: nothing is said");
    s.root = std::path::PathBuf::from("/work/azul");
    let files = ["a.rs", "b.rs", "c.rs", "d.rs"].map(String::from).to_vec();
    s.earlier.offer = Some(Offer { root: ".".to_string(), marks: 12, files, ..Offer::default() });
    let asked = bar(&s, &app).expect("a question");
    assert_eq!(words(&asked), "From an earlier version: 12 marks (a.rs, b.rs, c.rs, \u{2026}). Were they made in \u{201c}azul\u{201d}?");
    assert!(has(&asked, "yes") && has(&asked, "no"));
    s.earlier.working = true;
    assert!(bar(&s, &app).is_none(), "it is answered once");
    let read = br#"{"format":"azreview-progress/1","root":".","files":[{"path":"nowhere.rs","seen":[[0,1]]}]}"#.to_vec();
    settle(&mut s, &Taken { marks: 12, read: Some(read), boards: vec!["x".to_string()], ..Taken::default() });
    let said = bar(&s, &app).expect("a line");
    assert_eq!(words(&said), "Your 12 marks and 1 whiteboard from the earlier version are here.");
    assert!(has(&said, "dismiss") && !has(&said, "yes"));
    assert!(!s.progress.is_dirty(), "a page of a file that is not here is none");
    assert_eq!((s.earlier.taken, what_words(0, 0, 3).as_str(), what_words(1, 0, 3).as_str()), (12, "read pages of 3 files", "1 mark"));
    let lines = [(12, 0, 0, "Your 12 marks from the earlier version are here."), (1, 0, 9, "Your 1 mark from the earlier version is here."), (0, 0, 3, "Your read pages of 3 files from the earlier version are here.")];
    for (marks, boards, read, line) in lines {
        assert_eq!(here_words(marks, boards, read), line);
    }
    settle(&mut s, &Taken { failed: vec!["a.rs: full".to_string()], ..Taken::default() });
    assert_eq!(words(&bar(&s, &app).expect("a line")), "1 file could not be taken over.");
}

/// Another folder opens while this one is asked: the question goes with it.
#[test]
fn a_question_is_never_asked_of_another_folder() {
    let mut s = app_with_file();
    s.earlier.offer = Some(Offer { root: ".".to_string(), marks: 1, ..Offer::default() });
    s.open_folder(std::env::temp_dir().join("azreview-no-such-folder"));
    assert!(s.earlier.offer.is_none());
}
