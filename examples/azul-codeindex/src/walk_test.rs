use super::*;
use crate::testutil::*;

fn rels(w: &WalkResult) -> Vec<String> {
    w.files.iter().map(|f| f.rel.clone()).collect()
}

#[test]
fn source_files_and_manifests_are_found_in_order() {
    let t = TempDir::new("walk_basic");
    t.write("Cargo.toml", "[package]\nname = \"a\"\n");
    t.write("src/lib.rs", "pub fn a() {}\n");
    t.write("src/b/mod.rs", "pub fn b() {}\n");
    t.write("cmd/main.go", "package main\n");
    t.write("go.mod", "module x\n");
    t.write("go.work", "go 1.21\n");
    t.write("README.md", "# x\n");
    t.write("src/data.txt", "x\n");
    let w = walk(&t.path, &WalkOpts::default());
    assert_eq!(rels(&w), vec!["Cargo.toml", "cmd/main.go", "go.mod", "go.work", "src/b/mod.rs", "src/lib.rs"]);
    let kinds: Vec<FileKind> = w.files.iter().map(|f| f.kind).collect();
    assert_eq!(kinds, vec![FileKind::CargoToml, FileKind::Go, FileKind::GoMod, FileKind::GoWork, FileKind::Rust, FileKind::Rust]);
    assert!(w.notes.is_empty());
}

#[test]
fn target_git_node_modules_hidden_and_vendor_are_skipped() {
    let t = TempDir::new("walk_skip");
    t.write("src/a.rs", "fn a() {}\n");
    t.write("target/debug/build.rs", "fn x() {}\n");
    t.write(".git/hooks/h.rs", "fn x() {}\n");
    t.write(".hidden/h.rs", "fn x() {}\n");
    t.write("node_modules/p/x.go", "package p\n");
    t.write("vendor/github.com/x/y.go", "package y\n");
    t.write("pkg/vendor_not/z.go", "package z\n");
    let w = walk(&t.path, &WalkOpts::default());
    assert_eq!(rels(&w), vec!["pkg/vendor_not/z.go", "src/a.rs"]);
    let w = walk(&t.path, &WalkOpts { include_vendor: true, ..WalkOpts::default() });
    assert_eq!(rels(&w), vec!["pkg/vendor_not/z.go", "src/a.rs", "vendor/github.com/x/y.go"]);
}

#[test]
fn big_files_are_left_out_and_reported() {
    let t = TempDir::new("walk_big");
    t.write("small.rs", "fn a() {}\n");
    t.write("big.rs", &"// x\n".repeat(1000));
    let w = walk(&t.path, &WalkOpts { max_file_bytes: 1000, ..WalkOpts::default() });
    assert_eq!(rels(&w), vec!["small.rs"]);
    assert_eq!(w.notes, vec![WalkNote::FileTooLarge { rel: "big.rs".into(), size: 5000, cap: 1000 }]);
}

#[test]
fn the_file_cap_cuts_the_list_and_says_so() {
    let t = TempDir::new("walk_cap");
    for i in 0..10 {
        t.write(&format!("f{}.rs", i), "fn a() {}\n");
    }
    let w = walk(&t.path, &WalkOpts { max_files: 4, ..WalkOpts::default() });
    assert_eq!(w.files.len(), 4);
    assert_eq!(w.notes, vec![WalkNote::TooManyFiles { cap: 4 }]);
}

#[test]
fn a_missing_root_is_a_note_not_a_crash() {
    let t = TempDir::new("walk_missing");
    let w = walk(&t.join("nope"), &WalkOpts::default());
    assert!(w.files.is_empty());
    assert_eq!(w.notes.len(), 1);
}

#[test]
fn many_threads_find_the_same_files() {
    let t = TempDir::new("walk_threads");
    for d in 0..20 {
        for f in 0..20 {
            t.write(&format!("d{}/s{}/f{}.rs", d, f % 3, f), "fn a() {}\n");
        }
    }
    let one = walk(&t.path, &WalkOpts { threads: 1, ..WalkOpts::default() });
    let many = walk(&t.path, &WalkOpts { threads: 8, ..WalkOpts::default() });
    assert_eq!(one.files.len(), 400);
    assert_eq!(rels(&one), rels(&many));
}

#[test]
fn sizes_and_times_are_filled_in() {
    let t = TempDir::new("walk_meta");
    t.write("a.rs", "fn a() {}\n");
    let w = walk(&t.path, &WalkOpts::default());
    assert_eq!(w.files[0].size, 10);
    assert!(w.files[0].mtime_ns > 0);
}

#[test]
fn symbolic_links_to_folders_are_not_followed() {
    #[cfg(unix)]
    {
        let t = TempDir::new("walk_link");
        t.write("real/a.rs", "fn a() {}\n");
        std::os::unix::fs::symlink(t.join("real"), t.join("link")).expect("symlink");
        std::os::unix::fs::symlink(&t.path, t.join("real/loop")).expect("symlink");
        let w = walk(&t.path, &WalkOpts::default());
        assert_eq!(rels(&w), vec!["real/a.rs"]);
    }
}
