use std::{
    fs,
    path::Path,
    sync::{Arc, Mutex},
};

use super::*;
use crate::scratch::Scratch;
use crate::{
    catalogue::Catalogue,
    check,
    metrics::{Event, Kind},
    metrics_flow::{Memory, MemoryData, Recorder, Sink},
    workflow::{self, Options},
};

fn catalogue() -> Catalogue {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/tools.json.sample");
    Catalogue::from_manifest(&fs::read_to_string(file).unwrap(), "tools.json").unwrap()
}

/// An entry that waits: it matches `cargo check` and does nothing, as the built-in ones that wait would.
const WAITING: &str = r#"
format = 1
[[workaround]]
id = "x-waits"
keeps = "same"
available = false
note = "waits for a tool"
[workaround.when]
programs = ["cargo"]
args_any = ["check"]
[workaround.does]
kind = "swap_tool"
tool = "rustc"
[workaround.proof]
fixture = "none.yml"
matches = ["a:0"]
applied = "not available yet: waits for a tool"
"#;

fn section(text: &str, limit: usize) -> (String, Value) {
    let wf = workflow::read(text, "t.yml", &Options::default()).unwrap();
    let report = check::check(&wf, &catalogue(), None);
    let mut set = Set::built_in().unwrap();
    set.entries.extend(Set::parse(WAITING, "waiting.toml").unwrap().entries);
    for_check(&wf, &report, None, &set, limit)
}

const WORKFLOW: &str = "name: t\non: push\njobs:\n  build:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: sudo apt-get install -y curl jq\n      - run: cargo build\n      - run: cargo check\n      - run: weird-tool --x\n  quiet:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo hi\n";

#[test]
fn check_lists_what_a_job_would_use_and_what_is_still_without() {
    let (text, value) = section(WORKFLOW, 12);
    assert!(text.starts_with("workarounds: 1 same, 0 approximated, 2 matched and not available yet; "), "{text}");
    assert!(text.contains("apt-from-store (not available yet)"), "{text}");
    assert!(text.contains("rustc-wrapper-cache (same)"), "{text}");
    assert!(text.contains("x-waits (not available yet)"), "{text}");
    assert!(!text.contains("rustc-readonly-check"), "the rustc of the store has the fix: {text}");
    assert!(text.contains("no workaround for weird-tool"), "{text}");
    assert!(!text.contains("quiet"), "a job with nothing to say is not listed: {text}");
    assert_eq!(value["same"], 1);
    assert_eq!(value["not_available"], 2);
    assert_eq!(value["jobs"].as_array().map(Vec::len), Some(1));
    assert!(value["steps_without"].as_u64().unwrap() >= 1);
}

#[test]
fn a_workflow_without_workarounds_says_so() {
    let (text, value) = section("name: t\non: push\njobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo hi\n", 12);
    assert_eq!(text, "workarounds: none would be used, and no step is without one\n");
    assert_eq!(value["jobs"].as_array().map(Vec::len), Some(0));
}

#[test]
fn the_text_lists_a_number_of_jobs_and_says_how_many_more() {
    let jobs: String = (0..5).map(|i| format!("  j{i}:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: cargo build\n")).collect();
    let (text, value) = section(&format!("name: t\non: push\njobs:\n{jobs}"), 2);
    assert!(text.contains("... 3 more jobs"), "{text}");
    assert_eq!(value["jobs"].as_array().map(Vec::len), Some(5));
}

#[test]
fn a_publisher_step_is_counted_as_never_running() {
    let (text, value) = section("name: t\non: push\njobs:\n  p:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: gh release create v1 dist/*\n", 12);
    assert!(value["publisher_steps"].as_u64().unwrap() >= 1, "{value}");
    assert!(text.contains("publisher steps never run"), "{text}");
}

#[test]
fn the_workarounds_of_a_run_are_recorded_with_the_step_and_come_back_in_the_report() {
    let held = Arc::new(Mutex::new(MemoryData::default()));
    let recorder = Recorder::new("run1", vec![Box::new(Memory(held.clone())) as Box<dyn Sink>], Vec::new(), 1);
    recorder.event("one", 3, Kind::Queued, 0);
    recorder.bind("one", 7, 3);
    recorder.workaround("one", 3, "rustc-wrapper-cache", 0);
    recorder.workaround("one", 3, "apt-from-store", 1);
    recorder.workaround("one", 3, "rustc-wrapper-cache", 0);
    // what is not an id is not recorded
    recorder.workaround("one", 3, "echo hi; rm -r /home/me", 0);
    assert_eq!(recorder.dropped(), 1);
    // the node's samples of the job make the step a step of the report
    held.lock().unwrap().data.samples.push(metrics_report::SampleRow { node: "one".to_string(), job: 7, step: Some(3), n: 1, sample: Default::default() });
    let data = held.lock().unwrap().data.clone();
    assert_eq!(data.events.iter().filter(|e| e.event.kind == Kind::Workaround).count(), 3);
    let report = metrics_report::build(&data);
    let step = report.steps.iter().find(|s| s.step == Some(3)).expect("the step");
    assert_eq!(step.workarounds, vec![("apt-from-store".to_string(), "approximate".to_string()), ("rustc-wrapper-cache".to_string(), "same".to_string())]);
    assert_eq!(step.workarounds_text(), "apt-from-store (approximate), rustc-wrapper-cache (same)");
    let rows = rows_of(&data, &report);
    assert_eq!(rows.len(), 2, "each step and workaround once");
    assert_eq!(workaround_line(&rows), "ran with 2 workarounds (1 same, 1 approximated)");
    let text = metrics_report::text(&report);
    assert!(text.contains("workarounds: apt-from-store (approximate), rustc-wrapper-cache (same)"), "{text}");
    let json = metrics_report::json(&report);
    assert_eq!(json["steps"][0]["workarounds"][1]["id"], "rustc-wrapper-cache");
}

#[test]
fn a_workaround_id_that_holds_a_secret_is_not_recorded() {
    let held = Arc::new(Mutex::new(MemoryData::default()));
    let recorder = Recorder::new("run1", vec![Box::new(Memory(held.clone())) as Box<dyn Sink>], vec!["abc-123".to_string()], 1);
    recorder.workaround("one", 1, "token-abc-123", 0);
    assert_eq!(recorder.dropped(), 1);
    assert!(held.lock().unwrap().data.events.is_empty());
}

#[test]
fn a_job_is_picked_by_its_code() {
    let row = Row { node: "one".to_string(), step: Some(1), id: "x".to_string(), keeps: "same".to_string(), job: Some(7), program: String::new() };
    let code = crate::job::label_of(7);
    assert!(is_job(&row, &code) && is_job(&row, &code.to_uppercase()) && is_job(&row, &code.replace('-', "")));
    assert!(!is_job(&row, &crate::job::label_of(8)) && !is_job(&row, "seven") && !is_job(&row, "7"));
    assert!(!is_job(&Row { job: None, ..row }, &code), "a step that never had a job is of no job");
}

#[cfg(feature = "metrics-db")]
#[test]
fn explain_reads_a_run_from_its_file_and_says_what_each_looks_for() {
    use crate::metrics_db::Db;
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-explain-{}", std::process::id())));
    let file = root.join("r1-1").join("metrics.sqlite");
    let recorder = Recorder::new("r1-1", vec![Box::new(Db::open(&file).unwrap()) as Box<dyn Sink>], Vec::new(), 1);
    recorder.workaround("one", 2, "apt-from-store", 0);
    recorder.workaround("one", 2, "x-gone-from-this-azci", 1);
    recorder.workaround("one", 4, "rustc-readonly-check", 2);
    recorder.finish();
    drop(recorder);
    let store = Store { root: root.join("store") };
    let args = |more: &[&str]| -> Vec<String> { more.iter().map(|s| s.to_string()).chain(["--runs".to_string(), root.display().to_string()]).collect() };
    let text = explain_text(&store, &args(&["r1-1"])).unwrap();
    assert!(text.starts_with("run r1-1: ran with 2 workarounds (1 same, 1 approximated)\n"), "{text}");
    assert!(text.contains("apt-from-store (same): apt-get install of packages that the tool store has"), "{text}");
    assert!(text.contains("matched because: the program is apt-get or apt, with install, every package is of the tool store or in every job"), "{text}");
    assert!(text.contains("x-gone-from-this-azci (approximate): this AzCI does not know the entry"), "{text}");
    assert!(text.contains("rustc-readonly-check (unavailable)"), "{text}");
    let json = explain_text(&store, &args(&["r1-1", "--json"])).unwrap();
    let value: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["workarounds"].as_array().map(Vec::len), Some(3));
    assert_eq!(value["line"], "ran with 2 workarounds (1 same, 1 approximated)");
    // a job that the run does not have is an error, not an empty answer
    assert!(explain_text(&store, &args(&["r1-1/9"])).unwrap_err().contains("no job"));
    assert!(explain_text(&store, &args(&["nonesuch"])).is_err());
    let _ = fs::remove_file(&file);
    let _ = fs::remove_dir_all(root.join("r1-1"));
}

#[test]
fn an_event_of_the_kind_has_a_name_that_reads_back() {
    assert_eq!(Kind::parse("workaround"), Some(Kind::Workaround));
    let line = crate::metrics::record_line(5, &crate::metrics::Record::Event(Event { t_ms: 1, kind: Kind::Workaround, value: 1, program: "apt-from-store".to_string() }));
    let (n, record) = crate::metrics::parse_line(&line).unwrap();
    assert_eq!(n, 5);
    assert!(matches!(record, crate::metrics::Record::Event(e) if e.kind == Kind::Workaround && e.program == "apt-from-store"));
}

#[test]
fn the_folder_of_entries_is_in_the_store() {
    let store = Store { root: PathBuf::from("/nowhere/azci") };
    assert_eq!(folder_of(&store), PathBuf::from("/nowhere/azci/workarounds"));
    assert_eq!(load(Some(&store)).unwrap().entries.len(), 8, "a folder that is not there adds nothing");
}

fn row(id: &str, keeps: &str, step: usize) -> Row {
    Row { node: "one".to_string(), step: Some(step), id: id.to_string(), keeps: keeps.to_string(), job: Some(7), program: String::new() }
}

#[test]
fn the_line_of_a_run_counts_each_workaround_once() {
    assert_eq!(workaround_line(&[]), "ran with no workarounds");
    assert_eq!(workaround_line(&[row("x", "approximate", 1)]), "ran with 1 workaround (approximated)");
    assert_eq!(workaround_line(&[row("x", "same", 1), row("x", "same", 2)]), "ran with 1 workaround (same)");
    let rows = [row("b", "approximate", 1), row("a", "same", 1), row("a", "same", 2), row("c", "same", 3), row("d", "unknown", 3)];
    assert_eq!(workaround_line(&rows), "ran with 3 workarounds (2 same, 1 approximated)", "a row of another kind is not a workaround of the line");
}
