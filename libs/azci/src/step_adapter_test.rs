use std::fs;

use super::*;
use crate::scratch::Scratch;
use crate::step_plan::Scope;

fn folder(name: &str) -> Scratch {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-step-adapter-{name}"));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    Scratch::new(path)
}

fn spec() -> StepSpec {
    StepSpec { name: "codegen".to_string(), deps: vec!["api.json".to_string()], outputs: vec!["out".to_string()], bust: String::new(), volatile: Vec::new(), max_bytes: 1 << 30 }
}

fn run_in(root: &Path) -> Run {
    Run { root: root.to_path_buf(), scope: Scope::Push, repo: "o/r".to_string(), of_ref: String::new(), platform: "linux-x86_64-test".to_string(), busted: Vec::new(), secrets: Vec::new(), now_s: 1000 }
}

#[test]
fn outputs_saved_by_one_run_come_back_in_a_run_with_the_same_files() {
    let base = folder("roundtrip");
    let (cache, work, key) = (base.join("cache"), base.join("work"), base.join("node.key"));
    fs::create_dir_all(&work).unwrap();
    fs::write(work.join("api.json"), "one").unwrap();
    cache_trust::create_node_key(&key).unwrap();
    let run = run_in(&work);

    // the first run misses, the step writes its output, and the save keeps it
    let mut first = Adapter::open(Ok(Worker::locked()), &cache, Some(&key), Vec::new()).unwrap();
    let got = first.restore(&spec(), &run, &base.join("into1"));
    assert!(!got.hit, "{}", got.line);
    fs::create_dir_all(work.join("out")).unwrap();
    fs::write(work.join("out/x.txt"), "made").unwrap();
    let (saved, line) = first.save("codegen", &run).unwrap();
    assert!(saved, "{line}");

    // another process with the same files hits, and the output is below `into`
    let mut second = Adapter::open(Ok(Worker::locked()), &cache, Some(&key), Vec::new()).unwrap();
    let (would, said) = second.would_restore(&spec(), &run);
    assert!(would, "{said}");
    let got = second.restore(&spec(), &run, &base.join("into2"));
    assert!(got.hit, "{}", got.line);
    assert_eq!(fs::read_to_string(base.join("into2/out/x.txt")).unwrap(), "made");

    // a changed dep is a miss with a reason, and so is a busted name
    fs::write(work.join("api.json"), "two").unwrap();
    let got = second.restore(&spec(), &run, &base.join("into3"));
    assert!(!got.hit && !got.reason.is_empty(), "{}", got.line);
    fs::write(work.join("api.json"), "one").unwrap();
    let mut busted = run_in(&work);
    busted.busted = vec!["codegen".to_string()];
    let got = second.restore(&spec(), &busted, &base.join("into4"));
    assert!(!got.hit, "{}", got.line);
}

#[test]
fn a_keyless_machine_reads_the_entries_and_declines_to_save() {
    let base = folder("keyless");
    let (cache, work) = (base.join("cache"), base.join("work"));
    fs::create_dir_all(&work).unwrap();
    fs::write(work.join("api.json"), "one").unwrap();
    let run = run_in(&work);
    let mut adapter = Adapter::open(Ok(Worker::locked()), &cache, None, Vec::new()).unwrap();
    let got = adapter.restore(&spec(), &run, &base.join("into"));
    assert!(!got.hit);
    fs::create_dir_all(work.join("out")).unwrap();
    fs::write(work.join("out/x.txt"), "made").unwrap();
    let (saved, line) = adapter.save("codegen", &run).unwrap();
    assert!(!saved);
    assert!(line.contains("cache signing key"), "{line}");
}

#[test]
fn a_save_reads_the_record_of_a_restore_of_this_job() {
    let base = folder("other-job");
    let mut adapter = Adapter::open(Ok(Worker::locked()), &base.join("cache"), None, Vec::new()).unwrap();
    let why = adapter.save("codegen", &run_in(&base)).unwrap_err();
    assert!(why.contains("belongs to another job"), "{why}");
}
