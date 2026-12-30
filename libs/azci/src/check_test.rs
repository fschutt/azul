use std::path::{Path, PathBuf};

use azlin_secrets::Transport;

use super::*;
use crate::scratch::Scratch;
use crate::workflow::{self, Options};

fn sample() -> Catalogue {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/tools.json.sample");
    Catalogue::from_manifest(&fs::read_to_string(file).unwrap(), "tools.json").unwrap()
}

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn with_root(text: &str, root: Option<&Path>) -> Report {
    let options = Options { root: root.map(Path::to_path_buf), ..Options::default() };
    let workflow = workflow::read(text, "t.yml", &options).unwrap();
    check(&workflow, &sample(), root)
}

fn of(steps: &str) -> Report {
    with_root(&format!("jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n{steps}"), None)
}

fn finding<'a>(report: &'a Report, what: &str) -> &'a Finding {
    report
        .findings
        .iter()
        .find(|f| f.what == what)
        .unwrap_or_else(|| panic!("no finding for {what}: {:?}", report.findings))
}

/// A checkout made for one test, in the target folder of the build.
fn scripts(name: &str, files: &[(&str, &str)]) -> Scratch {
    let root = Scratch::new(checkout().join(format!("target/azci-check-{name}-{}", std::process::id())));
    for (file, text) in files {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    root
}

#[test]
fn programs_with_a_tool_are_ok() {
    let report = of("      - run: cargo build && sort x | tee y\n      - run: git status\n");
    assert_eq!(report.jobs["a"], Verdict::Ok);
    assert_eq!(finding(&report, "cargo").verdict, Verdict::Ok);
    assert_eq!(finding(&report, "sort").note, "coreutils 1.0.27");
    assert_eq!(report.exit_code(), 0);
}

#[test]
fn a_program_without_a_tool_is_missing_and_the_exit_code_is_3() {
    let report = of("      - run: sudo apt-get install -y libssl-dev\n      - run: gh pr list\n");
    assert_eq!(report.jobs["a"], Verdict::Missing);
    assert_eq!(report.exit_code(), 3);
    assert!(finding(&report, "apt-get").note.contains("no apt in WASM"));
    // the manifest says why gh does not build
    assert!(finding(&report, "gh").note.contains("Does not build for WASI"));
}

#[test]
fn luajit_and_gpg_are_provided_for_the_calls_their_tools_take_and_missing_for_other_calls() {
    let manifest = r#"{"tools": [{"name": "luajit-syntax", "version": "0.1.0", "get": "build"}, {"name": "gpg-sign", "version": "0.2.0", "get": "build"}]}"#;
    let catalogue = Catalogue::from_manifest(manifest, "tools.json").unwrap();
    let judged = |call: &str| -> (Verdict, String, Verdict) {
        let text = format!("jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: {call}\n");
        let workflow = workflow::read(&text, "t.yml", &Options::default()).unwrap();
        let report = check(&workflow, &catalogue, None);
        let program = call.split_whitespace().next().unwrap();
        let found = finding(&report, program);
        (found.verdict, found.note.clone(), report.jobs["a"])
    };
    for call in [
        "luajit -bl x.lua",
        "luajit -bl x.lua out.bc",
        "luajit -v",
        "gpg --batch --import",
        "gpg --batch --yes --armor --detach-sign -o out.asc file",
        "gpg --batch --yes --armor -b --homedir keys -o out.asc file",
        "gpg2 --batch --yes --clearsign --local-user ABCD -o out.asc file",
        "gpg --batch --armor --export",
    ] {
        let (verdict, note, job) = judged(call);
        assert_eq!((verdict, job), (Verdict::Ok, Verdict::Ok), "{call}: {note}");
        assert!(note.starts_with("luajit-syntax 0.1.0") || note.starts_with("gpg-sign 0.2.0"), "{call}: {note}");
    }
    let luajit = "luajit runs here only as `luajit -bl FILE`";
    let gpg = "gpg runs here only as the tool gpg-sign takes it: one verb of --import, --detach-sign, --clearsign, --export, with the options --batch, --yes, --armor, --homedir DIR, --local-user KEY, -o OUT";
    for (call, note) in [
        ("luajit x.lua", luajit),
        ("luajit -b x.lua out.bc", luajit),
        ("luajit -bl", luajit),
        ("luajit -bl a b c", luajit),
        ("gpg --batch --list-keys", gpg),
        ("gpg --batch --yes --armor", gpg),
        ("gpg --import --export", gpg),
        ("gpg --batch --export -o", gpg),
        ("gpg2 --verify out.asc file", gpg),
        ("gpg --batch --yes --sign file", gpg),
    ] {
        assert_eq!(judged(call), (Verdict::Missing, note.to_string(), Verdict::Missing), "{call}");
    }
}

#[test]
fn the_steps_that_install_and_build_gems_run_in_wasm() {
    let report = of("      - run: ruby -v\n      - run: gem install azul --source https://rubygems.example/\n      - run: gem build azul.gemspec\n");
    assert_eq!(report.steps_wasm["a"].iter().map(|s| s.wasm).collect::<Vec<_>>(), [Wasm::Yes; 3], "{:?}", report.findings);
}

#[test]
fn a_program_nobody_knows_is_missing() {
    let report = of("      - run: frobnicate --now\n");
    assert_eq!(finding(&report, "frobnicate").verdict, Verdict::Missing);
    assert_eq!(finding(&report, "frobnicate").note, "no tool provides it");
}

#[test]
fn a_program_that_a_known_tool_stands_for_names_the_tool() {
    // `sed` is a tool of the usual list; a list without it says so
    let catalogue = Catalogue::from_manifest("{\"tools\": [{\"name\": \"cargo\", \"get\": \"build\"}]}", "m").unwrap();
    let options = Options::default();
    let workflow = workflow::read(
        "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: sed -i x y\n",
        "t.yml",
        &options,
    )
    .unwrap();
    let report = check(&workflow, &catalogue, None);
    assert_eq!(finding(&report, "sed").note, "tool sed is not in the list");
}

#[test]
fn a_native_program_and_a_mac_job_are_native() {
    let report = with_root(
        "jobs:\n  m:\n    runs-on: macos-15\n    steps:\n      - run: codesign -s - x\n      - run: brew install y\n",
        None,
    );
    assert_eq!(report.jobs["m"], Verdict::Native);
    assert_eq!(finding(&report, "codesign").verdict, Verdict::Native);
    assert_eq!(finding(&report, "runs-on macos-15").verdict, Verdict::Native);
    assert_eq!(report.exit_code(), 0);
}

#[test]
fn a_windows_job_is_missing() {
    let report = with_root(
        "jobs:\n  w:\n    runs-on: windows-2022\n    steps:\n      - run: cargo build\n",
        None,
    );
    assert_eq!(report.jobs["w"], Verdict::Missing);
    assert!(finding(&report, "runs-on windows-2022").note.contains("no Windows node"));
}

#[test]
fn a_container_and_a_made_up_runner_are_not_ok() {
    let report = with_root(
        "jobs:\n  c:\n    runs-on: ubuntu-22.04\n    container: mssql/server\n    steps: []\n  d:\n    runs-on: ${{ github.event.inputs.r }}\n    steps: []\n  r:\n    uses: ./.github/workflows/x.yml\n",
        None,
    );
    assert_eq!(report.jobs["c"], Verdict::Missing);
    assert_eq!(report.jobs["d"], Verdict::Unsure);
    assert_eq!(report.jobs["r"], Verdict::Unsure);
}

#[test]
fn a_program_made_up_at_run_time_is_unsure_and_never_ok() {
    let report = of("      - run: $BUILD_CMD --go\n      - run: eval \"$X\"\n");
    assert_eq!(report.jobs["a"], Verdict::Unsure);
    assert_eq!(report.exit_code(), 0);
    let unsure = finding(&report, "$BUILD_CMD");
    assert_eq!(unsure.verdict, Verdict::Unsure);
    assert_eq!(unsure.step, Some(0));
}

#[test]
fn a_patched_tool_is_patched() {
    let report = of("      - run: wasmer run x.wasm\n");
    assert_eq!(report.jobs["a"], Verdict::Patched);
    assert_eq!(finding(&report, "wasmer").note, "wasmer has 5 patches");
}

#[test]
fn the_worst_finding_is_the_one_of_the_job() {
    let report = of("      - run: wasmer x\n      - run: $X\n      - run: brew x\n      - run: apt-get x\n");
    assert_eq!(report.jobs["a"], Verdict::Missing);
    assert!(Verdict::Ok < Verdict::Patched);
    assert!(Verdict::Patched < Verdict::Unsure);
    assert!(Verdict::Unsure < Verdict::Native);
    assert!(Verdict::Native < Verdict::Missing);
}

#[test]
fn a_step_that_cannot_run_is_not_checked() {
    let report = with_root(
        "jobs:\n  a:\n    runs-on: ${{ matrix.os }}\n    strategy:\n      matrix:\n        os: [ubuntu-22.04]\n    steps:\n      - run: apt-get x\n        if: matrix.os == 'macos-15'\n      - run: sort y\n",
        None,
    );
    assert_eq!(report.jobs["a"], Verdict::Ok);
    assert!(report.findings.iter().all(|f| f.what != "apt-get"));
}

#[test]
fn cargo_subcommands_ask_for_what_they_need() {
    let report = of(
        "      - run: cargo fmt --check\n      - run: cargo clippy\n      - run: cargo deny check\n      - run: cargo +nightly miri test\n      - run: cargo test\n",
    );
    // both come with the tool rustc
    assert_eq!(finding(&report, "rustfmt").verdict, Verdict::Ok);
    assert_eq!(finding(&report, "clippy-driver").verdict, Verdict::Ok);
    assert_eq!(finding(&report, "cargo-deny").verdict, Verdict::Missing);
    let miri = finding(&report, "cargo-miri");
    assert_eq!(miri.verdict, Verdict::Missing);
    assert!(miri.note.contains("Rust toolchain"), "{}", miri.note);
    // `test` is cargo's own: only cargo is asked for
    assert!(report.findings.iter().all(|f| f.what != "cargo-test"));
}

#[test]
fn a_program_a_job_installs_with_cargo_is_unsure() {
    let report = of("      - run: cargo install cargo-deny --locked\n      - run: cargo deny check\n");
    assert_eq!(finding(&report, "cargo-deny").verdict, Verdict::Unsure);
    assert!(finding(&report, "cargo-deny").note.contains("cargo install"));
}

#[test]
fn rustup_is_stood_in_for_by_the_toolchain() {
    let report = of("      - run: rustup target add wasm32-wasip1\n");
    let found = finding(&report, "rustup");
    assert_eq!(found.verdict, Verdict::Ok);
    assert!(found.note.contains("stands in"));
}

#[test]
fn actions_are_built_in_stood_in_for_native_or_missing() {
    let report = of(
        "      - uses: actions/checkout@v4\n      - uses: actions/cache/restore@v4\n      - uses: dtolnay/rust-toolchain@stable\n      - uses: actions/setup-python@v5\n      - uses: ruby/setup-ruby@v1\n      - uses: browser-actions/setup-chrome@v1\n      - uses: someone/unknown-action@v1\n      - uses: docker/build-push-action@v5\n",
    );
    assert_eq!(finding(&report, "actions/checkout").verdict, Verdict::Ok);
    assert!(finding(&report, "actions/checkout").note.starts_with("built in"));
    assert_eq!(finding(&report, "actions/cache/restore").verdict, Verdict::Ok);
    assert_eq!(finding(&report, "dtolnay/rust-toolchain").verdict, Verdict::Ok);
    assert_eq!(finding(&report, "actions/setup-python").verdict, Verdict::Ok);
    assert_eq!(finding(&report, "ruby/setup-ruby").verdict, Verdict::Ok);
    assert!(finding(&report, "ruby/setup-ruby").note.starts_with("ruby "));
    assert_eq!(finding(&report, "browser-actions/setup-chrome").verdict, Verdict::Native);
    assert_eq!(finding(&report, "someone/unknown-action").verdict, Verdict::Missing);
    assert!(finding(&report, "docker/build-push-action").note.contains("docker"));
}

#[test]
fn a_local_composite_action_is_read_in_turn() {
    let root = checkout();
    let report = with_root(
        "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - uses: ./.github/actions/codegen-tree\n        with:\n          os: Linux\n",
        Some(&root),
    );
    let action = finding(&report, "./.github/actions/codegen-tree");
    assert_eq!(action.verdict, Verdict::Ok);
    // what the action does is found too, and says where it was
    let tar = finding(&report, "tar");
    assert_eq!(tar.via.as_deref(), Some("./.github/actions/codegen-tree"));
    assert_eq!(tar.step, Some(0));
    assert_eq!(finding(&report, "actions/download-artifact").verdict, Verdict::Ok);
}

#[test]
fn a_local_action_that_is_not_there_is_missing_or_unsure() {
    let root = checkout();
    let report = with_root(
        "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - uses: ./.github/actions/nothing\n      - uses: ./azul/.github/actions/codegen-tree\n",
        Some(&root),
    );
    assert_eq!(finding(&report, "./.github/actions/nothing").verdict, Verdict::Missing);
    // that one lives in another checkout
    assert_eq!(finding(&report, "./azul/.github/actions/codegen-tree").verdict, Verdict::Unsure);
}

#[test]
fn a_script_is_read_behind_the_options_of_its_shell() {
    let root = scripts("options", &[("scripts/a.sh", "jq .x\n")]);
    for line in ["bash -o pipefail scripts/a.sh", "bash -euo pipefail scripts/a.sh", "bash -O globstar scripts/a.sh", "bash --rcfile f scripts/a.sh", "bash < scripts/a.sh"] {
        let report = with_root(&format!("jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: {line}\n"), Some(&root));
        assert_eq!(finding(&report, "jq").via.as_deref(), Some("scripts/a.sh"), "{line}");
    }
}

#[test]
fn a_script_is_read_and_so_are_the_scripts_it_calls() {
    let root = scripts(
        "chain",
        &[
            ("scripts/a.sh", "#!/bin/bash\nset -e\ncurl -s x\n./scripts/b.sh\n"),
            ("scripts/b.sh", "gh release create\nbash scripts/c.sh\n"),
            ("scripts/c.sh", "sort y\nsource scripts/d.sh\n"),
            ("scripts/d.sh", "jq .x\n"),
        ],
    );
    let report = with_root(
        "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: ./scripts/a.sh\n",
        Some(&root),
    );
    assert_eq!(finding(&report, "scripts/a.sh").verdict, Verdict::Ok);
    assert_eq!(finding(&report, "curl").via.as_deref(), Some("scripts/a.sh"));
    // the gh of the second script stops the job
    let gh = finding(&report, "gh");
    assert_eq!(gh.via.as_deref(), Some("scripts/b.sh"));
    assert_eq!(gh.verdict, Verdict::Missing);
    assert_eq!(finding(&report, "sort").via.as_deref(), Some("scripts/c.sh"));
    assert_eq!(finding(&report, "jq").via.as_deref(), Some("scripts/d.sh"));
    assert_eq!(report.jobs["a"], Verdict::Missing);
}

#[test]
fn a_script_that_calls_itself_ends() {
    let root = scripts("loop", &[("x.sh", "./x.sh\nls\n")]);
    let report = with_root(
        "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: bash x.sh\n",
        Some(&root),
    );
    assert_eq!(report.jobs["a"], Verdict::Ok);
    assert_eq!(report.findings.iter().filter(|f| f.what == "x.sh").count(), 1);
}

#[test]
fn scripts_are_read_only_five_levels_deep() {
    let files: Vec<(String, String)> = (0..9)
        .map(|n| (format!("s{n}.sh"), format!("./s{}.sh\nls\n", n + 1)))
        .collect();
    let refs: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let root = scripts("deep", &refs);
    let report = with_root(
        "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: ./s0.sh\n",
        Some(&root),
    );
    let read: Vec<&str> = report
        .findings
        .iter()
        .filter(|f| f.kind == Need::Script)
        .map(|f| f.what.as_str())
        .collect();
    assert_eq!(read.len(), DEEPEST_SCRIPT + 1, "{read:?}");
    assert!(report.diagnostics.iter().any(|d| d.contains("deeper")));
}

#[test]
fn a_script_that_is_not_there_is_unsure_and_without_a_checkout_too() {
    let root = scripts("none", &[("other.sh", "ls\n")]);
    let text = "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: ./scripts/gone.sh\n";
    let with = with_root(text, Some(&root));
    assert_eq!(finding(&with, "scripts/gone.sh").verdict, Verdict::Unsure);
    let without = with_root(text, None);
    assert_eq!(finding(&without, "scripts/gone.sh").verdict, Verdict::Unsure);
    assert!(finding(&without, "scripts/gone.sh").note.contains("checkout is not known"));
}

#[test]
fn a_script_outside_the_checkout_is_not_read() {
    let root = scripts("outside", &[("a.sh", "ls\n")]);
    let report = with_root(
        "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: ./../../etc/passwd.sh\n",
        Some(&root),
    );
    assert_eq!(finding(&report, "../../etc/passwd.sh").verdict, Verdict::Unsure);
}

#[test]
fn a_python_script_is_not_read() {
    let root = scripts("py", &[("t.py", "import os\nos.system('gh x')\n")]);
    let report = with_root(
        "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: python3 t.py\n",
        Some(&root),
    );
    assert_eq!(finding(&report, "python3").verdict, Verdict::Ok);
    assert!(report.findings.iter().all(|f| f.what != "gh"));
}

#[test]
fn the_table_of_what_is_wanted_counts_jobs_and_steps() {
    let report = with_root(
        "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: apt-get update\n      - run: apt-get install y\n      - run: gh x\n  b:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: sudo apt-get install z\n  c:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: ls\n",
        None,
    );
    let rows = report.wanted();
    assert_eq!(rows[0].what, "apt-get");
    assert_eq!((rows[0].jobs, rows[0].steps), (2, 3));
    assert_eq!(rows[1].what, "gh");
    assert_eq!((rows[1].jobs, rows[1].steps), (1, 1));
    assert_eq!(report.jobs_with(Verdict::Missing), ["a", "b"]);
    assert_eq!(report.jobs_with(Verdict::Ok), ["c"]);
}

#[test]
fn a_matrix_counts_its_steps_once() {
    let report = with_root(
        "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    strategy:\n      matrix:\n        n: [1, 2, 3]\n    steps:\n      - run: gh x\n",
        None,
    );
    assert_eq!(report.expanded_jobs, 3);
    let rows = report.wanted();
    assert_eq!((rows[0].jobs, rows[0].steps), (1, 1));
}

#[test]
fn the_report_is_text_and_json() {
    let report = of("      - run: apt-get x\n      - run: $X\n      - run: ls\n");
    let json = report.json();
    assert_eq!(json["can_run"], false);
    assert_eq!(json["jobs"]["defined"], 1);
    assert_eq!(json["by_verdict"]["missing"][0], "a");
    assert!(json["wanted"].as_array().unwrap().iter().any(|r| r["what"] == "apt-get"));
    assert!(json["ok"].as_array().unwrap().iter().any(|o| o["what"] == "ls"));
}

#[test]
fn the_json_says_which_job_each_blocker_is_in() {
    let text = "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: ls\n      - run: apt-get install x\n      - run: apt-get update\n  b:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: ls\n  c:\n    runs-on: windows-2022\n    steps:\n      - run: ls\n";
    let json = with_root(text, None).json();
    let blockers = json["blockers"].as_object().unwrap();
    // a job that blocks nothing is not named
    assert_eq!(blockers.keys().collect::<Vec<_>>(), ["a", "c"]);
    // one row for a program, with the number of steps it was found in
    let apt = blockers["a"].as_array().unwrap();
    assert_eq!(apt.len(), 1);
    assert_eq!(
        (apt[0]["kind"].as_str(), apt[0]["what"].as_str(), apt[0]["verdict"].as_str(), apt[0]["steps"].as_u64()),
        (Some("program"), Some("apt-get"), Some("missing"), Some(2))
    );
    let runner = blockers["c"].as_array().unwrap();
    assert_eq!((runner[0]["kind"].as_str(), runner[0]["what"].as_str()), (Some("runner"), Some("runs-on windows-2022")));
    // the counts of the rows are the sizes of these lists
    let apt_jobs = json["wanted"].as_array().unwrap().iter().find(|r| r["what"] == "apt-get").unwrap()["jobs"].as_u64().unwrap();
    assert_eq!(apt_jobs as usize, blockers.values().filter(|rows| rows.as_array().unwrap().iter().any(|r| r["what"] == "apt-get")).count());
}

#[test]
fn the_inputs_of_the_ruby_setup_are_read_and_each_input_that_asks_for_another_major_ruby_gets_a_blocker() {
    let step = |inputs: &str| format!("      - uses: ruby/setup-ruby@v1\n        with:\n{inputs}");
    let steps = [
        String::from("      - uses: ruby/setup-ruby@v1\n"),
        step("          ruby-version: \"4.0\"\n"),
        step("          ruby-version: 4\n"),
        step("          ruby-version: ruby-4.0.0\n"),
        step("          ruby-version: \"3.3\"\n"),
        step("          ruby-version: jruby\n"),
        step("          ruby-version: truffleruby\n"),
        step("          ruby-version: head\n"),
        step("          ruby-version: \"4.0\"\n          bundler-cache: true\n"),
        step("          ruby-version: ${{ matrix.ruby }}\n"),
    ]
    .concat();
    let report = of(&steps);
    let found: Vec<(Verdict, &str)> = report.findings.iter().filter(|f| f.what == "ruby/setup-ruby").map(|f| (f.verdict, f.note.as_str())).collect();
    assert_eq!(found.len(), 10, "{found:?}");
    for ok in &found[..4] {
        assert_eq!(ok.0, Verdict::Ok, "{found:?}");
        assert!(ok.1.starts_with("ruby 4.0.0"), "{found:?}");
    }
    for (index, asked) in [(4, "3.3"), (5, "jruby"), (6, "truffleruby"), (7, "head")] {
        assert_eq!(found[index].0, Verdict::Missing, "{found:?}");
        assert!(found[index].1.contains(&format!("ruby-version {asked} is asked, and azci has Ruby 4.0.0")), "{found:?}");
    }
    assert_eq!(found[8].0, Verdict::Missing, "{found:?}");
    assert!(found[8].1.contains("bundler-cache: true runs bundle install, which azci leaves to a step of the job"), "{found:?}");
    // what is not known refuses nothing
    assert_eq!(found[9].0, Verdict::Patched, "{found:?}");
    assert!(found[9].1.contains("known when the job runs"), "{found:?}");
}

#[test]
fn without_a_tool_list_nothing_is_ok() {
    let workflow = workflow::read(
        "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: ls\n      - uses: actions/checkout@v4\n",
        "t.yml",
        &Options::default(),
    )
    .unwrap();
    let report = check(&workflow, &Catalogue::default(), None);
    assert_eq!(finding(&report, "ls").verdict, Verdict::Missing);
    // what AzCI does itself needs no tool
    assert_eq!(finding(&report, "actions/checkout").verdict, Verdict::Ok);
}

#[test]
fn the_workflow_of_master_comes_out() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/rust.yml.master");
    let root = checkout();
    let options = Options { root: Some(root.clone()), ..Options::default() };
    let workflow = workflow::read_file(&file, &options).unwrap();
    let report = check(&workflow, &sample(), Some(&root));
    assert_eq!(report.defined_jobs, 80);
    assert_eq!(report.steps, 806);
    assert_eq!(report.jobs.len(), 80);
    assert_eq!(report.exit_code(), 3);
    let rows = report.wanted();
    let steps = |what: &str| rows.iter().find(|r| r.what == what).map_or(0, |r| r.steps);
    // the steps of the flow note, less those that no cell of their job runs
    // four steps of the workflow ask Ruby 3.3 and the tool ruby is 4.0.0, so the wanted rows hold them
    assert!((1..=4).contains(&steps("ruby/setup-ruby")));
    assert!((1..=4).contains(&steps("actions/setup-java")));
    assert!((1..=3).contains(&steps("browser-actions/setup-chrome")));
    assert!(steps("apt-get") > 10);
    assert!(report.jobs_with(Verdict::Missing).len() > 10);
}

#[test]
fn the_packages_of_apt_get_install_are_counted_by_package_and_by_job() {
    let text = "jobs:
  data:
    runs-on: ubuntu-22.04
    steps:
      - run: sudo apt-get update
      - run: sudo apt-get install -y --no-install-recommends curl fonts-dejavu-core
  native:
    runs-on: ubuntu-22.04
    steps:
      - run: sudo apt-get install -y clang libv4l-dev curl
  chain:
    runs-on: ubuntu-22.04
    steps:
      - run: sudo apt-get install -y curl && apt-get install -y odd-package-1 && echo done
  later:
    runs-on: ubuntu-22.04
    steps:
      - run: sudo apt-get install -y $PACKAGES
  none:
    runs-on: ubuntu-22.04
    steps:
      - run: echo nothing
";
    let report = with_root(text, None);
    assert_eq!(report.apt_commands, 5);
    let summary = report.apt(&apt::Table::builtin());
    let group = |job: &str| summary.jobs.iter().find(|j| j.job == job).map(|j| j.group());
    assert_eq!(group("data"), Some(apt::Group::Store));
    assert_eq!(group("native"), Some(apt::Group::Native));
    assert_eq!(group("chain"), Some(apt::Group::Unknown));
    assert_eq!(group("later"), Some(apt::Group::Unknown));
    assert_eq!(group("none"), None);
    assert_eq!(summary.jobs.len(), 4);
    assert_eq!(summary.in_group(apt::Group::Store), 1);
    // `curl` is in three jobs
    let curl = summary.packages.iter().find(|p| p.package == "curl").unwrap();
    assert_eq!((curl.jobs, curl.class), (3, apt::Class::Tool));
    assert_eq!(summary.unknown, vec!["odd-package-1".to_string()]);
    // apt-get itself is still the blocker of each job
    assert_eq!(report.jobs["data"], Verdict::Missing);
    // the only blocker of `data` is apt: the store could unblock it
}

#[test]
fn the_apt_text_and_json_say_the_same_numbers() {
    let text = "jobs:
  a:
    runs-on: ubuntu-22.04
    steps:
      - run: apt-get install -y libx11-dev libxkbcommon-x11-0 fonts-noto-core
";
    let summary = with_root(text, None).apt(&apt::Table::builtin());
    let document = summary.json();
    assert_eq!(document["totals"]["native"], 1);
    assert_eq!(document["totals"]["store"], 0);
    assert_eq!(document["packages"].as_array().unwrap().len(), 3);
}

#[test]
fn every_job_gets_a_class_and_a_reason() {
    let text = "jobs:
  gen:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/checkout@v4
      - run: git status
  build:
    runs-on: ubuntu-22.04
    steps:
      - run: cargo build --release -p x
  test:
    runs-on: ubuntu-22.04
    steps:
      - run: cargo test -p azul-core
  edge:
    runs-on: ubuntu-22.04
    steps:
      - run: cargo build --release -p x
      - run: ./target/release/x --check
  ship:
    runs-on: ubuntu-22.04
    steps:
      - run: cargo build
      - run: gh release upload v1 a.zip
  odd:
    runs-on: ubuntu-22.04
    steps:
      - run: cargo build
      - run: frobnicate --now
  dyn:
    runs-on: ubuntu-22.04
    steps:
      - run: $TOOL go
";
    let options = crate::workflow::Options { root: None, facts: crate::expr::Context::new() };
    let workflow = crate::workflow::read(text, "t.yml", &options).unwrap();
    let catalogue = Catalogue::from_manifest(include_str!("../testdata/tools.json.sample"), "sample").unwrap();
    let report = check(&workflow, &catalogue, None);
    let class = |name: &str| report.classes.iter().find(|j| j.job == name).unwrap_or_else(|| panic!("no job {name}"));
    assert_eq!(class("gen").class, Some(Class::Generator));
    assert_eq!(class("build").class, Some(Class::Builder));
    assert_eq!(class("test").class, Some(Class::Runner));
    assert!(class("test").maybe_wasm);
    assert_eq!(class("edge").class, Some(Class::Runner));
    assert!(class("edge").reason.contains("built by step 1"), "{}", class("edge").reason);
    assert_eq!(class("ship").class, Some(Class::Publisher));
    // an unknown step stays unknown while nothing already makes the job a runner
    assert_eq!(class("odd").class, None);
    assert_eq!(class("odd").unknown[0].0, 2);
    assert!(class("odd").unknown[0].1.contains("frobnicate"));
    assert_eq!(class("dyn").class, None);
    let totals = crate::step_class::totals(&report.classes);
    assert_eq!(totals.unknown_jobs, 2);
    assert_eq!(totals.jobs, [1, 1, 2, 1]);
    let json = report.json();
    assert_eq!(json["classes"]["totals"]["jobs"]["runner"], 2);
}

#[test]
fn a_function_a_script_defines_is_not_an_unknown_program() {
    let text = "jobs:
  a:
    runs-on: ubuntu-22.04
    steps:
      - run: |
          need() { test -f \"$1\"; }
          need a.txt
          cp a.txt b.txt
";
    let options = crate::workflow::Options { root: None, facts: crate::expr::Context::new() };
    let workflow = crate::workflow::read(text, "t.yml", &options).unwrap();
    let catalogue = Catalogue::from_manifest(include_str!("../testdata/tools.json.sample"), "sample").unwrap();
    let report = check(&workflow, &catalogue, None);
    assert_eq!(report.classes[0].class, Some(Class::Generator), "{:?}", report.classes[0]);
}

#[test]
fn what_cannot_run_in_a_guest_has_a_reason_from_the_closed_list_and_a_missing_tool_has_none() {
    let report = with_root(
        "jobs:\n  m:\n    runs-on: macos-15\n    steps:\n      - run: codesign -s - x\n      - uses: browser-actions/setup-chrome@v1\n      - run: sudo systemctl start x\n      - run: sudo apt-get install -y libssl-dev\n      - run: signtool sign y\n",
        None,
    );
    let reason = |what: &str| finding(&report, what).reason;
    assert_eq!(reason("codesign"), Some(Reason::OsSdk));
    assert_eq!(reason("runs-on macos-15"), Some(Reason::OsSdk));
    assert_eq!(reason("browser-actions/setup-chrome"), Some(Reason::Graphics));
    assert_eq!(reason("systemctl"), Some(Reason::Kernel));
    assert_eq!(reason("signtool"), Some(Reason::OsSdk));
    // a package manager is a tool to make, not a reason to leave the guest
    assert_eq!(reason("apt-get"), None);
    let rows = report.wanted();
    assert_eq!(rows.iter().find(|r| r.what == "apt-get").unwrap().reason, None);
    let json = report.json();
    assert_eq!(json["wanted"].as_array().unwrap().iter().find(|r| r["what"] == "codesign").unwrap()["reason"], "os-sdk");
}

const MODES: &str = "on:
  workflow_dispatch:
    inputs:
      mode:
        type: choice
        options: [ci, deploy]
        default: ci
jobs:
  build:
    if: github.event.inputs.mode == 'ci'
    runs-on: ubuntu-22.04
    steps:
      - run: ls
  ship:
    if: github.event.inputs.mode == 'deploy'
    runs-on: ubuntu-22.04
    steps:
      - run: gh release create v1
  after:
    needs: ship
    runs-on: ubuntu-22.04
    steps:
      - run: apt-get install x
";

/// A report for a run: the event of `--event` and the inputs of `--input`, as the command line takes them.
fn for_run(text: &str, event: Option<&str>, inputs: &[&str]) -> Report {
    let inputs: Vec<String> = inputs.iter().map(|s| s.to_string()).collect();
    let event = crate::event::Event::from_args(event, &inputs).unwrap();
    let options = Options { root: None, facts: event.map(|e| e.facts()).unwrap_or_default() };
    let workflow = workflow::read(text, "t.yml", &options).unwrap();
    check(&workflow, &sample(), None)
}

#[test]
fn the_jobs_that_the_run_skips_are_not_read_and_are_named() {
    // a dispatch with the default mode: ship is skipped, and so is the job that needs it
    let report = for_run(MODES, Some("workflow_dispatch"), &[]);
    assert_eq!(report.skipped, ["ship", "after"]);
    assert_eq!(report.jobs.keys().collect::<Vec<_>>(), ["build"]);
    assert!(report.findings.iter().all(|f| f.what != "gh" && f.what != "apt-get"), "{:?}", report.findings);
    assert_eq!(report.exit_code(), 0);
    assert_eq!(report.ready_jobs(), ["build"]);
    assert!(report.judged.starts_with("workflow_dispatch with mode=ci"), "{}", report.judged);
    let json = report.json();
    assert_eq!((json["skipped"][0].as_str(), json["skipped"][1].as_str()), (Some("ship"), Some("after")));
    assert!(json["ready"]["assumes"].as_str().unwrap().contains("workflow_dispatch with mode=ci"), "{}", json["ready"]["assumes"]);

    // the other mode: build is skipped, and what the other jobs need is read
    let report = for_run(MODES, Some("workflow_dispatch"), &["mode=deploy"]);
    assert_eq!(report.skipped, ["build"]);
    assert_eq!(report.jobs.keys().collect::<Vec<_>>(), ["after", "ship"]);
    assert_eq!(finding(&report, "gh").verdict, Verdict::Missing);
    assert_eq!(report.exit_code(), 3);

    // a push has no inputs, so no mode is true
    let report = for_run(MODES, Some("push"), &[]);
    assert_eq!(report.skipped, ["build", "ship", "after"]);
    assert!(report.jobs.is_empty());
    assert_eq!(report.exit_code(), 0);
    assert!(report.judged.starts_with("push"), "{}", report.judged);

    // without a run the reader knows nothing: no job is left out
    let report = for_run(MODES, None, &[]);
    assert!(report.skipped.is_empty());
    assert_eq!(report.jobs.len(), 3);
    assert!(report.judged.starts_with("a push"), "{}", report.judged);
}

const STEPS: &str = "jobs:
  a:
    runs-on: ubuntu-22.04
    steps:
      - name: Build it
        run: cargo build
      - run: codesign -s - x
      - run: gh pr list
      - run: $X
      - run: sort y
        if: false
      - uses: actions/checkout@v4
      - run: ls && gh x
";

#[test]
fn every_step_says_whether_it_can_run_in_wasm_and_why_not() {
    let report = with_root(STEPS, None);
    let steps = &report.steps_wasm["a"];
    let shown: Vec<(&str, Wasm)> = steps.iter().map(|s| (s.label.as_str(), s.wasm)).collect();
    assert_eq!(
        shown,
        [
            ("Build it", Wasm::Yes),
            ("codesign -s - x", Wasm::Native),
            ("gh pr list", Wasm::No),
            ("$X", Wasm::Unsure),
            ("sort y", Wasm::Skipped),
            ("uses actions/checkout", Wasm::Yes),
            // the worst program of a step decides
            ("ls && gh x", Wasm::No),
        ]
    );
    assert_eq!(steps[0].why, "");
    assert!(steps[1].why.starts_with("codesign: "), "{}", steps[1].why);
    assert!(steps[2].why.contains("gh") && steps[2].why.contains("WASI"), "{}", steps[2].why);
    assert!(steps[3].why.starts_with("$X: "), "{}", steps[3].why);
    assert_eq!(steps[4].why, "");
    assert_eq!((steps[0].step, steps[6].step), (0, 6));
    // the counts and the line
    let counts = report.wasm_counts();
    assert_eq!(counts.values().sum::<usize>(), 7);
    assert_eq!((counts["wasm"], counts["native"], counts["no"], counts["unsure"], counts["skipped"]), (2, 1, 2, 1, 1));
    assert_eq!(
        report.wasm_line().unwrap(),
        "steps: 2 of 7 can run in WASM, 1 only on a node that allows native steps, 2 cannot, 1 are unsure, 1 are skipped by their `if`"
    );
    // the json has the steps from 1, and the same words
    let json = report.json();
    assert_eq!(json["steps_wasm"]["a"][1]["step"], 2);
    assert_eq!(json["steps_wasm"]["a"][1]["wasm"], "native");
    assert_eq!(json["steps_wasm"]["a"][1]["label"], "codesign -s - x");
    assert_eq!(json["steps_wasm"]["a"][4]["wasm"], "skipped");
    assert_eq!(json["steps_wasm"]["a"][0]["why"], "");
}

#[test]
fn a_skipped_job_has_no_steps_and_a_long_step_has_a_short_label() {
    let long = "an-unusually-long-name-for-a-step-that-someone-wrote-in-a-workflow-so-that-the-label-has-to-be-cut-short";
    let text = format!(
        "jobs:\n  gone:\n    if: false\n    runs-on: ubuntu-22.04\n    steps:\n      - run: ls\n  here:\n    runs-on: ubuntu-22.04\n    steps:\n      - name: {long}\n        run: ls\n      - run: |\n\n          echo   one\n          echo two\n"
    );
    let report = with_root(&text, None);
    assert!(!report.steps_wasm.contains_key("gone"));
    let labels: Vec<&str> = report.steps_wasm["here"].iter().map(|s| s.label.as_str()).collect();
    assert_eq!(labels[0].chars().count(), 63, "{}", labels[0]);
    assert!(labels[0].ends_with("...") && labels[0].starts_with("an-unusually-long-name"), "{}", labels[0]);
    // the first line of a script, with its blanks squeezed
    assert_eq!(labels[1], "echo one");
    // no step at all: no line
    let none = with_root("jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps: []\n", None);
    assert!(none.wasm_line().is_none());
}

#[test]
fn a_linux_job_of_either_architecture_could_use_a_guest_and_another_system_could_not() {
    let text = "jobs:
  x64:
    runs-on: ubuntu-22.04
    steps:
      - run: cargo build
  arm:
    runs-on: ubuntu-22.04-arm
    steps:
      - run: cargo build
  mac:
    runs-on: macos-15
    steps:
      - run: cargo build
  win:
    runs-on: windows-2022
    steps:
      - run: cargo build
";
    let report = with_root(text, None);
    let guest = |name: &str| report.classes.iter().find(|j| j.job == name).unwrap_or_else(|| panic!("no job {name}")).guest_possible;
    assert_eq!([guest("x64"), guest("arm"), guest("mac"), guest("win")], [true, true, false, false]);
}

#[test]
fn a_step_that_starts_a_guest_with_kvm_is_native_for_the_reason_kernel_and_not_a_missing_tool() {
    let report = of("      - run: qemu-system-x86_64 -enable-kvm -m 1G disk.img\n");
    let found = finding(&report, "qemu-system-x86_64");
    assert_eq!(found.verdict, Verdict::Native);
    assert_eq!(found.reason, Some(Reason::Kernel));
    assert!(found.kvm && found.note.contains("/dev/kvm") && found.note.contains("-enable-kvm"), "{found:?}");
    assert_eq!(report.findings.iter().filter(|f| f.what == "qemu-system-x86_64").count(), 1, "one finding, not also a tool that is missing");
    assert_eq!(report.jobs["a"], Verdict::Native);
}

/// A report with a native step says that such a step of a third party is refused. A report without one says nothing, except on a node whose `ci.toml`
/// has the option: there the line names the option.
#[test]
fn a_report_with_a_native_step_names_the_refusal_of_third_parties() {
    let native = of("      - run: qemu-system-x86_64 -enable-kvm -m 1G disk.img\n");
    let wasm = of("      - run: echo hello\n");
    let refused = crate::native_policy::takes_others(crate::native_policy::lane_without_a_box()).unwrap_err();
    assert_eq!(third_party_line(&native, false).as_ref(), Some(&refused));
    assert_eq!(third_party_line(&wasm, false), None);
    for report in [&native, &wasm] {
        let line = third_party_line(report, true).unwrap();
        assert!(line.contains("[jobs] third_party = true has no effect") && line.ends_with(&refused), "{line}");
    }
}

#[test]
fn qemu_with_no_guest_to_start_stays_a_tool_that_is_missing() {
    let report = of("      - run: qemu-system-x86_64 --version\n");
    let found = finding(&report, "qemu-system-x86_64");
    assert_eq!((found.verdict, found.kvm, found.reason), (Verdict::Missing, false, None));
    let report = of("      - run: qemu-system-x86_64 -accel tcg -cdrom azci.iso\n");
    let found = finding(&report, "qemu-system-x86_64");
    assert_eq!((found.verdict, found.kvm, found.reason), (Verdict::Missing, false, None));
}

#[test]
fn a_step_that_starts_an_iso_as_a_guest_is_native_for_the_reason_kernel_with_the_device() {
    let report = of("      - run: qemu-system-x86_64 -cdrom azci.iso -boot d -m 4G -nographic\n");
    let found = finding(&report, "qemu-system-x86_64");
    assert_eq!((found.verdict, found.reason, found.kvm), (Verdict::Native, Some(Reason::Kernel), true));
    assert!(found.note.contains("starts a guest (-cdrom)") && found.note.contains("/dev/kvm"), "{found:?}");
    assert_eq!(report.findings.iter().filter(|f| f.what == "qemu-system-x86_64").count(), 1);
}

#[test]
fn a_check_with_an_iso_step_lists_the_nodes_that_were_asked_and_what_each_answered() {
    let store = crate::job::Store { root: checkout().join("target/azci-check-kvm-block") };
    let facts = |kvm: &str, why: &str| format!("cores=8\nmemory_mb=16384\nos=linux\narch=x64\ntools=git\nkvm={kvm}\nkvm_why={why}\n");
    let vps = crate::plan::parse_facts("azbuild-vps1", &facts("no", "there is no /dev/kvm: this machine is itself a virtual machine")).unwrap();
    let report = of("      - run: qemu-system-x86_64 -cdrom azci.iso -boot d\n");
    let lines = kvm_block(&report, Some(&store), |_| (vec![vps.clone()], vec!["lane2".to_string()])).unwrap();
    assert_eq!(lines[0], "nodes asked about /dev/kvm:");
    assert_eq!(lines[1], "  azbuild-vps1: kvm no: there is no /dev/kvm: this machine is itself a virtual machine");
    assert!(lines[2].starts_with("  lane2: it gave no answer"), "{lines:?}");
    assert!(lines[3].starts_with("  no node has /dev/kvm"), "{lines:?}");
    // a node that answered yes is named as the place for the step
    let boxed = crate::plan::parse_facts("box", &facts("yes", "/dev/kvm opens for reading and writing by this user")).unwrap();
    let lines = kvm_block(&report, Some(&store), |_| (vec![vps.clone(), boxed.clone()], Vec::new())).unwrap();
    assert_eq!(lines.last().map(String::as_str), Some("  a step that starts a guest goes to: box"));
    // a report with no step that starts a guest asks nobody, and so does a check with no store
    let plain = of("      - run: git status\n");
    assert!(kvm_block(&plain, Some(&store), |_| panic!("a node was asked")).is_none());
    assert!(kvm_block(&report, None, |_| panic!("a node was asked")).is_none());
}

#[test]
fn a_linux_step_that_starts_an_iso_needs_the_list_of_the_node_and_the_device() {
    let report = of("      - run: '@linux --timeout 600 qemu-system-x86_64 -cdrom azci.iso -boot d'\n");
    let found = finding(&report, "qemu-system-x86_64");
    assert_eq!((found.verdict, found.reason, found.kvm), (Verdict::Native, Some(Reason::Kernel), true));
    assert_eq!(found.linux.as_deref(), Some("qemu-system-x86_64"));
    assert_eq!(found.note, crate::native_linux::check_note_kvm("qemu-system-x86_64"));
    assert!(found.note.ends_with("azci native allow linux qemu-system-x86_64 --repo OWNER/NAME --with kvm") && found.note.contains("kvm = true"), "{}", found.note);
    assert_eq!(report.findings.iter().filter(|f| f.what == "qemu-system-x86_64").count(), 1);
}

#[test]
fn a_guest_started_inside_bash_c_or_by_a_script_wrapper_is_found() {
    let report = of("      - run: bash -c 'sudo qemu-kvm disk.img'\n");
    let found = finding(&report, "qemu-kvm");
    assert!(found.kvm && found.reason == Some(Reason::Kernel), "{found:?}");
    // the shell itself is still a program of the step
    assert!(report.findings.iter().any(|f| f.what == "bash"), "{:?}", report.findings);
    let report = of("      - run: docker run --device /dev/kvm img\n");
    let plain = report.findings.iter().find(|f| f.what == "docker" && !f.kvm).expect("docker is still a program that is missing");
    assert!(plain.note.starts_with("--device asks for the kernel of the machine") && plain.reason == Some(Reason::Kernel), "{plain:?}");
    assert!(report.findings.iter().any(|f| f.kvm && f.what == "docker"), "{:?}", report.findings);
}

#[test]
fn a_program_of_the_kernel_of_the_host_is_missing_for_the_reason_kernel() {
    let report = of("      - run: sudo losetup -f disk.img\n");
    let found = finding(&report, "losetup");
    assert_eq!((found.verdict, found.kvm, found.reason), (Verdict::Missing, false, Some(Reason::Kernel)));
}

fn made(name: &str) -> Scratch {
    let folder = scripts(name, &[]);
    fs::create_dir_all(&folder).unwrap();
    folder
}

fn store_of(name: &str, tools: &[&str]) -> Scratch {
    let folder = scripts(name, &[]);
    fs::create_dir_all(&folder).unwrap();
    let rows: Vec<Value> = tools.iter().map(|t| json!({"name": t, "version": "1.0", "target": "wasm32-wasix", "size": 1})).collect();
    fs::write(folder.join("index.json"), json!({"format": 1, "tools": rows, "tables": {}}).to_string()).unwrap();
    folder
}

fn setup_of(master: Option<PathBuf>, cache: PathBuf, name: &str) -> crate::replicate::Setup {
    crate::replicate::Setup {
        own: None,
        cache,
        master: master.map(|folder| crate::location::Location::Folder(crate::location::Folder::Disk(folder))),
        scratch: scripts(name, &[]).join("scratch"),
    }
}

#[test]
fn the_tool_list_is_the_live_store_and_the_header_says_so() {
    let live = store_of("live", &["curl", "git", "python"]);
    let held = made("live-cache");
    let setup = setup_of(Some(live.to_path_buf()), held.join("cache.db"), "live-setup");
    let catalogue = catalogue_from(&[], &setup, &crate::bundled::Bundled).unwrap();
    assert_eq!(catalogue.len(), 3);
    assert!(catalogue.source.starts_with("the live tool store"), "{}", catalogue.source);
    assert!(catalogue.source.contains("(3 tools)"), "{}", catalogue.source);
    assert!(catalogue.tool_of("curl").is_some() && catalogue.tool_of("git").is_some());
    // the program of the workflow has a tool, so no finding says there is none
    let workflow = workflow::read("jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: curl x\n", "t.yml", &Options::default()).unwrap();
    let report = check(&workflow, &catalogue, None);
    assert_eq!(finding(&report, "curl").verdict, Verdict::Ok);
    assert_eq!(report.tools, 3);
}

#[test]
fn a_live_store_that_is_not_reached_falls_back_to_the_cache_and_says_why() {
    let held = made("fallback-cache");
    let cache = held.join("cache.db");
    crate::bundled::Bundled
        .sqlite(
            &cache,
            &[
                "CREATE TABLE tools (name TEXT, version TEXT, target TEXT, size INTEGER)".to_string(),
                "INSERT INTO tools VALUES ('curl', '8.4.0', 'wasm32-wasix', 1)".to_string(),
            ],
        )
        .unwrap();
    let held = made("fallback-live");
    let nowhere = held.join("not-there");
    let setup = setup_of(Some(nowhere), cache, "fallback-setup");
    let catalogue = catalogue_from(&[], &setup, &crate::bundled::Bundled).unwrap();
    assert_eq!(catalogue.len(), 1);
    assert!(catalogue.source.starts_with("the local tool cache (1 tools); the live store was not used: "), "{}", catalogue.source);
}

#[test]
fn with_no_tool_list_no_verdict_is_given_and_the_source_says_why() {
    let held = made("empty-live");
    let nowhere = held.join("not-there");
    let kept = made("empty-cache");
    let setup = setup_of(Some(nowhere), kept.join("no-cache.db"), "empty-setup");
    let catalogue = catalogue_from(&[], &setup, &crate::bundled::Bundled).unwrap();
    assert!(catalogue.is_empty());
    assert!(catalogue.source.starts_with("no tool list: the live store was not used ("), "{}", catalogue.source);
    let why = require_tool_list(&catalogue).unwrap_err();
    assert!(why.contains("no tool list") && why.contains("Next:") && why.contains("--manifest"), "{why}");
    // the old answer for such a list: every program "has no tool"; a test of the reading itself shows what the guard prevents
    let workflow = workflow::read("jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: curl x\n", "t.yml", &Options::default()).unwrap();
    let report = check(&workflow, &catalogue, None);
    assert!(finding(&report, "curl").verdict > Verdict::Patched, "an empty list gives a verdict of no tool: the guard has to stop before it is shown");
    // a manifest named by the person is the list, and no store is asked besides it
    let sample_file = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/tools.json.sample").display().to_string();
    let with_manifest = catalogue_from(&[sample_file], &setup, &crate::bundled::Bundled).unwrap();
    assert!(!with_manifest.is_empty() && with_manifest.source.starts_with("tools.json"), "{}", with_manifest.source);
}

#[test]
fn the_tools_the_store_lacks_are_listed_with_the_jobs_that_need_them() {
    let report = of("      - run: gh pr list\n      - run: sudo apt-get install -y x\n      - run: codesign -s - x\n");
    let rows = lacking(&report);
    // gh has no build for WASI; apt-get is no tool to build; codesign stays native
    assert_eq!(rows.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ["gh"]);
    assert_eq!(rows[0].1, 1);
    assert!(rows[0].2.contains("WASI"), "{}", rows[0].2);
}

#[test]
fn bust_cache_names_the_step_caches_that_miss() {
    let words = |text: &str| text.split_whitespace().map(str::to_string).collect::<Vec<_>>();
    assert_eq!(parse(&words("ci:push --bust-cache codegen,docs")).unwrap().bust, ["codegen", "docs"]);
    assert_eq!(parse(&words("--bust-cache=all")).unwrap().bust, ["all"]);
    assert!(parse(&words("a.yml")).unwrap().bust.is_empty());
    assert!(parse(&words("--bust-cache")).err().unwrap().contains("--bust-cache needs a value"));
    assert!(parse(&words("--bust-cache a/b")).err().unwrap().contains("step names separated by commas"));
}

#[test]
fn the_step_cache_lines_are_steps_of_azci_itself_and_azci_in_another_line_is_a_program() {
    let report = of("      - uses: actions/checkout@v4
      - id: cg
        run: azci cache step restore codegen --deps api.json --outputs target/codegen
      - run: ls
        if: steps.cg.outputs.hit != 'true'
      - run: azci cache step save codegen
");
    assert!(report.findings.iter().all(|f| f.what != "azci"), "{:?}", report.findings);
    assert_eq!(finding(&of("      - run: azci run ci:push\n"), "azci").what, "azci");
}

#[test]
fn five_scripts_that_each_call_the_next_one_fifty_times_are_checked_in_under_a_second_with_the_diagnostic() {
    let files: Vec<(String, String)> = (0..5)
        .map(|n| {
            let text = if n < 4 { format!("./s{}.sh\n", n + 1).repeat(50) } else { "ls\n".to_string() };
            (format!("s{n}.sh"), text)
        })
        .collect();
    let refs: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let root = scripts("fifty-calls", &refs);
    let before = azul_testroom::thread_time();
    let report = with_root("jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: ./s0.sh\n", Some(&root));
    let took = azul_testroom::thread_time() - before;
    assert!(took < std::time::Duration::from_secs(1), "{took:?}");
    let read: Vec<&str> = report.findings.iter().filter(|f| f.kind == Need::Script).map(|f| f.what.as_str()).collect();
    assert_eq!(read, ["s0.sh", "s1.sh", "s2.sh", "s3.sh", "s4.sh"], "each script is read once");
    assert_eq!(finding(&report, "ls").via.as_deref(), Some("s4.sh"));
    for n in 1..=4 {
        let line = format!("s{n}.sh: called 50 times in step 1 of a: it is read once");
        assert!(report.diagnostics.contains(&line), "{line}: {:?}", report.diagnostics);
    }
    assert_eq!(report.diagnostics.len(), 4, "s0.sh is called once: {:?}", report.diagnostics);
}

#[test]
fn the_calls_of_scripts_that_one_job_follows_are_budgeted_with_a_diagnostic() {
    let root = scripts("many-calls", &[("a.sh", "ls\n"), ("b.sh", "./a.sh\n".repeat(12_000).as_str())]);
    let report = with_root("jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: ./b.sh\n", Some(&root));
    assert!(report.diagnostics.contains(&"a: scripts were called more than 10000 times: the calls after that stay unread".to_string()), "{:?}", report.diagnostics);
    assert!(report.diagnostics.contains(&"a.sh: called 9999 times in step 1 of a: it is read once".to_string()), "{:?}", report.diagnostics);
    let of = |report: &Report| report.findings.iter().filter(|f| f.kind == Need::Script).map(|f| (f.cell.clone(), f.what.clone(), f.verdict)).collect::<Vec<_>>();
    assert_eq!(of(&report).iter().filter(|(_, what, verdict)| what == "a.sh" && *verdict == Verdict::Unsure).count(), 1, "one line for all calls after the bound");
    assert_eq!(finding(&report, "ls").via.as_deref(), Some("a.sh"));
    // the first cell uses all of it up: the second one is not known, and not ready
    let report = with_root("jobs:\n  a:\n    runs-on: ubuntu-22.04\n    strategy:\n      matrix:\n        n: [1, 2]\n    steps:\n      - run: ./b.sh\n", Some(&root));
    let all = of(&report);
    let first = all.first().map(|(cell, ..)| cell.clone());
    let late: Vec<_> = all.iter().filter(|(cell, ..)| Some(cell) != first.as_ref()).collect();
    assert!(matches!(late.as_slice(), [(_, what, Verdict::Unsure)] if what == "b.sh"), "{all:?}");
    // each later step has its own line: a step that is left out takes only its own away
    let report = with_root("jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: ./b.sh\n      - run: ./b.sh\n      - run: ./b.sh\n", Some(&root));
    assert_eq!(of(&report).iter().filter(|(_, what, verdict)| what == "b.sh" && *verdict == Verdict::Unsure).count(), 2);
}

#[test]
fn a_script_that_is_called_twice_is_read_once_and_a_call_from_a_smaller_depth_reads_what_the_deeper_call_cut_off() {
    // c5.sh is first reached at depth 5 through a chain, where the reading stops, and is called by the step itself after that: its own
    // calls are read from depth 0
    let mut files: Vec<(String, String)> = (0..5).map(|n| (format!("c{n}.sh"), format!("./c{}.sh\n", n + 1))).collect();
    files.push(("c5.sh".to_string(), "./x.sh\n".to_string()));
    files.push(("x.sh".to_string(), "./y.sh\n".to_string()));
    files.push(("y.sh".to_string(), "ls\n".to_string()));
    let refs: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let root = scripts("depth-twice", &refs);
    let report = with_root("jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: |\n          ./c0.sh\n          ./c5.sh\n", Some(&root));
    assert!(report.diagnostics.iter().any(|d| d.starts_with("c5.sh: scripts call scripts deeper than 5")), "{:?}", report.diagnostics);
    let read: Vec<&str> = report.findings.iter().filter(|f| f.kind == Need::Script).map(|f| f.what.as_str()).collect();
    assert!(read.contains(&"x.sh") && read.contains(&"y.sh"), "{read:?}");
    assert_eq!(read.iter().filter(|name| **name == "c5.sh").count(), 1, "c5.sh has one finding, from its first walk: {read:?}");
    assert_eq!(finding(&report, "ls").via.as_deref(), Some("y.sh"));
}

#[test]
fn a_composite_action_whose_step_uses_the_action_itself_is_read_once_and_the_check_ends() {
    let root = scripts(
        "action-self",
        &[(".github/actions/loop/action.yml", "runs:\n  using: composite\n  steps:\n    - uses: ./.github/actions/loop\n    - run: ls\n      shell: bash\n")],
    );
    let report = with_root("jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - uses: ./.github/actions/loop\n", Some(&root));
    assert!(report.diagnostics.iter().any(|d| d.contains("an action that uses itself")), "{:?}", report.diagnostics);
    let own: Vec<&Finding> = report.findings.iter().filter(|f| f.what == "./.github/actions/loop").collect();
    assert_eq!(own.len(), 2, "the first level is read, the second is told: {own:?}");
    assert_eq!(own[0].verdict, Verdict::Ok);
    assert_eq!(own[1].verdict, Verdict::Unsure);
    assert_eq!(finding(&report, "ls").via.as_deref(), Some("./.github/actions/loop"));
}

#[test]
fn two_composite_actions_that_open_each_other_end_with_the_same_diagnostic() {
    let root = scripts(
        "action-pair",
        &[
            (".github/actions/ping/action.yml", "runs:\n  using: composite\n  steps:\n    - uses: ./.github/actions/pong\n"),
            (".github/actions/pong/action.yml", "runs:\n  using: composite\n  steps:\n    - uses: ./.github/actions/ping\n    - run: ls\n      shell: bash\n"),
        ],
    );
    let report = with_root("jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - uses: ./.github/actions/ping\n", Some(&root));
    assert!(report.diagnostics.iter().any(|d| d.starts_with("./.github/actions/ping: an action that uses itself")), "{:?}", report.diagnostics);
    assert_eq!(finding(&report, "ls").via.as_deref(), Some("./.github/actions/pong"));
}

#[test]
fn local_actions_are_read_three_levels_deep_and_the_next_one_is_told() {
    let files: Vec<(String, String)> = (0..6)
        .map(|n| {
            let step = if n < 5 { format!("    - uses: ./.github/actions/c{}\n", n + 1) } else { "    - run: ls\n      shell: bash\n".to_string() };
            (format!(".github/actions/c{n}/action.yml"), format!("runs:\n  using: composite\n  steps:\n{step}"))
        })
        .collect();
    let refs: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let root = scripts("action-deep", &refs);
    let report = with_root("jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - uses: ./.github/actions/c0\n", Some(&root));
    assert!(report.diagnostics.iter().any(|d| d == "./.github/actions/c3: local actions that open local actions are read 3 levels deep"), "{:?}", report.diagnostics);
    for n in 0..3 {
        assert_eq!(finding(&report, &format!("./.github/actions/c{n}")).verdict, Verdict::Ok);
    }
    assert!(report.findings.iter().all(|f| f.what != "ls"), "the step of the last action is left unread");
}

#[test]
fn a_job_opens_at_most_two_thousand_local_actions_and_the_next_opening_is_told() {
    // 60 steps open an action that has 60 steps that open another action: 3,661 openings
    let fan = |next: &str| format!("runs:\n  using: composite\n  steps:\n{}", format!("    - uses: ./.github/actions/{next}\n").repeat(60));
    let files = vec![
        (".github/actions/f0/action.yml".to_string(), fan("f1")),
        (".github/actions/f1/action.yml".to_string(), fan("f2")),
        (".github/actions/f2/action.yml".to_string(), "runs:\n  using: composite\n  steps:\n    - run: ls\n      shell: bash\n".to_string()),
    ];
    let refs: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let root = scripts("action-fan", &refs);
    let began = std::time::Instant::now();
    let report = with_root("jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - uses: ./.github/actions/f0\n", Some(&root));
    assert!(began.elapsed() < std::time::Duration::from_secs(20));
    assert!(report.diagnostics.iter().any(|d| d == "a: local actions were opened more than 2000 times: the openings after that stay unread"), "{:?}", report.diagnostics);
    let read = report.findings.iter().filter(|f| f.verdict == Verdict::Ok && f.note == "a local composite action").count();
    assert_eq!(read, 2000, "the job reads 2000 openings at most");
}

#[test]
fn notes_beyond_the_cap_end_in_a_line_that_says_so() {
    let mut lines = Vec::new();
    for n in 0..1100 {
        keep_line(&mut lines, format!("note {n}"));
    }
    keep_line(&mut lines, "note 3".to_string());
    assert_eq!(lines.len(), 1001, "1000 notes and the line that says the rest are left out");
    assert_eq!(lines[3], "note 3", "a note stands once");
    assert_eq!(lines.last().unwrap(), "more than 1000 notes: the rest are left out");
    keep_line(&mut lines, "note 2000".to_string());
    assert_eq!(lines.len(), 1001, "the line that says it stands once");
}

#[test]
fn the_notes_of_the_workflow_reader_are_capped_with_a_line() {
    let notes: Vec<String> = (0..1005).map(|n| format!("note {n}")).collect();
    let kept = capped(&notes);
    assert_eq!(kept.len(), 1001);
    assert_eq!(kept.last().unwrap(), "5 more notes of the workflow reader are left out");
    assert_eq!(capped(&notes[..3]), notes[..3]);
}

#[test]
fn the_tools_of_a_job_are_the_ones_its_programs_and_actions_need_with_the_first_step() {
    let text = "jobs:\n  j:\n    runs-on: ubuntu-22.04\n    steps:\n      - uses: actions/setup-python@v5\n      - run: sort x | grep y\n      - run: cargo test | grep z\n  k:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: jq . x\n";
    let workflow = workflow::read(text, "t.yml", &Options::default()).unwrap();
    let catalogue = sample();
    let report = check(&workflow, &catalogue, None);
    let tools = tools_of_cell(&report, &catalogue, "j");
    let has = |name: &str| tools.get(name).copied();
    assert_eq!((has("python"), has("grep"), has("cargo"), has("rustc")), (Some(0), Some(1), Some(2), Some(2)));
    assert_eq!(has("jq"), None);
    assert_eq!(action_tools("actions/checkout"), Vec::<&str>::new());
    assert_eq!(action_tools("actions/setup-node"), ["node"]);
}

#[test]
fn a_job_that_calls_xargs_gets_the_tool_that_has_it() {
    let list = |names: &[&str]| {
        let tools: Vec<_> = names.iter().map(|name| serde_json::json!({"name": name, "version": "1", "get": "build"})).collect();
        Catalogue::from_manifest(&serde_json::json!({ "tools": tools }).to_string(), "tools.json").unwrap()
    };
    let catalogue = list(&["coreutils", "find"]);
    for (run, wanted) in [("ls | xargs echo", true), ("ls | xargs -n 1 sh -c 'test -f \"$0\"'", true), ("ls | xargs rm", true), ("ls | sort", false)] {
        let text = format!("jobs:\n  j:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: |\n          {run}\n");
        let workflow = workflow::read(&text, "t.yml", &Options::default()).unwrap();
        assert_eq!(tools_of_cell(&check(&workflow, &catalogue, None), &catalogue, "j").contains_key("find"), wanted, "{run}");
    }
}

#[test]
fn a_job_that_calls_gh_gets_git_too() {
    let text = "jobs:\n  j:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: ls\n      - run: gh pr create --fill\n";
    let workflow = workflow::read(text, "t.yml", &Options::default()).unwrap();
    let list = |names: &[&str]| {
        let tools: Vec<_> = names.iter().map(|name| serde_json::json!({"name": name, "version": "1", "get": "build"})).collect();
        Catalogue::from_manifest(&serde_json::json!({ "tools": tools }).to_string(), "tools.json").unwrap()
    };
    let git = |catalogue: &Catalogue| tools_of_cell(&check(&workflow, catalogue, None), catalogue, "j").get("git").copied();
    assert_eq!((git(&list(&["coreutils", "gh", "git"])), git(&list(&["coreutils", "gh"]))), (Some(1), None));
}

#[test]
fn a_program_that_a_python_script_starts_is_a_tool_of_the_job_and_one_the_list_lacks_is_no_blocker() {
    let root = crate::scratch::Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-check-python-{}", std::process::id())));
    fs::create_dir_all(root.join("scripts")).unwrap();
    fs::write(root.join("scripts/a.py"), "import subprocess\nsubprocess.run(['git', 'status'])\nsubprocess.run(['no-such-program-here'])\n").unwrap();
    let text = "jobs:\n  j:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: ls\n      - run: python3 scripts/a.py --all\n";
    let workflow = workflow::read(text, "t.yml", &Options::default()).unwrap();
    let catalogue = sample();
    let report = check(&workflow, &catalogue, Some(&root));
    assert_eq!(tools_of_cell(&report, &catalogue, "j").get("git"), Some(&1));
    assert!(report.findings.iter().all(|f| f.what != "no-such-program-here"), "{:?}", report.findings);
}

const MULTI_LINE_STEPS: &str = include_str!("../testdata/multi-line-steps.yml");

#[test]
fn a_multi_line_argument_is_no_blocker_since_bash_hands_it_on_whole() {
    let workflow = workflow::read(MULTI_LINE_STEPS, "multi.yml", &Options::default()).unwrap();
    let report = check(&workflow, &sample(), None);
    assert!(report.findings.iter().all(|f| f.kind != Need::Script), "{:?}", report.findings);
    for job in ["test_lib_e2e_build", "rubygems"] {
        assert_eq!(report.steps_wasm[job][0].wasm, Wasm::Yes, "{job}");
    }
}

#[test]
fn a_linux_step_is_native_for_the_reason_kernel_and_names_the_line_that_lists_its_program() {
    let report = of("      - run: '@linux --until-line AZCI-KVM-OK --timeout 120 qemu-system-x86_64 -accel kvm -m 64'\n");
    let found = finding(&report, "qemu-system-x86_64");
    assert_eq!((found.verdict, found.reason, found.kvm), (Verdict::Native, Some(Reason::Kernel), true));
    assert_eq!(found.linux.as_deref(), Some("qemu-system-x86_64"));
    assert_eq!(found.note, crate::native_linux::check_note_kvm("qemu-system-x86_64"));
    assert!(found.note.ends_with("azci native allow linux qemu-system-x86_64 --repo OWNER/NAME --with kvm"), "{}", found.note);
    assert_eq!(report.findings.iter().filter(|f| f.what == "qemu-system-x86_64").count(), 1, "one finding for the program of the step");
    assert!(report.findings.iter().all(|f| f.what != "@linux"), "{:?}", report.findings);
    assert_eq!(report.jobs["a"], Verdict::Native);
}

#[test]
fn the_program_of_a_linux_step_that_is_made_up_when_the_script_runs_is_unsure() {
    let report = of("      - run: '@linux --timeout 5 $PROGRAM -x'\n");
    let found = finding(&report, "@linux");
    assert_eq!((found.verdict, found.linux.clone()), (Verdict::Unsure, None));
    assert!(found.note.contains("made up"), "{}", found.note);
}

#[test]
fn only_a_linux_step_carries_the_program_of_a_list_in_its_finding() {
    let report = of("      - run: qemu-system-x86_64 -enable-kvm -m 1G disk.img\n      - run: git status\n");
    assert!(report.findings.iter().all(|f| f.linux.is_none()), "{:?}", report.findings);
}

#[test]
fn the_files_of_one_call_read_the_indexes_of_their_image_once() {
    use crate::apt_library::tests::{library, mirror, root_of};
    let root = root_of("check-once");
    let base = mirror(&root, "amd64");
    let mut shared = Some(library(&root, &base).0);
    let (catalogue, table) = (sample(), apt::Table::builtin());
    let report = of("      - run: sudo apt-get install -y curl libc6\n");
    assert!(!report.packages.is_empty());
    for file in 0..4 {
        let summary = deep_apt(&mut shared, &report, &catalogue, &table, "ubuntu-22.04", false).unwrap_or_else(|e| panic!("file {file}: {e}"));
        assert!(summary.packages.iter().any(|p| p.name == "curl"), "file {file}");
        assert!(summary.index.starts_with("Release "), "{}", summary.index);
    }
    let counts = shared.map(|library| library.counts).unwrap_or_default();
    assert_eq!((counts.releases, counts.package_indexes_parsed, counts.contents_indexes_parsed), (2, 1, 2), "four files, one parse of each index");
}

#[test]
fn a_wake_that_cannot_be_used_is_said_by_the_check() {
    let scratch = crate::scratch::Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/azci-tests").join(format!("check-agent-{}-{}", std::process::id(), crate::clock::now_ms())));
    std::fs::create_dir_all(&*scratch).unwrap();
    assert_eq!(agent_notes(&scratch), Vec::<String>::new());
    std::fs::write(scratch.join("ci.toml"), "[agent]\nresume_command = [\"agent\"]\nmax_resume = 1\n").unwrap();
    let notes = agent_notes(&scratch);
    assert_eq!(notes.len(), 3, "{notes:?}");
    for key in ["max_resume", "resume_command"] {
        assert!(notes[..2].iter().any(|n| n.contains(&format!("{key} is not a key of azci"))), "{key}: {notes:?}");
    }
    assert_eq!(notes[2], "nobody is woken when a job ends: resume_command is not a key of azci");
}

#[test]
fn a_run_that_deploys_its_pages_itself_opens_no_action_for_it() {
    struct Closed;
    impl Actions for Closed {
        fn take(&self, action: &str, _: &str) -> Result<crate::action_live::Prepared, String> {
            Err(format!("{action} was opened"))
        }
    }
    let text = "on: push\njobs:\n  site:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/deploy-pages@v4\n";
    let workflow = workflow::read(text, "t.yml", &workflow::Options::default()).unwrap();
    let judged = |reach: Reach| check_all(&workflow, &Catalogue::default(), None, Some(&Closed), reach).jobs["site"];
    assert_eq!((judged(Reach::none().with_pages(true)), judged(Reach::none())), (Verdict::Ok, Verdict::Unsure));
}

#[test]
fn a_script_has_one_name_however_its_path_is_written() {
    for path in ["x/s.sh", "./x/s.sh", "x//s.sh", "x/./s.sh"] {
        assert_eq!(shell::one_spelling(path), "x/s.sh");
    }
    assert_eq!(shell::one_spelling("../x/s.sh"), "../x/s.sh");
    assert_eq!(shell::one_spelling("/x//s.sh"), "/x//s.sh");
}

#[test]
fn a_kept_command_is_counted_with_all_its_words() {
    let command = shell::commands(&format!("{}sort a", "A= ".repeat(1_000)), Shell::Bash).remove(0);
    assert!(size_of_command(&command) > 1_000 * size_of::<String>());
}

#[test]
fn a_check_that_left_something_out_says_so() {
    assert!(!of("      - run: sort a\n").is_cut);
    let root = scripts("cut", &[("s.sh", &"sort a\n".repeat(210))]);
    let jobs: String = (0..1_000).map(|job| format!("  job{job}:\n    runs-on: ubuntu-latest\n    steps:\n      - run: ./s.sh\n")).collect();
    assert!(with_root(&format!("on: push\njobs:\n{jobs}"), Some(&root)).is_cut);
}

/// Each step walks the script again, and nothing in it is kept: only the count of the commands ends that.
#[test]
fn a_long_script_that_many_steps_start_ends_the_check_and_the_report_says_it() {
    let root = scripts("walked", &[("s.sh", &"cd .\n".repeat(19_000))]);
    let steps = |many: usize| format!("jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n{}", "      - run: ./s.sh\n".repeat(many));
    let whole = with_root(&steps(2), Some(&root));
    assert_eq!((whole.is_cut, whole.exit_code(), whole.classes[0].found.contains(&None)), (false, 0, false));
    let cut = with_root(&steps(MOST_WALKED / 19_000 + 2), Some(&root));
    assert_eq!((cut.is_cut, cut.exit_code(), cut.classes[0].found.contains(&None)), (true, 3, true));
    // also behind more notes than a report keeps
    assert_eq!(cut.diagnostics.first().map(String::as_str), Some(CUT));
}

#[test]
fn a_command_that_is_not_read_makes_the_kinds_of_the_job_unknown() {
    let long = format!("{}cargo build\n", "cd .\n".repeat(20_000));
    let deep: Vec<(String, String)> = (0..7).map(|n| (format!("d{n}.sh"), format!("./d{}.sh\n", n + 1))).chain([("d7.sh".to_string(), "cargo build\n".to_string())]).collect();
    let files: Vec<(&str, &str)> = deep.iter().map(|(name, text)| (name.as_str(), text.as_str())).chain([("long.sh", long.as_str())]).collect();
    let root = scripts("unread", &files);
    for script in ["long.sh", "d0.sh"] {
        let report = with_root(&format!("jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: ./{script}\n"), Some(&root));
        assert!(report.classes[0].found.contains(&None), "{script}: {:?}", report.classes[0]);
    }
}

#[test]
fn the_commands_before_a_program_are_looked_through_until_the_room_is_used_up() {
    let ran = |step: Option<usize>, text: &str| Evidence { job: "j".to_string(), cell: "j".to_string(), step, via: None, text: text.to_string(), judgement: Judgement::known(Class::Builder, "it builds"), counted: None };
    let commands = [ran(Some(0), "make one"), ran(Some(1), "make two"), ran(None, "make three"), ran(Some(2), "ls")];
    let look = Cell::new(1_000);
    let last = |what: &str| last_before(&commands, &look, &|text, class| text.contains(what) && class == Some(Class::Builder));
    assert_eq!((last("make"), last("one"), last("four")), (Some((1, "make two".to_string())), Some((0, "make one".to_string())), None));
    // each of them took its bytes, and a program that is looked for later finds what made it no more
    while look.get() > 0 {
        let _ = last("four");
    }
    assert_eq!(last("make"), None);
}

/// Each step finds the programs of the Python script that it starts, and a line that starts it again finds them no second time.
#[test]
fn a_python_script_is_walked_once_for_each_step() {
    let root = scripts("python-once", &[("a.py", "subprocess.run(['git', 'log'])\n")]);
    let text = "jobs:\n  j:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: |\n          python3 a.py\n          python3 ./a.py --all\n      - run: python3 a.py\n";
    let report = with_root(text, Some(&root));
    let steps: Vec<_> = report.findings.iter().filter(|finding| finding.what == "git" && finding.via.as_deref() == Some("a.py")).map(|finding| finding.step).collect();
    assert_eq!(steps, [Some(0), Some(1)]);
}

#[cfg(unix)]
#[test]
fn a_script_that_is_a_link_out_of_the_checkout_is_none_of_it() {
    let root = scripts("links", &[("real.sh", "make\n")]);
    let private = Scratch::new(root.with_extension("private"));
    fs::write(&*private, "the-secret-word\n").unwrap();
    std::os::unix::fs::symlink(&*private, root.join("out.sh")).unwrap();
    std::os::unix::fs::symlink("real.sh", root.join("in.sh")).unwrap();
    let files = Scripts::of(&root);
    assert_eq!((files.text("out.sh"), files.state("out.sh")), (None, PathState::Missing));
    assert_eq!((files.text("./in.sh").as_deref(), files.state("in.sh")), (Some("make\n"), PathState::Script));
}
