//! The program itself: a step of a native job sees the variables of the list, and a key of the person stays with azci, whatever its name begins with.
#![cfg(unix)]

use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
};

const WORKFLOW: &str = "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - run: env > seen.txt\n";
const VALUE: &str = "the-value-nobody-reads";

#[test]
fn a_key_of_the_person_does_not_reach_a_step_of_a_native_job() {
    let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("step-environment-{}", std::process::id()));
    fs::create_dir_all(home.join("src")).unwrap();
    // azci runs the jobs of a git checkout
    assert!(Command::new("git").args(["init", "-q"]).current_dir(home.join("src")).status().unwrap().success());
    fs::write(home.join("src/a.yml"), WORKFLOW).unwrap();
    let keys = ["GITHUB_PAT", "RUNNER_LOGIN", "AZCI_SOMETHING_KEY", "XDG_PAT", "LC_PAT"];
    let ran = Command::new(env!("CARGO_BIN_EXE_azci"))
        .args(["job", "a.yml", "a", "--native"])
        .current_dir(home.join("src"))
        .stdin(Stdio::null())
        .envs(keys.map(|name| (name, VALUE)))
        .env("AZCI_HOME", home.join("home"))
        .env_remove("AZCI_NODE_HOME")
        .env_remove("AZCI_STEP_KEEP")
        // what a runner of GitHub sets: without it a job runs its steps in no folder of the person
        .env("GITHUB_ACTIONS", "true")
        .env("GITHUB_SHA", "0123456789012345678901234567890123456789")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&ran.stderr).into_owned() + &String::from_utf8_lossy(&ran.stdout);
    let seen = fs::read_to_string(home.join("src/seen.txt")).unwrap_or_else(|e| panic!("{e}: {said}"));
    assert!(seen.contains("GITHUB_SHA=0123456789012345678901234567890123456789"), "{seen}");
    assert!(!seen.contains(VALUE), "{seen}");
    // the log names what was left out, without its value
    assert!(said.contains("left out: ") && !said.contains(VALUE), "{said}");
    // drop: the folder lies in the target folder of cargo, and the next `cargo clean` takes it too
    let _ = fs::remove_dir_all(&home);
}
