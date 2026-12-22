//! What a job needs besides its programs: artifacts, outputs, network, secrets and the context of the run.

use std::{
    fs,
    path::Path,
};

use super::*;
use crate::scratch::Scratch;
use crate::{
    catalogue::Catalogue,
    check::check,
    shell::{self, Shell},
    workflow::{self, Options},
};

fn commands(text: &str) -> Vec<Command> {
    shell::commands(text, Shell::Bash)
}

fn network(text: &str) -> Vec<String> {
    commands(text).iter().filter_map(network_of).collect()
}

fn report_of(text: &str, root: Option<&Path>) -> crate::check::Report {
    let options = Options { root: root.map(Path::to_path_buf), ..Options::default() };
    let workflow = workflow::read(text, "t.yml", &options).unwrap();
    check(&workflow, &Catalogue::default(), root)
}

fn checkout(name: &str, files: &[(&str, &str)]) -> Scratch {
    let root = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-ready-{name}-{}", std::process::id())));
    for (file, text) in files {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    root
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn a_name_of_an_expression_says_what_it_asks_of_the_run() {
    assert_eq!(classify("secrets.NPM_TOKEN"), Some((Ask::Secret, "NPM_TOKEN".to_string())));
    assert_eq!(classify("needs.codegen.outputs.tree"), Some((Ask::Output, "codegen".to_string())));
    assert_eq!(classify("github.event.inputs.run_mode"), Some((Ask::Context, "github.event.inputs.run_mode".to_string())));
    assert_eq!(classify("inputs.path"), Some((Ask::Context, "inputs.path".to_string())));
    assert_eq!(classify("vars.REGION"), Some((Ask::Context, "vars.REGION".to_string())));
    assert_eq!(classify("github.run_number"), Some((Ask::Context, "github.run_number".to_string())));
    // what a node or the job has itself
    for known in ["github.repository", "github.sha", "github.ref", "github.ref_name", "github.workspace", "env.CACHE_BUST", "matrix.os", "runner.os", "steps.x.outputs.y", "job.status"] {
        assert_eq!(classify(known), None, "{known}");
    }
    // a name that goes deeper under what a node knows is not known
    assert_eq!(classify("github.ref.x").map(|c| c.0), Some(Ask::Context));
}

#[test]
fn the_names_of_the_reference_table_are_the_names_classify_answers_for() {
    // the page script of the tools site is made from this table
    for (name, kind) in REFERENCE_MARKERS.iter() {
        let ask = classify(&format!("{name}.a.b")).map(|c| c.0);
        let want = if *kind == "secret" { Ask::Secret } else { Ask::Context };
        assert_eq!(ask, Some(want), "{name}");
    }
    for own in ["env", "matrix", "runner", "steps", "job", "strategy"] {
        assert!(!REFERENCE_MARKERS.iter().any(|(name, _)| *name == own), "{own}");
        assert_eq!(classify(&format!("{own}.a.b")), None, "{own}");
    }
}

#[test]
fn the_variables_of_github_that_a_node_does_not_set_are_found() {
    let found = Scope::default().missing_variables("echo x $GITHUB_RUN_NUMBER >> \"$GITHUB_STEP_SUMMARY\"; echo ${RUNNER_TEMP}/a ${RUNNER_PERFLOG}/b $GITHUB_SHA $GITHUB_REPOSITORY $GITHUB_REF_NAME");
    assert_eq!(found, vec!["GITHUB_RUN_NUMBER".to_string(), "RUNNER_PERFLOG".to_string()]);
    // a default is not a need
    assert!(Scope::default().missing_variables("if [ -n \"${GITHUB_ACTIONS:-}\" ]; then :; fi").is_empty());
    assert!(Scope::default().missing_variables("echo $HOME $PATH $GITHUBX").is_empty());
}

#[test]
fn commands_that_reach_out_are_found() {
    assert_eq!(network("curl -fsSL https://x.test/a | sh"), vec!["curl".to_string()]);
    assert_eq!(network("python3 -m pip install --quiet pillow"), vec!["pip install".to_string()]);
    assert_eq!(network("pip install x && npm ci"), vec!["pip install".to_string(), "npm ci".to_string()]);
    assert_eq!(network("git clone x y; git -C y fetch --depth 1"), vec!["git clone".to_string(), "git fetch".to_string()]);
    assert_eq!(network("cargo vendor --locked --versioned-dirs vendor"), vec!["cargo vendor".to_string()]);
    assert_eq!(network("cargo install cargo-vet"), vec!["cargo install".to_string()]);
    assert_eq!(network("rustup target add wasm32-unknown-unknown"), vec!["rustup target".to_string()]);
    assert_eq!(network("sudo apt-get install -y libssl-dev"), vec!["apt-get install".to_string()]);
    assert_eq!(network("npm publish --access public"), vec!["npm publish".to_string()]);
}

#[test]
fn commands_that_stay_on_the_machine_are_not_found() {
    for text in [
        "cargo build --release && cargo test -p x && cargo check --target wasm32-unknown-unknown",
        "git status; git diff --stat; git add .; git commit -m x; git rev-parse HEAD; git checkout -b main",
        "npm run build && npm test",
        "rustup show; rustup which cargo",
        "python3 scripts/check.py && bash scripts/x.sh && sort a | uniq",
        "echo curl; ls",
    ] {
        assert!(network(text).is_empty(), "{text}: {:?}", network(text));
    }
}

#[test]
fn a_pattern_with_a_star_fits_the_names_it_stands_for() {
    assert!(glob("codegen-tree-*", "codegen-tree-Linux"));
    assert!(glob("codegen-tree-Linux", "codegen-tree-Linux"));
    assert!(glob("*", "anything"));
    assert!(glob("a*c*e", "abcde"));
    assert!(!glob("codegen-tree-*", "tree-Linux"));
    assert!(!glob("a*b", "abc"));
    assert!(!glob("exact", "exactly"));
}

#[test]
fn a_job_with_nothing_else_to_ask_is_ready() {
    let report = report_of(
        "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - uses: actions/checkout@v4\n      - run: cargo test -p x\n      - uses: actions/upload-artifact@v4\n        with:\n          name: out\n          path: out\n",
        None,
    );
    assert!(report.readiness["a"].ready(), "{:?}", report.readiness["a"]);
    assert_eq!(report.readiness["a"].label(), "ready");
}

#[test]
fn a_job_that_downloads_an_artifact_is_ready_after_the_job_that_uploads_it() {
    let text = "jobs:
  make:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/upload-artifact@v4
        with:
          name: tree-${{ runner.os }}
          path: t
  use:
    needs: [make]
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/download-artifact@v4
        with:
          name: tree-Linux
  alone:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/download-artifact@v4
        with:
          name: nobody-makes-this
";
    let report = report_of(text, None);
    assert_eq!(report.readiness["use"].after, set(&["make"]));
    assert_eq!(report.readiness["use"].label(), "ready after make");
    assert!(!report.readiness["use"].ready());
    assert!(report.readiness["make"].ready());
    assert!(report.readiness["alone"].after.is_empty());
    assert_eq!(report.readiness["alone"].context, set(&["artifact nobody-makes-this: no job of this file makes it"]));
}

#[test]
fn a_download_without_a_name_takes_what_the_jobs_it_waits_for_upload() {
    let text = "jobs:
  one:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/upload-artifact@v4
        with:
          name: a
  two:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/upload-artifact@v4
        with:
          name: b
  all:
    needs: [one]
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/download-artifact@v4
";
    let report = report_of(text, None);
    assert_eq!(report.readiness["all"].after, set(&["one"]));
}

#[test]
fn a_download_of_another_run_needs_that_run() {
    let text = "jobs:
  a:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/download-artifact@v4
        with:
          name: x
          run-id: 12345
          github-token: abc
";
    let report = report_of(text, None);
    assert_eq!(report.readiness["a"].context, set(&["artifact x of another run"]));
}

#[test]
fn a_local_action_passes_its_inputs_to_the_artifact_it_downloads() {
    let root = checkout(
        "tree",
        &[(
            ".github/actions/tree/action.yml",
            "name: t\ninputs:\n  os:\n    required: true\n  path:\n    default: target/codegen\nruns:\n  using: composite\n  steps:\n    - uses: actions/download-artifact@v4\n      with:\n        name: tree-${{ inputs.os }}\n    - shell: bash\n      env:\n        TREE_PATH: ${{ inputs.path }}\n      run: tar -xf t.tar -C \"$TREE_PATH\"\n",
        )],
    );
    let text = "jobs:
  codegen:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/upload-artifact@v4
        with:
          name: tree-${{ runner.os }}
  check:
    needs: [codegen]
    runs-on: ubuntu-22.04
    steps:
      - uses: ./.github/actions/tree
        with:
          os: ${{ runner.os }}
";
    let report = report_of(text, Some(&root));
    // the input is known: no context is asked for, the tree comes from the other job
    assert_eq!(report.readiness["check"].after, set(&["codegen"]));
    assert!(report.readiness["check"].context.is_empty(), "{:?}", report.readiness["check"]);
    assert!(report.readiness["codegen"].ready());
}

#[test]
fn an_input_nobody_passes_is_context() {
    let root = checkout(
        "input",
        &[(
            ".github/actions/needs-input/action.yml",
            "name: t\ninputs:\n  token:\n    required: true\nruns:\n  using: composite\n  steps:\n    - shell: bash\n      run: echo ${{ inputs.token }}\n",
        )],
    );
    let text = "jobs:
  a:
    runs-on: ubuntu-22.04
    steps:
      - uses: ./.github/actions/needs-input
";
    let report = report_of(text, Some(&root));
    assert_eq!(report.readiness["a"].context, set(&["inputs.token"]));
}

#[test]
fn secrets_are_named_where_they_are_read() {
    let text = "env:
  WORKFLOW: ${{ secrets.WIDE }}
jobs:
  a:
    runs-on: ubuntu-22.04
    env:
      TOKEN: ${{ secrets.JOB_TOKEN }}
    steps:
      - run: echo hello
        env:
          STEP: ${{ secrets.STEP_TOKEN }}
      - run: git push \"https://${{ secrets.PAT }}@github.com/x/y.git\"
      - uses: some/action@v1
        with:
          key: ${{ secrets.WITH_KEY }}
  b:
    runs-on: ubuntu-22.04
    steps:
      - run: echo nothing
";
    let report = report_of(text, None);
    assert_eq!(report.readiness["a"].secrets, set(&["JOB_TOKEN", "PAT", "STEP_TOKEN", "WIDE", "WITH_KEY"]));
    assert_eq!(report.readiness["b"].secrets, set(&["WIDE"]));
    assert!(report.readiness["a"].label().starts_with("needs network"), "{}", report.readiness["a"].label());
    assert!(report.readiness["a"].label().contains("needs secret JOB_TOKEN, PAT"));
}

#[test]
fn the_context_of_a_dispatch_and_the_outputs_of_other_jobs_are_found() {
    let text = "jobs:
  plan:
    runs-on: ubuntu-22.04
    outputs:
      mode: x
    steps:
      - run: echo hi
  gate:
    needs: [plan]
    runs-on: ubuntu-22.04
    env:
      RUN_MODE: ${{ github.event.inputs.run_mode }}
      MODE: ${{ needs.plan.outputs.mode }}
    steps:
      - run: echo \"$RUN_MODE $MODE $GITHUB_RUN_NUMBER\" >> \"$GITHUB_STEP_SUMMARY\"
      - if: github.event_name == 'push'
        run: echo only an if is not a need
";
    let report = report_of(text, None);
    let gate = &report.readiness["gate"];
    assert_eq!(gate.after, set(&["plan"]));
    // the inputs of an event are empty in a push: they are worked out, not asked for
    assert_eq!(gate.context, set(&["$GITHUB_RUN_NUMBER"]));
    assert!(gate.label().contains("needs context"));
    assert!(report.readiness["plan"].ready());
}

#[test]
fn a_run_is_judged_as_a_push_and_a_part_that_can_be_worked_out_asks_nothing() {
    let text = "env:
  BUST: ${{ github.event.inputs.cache_bust == 'true' && github.run_number || '' }}
jobs:
  quiet:
    runs-on: ubuntu-22.04
    steps:
      - run: echo \"mode '${{ github.event.inputs.run_mode }}' on ${{ github.event_name }}\"
  loud:
    runs-on: ubuntu-22.04
    env:
      ID: ${{ github.run_number }}
      WHERE: ${{ vars.REGION }}
    steps:
      - run: echo \"${{ github.event.inputs.cache_bust != 'true' || github.run_number }}\"
";
    let report = report_of(text, None);
    assert!(report.readiness["quiet"].ready(), "{}", report.readiness["quiet"].label());
    assert_eq!(report.readiness["loud"].context, set(&["github.run_number", "vars.REGION"]));
    assert!(report.json()["ready"]["assumes"].as_str().unwrap().contains("a push"));
    assert!(report.judged.starts_with("a push") || report.judged.starts_with("push"), "{}", report.judged);
}

#[test]
fn a_job_that_reads_the_whole_needs_context_waits_for_the_jobs_it_lists() {
    let text = "jobs:
  one:
    runs-on: ubuntu-22.04
    steps:
      - run: echo one
  two:
    runs-on: ubuntu-22.04
    steps:
      - run: echo two
  gate:
    needs: [one, two]
    runs-on: ubuntu-22.04
    env:
      NEEDS: ${{ toJSON(needs) }}
    steps:
      - run: echo \"$NEEDS\"
";
    let report = report_of(text, None);
    assert_eq!(report.readiness["gate"].after, set(&["one", "two"]));
    assert_eq!(report.readiness["gate"].label(), "ready after one, two");
    assert!(report.readiness["one"].ready());
}

#[test]
fn an_upload_with_a_made_up_name_counts_only_when_no_other_job_makes_the_artifact() {
    let text = "jobs:
  exact:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/upload-artifact@v4
        with:
          name: tree-Linux
          path: tree
  anything:
    runs-on: ubuntu-22.04
    steps:
      - id: store
        run: echo \"name=x\" >> \"$GITHUB_OUTPUT\"
      - uses: actions/upload-artifact@v4
        with:
          name: ${{ steps.store.outputs.name }}
          path: x
  use_tree:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/download-artifact@v4
        with:
          name: tree-Linux
  use_other:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/download-artifact@v4
        with:
          name: stored
";
    let report = report_of(text, None);
    assert_eq!(report.readiness["use_tree"].after, set(&["exact"]), "{}", report.readiness["use_tree"].label());
    assert_eq!(report.readiness["use_other"].after, set(&["anything"]), "{}", report.readiness["use_other"].label());
}

#[test]
fn a_checkout_of_another_repository_needs_the_network() {
    let text = "jobs:
  a:
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/checkout@v4
      - uses: actions/checkout@v4
        with:
          repository: owner/other
          path: other
";
    let report = report_of(text, None);
    assert_eq!(report.readiness["a"].network, set(&["checkout of owner/other"]));
}

#[test]
fn the_report_groups_the_jobs_by_what_holds_them_up() {
    let text = "jobs:
  tools:
    runs-on: ubuntu-22.04
    steps:
      - run: sudo apt-get install -y x
  free:
    runs-on: ubuntu-22.04
    steps:
      - run: echo ok
  net:
    runs-on: ubuntu-22.04
    steps:
      - run: curl https://x.test
";
    let options = Options::default();
    let workflow = workflow::read(text, "t.yml", &options).unwrap();
    let catalogue = Catalogue::from_manifest(&fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/tools.json.sample")).unwrap(), "tools.json").unwrap();
    let report = check(&workflow, &catalogue, None);
    let groups = report.ready_groups();
    assert_eq!(groups["tools"], vec!["tools"]);
    assert_eq!(groups["needs network"], vec!["net"]);
    assert_eq!(report.ready_jobs(), vec!["free"]);
    let json = report.json();
    assert_eq!(json["ready"]["ready"], serde_json::json!(["free"]));
    assert_eq!(json["ready"]["jobs"]["net"]["state"], "needs network (curl)");
    assert_eq!(json["ready"]["jobs"]["tools"]["ready"], false);
    assert_eq!(report.ready_label("net"), "needs network (curl)");
}

fn master() -> crate::check::Report {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/rust.yml.master");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let options = Options { root: Some(root.clone()), ..Options::default() };
    let workflow = workflow::read_file(&file, &options).unwrap();
    check(&workflow, &Catalogue::default(), Some(&root))
}

#[test]
fn the_jobs_of_master_that_start_alone_are_ready_and_the_others_say_what_they_wait_for() {
    let report = master();
    for key in ["layout_feature_check", "no_std_check", "test_lib_e2e_build"] {
        assert!(report.readiness[key].ready(), "{key}: {}", report.readiness[key].label());
    }
    // the bindings come from the job that made them
    let wasm = &report.readiness["wasm32_check"];
    assert!(!wasm.ready());
    assert_eq!(wasm.after, set(&["codegen_linux"]), "{}", wasm.label());
    assert_eq!(wasm.label(), "ready after codegen_linux");
    // a push run has no event inputs: only the secret is left of what docs_lock asks
    assert!(report.readiness["docs_lock"].context.is_empty(), "{}", report.readiness["docs_lock"].label());
    // the gate reads the result of every job it lists
    assert!(report.readiness["release_gate"].after.contains("wasm32_check"), "{}", report.readiness["release_gate"].label());
    assert!(!report.readiness["release_gate"].ready());
    assert!(report.readiness["test_lib_e2e"].after.contains("test_lib_e2e_build"), "{}", report.readiness["test_lib_e2e"].label());
    // secrets are named, never read
    assert!(report.readiness["go"].secrets.contains("AZUL_GO_PAT"));
    assert!(report.readiness["npm"].secrets.contains("NPM_TOKEN"));
    assert!(report.readiness["docs_lock"].secrets.contains("DOCS_LOCK_HASH"));
    assert!(report.readiness["content_state_lint"].network.iter().any(|n| n.starts_with("pip")), "{}", report.readiness["content_state_lint"].label());
}
