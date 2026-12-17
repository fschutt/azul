//! The scheduler of the steps: the order of the printed blocks and of the reports whatever the order the steps finish in, the same
//! files from one thread and from many, the error of the first failing step, and the shape of the table.

use std::fs;
use std::time::Duration;

use super::*;
use crate::codegen::v2::ir::CodegenIR;

/// A step that writes one file after waiting `pause_ms`, so the steps finish in another order than the table lists them.
fn slow_file(name: &str, pause_ms: u64, weight: u32) -> Step {
    let file = format!("{name}.txt");
    let content = format!("content of {name}");
    Step::new(Some(&format!("[test] {name}")), name, weight, move |_, w| {
        std::thread::sleep(Duration::from_millis(pause_ms));
        w.write_text(&file, &content)
    })
}

fn table() -> Vec<Step> {
    vec![slow_file("a", 60, 1), slow_file("b", 40, 5), slow_file("c", 20, 9), slow_file("d", 0, 1)]
}

#[test]
fn the_reports_come_back_in_the_order_of_the_table_whatever_order_the_steps_finish_in() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let ir = CodegenIR::new();
    let reports = run_steps(&StepCtx::new(&ir), &table(), dir.path(), 4).expect("the steps run");
    let names: Vec<&str> = reports.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["a", "b", "c", "d"]);
    for report in &reports {
        assert_eq!(report.files.len(), 1);
        assert_eq!(report.changed, 1);
        assert!(report.elapsed >= report.write_time, "the write time is part of the time of the step");
    }
}

#[test]
fn one_thread_and_many_threads_write_the_same_files() {
    let ir = CodegenIR::new();
    let mut trees = Vec::new();
    for jobs in [1, 3, 16] {
        let dir = tempfile::tempdir().expect("a temporary folder");
        run_steps(&StepCtx::new(&ir), &table(), dir.path(), jobs).expect("the steps run");
        let mut tree: Vec<(String, String)> = fs::read_dir(dir.path())
            .expect("the folder")
            .map(|e| e.expect("entry").path())
            .map(|p| (p.file_name().expect("name").to_string_lossy().into_owned(), fs::read_to_string(&p).expect("text")))
            .collect();
        tree.sort();
        trees.push(tree);
    }
    assert_eq!(trees[0], trees[1]);
    assert_eq!(trees[0], trees[2]);
    assert_eq!(trees[0].len(), 4);
}

#[test]
fn a_failing_step_ends_the_run_with_its_own_error_and_its_name() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let ir = CodegenIR::new();
    let steps = vec![
        slow_file("first", 0, 1),
        Step::new(None, "second", 1, |_, _| anyhow::bail!("the second step has no input")),
        slow_file("third", 0, 1),
    ];
    let error = run_steps(&StepCtx::new(&ir), &steps, dir.path(), 2).expect_err("a step fails");
    let text = format!("{error:#}");
    assert!(text.contains("the step `second` failed"), "{text}");
    assert!(text.contains("the second step has no input"), "{text}");
}

#[test]
fn a_step_that_fails_before_the_steps_above_it_in_the_table_have_started_still_gives_its_own_error() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let ir = CodegenIR::new();
    // on one thread the heavier step starts first, so the lighter steps above it in the table never run
    let steps = vec![
        slow_file("light-one", 0, 1),
        slow_file("light-two", 0, 1),
        Step::new(None, "heavy", 9, |_, _| anyhow::bail!("the heavy step has no input")),
    ];
    let error = run_steps(&StepCtx::new(&ir), &steps, dir.path(), 1).expect_err("a step fails");
    let text = format!("{error:#}");
    assert!(text.contains("the step `heavy` failed") && text.contains("no input"), "{text}");
    assert!(!dir.path().join("light-one.txt").exists());
}

#[test]
fn a_table_of_no_steps_runs_and_reports_nothing() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let ir = CodegenIR::new();
    assert!(run_steps(&StepCtx::new(&ir), &[], dir.path(), 8).expect("nothing runs").is_empty());
}

#[test]
fn the_timing_line_names_the_step_and_adds_the_time_up() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let ir = CodegenIR::new();
    let reports = run_steps(&StepCtx::new(&ir), &table(), dir.path(), 2).expect("the steps run");
    let line = reports[1].timing_line();
    assert!(line.starts_with("[timing] b: "), "{line}");
    assert!(line.contains("1 files (1 written)"), "{line}");
    assert!(line.ends_with("12 bytes"), "{line}");
    let totals = Totals::of(&reports);
    assert_eq!((totals.steps, totals.files, totals.changed), (4, 4, 4));
    assert!(totals.line(Duration::from_millis(7)).contains("4 steps: 7 ms on the clock"));
}

#[test]
fn the_table_has_the_steps_of_every_label_once_and_starts_with_the_rust_group() {
    let all = all_steps();
    let rust = rust_steps();
    assert_eq!(rust.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["DLL internal API", "DLL external API", "re-exports"]);
    assert!(all.iter().zip(&rust).all(|(a, r)| a.name == r.name), "the Rust group is the head of the full table");

    let mut names: Vec<&str> = all.iter().map(|s| s.name.as_str()).collect();
    let count = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), count, "every step has its own name");

    // the numbers of the labels are those of the 35 steps and the conformance programs
    let labels: Vec<&str> = all.iter().filter_map(|s| s.label.as_deref()).collect();
    for needle in ["[1/35]", "[4/35]", "[11/35]", "[20i/35]", "[26/35]", "[35/35]", "[conformance]"] {
        assert!(labels.iter().any(|l| l.starts_with(needle)), "no label starts with {needle}");
    }
    assert_eq!(all.iter().filter(|s| s.heading.is_some()).count(), 1, "the C++ group has one heading");
}
