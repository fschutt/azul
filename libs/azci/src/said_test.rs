use super::*;

fn said(text: &str) -> Said {
    let mut said = Said::default();
    said.take(text.as_bytes()).unwrap();
    said
}

fn runners(text: &str) -> Vec<&'static str> {
    said(text).failures.iter().map(|failure| failure.runner).collect()
}

#[test]
fn the_failed_end_of_every_runner_is_found() {
    for (runner, line) in [
        ("cargo", "test result: FAILED. 3 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s"),
        ("cargo", "error: test failed, to rerun pass `-p azlin-azci --lib`"),
        ("cargo", "error: 1 target failed:"),
        ("cargo", "error: 12 targets failed:"),
        ("cargo", "error: doctest failed, to rerun pass `--doc`"),
        ("cargo", "error: could not compile `azul-css` (lib) due to 2 previous errors"),
        ("cargo", "error: test run failed"),
        ("go", "--- FAIL: TestAdd (0.00s)"),
        ("go", "    --- FAIL: TestAdd/zero (0.00s)"),
        ("go", "FAIL\texample.com/add\t0.002s"),
        ("go", "FAIL\texample.com/add [build failed]"),
        ("go", "{\"Time\":\"2026-12-21T20:00:00Z\",\"Action\":\"fail\",\"Package\":\"example.com/add\",\"Elapsed\":0.01}"),
        ("go", "# example.com/add\n./add.go:7:2: Printf format %d has arg \"x\" of wrong type string"),
        ("go", "# example.com/add\nvet: ./add.go:7:2: undefined: y"),
        ("pytest", "=================== 1 failed, 3 passed, 2 warnings in 0.12s ===================="),
        ("pytest", "1 failed, 3 passed in 0.12s"),
        ("pytest", "========================= 2 errors in 61.40s (0:01:01) ========================="),
        ("pytest", "FAILED tests/test_a.py::test_b - assert 1 == 2"),
        ("pytest", "ERROR tests/test_a.py - ImportError: no x"),
        ("unittest", "FAILED (failures=1)"),
        ("unittest", "FAILED (errors=2, skipped=1)"),
        ("jest", "Tests:       1 failed, 2 passed, 3 total"),
        ("jest", "Test Suites: 1 failed, 1 total"),
        ("vitest", " Test Files  1 failed | 2 passed (3)"),
        ("vitest", "      Tests  4 failed | 9 passed (13)"),
        ("mocha", "  2 failing"),
        ("node --test", "# fail 1"),
        ("node --test", "\u{2139} fail 12"),
        ("npm", "npm ERR! Test failed.  See above for more details."),
        ("npm", "npm error code ELIFECYCLE"),
        ("npm", "\u{2009}ELIFECYCLE\u{2009} Command failed with exit code 1."),
        ("TAP", "not ok 2 - adds"),
        ("TAP", "    not ok 1 - inner"),
        ("phpunit", "FAILURES!"),
        ("phpunit", "Tests: 3, Assertions: 5, Failures: 1."),
        ("phpunit", "ERRORS!"),
        ("make", "make: *** [Makefile:3: test] Error 1"),
        ("make", "make[2]: *** No rule to make target 'x'.  Stop."),
        ("make", "/usr/bin/gmake: *** [all] Error 2"),
        ("make", "Makefile:3: *** missing separator.  Stop."),
        ("ninja", "ninja: build stopped: subcommand failed."),
        ("ctest", "80% tests passed, 1 tests failed out of 5"),
        ("rspec or minitest", "12 examples, 1 failure"),
        ("rspec or minitest", "4 runs, 9 assertions, 0 failures, 2 errors, 0 skips"),
        ("gradle or maven", "FAILURE: Build failed with an exception."),
        ("gradle or maven", "[INFO] BUILD FAILURE"),
        ("dotnet", "Failed!  - Failed:     1, Passed:     2, Skipped:     0, Total:     3"),
        ("a wasm trap", "RuntimeError: call stack exhausted"),
        ("a wasm trap", "error: RuntimeError: out of bounds memory access"),
        ("a wasm trap", "Thread 20 of process 3 failed with runtime error: RuntimeError: out of bounds memory access"),
        ("a panic of the engine", "thread 'main' panicked at lib/wasix/src/state/env.rs:41:9:"),
        ("a panic of the engine", "thread 'TokioTaskManager Thread Pool_thread_3' (77) panicked at /h/.cargo/git/checkouts/wasmer-1a2b/6f37119/lib/wasix/src/x.rs:1:2:"),
    ] {
        assert!(runners(&format!("before\n{line}\nafter\n")).contains(&runner), "{runner}: {line}");
    }
}

#[test]
fn a_green_run_and_a_sentence_about_failures_say_nothing() {
    for line in [
        "test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s",
        "test tests::a_FAILED_run_is_red ... ok",
        "the text \"test result: FAILED\" is what cargo prints",
        "error: this is fine",
        "warning: `x` (lib) generated 1 warning",
        "ok  \texample.com/add\t0.002s",
        "--- PASS: TestAdd (0.00s)",
        "# runtime/cgo\nld: warning: ignoring duplicate libraries",
        "./add.go:7:2: a line without its package",
        "FAILED",
        "FAIL-OPEN is off",
        "================== 3 passed, 1 xfailed, 1 warning in 0.12s ===================",
        "3 passed in 0.12s",
        "1 failed login in the last hour",
        "0 failed, 3 passed in 0.12s",
        "OK (skipped=1)",
        "OK (expected failures=1)",
        "Tests:       3 passed, 3 total",
        " Test Files  2 passed (2)",
        "  0 failing",
        "# fail 0",
        "\u{2139} fail 0",
        "npm warn deprecated x@1.0.0",
        "npm notice",
        "ok 1 - adds",
        "not ok 3 - later # TODO not written",
        "not ok 4 - other system # SKIP",
        "not okay with this",
        "OK (3 tests, 5 assertions)",
        "make: [Makefile:3: test] Error 1 (ignored)",
        "make[1]: Leaving directory '/x'",
        "100% tests passed, 0 tests failed out of 5",
        "12 examples, 0 failures",
        "4 runs, 9 assertions, 0 failures, 0 errors, 0 skips",
        "BUILD SUCCESSFUL in 3s",
        "[INFO] BUILD SUCCESS",
        "RuntimeError: maximum recursion depth exceeded",
        "RuntimeError: unreachable_host",
        "the text \"RuntimeError: unreachable\" is a trap",
        "thread 'tests::x' panicked at src/lib.rs:3:5:",
        "",
    ] {
        assert_eq!(runners(&format!("{line}\n")), Vec::<&str>::new(), "{line}");
    }
}

#[test]
fn colours_and_lines_written_over_are_read_as_a_person_sees_them() {
    let found = said("\u{1b}[1m\u{1b}[31merror\u{1b}[0m\u{1b}[1m:\u{1b}[0m test failed, to rerun pass `-p x`\r\n");
    assert_eq!(found.failures[0].line, "error: test failed, to rerun pass `-p x`");
    assert_eq!(runners("test result: \u{1b}[31mFAILED\u{1b}[0m. 0 passed; 1 failed; 0 ignored\n"), ["cargo"]);
    assert_eq!(runners("compiling 1/2\rcompiling 2/2\rmake: *** [x] Error 1\n"), ["make"]);
    // one line for each runner, the first one, and a long one is cut
    let found = said(&format!("not ok 1 - {}\nnot ok 2 - b\nFAILURES!\n", "a".repeat(5000)));
    assert_eq!(found.failures.iter().map(|f| f.runner).collect::<Vec<_>>(), ["TAP", "phpunit"]);
    assert_eq!(found.failures[0].line.chars().count(), QUOTED + 3);
}

#[test]
fn a_program_that_was_not_found_is_named() {
    for (line, name) in [
        ("/work/.azci-job/script.3.sh: line 3: git: command not found", "git"),
        ("x.sh: 3: jq: not found", "jq"),
        ("env: 'nope': No such file or directory", "nope"),
        ("env: \u{2018}python3\u{2019}: No such file or directory", "python3"),
        ("xargs: rg: No such file or directory", "rg"),
        ("timeout: failed to run command 'cargo': No such file or directory", "cargo"),
        ("FileNotFoundError: [Errno 44] No such file or directory: 'git'", "git"),
        ("FileNotFoundError: [Errno 2] No such file or directory: 'jq'", "jq"),
    ] {
        assert_eq!(said(line).missing.as_deref(), Some(name), "{line}");
    }
    for line in [
        "error: command not found",
        "the message is: command not found",
        "page: not found",
        "cat: x: No such file or directory",
        "bash: line 1: /etc/x: No such file or directory",
        "FileNotFoundError: [Errno 2] No such file or directory: 'notes.txt'",
        "FileNotFoundError: [Errno 2] No such file or directory: '/usr/bin/git'",
        "find: './x/y': No such file or directory",
        "",
    ] {
        assert_eq!(said(line).missing, None, "{line}");
    }
}

#[test]
fn an_interpreter_that_greets_a_person_is_found_and_its_version_line_is_not() {
    for line in [
        "Type \"help\", \"copyright\", \"credits\" or \"license\" for more information.",
        "Welcome to Node.js v22.24.0.",
        "Lua 5.1.5  Copyright (C) 1994-2012 Lua.org, PUC-Rio",
        "Enter \".help\" for usage hints.",
    ] {
        assert_eq!(said(&format!("before\n{line}\n>>> went on\n")).interactive.as_deref(), Some(line));
    }
    for line in ["Python 3.13.15", "v22.24.0", "Lua 5.4.9 is the tool of the store", "3.54.1 2026-10-16 14:45:20", "Type help for more information.", ">>> print(1)"] {
        assert_eq!(said(line).interactive, None, "{line}");
    }
}

#[test]
fn a_log_is_read_to_its_end_and_one_that_cannot_be_read_says_so() {
    let folder = crate::scratch::Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-said-{}", std::process::id())));
    std::fs::create_dir_all(&*folder).unwrap();
    let log = folder.join("log");
    // more than the 64 MiB from each end that were read before
    let filler = "a line of forty characters, as many do.\n".repeat(2 << 20);
    std::fs::write(&log, format!("FAILURES!\n{filler}not ok 1 - in the middle\n{filler}make: *** [x] Error 1\n")).unwrap();
    let runners = |log: &Path| match read(log) {
        Heard::Whole(said) => Ok(said.failures.iter().map(|failure| failure.runner).collect::<Vec<_>>()),
        Heard::Unread(why) => Err(why),
    };
    assert_eq!(runners(&log), Ok(vec!["phpunit", "TAP", "make"]));
    // a log that is not there, and one that opens and gives nothing
    for bad in [folder.join("none"), folder.to_path_buf()] {
        assert!(runners(&bad).unwrap_err().starts_with("the output cannot be read"), "{bad:?}");
    }
    // bytes that are no text, and a line without an end
    std::fs::write(&log, [b"\xff\xfe\n".to_vec(), b"x".repeat(100_000), b"\nFAILURES!".to_vec()].concat()).unwrap();
    assert_eq!(runners(&log), Ok(vec!["phpunit"]));
}
