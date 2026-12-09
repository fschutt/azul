use super::*;
use crate::command::{command_for, CommandKind, Scope};
use crate::index::{Options, Progress};
use crate::testutil::*;

fn fixture(name: &str) -> (TempDir, Index) {
    let t = TempDir::new(name);
    t.write("w/Cargo.toml", "[workspace]\nmembers = [\"tab\"]\n");
    t.write("w/tab/Cargo.toml", "[package]\nname = \"tab\"\nversion = \"0.1.0\"\n");
    t.write("w/tab/src/lib.rs", "pub mod calc;\n");
    t.write("w/tab/src/calc.rs", "pub fn add(a: u32, b: u32) -> u32 { a + b }\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn adds() {\n        assert_eq!(add(1, 2), 3);\n    }\n\n    fn helper() {}\n}\n");
    t.write("w/tab/tests/api.rs", "#[test]\nfn works() {}\n");
    t.write("w/tab/examples/demo.rs", "fn main() {}\n\n#[test]\nfn in_example() {}\n");
    t.write("w/README.md", "# w\n");
    t.write("g/go.mod", "module example.com/g\n\ngo 1.22\n");
    t.write("g/pkg/a_test.go", "package pkg\n\nimport \"testing\"\n\nfunc TestA(t *testing.T) {\n\tt.Run(\"with space\", func(t *testing.T) {\n\t\t_ = 1\n\t})\n\t_ = 2\n}\n\nfunc helper() {}\n");
    t.write("g/main.go", "package main\n\nfunc main() {}\n");
    let o = Options { threads: 2, ..Options::default() };
    let ix = Index::open(&[t.join("w"), t.join("g")], &o, &|_p: Progress| {});
    (t, ix)
}

fn read(t: &TempDir, rel: &str) -> String {
    std::fs::read_to_string(t.join(rel)).expect("read")
}

#[test]
fn project_of_a_source_file_is_its_crate_or_module() {
    let (t, ix) = fixture("pj_kind");
    let p = ix.project_of(&t.join("w/tab/src/calc.rs")).expect("rust project");
    assert_eq!((p.kind, p.name.as_str()), (ProjectKind::Rust, "tab"));
    assert!(p.dir.ends_with("w/tab"));
    let p = ix.project_of(&t.join("g/pkg/a_test.go")).expect("go project");
    assert_eq!((p.kind, p.name.as_str()), (ProjectKind::Go, "example.com/g"));
    assert!(p.dir.ends_with("g"));
}

#[test]
fn project_of_a_readme_is_the_nearest_manifest() {
    let (t, ix) = fixture("pj_readme");
    t.write("w/tab/notes.md", "x");
    let p = ix.project_of(&t.join("w/tab/notes.md")).expect("project");
    assert_eq!((p.kind, p.name.as_str()), (ProjectKind::Rust, "tab"));
    assert!(ix.project_of(&t.join("elsewhere/readme.md")).is_none());
}

#[test]
fn a_rust_test_function_gives_module_path_name_and_target() {
    let (t, ix) = fixture("pj_rust_fn");
    let text = read(&t, "w/tab/src/calc.rs");
    let tt = ix.test_at(&t.join("w/tab/src/calc.rs"), 8, &text).expect("test");
    assert_eq!(tt.name, "adds");
    assert_eq!(tt.path, vec!["calc".to_string(), "tests".to_string()]);
    assert_eq!(tt.package.as_deref(), Some("tab"));
    assert_eq!(tt.target, CargoTarget::Lib);
    assert!(tt.exact);
    let c = command_for(CommandKind::Test, ProjectKind::Rust, Scope::Test(tt)).expect("command");
    assert_eq!(c.shell_line(), "cargo test -p tab --lib calc::tests::adds -- --exact");
}

#[test]
fn a_line_in_the_test_module_but_not_in_a_test_gives_the_module() {
    let (t, ix) = fixture("pj_rust_mod");
    let text = read(&t, "w/tab/src/calc.rs");
    let tt = ix.test_at(&t.join("w/tab/src/calc.rs"), 11, &text).expect("test");
    assert_eq!(tt.name, "");
    assert_eq!(tt.path, vec!["calc".to_string(), "tests".to_string()]);
    assert!(!tt.exact);
    let tt = ix.test_at(&t.join("w/tab/src/calc.rs"), 0, &text).expect("test");
    assert_eq!(tt.path, vec!["calc".to_string()], "the file: the tests of its module");
}

#[test]
fn integration_tests_and_examples_pick_their_cargo_target() {
    let (t, ix) = fixture("pj_rust_target");
    let text = read(&t, "w/tab/tests/api.rs");
    let tt = ix.test_at(&t.join("w/tab/tests/api.rs"), 1, &text).expect("test");
    assert_eq!(tt.target, CargoTarget::IntegrationTest("api".to_string()));
    assert_eq!(tt.name, "works");
    assert!(tt.path.is_empty());
    let text = read(&t, "w/tab/examples/demo.rs");
    let tt = ix.test_at(&t.join("w/tab/examples/demo.rs"), 3, &text).expect("test");
    assert_eq!(tt.target, CargoTarget::Example("demo".to_string()));
}

#[test]
fn a_go_test_gives_package_pattern_and_name_with_subtests() {
    let (t, ix) = fixture("pj_go");
    let text = read(&t, "g/pkg/a_test.go");
    let tt = ix.test_at(&t.join("g/pkg/a_test.go"), 8, &text).expect("test");
    assert_eq!(tt.name, "TestA");
    assert_eq!(tt.package.as_deref(), Some("./pkg"));
    let tt = ix.test_at(&t.join("g/pkg/a_test.go"), 6, &text).expect("test");
    assert_eq!(tt.name, "TestA/with_space");
    let c = command_for(CommandKind::Test, ProjectKind::Go, Scope::Test(tt)).expect("command");
    assert_eq!(c.shell_line(), "go test -run '^TestA$/^with_space$' ./pkg");
    let tt = ix.test_at(&t.join("g/pkg/a_test.go"), 11, &text).expect("test");
    assert_eq!(tt.name, "", "outside a test: the package");
}

#[test]
fn a_go_file_in_the_module_root_is_the_dot_package() {
    let (t, ix) = fixture("pj_go_root");
    let text = read(&t, "g/main.go");
    let tt = ix.test_at(&t.join("g/main.go"), 2, &text).expect("test");
    assert_eq!(tt.package.as_deref(), Some("."));
}
