use super::*;
use std::path::PathBuf;
use std::process::Command;

/// A folder of its own below the system folder for temporary files.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("storage-sdk-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_files_of_the_repository_print_every_example() {
    let s = embedded().unwrap();
    assert!(s.cases.len() >= 6, "the page shows about six to eight use cases");
    assert_eq!(s.rows.len(), lang::LANGS.len());
    for (lang, _ext, programs) in &s.rows {
        assert_eq!(programs.len(), s.cases.len(), "{lang}");
        for (case, program) in s.cases.iter().zip(programs) {
            assert!(program.ends_with('\n'), "{lang}/{}: no final line break", case.id);
            assert!(program.lines().count() >= 4, "{lang}/{}: too short", case.id);
            assert!(!program.contains("##"), "{lang}/{}: an unfilled placeholder", case.id);
        }
    }
}

#[test]
fn every_use_case_has_a_title_and_one_short_sentence() {
    for case in embedded().unwrap().cases {
        assert!(!case.title.trim().is_empty(), "{}", case.id);
        let words = case.title.split_whitespace().count();
        assert!(words <= 7, "{}: the title has {words} words", case.id);
        assert!(!case.text.contains(". "), "{}: more than one sentence", case.id);
        let n = case.text.split_whitespace().count();
        assert!(n <= 20, "{}: a sentence of {n} words", case.id);
        assert!(case.text.is_ascii(), "{}: not ASCII", case.id);
        assert!(case.title.is_ascii(), "{}: not ASCII", case.id);
    }
}

#[test]
fn every_language_of_the_shipped_tier_has_a_printer() {
    // The language bar shows the shipped languages, and C++ as a dropdown of its standards.
    let mut want: Vec<&str> = vec!["cpp03", "cpp11", "cpp14", "cpp17", "cpp20", "cpp23"];
    for l in [
        "c", "rust", "csharp", "java", "kotlin", "lua", "ruby", "node", "ocaml", "zig", "go",
        "pascal", "scala", "fortran", "haskell", "python", "d", "crystal", "swift",
    ] {
        want.push(l);
    }
    for id in want {
        assert!(lang::by_id(id).is_some(), "no printer for {id}");
    }
}

#[test]
fn a_call_that_the_api_does_not_list_is_refused() {
    let api = parse::parse_api(API_TEXT).unwrap();
    let bad = "usecase x\ntitle T\ntext S\nlet client = StorageClient.connect_somewhere(\"a\")\nend\n";
    let err = parse::parse_cases(bad, &api).unwrap_err();
    assert!(err.contains("has no `connect_somewhere`"), "{err}");
}

#[test]
fn a_wrong_argument_is_refused() {
    let api = parse::parse_api(API_TEXT).unwrap();
    let too_many = "usecase x\ntitle T\ntext S\nlet client = StorageClient.connect(\"a\", \"b\")\nend\n";
    assert!(parse::parse_cases(too_many, &api).unwrap_err().contains("takes 1 arguments"));
    let wrong_type = "usecase x\ntitle T\ntext S\nlet client = StorageClient.connect(5)\nend\n";
    assert!(parse::parse_cases(wrong_type, &api).unwrap_err().contains("wrong type"));
    let wrong_enum = "usecase x\ntitle T\ntext S\nlet client = StorageClient.connect(\"a\")\n\
                      let space = client.open_space(\"b\")\n\
                      let link = space.create_link(\"f\", LinkAccess.Nobody)\nend\n";
    assert!(parse::parse_cases(wrong_enum, &api).unwrap_err().contains("not a variant"));
}

#[test]
fn a_use_case_that_is_not_closed_is_refused() {
    let api = parse::parse_api(API_TEXT).unwrap();
    let open = "usecase x\ntitle T\ntext S\nlet client = StorageClient.connect(\"a\")\n";
    assert!(parse::parse_cases(open, &api).is_err());
}

#[test]
fn a_changed_api_changes_every_language() {
    // The point of the definition: one edit in api.txt reaches all the printers.
    let renamed = API_TEXT.replace("open_space", "open_store");
    let cases = USE_CASES_TEXT.replace("open_space", "open_store");
    let before = embedded().unwrap();
    let after = build(&renamed, &cases).unwrap();
    for (b, a) in before.rows.iter().zip(&after.rows) {
        assert_ne!(b.2, a.2, "{} did not follow the rename", b.0);
    }
}

/// The parse-only commands: a program that fails here is not valid in its language. The file
/// name is the last argument. A tool that is not installed is skipped and named.
fn parse_commands() -> Vec<(&'static str, &'static [&'static str], &'static str)> {
    // The last column is a tiny valid program. A tool that cannot parse it is broken and skipped.
    vec![
        ("python", &["python3", "-m", "py_compile"], "x = 1\n"),
        ("node", &["node", "--check"], "const x = 1;\n"),
        ("ruby", &["ruby", "-c"], "x = 1\n"),
        ("lua", &["luac", "-p"], "local x = 1\n"),
        ("rust", &["rustfmt", "--edition", "2021", "--emit", "stdout"], "fn main() {}\n"),
        ("go", &["gofmt", "-e"], "package main\n"),
        ("zig", &["zig", "ast-check"], "const x = 1;\n"),
        ("swift", &["swiftc", "-parse"], "let x = 1\n"),
        (
            "ocaml",
            &["ocamlfind", "ocamlc", "-stop-after", "parsing", "-c"],
            "let x = 1\n",
        ),
    ]
}

/// Runs `cmd` on a file. `None` when the tool cannot be started.
fn run_tool(cmd: &[&str], file: &std::path::Path) -> Option<(bool, String)> {
    let out = Command::new(cmd[0]).args(&cmd[1..]).arg(file).output().ok()?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    Some((out.status.success(), text))
}

#[test]
fn the_examples_parse_where_a_parser_is_installed() {
    let snippets = embedded().unwrap();
    let dir = scratch("parse");
    let mut checked = Vec::new();
    let mut skipped = Vec::new();
    let mut failed = Vec::new();
    for (id, cmd, probe) in parse_commands() {
        let (_, ext, programs) = snippets.rows.iter().find(|r| r.0 == id).unwrap();
        let probe_file = dir.join(format!("probe-{id}.{ext}"));
        std::fs::write(&probe_file, probe).unwrap();
        if !matches!(run_tool(cmd, &probe_file), Some((true, _))) {
            skipped.push(id);
            continue;
        }
        for (case, text) in snippets.cases.iter().zip(programs) {
            let file = dir.join(format!("{id}-{}.{ext}", case.id));
            std::fs::write(&file, text).unwrap();
            if let Some((false, output)) = run_tool(cmd, &file) {
                failed.push(format!("{id}/{}: {output}", case.id));
            }
        }
        checked.push(id);
    }
    let _ = std::fs::remove_dir_all(&dir);
    eprintln!("parsed with a real parser: {checked:?}; no parser installed for: {skipped:?}");
    assert!(failed.is_empty(), "examples that do not parse:\n{}", failed.join("\n"));
}

/// With `STORAGE_SDK_DUMP=<folder>` the test writes every example to `<folder>/<language>/`, so
/// that a script can compile them against stubs of the SDK.
#[test]
fn the_examples_can_be_written_to_a_folder() {
    let Ok(target) = std::env::var("STORAGE_SDK_DUMP") else {
        return;
    };
    let snippets = embedded().unwrap();
    for (id, ext, programs) in &snippets.rows {
        let dir = PathBuf::from(&target).join(id);
        std::fs::create_dir_all(&dir).unwrap();
        for (case, text) in snippets.cases.iter().zip(programs) {
            std::fs::write(dir.join(format!("{}.{ext}", case.id.replace('-', "_"))), text).unwrap();
        }
    }
}
