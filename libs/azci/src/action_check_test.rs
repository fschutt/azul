use super::*;
use crate::{
    action_bed::{scratch, serve},
    catalogue::Catalogue,
    check::{check_with, Verdict},
    workflow,
};

#[test]
fn the_programs_of_an_action_are_found_by_the_calls_that_start_them() {
    let text = &r#"
        await exec.exec('git', ['fetch']); (0, exec_1.getExecOutput)("tar", ["x"]); io.which(`zstd`, true);
        const { spawnSync } = require("child_process"); spawnSync('gzip', []);
        core.getInput('token'); path.join('sort', x); console.log("make"); exec.exec(`${tool}`, []); exec.exec('git log -1'); regex.exec('Find it');
        _U.exec('jq', []);
    "#.replace("_U", "\u{fc}");
    let found: Vec<String> = programs_in(text).into_iter().collect();
    assert_eq!(found, ["git", "gzip", "jq", "tar", "zstd"]);
    assert!(programs_in("").is_empty() && programs_in("exec('").is_empty() && programs_in("exec('a").is_empty());
}

fn judged(root: &std::path::Path, source: &crate::action_fetch::GitHub, uses: &str) -> (Verdict, Vec<String>, Vec<String>) {
    let flow = workflow::read(&format!("on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: {uses}\n"), "t.yml", &workflow::Options::default()).unwrap();
    let shelf = shelf(root.join("shelf"), source);
    let report = check_with(&flow, &Catalogue::default(), None, Some(&shelf));
    let notes = report.findings.iter().map(|finding| format!("{}: {}", finding.what, finding.note)).collect();
    (report.jobs["a"], notes, report.diagnostics)
}

#[test]
fn a_check_reads_the_files_that_the_run_takes() {
    let root = scratch("check");
    serve(&root, "acme/script", &[("action.yml", "runs:\n  using: node20\n  main: m.js\n"), ("m.js", "exec.exec('git', [])")]);
    serve(&root, "acme/steps", &[("action.yml", "inputs:\n  x:\n    default: y\nruns:\n  using: composite\n  steps:\n    - run: made-up-program ${{ inputs.x }}\n      shell: bash\n    - uses: acme/script@main\n")]);
    let (source, commit) = serve(&root, "acme/box", &[("action.yml", "runs:\n  using: docker\n  image: Dockerfile\n")]);
    // an empty store has no node: the action needs it, and that is said
    let (_, notes, moves) = judged(&root, &source, "acme/script@main");
    assert!(notes.iter().any(|note| note.starts_with("node: ")) && notes.iter().any(|note| note.contains("a JavaScript action, run on node")), "{notes:?}");
    assert!(moves.iter().any(|line| line.contains("the name main can move to other code")), "{moves:?}");
    let (verdict, notes, _) = judged(&root, &source, "acme/steps@main");
    assert_eq!(verdict, Verdict::Missing);
    assert!(notes.iter().any(|note| note.starts_with("made-up-program")), "{notes:?}");
    let (verdict, notes, moves) = judged(&root, &source, &format!("acme/box@{commit}"));
    assert_eq!(verdict, Verdict::Missing);
    assert!(notes.iter().any(|note| note.contains("unsupported: docker")), "{notes:?}");
    assert!(moves.is_empty(), "a commit does not move: {moves:?}");
    // what cannot be read is not called good
    let (verdict, notes, _) = judged(&root, &source, "acme/nowhere@v1");
    assert_eq!(verdict, Verdict::Unsure);
    assert!(notes.iter().any(|note| note.contains("acme/nowhere@v1")), "{notes:?}");
}

/// actions/upload-pages-artifact v3, commit 56afc609e74202658d3ffba0e8f6dda462b719fa (MIT, Copyright GitHub, Inc.), as it is.
static PAGES: &str = r##"name: "Upload GitHub Pages artifact"
description: "A composite action that prepares your static assets to be deployed to GitHub Pages"
author: "GitHub"
inputs:
  name:
    description: 'Artifact name'
    required: false
    default: 'github-pages'
  path:
    description: "Path of the directory containing the static assets."
    required: true
    default: "_site/"
  retention-days:
    description: "Duration after which artifact will expire in days."
    required: false
    default: "1"
outputs:
  artifact_id:
    description: "The ID of the artifact that was uploaded."
    value: ${{ steps.upload-artifact.outputs.artifact-id }}
runs:
  using: composite
  steps:
    - name: Archive artifact
      shell: sh
      if: runner.os == 'Linux'
      run: |
        echo ::group::Archive artifact
        tar \
          --dereference --hard-dereference \
          --directory "$INPUT_PATH" \
          -cvf "$RUNNER_TEMP/artifact.tar" \
          --exclude=.git \
          --exclude=.github \
          .
        echo ::endgroup::
      env:
        INPUT_PATH: ${{ inputs.path }}

    # Switch to gtar (GNU tar instead of bsdtar which is the default in the MacOS runners so we can use --hard-dereference)
    - name: Archive artifact
      shell: sh
      if: runner.os == 'macOS'
      run: |
        echo ::group::Archive artifact
        gtar \
          --dereference --hard-dereference \
          --directory "$INPUT_PATH" \
          -cvf "$RUNNER_TEMP/artifact.tar" \
          --exclude=.git \
          --exclude=.github \
          .
        echo ::endgroup::
      env:
        INPUT_PATH: ${{ inputs.path }}

    # Massage the paths for Windows only
    - name: Archive artifact
      shell: bash
      if: runner.os == 'Windows'
      run: |
        echo ::group::Archive artifact
        tar \
          --dereference --hard-dereference \
          --directory "$INPUT_PATH" \
          -cvf "$RUNNER_TEMP\artifact.tar" \
          --exclude=.git \
          --exclude=.github \
          --force-local \
          "."
        echo ::endgroup::
      env:
        INPUT_PATH: ${{ inputs.path }}

    - name: Upload artifact
      id: upload-artifact
      uses: actions/upload-artifact@v4
      with:
        name: ${{ inputs.name }}
        path: ${{ runner.temp }}/artifact.tar
        retention-days: ${{ inputs.retention-days }}
        if-no-files-found: error
"##;

fn flow(steps: &str) -> workflow::Workflow {
    workflow::read(&format!("on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n{steps}"), "t.yml", &workflow::Options::default()).unwrap()
}

#[test]
fn an_action_that_azci_does_itself_is_not_opened() {
    struct Closed;
    impl Actions for Closed {
        fn take(&self, action: &str, _: &str) -> Result<Prepared, String> {
            panic!("{action} was opened")
        }
    }
    let own = [
        "actions/checkout", "actions/cache", "actions/cache/restore", "actions/cache/save", "actions/upload-artifact", "actions/download-artifact", "actions/upload-pages-artifact", "actions/configure-pages",
        "Swatinem/rust-cache", "acme/rust-cache",
    ];
    for action in own {
        let report = check_with(&flow(&format!("      - uses: {action}@v3\n")), &Catalogue::default(), None, Some(&Closed));
        assert_eq!(report.jobs["a"], Verdict::Ok, "{action}: {:?}", report.findings);
        assert!(crate::job_run::does_itself(action) && report.findings.iter().all(|finding| finding.what == action), "{action}: {:?}", report.findings);
    }
    // the job opens these, or refuses them
    assert!(["actions/deploy-pages", "actions/upload-artifact/merge", "actions/setup-node", "docker/login-action", "acme/x"].iter().all(|action| !crate::job_run::does_itself(action)));
}

#[test]
fn the_pages_of_a_job_need_no_program_and_its_own_lines_still_do() {
    let root = scratch("pages");
    let (source, _) = serve(&root, "actions/upload-pages-artifact", &[("action.yml", PAGES)]);
    serve(&root, "acme/pages", &[("action.yml", PAGES)]);
    let shelf = shelf(root.join("shelf"), &source);
    let judge = |steps: &str| check_with(&flow(steps), &Catalogue::default(), None, Some(&shelf));
    let upload = "      - uses: actions/upload-pages-artifact@main\n        with: { path: out }\n";
    let report = judge(upload);
    assert_eq!((report.jobs["a"], report.findings.len()), (Verdict::Ok, 1), "{:?}", report.findings);
    // a program that nothing provides still leaves the job out when a line of the job starts it
    let report = judge(&format!("{upload}      - run: gtar -cf x.tar out\n"));
    assert_eq!(report.jobs["a"], Verdict::Missing);
    assert!(report.findings.iter().any(|finding| finding.what == "gtar" && finding.via.is_none()), "{:?}", report.findings);
    // the same steps in an action that is opened: those for a Mac and for Windows are not for this job
    let report = judge("      - uses: acme/pages@main\n");
    let inner: Vec<&str> = report.findings.iter().filter(|finding| finding.via.is_some()).map(|finding| finding.what.as_str()).collect();
    assert_eq!(inner.iter().filter(|what| what.ends_with("tar")).collect::<Vec<_>>(), [&"tar"], "{inner:?}");
}

#[test]
fn a_step_of_an_action_is_left_out_only_for_its_system() {
    let root = scratch("system");
    let action = "inputs:\n  sign:\n    default: 'no'\nruns:\n  using: composite\n  steps:\n    - { if: \"inputs.sign == 'true'\", run: program-a, shell: bash }\n    - { if: \"runner.os != 'Linux'\", run: program-b, shell: bash }\n    - { if: \"matrix.mac == true || github.event_name == 'pull_request'\", run: program-c, shell: bash }\n    - { if: \"runner.os == 'Windows'\", uses: acme/nowhere@v1 }\n";
    let (source, _) = serve(&root, "acme/sign", &[("action.yml", action)]);
    let shelf = shelf(root.join("shelf"), &source);
    let report = check_with(&flow("      - uses: acme/sign@main\n        with: { Sign: '${{ steps.x.outputs.y }}' }\n"), &Catalogue::default(), None, Some(&shelf));
    let found: Vec<&str> = report.findings.iter().map(|finding| finding.what.as_str()).collect();
    assert!(found.contains(&"program-a") && !found.contains(&"program-b") && found.contains(&"program-c") && found.contains(&"acme/nowhere"), "{:?}", report.findings);
}
