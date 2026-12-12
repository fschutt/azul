use super::*;

fn make(kind: CommandKind, project: ProjectKind, scope: Scope) -> Command {
    match command_for(kind, project, scope.clone()) {
        Ok(c) => c,
        Err(e) => panic!("{:?} {:?} {:?} should be supported, got {:?}", kind, project, scope, e),
    }
}

fn line(kind: CommandKind, project: ProjectKind, scope: Scope) -> String {
    make(kind, project, scope).shell_line()
}

fn rust(kind: CommandKind, scope: Scope) -> String {
    line(kind, ProjectKind::Rust, scope)
}

fn go(kind: CommandKind, scope: Scope) -> String {
    line(kind, ProjectKind::Go, scope)
}

fn target(package: Option<&str>, t: CargoTarget, path: &[&str], name: &str, exact: bool) -> TestTarget {
    TestTarget { package: package.map(str::to_owned), target: t, path: path.iter().map(|s| (*s).to_owned()).collect(), name: name.to_owned(), exact }
}

fn all_scopes() -> Vec<Scope> {
    vec![
        Scope::Workspace,
        Scope::Package("pkg".to_owned()),
        Scope::File("src/a.rs".to_owned()),
        Scope::Test(TestTarget::default()),
        Scope::Test(target(Some("p"), CargoTarget::Lib, &["m"], "f", true)),
        Scope::Bin("b".to_owned()),
        Scope::Example("e".to_owned()),
    ]
}

const ALL_KINDS: [CommandKind; 10] = [
    CommandKind::Check,
    CommandKind::Build,
    CommandKind::Test,
    CommandKind::Run,
    CommandKind::Vet,
    CommandKind::Lint,
    CommandKind::Fmt,
    CommandKind::Doc,
    CommandKind::Bench,
    CommandKind::Clean,
];

// ------------------------------------------------------------------ rust

#[test]
fn rust_check_of_the_workspace() {
    let c = make(CommandKind::Check, ProjectKind::Rust, Scope::Workspace);
    assert_eq!(c.program, "cargo");
    assert_eq!(c.args, vec!["check", "--message-format=json", "--workspace"]);
    assert_eq!(c.format, Some(Format::CargoJson));
    assert_eq!(c.cwd, None);
    assert_eq!(c.env, vec![("CARGO_TERM_COLOR".to_owned(), "never".to_owned())]);
    assert_eq!(c.shell_line(), "cargo check --message-format=json --workspace");
}

#[test]
fn rust_check_of_a_package_replaces_the_workspace_flag() {
    assert_eq!(rust(CommandKind::Check, Scope::Package("mycrate".to_owned())), "cargo check --message-format=json -p mycrate");
}

#[test]
fn rust_build_and_clippy_use_json_too() {
    assert_eq!(rust(CommandKind::Build, Scope::Workspace), "cargo build --message-format=json --workspace");
    assert_eq!(rust(CommandKind::Lint, Scope::Workspace), "cargo clippy --message-format=json --workspace");
    assert_eq!(rust(CommandKind::Lint, Scope::Package("a".to_owned())), "cargo clippy --message-format=json -p a");
    for kind in [CommandKind::Check, CommandKind::Build, CommandKind::Lint] {
        assert_eq!(make(kind, ProjectKind::Rust, Scope::Workspace).format, Some(Format::CargoJson));
    }
}

#[test]
fn rust_build_of_a_bin_and_an_example() {
    assert_eq!(rust(CommandKind::Build, Scope::Bin("tool".to_owned())), "cargo build --message-format=json --bin tool");
    assert_eq!(rust(CommandKind::Check, Scope::Example("demo".to_owned())), "cargo check --message-format=json --example demo");
}

#[test]
fn rust_check_of_a_file_checks_the_workspace() {
    assert_eq!(rust(CommandKind::Check, Scope::File("src/a.rs".to_owned())), "cargo check --message-format=json --workspace");
}

#[test]
fn rust_check_of_the_tests() {
    let any = Scope::Test(target(Some("p"), CargoTarget::Any, &[], "", false));
    assert_eq!(rust(CommandKind::Check, any), "cargo check --message-format=json -p p --tests");
    let none = Scope::Test(target(None, CargoTarget::Any, &[], "", false));
    assert_eq!(rust(CommandKind::Check, none), "cargo check --message-format=json --workspace --tests");
    let lib = Scope::Test(target(Some("p"), CargoTarget::Lib, &[], "", false));
    assert_eq!(rust(CommandKind::Check, lib), "cargo check --message-format=json -p p --lib");
    let it = Scope::Test(target(None, CargoTarget::IntegrationTest("api".to_owned()), &[], "", false));
    assert_eq!(rust(CommandKind::Lint, it), "cargo clippy --message-format=json --workspace --test api");
}

#[test]
fn rust_test_of_the_workspace_and_a_package_is_read_as_cargo_test_text() {
    let c = make(CommandKind::Test, ProjectKind::Rust, Scope::Workspace);
    assert_eq!(c.shell_line(), "cargo test --workspace");
    assert_eq!(c.format, Some(Format::CargoTestText));
    assert_eq!(rust(CommandKind::Test, Scope::Package("mycrate".to_owned())), "cargo test -p mycrate");
}

#[test]
fn rust_test_of_one_function_in_the_lib() {
    let t = Scope::Test(target(Some("crate"), CargoTarget::Lib, &["tab", "tests"], "adds", true));
    assert_eq!(rust(CommandKind::Test, t), "cargo test -p crate --lib tab::tests::adds -- --exact");
}

#[test]
fn rust_test_of_one_function_without_exact() {
    let t = Scope::Test(target(Some("crate"), CargoTarget::Lib, &["tab", "tests"], "adds", false));
    assert_eq!(rust(CommandKind::Test, t), "cargo test -p crate --lib tab::tests::adds");
}

#[test]
fn rust_test_of_a_module_ends_with_a_double_colon() {
    let t = Scope::Test(target(Some("crate"), CargoTarget::Lib, &["tab", "tests"], "", true));
    // Exact does not apply to a module: the filter is a prefix.
    assert_eq!(rust(CommandKind::Test, t), "cargo test -p crate --lib tab::tests::");
}

#[test]
fn rust_test_picks_the_flag_of_the_target() {
    let bin = Scope::Test(target(Some("p"), CargoTarget::Bin("tool".to_owned()), &["cli"], "parses", true));
    assert_eq!(rust(CommandKind::Test, bin), "cargo test -p p --bin tool cli::parses -- --exact");
    let ex = Scope::Test(target(Some("p"), CargoTarget::Example("demo".to_owned()), &[], "works", true));
    assert_eq!(rust(CommandKind::Test, ex), "cargo test -p p --example demo works -- --exact");
    let it = Scope::Test(target(Some("p"), CargoTarget::IntegrationTest("api".to_owned()), &["auth"], "login", true));
    assert_eq!(rust(CommandKind::Test, it), "cargo test -p p --test api auth::login -- --exact");
}

#[test]
fn rust_test_of_a_whole_target_has_no_filter() {
    let t = Scope::Test(target(Some("p"), CargoTarget::IntegrationTest("api".to_owned()), &[], "", false));
    assert_eq!(rust(CommandKind::Test, t), "cargo test -p p --test api");
    let lib = Scope::Test(target(None, CargoTarget::Lib, &[], "", false));
    assert_eq!(rust(CommandKind::Test, lib), "cargo test --lib");
    assert_eq!(rust(CommandKind::Test, Scope::Test(TestTarget::default())), "cargo test");
}

#[test]
fn rust_test_of_a_function_in_the_default_package() {
    let t = Scope::Test(target(None, CargoTarget::Any, &["m"], "f", true));
    assert_eq!(rust(CommandKind::Test, t), "cargo test m::f -- --exact");
    let bare = Scope::Test(target(None, CargoTarget::Any, &[], "f", false));
    assert_eq!(rust(CommandKind::Test, bare), "cargo test f");
}

#[test]
fn rust_run_has_the_right_target_flag() {
    assert_eq!(rust(CommandKind::Run, Scope::Workspace), "cargo run");
    assert_eq!(rust(CommandKind::Run, Scope::Package("p".to_owned())), "cargo run -p p");
    assert_eq!(rust(CommandKind::Run, Scope::Bin("tool".to_owned())), "cargo run --bin tool");
    assert_eq!(rust(CommandKind::Run, Scope::Example("demo".to_owned())), "cargo run --example demo");
    assert_eq!(make(CommandKind::Run, ProjectKind::Rust, Scope::Workspace).format, Some(Format::CargoTestText));
    assert_eq!(command_for(CommandKind::Run, ProjectKind::Rust, Scope::Test(TestTarget::default())), Err(Unsupported { kind: CommandKind::Run, project: ProjectKind::Rust }));
}

#[test]
fn rust_fmt_doc_bench_clean() {
    assert_eq!(rust(CommandKind::Fmt, Scope::Workspace), "cargo fmt");
    assert_eq!(rust(CommandKind::Fmt, Scope::Package("p".to_owned())), "cargo fmt -p p");
    let f = make(CommandKind::Fmt, ProjectKind::Rust, Scope::File("src/a b.rs".to_owned()));
    assert_eq!((f.program.as_str(), f.args.clone()), ("rustfmt", vec!["src/a b.rs".to_owned()]));
    assert_eq!(f.shell_line(), "rustfmt 'src/a b.rs'");
    assert!(f.env.is_empty());
    assert_eq!(rust(CommandKind::Doc, Scope::Workspace), "cargo doc --no-deps --workspace");
    assert_eq!(rust(CommandKind::Doc, Scope::Package("p".to_owned())), "cargo doc --no-deps -p p");
    assert_eq!(rust(CommandKind::Bench, Scope::Workspace), "cargo bench --workspace");
    let b = Scope::Test(target(Some("p"), CargoTarget::Any, &["m"], "speed", false));
    assert_eq!(rust(CommandKind::Bench, b), "cargo bench -p p m::speed");
    assert_eq!(rust(CommandKind::Clean, Scope::Workspace), "cargo clean");
    assert_eq!(rust(CommandKind::Clean, Scope::Package("p".to_owned())), "cargo clean -p p");
}

#[test]
fn rust_has_no_vet() {
    assert_eq!(command_for(CommandKind::Vet, ProjectKind::Rust, Scope::Workspace), Err(Unsupported { kind: CommandKind::Vet, project: ProjectKind::Rust }));
}

// ------------------------------------------------------------------ go

#[test]
fn go_vet_and_check_are_the_same() {
    assert_eq!(go(CommandKind::Vet, Scope::Workspace), "go vet ./...");
    assert_eq!(go(CommandKind::Check, Scope::Workspace), "go vet ./...");
    assert_eq!(go(CommandKind::Check, Scope::Package("./pkg".to_owned())), "go vet ./pkg");
    assert_eq!(go(CommandKind::Vet, Scope::File("main.go".to_owned())), "go vet main.go");
    let c = make(CommandKind::Vet, ProjectKind::Go, Scope::Workspace);
    assert_eq!((c.program.as_str(), c.format, c.cwd.as_ref()), ("go", Some(Format::GoText), None));
    assert!(c.env.is_empty());
}

#[test]
fn go_build() {
    assert_eq!(go(CommandKind::Build, Scope::Workspace), "go build ./...");
    assert_eq!(go(CommandKind::Build, Scope::Package("./cmd/app".to_owned())), "go build ./cmd/app");
    assert_eq!(make(CommandKind::Build, ProjectKind::Go, Scope::Workspace).format, Some(Format::GoText));
}

#[test]
fn go_test_of_the_workspace_a_package_and_a_file() {
    let c = make(CommandKind::Test, ProjectKind::Go, Scope::Workspace);
    assert_eq!(c.shell_line(), "go test ./...");
    assert_eq!(c.format, Some(Format::GoTestText));
    assert_eq!(go(CommandKind::Test, Scope::Package("./pkg".to_owned())), "go test ./pkg");
    assert_eq!(go(CommandKind::Test, Scope::File("pkg/calc_test.go".to_owned())), "go test ./pkg");
    assert_eq!(go(CommandKind::Test, Scope::File("calc_test.go".to_owned())), "go test .");
    assert_eq!(go(CommandKind::Test, Scope::File("/abs/pkg/calc_test.go".to_owned())), "go test /abs/pkg");
    assert_eq!(go(CommandKind::Test, Scope::File("./pkg/calc_test.go".to_owned())), "go test ./pkg");
}

#[test]
fn go_test_of_one_function_is_anchored_and_has_no_v_or_json() {
    let t = Scope::Test(target(Some("./pkg"), CargoTarget::Any, &[], "TestAdd", true));
    let c = make(CommandKind::Test, ProjectKind::Go, t);
    assert_eq!(c.shell_line(), "go test -run '^TestAdd$' ./pkg");
    assert_eq!(c.args, vec!["test", "-run", "^TestAdd$", "./pkg"]);
    assert!(!c.args.iter().any(|a| a == "-v" || a == "-json"));
}

#[test]
fn go_test_of_a_subtest_and_of_a_name_with_special_characters() {
    let sub = Scope::Test(target(Some("./pkg"), CargoTarget::Any, &[], "TestA/sub", false));
    assert_eq!(go(CommandKind::Test, sub), "go test -run '^TestA$/^sub$' ./pkg");
    let deep = Scope::Test(target(Some("./pkg"), CargoTarget::Any, &[], "TestA/b/c", false));
    assert_eq!(go(CommandKind::Test, deep), "go test -run '^TestA$/^b$/^c$' ./pkg");
    let special = Scope::Test(target(Some("./pkg"), CargoTarget::Any, &[], "TestX.y(1)/a+b", false));
    assert_eq!(go(CommandKind::Test, special), "go test -run '^TestX\\.y\\(1\\)$/^a\\+b$' ./pkg");
}

#[test]
fn go_test_without_a_package_runs_all_and_without_a_name_runs_the_package() {
    let no_pkg = Scope::Test(target(None, CargoTarget::Any, &[], "TestAdd", true));
    assert_eq!(go(CommandKind::Test, no_pkg), "go test -run '^TestAdd$' ./...");
    let no_name = Scope::Test(target(Some("./pkg"), CargoTarget::Any, &[], "", false));
    assert_eq!(go(CommandKind::Test, no_name), "go test ./pkg");
}

#[test]
fn go_lint_is_golangci_with_json() {
    let c = make(CommandKind::Lint, ProjectKind::Go, Scope::Workspace);
    assert_eq!(c.program, "golangci-lint");
    assert_eq!(c.shell_line(), "golangci-lint run --out-format json ./...");
    assert_eq!(c.format, Some(Format::GolangciJson));
    assert_eq!(go(CommandKind::Lint, Scope::Package("./pkg".to_owned())), "golangci-lint run --out-format json ./pkg");
}

#[test]
fn go_run_fmt_doc_bench_clean() {
    assert_eq!(go(CommandKind::Run, Scope::Workspace), "go run .");
    assert_eq!(go(CommandKind::Run, Scope::Package("./cmd/app".to_owned())), "go run ./cmd/app");
    assert_eq!(go(CommandKind::Run, Scope::File("main.go".to_owned())), "go run main.go");
    assert_eq!(go(CommandKind::Fmt, Scope::Workspace), "gofmt -l -w .");
    assert_eq!(go(CommandKind::Fmt, Scope::File("a.go".to_owned())), "gofmt -l -w a.go");
    assert_eq!(go(CommandKind::Doc, Scope::Workspace), "go doc");
    assert_eq!(go(CommandKind::Doc, Scope::Package("fmt".to_owned())), "go doc fmt");
    assert_eq!(go(CommandKind::Bench, Scope::Workspace), "go test -bench . ./...");
    assert_eq!(go(CommandKind::Bench, Scope::Package("./pkg".to_owned())), "go test -bench . ./pkg");
    let b = Scope::Test(target(Some("./pkg"), CargoTarget::Any, &[], "BenchmarkX", false));
    assert_eq!(go(CommandKind::Bench, b), "go test -run '^$' -bench '^BenchmarkX$' ./pkg");
    assert_eq!(go(CommandKind::Clean, Scope::Workspace), "go clean");
}

#[test]
fn go_has_no_bins_or_examples() {
    for kind in [CommandKind::Check, CommandKind::Build, CommandKind::Test, CommandKind::Run, CommandKind::Lint] {
        for scope in [Scope::Bin("b".to_owned()), Scope::Example("e".to_owned())] {
            assert_eq!(command_for(kind, ProjectKind::Go, scope), Err(Unsupported { kind, project: ProjectKind::Go }));
        }
    }
}

// ------------------------------------------------------------------ the rest

#[test]
fn shell_line_quotes_with_single_quotes() {
    let c = Command {
        program: "my prog".to_owned(),
        args: vec!["plain-arg_1.x/y:z=1,2+3@4%".to_owned(), "with space".to_owned(), "it's".to_owned(), String::new(), "$HOME".to_owned(), "a\"b".to_owned()],
        cwd: None,
        env: Vec::new(),
        format: None,
    };
    assert_eq!(c.shell_line(), "'my prog' plain-arg_1.x/y:z=1,2+3@4% 'with space' 'it'\\''s' '' '$HOME' 'a\"b'");
}

#[test]
fn shell_line_of_a_program_alone() {
    let c = Command { program: "go".to_owned(), args: Vec::new(), cwd: None, env: Vec::new(), format: None };
    assert_eq!(c.shell_line(), "go");
}

#[test]
fn a_command_can_get_a_folder() {
    let c = make(CommandKind::Build, ProjectKind::Go, Scope::Workspace).with_cwd("/w/proj");
    assert_eq!(c.cwd.as_deref(), Some("/w/proj"));
    assert_eq!(c.shell_line(), "go build ./...");
}

#[test]
fn every_combination_gives_a_command_or_a_clean_error() {
    let mut supported = 0;
    for project in [ProjectKind::Rust, ProjectKind::Go] {
        for kind in ALL_KINDS {
            for scope in all_scopes() {
                match command_for(kind, project, scope) {
                    Ok(c) => {
                        supported += 1;
                        assert!(!c.program.is_empty());
                        assert!(c.args.iter().all(|a| !a.is_empty()));
                        assert!(!c.shell_line().is_empty());
                    }
                    Err(e) => assert_eq!((e.kind, e.project), (kind, project)),
                }
            }
        }
    }
    assert!(supported > 60);
}

#[test]
fn only_commands_with_a_parser_name_a_format() {
    for project in [ProjectKind::Rust, ProjectKind::Go] {
        for kind in ALL_KINDS {
            if let Ok(c) = command_for(kind, project, Scope::Workspace) {
                let expect = match (project, kind) {
                    (ProjectKind::Rust, CommandKind::Check | CommandKind::Build | CommandKind::Lint) => Some(Format::CargoJson),
                    (ProjectKind::Rust, CommandKind::Test | CommandKind::Bench | CommandKind::Run) => Some(Format::CargoTestText),
                    (ProjectKind::Go, CommandKind::Check | CommandKind::Vet | CommandKind::Build) => Some(Format::GoText),
                    (ProjectKind::Go, CommandKind::Test | CommandKind::Bench) => Some(Format::GoTestText),
                    (ProjectKind::Go, CommandKind::Lint) => Some(Format::GolangciJson),
                    _ => None,
                };
                assert_eq!(c.format, expect, "{:?} {:?}", project, kind);
            }
        }
    }
}
