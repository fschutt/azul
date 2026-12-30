use super::*;
use std::path::PathBuf;
use std::process::Command;

#[path = "../../../../scripts/ci/leave_out.rs"]
mod leave_out;
use leave_out::{leave_out, Needs};

/// A folder of its own below the system folder for temporary files.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sync-sdk-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_files_of_the_repository_print_every_example() {
    let s = embedded().unwrap();
    assert!(s.cases.len() >= 8, "the page shows at least the first eight use cases");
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
fn every_use_case_has_a_title_and_a_short_sentence_only_where_the_title_is_not_enough() {
    let cases = embedded().unwrap().cases;
    for case in &cases {
        assert!(!case.title.trim().is_empty(), "{}", case.id);
        let words = case.title.split_whitespace().count();
        assert!(words <= 7, "{}: the title has {words} words", case.id);
        assert!(!case.text.contains(". "), "{}: more than one sentence", case.id);
        let n = case.text.split_whitespace().count();
        assert!(n <= 20, "{}: a sentence of {n} words", case.id);
        assert!(case.text.is_ascii(), "{}: not ASCII", case.id);
        assert!(case.title.is_ascii(), "{}: not ASCII", case.id);
        // the sentence never says the title again
        let plain = |s: &str| -> String { s.chars().filter(|c| c.is_alphanumeric() || c.is_whitespace()).collect::<String>().to_lowercase() };
        assert_ne!(plain(&case.text), plain(&case.title), "{}: the sentence is the title", case.id);
    }
    // most titles say it all: a sentence is the exception, one use case in four at most
    let with_text = cases.iter().filter(|c| !c.text.is_empty()).count();
    assert!(with_text * 4 <= cases.len(), "{with_text} of {} use cases have a sentence under the title", cases.len());
    // the one that needs it: the title names the goal, the sentence the way (a space of its own for each customer)
    let customer = cases.iter().find(|c| c.id == "customer-space").unwrap();
    assert_eq!(customer.title, "Isolate customer storage");
    assert!(customer.text.contains("one space for each customer"), "{}", customer.text);
}

#[test]
fn a_use_case_may_have_no_text_and_still_needs_a_title() {
    let api = parse::parse_api(API_TEXT).unwrap();
    let steps = "let client = SyncClient.connect(\"a\", \"b\")\nend\n";
    let bare = parse::parse_cases(&format!("usecase x\ntitle T\n{steps}"), &api).unwrap();
    assert_eq!((bare[0].title.as_str(), bare[0].text.as_str()), ("T", ""));
    let said = parse::parse_cases(&format!("usecase x\ntitle T\ntext S\n{steps}"), &api).unwrap();
    assert_eq!((said[0].title.as_str(), said[0].text.as_str()), ("T", "S"));
    let err = parse::parse_cases(&format!("usecase x\ntext S\n{steps}"), &api).unwrap_err();
    assert!(err.contains("has no title"), "{err}");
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
    let bad = "usecase x\ntitle T\ntext S\nlet client = SyncClient.connect_somewhere(\"a\", \"b\")\nend\n";
    let err = parse::parse_cases(bad, &api).unwrap_err();
    assert!(err.contains("has no `connect_somewhere`"), "{err}");
}

#[test]
fn a_wrong_argument_is_refused() {
    let api = parse::parse_api(API_TEXT).unwrap();
    let too_few = "usecase x\ntitle T\ntext S\nlet client = SyncClient.connect(\"a\")\nend\n";
    assert!(parse::parse_cases(too_few, &api).unwrap_err().contains("takes 2 arguments, not 1"));
    let too_many = "usecase x\ntitle T\ntext S\nlet client = SyncClient.connect(\"a\", \"b\", \"c\")\nend\n";
    assert!(parse::parse_cases(too_many, &api).unwrap_err().contains("takes 2 arguments, not 3"));
    let wrong_type = "usecase x\ntitle T\ntext S\nlet client = SyncClient.connect(5, \"b\")\nend\n";
    assert!(parse::parse_cases(wrong_type, &api).unwrap_err().contains("wrong type"));
    let wrong_enum = "usecase x\ntitle T\ntext S\nlet client = SyncClient.connect(\"a\", \"b\")\n\
                      let space = client.open_space(\"b\")\n\
                      let link = space.create_link(\"f\", StorageLinkAccess.Nobody)\nend\n";
    assert!(parse::parse_cases(wrong_enum, &api).unwrap_err().contains("not a variant"));
}

#[test]
fn a_use_case_that_is_not_closed_is_refused() {
    let api = parse::parse_api(API_TEXT).unwrap();
    let open = "usecase x\ntitle T\ntext S\nlet client = SyncClient.connect(\"a\", \"b\")\n";
    assert!(parse::parse_cases(open, &api).is_err());
}

#[test]
fn a_constant_stands_for_its_string() {
    let api = parse::parse_api(API_TEXT).unwrap();
    let text = "const host = \"h.example\"\nconst who = \"w-1\"\n\
                usecase x\ntitle T\ntext S\nlet client = SyncClient.connect(host, who)\nend\n";
    let cases = parse::parse_cases(text, &api).unwrap();
    let model::Stmt::Let { call, .. } = &cases[0].steps[0] else { panic!("not a let") };
    assert_eq!(
        call.args,
        [model::Arg::Str("h.example".into()), model::Arg::Str("w-1".into())]
    );
}

#[test]
fn a_mistake_with_a_constant_is_refused() {
    let api = parse::parse_api(API_TEXT).unwrap();
    let case = "usecase x\ntitle T\ntext S\nlet client = SyncClient.connect(host, \"b\")\nend\n";
    // a name that was never set
    assert!(parse::parse_cases(case, &api).unwrap_err().contains("wrong type"));
    // set twice
    let twice = format!("const host = \"a\"\nconst host = \"b\"\n{case}");
    assert!(parse::parse_cases(&twice, &api).unwrap_err().contains("set twice"));
    // not a string
    let number = format!("const host = 5\n{case}");
    assert!(parse::parse_cases(&number, &api).unwrap_err().contains("quoted string"));
    // after a use case
    let late = format!("{case}const host = \"a\"\n");
    assert!(parse::parse_cases(&late, &api).unwrap_err().contains("before the first use case"));
}

#[test]
fn every_example_connects_with_the_same_service_and_login() {
    // The owner's decision: every example is pre-configured for the storage service and a fake
    // demo login. Both are set once in use_cases.txt, so every language must show them alike.
    let snippets = embedded().unwrap();
    // A language may quote a string with ' or ", so the test looks for the text itself.
    let service = "storage.azlin.io";
    let login = "demo-0000-0000";
    assert_eq!(USE_CASES_TEXT.matches("storage.azlin.io").count(), 1, "the service is set once");
    assert_eq!(USE_CASES_TEXT.matches("demo-0000-0000").count(), 1, "the login is set once");
    for (lang, _ext, programs) in &snippets.rows {
        for (case, program) in snippets.cases.iter().zip(programs) {
            assert_eq!(program.matches(service).count(), 1, "{lang}/{}: the service", case.id);
            assert_eq!(program.matches(login).count(), 1, "{lang}/{}: the login", case.id);
        }
    }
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
/// name is the last argument. The third column is a tiny valid program: a tool that cannot parse
/// it is broken and counts as missing. The fourth is what the test asks for then: without
/// `luac5.4` it ends red and says `lua`. The three languages with `None` have no tool in the list
/// of the tests yet, so they are checked where the tool is and only named where it is missing.
fn parse_commands() -> Vec<(&'static str, &'static [&'static str], &'static str, Option<Needs>)> {
    vec![
        ("python", &["python3", "-m", "py_compile"], "x = 1\n", Some(Needs::Python)),
        ("node", &["node", "--check"], "const x = 1;\n", Some(Needs::Node)),
        ("ruby", &["ruby", "-c"], "x = 1\n", Some(Needs::Ruby)),
        ("lua", &["luac5.4", "-p"], "local x = 1\n", Some(Needs::Lua)),
        ("rust", &["rustfmt", "--edition", "2021", "--emit", "stdout"], "fn main() {}\n", Some(Needs::Rustfmt)),
        ("go", &["gofmt", "-e"], "package main\n", Some(Needs::Go)),
        ("zig", &["zig", "ast-check"], "const x = 1;\n", None),
        ("swift", &["swiftc", "-parse"], "let x = 1\n", None),
        (
            "ocaml",
            &["ocamlfind", "ocamlc", "-stop-after", "parsing", "-c"],
            "let x = 1\n",
            None,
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
fn the_examples_parse_with_the_tool_of_their_language() {
    let snippets = embedded().unwrap();
    let dir = scratch("parse");
    let mut checked = Vec::new();
    let mut skipped = Vec::new();
    let mut missing: Vec<(Needs, String)> = Vec::new();
    let mut failed = Vec::new();
    for (id, cmd, probe, need) in parse_commands() {
        let (_, ext, programs) = snippets.rows.iter().find(|r| r.0 == id).unwrap();
        let probe_file = dir.join(format!("probe-{id}.{ext}"));
        std::fs::write(&probe_file, probe).unwrap();
        if !matches!(run_tool(cmd, &probe_file), Some((true, _))) {
            match need {
                Some(need) => missing.push((need, format!("no `{}` for the examples in {id}", cmd[0]))),
                None => skipped.push(id),
            }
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
    // The first one ends the test, so all of them are printed before.
    for (_, why) in &missing {
        eprintln!("{why}");
    }
    for (need, why) in &missing {
        leave_out(*need, why);
    }
}

/// With `SYNC_SDK_DUMP=<folder>` the test writes every example to `<folder>/<language>/`, so
/// that a script can compile them against stubs of the SDK.
#[test]
fn the_examples_can_be_written_to_a_folder() {
    let Ok(target) = std::env::var("SYNC_SDK_DUMP") else {
        return;
    };
    write_all(&embedded().unwrap(), &PathBuf::from(&target)).unwrap();
}

// ---- the second version of the API and of the use cases --------------------------------------

#[test]
fn a_call_with_an_argument_that_an_example_cannot_write_is_refused() {
    let api = parse::parse_api(API_TEXT).unwrap();
    let text = "usecase x\ntitle T\ntext S\nlet client = SyncClient.connect(\"a\", \"b\")\n\
                let space = client.open_space(\"c\")\n\
                let page = space.list_page(\"p\", \"next\", 10)\nend\n";
    let err = parse::parse_cases(text, &api).unwrap_err();
    assert!(err.contains("`string?`") && err.contains("cannot write one yet"), "{err}");
}

#[test]
fn a_value_that_an_example_cannot_keep_is_refused() {
    let api = parse::parse_api(API_TEXT).unwrap();
    let text = "usecase x\ntitle T\ntext S\nlet client = SyncClient.connect(\"a\", \"b\")\n\
                let code = client.invite()\nend\n";
    let err = parse::parse_cases(text, &api).unwrap_err();
    assert!(err.contains("`string`") && err.contains("cannot keep that yet"), "{err}");
}

#[test]
fn a_whole_number_of_any_width_is_written_as_digits_and_nothing_else_is() {
    let api = parse::parse_api(API_TEXT).unwrap();
    let program = |arg: &str| {
        format!(
            "usecase x\ntitle T\ntext S\nlet client = SyncClient.connect(\"a\", \"b\")\n\
             let space = client.open_space(\"c\")\nlet info = space.restore_as_of(\"f\", {arg})\nend\n"
        )
    };
    let cases = parse::parse_cases(&program("1796371200"), &api).unwrap();
    let model::Stmt::Let { call, .. } = &cases[0].steps[2] else { panic!("not a let") };
    assert_eq!(call.args, [model::Arg::Str("f".into()), model::Arg::Int(1796371200)]);
    assert!(parse::parse_cases(&program("\"2026-12-04\""), &api).unwrap_err().contains("wrong type"));
    assert!(parse::parse_cases(&program("-5"), &api).unwrap_err().contains("wrong type"));
}

#[test]
fn a_listed_type_that_names_nothing_is_refused() {
    let field = "class SyncError\n  field x Missing\n";
    assert!(parse::parse_api(field).unwrap_err().contains("unknown type `Missing`"));
    let list = "class SyncError\n  field x list Missing\n";
    assert!(parse::parse_api(list).unwrap_err().contains("unknown type `Missing`"));
    let arg = "class SyncError\n  method f(a: Missing) -> unit!\n";
    assert!(parse::parse_api(arg).unwrap_err().contains("unknown type `Missing`"));
    let odd = "class SyncError\n  field x flavour?\n";
    assert!(parse::parse_api(odd).unwrap_err().contains("unknown type"));
}

#[test]
fn a_field_may_be_an_enum_or_a_list_but_an_example_cannot_print_it() {
    let api = parse::parse_api(API_TEXT).unwrap();
    assert!(api.field("SyncStatus", "state").is_some_and(|f| matches!(f.ty, model::Ty::Enum(_))));
    assert!(api.field("StorageListPage", "objects").is_some());
    let text = "usecase x\ntitle T\ntext S\nlet client = SyncClient.connect(\"a\", \"b\")\n\
                let space = client.open_space(\"c\")\n\
                let folder = space.add_sync_folder(\"/a\", \"b\", SyncMode.TwoWay)\n\
                let status = folder.status()\nsay status.state\nend\n";
    assert!(parse::parse_cases(text, &api).unwrap_err().contains("cannot be printed"));
}

/// The folder of the facade crate, the one list of names that api.txt follows.
fn facade_src() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../libs/storage-sdk/src")
}

/// The body of `pub <kind> <name> {` in `src`.
fn block<'a>(src: &'a str, kind: &str, name: &str) -> Option<&'a str> {
    let head = format!("pub {kind} {name} {{");
    let at = src.find(&head)? + head.len();
    Some(&src[at..at + src[at..].find("\n}\n")?])
}

#[test]
fn the_enums_and_the_fields_of_the_api_are_those_of_the_facade_crate() {
    let api = parse::parse_api(API_TEXT).unwrap();
    let types = std::fs::read_to_string(facade_src().join("types.rs")).unwrap();
    for e in &api.enums {
        let body = block(&types, "enum", &e.name).unwrap_or_else(|| panic!("the facade has no enum {}", e.name));
        let have: Vec<&str> = body
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with("//") && !l.starts_with('#'))
            .map(|l| l.trim_end_matches(','))
            .collect();
        let want: Vec<&str> = e.variants.iter().map(String::as_str).collect();
        assert_eq!(have, want, "the variants of {}", e.name);
    }
    for class in api.classes.iter().filter(|c| !c.fields.is_empty()) {
        let body =
            block(&types, "struct", &class.name).unwrap_or_else(|| panic!("the facade has no struct {}", class.name));
        for f in &class.fields {
            assert!(
                body.contains(&format!("pub {}:", f.name)),
                "{} has no field `{}` in the facade",
                class.name,
                f.name
            );
        }
    }
}

#[test]
fn the_calls_of_the_api_are_calls_of_the_facade_crate() {
    let api = parse::parse_api(API_TEXT).unwrap();
    let src = facade_src();
    let read = |name: &str| std::fs::read_to_string(src.join(name)).unwrap();
    // The file or files that hold the impl of each class, and the glue that holds the constructors
    // a host that only knows strings cannot make.
    let files: &[(&str, &[&str])] = &[
        ("SyncClient", &["client.rs"]),
        ("StorageDrive", &["drive.rs"]),
        ("StorageSpace", &["space.rs"]),
        ("StorageLog", &["space.rs"]),
        ("StorageSharedLink", &["link.rs"]),
        ("SyncFolder", &["folder.rs"]),
        ("StorageCancel", &["cancel.rs"]),
        ("StorageS3Config", &["types.rs"]),
    ];
    let glue = std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../dll/src/unified/storage.rs")).unwrap();
    for class in api.classes.iter().filter(|c| !c.methods.is_empty()) {
        let (_, names) = files
            .iter()
            .find(|(c, _)| *c == class.name)
            .unwrap_or_else(|| panic!("{}: no file of the facade is known for it", class.name));
        let text: String = names.iter().map(|n| read(n)).collect();
        for m in &class.methods {
            let sig = format!("pub fn {}(", m.name);
            let found = text.contains(&sig) || (m.is_static && glue.contains(&sig));
            assert!(found, "{}.{} is not a function of the facade", class.name, m.name);
        }
    }
}

#[test]
fn write_all_writes_a_file_for_each_language_and_use_case() {
    let s = embedded().unwrap();
    let dir = scratch("write-all");
    let n = write_all(&s, &dir).unwrap();
    assert_eq!(n, s.cases.len() * lang::LANGS.len());
    let (lang, ext, programs) = &s.rows[0];
    let file = dir.join(lang).join(format!("{}.{ext}", s.cases[0].id.replace('-', "_")));
    assert_eq!(std::fs::read_to_string(file).unwrap(), programs[0]);
}

#[test]
fn zig_escapes_keyword_method_names() {
    let s = embedded().unwrap();
    let idx = s.cases.iter().position(|c| c.id == "pause-resume").unwrap();
    let (_, _, programs) = s.rows.iter().find(|r| r.0 == "zig").unwrap();
    assert!(programs[idx].contains("folder.@\"resume\"();"), "{}", programs[idx]);
}
