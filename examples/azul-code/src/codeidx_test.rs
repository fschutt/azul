use super::*;
use azul_codeindex::index::Phase;

fn empty_index() -> Index {
    Index::open(&[], &Options::default(), &|_| {})
}

fn progress(done: u32, total: u32) -> Progress {
    Progress { root: 0, roots: 1, phase: Phase::Scan, done, total }
}

#[test]
fn an_open_has_its_progress_and_ends_with_the_index() {
    let mut code = CodeIndex::default();
    assert!(!code.busy() && code.ready().is_none());
    let generation = code.begin();
    assert!(code.busy());
    code.take_progress(generation, progress(5, 20));
    assert_eq!(code.opening.map(|o| (o.done, o.total)), Some((5, 20)));
    assert!(code.take_index(generation, empty_index()));
    assert!(!code.busy() && code.ready().is_some());
}

#[test]
fn the_answer_of_an_older_open_is_let_go() {
    let mut code = CodeIndex::default();
    let first = code.begin();
    let second = code.begin();
    code.take_progress(first, progress(9, 9));
    assert_eq!(code.opening.map(|o| o.done), Some(0), "the progress of the first open is not taken in");
    assert!(!code.take_index(first, empty_index()));
    assert!(code.ready().is_none());
    assert!(code.take_index(second, empty_index()));
}

#[test]
fn a_closed_folder_has_no_index_and_a_late_answer_is_let_go() {
    let mut code = CodeIndex::default();
    let generation = code.begin();
    code.clear();
    assert!(!code.busy());
    assert!(!code.take_index(generation, empty_index()));
    assert!(code.ready().is_none());
}
