use super::*;

// ------------------------------------------------------------------ helpers

fn run(format: Format, lines: &[&str]) -> Vec<Event> {
    let mut p = LineParser::new(format);
    let mut all = Vec::new();
    for l in lines {
        all.extend(p.push_line(l, false));
    }
    all.extend(p.finish(Some(1)));
    all
}

fn run_text(format: Format, text: &str) -> Vec<Event> {
    let lines: Vec<&str> = text.split('\n').collect();
    run(format, &lines)
}

fn diags(events: &[Event]) -> Vec<&Diagnostic> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Diagnostic(d) => Some(d),
            _ => None,
        })
        .collect()
}

fn texts(events: &[Event]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect()
}

fn done(events: &[Event]) -> (usize, usize) {
    match events.last() {
        Some(Event::Done { errors, warnings }) => (*errors, *warnings),
        other => panic!("the last event must be Done, got {:?}", other),
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

// ------------------------------------------------------------------ samples

/// A real `cargo check --message-format=json` line: E0308 with a second span that has a label.
const E0308: &str = r##"{"reason":"compiler-message","package_id":"path+file:///w/proj#proj@0.1.0","manifest_path":"/w/proj/Cargo.toml","target":{"kind":["bin"],"crate_types":["bin"],"name":"proj","src_path":"/w/proj/src/main.rs","edition":"2021","doc":true,"doctest":false,"test":true},"message":{"rendered":"error[E0308]: mismatched types\n --> src/main.rs:2:18\n  |\n2 |     let x: u32 = \"hello\";\n  |            ---   ^^^^^^^ expected `u32`, found `&str`\n  |            |\n  |            expected due to this\n\n","$message_type":"diagnostic","children":[],"code":{"code":"E0308","explanation":"Expected type did not match the received type.\n"},"level":"error","message":"mismatched types","spans":[{"byte_end":28,"byte_start":21,"column_end":25,"column_start":18,"expansion":null,"file_name":"src/main.rs","is_primary":true,"label":"expected `u32`, found `&str`","line_end":2,"line_start":2,"suggested_replacement":null,"suggestion_applicability":null,"text":[{"highlight_end":25,"highlight_start":18,"text":"    let x: u32 = \"hello\";"}]},{"byte_end":20,"byte_start":17,"column_end":15,"column_start":12,"expansion":null,"file_name":"src/main.rs","is_primary":false,"label":"expected due to this","line_end":2,"line_start":2,"suggested_replacement":null,"suggestion_applicability":null,"text":[{"highlight_end":15,"highlight_start":12,"text":"    let x: u32 = \"hello\";"}]}]}}"##;

/// A warning with the code `unused_variables`, a note child and a help child with a replacement.
const UNUSED: &str = r##"{"reason":"compiler-message","package_id":"path+file:///w/proj#proj@0.1.0","manifest_path":"/w/proj/Cargo.toml","target":{"kind":["bin"],"crate_types":["bin"],"name":"proj","src_path":"/w/proj/src/main.rs","edition":"2021","doc":true,"doctest":false,"test":true},"message":{"rendered":"warning: unused variable: `x`\n --> src/main.rs:2:9\n  |\n2 |     let x = 5;\n  |         ^ help: if this is intentional, prefix it with an underscore: `_x`\n  |\n  = note: `#[warn(unused_variables)]` on by default\n\n","$message_type":"diagnostic","children":[{"children":[],"code":null,"level":"note","message":"`#[warn(unused_variables)]` on by default","rendered":null,"spans":[]},{"children":[],"code":null,"level":"help","message":"if this is intentional, prefix it with an underscore","rendered":null,"spans":[{"byte_end":21,"byte_start":20,"column_end":10,"column_start":9,"expansion":null,"file_name":"src/main.rs","is_primary":true,"label":null,"line_end":2,"line_start":2,"suggested_replacement":"_x","suggestion_applicability":"MachineApplicable","text":[{"highlight_end":10,"highlight_start":9,"text":"    let x = 5;"}]}]}],"code":{"code":"unused_variables","explanation":null},"level":"warning","message":"unused variable: `x`","spans":[{"byte_end":21,"byte_start":20,"column_end":10,"column_start":9,"expansion":null,"file_name":"src/main.rs","is_primary":true,"label":"help: if this is intentional, prefix it with an underscore: `_x`","line_end":2,"line_start":2,"suggested_replacement":null,"suggestion_applicability":null,"text":[{"highlight_end":10,"highlight_start":9,"text":"    let x = 5;"}]}]}}"##;

/// An error with three spans: two secondary spans with labels come before the primary one.
const E0382: &str = r##"{"reason":"compiler-message","package_id":"path+file:///w/proj#proj@0.1.0","message":{"rendered":"error[E0382]: borrow of moved value: `v`\n --> src/main.rs:5:22\n  |\n3 |     let v = vec![1];\n  |         - move occurs because `v` has type `Vec<i32>`, which does not implement the `Copy` trait\n4 |     let w = v;\n  |             - value moved here\n5 |     println!(\"{:?}\", v);\n  |                      ^ value borrowed here after move\n\n","children":[],"code":{"code":"E0382","explanation":null},"level":"error","message":"borrow of moved value: `v`","spans":[{"column_end":10,"column_start":9,"file_name":"src/main.rs","is_primary":false,"label":"move occurs because `v` has type `Vec<i32>`, which does not implement the `Copy` trait","line_end":3,"line_start":3,"suggested_replacement":null,"text":[{"highlight_end":10,"highlight_start":9,"text":"    let v = vec![1];"}]},{"column_end":14,"column_start":13,"file_name":"src/main.rs","is_primary":false,"label":"value moved here","line_end":4,"line_start":4,"suggested_replacement":null,"text":[{"highlight_end":14,"highlight_start":13,"text":"    let w = v;"}]},{"column_end":23,"column_start":22,"file_name":"src/main.rs","is_primary":true,"label":"value borrowed here after move","line_end":5,"line_start":5,"suggested_replacement":null,"text":[{"highlight_end":23,"highlight_start":22,"text":"    println!(\"{:?}\", v);"}]}]}}"##;

const ARTIFACT: &str = r##"{"reason":"compiler-artifact","package_id":"path+file:///w/proj#proj@0.1.0","manifest_path":"/w/proj/Cargo.toml","target":{"kind":["bin"],"crate_types":["bin"],"name":"proj","src_path":"/w/proj/src/main.rs","edition":"2021","doc":true,"doctest":false,"test":false},"profile":{"opt_level":"0","debuginfo":2,"debug_assertions":true,"overflow_checks":true,"test":false},"features":[],"filenames":["/w/proj/target/debug/proj"],"executable":"/w/proj/target/debug/proj","fresh":false}"##;

const BUILD_FINISHED: &str = r##"{"reason":"build-finished","success":false}"##;

const BUILD_SCRIPT: &str = r##"{"reason":"build-script-executed","package_id":"path+file:///w/dep#dep@0.1.0","linked_libs":[],"linked_paths":[],"cfgs":[],"env":[],"out_dir":"/w/target/debug/build/dep-1/out"}"##;

const FAILURE_NOTE: &str = r##"{"reason":"compiler-message","package_id":"path+file:///w/proj#proj@0.1.0","message":{"rendered":"For more information about this error, try `rustc --explain E0308`.\n","$message_type":"diagnostic","children":[],"code":null,"level":"failure-note","message":"For more information about this error, try `rustc --explain E0308`.","spans":[]}}"##;

const ABORTING: &str = r##"{"reason":"compiler-message","package_id":"path+file:///w/proj#proj@0.1.0","message":{"rendered":"error: aborting due to 1 previous error\n\n","children":[],"code":null,"level":"error","message":"aborting due to 1 previous error","spans":[]}}"##;

const WARNINGS_EMITTED: &str = r##"{"reason":"compiler-message","package_id":"path+file:///w/proj#proj@0.1.0","message":{"rendered":"warning: 2 warnings emitted\n\n","children":[],"code":null,"level":"warning","message":"2 warnings emitted","spans":[]}}"##;

const CLIPPY: &str = r##"{"reason":"compiler-message","package_id":"path+file:///w/lib#lib@0.2.0","message":{"rendered":"warning: unneeded `return` statement\n --> src/lib.rs:3:5\n  |\n3 |     return 1;\n  |     ^^^^^^^^ help: remove `return`: `1`\n  |\n  = help: for further information visit https://rust-lang.github.io/rust-clippy/master/index.html#needless_return\n\n","children":[],"code":{"code":"clippy::needless_return","explanation":null},"level":"warning","message":"unneeded `return` statement","spans":[{"column_end":13,"column_start":5,"file_name":"src/lib.rs","is_primary":true,"label":"help: remove `return`: `1`","line_end":3,"line_start":3,"suggested_replacement":"1","text":[{"highlight_end":13,"highlight_start":5,"text":"    return 1;"}]}]}}"##;

const GO_BUILD: &str = "# example.com/hello\n./main.go:12:5: undefined: x\n./main.go:15:2: declared and not used: y\n./util.go:7:6: f redeclared in this block\n\t./util.go:3:6: other declaration of f\n./util.go:9: missing return\ntoo many errors\n";

const GO_VET: &str = "# example.com/hello\nvet: ./main.go:12:5: undefined: foo\n./main.go:20:2: fmt.Printf format %d has arg s of wrong type string\n./main.go:25:3: printf: Println call has possible Printf formatting directive %d\n./main.go:30:2: unreachable code\n";

const GO_TEST: &str = "--- FAIL: TestAdd (0.00s)\n    calc_test.go:14: Add(2, 3) = 6, want 5\n    calc_test.go:18: second check failed:\n        got 1\n        want 2\n--- FAIL: TestDiv (0.00s)\npanic: runtime error: integer divide by zero [recovered]\n\tpanic: runtime error: integer divide by zero\n\ngoroutine 7 [running]:\ntesting.tRunner.func1.2({0x1004a2e40, 0x1004d8d68})\n\t/usr/local/go/src/testing/testing.go:1396 +0x24e\ntesting.tRunner.func1()\n\t/usr/local/go/src/testing/testing.go:1399 +0x39f\npanic({0x1004a2e40, 0x1004d8d68})\n\t/usr/local/go/src/runtime/panic.go:884 +0x213\nexample.com/calc.Div(...)\n\t/home/me/calc/calc.go:22\nexample.com/calc.TestDiv(0x14000102000)\n\t/home/me/calc/calc_test.go:30 +0x1c\ntesting.tRunner(0x14000102000, 0x1004d9a38)\n\t/usr/local/go/src/testing/testing.go:1446 +0xe5\ncreated by testing.(*T).Run\n\t/usr/local/go/src/testing/testing.go:1493 +0x35f\nexit status 2\nFAIL\texample.com/calc\t0.012s\nFAIL\n";

const GOLANGCI: &str = r##"{"Issues":[{"FromLinter":"errcheck","Text":"Error return value of `f.Close` is not checked","Severity":"","SourceLines":["\tdefer f.Close()"],"Replacement":null,"Pos":{"Filename":"main.go","Offset":210,"Line":14,"Column":12},"ExpectNoLint":false,"ExpectedNoLintLinter":""},{"FromLinter":"govet","Text":"printf: non-constant format string in call to fmt.Printf","Severity":"error","SourceLines":["\tfmt.Printf(s)"],"Pos":{"Filename":"util/x.go","Offset":88,"Line":9,"Column":2}}],"Report":{"Warnings":[],"Linters":[{"Name":"errcheck","Enabled":true}]}}"##;

// ------------------------------------------------------------------ cargo json

#[test]
fn cargo_e0308_is_one_diagnostic_at_the_primary_span() {
    let ev = run(Format::CargoJson, &[E0308]);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    let d = ds[0];
    assert_eq!(d.severity, Severity::Error);
    assert_eq!(d.file, "src/main.rs");
    assert_eq!((d.line, d.column, d.end_line, d.end_column), (2, 18, 2, 25));
    assert_eq!(d.code, "E0308");
    assert_eq!(d.message, "mismatched types");
    assert_eq!(d.source, "rustc");
    assert!(d.rendered.starts_with("error[E0308]: mismatched types\n --> src/main.rs:2:18"));
    assert!(d.rendered.ends_with("expected due to this"));
    assert_eq!(done(&ev), (1, 0));
}

#[test]
fn cargo_rendered_lines_come_out_as_text_after_the_diagnostic() {
    let ev = run(Format::CargoJson, &[E0308]);
    assert!(matches!(ev.first(), Some(Event::Diagnostic(_))));
    let t = texts(&ev);
    assert_eq!(t.len(), 7);
    assert_eq!(t[0], "error[E0308]: mismatched types");
    assert_eq!(t[1], " --> src/main.rs:2:18");
    assert_eq!(t[3], "2 |     let x: u32 = \"hello\";");
    assert_eq!(t[6], "  |            expected due to this");
}

#[test]
fn cargo_warning_with_children_is_one_warning() {
    let ev = run(Format::CargoJson, &[UNUSED]);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    let d = ds[0];
    assert_eq!(d.severity, Severity::Warning);
    assert_eq!(d.code, "unused_variables");
    assert_eq!(d.message, "unused variable: `x`");
    assert_eq!((d.file.as_str(), d.line, d.column, d.end_line, d.end_column), ("src/main.rs", 2, 9, 2, 10));
    // The note and the help stay inside the rendered text.
    assert!(d.rendered.contains("= note: `#[warn(unused_variables)]` on by default"));
    assert_eq!(done(&ev), (0, 1));
}

#[test]
fn cargo_multi_span_error_uses_the_primary_span() {
    let ev = run(Format::CargoJson, &[E0382]);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    assert_eq!(ds[0].code, "E0382");
    assert_eq!((ds[0].line, ds[0].column, ds[0].end_column), (5, 22, 23));
    assert_eq!(ds[0].message, "borrow of moved value: `v`");
}

#[test]
fn cargo_char_columns_become_byte_columns() {
    // `    let s = "é"; let t: u32 = "x";` : the span "x" starts at character 31, but at byte 32.
    let line = r##"{"reason":"compiler-message","message":{"rendered":"error: x\n","children":[],"code":null,"level":"error","message":"x","spans":[{"column_end":34,"column_start":31,"file_name":"src/a.rs","is_primary":true,"label":null,"line_end":1,"line_start":1,"suggested_replacement":null,"text":[{"highlight_end":34,"highlight_start":31,"text":"    let s = \"é\"; let t: u32 = \"x\";"}]}]}}"##;
    let ev = run(Format::CargoJson, &[line]);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    assert_eq!((ds[0].column, ds[0].end_column), (32, 35));
}

#[test]
fn cargo_multiline_span_takes_its_end_from_the_last_text_line() {
    let line = r##"{"reason":"compiler-message","message":{"rendered":"error: y\n","children":[],"code":{"code":"E0001","explanation":null},"level":"error","message":"y","spans":[{"column_end":3,"column_start":5,"file_name":"src/a.rs","is_primary":true,"label":null,"line_end":3,"line_start":1,"suggested_replacement":null,"text":[{"highlight_end":10,"highlight_start":5,"text":"    foo(1,"},{"highlight_end":6,"highlight_start":1,"text":"      2,"},{"highlight_end":3,"highlight_start":1,"text":"é)"}]}]}}"##;
    let ev = run(Format::CargoJson, &[line]);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    assert_eq!((ds[0].line, ds[0].column, ds[0].end_line, ds[0].end_column), (1, 5, 3, 4));
}

#[test]
fn cargo_span_without_text_keeps_the_columns() {
    let line = r##"{"reason":"compiler-message","message":{"rendered":"error: z\n","children":[],"code":null,"level":"error","message":"z","spans":[{"column_end":9,"column_start":7,"file_name":"src/b.rs","is_primary":true,"label":null,"line_end":4,"line_start":4,"suggested_replacement":null,"text":[]}]}}"##;
    let ev = run(Format::CargoJson, &[line]);
    let ds = diags(&ev);
    assert_eq!((ds[0].line, ds[0].column, ds[0].end_column), (4, 7, 9));
}

#[test]
fn cargo_artifact_build_finished_and_script_lines_give_nothing() {
    let ev = run(Format::CargoJson, &[ARTIFACT, BUILD_FINISHED, BUILD_SCRIPT]);
    assert_eq!(ev, vec![Event::Done { errors: 0, warnings: 0 }]);
}

#[test]
fn cargo_failure_note_is_text_only() {
    let ev = run(Format::CargoJson, &[FAILURE_NOTE]);
    assert!(diags(&ev).is_empty());
    assert_eq!(texts(&ev), vec!["For more information about this error, try `rustc --explain E0308`."]);
    assert_eq!(done(&ev), (0, 0));
}

#[test]
fn cargo_summary_lines_are_text_only() {
    let ev = run(Format::CargoJson, &[E0308, ABORTING, WARNINGS_EMITTED]);
    assert_eq!(diags(&ev).len(), 1);
    assert!(texts(&ev).contains(&"error: aborting due to 1 previous error"));
    assert!(texts(&ev).contains(&"warning: 2 warnings emitted"));
    assert_eq!(done(&ev), (1, 0));
}

#[test]
fn cargo_clippy_lints_have_the_source_clippy() {
    let ev = run(Format::CargoJson, &[CLIPPY, UNUSED]);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 2);
    assert_eq!(ds[0].source, "clippy");
    assert_eq!(ds[0].code, "clippy::needless_return");
    assert_eq!((ds[0].file.as_str(), ds[0].line, ds[0].column, ds[0].end_column), ("src/lib.rs", 3, 5, 13));
    assert_eq!(ds[1].source, "rustc");
    assert_eq!(done(&ev), (0, 2));
}

#[test]
fn cargo_internal_compiler_error_is_an_error() {
    let line = r##"{"reason":"compiler-message","message":{"rendered":"error: internal compiler error: boom\n","children":[],"code":null,"level":"error: internal compiler error","message":"boom","spans":[]}}"##;
    let ev = run(Format::CargoJson, &[line]);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    assert_eq!(ds[0].severity, Severity::Error);
    assert_eq!((ds[0].file.as_str(), ds[0].line), ("", 0));
    assert_eq!(done(&ev), (1, 0));
}

#[test]
fn cargo_message_without_spans_takes_the_location_of_a_child() {
    let line = r##"{"reason":"compiler-message","message":{"rendered":"error: q\n","children":[{"children":[],"code":null,"level":"note","message":"n","rendered":null,"spans":[{"column_end":4,"column_start":2,"file_name":"src/c.rs","is_primary":true,"label":null,"line_end":8,"line_start":8,"suggested_replacement":null,"text":[]}]}],"code":null,"level":"error","message":"q","spans":[]}}"##;
    let ev = run(Format::CargoJson, &[line]);
    let ds = diags(&ev);
    assert_eq!((ds[0].file.as_str(), ds[0].line, ds[0].column), ("src/c.rs", 8, 2));
}

#[test]
fn cargo_note_and_help_levels_are_not_counted() {
    let note = r##"{"reason":"compiler-message","message":{"rendered":"note: n\n","children":[],"code":null,"level":"note","message":"n","spans":[]}}"##;
    let help = r##"{"reason":"compiler-message","message":{"rendered":"help: h\n","children":[],"code":null,"level":"help","message":"h","spans":[]}}"##;
    let ev = run(Format::CargoJson, &[note, help]);
    let ds = diags(&ev);
    assert_eq!(ds.iter().map(|d| d.severity).collect::<Vec<_>>(), vec![Severity::Note, Severity::Help]);
    assert_eq!(done(&ev), (0, 0));
}

#[test]
fn cargo_stderr_lines_are_text() {
    let mut p = LineParser::new(Format::CargoJson);
    let a = p.push_line("   Compiling proj v0.1.0 (/w/proj)", true);
    let b = p.push_line("    Finished dev [unoptimized + debuginfo] target(s) in 0.52s", true);
    // Even a JSON line on stderr is text.
    let c = p.push_line(BUILD_FINISHED, true);
    assert_eq!(a, vec![Event::Text("   Compiling proj v0.1.0 (/w/proj)".to_owned())]);
    assert_eq!(b.len(), 1);
    assert_eq!(c, vec![Event::Text(BUILD_FINISHED.to_owned())]);
}

#[test]
fn cargo_stdout_lines_that_are_not_cargo_json_are_text() {
    let ev = run(Format::CargoJson, &["hello from the program", "{\"not\":\"cargo\"}", "{broken", ""]);
    assert!(diags(&ev).is_empty());
    assert_eq!(texts(&ev), vec!["hello from the program", "{\"not\":\"cargo\"}", "{broken", ""]);
}

#[test]
fn cargo_a_mixed_run_gives_the_counts() {
    let ev = run(Format::CargoJson, &[ARTIFACT, UNUSED, E0308, E0382, FAILURE_NOTE, ABORTING, BUILD_FINISHED]);
    assert_eq!(diags(&ev).len(), 3);
    assert_eq!(done(&ev), (2, 1));
}

#[test]
fn cargo_a_flood_is_capped_and_still_counted() {
    let mut p = LineParser::new(Format::CargoJson);
    let mut diag_events = 0;
    let mut text_events = 0;
    for _ in 0..10_000 {
        for e in p.push_line(UNUSED, false) {
            match e {
                Event::Diagnostic(_) => diag_events += 1,
                Event::Text(_) => text_events += 1,
                Event::Done { .. } => {}
            }
        }
    }
    assert_eq!(diag_events, MAX_DIAGNOSTICS);
    assert_eq!(text_events, MAX_DIAGNOSTICS * 7);
    assert_eq!(done(&p.finish(Some(0))), (0, 10_000));
}

#[test]
fn a_long_text_line_is_cut_after_4000_characters() {
    let mut p = LineParser::new(Format::CargoJson);
    let long = "x".repeat(10_000);
    let ev = p.push_line(&long, true);
    match ev.as_slice() {
        [Event::Text(t)] => {
            assert_eq!(t.chars().count(), MAX_TEXT_CHARS + 1);
            assert!(t.ends_with('\u{2026}'));
        }
        other => panic!("one Text expected, got {:?}", other),
    }
    // A line of exactly the limit stays whole, and a multibyte character is never split.
    let exact = "\u{e9}".repeat(MAX_TEXT_CHARS);
    assert_eq!(p.push_line(&exact, true), vec![Event::Text(exact.clone())]);
    let over = "\u{e9}".repeat(MAX_TEXT_CHARS + 5);
    match p.push_line(&over, true).as_slice() {
        [Event::Text(t)] => assert_eq!(t.chars().count(), MAX_TEXT_CHARS + 1),
        other => panic!("one Text expected, got {:?}", other),
    }
}

#[test]
fn a_json_line_over_1_mib_is_not_parsed() {
    let pad = "a".repeat(MAX_JSON_LINE_BYTES);
    let line = format!("{{\"reason\":\"compiler-message\",\"pad\":\"{}\"}}", pad);
    let mut p = LineParser::new(Format::CargoJson);
    let ev = p.push_line(&line, false);
    assert_eq!(ev.len(), 1);
    match &ev[0] {
        Event::Text(t) => assert_eq!(t.chars().count(), MAX_TEXT_CHARS + 1),
        other => panic!("Text expected, got {:?}", other),
    }
}

#[test]
fn cargo_every_prefix_of_a_line_never_panics() {
    for sample in [E0308, UNUSED, E0382, CLIPPY] {
        for end in 0..=sample.len() {
            if let Some(prefix) = sample.get(..end) {
                let ev = run(Format::CargoJson, &[prefix]);
                assert!(matches!(ev.last(), Some(Event::Done { .. })));
            }
        }
    }
}

// ------------------------------------------------------------------ go build and vet

#[test]
fn go_build_output_gives_one_diagnostic_per_finding() {
    let ev = run_text(Format::GoText, GO_BUILD);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 4);
    assert_eq!((ds[0].file.as_str(), ds[0].line, ds[0].column), ("./main.go", 12, 5));
    assert_eq!(ds[0].message, "undefined: x");
    assert_eq!(ds[0].severity, Severity::Error);
    assert_eq!(ds[0].source, "go");
    assert_eq!(ds[0].rendered, "./main.go:12:5: undefined: x");
    assert_eq!(ds[1].message, "declared and not used: y");
    assert_eq!((ds[3].file.as_str(), ds[3].line, ds[3].column), ("./util.go", 9, 0));
    assert_eq!(ds[3].message, "missing return");
    assert_eq!(done(&ev), (4, 0));
}

#[test]
fn go_tab_lines_continue_the_message() {
    let ev = run_text(Format::GoText, GO_BUILD);
    let ds = diags(&ev);
    assert_eq!(ds[2].message, "f redeclared in this block\n./util.go:3:6: other declaration of f");
    assert_eq!(ds[2].rendered, "./util.go:7:6: f redeclared in this block\n./util.go:3:6: other declaration of f");
    assert_eq!((ds[2].line, ds[2].column), (7, 6));
}

#[test]
fn go_every_line_is_also_text() {
    let ev = run_text(Format::GoText, GO_BUILD);
    let t = texts(&ev);
    assert_eq!(t[0], "# example.com/hello");
    assert_eq!(t[4], "\t./util.go:3:6: other declaration of f");
    assert_eq!(t[6], "too many errors");
    // The diagnostic of a finding with continuation lines comes after its last line.
    let pos_diag = ev.iter().position(|e| matches!(e, Event::Diagnostic(d) if d.line == 7)).unwrap_or(0);
    let pos_cont = ev.iter().position(|e| matches!(e, Event::Text(t) if t.starts_with('\t'))).unwrap_or(usize::MAX);
    assert!(pos_diag > pos_cont);
}

#[test]
fn go_paths_stay_as_printed() {
    let ev = run(
        Format::GoText,
        &[
            "main.go:3:4: a",
            "pkg/sub/x.go:5: b",
            "/abs/path/y.go:6:7: c",
            "C:\\proj\\z.go:8:9: d",
            "/Users/me/My Proj/w.go:1:2: e",
        ],
    );
    let ds = diags(&ev);
    let got: Vec<(&str, u32, u32, &str)> = ds.iter().map(|d| (d.file.as_str(), d.line, d.column, d.message.as_str())).collect();
    assert_eq!(
        got,
        vec![
            ("main.go", 3, 4, "a"),
            ("pkg/sub/x.go", 5, 0, "b"),
            ("/abs/path/y.go", 6, 7, "c"),
            ("C:\\proj\\z.go", 8, 9, "d"),
            ("/Users/me/My Proj/w.go", 1, 2, "e"),
        ]
    );
}

#[test]
fn go_noise_lines_are_text_only() {
    let ev = run(
        Format::GoText,
        &[
            "go: downloading github.com/pkg/errors v0.9.1",
            "go: finding module for package example.com/x",
            "FAIL\texample.com/hello [build failed]",
            "FAIL example.com/other [build failed]",
            "exit status 1",
            "some words: with colons: and 12: numbers",
            "",
        ],
    );
    assert!(diags(&ev).is_empty());
    assert_eq!(texts(&ev).len(), 7);
    assert_eq!(done(&ev), (0, 0));
}

#[test]
fn go_colour_codes_are_removed() {
    let ev = run(Format::GoText, &["\u{1b}[31m./a.go:1:2: undefined: x\u{1b}[0m"]);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    assert_eq!((ds[0].file.as_str(), ds[0].message.as_str()), ("./a.go", "undefined: x"));
    assert_eq!(texts(&ev), vec!["./a.go:1:2: undefined: x"]);
}

#[test]
fn go_carriage_returns_are_ignored() {
    let ev = run_text(Format::GoText, "# p\r\n./a.go:1:2: bad\r\n\t./a.go:0:1: more\r\n");
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    assert_eq!(ds[0].message, "bad\n./a.go:0:1: more");
}

#[test]
fn go_vet_findings_have_the_source_vet() {
    let ev = run_text(Format::GoText, GO_VET);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 4);
    // The `vet:` prefix.
    assert_eq!((ds[0].source, ds[0].severity, ds[0].message.as_str()), ("vet", Severity::Warning, "undefined: foo"));
    assert_eq!((ds[0].line, ds[0].column), (12, 5));
    // A known message shape without a prefix.
    assert_eq!((ds[1].source, ds[1].code.as_str()), ("vet", ""));
    // The analyzer name before the message is the code.
    assert_eq!((ds[2].source, ds[2].code.as_str()), ("vet", "printf"));
    assert_eq!(ds[2].message, "Println call has possible Printf formatting directive %d");
    assert_eq!(ds[3].message, "unreachable code");
    assert_eq!(done(&ev), (0, 4));
}

#[test]
fn go_a_flood_is_capped_and_still_counted() {
    let mut p = LineParser::new(Format::GoText);
    let mut diag_events = 0;
    for i in 0..10_000 {
        for e in p.push_line(&format!("./a.go:{}:2: undefined: x", i + 1), false) {
            if matches!(e, Event::Diagnostic(_)) {
                diag_events += 1;
            }
        }
    }
    for e in p.finish(None) {
        if matches!(e, Event::Diagnostic(_)) {
            diag_events += 1;
        }
    }
    assert_eq!(diag_events, MAX_DIAGNOSTICS);
    assert_eq!(done(&p.finish(None)), (10_000, 0));
}

#[test]
fn go_every_prefix_never_panics() {
    for sample in [GO_BUILD, GO_VET] {
        for end in 0..=sample.len() {
            if let Some(prefix) = sample.get(..end) {
                let ev = run_text(Format::GoText, prefix);
                assert!(matches!(ev.last(), Some(Event::Done { .. })));
            }
        }
    }
}

// ------------------------------------------------------------------ go test

#[test]
fn gotest_failure_lines_and_a_panic_become_diagnostics() {
    let ev = run_text(Format::GoTestText, GO_TEST);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 3);
    assert_eq!((ds[0].file.as_str(), ds[0].line, ds[0].column), ("calc_test.go", 14, 0));
    assert_eq!((ds[0].code.as_str(), ds[0].source, ds[0].severity), ("TestAdd", "test", Severity::Error));
    assert_eq!(ds[0].message, "Add(2, 3) = 6, want 5");
    assert_eq!((ds[1].file.as_str(), ds[1].line), ("calc_test.go", 18));
    assert_eq!(ds[1].message, "second check failed:\ngot 1\nwant 2");
    assert_eq!(done(&ev), (3, 0));
}

#[test]
fn gotest_the_panic_points_at_the_first_user_frame() {
    let ev = run_text(Format::GoTestText, GO_TEST);
    let ds = diags(&ev);
    let p = ds[2];
    assert_eq!(p.code, "panic");
    assert_eq!(p.message, "runtime error: integer divide by zero");
    // The frames of testing and runtime are skipped; calc.go:22 comes first.
    assert_eq!((p.file.as_str(), p.line), ("/home/me/calc/calc.go", 22));
    assert_eq!(p.source, "test");
    assert!(p.rendered.starts_with("panic: runtime error: integer divide by zero [recovered]"));
    assert!(p.rendered.contains("goroutine 7 [running]:"));
    assert!(p.rendered.contains("/home/me/calc/calc_test.go:30 +0x1c"));
}

#[test]
fn gotest_a_panic_without_a_user_frame_has_no_location() {
    let text = "panic: boom\n\ngoroutine 1 [running]:\nruntime.main()\n\t/usr/local/go/src/runtime/proc.go:250 +0x1\nexit status 2\n";
    let ev = run_text(Format::GoTestText, text);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    assert_eq!((ds[0].file.as_str(), ds[0].line, ds[0].message.as_str()), ("", 0, "boom"));
}

#[test]
fn gotest_a_panic_that_ends_the_text_is_still_given() {
    let text = "panic: boom\n\ngoroutine 1 [running]:\nmain.run()\n\t/w/main.go:7 +0x1";
    let ev = run_text(Format::GoTestText, text);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    assert_eq!((ds[0].file.as_str(), ds[0].line), ("/w/main.go", 7));
}

#[test]
fn gotest_a_fatal_error_is_read_like_a_panic() {
    let text = "fatal error: all goroutines are asleep - deadlock!\n\ngoroutine 1 [chan receive]:\nmain.main()\n\t/w/main.go:9 +0x2c\nexit status 2\n";
    let ev = run_text(Format::GoTestText, text);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    assert_eq!(ds[0].message, "all goroutines are asleep - deadlock!");
    assert_eq!((ds[0].file.as_str(), ds[0].line), ("/w/main.go", 9));
}

#[test]
fn gotest_verbose_logs_of_passing_tests_are_dropped() {
    let text = "=== RUN   TestOk\n    ok_test.go:5: just a log\n--- PASS: TestOk (0.00s)\n=== RUN   TestBad\n=== RUN   TestBad/sub\n    bad_test.go:9: boom\n--- FAIL: TestBad (0.00s)\n    --- FAIL: TestBad/sub (0.00s)\nFAIL\nFAIL\texample.com/x\t0.01s\n";
    let ev = run_text(Format::GoTestText, text);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    assert_eq!((ds[0].file.as_str(), ds[0].line, ds[0].code.as_str()), ("bad_test.go", 9, "TestBad/sub"));
    assert_eq!(done(&ev), (1, 0));
}

#[test]
fn gotest_a_skip_message_is_not_a_finding() {
    let text = "=== RUN   TestSkip\n    s_test.go:3: skipping on this machine\n--- SKIP: TestSkip (0.00s)\nPASS\nok  \texample.com/x\t0.01s\n";
    let ev = run_text(Format::GoTestText, text);
    assert!(diags(&ev).is_empty());
    assert_eq!(done(&ev), (0, 0));
}

#[test]
fn gotest_a_failed_test_without_a_log_gets_one_entry_without_location() {
    let text = "--- FAIL: TestSilent (0.00s)\nFAIL\nFAIL\texample.com/x\t0.01s\n";
    let ev = run_text(Format::GoTestText, text);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    assert_eq!((ds[0].file.as_str(), ds[0].line, ds[0].code.as_str()), ("", 0, "TestSilent"));
    assert_eq!(ds[0].rendered, "--- FAIL: TestSilent");
}

#[test]
fn gotest_a_parent_of_a_failed_subtest_adds_no_entry() {
    let text = "--- FAIL: TestP (0.00s)\n    --- FAIL: TestP/a (0.00s)\n        p_test.go:4: bad a\n    --- FAIL: TestP/b (0.00s)\nFAIL\n";
    let ev = run_text(Format::GoTestText, text);
    let ds = diags(&ev);
    let codes: Vec<&str> = ds.iter().map(|d| d.code.as_str()).collect();
    // TestP/a has its location, TestP/b has an entry without one, TestP has none.
    assert_eq!(codes, vec!["TestP/a", "TestP/b"]);
}

#[test]
fn gotest_build_errors_are_read_like_go_build() {
    let text = "# example.com/foo [example.com/foo.test]\n./foo_test.go:9:2: undefined: bar\n\t./foo.go:3:6: other\nFAIL\texample.com/foo [build failed]\n";
    let ev = run_text(Format::GoTestText, text);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    assert_eq!((ds[0].source, ds[0].file.as_str(), ds[0].line, ds[0].column), ("go", "./foo_test.go", 9, 2));
    assert_eq!(ds[0].message, "undefined: bar\n./foo.go:3:6: other");
}

#[test]
fn gotest_a_run_with_only_passes_has_no_findings() {
    let text = "=== RUN   TestA\n--- PASS: TestA (0.00s)\nPASS\nok  \texample.com/x\t0.003s\n?   \texample.com/y\t[no test files]\n";
    let ev = run_text(Format::GoTestText, text);
    assert!(diags(&ev).is_empty());
    assert_eq!(texts(&ev).len(), 6);
}

#[test]
fn gotest_every_prefix_never_panics() {
    for end in 0..=GO_TEST.len() {
        if let Some(prefix) = GO_TEST.get(..end) {
            let ev = run_text(Format::GoTestText, prefix);
            assert!(matches!(ev.last(), Some(Event::Done { .. })));
        }
    }
}

// ------------------------------------------------------------------ golangci

#[test]
fn golangci_issues_become_diagnostics_at_the_finish() {
    let mut p = LineParser::new(Format::GolangciJson);
    assert!(diags(&p.push_line(GOLANGCI, false)).is_empty());
    let ev = p.finish(Some(1));
    let ds = diags(&ev);
    assert_eq!(ds.len(), 2);
    assert_eq!((ds[0].file.as_str(), ds[0].line, ds[0].column), ("main.go", 14, 12));
    assert_eq!((ds[0].code.as_str(), ds[0].source, ds[0].severity), ("errcheck", "golangci", Severity::Warning));
    assert_eq!(ds[0].message, "Error return value of `f.Close` is not checked");
    assert_eq!(ds[0].rendered, "main.go:14:12: Error return value of `f.Close` is not checked (errcheck)\n\tdefer f.Close()");
    assert_eq!((ds[1].file.as_str(), ds[1].severity, ds[1].code.as_str()), ("util/x.go", Severity::Error, "govet"));
    assert_eq!(done(&ev), (1, 1));
    // The rendered lines of each issue are text.
    assert_eq!(texts(&ev).len(), 4);
}

#[test]
fn golangci_log_lines_before_the_json_are_text() {
    let mut p = LineParser::new(Format::GolangciJson);
    let a = p.push_line("level=info msg=\"[config_reader] Config search paths: [./ /w]\"", true);
    let b = p.push_line("running linters", false);
    let c = p.push_line(GOLANGCI, false);
    let d = p.push_line("level=warning msg=\"late\"", true);
    assert_eq!(a.len(), 1);
    assert_eq!(b, vec![Event::Text("running linters".to_owned())]);
    assert!(c.is_empty());
    assert_eq!(d.len(), 1);
    assert_eq!(diags(&p.finish(None)).len(), 2);
}

#[test]
fn golangci_an_indented_document_over_many_lines_is_read() {
    let doc = "{\n  \"Issues\": [\n    {\n      \"FromLinter\": \"unused\",\n      \"Text\": \"func `f` is unused\",\n      \"Severity\": \"warning\",\n      \"SourceLines\": [],\n      \"Pos\": {\n        \"Filename\": \"a.go\",\n        \"Offset\": 3,\n        \"Line\": 2,\n        \"Column\": 6\n      }\n    }\n  ],\n  \"Report\": {}\n}\n";
    let ev = run_text(Format::GolangciJson, doc);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    assert_eq!((ds[0].file.as_str(), ds[0].line, ds[0].column, ds[0].code.as_str()), ("a.go", 2, 6, "unused"));
    assert_eq!(done(&ev), (0, 1));
}

#[test]
fn golangci_no_issues_is_fine() {
    for doc in ["{\"Issues\":null,\"Report\":{}}", "{\"Issues\":[]}", "{}"] {
        let ev = run(Format::GolangciJson, &[doc]);
        assert!(diags(&ev).is_empty());
        assert_eq!(done(&ev), (0, 0));
    }
}

#[test]
fn golangci_a_broken_document_gives_text_and_no_crash() {
    let ev = run(Format::GolangciJson, &["{\"Issues\":[{\"FromLinter\":\"a\","]);
    assert!(diags(&ev).is_empty());
    assert_eq!(texts(&ev).len(), 1);
    assert_eq!(done(&ev), (0, 0));
}

#[test]
fn golangci_an_issue_without_a_position_has_no_location() {
    let ev = run(Format::GolangciJson, &["{\"Issues\":[{\"FromLinter\":\"typecheck\",\"Text\":\"broken\",\"Severity\":\"info\"}]}"]);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    assert_eq!((ds[0].file.as_str(), ds[0].line, ds[0].column, ds[0].severity), ("", 0, 0, Severity::Note));
}

#[test]
fn golangci_a_flood_of_issues_is_capped() {
    let one = "{\"FromLinter\":\"l\",\"Text\":\"t\",\"Severity\":\"\",\"Pos\":{\"Filename\":\"a.go\",\"Line\":1,\"Column\":1}}";
    let doc = format!("{{\"Issues\":[{}]}}", vec![one; 6000].join(","));
    let ev = run(Format::GolangciJson, &[&doc]);
    assert_eq!(diags(&ev).len(), MAX_DIAGNOSTICS);
    assert_eq!(done(&ev), (0, 6000));
}

// ------------------------------------------------------------------ all formats

#[test]
fn finish_can_be_called_twice() {
    let mut p = LineParser::new(Format::GoText);
    p.push_line("./a.go:1:2: bad", false);
    let first = p.finish(Some(2));
    assert_eq!(first.len(), 2);
    assert_eq!(p.finish(Some(2)), vec![Event::Done { errors: 1, warnings: 0 }]);
}

#[test]
fn an_empty_run_is_just_done() {
    for f in [Format::CargoJson, Format::GoText, Format::GoTestText, Format::GolangciJson] {
        assert_eq!(LineParser::new(f).finish(None), vec![Event::Done { errors: 0, warnings: 0 }]);
    }
}

#[test]
fn garbage_lines_never_panic() {
    let mut rng = Rng(0x2545f4914f6cdd1d);
    for f in [Format::CargoJson, Format::GoText, Format::GoTestText, Format::GolangciJson] {
        let mut p = LineParser::new(f);
        for _ in 0..400 {
            let len = (rng.next() % 120) as usize;
            let bytes: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
            let line = String::from_utf8_lossy(&bytes);
            let _ = p.push_line(&line, rng.next() & 1 == 0);
        }
        assert!(matches!(p.finish(Some(1)).last(), Some(Event::Done { .. })));
    }
}

#[test]
fn lines_made_of_the_right_pieces_never_panic() {
    let pieces = [
        "./a.go", ":", "12", ":", "5", ": ", "panic: ", "goroutine 1 [running]:", "\t", "    ", "--- FAIL: ", "TestX",
        "=== RUN ", "FAIL", "ok  ", "{\"Issues\":[", "}", "\u{1b}[", "31m", "é", " +0x1d", "vet: ", "printf: ", "# pkg",
    ];
    let mut rng = Rng(7);
    for f in [Format::GoText, Format::GoTestText, Format::GolangciJson, Format::CargoJson] {
        let mut p = LineParser::new(f);
        for _ in 0..600 {
            let n = (rng.next() % 8) as usize;
            let line: String = (0..n).map(|_| pieces[(rng.next() % pieces.len() as u64) as usize]).collect();
            let _ = p.push_line(&line, false);
        }
        assert!(matches!(p.finish(None).last(), Some(Event::Done { .. })));
    }
}

#[test]
fn a_huge_line_in_every_format_is_survived() {
    let huge = "a".repeat(2 * 1024 * 1024);
    for f in [Format::CargoJson, Format::GoText, Format::GoTestText, Format::GolangciJson] {
        let mut p = LineParser::new(f);
        for e in p.push_line(&huge, false) {
            if let Event::Text(t) = e {
                assert!(t.chars().count() <= MAX_TEXT_CHARS + 1);
            }
        }
        let with_prefix = format!("./a.go:1:2: {}", huge);
        for e in p.push_line(&with_prefix, false) {
            if let Event::Text(t) = e {
                assert!(t.chars().count() <= MAX_TEXT_CHARS + 1);
            }
        }
        let _ = p.finish(None);
    }
}

#[test]
fn a_long_continuation_does_not_grow_without_a_limit() {
    let mut p = LineParser::new(Format::GoText);
    p.push_line("./a.go:1:2: start", false);
    let big = format!("\t{}", "x".repeat(30_000));
    for _ in 0..10 {
        p.push_line(&big, false);
    }
    let ev = p.finish(None);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    assert!(ds[0].message.len() <= 64 * 1024);
}

// ------------------------------------------------------------------ helpers of the module

#[test]
fn split_go_location_reads_the_shapes() {
    assert_eq!(split_go_location("a.go:1:2: m"), Some(("a.go", 1, 2, "m")));
    assert_eq!(split_go_location("a.go:1: m"), Some(("a.go", 1, 0, "m")));
    assert_eq!(split_go_location("./a.go:10:20:"), Some(("./a.go", 10, 20, "")));
    assert_eq!(split_go_location("a.go:1:2"), None);
    assert_eq!(split_go_location("a.go:x:2: m"), None);
    assert_eq!(split_go_location(":1:2: m"), None);
    assert_eq!(split_go_location("no location here"), None);
    assert_eq!(split_go_location("a.go:1:2:m"), None);
    assert_eq!(split_go_location("a.go:99999999999999:2: m").map(|l| l.1), Some(u32::MAX));
}

#[test]
fn byte_column_counts_bytes() {
    assert_eq!(byte_column(Some("abc"), 1), 1);
    assert_eq!(byte_column(Some("abc"), 3), 3);
    assert_eq!(byte_column(Some("\u{e9}bc"), 3), 4);
    assert_eq!(byte_column(Some("\u{1f600}x"), 2), 5);
    // After the end of the line the characters count one byte each.
    assert_eq!(byte_column(Some("ab"), 3), 3);
    assert_eq!(byte_column(Some("ab"), 6), 6);
    assert_eq!(byte_column(None, 7), 7);
    assert_eq!(byte_column(Some("abc"), 0), 0);
}

#[test]
fn summary_messages_are_found() {
    assert!(is_summary_message("aborting due to 2 previous errors"));
    assert!(is_summary_message("aborting due to previous error"));
    assert!(is_summary_message("1 warning emitted"));
    assert!(is_summary_message("12 warnings emitted"));
    assert!(is_summary_message("could not compile `proj` (bin \"proj\") due to 1 previous error"));
    assert!(!is_summary_message("unused variable: `x`"));
    assert!(!is_summary_message("3 items found"));
    assert!(!is_summary_message(""));
}

#[test]
fn strip_ansi_removes_only_the_sequences() {
    assert_eq!(strip_ansi("plain"), "plain");
    assert_eq!(strip_ansi("\u{1b}[1;31merror\u{1b}[0m: x"), "error: x");
    assert_eq!(strip_ansi("a\u{1b}[Kb"), "ab");
    assert_eq!(strip_ansi("\u{e9}\u{1b}[0m\u{e9}"), "\u{e9}\u{e9}");
    // A cut sequence at the end of the line does not panic.
    assert_eq!(strip_ansi("x\u{1b}"), "x");
    assert_eq!(strip_ansi("x\u{1b}[31"), "x");
}

#[test]
fn go_frames_are_read() {
    assert_eq!(parse_go_frame("\t/a/b.go:12 +0x1d"), Some(("/a/b.go", 12)));
    assert_eq!(parse_go_frame("/a/b.go:12"), Some(("/a/b.go", 12)));
    assert_eq!(parse_go_frame("C:\\a\\b.go:7 +0x2"), Some(("C:\\a\\b.go", 7)));
    assert_eq!(parse_go_frame("no frame"), None);
    assert_eq!(parse_go_frame("/a/b.go:x"), None);
    assert!(is_go_std_frame("/usr/local/go/src/runtime/panic.go"));
    assert!(is_go_std_frame("/usr/local/go/src/testing/testing.go"));
    assert!(is_go_std_frame("C:\\Go\\src\\testing\\testing.go"));
    assert!(!is_go_std_frame("/home/me/proj/main.go"));
    assert_eq!(go_test_func("example.com/calc.TestDiv.func1(0xc0)"), Some("TestDiv"));
    assert_eq!(go_test_func("example.com/calc.Div(...)"), None);
    assert_eq!(go_test_func("testing.tRunner(0x1, 0x2)"), None);
    assert_eq!(go_test_func("main.BenchmarkX(0x1)"), Some("BenchmarkX"));
}

// ------------------------------------------------------------------ cargo test text

/// Real `cargo test` output (the form since Rust 1.73): two failed tests.
const CT_NEW: &str = "   Compiling proj v0.1.0 (/w/proj)\n    Finished `test` profile [unoptimized + debuginfo] target(s) in 0.31s\n     Running unittests src/lib.rs (target/debug/deps/proj-0a1b2c3d4e5f6a7b)\n\nrunning 3 tests\ntest tab::tests::adds ... ok\ntest tab::tests::boom ... FAILED\ntest tab::tests::fails ... FAILED\n\nfailures:\n\n---- tab::tests::boom stdout ----\n\nthread 'tab::tests::boom' panicked at src/tab.rs:20:5:\nexplicit panic\nnote: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n\n---- tab::tests::fails stdout ----\n\nthread 'tab::tests::fails' panicked at src/tab.rs:14:9:\nassertion `left == right` failed\n  left: 3\n right: 4\n\n\nfailures:\n    tab::tests::boom\n    tab::tests::fails\n\ntest result: FAILED. 1 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n\nerror: test failed, to rerun pass `-p proj --lib`\n";

/// The form before Rust 1.73: the message is in quotes and the location follows it.
const CT_OLD: &str = "running 2 tests\ntest tests::fails ... FAILED\ntest tests::ok ... ok\n\nfailures:\n\n---- tests::fails stdout ----\nthread 'tests::fails' panicked at 'assertion failed: `(left == right)`\n  left: `3`,\n right: `4`', src/lib.rs:14:9\nnote: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n\n\nfailures:\n    tests::fails\n\ntest result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";

/// Plain rustc output: an error with a label, a warning with a note, the closing lines.
const RUSTC_TEXT: &str = "error[E0308]: mismatched types\n --> src/main.rs:2:18\n  |\n2 |     let x: u32 = \"hello\";\n  |            ---   ^^^^^^^ expected `u32`, found `&str`\n  |            |\n  |            expected due to this\n\nwarning: unused variable: `y`\n --> src/main.rs:3:9\n  |\n3 |     let y = 5;\n  |         ^ help: if this is intentional, prefix it with an underscore: `_y`\n  |\n  = note: `#[warn(unused_variables)]` on by default\n\nerror: aborting due to 1 previous error; 1 warning emitted\n\nFor more information about this error, try `rustc --explain E0308`.\n";

const CLIPPY_TEXT: &str = "warning: unneeded `return` statement\n --> src/lib.rs:3:5\n  |\n3 |     return 1;\n  |     ^^^^^^^^ help: remove `return`: `1`\n  |\n  = help: for further information visit https://rust-lang.github.io/rust-clippy/master/index.html#needless_return\n  = note: `#[warn(clippy::needless_return)]` on by default\n\nwarning: `proj` (lib) generated 1 warning\n";

#[test]
fn cargo_test_panics_become_diagnostics_with_the_test_name() {
    let ev = run_text(Format::CargoTestText, CT_NEW);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 2);
    assert_eq!((ds[0].severity, ds[0].source), (Severity::Error, "test"));
    assert_eq!(ds[0].code, "tab::tests::boom");
    assert_eq!((ds[0].file.as_str(), ds[0].line, ds[0].column), ("src/tab.rs", 20, 5));
    assert_eq!(ds[0].message, "explicit panic");
    assert_eq!(ds[1].code, "tab::tests::fails");
    assert_eq!((ds[1].file.as_str(), ds[1].line, ds[1].column), ("src/tab.rs", 14, 9));
    assert_eq!(ds[1].message, "assertion `left == right` failed\n  left: 3\n right: 4");
    assert_eq!(ds[1].rendered, "thread 'tab::tests::fails' panicked at src/tab.rs:14:9:\nassertion `left == right` failed\n  left: 3\n right: 4");
    assert_eq!(done(&ev), (2, 0));
}

#[test]
fn cargo_test_every_line_is_text_and_the_blocks_stay_text() {
    let ev = run_text(Format::CargoTestText, CT_NEW);
    let t = texts(&ev);
    assert_eq!(t.len(), CT_NEW.split('\n').count());
    assert!(t.contains(&"test tab::tests::fails ... FAILED"));
    assert!(t.contains(&"failures:"));
    assert!(t.contains(&"    tab::tests::boom"));
    assert!(t.contains(&"test result: FAILED. 1 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s"));
    assert!(t.contains(&"error: test failed, to rerun pass `-p proj --lib`"));
}

#[test]
fn cargo_test_the_old_panic_form_with_a_message_over_three_lines() {
    let ev = run_text(Format::CargoTestText, CT_OLD);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    assert_eq!(ds[0].code, "tests::fails");
    assert_eq!((ds[0].file.as_str(), ds[0].line, ds[0].column), ("src/lib.rs", 14, 9));
    assert_eq!(ds[0].message, "assertion failed: `(left == right)`\n  left: `3`,\n right: `4`");
    assert_eq!(done(&ev), (1, 0));
}

#[test]
fn cargo_test_the_old_panic_form_on_one_line() {
    let ev = run_text(Format::CargoTestText, "thread 'main' panicked at 'explicit panic', src/main.rs:2:5\nnote: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n");
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    // The main thread is no test name.
    assert_eq!((ds[0].code.as_str(), ds[0].file.as_str(), ds[0].line, ds[0].column), ("", "src/main.rs", 2, 5));
    assert_eq!(ds[0].message, "explicit panic");
}

#[test]
fn cargo_test_a_message_with_quotes_and_commas_in_the_old_form() {
    let ev = run_text(Format::CargoTestText, "thread 'x' panicked at 'called `Result::unwrap()` on an `Err` value: \"a', b\"', src/m.rs:7:3\n");
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    assert_eq!(ds[0].message, "called `Result::unwrap()` on an `Err` value: \"a', b\"");
    assert_eq!((ds[0].file.as_str(), ds[0].line, ds[0].column), ("src/m.rs", 7, 3));
}

#[test]
fn cargo_test_a_thread_id_after_the_name_is_skipped() {
    let ev = run_text(Format::CargoTestText, "thread 'main' (4242) panicked at src/main.rs:2:5:\nexplicit panic\nnote: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n");
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    assert_eq!((ds[0].file.as_str(), ds[0].line, ds[0].column, ds[0].message.as_str()), ("src/main.rs", 2, 5, "explicit panic"));
}

#[test]
fn cargo_test_a_panic_with_nocapture_follows_the_test_line() {
    let text = "running 1 test\ntest a::b ... thread 'a::b' panicked at src/lib.rs:5:9:\nboom\nnote: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\nFAILED\n\nfailures:\n    a::b\n";
    let ev = run_text(Format::CargoTestText, text);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    assert_eq!((ds[0].code.as_str(), ds[0].file.as_str(), ds[0].line, ds[0].column, ds[0].message.as_str()), ("a::b", "src/lib.rs", 5, 9, "boom"));
}

#[test]
fn cargo_test_other_threads_name_the_code() {
    let ev = run_text(Format::CargoTestText, "thread 'worker-1' panicked at x.rs:1:1:\nmsg\n\nthread '<unnamed>' panicked at y.rs:2:2:\nmsg2\n");
    let ds = diags(&ev);
    assert_eq!(ds.iter().map(|d| d.code.as_str()).collect::<Vec<_>>(), vec!["worker-1", ""]);
}

#[test]
fn cargo_test_a_panic_at_the_end_of_the_text_is_given_at_the_finish() {
    let mut p = LineParser::new(Format::CargoTestText);
    assert!(diags(&p.push_line("thread 'x' panicked at a.rs:1:1:", true)).is_empty());
    assert!(diags(&p.push_line("msg", true)).is_empty());
    let ev = p.finish(Some(101));
    assert_eq!(diags(&ev).len(), 1);
    assert_eq!(done(&ev), (1, 0));
}

#[test]
fn cargo_test_an_old_panic_that_never_closes_is_dropped_and_the_next_one_is_read() {
    let mut lines: Vec<String> = vec!["thread 'x' panicked at 'abc".to_owned()];
    for i in 0..300 {
        lines.push(format!("more {}", i));
    }
    lines.push("thread 'y' panicked at b.rs:1:2:".to_owned());
    lines.push("second".to_owned());
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let ev = run(Format::CargoTestText, &refs);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    assert_eq!((ds[0].code.as_str(), ds[0].message.as_str()), ("y", "second"));
}

#[test]
fn cargo_test_plain_rustc_errors_and_warnings_are_diagnostics() {
    let ev = run_text(Format::CargoTestText, RUSTC_TEXT);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 2);
    assert_eq!((ds[0].severity, ds[0].source, ds[0].code.as_str()), (Severity::Error, "rustc", "E0308"));
    assert_eq!(ds[0].message, "mismatched types");
    assert_eq!((ds[0].file.as_str(), ds[0].line, ds[0].column, ds[0].end_line, ds[0].end_column), ("src/main.rs", 2, 18, 2, 25));
    assert!(ds[0].rendered.starts_with("error[E0308]: mismatched types\n --> src/main.rs:2:18"));
    assert!(ds[0].rendered.ends_with("expected due to this"));
    // The code of a lint comes from its note.
    assert_eq!((ds[1].severity, ds[1].code.as_str(), ds[1].message.as_str()), (Severity::Warning, "unused_variables", "unused variable: `y`"));
    assert_eq!((ds[1].line, ds[1].column, ds[1].end_column), (3, 9, 10));
    // The closing lines are text only.
    assert_eq!(done(&ev), (1, 1));
    assert!(texts(&ev).contains(&"error: aborting due to 1 previous error; 1 warning emitted"));
}

#[test]
fn cargo_test_plain_rustc_columns_are_bytes() {
    let underline = format!("  | {}^^^ expected `u32`, found `&str`", " ".repeat(30));
    let text = format!("error[E0308]: mismatched types\n --> src/a.rs:1:31\n  |\n1 |     let s = \"\u{e9}\"; let t: u32 = \"x\";\n{}\n", underline);
    let ev = run_text(Format::CargoTestText, &text);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    assert_eq!((ds[0].line, ds[0].column, ds[0].end_line, ds[0].end_column), (1, 32, 1, 35));
}

#[test]
fn cargo_test_plain_clippy_lints_have_the_source_clippy() {
    let ev = run_text(Format::CargoTestText, CLIPPY_TEXT);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    assert_eq!((ds[0].source, ds[0].code.as_str(), ds[0].severity), ("clippy", "clippy::needless_return", Severity::Warning));
    assert_eq!((ds[0].file.as_str(), ds[0].line, ds[0].column, ds[0].end_column), ("src/lib.rs", 3, 5, 13));
    assert!(ds[0].rendered.contains("= help: for further information visit"));
    assert_eq!(done(&ev), (0, 1));
}

#[test]
fn cargo_test_a_header_without_a_location_is_a_diagnostic_without_one() {
    let ev = run_text(Format::CargoTestText, "warning: unused manifest key: package.foo\n\n   Compiling x v0.1.0\n");
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    assert_eq!((ds[0].file.as_str(), ds[0].line, ds[0].column), ("", 0, 0));
    assert_eq!(ds[0].message, "unused manifest key: package.foo");
}

#[test]
fn cargo_test_notes_and_helps_at_the_left_edge_are_part_of_the_diagnostic() {
    let text = "error: x\n --> a.rs:1:1\n  |\n1 | x\n  | ^\n\nnote: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\nerror: y\n --> a.rs:2:2\nnote: the lint level is defined here\n --> a.rs:1:9\n";
    let ev = run_text(Format::CargoTestText, text);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 2);
    assert_eq!((ds[1].message.as_str(), ds[1].line, ds[1].column), ("y", 2, 2));
    assert!(ds[1].rendered.contains("the lint level is defined here"));
    assert!(ds[1].rendered.contains("--> a.rs:1:9"));
}

#[test]
fn cargo_test_ansi_colour_codes_are_removed() {
    let ev = run_text(Format::CargoTestText, "\u{1b}[1m\u{1b}[31merror[E0425]\u{1b}[0m: cannot find value `x`\n \u{1b}[34m-->\u{1b}[0m src/a.rs:3:5\n");
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    assert_eq!((ds[0].code.as_str(), ds[0].file.as_str(), ds[0].line, ds[0].column), ("E0425", "src/a.rs", 3, 5));
}

#[test]
fn cargo_test_a_run_without_findings_has_no_diagnostics() {
    let text = "running 2 tests\ntest a ... ok\ntest b ... ignored, slow\n\ntest result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.00s\n";
    let ev = run_text(Format::CargoTestText, text);
    assert!(diags(&ev).is_empty());
    assert_eq!(done(&ev), (0, 0));
}

#[test]
fn cargo_json_stderr_panics_become_test_diagnostics_too() {
    let mut p = LineParser::new(Format::CargoJson);
    let mut all = Vec::new();
    all.extend(p.push_line(E0308, false));
    all.extend(p.push_line("thread 'main' panicked at src/main.rs:3:5:", true));
    all.extend(p.push_line("explicit panic", true));
    all.extend(p.push_line("note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace", true));
    all.extend(p.finish(Some(101)));
    let ds = diags(&all);
    assert_eq!(ds.len(), 2);
    assert_eq!(ds[0].source, "rustc");
    assert_eq!((ds[1].source, ds[1].code.as_str(), ds[1].file.as_str(), ds[1].line, ds[1].column), ("test", "", "src/main.rs", 3, 5));
    assert_eq!(ds[1].message, "explicit panic");
    assert!(texts(&all).contains(&"explicit panic"));
    assert_eq!(done(&all), (2, 0));
}

#[test]
fn cargo_json_test_run_gives_the_test_name_from_the_stdout_section() {
    let ev = run(
        Format::CargoJson,
        &[
            UNUSED,
            "running 1 test",
            "test a::b ... FAILED",
            "",
            "---- a::b stdout ----",
            "thread 'a::b' panicked at src/lib.rs:9:5:",
            "boom",
            "",
            "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s",
        ],
    );
    let ds = diags(&ev);
    assert_eq!(ds.len(), 2);
    assert_eq!((ds[0].source, ds[0].severity), ("rustc", Severity::Warning));
    assert_eq!((ds[1].code.as_str(), ds[1].file.as_str(), ds[1].line, ds[1].message.as_str()), ("a::b", "src/lib.rs", 9, "boom"));
}

#[test]
fn cargo_json_plain_rustc_text_is_not_read_as_diagnostics() {
    // Only the panic check applies to the text lines of a JSON run.
    let ev = run_text(Format::CargoJson, "error[E0308]: mismatched types\n --> src/main.rs:2:18\n");
    assert!(diags(&ev).is_empty());
    assert_eq!(texts(&ev).len(), 3);
}

#[test]
fn cargo_test_a_flood_of_panics_is_capped_and_counted() {
    let mut p = LineParser::new(Format::CargoTestText);
    let mut diag_events = 0;
    for _ in 0..10_000 {
        for line in ["thread 'a' panicked at x.rs:1:1:", "boom", ""] {
            for e in p.push_line(line, false) {
                if matches!(e, Event::Diagnostic(_)) {
                    diag_events += 1;
                }
            }
        }
    }
    assert_eq!(diag_events, MAX_DIAGNOSTICS);
    assert_eq!(done(&p.finish(None)), (10_000, 0));
}

#[test]
fn cargo_test_a_flood_of_rustc_errors_is_capped_and_counted() {
    let mut p = LineParser::new(Format::CargoTestText);
    for _ in 0..6000 {
        for line in ["error[E0425]: cannot find value `x` in this scope", " --> src/a.rs:1:1", ""] {
            p.push_line(line, true);
        }
    }
    assert_eq!(done(&p.finish(None)), (6000, 0));
}

#[test]
fn cargo_test_a_huge_message_is_capped() {
    let huge = "m".repeat(2 * 1024 * 1024);
    let mut p = LineParser::new(Format::CargoTestText);
    p.push_line("thread 'x' panicked at a.rs:1:1:", false);
    for e in p.push_line(&huge, false) {
        if let Event::Text(t) = e {
            assert!(t.chars().count() <= MAX_TEXT_CHARS + 1);
        }
    }
    let ev = p.finish(None);
    let ds = diags(&ev);
    assert_eq!(ds.len(), 1);
    assert!(ds[0].message.len() <= 64 * 1024);
}

#[test]
fn cargo_test_every_prefix_never_panics() {
    for sample in [CT_NEW, CT_OLD, RUSTC_TEXT, CLIPPY_TEXT] {
        for end in 0..=sample.len() {
            if let Some(prefix) = sample.get(..end) {
                let ev = run_text(Format::CargoTestText, prefix);
                assert!(matches!(ev.last(), Some(Event::Done { .. })));
            }
        }
    }
}

#[test]
fn cargo_test_garbage_never_panics() {
    let mut rng = Rng(0x1234_5678_9abc_def1);
    for f in [Format::CargoTestText, Format::CargoJson] {
        let mut p = LineParser::new(f);
        for _ in 0..400 {
            let len = (rng.next() % 120) as usize;
            let bytes: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
            let line = String::from_utf8_lossy(&bytes);
            let _ = p.push_line(&line, rng.next() & 1 == 0);
        }
        assert!(matches!(p.finish(Some(1)).last(), Some(Event::Done { .. })));
    }
}

#[test]
fn cargo_test_lines_made_of_the_right_pieces_never_panic() {
    let pieces = [
        "thread '", "' panicked at ", "src/lib.rs:1:2:", "src/lib.rs:1:2", "', ", "'", "(12)", " (", ")", "---- ", " stdout ----", "failures:",
        "test ", " ... ", "FAILED", "error[E0308]: ", "error: ", "warning: ", "note: ", "help: ", " --> ", "  |", "|", "^^^", "12 |", "= note: `#[warn(", "clippy::x", ")]`",
        "\u{1b}[", "\u{e9}", "\t", "    ", ":", "9999999999999",
    ];
    let mut rng = Rng(99);
    for f in [Format::CargoTestText, Format::CargoJson] {
        let mut p = LineParser::new(f);
        for _ in 0..1500 {
            let n = (rng.next() % 9) as usize;
            let line: String = (0..n).map(|_| pieces[(rng.next() % pieces.len() as u64) as usize]).collect();
            let _ = p.push_line(&line, rng.next() & 1 == 0);
        }
        assert!(matches!(p.finish(None).last(), Some(Event::Done { .. })));
    }
}

#[test]
fn the_new_format_works_for_an_empty_run_and_a_second_finish() {
    let mut p = LineParser::new(Format::CargoTestText);
    assert_eq!(p.finish(None), vec![Event::Done { errors: 0, warnings: 0 }]);
    assert_eq!(p.finish(None), vec![Event::Done { errors: 0, warnings: 0 }]);
}

#[test]
fn panic_headers_and_locations_are_read() {
    assert_eq!(parse_panic_header("thread 'a::b' panicked at x.rs:1:2:"), Some(("a::b", "x.rs:1:2:")));
    assert_eq!(parse_panic_header("thread 'main' (77) panicked at 'm', x.rs:1:2"), Some(("main", "'m', x.rs:1:2")));
    assert_eq!(parse_panic_header("thread 'it's' panicked at x.rs:1:2:"), Some(("it's", "x.rs:1:2:")));
    assert_eq!(parse_panic_header("thread 'a' died"), None);
    assert_eq!(parse_panic_header("not a thread line"), None);
    assert_eq!(parse_loc("src/a.rs:12:3"), Some(("src/a.rs", 12, 3)));
    assert_eq!(parse_loc("C:\\a\\b.rs:12:3"), Some(("C:\\a\\b.rs", 12, 3)));
    assert_eq!(parse_loc("a.rs:12"), None);
    assert_eq!(parse_loc("a.rs:x:3"), None);
    assert_eq!(parse_loc(":1:2"), None);
    assert_eq!(split_old_panic("msg', a.rs:1:2"), Some(("msg", "a.rs", 1, 2)));
    assert_eq!(split_old_panic("no location"), None);
    assert_eq!(parse_rustc_header("error[E0308]: mismatched types"), Some((Severity::Error, "E0308", "mismatched types")));
    assert_eq!(parse_rustc_header("warning: unused"), Some((Severity::Warning, "", "unused")));
    assert_eq!(parse_rustc_header("error[bad code!]: x"), None);
    assert_eq!(parse_rustc_header("errors: x"), None);
    assert_eq!(parse_rustc_header("  error: x"), None);
    assert_eq!(split_gutter("12 |     let x;"), Some((Some(12), "    let x;")));
    assert_eq!(split_gutter("   |   ^^^ label"), Some((None, "  ^^^ label")));
    assert_eq!(split_gutter(" --> a.rs:1:1"), None);
    assert!(is_closing_text("test failed, to rerun pass `--lib`"));
    assert!(is_closing_text("`proj` (lib) generated 2 warnings"));
    assert!(!is_closing_text("unused variable"));
}
