use super::*;

fn problem(severity: Severity, file: &str, line: Option<usize>) -> Problem {
    Problem { severity, message: String::from("m"), file: Some(file.to_string()), line, column: None, from_run: true }
}

fn marks(list: &[(u32, Severity)]) -> LineMarks {
    let mut m = LineMarks::default();
    m.set(list.to_vec());
    m
}

#[test]
fn the_problems_of_one_file_become_marks_by_line_the_worst_of_a_line_winning() {
    let problems = vec![
        problem(Severity::Warning, "src/a.rs", Some(7)),
        problem(Severity::Error, "src/a.rs", Some(7)),
        problem(Severity::Info, "src/a.rs", Some(2)),
        problem(Severity::Error, "src/b.rs", Some(1)),
        problem(Severity::Error, "src/a.rs", None),
        Problem { file: None, ..problem(Severity::Error, "x", Some(3)) },
    ];
    let found = marks_of(&problems, |f| f == "src/a.rs");
    assert_eq!(found, vec![(2, Severity::Info), (7, Severity::Error)], "sorted by line, the error over the warning");
    assert!(marks_of(&problems, |_| false).is_empty(), "no file matches");
}

#[test]
fn a_file_keeps_at_most_max_marks_the_first_ones() {
    let problems: Vec<Problem> = (0..MAX_MARKS + 50).map(|i| problem(Severity::Warning, "f", Some(i))).collect();
    let found = marks_of(&problems, |_| true);
    assert_eq!(found.len(), MAX_MARKS);
    assert_eq!(found[0].0, 0);
    assert_eq!(found[MAX_MARKS - 1].0, u32::try_from(MAX_MARKS - 1).expect("fits"));
    let mut m = LineMarks::default();
    m.set(problems.iter().map(|p| (u32::try_from(p.line.expect("a line")).expect("fits"), p.severity)).collect());
    assert_eq!(m.len(), MAX_MARKS);
}

#[test]
fn a_mark_is_found_by_line() {
    let m = marks(&[(9, Severity::Warning), (3, Severity::Error), (3, Severity::Info)]);
    assert_eq!(m.at(3), Some(Severity::Error), "the worst of the line");
    assert_eq!(m.at(9), Some(Severity::Warning));
    assert_eq!(m.at(4), None);
    assert_eq!(m.len(), 2);
    assert!(!m.is_empty());
    assert!(LineMarks::default().is_empty());
}

#[test]
fn lines_inserted_above_move_the_marks_down() {
    // Enter at the end of line 1: the line 1 stays, one line is added after it.
    let mut m = marks(&[(0, Severity::Info), (1, Severity::Error), (5, Severity::Warning)]);
    m.edited(1, 0, 1);
    assert_eq!(m.items(), &[(0, Severity::Info), (1, Severity::Error), (6, Severity::Warning)]);
}

#[test]
fn lines_deleted_above_move_the_marks_up_and_the_deleted_lines_lose_theirs() {
    // Lines 2 and 3 cut away (line 2 and the one line after it became line 2).
    let mut m = marks(&[(1, Severity::Info), (2, Severity::Error), (3, Severity::Warning), (8, Severity::Error)]);
    m.edited(2, 1, 0);
    assert_eq!(m.items(), &[(1, Severity::Info), (2, Severity::Error), (7, Severity::Error)], "line 3 went, line 8 is line 7");
}

#[test]
fn an_edit_inside_a_line_keeps_its_mark_and_the_ones_after_it() {
    let mut m = marks(&[(4, Severity::Error), (6, Severity::Warning)]);
    m.edited(4, 0, 0);
    assert_eq!(m.items(), &[(4, Severity::Error), (6, Severity::Warning)]);
}

#[test]
fn several_lines_replaced_by_fewer_lines_keep_the_marks_of_the_lines_that_remain() {
    // Lines 3..=6 (four lines) became lines 3..=4 (two lines).
    let mut m = marks(&[(2, Severity::Info), (3, Severity::Error), (4, Severity::Warning), (5, Severity::Error), (9, Severity::Info)]);
    m.edited(3, 3, 1);
    assert_eq!(m.items(), &[(2, Severity::Info), (3, Severity::Error), (4, Severity::Warning), (7, Severity::Info)]);
}

#[test]
fn a_huge_edit_never_overflows() {
    let mut m = marks(&[(5, Severity::Error)]);
    m.edited(usize::MAX, usize::MAX, usize::MAX);
    m.edited(0, usize::MAX, 0);
    assert!(m.is_empty() || m.len() == 1, "no panic");
    m.clear();
    assert!(m.is_empty());
}
