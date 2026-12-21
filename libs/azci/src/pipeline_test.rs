use super::*;

fn none(_: &str) -> Option<String> {
    None
}

fn has(script: &str) -> bool {
    find(script, Shell::Bash, &none).is_some()
}

#[test]
fn a_pipeline_is_found_wherever_a_shell_reads_one() {
    for script in [
        "cargo test | tee log",
        "cargo test 2>&1 |& tee log",
        "set -e\nif ! make check | tail -5; then exit 1; fi",
        "(cargo test) | cat",
        "{ make; } | cat",
        "for i in 1 2; do ./t $i; done | sort",
        "x=$(cargo metadata | jq .version)",
        "echo \"$(git log | head -1)\"",
        "bash -c 'cargo test | cat'",
        "bash -eo pipefail -c 'cargo test | cat'",
        "timeout 60 bash -lc \"cargo test | cat\"",
        "find . -name '*.rs' -exec sh -c 'cat $1 | wc -l' _ {} \\;",
        "eval 'cargo test | cat'",
        "bash <<EOF\ncargo test | cat\nEOF",
        "case $1 in a|b) cargo test | cat;; esac",
    ] {
        assert!(has(script), "{script}");
    }
}

#[test]
fn a_bar_that_is_no_pipeline_is_not_one() {
    for script in [
        "cargo test || true",
        "grep -E 'a|b' file",
        "grep -E \"a|b\" file",
        "case $1 in -h|--help) echo help;; a|b) ls;; esac",
        "case $1 in\n  -h|--help)\n    echo help ;;\n  x|y) ls ;;\nesac",
        "[[ $a =~ x|y ]] && ls",
        "# cargo test | tee log\ncargo test",
        "echo x >| file",
        "cat <<EOF > notes\na | b\nEOF",
        "python3 -c 'print(1|2)'",
        "echo $((1|2))",
        "cargo test > log 2>&1",
    ] {
        assert!(!has(script), "{script}");
    }
    assert_eq!(find("a | b", Shell::Pwsh, &none), None);
    assert_eq!(find("a | b", Shell::Interpreter("python"), &none), None);
}

#[test]
fn a_script_that_the_step_starts_is_read_too() {
    let read = |path: &str| match path {
        "ci/a.sh" => Some("#!/bin/bash\n./ci/b.sh\n".to_string()),
        "ci/b.sh" => Some("make | tee log\n./ci/a.sh\n".to_string()),
        "ci/c.py" => Some("#!/usr/bin/env python3\nprint(1 | 2)\n".to_string()),
        "ci/clean.sh" => Some("make\n".to_string()),
        _ => None,
    };
    for script in ["./ci/a.sh", "bash ci/a.sh", "bash -e ./ci/a.sh", "source ci/b.sh", ". ci/b.sh"] {
        assert_eq!(find(script, Shell::Bash, &read), Some(Place::Script("ci/b.sh".to_string())), "{script}");
    }
    for script in ["./ci/c.py", "./ci/clean.sh", "./ci/absent.sh", "bash $SCRIPT"] {
        assert_eq!(find(script, Shell::Bash, &read), None, "{script}");
    }
    assert!(note(&Place::Script("ci/b.sh".to_string())).contains("ci/b.sh") && note(&Place::Here).contains(MARK));
}

#[test]
fn a_command_is_stopped_only_when_it_asks_for_the_status_of_the_whole_pipeline() {
    assert_eq!(asked_for("cat x | wc -l", &none), None);
    assert_eq!(asked_for("set -o pipefail; cargo test | tee log", &none), Some(Place::Here));
    assert_eq!(asked_for("cargo test | tee log; exit ${PIPESTATUS[0]}", &none), Some(Place::Here));
    assert_eq!(asked_for("bash -eo pipefail -c 'cargo test | tee log'", &none), Some(Place::Here));
    let read = |path: &str| (path == "t.sh").then(|| "set -euo pipefail\ncargo test | tee log\n".to_string());
    assert_eq!(asked_for("bash t.sh", &read), Some(Place::Script("t.sh".to_string())));
}

#[test]
fn a_text_that_is_too_large_counts_as_a_pipeline() {
    assert!(has(&"a\n".repeat(LARGEST_SCRIPT as usize)));
}

#[test]
fn a_file_outside_the_folder_is_not_read() {
    let read = below(std::path::Path::new(env!("CARGO_MANIFEST_DIR")));
    assert!(read("Cargo.toml").is_some());
    assert!(read("../azci/Cargo.toml").is_none() && read("/etc/hosts").is_none() && read("").is_none());
}
