use super::*;

fn no_file(_: &str) -> Option<String> {
    None
}

fn passes(script: &str) -> bool {
    assert!(parse(script).is_some(), "the script is not read: {script}");
    on_purpose(script, Shell::Bash, &["cargo", "go"], &no_file)
}

#[test]
fn a_failure_that_the_script_lets_pass_is_on_purpose() {
    for script in [
        "cargo test || true",
        "cargo test 2>&1 | tee log || :",
        "cargo test || echo 'the tests failed'",
        "if cargo test; then echo good; else echo bad; fi",
        "if ! cargo test; then echo '::warning::red'; fi",
        "! cargo test",
        "{ cargo build; cargo test; } || true",
        "( cd x && cargo test ) || true",
        "set +e\ncargo test\necho \"exit $?\"\nset -e",
        "set +e\ncargo test\nset -e\necho done",
        "set +o errexit; cargo test; ls",
        "while ! cargo test; do sleep 1; done",
        "for i in 1 2 3; do cargo test && break || true; done",
        "for i in 1 2 3; do cargo test && break; done",
        "for i in 1 2 3; do if cargo test; then break; fi; done",
        "again() { cargo test && return 0; sleep 1; cargo test; }; again",
        "timeout 60 cargo test || true",
        "bash -c 'cargo test || true'",
        "bash -O globstar -euo pipefail -c 'cargo test || true'",
        "x=$(cargo test || true); echo \"$x\"",
        "run() { cargo test; }\nrun || true",
        "code=0\ncargo test || code=$?\necho \"exit $code\"",
        "cargo test || code=$?\nif [ \"${code:-0}\" -ne 0 ]; then echo '::warning::red'; fi",
        "cargo test || exit 0",
        "case $x in a|b) cargo test || true ;; *) ;; esac",
        "cargo build\ncargo test -p a || true",
    ] {
        assert!(passes(script), "{script}");
    }
}

#[test]
fn a_failure_that_the_script_would_report_or_loses_without_a_word_is_not() {
    for script in [
        "cargo test",
        "cargo test; echo done",
        "cargo test | tee log",
        "cargo test && echo good",
        "cargo test &\nwait",
        "ls x || true\ncargo test",
        "cargo test || exit 1",
        "cargo test || { echo bad; exit 1; }",
        "cargo test || die 'red'",
        "stop() { echo \"$1\"; exit 3; }\ncargo test || stop red",
        "if ! cargo test; then echo bad; exit 1; fi",
        "if cargo test; then echo good; else exit 1; fi",
        "failed=0\ncargo test || failed=1\nexit \"$failed\"",
        "code=0\ncargo test || code=$?\ncat log\nif [ \"$code\" -ne 0 ]; then echo bad; exit 1; fi",
        "failed=()\ncargo test || failed+=(a)\nif [ ${#failed[@]} -gt 0 ]; then exit 1; fi",
        "failed=0\nif ! cargo test; then failed=$((failed + 1)); fi\ntest \"$failed\" = 0",
        "bad=0; cargo test || ((bad++)); (( bad == 0 )) || exit 1",
        "set +e\ncargo test\ncode=$?\nset -e\n[ $code = 0 ]",
        "set +e\ncargo test",
        "set +e\ncargo test > out\nstatus=$?\ncat out\n[ $status -ne 0 ] && code=1\nexit ${code:-0}",
        "set +e\nif [ $a = 1 ]; then\n  cargo test a\nelse\n  cargo test\nfi\nstatus=$?\nexit $status",
        "bad=0\ncargo test || bad=1\n[ $n -gt 0 ] && [ $bad = 0 ]",
        "rc=0\ncargo test || rc=1\nif [ $rc = 1 ]; then bad=yes; fi\ncase $bad in yes) exit 1 ;; esac",
        "bash -c 'cargo test'",
        "out=\"$(cargo test 2>&1)\"\necho \"$out\"",
        "grep x y || true\nif [ -f z ]; then cargo test; fi",
    ] {
        assert!(!passes(script), "{script}");
    }
}

#[test]
fn the_command_that_failed_decides_and_not_another_one_of_the_script() {
    let script = "npm test || true\ncargo test";
    assert!(!on_purpose(script, Shell::Bash, &["cargo"], &no_file));
    assert!(on_purpose(script, Shell::Bash, &["npm"], &no_file));
    // nothing in the script is named: any command may have printed it
    assert!(on_purpose(script, Shell::Bash, &["phpunit"], &no_file));
    assert!(!on_purpose("make test", Shell::Bash, &["cargo"], &no_file));
    assert!(on_purpose("make test || true", Shell::Bash, &["cargo"], &no_file));
    assert!(on_purpose(script, Shell::Bash, &[], &no_file));
    // the shell's own commands print no result
    assert!(!on_purpose("cd x || true\nmake test", Shell::Bash, &[], &no_file));
}

#[test]
fn a_script_of_the_checkout_is_read_with_the_step_that_starts_it() {
    let read = |path: &str| {
        Some(match path {
            "lets.sh" => "#!/usr/bin/env bash\ncargo test || true\n",
            "loses.sh" => "#!/bin/sh\ncargo test\necho done\n",
            "ends.sh" => "#!/bin/bash -e\ncargo test\necho done\n",
            "looks.sh" => "cargo test\ncode=$?\necho \"exit $code\"\n",
            "itself.sh" => "bash itself.sh\ncargo test\n",
            "odd.sh" => "if cargo test; then\n",
            "tool.py" => "#!/usr/bin/env python3\nimport os\n",
            _ => return None,
        }
        .to_string())
    };
    let passes = |script: &str| on_purpose(script, Shell::Bash, &["cargo"], &read);
    assert!(passes("bash lets.sh"));
    assert!(passes("./lets.sh"));
    assert!(passes("bash loses.sh || true"));
    assert!(passes("source lets.sh"));
    assert!(passes("bash looks.sh"));
    for script in ["bash loses.sh", "./ends.sh", "bash itself.sh", "bash odd.sh", "./tool.py", "bash none.sh"] {
        assert!(!passes(script), "{script}");
    }
}

#[test]
fn what_cannot_be_read_lets_nothing_pass() {
    for script in ["cargo test || true\nif x; then", "cargo test || true )", "echo 'open", "x=$(cargo test || true", "case x in"] {
        assert!(!on_purpose(script, Shell::Bash, &["cargo"], &no_file), "{script}");
    }
    assert!(!on_purpose("import os", Shell::Interpreter("python"), &[], &no_file));
    let deep = format!("{}cargo test{}", "( ".repeat(500), " )".repeat(500));
    assert!(!on_purpose(&deep, Shell::Bash, &["cargo"], &no_file));
    // no input makes it stop with a panic
    for script in ["", "\\", "$", "$(", "${", "`", "<<", "<<X", "[[", "[[ a", "((", "(( 1", "a=(", "f(", "f()", "function", "\"$", "\"\\", "&", "|", "||", "!", ";;", "{", "\u{e9} || '\u{fc}"] {
        let _ = on_purpose(script, Shell::Bash, &[], &no_file);
    }
}

#[test]
fn the_forms_of_a_shell_are_read() {
    for script in [
        "cat <<'EOF' > x\nif (\nEOF\ncargo test || true",
        "cat <<-EOF\n\tdone\n\tEOF\ncargo test || true",
        "cat <<A - <<B\none\nA\ntwo\nB\ncargo test || true",
        "[[ $a == b && ( $c || $d ) && $e =~ ^(x|y)$ ]] || true; cargo test || true",
        "for ((i = 0; i < 3; i++)); do cargo test || true; done",
        "for f in a b; do echo \"$f\"; done; cargo test || true",
        "function f { cargo test; }; f || true",
        "f() (\n  cargo test\n)\nf || true",
        "x=$(\n  # don't (stop\n  cargo test || true\n)",
        "a=(1 2 \"3)\")\ncargo test || true",
        "echo \"${x:-$(cargo test || true)}\"",
        "echo \"a \\\" $(printf '%s' \")\") b\"; cargo test || true",
        "diff <(cargo test || true) x",
        "case \"$1\" in\n  (a) echo a ;;\n  b | c)\n    cargo test || true\n    ;;\nesac",
        "{ cargo test; } > log 2>&1 || true",
        "while read -r l; do echo \"$l\"; done < <(cargo test || true)",
        "cargo test \\\n  --all || true # don't stop",
        "cargo test &> log || true",
        "x=1 y=\"2 3\" cargo test || true",
        "((n++)) || true; cargo test || true",
        "echo a#b; cargo test || true",
    ] {
        assert!(passes(script), "{script}");
    }
}

#[cfg(unix)]
#[test]
fn only_the_files_of_the_folder_are_read() {
    let folder = crate::scratch::Scratch::new(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-swallow-{}", std::process::id())));
    std::fs::create_dir_all(folder.join("work")).unwrap();
    std::fs::write(folder.join("outside.sh"), "cargo test || true").unwrap();
    std::fs::write(folder.join("work/a.sh"), "cargo test || true").unwrap();
    std::os::unix::fs::symlink(folder.join("outside.sh"), folder.join("work/link.sh")).unwrap();
    let work = folder.join("work");
    let read = below(&work);
    assert_eq!(read("a.sh").as_deref(), Some("cargo test || true"));
    for path in ["../outside.sh", "link.sh", "none.sh", "", "/etc/passwd"] {
        assert_eq!(read(path), None, "{path}");
    }
}
