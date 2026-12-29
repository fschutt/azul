//! The `codegen` command around the steps: the files that describe a finished run, a second run that leaves the files and their
//! modification times alone, the folder that is up to date, and the files an earlier run left.

use std::fs;
use std::time::{Duration, Instant, SystemTime};

use super::*;
use crate::codegen::v2::inputs::BinaryId;
use crate::codegen::v2::outputs::read_outputs;
use crate::codegen::v2::steps::Step;

fn api() -> ApiData {
    ApiData::from_str(include_str!("../../../../api.json")).expect("api.json parses")
}

fn two_files() -> Vec<Step> {
    vec![
        Step::new(Some("[test] one"), "one", 1, |_, w| w.write_text("one.txt", "abc")),
        Step::new(Some("[test] two"), "two", 1, |_, w| w.write_text("nested/two.txt", "def")),
    ]
}

fn log_with_binary(root: &Path, binary: &str) -> InputLog {
    let mut inputs = InputLog::new(root);
    inputs.use_binary(BinaryId { name: String::from("azul-doc"), bytes: 1, sha256_of_parts: binary.to_string() });
    fs::write(root.join("api.json"), "abc").expect("an input");
    inputs.read(&root.join("api.json")).expect("read");
    inputs
}

#[test]
fn a_full_run_leaves_the_files_their_list_the_inputs_and_last_the_key() {
    let root = tempfile::tempdir().expect("a temporary project");
    let dir = root.path().join("target/codegen");
    fs::create_dir_all(&dir).expect("the folder");
    fs::write(dir.join("left-over.txt"), "from an earlier run").expect("a leftover");
    let inputs = log_with_binary(root.path(), "beef");

    let outcome = execute(&api(), &two_files(), None, &dir, &CodegenOptions::default(), &inputs, Instant::now()).expect("the run");

    let key = outcome.key.clone().expect("a full run has a key");
    assert_eq!(key, inputs.key("all").expect("key"));
    assert_eq!(fs::read_to_string(dir.join(KEY_FILE)).expect("key file"), format!("{key}\n"));
    let paths: Vec<&str> = outcome.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["nested/two.txt", "one.txt"], "the list is in the order of the paths");
    assert!(!dir.join("left-over.txt").exists(), "what an earlier run left is removed");

    let (listed_key, listed) = read_outputs(&dir).expect("outputs.json");
    assert_eq!((listed_key, listed), (key.clone(), outcome.files.clone()));
    let inputs_json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(dir.join(INPUTS_FILE)).expect("inputs.json")).expect("JSON");
    assert_eq!(inputs_json["key"], key.as_str());
    assert_eq!(inputs_json["inputs"][0]["path"], "api.json");
    assert!(is_up_to_date(&dir, &key).is_some());
}

#[test]
fn a_second_run_with_the_same_inputs_writes_nothing_and_the_modification_time_of_every_file_stays() {
    let root = tempfile::tempdir().expect("a temporary project");
    let dir = root.path().join("target/codegen");
    let inputs = log_with_binary(root.path(), "beef");
    let options = CodegenOptions::default();
    let api = api();

    execute(&api, &two_files(), None, &dir, &options, &inputs, Instant::now()).expect("the first run");
    let long_ago = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    for rel in ["one.txt", "nested/two.txt", OUTPUTS_FILE, INPUTS_FILE] {
        fs::OpenOptions::new().write(true).open(dir.join(rel)).expect("opens").set_modified(long_ago).expect("time");
    }
    let key_before = fs::read_to_string(dir.join(KEY_FILE)).expect("the key of the first run");

    let second = execute(&api, &two_files(), None, &dir, &options, &inputs, Instant::now()).expect("the second run");
    assert_eq!(second.changed, 0, "no file differs");
    for rel in ["one.txt", "nested/two.txt", OUTPUTS_FILE, INPUTS_FILE] {
        assert_eq!(fs::metadata(dir.join(rel)).expect("metadata").modified().expect("mtime"), long_ago, "{rel} was written again");
    }
    // the key file is taken away when a run starts and written when it ends, so its time moves while its content stays
    assert_eq!(fs::read_to_string(dir.join(KEY_FILE)).expect("the key of the second run"), key_before);
}

#[test]
fn a_run_that_stops_on_a_failing_step_leaves_no_key() {
    let root = tempfile::tempdir().expect("a temporary project");
    let dir = root.path().join("target/codegen");
    let inputs = log_with_binary(root.path(), "beef");
    let options = CodegenOptions::default();
    let api = api();
    execute(&api, &two_files(), None, &dir, &options, &inputs, Instant::now()).expect("the first run");
    assert!(dir.join(KEY_FILE).is_file());

    let failing = vec![Step::new(None, "broken", 1, |_, _| anyhow::bail!("broken"))];
    assert!(execute(&api, &failing, None, &dir, &options, &inputs, Instant::now()).is_err());
    assert!(!dir.join(KEY_FILE).exists(), "a folder of a run that did not finish is not up to date");
}

#[test]
fn the_rust_group_says_which_api_it_is_from_and_removes_nothing_but_the_key_of_a_full_run() {
    let root = tempfile::tempdir().expect("a temporary project");
    let dir = root.path().join("shared");
    fs::create_dir_all(&dir).expect("the folder");
    fs::write(dir.join("keep.txt"), "kept").expect("a file");
    fs::write(dir.join(KEY_FILE), "the key of a full run").expect("a key");
    let inputs = log_with_binary(root.path(), "beef");
    let options = CodegenOptions { rust_only: true, ..CodegenOptions::default() };

    let outcome = execute(&api(), &two_files(), None, &dir, &options, &inputs, Instant::now()).expect("the run");
    assert_eq!(outcome.key, None);
    assert!(dir.join("keep.txt").is_file());
    for control in [KEY_FILE, OUTPUTS_FILE] {
        assert!(!dir.join(control).exists(), "{control}");
    }
    let list = fs::read_to_string(dir.join(INPUTS_FILE)).expect("inputs.json");
    assert!(list.contains(&crate::codegen::v2::inputs::sha256_hex(b"abc")), "{list}");
}

#[test]
fn force_is_the_only_thing_that_runs_a_folder_that_holds_the_output_of_its_key() {
    let root = tempfile::tempdir().expect("a temporary project");
    let dir = root.path().join("target/codegen");
    let inputs = log_with_binary(root.path(), "beef");
    let outcome =
        execute(&api(), &two_files(), None, &dir, &CodegenOptions::default(), &inputs, Instant::now()).expect("the run");
    let key = outcome.key.expect("a key");

    assert!(finds_its_output(&CodegenOptions::default(), &dir, &key).is_some());
    assert!(finds_its_output(&CodegenOptions { force: true, ..CodegenOptions::default() }, &dir, &key).is_none());
    assert!(finds_its_output(&CodegenOptions::default(), &dir, &"0".repeat(64)).is_none(), "another key");
}

#[test]
fn the_command_finishes_at_once_when_the_folder_holds_the_output_of_its_key() {
    let root = tempfile::tempdir().expect("a temporary project");
    fs::write(root.path().join("api.json"), "not even JSON: a folder that is up to date never parses it").expect("api.json");
    let exe = root.path().join("azul-doc");
    fs::write(&exe, "a binary").expect("a binary");
    let dir = root.path().join("target/codegen");
    fs::create_dir_all(&dir).expect("the folder");

    // the folder as a finished run leaves it, for the key this very command computes
    let mut inputs = InputLog::new(root.path());
    inputs.fingerprint_binary_at(&exe).expect("hashed");
    inputs.read(&root.path().join("api.json")).expect("read");
    let key = inputs.key("all").expect("key");
    fs::write(dir.join("azul.h"), "abc").expect("an output");
    let files = vec![OutputFile {
        path: String::from("azul.h"),
        bytes: 3,
        sha256: crate::codegen::v2::inputs::sha256_hex(b"abc"),
    }];
    fs::write(dir.join(OUTPUTS_FILE), outputs_json(&key, &files).expect("list")).expect("outputs.json");
    fs::write(dir.join(INPUTS_FILE), inputs.inputs_json("all").expect("inputs")).expect("inputs.json");
    fs::write(dir.join(KEY_FILE), format!("{key}\n")).expect("key");

    let outcome = run_command_as(root.path(), &root.path().join("api.json"), &["all"], &exe).expect("the command");
    assert!(outcome.up_to_date);
    assert_eq!(outcome.key.as_deref(), Some(key.as_str()));
    assert_eq!(outcome.files, files);
    assert_eq!(outcome.inputs.len(), 1);

    // the binary is part of the key: another binary does not find the output (and then parses the file, which is not JSON)
    fs::write(&exe, "another binary").expect("another binary");
    assert!(run_command_as(root.path(), &root.path().join("api.json"), &["all"], &exe).is_err());
}

#[test]
fn the_arguments_and_the_folder_are_checked_before_api_json_is_read() {
    let root = tempfile::tempdir().expect("a temporary project");
    let missing = root.path().join("api.json");
    let message = run_command_as(root.path(), &missing, &["--only", "java"], &root.path().join("x")).expect_err("a wrong group");
    assert!(message.to_string().contains("not `java`"), "{message}");

    let named = root.path().join("mine");
    fs::create_dir_all(&named).expect("the folder");
    fs::write(named.join("notes.txt"), "mine").expect("a file");
    let refusal = run_command_as(root.path(), &missing, &["--out", named.to_str().expect("utf-8")], &root.path().join("x"))
        .expect_err("a folder with a file in it");
    assert!(refusal.to_string().contains("is not empty"), "{refusal}");
}
