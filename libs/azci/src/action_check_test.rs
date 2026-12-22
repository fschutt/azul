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
