//! The places of a run as the Problems list holds them.

use super::*;

fn run_with(items: Vec<Item>) -> Run {
    let mut run = Run::start(Tool::CargoCheck, PathBuf::from("/work/proj"), 1);
    run.results = Results::from_items(items, None);
    run
}

fn item(file: &str, line: usize, level: Level, text: &str) -> Item {
    Item { file: file.to_string(), line, column: 4, level, text: text.to_string() }
}

#[test]
fn errors_and_warnings_become_problems_in_the_order_the_run_printed_them() {
    let run = run_with(vec![
        item("src/a.rs", 3, Level::Error, "mismatched types"),
        item("src/b.rs", 9, Level::Warning, "unused variable"),
        item("src/b.rs", 10, Level::Info, "help: remove it"),
    ]);
    let key_of = |path: &Path| path.strip_prefix("/work/proj").ok().map(|p| p.display().to_string());
    let problems = problems_of(&run, &key_of);
    assert_eq!(problems.len(), 2, "a note is no problem");
    assert_eq!(problems[0].severity, ProblemSeverity::Error);
    assert_eq!(problems[0].file.as_deref(), Some("src/a.rs"));
    assert_eq!((problems[0].line, problems[0].column), (Some(3), Some(4)));
    assert_eq!(problems[1].message, "unused variable");
    assert!(problems.iter().all(|p| p.from_run));
}

#[test]
fn a_place_outside_the_workspace_is_named_by_its_path() {
    let run = run_with(vec![item("/home/u/.cargo/registry/x/lib.rs", 1, Level::Error, "boom")]);
    let problems = problems_of(&run, &|_| None);
    assert_eq!(problems[0].file.as_deref(), Some("/home/u/.cargo/registry/x/lib.rs"));
}
