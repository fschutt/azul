use std::path::Path;

use super::*;

fn read_text(text: &str) -> Workflow {
    read(text, "test.yml", &Options::default()).unwrap()
}

/// The checkout this crate is in: it has `.github/actions` with the real local actions.
fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn with_checkout() -> Options {
    Options { root: Some(checkout()), facts: Context::new() }
}

fn fixture() -> Workflow {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/rust.yml.master");
    read_file(&file, &with_checkout()).unwrap()
}

fn ids(workflow: &Workflow) -> Vec<&str> {
    workflow.jobs.iter().map(|j| j.id.as_str()).collect()
}

fn job<'a>(workflow: &'a Workflow, id: &str) -> &'a Job {
    workflow.jobs.iter().find(|j| j.id == id).unwrap_or_else(|| panic!("no job {id}"))
}

#[test]
fn a_job_has_its_steps_and_needs() {
    let workflow = read_text(
        "name: T\non: [push, pull_request]\nenv:\n  A: one\njobs:\n  first:\n    runs-on: ubuntu-22.04\n    \
         timeout-minutes: 30\n    steps:\n      - uses: actions/checkout@v4\n      - name: Build\n        \
         run: cargo build\n        working-directory: sub\n        env:\n          B: two\n  second:\n    \
         needs: first\n    runs-on: windows-2022\n    steps:\n      - run: echo hi\n  third:\n    \
         needs: [first, second]\n    runs-on: macos-15\n    steps: []\n",
    );
    assert_eq!(workflow.name, "T");
    assert_eq!(workflow.events, ["push", "pull_request"]);
    assert_eq!(workflow.defined_jobs, 3);
    assert_eq!(ids(&workflow), ["first", "second", "third"]);
    assert_eq!(job(&workflow, "second").needs, ["first"]);
    assert_eq!(job(&workflow, "third").needs, ["first", "second"]);
    let first = job(&workflow, "first");
    assert_eq!(first.timeout_minutes, Some(30));
    assert_eq!(first.steps.len(), 2);
    assert_eq!(first.env.get("A").map(String::as_str), Some("one"));
    assert!(matches!(
        &first.steps[0].what,
        What::Uses { action, version, .. } if action == "actions/checkout" && version == "v4"
    ));
    let build = &first.steps[1];
    assert_eq!(build.name, "Build");
    assert_eq!(build.working_directory.as_deref(), Some("sub"));
    assert_eq!(build.env.get("B").map(String::as_str), Some("two"));
    assert!(matches!(&build.what, What::Run { script, shell: None } if script == "cargo build"));
}

#[test]
fn the_events_can_be_a_mapping_or_a_word() {
    let a = read_text("on:\n  push:\n    branches: [main]\n  workflow_dispatch:\njobs:\n  j:\n    runs-on: x\n");
    assert_eq!(a.events, ["push", "workflow_dispatch"]);
    let b = read_text("on: push\njobs:\n  j:\n    runs-on: x\n");
    assert_eq!(b.events, ["push"]);
}

#[test]
fn the_platform_comes_from_runs_on() {
    let p = |label: &str| Platform::from_labels(&[label.to_string()]).short();
    assert_eq!(p("ubuntu-22.04"), "linux/x64");
    assert_eq!(p("ubuntu-24.04"), "linux/x64");
    assert_eq!(p("ubuntu-24.04-arm"), "linux/arm64");
    assert_eq!(p("macos-15"), "macos/arm64");
    assert_eq!(p("macos-14"), "macos/arm64");
    assert_eq!(p("macos-13"), "macos/x64");
    assert_eq!(p("macos-15-intel"), "macos/x64");
    assert_eq!(p("macos-latest-large"), "macos/x64");
    assert_eq!(p("windows-2022"), "windows/x64");
    assert_eq!(p("windows-11-arm"), "windows/arm64");
    assert_eq!(p("something-else"), "?/?");
    let own = Platform::from_labels(&["self-hosted".to_string(), "linux".to_string(), "ARM64".to_string()]);
    assert_eq!(own.short(), "linux/arm64");
    assert_eq!(own.label, "self-hosted,linux,ARM64");
    assert_eq!(own.runner_os(), Some("Linux"));
}

#[test]
fn runs_on_can_be_a_list_or_a_mapping_or_the_matrix() {
    let workflow = read_text(
        "jobs:\n  a:\n    runs-on: [self-hosted, macOS, ARM64]\n    steps: []\n  b:\n    runs-on:\n      \
         group: big\n      labels: ubuntu-22.04\n    steps: []\n  c:\n    strategy:\n      matrix:\n        \
         os: [ubuntu-22.04, windows-2022]\n    runs-on: ${{ matrix.os }}\n    steps: []\n  d:\n    \
         runs-on: ${{ github.event.inputs.runner }}\n    steps: []\n",
    );
    assert_eq!(job(&workflow, "a").platform.short(), "macos/arm64");
    assert_eq!(job(&workflow, "b").platform.short(), "linux/x64");
    assert_eq!(job(&workflow, "c (ubuntu-22.04)").platform.short(), "linux/x64");
    assert_eq!(job(&workflow, "c (windows-2022)").platform.short(), "windows/x64");
    assert_eq!(job(&workflow, "d").platform.os, Os::Unknown);
    assert_eq!(job(&workflow, "c (windows-2022)").runs_on, "${{ matrix.os }}");
}

#[test]
fn a_matrix_is_the_product_of_its_axes() {
    let workflow = read_text(
        "jobs:\n  t:\n    runs-on: ubuntu-22.04\n    strategy:\n      matrix:\n        os: [a, b]\n        \
         n: [1, 2, 3]\n    steps:\n      - run: echo ${{ matrix.os }} ${{ matrix.n }}\n",
    );
    assert_eq!(workflow.defined_jobs, 1);
    assert_eq!(workflow.jobs.len(), 6);
    assert_eq!(workflow.jobs[0].id, "t (a, 1)");
    assert_eq!(workflow.jobs[5].id, "t (b, 3)");
    assert_eq!(workflow.jobs[5].matrix, [("os".to_string(), "b".to_string()), ("n".to_string(), "3".to_string())]);
    // the cell is put into the command
    assert!(matches!(&workflow.jobs[5].steps[0].what, What::Run { script, .. } if script == "echo b 3"));
    assert!(workflow.diagnostics.is_empty());
}

#[test]
fn exclude_removes_the_cells_it_describes() {
    let workflow = read_text(
        "jobs:\n  t:\n    runs-on: x\n    strategy:\n      matrix:\n        os: [a, b]\n        n: [1, 2]\n        \
         exclude:\n          - os: a\n            n: 2\n          - n: 9\n    steps: []\n",
    );
    assert_eq!(ids(&workflow), ["t (a, 1)", "t (b, 1)", "t (b, 2)"]);
}

#[test]
fn include_adds_to_the_cells_it_fits_and_else_makes_a_new_one() {
    let workflow = read_text(
        "jobs:\n  t:\n    runs-on: x\n    strategy:\n      matrix:\n        os: [a, b]\n        include:\n          \
         - os: a\n            extra: x\n          - os: c\n            extra: new\n          - flag: all\n    steps: []\n",
    );
    // `flag` fits every cell, `os: a` gets `extra`, `os: c` fits none
    assert_eq!(workflow.jobs.len(), 3);
    let a = job(&workflow, "t (a, x, all)");
    assert!(a.matrix.iter().any(|(k, v)| k == "extra" && v == "x"));
    assert!(a.matrix.iter().any(|(k, v)| k == "flag" && v == "all"));
    let b = job(&workflow, "t (b, all)");
    assert!(!b.matrix.iter().any(|(k, _)| k == "extra"));
    let c = job(&workflow, "t (c, new)");
    assert!(!c.matrix.iter().any(|(k, _)| k == "flag"));
}

#[test]
fn a_matrix_of_includes_only_has_one_cell_for_each() {
    let workflow = read_text(
        "jobs:\n  t:\n    runs-on: ${{ matrix.runner }}\n    strategy:\n      matrix:\n        include:\n          \
         - runner: ubuntu-22.04\n            name: linux\n          - runner: macos-15\n            name: mac\n          \
         - runner: windows-2022\n            name: win\n    steps: []\n",
    );
    assert_eq!(ids(&workflow), ["t (ubuntu-22.04, linux)", "t (macos-15, mac)", "t (windows-2022, win)"]);
    assert_eq!(workflow.jobs[1].platform.short(), "macos/arm64");
}

#[test]
fn a_matrix_made_up_at_run_time_is_one_job() {
    let workflow = read_text(
        "jobs:\n  t:\n    runs-on: ubuntu-22.04\n    strategy:\n      matrix: ${{ fromJSON(needs.x.outputs.m) }}\n    \
         steps:\n      - if: matrix.os == 'a'\n        run: echo\n  u:\n    runs-on: ubuntu-22.04\n    \
         strategy:\n      matrix:\n        os: ${{ fromJSON(needs.x.outputs.os) }}\n    steps: []\n",
    );
    assert_eq!(ids(&workflow), ["t", "u"]);
    // its cell is not known, so what depends on it is not either
    assert_eq!(workflow.jobs[0].steps[0].condition, Tri::Unknown);
}

#[test]
fn an_axis_made_up_at_run_time_leaves_the_cells_of_the_others() {
    let workflow = read_text(
        "jobs:\n  t:\n    runs-on: ${{ matrix.os }}\n    strategy:\n      matrix:\n        os: [ubuntu-22.04, macos-15]\n        \
         family: ${{ fromJSON(needs.x.outputs.f) }}\n    steps:\n      - if: matrix.family.key == 'a'\n        run: echo\n",
    );
    assert_eq!(ids(&workflow), ["t (ubuntu-22.04)", "t (macos-15)"]);
    assert_eq!(workflow.jobs[1].platform.short(), "macos/arm64");
    // the axis that is not known stays not known
    assert_eq!(workflow.jobs[0].steps[0].condition, Tri::Unknown);
    assert!(workflow.diagnostics.iter().any(|d| d.contains("made up when the run starts")), "{:?}", workflow.diagnostics);
}

#[test]
fn a_matrix_with_too_many_cells_is_cut_with_a_diagnostic() {
    let axis = |name: &str| format!("        {name}: [{}]\n", (0..20).map(|n| n.to_string()).collect::<Vec<_>>().join(","));
    let text = format!(
        "jobs:\n  big:\n    runs-on: x\n    strategy:\n      matrix:\n{}{}    steps: []\n  small:\n    runs-on: x\n    steps: []\n",
        axis("a"),
        axis("b"),
    );
    let workflow = read_text(&text);
    // 400 cells: one job whose cell is not known, and a line that says why
    assert_eq!(ids(&workflow), ["big", "small"]);
    assert!(workflow.diagnostics.iter().any(|d| d.contains("big") && d.contains("400")));
}

#[test]
fn an_include_that_adds_cells_beyond_the_limit_is_cut() {
    let mut text = String::from("jobs:\n  t:\n    runs-on: x\n    strategy:\n      matrix:\n        include:\n");
    for n in 0..(MOST_CELLS + 5) {
        text.push_str(&format!("          - n: {n}\n"));
    }
    text.push_str("    steps: []\n");
    let workflow = read_text(&text);
    assert_eq!(workflow.jobs.len(), 1);
    assert!(workflow.diagnostics.iter().any(|d| d.contains("cells")));
}

#[test]
fn needs_of_a_matrix_job_are_all_its_cells() {
    let workflow = read_text(
        "jobs:\n  build:\n    runs-on: x\n    strategy:\n      matrix:\n        os: [a, b]\n    steps: []\n  \
         pack:\n    needs: build\n    runs-on: x\n    steps: []\n  nothing:\n    needs: [missing]\n    runs-on: x\n    steps: []\n",
    );
    assert_eq!(job(&workflow, "pack").needs, ["build (a)", "build (b)"]);
    assert!(job(&workflow, "nothing").needs.is_empty());
    assert!(workflow.diagnostics.iter().any(|d| d.contains("missing")));
}

#[test]
fn an_if_is_worked_out_where_the_matrix_and_the_platform_decide() {
    let workflow = read_text(
        "env:\n  SCRIPTING: 'true'\njobs:\n  t:\n    runs-on: ${{ matrix.os }}\n    strategy:\n      matrix:\n        \
         os: [ubuntu-22.04, macos-15]\n    steps:\n      - run: a\n        if: matrix.os == 'macos-15'\n      - run: b\n        \
         if: runner.os == 'Linux'\n      - run: c\n        if: always()\n      - run: d\n        if: env.SCRIPTING == 'true'\n      \
         - run: e\n        if: github.event_name == 'push'\n      - run: f\n        if: steps.x.outputs.y == 'z' && matrix.os == 'nope'\n      \
         - run: g\n",
    );
    let linux = &job(&workflow, "t (ubuntu-22.04)").steps;
    let mac = &job(&workflow, "t (macos-15)").steps;
    let tri = |steps: &[Step]| steps.iter().map(|s| s.condition).collect::<Vec<_>>();
    use Tri::{False, True, Unknown};
    assert_eq!(tri(linux), [False, True, True, True, Unknown, False, True]);
    assert_eq!(tri(mac), [True, False, True, True, Unknown, False, True]);
    assert_eq!(linux.iter().filter(|s| s.conditional).count(), 6);
}

#[test]
fn the_env_of_a_step_is_not_there_for_its_own_if() {
    let workflow = read_text(
        "jobs:\n  t:\n    runs-on: x\n    steps:\n      - run: a\n        env:\n          K: v\n        if: env.K == 'v'\n",
    );
    assert_eq!(workflow.jobs[0].steps[0].condition, Tri::Unknown);
}

#[test]
fn an_if_of_a_job_is_worked_out_like_that_of_a_step() {
    let workflow = read_text(
        "jobs:\n  a:\n    if: github.event_name == 'push'\n    runs-on: x\n    steps: []\n  b:\n    if: false\n    runs-on: x\n    steps: []\n  \
         c:\n    if: ${{ always() }}\n    runs-on: x\n    steps: []\n  d:\n    runs-on: x\n    steps: []\n",
    );
    assert_eq!(job(&workflow, "a").condition, Tri::Unknown);
    assert_eq!(job(&workflow, "b").condition, Tri::False);
    assert_eq!(job(&workflow, "c").condition, Tri::True);
    assert!(job(&workflow, "a").conditional);
    assert!(!job(&workflow, "d").conditional);
    assert_eq!(job(&workflow, "d").condition, Tri::True);
}

#[test]
fn the_facts_of_a_run_decide_an_if() {
    let mut facts = Context::new();
    facts.set("github.event_name", Value::Text("push".to_string()));
    let options = Options { root: None, facts };
    let workflow = read(
        "jobs:\n  a:\n    if: github.event_name == 'push'\n    runs-on: x\n    steps: []\n  b:\n    \
         if: github.event_name == 'schedule'\n    runs-on: x\n    steps: []\n",
        "t.yml",
        &options,
    )
    .unwrap();
    assert_eq!(job(&workflow, "a").condition, Tri::True);
    assert_eq!(job(&workflow, "b").condition, Tri::False);
}

#[test]
fn defaults_give_the_shell_and_the_folder_of_a_step() {
    let workflow = read_text(
        "defaults:\n  run:\n    shell: bash\njobs:\n  a:\n    runs-on: windows-2022\n    defaults:\n      run:\n        \
         working-directory: sub\n    steps:\n      - run: x\n      - run: y\n        shell: pwsh\n        working-directory: other\n",
    );
    let steps = &workflow.jobs[0].steps;
    assert!(matches!(&steps[0].what, What::Run { shell: Some(s), .. } if s == "bash"));
    assert_eq!(steps[0].working_directory.as_deref(), Some("sub"));
    assert!(matches!(&steps[1].what, What::Run { shell: Some(s), .. } if s == "pwsh"));
    assert_eq!(steps[1].working_directory.as_deref(), Some("other"));
}

#[test]
fn env_is_read_as_text_and_what_is_made_up_stays_out() {
    let workflow = read_text(
        "env:\n  N: 3\n  FLAG: true\njobs:\n  a:\n    runs-on: x\n    env:\n      TOKEN: ${{ secrets.TOKEN }}\n      \
         FROM_W: ${{ env.N }}-x\n    steps: []\n",
    );
    let env = &workflow.jobs[0].env;
    assert_eq!(env.get("N").map(String::as_str), Some("3"));
    assert_eq!(env.get("FLAG").map(String::as_str), Some("true"));
    assert!(!env.contains_key("TOKEN"));
    assert_eq!(env.get("FROM_W").map(String::as_str), Some("3-x"));
}

#[test]
fn a_step_with_nothing_to_run_is_nothing() {
    let workflow = read_text("jobs:\n  a:\n    runs-on: x\n    steps:\n      - name: only a name\n");
    assert_eq!(workflow.jobs[0].steps[0].what, What::Nothing);
}

#[test]
fn a_reusable_workflow_and_a_container_are_noted() {
    let workflow = read_text(
        "jobs:\n  r:\n    uses: ./.github/workflows/demos.yml\n    with:\n      x: 1\n  c:\n    runs-on: ubuntu-22.04\n    \
         container: debian:12\n    services:\n      db:\n        image: postgres\n    steps: []\n",
    );
    assert_eq!(job(&workflow, "r").reusable.as_deref(), Some("./.github/workflows/demos.yml"));
    assert!(job(&workflow, "r").steps.is_empty());
    assert!(job(&workflow, "c").container);
    assert!(job(&workflow, "c").services);
}

#[test]
fn a_local_composite_action_is_read_from_the_checkout() {
    let workflow = read(
        "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - uses: ./.github/actions/codegen-tree\n        with:\n          os: Linux\n",
        "t.yml",
        &with_checkout(),
    )
    .unwrap();
    let action = workflow.action("./.github/actions/codegen-tree").unwrap();
    assert_eq!(action.kind, ActionKind::Composite);
    assert_eq!(action.steps.len(), 2);
    assert!(matches!(&action.steps[0].what, What::Uses { action, .. } if action == "actions/download-artifact"));
    assert!(matches!(&action.steps[1].what, What::Run { script, .. } if script.contains("tar -xf")));
    assert!(matches!(
        &workflow.jobs[0].steps[0].what,
        What::Uses { action, version, with } if action == "./.github/actions/codegen-tree"
            && version.is_empty() && with.get("os").map(String::as_str) == Some("Linux")
    ));
}

#[test]
fn a_local_action_that_is_not_there_is_missing() {
    let text = "jobs:\n  a:\n    runs-on: x\n    steps:\n      - uses: ./.github/actions/nothing-here\n";
    let with_root = read(text, "t.yml", &with_checkout()).unwrap();
    assert_eq!(with_root.action("./.github/actions/nothing-here").unwrap().kind, ActionKind::Missing);
    // without a checkout nothing is read, and the action is reported the same way
    let without = read_text(text);
    assert_eq!(without.action("./.github/actions/nothing-here").unwrap().kind, ActionKind::Missing);
}

#[test]
fn a_local_action_outside_the_checkout_is_refused() {
    let workflow = read(
        "jobs:\n  a:\n    runs-on: x\n    steps:\n      - uses: ./../../etc\n      - uses: ./.github/../../x\n",
        "t.yml",
        &with_checkout(),
    )
    .unwrap();
    assert_eq!(workflow.action("./../../etc").unwrap().kind, ActionKind::Missing);
    assert!(workflow.diagnostics.iter().any(|d| d.contains("inside the checkout")));
}

#[test]
fn an_action_that_uses_itself_ends() {
    // the folder is made in the target folder of the build
    let root = checkout().join(format!("target/azci-workflow-{}", std::process::id()));
    let folder = root.join(".github/actions/loop");
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join("action.yml"),
        "runs:\n  using: composite\n  steps:\n    - uses: ./.github/actions/loop\n    - run: echo x\n      shell: bash\n",
    )
    .unwrap();
    let options = Options { root: Some(root), facts: Context::new() };
    let workflow = read(
        "jobs:\n  a:\n    runs-on: x\n    steps:\n      - uses: ./.github/actions/loop\n",
        "t.yml",
        &options,
    )
    .unwrap();
    assert_eq!(workflow.action("./.github/actions/loop").unwrap().kind, ActionKind::Composite);
}

#[test]
fn a_javascript_and_a_docker_action_are_told_apart() {
    let root = checkout().join(format!("target/azci-workflow-kinds-{}", std::process::id()));
    for (name, text) in [
        ("js", "runs:\n  using: node20\n  main: index.js\n"),
        ("docker", "runs:\n  using: docker\n  image: Dockerfile\n"),
        ("broken", "runs: [\n"),
    ] {
        let folder = root.join(".github/actions").join(name);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("action.yml"), text).unwrap();
    }
    let options = Options { root: Some(root), facts: Context::new() };
    let workflow = read(
        "jobs:\n  a:\n    runs-on: x\n    steps:\n      - uses: ./.github/actions/js\n      - uses: ./.github/actions/docker\n      - uses: ./.github/actions/broken\n",
        "t.yml",
        &options,
    )
    .unwrap();
    assert_eq!(workflow.action("./.github/actions/js").unwrap().kind, ActionKind::JavaScript);
    assert_eq!(workflow.action("./.github/actions/docker").unwrap().kind, ActionKind::Docker);
    assert_eq!(workflow.action("./.github/actions/broken").unwrap().kind, ActionKind::Missing);
    assert!(workflow.diagnostics.iter().any(|d| d.contains("broken")));
}

#[test]
fn a_file_is_found_by_its_checkout() {
    let file = checkout().join(".github/workflows/rust.yml");
    let options = options_near(&file);
    assert_eq!(
        options.root.map(|r| r.canonicalize().unwrap()),
        Some(checkout().canonicalize().unwrap())
    );
    let elsewhere = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    // this crate is inside the checkout too, so it is found from there
    assert!(options_near(&elsewhere).root.is_some());
    assert!(!find(&checkout()).is_empty());
}

#[test]
fn text_that_is_not_a_workflow_is_an_error_and_not_a_crash() {
    for text in ["", "[", "jobs: 3", "jobs:\n  - a", "just text", "jobs: {}\n: :", "\u{0}\u{1}"] {
        let result = read(text, "t.yml", &Options::default());
        // an empty `jobs:` is a workflow with no jobs; the rest are errors
        if let Ok(workflow) = result {
            assert!(workflow.jobs.is_empty(), "{text:?}");
        }
    }
    assert!(read("jobs: 3", "t.yml", &Options::default()).is_err());
    assert!(read("[", "t.yml", &Options::default()).unwrap_err().contains("t.yml"));
}

#[test]
fn yaml_nested_too_deep_is_refused() {
    let text = format!("jobs:\n  a:\n    runs-on: x\n    steps: []\n    extra: {}1{}\n", "[".repeat(100), "]".repeat(100));
    assert!(read(&text, "t.yml", &Options::default()).is_err());
    let ok = format!("jobs:\n  a:\n    runs-on: x\n    steps: []\n    extra: {}1{}\n", "[".repeat(20), "]".repeat(20));
    assert!(read(&ok, "t.yml", &Options::default()).is_ok());
}

#[test]
fn a_file_larger_than_the_limit_is_refused_before_it_is_read() {
    let big = format!("jobs:\n  a:\n    runs-on: x\n    steps: []\n# {}\n", "x".repeat(LARGEST_FILE as usize));
    let error = read(&big, "big.yml", &Options::default()).unwrap_err();
    assert!(error.contains("big.yml") && error.contains("MiB"));
    // the same for a file on disk: it is not read
    let folder = checkout().join(format!("target/azci-workflow-big-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let file = folder.join("big.yml");
    fs::write(&file, &big).unwrap();
    assert!(read_file(&file, &Options::default()).unwrap_err().contains("MiB"));
    assert!(read_file(&folder.join("absent.yml"), &Options::default()).is_err());
}

#[test]
fn more_jobs_than_the_limit_are_refused() {
    let mut text = String::from("jobs:\n");
    for n in 0..(MOST_JOBS + 1) {
        text.push_str(&format!("  j{n}:\n    runs-on: x\n    steps: []\n"));
    }
    assert!(read(&text, "t.yml", &Options::default()).unwrap_err().contains("jobs"));
}

#[test]
fn more_steps_than_the_limit_are_cut_with_a_diagnostic() {
    let mut text = String::from("jobs:\n  a:\n    runs-on: x\n    steps:\n");
    for _ in 0..(MOST_STEPS + 10) {
        text.push_str("      - run: ls\n");
    }
    let workflow = read_text(&text);
    assert_eq!(workflow.jobs[0].steps.len(), MOST_STEPS);
    assert!(workflow.diagnostics.iter().any(|d| d.contains("steps")));
}

#[test]
fn matrices_that_make_too_many_jobs_stop_at_the_limit() {
    let mut text = String::from("jobs:\n");
    for n in 0..30 {
        text.push_str(&format!(
            "  j{n}:\n    runs-on: x\n    strategy:\n      matrix:\n        a: [{}]\n    steps: []\n",
            (0..200).map(|i| i.to_string()).collect::<Vec<_>>().join(",")
        ));
    }
    let workflow = read_text(&text);
    assert_eq!(workflow.jobs.len(), MOST_EXPANDED);
    assert!(workflow.diagnostics.iter().any(|d| d.contains("after the matrices")));
}

#[test]
fn the_ids_of_jobs_are_unique() {
    let workflow = read_text(
        "jobs:\n  a:\n    runs-on: x\n    strategy:\n      matrix:\n        include:\n          - n: 1\n          - n: 1\n    steps: []\n",
    );
    assert_eq!(ids(&workflow), ["a (1)", "a (1) #2"]);
}

// rust.yml of master: the numbers the owner's brief gives

#[test]
fn the_workflow_of_master_has_its_numbers() {
    let workflow = fixture();
    assert_eq!(workflow.defined_jobs, 80);
    let defined = workflow.defined();
    assert_eq!(defined.len(), 80);
    assert_eq!(defined.iter().filter(|j| !j.needs.is_empty()).count(), 76);
    assert_eq!(defined.iter().map(|j| j.steps.len()).sum::<usize>(), 806);
    let runs = defined
        .iter()
        .flat_map(|j| &j.steps)
        .filter(|s| matches!(s.what, What::Run { .. }))
        .count();
    assert_eq!(runs, 405);
    assert_eq!(defined.iter().flat_map(|j| &j.steps).filter(|s| s.conditional).count(), 182);
    assert_eq!(defined.iter().filter(|j| j.reusable.is_some()).count(), 1);
    assert!(defined.iter().any(|j| j.key == "verify_install_linux" && j.container));
    assert_eq!(workflow.jobs.len(), 148);
}

#[test]
fn the_matrices_of_master_come_out() {
    let workflow = fixture();
    let cells = |key: &str| workflow.jobs.iter().filter(|j| j.key == key).count();
    assert_eq!(cells("cross_compile_check"), 12);
    assert_eq!(cells("verify_install_linux"), 13);
    assert_eq!(cells("cross_build_binaries"), 10);
    assert_eq!(cells("test_lib_e2e"), 6);
    assert_eq!(cells("e2e_native"), 7);
    assert_eq!(cells("build_mobile"), 4);
    assert_eq!(cells("build_lib"), 3);
    // a job that needs a matrix job waits for each of its cells
    let mut checked = 0;
    for waiting in &workflow.jobs {
        for key in ["cross_compile_check", "verify_install_linux", "cross_build_binaries", "build_lib"] {
            let own = format!("{key} (");
            let named = waiting.needs.iter().filter(|n| n.starts_with(&own)).count();
            if named > 0 {
                assert_eq!(named, cells(key), "{} needs {key}", waiting.id);
                checked += 1;
            }
        }
    }
    assert!(checked > 0);
}

#[test]
fn the_platforms_of_master_are_known() {
    let workflow = fixture();
    let unknown: Vec<(&String, &String)> = workflow
        .jobs
        .iter()
        .filter(|j| j.reusable.is_none() && j.platform.os == Os::Unknown)
        .map(|j| (&j.id, &j.runs_on))
        .collect();
    assert!(unknown.is_empty(), "{unknown:?}");
    assert!(workflow.jobs.iter().any(|j| j.platform.os == Os::Mac));
    assert!(workflow.jobs.iter().any(|j| j.platform.os == Os::Windows));
}

#[test]
fn the_local_actions_of_master_are_read() {
    let workflow = fixture();
    for path in ["./.github/actions/codegen-tree", "./.github/actions/supply-chain-preflight"] {
        assert_eq!(workflow.action(path).unwrap().kind, ActionKind::Composite, "{path}");
    }
    // `./azul/.github/actions/codegen-tree` is in another checkout, which is not here
    assert_eq!(
        workflow.action("./azul/.github/actions/codegen-tree").unwrap().kind,
        ActionKind::Missing
    );
}

#[test]
fn a_called_workflow_puts_its_jobs_in_the_place_of_the_caller() {
    let root = checkout().join(format!("target/azci-workflow-called-{}", std::process::id()));
    let folder = root.join(".github/workflows");
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join("inner.yml"),
        "on: workflow_call\njobs:\n  plan:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo plan\n  \
         build:\n    name: Build it\n    needs: plan\n    runs-on: macos-15\n    steps:\n      - run: echo build\n",
    )
    .unwrap();
    let options = Options { root: Some(root), facts: Context::new() };
    let text = "jobs:\n  first:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo\n  demos:\n    name: Demo apps\n    \
                needs: first\n    uses: ./.github/workflows/inner.yml\n  after:\n    needs: demos\n    runs-on: ubuntu-22.04\n    \
                steps:\n      - run: echo\n";
    let mut workflow = read(text, "t.yml", &options).unwrap();
    workflow.include_called(&options);
    assert_eq!(ids(&workflow), ["first", "demos / plan", "demos / build", "after"]);
    assert_eq!(job(&workflow, "demos / build").name, "Demo apps / Build it");
    assert_eq!(job(&workflow, "demos / build").needs, ["demos / plan"]);
    assert_eq!(job(&workflow, "demos / plan").needs, ["first"]);
    assert_eq!(job(&workflow, "demos / plan").name, "Demo apps / plan");
    assert_eq!(job(&workflow, "after").needs, ["demos / plan", "demos / build"]);
    assert_eq!(workflow.defined_jobs, 4);
}

#[test]
fn a_called_workflow_that_is_not_there_stays_one_job_with_a_diagnostic() {
    let options = with_checkout();
    let text = "jobs:\n  x:\n    uses: ./.github/workflows/not-there.yml\n  y:\n    uses: ../../outside.yml\n";
    let mut workflow = read(text, "t.yml", &options).unwrap();
    workflow.include_called(&options);
    assert_eq!(ids(&workflow), ["x", "y"]);
    assert_eq!(workflow.diagnostics.len(), 2, "{:?}", workflow.diagnostics);
}

#[test]
fn the_called_workflow_of_master_is_included() {
    let options = with_checkout();
    let mut workflow = read_file(&checkout().join(".github/workflows/rust.yml"), &options).unwrap();
    let before = workflow.jobs.len();
    workflow.include_called(&options);
    let demos = workflow.jobs.iter().filter(|j| j.name.starts_with("Demo apps / ")).count();
    assert!(demos > 10, "{demos} jobs of the demos");
    assert!(workflow.jobs.iter().all(|j| j.reusable.is_none()));
    assert_eq!(workflow.jobs.len(), before - 1 + demos);
}


#[test]
fn an_env_that_needs_the_run_is_kept_as_written_and_not_in_env() {
    let workflow = read_text(
        "env:\n  WIDE: ${{ secrets.WIDE }}\njobs:\n  a:\n    runs-on: ubuntu-22.04\n    env:\n      MODE: ${{ github.event.inputs.mode }}\n      OS: ${{ runner.os }}\n    steps:\n      - run: echo\n        env:\n          S: x-${{ inputs.v }}\n          T: fixed\n",
    );
    let job = job(&workflow, "a");
    assert_eq!(job.env.get("OS").map(String::as_str), Some("Linux"));
    assert!(!job.env.contains_key("MODE") && !job.env.contains_key("WIDE"));
    assert_eq!(job.env_open.get("MODE").map(String::as_str), Some("${{ github.event.inputs.mode }}"));
    assert_eq!(job.env_open.get("WIDE").map(String::as_str), Some("${{ secrets.WIDE }}"));
    let step = &job.steps[0];
    assert_eq!(step.env.get("T").map(String::as_str), Some("fixed"));
    assert_eq!(step.env_open.get("S").map(String::as_str), Some("x-${{ inputs.v }}"));
}

#[test]
fn a_local_action_has_its_inputs_with_their_defaults() {
    let workflow = read(
        "jobs:\n  a:\n    runs-on: ubuntu-22.04\n    steps:\n      - uses: ./.github/actions/codegen-tree\n        with:\n          os: Linux\n",
        "test.yml",
        &with_checkout(),
    )
    .unwrap();
    let action = workflow.action("./.github/actions/codegen-tree").unwrap();
    assert_eq!(action.inputs.get("path"), Some(&Some("target/codegen".to_string())));
    assert_eq!(action.inputs.get("os"), Some(&None));
    let What::Uses { with, .. } = &workflow.jobs[0].steps[0].what else { panic!("a uses step") };
    let bound = bind_inputs(action, with);
    assert_eq!(bound.get("os").map(String::as_str), Some("Linux"));
    assert_eq!(bound.get("path").map(String::as_str), Some("target/codegen"));
    // an input that is passed beats its default; one that has neither is not there
    let mut with = BTreeMap::new();
    with.insert("path".to_string(), "elsewhere".to_string());
    let bound = bind_inputs(action, &with);
    assert_eq!(bound.get("path").map(String::as_str), Some("elsewhere"));
    assert!(!bound.contains_key("os"));
    // the env of the unpacking step is kept as written, the default fills it later
    let step = action.steps.iter().find(|s| s.env_open.contains_key("TREE_PATH")).expect("the unpack step");
    assert_eq!(step.env_open["TREE_PATH"], "${{ inputs.path }}");
}
