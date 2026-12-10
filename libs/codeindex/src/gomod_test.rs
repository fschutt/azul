use super::*;
use crate::index::{Index, Options, Progress};
use crate::testutil::*;

fn open(t: &TempDir, root: &str) -> Index {
    let o = Options { threads: 2, ..Options::default() };
    Index::open(&[t.join(root)], &o, &|_p: Progress| {})
}

#[test]
fn go_mod_is_read_with_blocks_comments_and_quotes() {
    let text = "// header\nmodule example.com/app // trailing\n\ngo 1.22\n\nrequire (\n\tgithub.com/a/b v1.2.3\n\tgithub.com/c/d v0.1.0 // indirect\n)\nrequire golang.org/x/net v0.20.0\n\nreplace github.com/a/b => ../b\nreplace (\n\tgithub.com/c/d v0.1.0 => github.com/fork/d v0.1.1\n\t\"github.com/q/r\" => \"./r\"\n)\n";
    let f = parse_go_mod(text);
    assert_eq!(f.module, "example.com/app");
    assert_eq!(f.go_version, "1.22");
    assert_eq!(f.requires.len(), 3);
    assert_eq!(f.requires[0], ("github.com/a/b".to_string(), "v1.2.3".to_string()));
    assert_eq!(f.replaces.len(), 3);
    assert_eq!(f.replaces[0], ("github.com/a/b".to_string(), "../b".to_string()));
    assert_eq!(f.replaces[1].1, "github.com/fork/d");
    assert_eq!(f.replaces[2], ("github.com/q/r".to_string(), "./r".to_string()));
}

#[test]
fn go_mod_garbage_is_skipped_not_an_error() {
    let f = parse_go_mod("module\nrequire\nreplace a =>\n)))\nrequire (\n  x\n");
    assert_eq!(f.module, "");
    assert!(f.requires.is_empty());
    assert!(f.replaces.is_empty());
    assert_eq!(parse_go_mod("").module, "");
}

#[test]
fn go_work_lists_use_folders_in_both_forms() {
    let (uses, rep) = parse_go_work("go 1.22\nuse ./a\nuse (\n\t./b\n\t../c\n)\nreplace x/y => ./z\n");
    assert_eq!(uses, vec!["./a", "./b", "../../examples/c"]);
    assert_eq!(rep, vec![("x/y".to_string(), "./z".to_string())]);
}

#[test]
fn default_import_names_drop_versions_and_prefixes() {
    assert_eq!(default_import_name("fmt"), "fmt");
    assert_eq!(default_import_name("github.com/a/b/v2"), "b");
    assert_eq!(default_import_name("gopkg.in/yaml.v3"), "yaml");
    assert_eq!(default_import_name("github.com/x/go-redis"), "redis");
    assert_eq!(default_import_name("example.com/some-lib"), "some_lib");
}

fn project(t: &TempDir) {
    t.write("g/go.work", "go 1.22\nuse (\n\t./app\n\t./lib\n)\n");
    t.write("g/app/go.mod", "module example.com/app\n\ngo 1.22\n\nrequire example.com/lib v0.0.0\n\nreplace example.com/lib => ../lib\n");
    t.write("g/app/main.go", "package main\n\nfunc main() {}\n");
    t.write("g/app/internal/util/util.go", "package util\n\nfunc U() {}\n");
    t.write("g/app/internal/util/util_test.go", "package util\n\nfunc TestU() {}\n");
    t.write("g/app/internal/util/ext_test.go", "package util_test\n\nfunc TestE() {}\n");
    t.write("g/app/vendor/github.com/v/pkg/p.go", "package pkg\n\nfunc P() {}\n");
    t.write("g/lib/go.mod", "module example.com/lib\n");
    t.write("g/lib/lib.go", "package lib\n\nfunc L() {}\n");
    t.write("g/lib/sub/sub.go", "package sub\n");
    t.write("g/loose/x.go", "package loose\n");
}

#[test]
fn modules_and_packages_get_their_import_paths() {
    let t = TempDir::new("go_pkgs");
    project(&t);
    let o = Options { threads: 2, include_vendor: true, ..Options::default() };
    let ix = Index::open(&[t.join("g")], &o, &|_p: Progress| {});
    let g = &ix.roots[0].go;
    assert_eq!(g.modules.len(), 2);
    assert!(g.modules.iter().all(|m| m.in_work));
    let ip = |dir: &str, name: &str| g.packages.iter().find(|p| p.dir == dir && p.name == name).map(|p| p.import_path.clone());
    assert_eq!(ip("app", "main").as_deref(), Some("example.com/app"));
    assert_eq!(ip("app/internal/util", "util").as_deref(), Some("example.com/app/internal/util"));
    assert_eq!(ip("app/internal/util", "util_test").as_deref(), Some("example.com/app/internal/util_test"));
    assert_eq!(ip("lib/sub", "sub").as_deref(), Some("example.com/lib/sub"));
    assert_eq!(ip("app/vendor/github.com/v/pkg", "pkg").as_deref(), Some("github.com/v/pkg"));
    assert_eq!(ip("loose", "loose").as_deref(), Some("loose"));
}

#[test]
fn a_local_replace_is_kept_as_a_folder() {
    let t = TempDir::new("go_replace");
    project(&t);
    let ix = open(&t, "g");
    let app = ix.roots[0].go.modules.iter().find(|m| m.path == "example.com/app").expect("app");
    assert_eq!(app.replaces, vec![("example.com/lib".to_string(), "lib".to_string(), true)]);
    assert_eq!(app.requires.len(), 1);
}

#[test]
fn a_file_in_a_package_is_found_by_its_number() {
    let t = TempDir::new("go_filepkg");
    project(&t);
    let ix = open(&t, "g");
    let r = &ix.roots[0];
    let fid = r.by_rel["app/internal/util/util_test.go"];
    let p = &r.go.packages[r.go.file_pkg[fid as usize] as usize];
    assert_eq!(p.dir, "app/internal/util");
    assert_eq!(p.files.len(), 2);
    assert_eq!(r.go.by_dir["app/internal/util"].len(), 2);
}

#[test]
fn a_new_package_clause_moves_the_file_to_another_package() {
    let t = TempDir::new("go_update");
    project(&t);
    let mut ix = open(&t, "g");
    let f = t.join("g/lib/lib.go");
    ix.update_file(&f, Some("package renamed\n\nfunc L() {}\n"));
    let r = &ix.roots[0];
    let fid = r.by_rel["lib/lib.go"];
    assert_eq!(r.go.packages[r.go.file_pkg[fid as usize] as usize].name, "renamed");
    let nf = t.write("g/lib/new.go", "package renamed\n");
    ix.update_file(&nf, None);
    let r = &ix.roots[0];
    let fid = r.by_rel["lib/new.go"];
    assert_eq!(r.go.packages[r.go.file_pkg[fid as usize] as usize].files.len(), 2);
}

#[test]
fn a_changed_go_mod_is_read_again() {
    let t = TempDir::new("go_manifest");
    project(&t);
    let mut ix = open(&t, "g");
    let p = t.write("g/lib/go.mod", "module example.com/other\n");
    ix.update_file(&p, None);
    let r = &ix.roots[0];
    let fid = r.by_rel["lib/sub/sub.go"];
    assert_eq!(r.go.packages[r.go.file_pkg[fid as usize] as usize].import_path, "example.com/other/sub");
}
