//! The Go tasks of a `go.mod`, beside the Cargo ones.

use super::*;

#[test]
fn a_go_module_has_build_test_vet_and_tidy() {
    let tasks = from_go_mod("module example.com/svc\n\ngo 1.22\n");
    let commands: Vec<&str> = tasks.iter().map(|t| t.command.as_str()).collect();
    assert_eq!(commands, ["go build ./...", "go test ./...", "go vet ./...", "go mod tidy"]);
    assert!(tasks.iter().all(|t| t.source == Source::Go));
}

#[test]
fn a_go_mod_without_a_module_line_has_no_task() {
    assert!(from_go_mod("go 1.22\n").is_empty());
}

#[test]
fn the_tasks_of_every_root_file_are_listed_in_the_order_of_the_sources() {
    let files = vec![
        ("go.mod".to_string(), "module a\n".to_string()),
        ("Cargo.toml".to_string(), "[package]\nname = \"a\"\n".to_string()),
    ];
    let sources: Vec<Source> = detect(&files).iter().map(|t| t.source).collect();
    assert_eq!(sources.first(), Some(&Source::Cargo), "Cargo first");
    assert_eq!(sources.last(), Some(&Source::Go));
    assert_eq!(ALL.len(), 4);
}
