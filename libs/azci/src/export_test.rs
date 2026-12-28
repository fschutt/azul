use super::*;
use crate::workflow::{self, Options};

fn of(text: &str) -> Workflow {
    workflow::read(text, "test.yml", &Options::default()).unwrap()
}

const FLOW: &str = "
env:
  WIDE: from-the-file
jobs:
  checks:
    name: Checks (${{ matrix.os }})
    runs-on: ${{ matrix.os }}
    strategy:
      matrix:
        os: [ubuntu-22.04, macos-15]
    env:
      MODE: it's fine
    steps:
      - uses: actions/checkout@v4
      - name: Say
        run: |
          echo one
          echo two
      - name: In a folder
        working-directory: sub
        env:
          EXTRA: a b
        run: pwd
      - name: Never
        if: false
        run: echo never
      - name: Maybe
        if: steps.cache.outputs.hit != 'true'
        run: echo maybe
      - name: Allowed to fail
        continue-on-error: true
        run: exit 3
      - name: Python
        shell: python
        run: print(1)
      - name: Powershell
        shell: pwsh
        run: echo hi
  other:
    runs-on: ubuntu-22.04
    steps:
      - run: echo other
";

fn names(files: &[File]) -> Vec<&str> {
    files.iter().map(|f| f.name.as_str()).collect()
}

#[test]
fn only_the_cells_that_run_on_linux_are_chosen() {
    let w = of(FLOW);
    let jobs = chosen(&w, &["checks".to_string()]).unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].platform.os, Os::Linux);
    assert!(chosen(&w, &["nothing".to_string()]).is_err());
}

#[test]
fn a_job_is_one_script_with_a_script_for_each_step_that_runs_a_command() {
    let w = of(FLOW);
    let job = chosen(&w, &["checks".to_string()]).unwrap()[0];
    let files = job_files(&w, job, "out", Unknown::Skip).unwrap();
    let name = file_name(&job.id);
    assert_eq!(
        names(&files),
        [format!("{name}.sh"), format!("{name}.2.sh"), format!("{name}.3.sh"), format!("{name}.6.sh"), format!("{name}.7.sh")]
    );
    assert_eq!(files[1].text, "echo one\necho two\n\n");
    let main = &files[0].text;
    assert!(main.contains("# left out: the action actions/checkout is not run here"), "{main}");
    assert!(main.contains("# left out: its `if` is false"), "{main}");
    assert!(main.contains("# left out: its `if` is not known"), "{main}");
    assert!(main.contains("# left out: the shell pwsh is not here"), "{main}");
    assert!(main.contains("export MODE='it'\\''s fine'"), "{main}");
    assert!(main.contains(&format!("( export EXTRA='a b'; cd 'sub' && bash -e 'out/{name}.3.sh' ) || exit $?")), "{main}");
    assert!(main.contains(&format!("( bash -e 'out/{name}.6.sh' ) || echo 'azci-export: the step failed and the job goes on'")), "{main}");
    assert!(main.contains(&format!("( python3 'out/{name}.7.sh' ) || exit $?")), "{main}");
    assert_eq!(main.matches("azci_carry\n").count(), 4, "{main}");
}

#[test]
fn the_runner_arch_of_a_script_is_that_of_the_runner_the_job_names() {
    let w = of("jobs:
  x64:
    runs-on: ubuntu-22.04
    steps:
      - run: echo ${RUNNER_ARCH}
  arm:
    runs-on: ubuntu-22.04-arm
    steps:
      - run: echo ${RUNNER_ARCH}
");
    let (x64, arm) = (&w.jobs[0], &w.jobs[1]);
    assert_eq!((runner_arch(x64), runner_arch(arm)), (Arch::X64, Arch::Arm64));
    let main = |job: &Job| job_files(&w, job, "out", Unknown::Skip).unwrap().remove(0).text;
    let (x64_text, arm_text) = (main(x64), main(arm));
    assert!(x64_text.contains(" RUNNER_OS=Linux RUNNER_ARCH=X64 RUNNER_TEMP="), "{x64_text}");
    assert!(arm_text.contains(" RUNNER_OS=Linux RUNNER_ARCH=ARM64 RUNNER_TEMP="), "{arm_text}");
    assert!(!arm_text.contains("RUNNER_ARCH=X64"), "{arm_text}");
}

#[test]
fn a_job_that_names_no_architecture_gets_that_of_this_machine_and_an_unknown_one_gets_none() {
    let w = of("jobs:\n  x:\n    runs-on: [self-hosted, linux]\n    steps:\n      - run: echo x\n");
    let job = &w.jobs[0];
    assert_eq!(job.platform.arch, Arch::Unknown);
    assert_eq!(runner_arch(job), crate::plan::this_arch());
    let none = prelude(Arch::Unknown);
    assert!(none.contains(" RUNNER_OS=Linux RUNNER_TEMP="), "{none}");
    assert!(!none.contains("RUNNER_ARCH") && !none.contains("CARGO_CHECK_TARGET"), "{none}");
    let (x64, arm) = (prelude(Arch::X64), prelude(Arch::Arm64));
    assert!(x64.contains("RUNNER_ARCH=X64 ") && x64.contains(" CARGO_CHECK_TARGET=x86_64-unknown-linux-gnu\n"), "{x64}");
    assert!(arm.contains("RUNNER_ARCH=ARM64 ") && arm.contains(" CARGO_CHECK_TARGET=aarch64-unknown-linux-gnu\n"), "{arm}");
}

#[test]
fn a_step_whose_condition_is_not_known_runs_when_asked() {
    let w = of(FLOW);
    let job = chosen(&w, &["checks".to_string()]).unwrap()[0];
    let files = job_files(&w, job, "out", Unknown::Run).unwrap();
    let name = file_name(&job.id);
    assert!(names(&files).contains(&format!("{name}.5.sh").as_str()));
    assert!(!names(&files).contains(&format!("{name}.4.sh").as_str()), "a false condition is never run");
}

#[test]
fn a_local_composite_action_is_opened() {
    let text = "
jobs:
  use:
    runs-on: ubuntu-22.04
    steps:
      - uses: ./.github/actions/mine
";
    let mut w = of(text);
    w.actions.insert(
        "./.github/actions/mine".to_string(),
        workflow::LocalAction {
            kind: workflow::ActionKind::Composite,
            steps: of("jobs:\n  x:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo inside\n").jobs[0].steps.clone(),
            inputs: Default::default(),
        },
    );
    let job = chosen(&w, &["use".to_string()]).unwrap()[0];
    let files = job_files(&w, job, "out", Unknown::Skip).unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[1].text, "echo inside\n");
    assert!(files[0].text.contains("the steps of the local action ./.github/actions/mine follow"));
}

fn tree_action(w: &mut Workflow) {
    w.actions.insert(
        "./.github/actions/tree".to_string(),
        workflow::LocalAction {
            kind: workflow::ActionKind::Composite,
            steps: of("jobs:\n  x:\n    runs-on: ubuntu-22.04\n    steps:\n      - env:\n          TREE_PATH: ${{ inputs.path }}\n          OS_NAME: ${{ inputs.os }}\n        run: echo \"$TREE_PATH $OS_NAME\" ${{ inputs.os }}\n").jobs[0].steps.clone(),
            inputs: std::collections::BTreeMap::from([
                ("path".to_string(), Some("target/codegen".to_string())),
                ("os".to_string(), None),
            ]),
        },
    );
}

#[test]
fn the_inputs_of_a_local_action_come_from_the_step_that_uses_it_and_from_its_defaults() {
    let text = "
jobs:
  use:
    runs-on: ubuntu-22.04
    steps:
      - uses: ./.github/actions/tree
        with:
          os: ${{ runner.os }}
";
    let mut w = of(text);
    tree_action(&mut w);
    let job = chosen(&w, &["use".to_string()]).unwrap()[0];
    let (files, unresolved) = job_files_with(&w, job, "out", Unknown::Skip).unwrap();
    assert!(unresolved.is_empty(), "{unresolved:?}");
    assert!(files[0].text.contains("export TREE_PATH='target/codegen'; "), "{}", files[0].text);
    assert!(files[0].text.contains("export OS_NAME='Linux'; "), "{}", files[0].text);
    assert_eq!(files[1].text, "echo \"$TREE_PATH $OS_NAME\" Linux\n");
}

#[test]
fn an_input_nobody_passes_is_told_for_each_variable_and_is_not_set() {
    let text = "
jobs:
  use:
    runs-on: ubuntu-22.04
    steps:
      - uses: ./.github/actions/tree
";
    let mut w = of(text);
    tree_action(&mut w);
    let job = chosen(&w, &["use".to_string()]).unwrap()[0];
    let (files, unresolved) = job_files_with(&w, job, "out", Unknown::Skip).unwrap();
    assert!(files[0].text.contains("export TREE_PATH='target/codegen'; "));
    assert!(!files[0].text.contains("export OS_NAME"), "{}", files[0].text);
    assert!(files[0].text.contains("unresolved: OS_NAME = ${{ inputs.os }}"), "{}", files[0].text);
    assert_eq!(unresolved.len(), 2, "{unresolved:?}");
    assert_eq!(unresolved[0], "unresolved: job use, step 2: script = ${{ inputs.os }}");
    assert_eq!(unresolved[1], "unresolved: job use, step 2: OS_NAME = ${{ inputs.os }}");
}

#[test]
fn an_env_of_the_job_that_needs_the_run_is_told_too() {
    let text = "
jobs:
  gate:
    runs-on: ubuntu-22.04
    env:
      RUN_ID: ${{ github.run_id }}
      MODE: ${{ github.event.inputs.run_mode }}
      FIXED: yes
    steps:
      - run: echo go
";
    let w = of(text);
    let job = chosen(&w, &["gate".to_string()]).unwrap()[0];
    let (files, unresolved) = job_files_with(&w, job, "out", Unknown::Skip).unwrap();
    assert!(files[0].text.contains("export FIXED='yes'"));
    assert!(!files[0].text.contains("export RUN_ID"));
    // a run is a push: the inputs of an event are empty
    assert!(files[0].text.contains("export MODE=''"), "{}", files[0].text);
    assert_eq!(unresolved, vec!["unresolved: job gate, env of the job: RUN_ID = ${{ github.run_id }}".to_string()]);
}

#[test]
fn the_steps_file_has_a_line_for_each_job() {
    let w = of(FLOW);
    let jobs = chosen(&w, &["checks".to_string(), "other".to_string()]).unwrap();
    let steps = steps_file("out", &jobs);
    assert_eq!(steps.name, "steps.txt");
    assert_eq!(steps.text.lines().count(), 2);
    assert!(steps.text.lines().all(|l| l.starts_with("bash out/") && l.ends_with(".sh")));
}

#[test]
fn names_and_folders_are_safe() {
    assert_eq!(file_name("checks[ubuntu-22.04, x]"), "checks_ubuntu-22_04__x_");
    assert!(below("out").is_ok());
    assert!(below("a/b").is_ok());
    assert!(below("../out").is_err());
    assert!(below("/tmp/out").is_err());
    assert!(below("").is_err());
    assert!(env_name("A_1").is_ok());
    assert!(env_name("A B").is_err());
    assert!(env_name("1A").is_err());
    // a name that would carry a command into `export NAME=` is refused with the name quoted in the message
    for hostile in ["A;touch x;B", "A$(id)", "A`id`", "A\nB=1", "A=B", "A-B", "", "A\u{e9}", "A&B", "A|B", "A B;C"] {
        let why = env_name(hostile).unwrap_err();
        assert!(why.contains("is not one a shell can export") && why.contains(&format!("{hostile:?}")), "{why}");
    }
    // names such as PATH pass, as they do on GitHub
    assert!(env_name("PATH").is_ok() && env_name("BASH_ENV").is_ok() && env_name("_A").is_ok());
}

#[test]
fn a_job_with_too_many_steps_is_refused() {
    let mut text = String::from("jobs:\n  big:\n    runs-on: ubuntu-22.04\n    steps:\n");
    for i in 0..(MOST_STEPS + 1) {
        text.push_str(&format!("      - run: echo {i}\n"));
    }
    let w = of(&text);
    let job = chosen(&w, &["big".to_string()]).unwrap()[0];
    assert!(job_files(&w, job, "out", Unknown::Skip).unwrap_err().contains("more than"));
}
