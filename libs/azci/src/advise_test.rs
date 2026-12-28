use std::path::Path;

use super::*;
use crate::scratch::Scratch;
use crate::{clock::now_ms, workflow::Options};

fn found(text: &str) -> Vec<Finding> {
    let workflow = workflow::read(text, "ci.yml", &Options::default()).unwrap();
    advise_workflow(text, "ci.yml", &workflow)
}

fn rule<'a>(findings: &'a [Finding], name: &str) -> Option<&'a Finding> {
    findings.iter().find(|f| f.rule == name)
}

fn scratch(name: &str) -> Scratch {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/azci-tests").join(format!("advise-{name}-{}-{}", std::process::id(), now_ms()));
    fs::create_dir_all(&root).unwrap();
    Scratch::new(root)
}

const SLOPPY: &str = "name: ci
on:
  push:
  pull_request:
jobs:
  build:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 0
      - run: cargo build
      - run: curl -sSf https://sh.rustup.rs | sh
  test:
    runs-on: ubuntu-22.04
    timeout-minutes: 30
    steps:
      - uses: actions/checkout@3df4ab11eba7bda6032a0b82a6bb43b11571feac
      - uses: Swatinem/rust-cache@v2
      - run: cargo test
";

#[test]
fn a_sloppy_workflow_gets_the_findings_of_its_rules() {
    let findings = found(SLOPPY);
    assert_eq!(rule(&findings, "no-timeout").unwrap().places, ["build"]);
    assert_eq!(rule(&findings, "no-timeout").unwrap().line, 6);
    assert!(rule(&findings, "no-concurrency").is_some());
    assert_eq!(rule(&findings, "deep-checkout").unwrap().places, ["build"]);
    assert_eq!(rule(&findings, "no-cache").unwrap().places, ["build"]);
    assert_eq!(rule(&findings, "incremental-on").unwrap().places, ["build", "test"]);
    assert_eq!(rule(&findings, "debuginfo-on").unwrap().places, ["build", "test"]);
    assert_eq!(rule(&findings, "unpinned-action").unwrap().places, ["Swatinem/rust-cache@v2", "actions/checkout@v4"]);
    let piped = rule(&findings, "pipe-to-shell").unwrap();
    assert_eq!(piped.line, 13);
    assert_eq!(piped.places.len(), 1);
    assert!(rule(&findings, "same-build").is_none());
    assert!(rule(&findings, "apt-update-repeated").is_none());
}

#[test]
fn every_finding_names_a_rule_of_the_list_and_says_what_to_change() {
    let names: Vec<&str> = RULES.iter().map(|(name, _)| *name).collect();
    for finding in found(SLOPPY) {
        assert!(names.contains(&finding.rule), "{}", finding.rule);
        assert!(!finding.says.is_empty() && !finding.fix.is_empty(), "{}", finding.rule);
        assert!(finding.text().contains("change: "), "{}", finding.rule);
    }
    let mut sorted = names.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), RULES.len());
}

/// Written with `${{ }}`, a title such as `"; make-a-file; "` is a part of the script. As a variable it stays text.
#[test]
fn text_of_an_event_pasted_into_a_script_is_named_with_its_line_and_the_safe_form() {
    let text = "on: issues
jobs:
  greet:
    runs-on: ubuntu-22.04
    steps:
      - env:
          TITLE: ${{ github.event.issue.title }}
        run: echo \"$TITLE\"
      - run: |
          echo ${{ github.event.issue.number }}
          echo \"${{ github.event.issue.title }}\"
      - run: git switch ${{ github.head_ref }}
      - uses: actions/github-script@3df4ab11eba7bda6032a0b82a6bb43b11571feac
        with:
          script: console.log('${{ github.event['comment'].body }}')
";
    let findings = found(text);
    let pasted = rule(&findings, "text-in-script").unwrap();
    assert_eq!(pasted.line, 11);
    let places = ["line 11: ${{ github.event.issue.title }}", "line 12: ${{ github.head_ref }}", "line 15: ${{ github.event['comment'].body }}"];
    assert_eq!(pasted.places, places);
    assert!(pasted.fix.contains("env: { TITLE: \"${{ github.event.issue.title }}\" }"), "{}", pasted.fix);
    assert!(pasted.fix.contains("\"$TITLE\""), "{}", pasted.fix);
}

#[test]
fn a_value_in_env_and_a_number_of_the_event_are_no_finding() {
    let text = "on: issues
jobs:
  greet:
    runs-on: ubuntu-22.04
    steps:
      - env: { TITLE: \"${{ github.event.issue.title }}\" }
        run: echo \"$TITLE\" ${{ github.event.issue.number }} ${{ github.sha }} ${{ matrix.os }}
";
    assert!(rule(&found(text), "text-in-script").is_none());
}

#[test]
fn a_tidy_workflow_has_no_finding() {
    let text = "on:
  push:
concurrency:
  group: ci
  cancel-in-progress: true
env:
  CARGO_INCREMENTAL: 0
  CARGO_PROFILE_DEV_DEBUG: 0
jobs:
  test:
    runs-on: ubuntu-22.04
    timeout-minutes: 30
    steps:
      - uses: actions/checkout@3df4ab11eba7bda6032a0b82a6bb43b11571feac
      - uses: Swatinem/rust-cache@3df4ab11eba7bda6032a0b82a6bb43b11571feac
      - run: cargo test
";
    let findings = found(text);
    assert!(findings.is_empty(), "{findings:?}");
}

#[test]
fn a_variable_set_in_front_of_the_command_counts() {
    let text = "on:
  schedule:
jobs:
  build:
    runs-on: ubuntu-22.04
    timeout-minutes: 10
    steps:
      - uses: actions/cache@v4
      - run: CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 cargo build
";
    let findings = found(text);
    assert!(rule(&findings, "incremental-on").is_none(), "{findings:?}");
    assert!(rule(&findings, "debuginfo-on").is_none(), "{findings:?}");
    assert!(rule(&findings, "no-cache").is_none(), "{findings:?}");
    // a schedule is not a push: nothing to cancel
    assert!(rule(&findings, "no-concurrency").is_none());
}

#[test]
fn a_release_build_has_its_debug_info_off_already() {
    let text = "on: push
jobs:
  build:
    runs-on: ubuntu-22.04
    timeout-minutes: 10
    steps:
      - run: cargo build --release
";
    assert!(rule(&found(text), "debuginfo-on").is_none());
}

#[test]
fn history_that_a_script_reads_keeps_the_deep_checkout() {
    let text = "on: push
jobs:
  release:
    runs-on: ubuntu-22.04
    timeout-minutes: 10
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 0
      - run: git describe --tags
";
    assert!(rule(&found(text), "deep-checkout").is_none());
}

#[test]
fn the_same_build_in_three_jobs_is_one_finding_and_in_two_is_none() {
    let job = |name: &str| format!("  {name}:\n    runs-on: ubuntu-22.04\n    timeout-minutes: 5\n    steps:\n      - run: cargo build -p x\n");
    let two = format!("on: push\njobs:\n{}{}", job("a"), job("b"));
    assert!(rule(&found(&two), "same-build").is_none());
    let three = format!("on: push\njobs:\n{}{}{}", job("a"), job("b"), job("c"));
    let findings = found(&three);
    let same = rule(&findings, "same-build").unwrap();
    assert_eq!(same.places, ["a", "b", "c"]);
    assert!(same.says.contains("cargo build -p x") && same.says.contains("3 jobs"), "{}", same.says);
}

#[test]
fn apt_get_update_in_two_jobs_is_one_finding() {
    let job = |name: &str| format!("  {name}:\n    runs-on: ubuntu-22.04\n    timeout-minutes: 5\n    steps:\n      - run: sudo apt-get update && sudo apt-get install -y jq\n");
    let one = format!("on: push\njobs:\n{}", job("a"));
    assert!(rule(&found(&one), "apt-update-repeated").is_none());
    let two = format!("on: push\njobs:\n{}{}", job("a"), job("b"));
    assert_eq!(rule(&found(&two), "apt-update-repeated").unwrap().places, ["a", "b"]);
}

#[test]
fn a_matrix_is_one_job_and_a_local_action_is_not_unpinned() {
    let text = "on: push
jobs:
  test:
    runs-on: ${{ matrix.os }}
    timeout-minutes: 10
    strategy:
      matrix:
        os: [ubuntu-22.04, macos-15]
    steps:
      - uses: ./.github/actions/setup
      - run: echo hello
";
    let findings = found(text);
    assert!(rule(&findings, "unpinned-action").is_none(), "{findings:?}");
    assert!(rule(&findings, "no-timeout").is_none());
}

#[test]
fn a_line_that_pipes_a_download_into_a_shell_is_found_and_other_pipes_are_not() {
    for yes in [
        "curl -sSf https://sh.rustup.rs | sh",
        "curl -fsSL https://x.example/install | sudo bash",
        "wget -qO- https://x.example/i.sh | bash -s -- -y",
        "  curl https://x.example | /bin/sh",
    ] {
        assert!(pipes_to_shell(yes), "{yes}");
    }
    for no in [
        "curl -sSf https://x.example -o file && sh file",
        "cat file | sh",
        "curl https://x.example | jq .name",
        "# curl https://x.example | sh",
        "echo curl | grep sh",
    ] {
        assert!(!pipes_to_shell(no), "{no}");
    }
}

#[test]
fn the_real_workflow_of_the_tests_gets_only_findings_of_the_list() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/rust.yml.master");
    let root = file.parent().unwrap().to_path_buf();
    let report = advise_paths(&[file]);
    assert_eq!(report.workflows, 1, "{:?}", report.notes);
    let names: Vec<&str> = RULES.iter().map(|(name, _)| *name).collect();
    for finding in &report.findings {
        assert!(names.contains(&finding.rule), "{}", finding.rule);
    }
    assert!(root.is_dir());
}

#[test]
fn a_manifest_is_read_with_its_library_types_and_its_dependencies() {
    let text = "[package]
name = \"printpdf\"
version = \"0.1.0\"

[lib]
crate-type = [\"cdylib\", \"rlib\"]

[dependencies]
serde = \"1\"
renamed = { package = \"azul-dll\", path = \"../dll\" }

[target.'cfg(unix)'.dependencies]
libc = \"0.2\"

[dev-dependencies]
tempfile = \"3\"
";
    let manifest = read_manifest(text, "printpdf/Cargo.toml").unwrap();
    assert_eq!(manifest.package.as_deref(), Some("printpdf"));
    assert_eq!(manifest.crate_types, ["cdylib", "rlib"]);
    let depends: Vec<&str> = manifest.depends.iter().map(String::as_str).collect();
    assert_eq!(depends, ["azul-dll", "libc", "serde", "tempfile"]);
    assert!(read_manifest("[package\nname", "bad/Cargo.toml").unwrap_err().contains("bad/Cargo.toml"));
}

fn manifest(file: &str, package: &str, types: &[&str], depends: &[&str]) -> Manifest {
    Manifest {
        file: file.to_string(),
        package: Some(package.to_string()),
        crate_types: types.iter().map(|t| t.to_string()).collect(),
        depends: depends.iter().map(|d| d.to_string()).collect(),
    }
}

#[test]
fn a_library_that_links_next_to_its_rlib_and_has_a_dependent_is_a_finding() {
    let manifests = [
        manifest("printpdf/Cargo.toml", "printpdf", &["cdylib", "rlib"], &[]),
        manifest("dll/Cargo.toml", "azul-dll", &[], &["printpdf"]),
    ];
    let findings = advise_manifests(&manifests);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].rule, "cdylib-next-to-rlib");
    assert_eq!(findings[0].file, "printpdf/Cargo.toml");
    assert_eq!(findings[0].places, ["azul-dll"]);
    assert!(findings[0].says.contains("cdylib") && findings[0].fix.contains("--timings"), "{:?}", findings[0]);
}

#[test]
fn a_library_without_a_dependent_or_without_an_rlib_is_not() {
    assert!(advise_manifests(&[manifest("a/Cargo.toml", "a", &["cdylib", "rlib"], &[])]).is_empty());
    let only_linked = [manifest("a/Cargo.toml", "a", &["cdylib"], &[]), manifest("b/Cargo.toml", "b", &[], &["a"])];
    assert!(advise_manifests(&only_linked).is_empty());
    let plain = [manifest("a/Cargo.toml", "a", &["rlib"], &[]), manifest("b/Cargo.toml", "b", &[], &["a"])];
    assert!(advise_manifests(&plain).is_empty());
}

#[test]
fn a_folder_is_searched_for_workflows_and_manifests_and_target_is_left_alone() {
    let root = scratch("folder");
    fs::create_dir_all(root.join(".github/workflows")).unwrap();
    fs::create_dir_all(root.join("lib")).unwrap();
    fs::create_dir_all(root.join("app")).unwrap();
    fs::create_dir_all(root.join("target/debug")).unwrap();
    fs::write(root.join(".github/workflows/ci.yml"), SLOPPY).unwrap();
    fs::write(root.join("lib/Cargo.toml"), "[package]\nname = \"lib\"\n[lib]\ncrate-type = [\"cdylib\", \"rlib\"]\n").unwrap();
    fs::write(root.join("app/Cargo.toml"), "[package]\nname = \"app\"\n[dependencies]\nlib = { path = \"../lib\" }\n").unwrap();
    fs::write(root.join("target/debug/Cargo.toml"), "[package]\nname = \"left-alone\"\n").unwrap();
    let report = advise_paths(&[root.clone()]);
    assert_eq!((report.workflows, report.manifests), (1, 2), "{:?}", report.notes);
    assert!(report.findings.iter().any(|f| f.rule == "cdylib-next-to-rlib" && f.file == "lib/Cargo.toml"));
    assert!(report.findings.iter().any(|f| f.rule == "no-timeout" && f.file == ".github/workflows/ci.yml"));
    let text = report.text();
    assert!(text.starts_with("advise: 1 workflow file, 2 manifests, "), "{text}");
    assert!(text.contains("not measurements") && text.contains("edits no file"), "{text}");
    let json = report.json();
    assert_eq!(json["workflows"], 1);
    assert_eq!(json["findings"].as_array().unwrap().len(), report.findings.len());
}

#[test]
fn a_file_that_is_no_workflow_is_a_note_and_a_missing_file_too() {
    let root = scratch("broken");
    fs::write(root.join("bad.yml"), "jobs: [not, a, map\n").unwrap();
    let report = advise_paths(&[root.join("bad.yml"), root.join("missing.yml")]);
    assert_eq!(report.workflows, 0);
    assert_eq!(report.notes.len(), 2, "{:?}", report.notes);
    assert!(report.notes[0].contains("bad.yml") && report.notes[1].contains("missing.yml"), "{:?}", report.notes);
}

#[test]
fn a_list_of_places_is_cut_after_six() {
    let finding = Finding::new("no-timeout", "ci.yml", 3, (1..=9).map(|n| format!("job{n}")).collect(), "have no timeout-minutes".to_string(), "add it".to_string());
    let text = finding.text();
    assert!(text.contains("job6 and 3 more"), "{text}");
    assert!(!text.contains("job7"), "{text}");
    assert!(text.starts_with("ci.yml:3  no-timeout  "), "{text}");
}

#[test]
fn the_command_refuses_an_unknown_option_and_a_folder_with_nothing() {
    assert!(command(&["--nope".to_string()]).unwrap_err().contains("unknown option"));
    let empty = scratch("empty");
    assert!(command(&[empty.display().to_string()]).unwrap_err().contains("no workflow file and no Cargo.toml"));
    assert_eq!(command(&["--rules".to_string()]), Ok(0));
}
