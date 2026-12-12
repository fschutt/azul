use super::*;
use crate::index::{Index, Options, Progress};
use crate::testutil::*;

fn open(t: &TempDir, root: &str) -> Index {
    let o = Options { threads: 2, ..Options::default() };
    Index::open(&[t.join(root)], &o, &|_p: Progress| {})
}

fn node_of(ix: &Index, rel: &str) -> Option<u32> {
    let r = &ix.roots[0];
    let fid = *r.by_rel.get(rel)?;
    let n = r.rust.file_node[fid as usize];
    if n == NO_NODE {
        None
    } else {
        Some(n)
    }
}

fn path_of(ix: &Index, rel: &str) -> String {
    let n = node_of(ix, rel).expect("a module");
    ix.roots[0].rust.module_path(n)
}

fn workspace(t: &TempDir) {
    t.write("w/Cargo.toml", "[workspace]\nmembers = [\"core\", \"app\"]\n\n[workspace.package]\nedition = \"2021\"\n\n[workspace.dependencies]\ncore-lib = { path = \"core\", package = \"core\" }\n");
    t.write("w/core/Cargo.toml", "[package]\nname = \"core\"\nversion = \"0.3.1\"\nedition.workspace = true\n");
    t.write("w/core/src/lib.rs", "pub mod a;\npub mod b;\nmod inline { pub mod deep { pub fn f() {} } }\n#[path = \"other/odd.rs\"]\nmod odd;\n");
    t.write("w/core/src/a.rs", "pub mod sub;\npub fn in_a() {}\n");
    t.write("w/core/src/a/sub.rs", "pub fn in_sub() {}\n");
    t.write("w/core/src/b/mod.rs", "pub mod c;\n");
    t.write("w/core/src/b/c.rs", "pub fn in_c() {}\n");
    t.write("w/core/src/other/odd.rs", "pub fn odd() {}\n");
    t.write("w/core/src/lonely.rs", "pub fn lonely() {}\n");
    t.write("w/core/examples/demo.rs", "fn main() {}\n");
    t.write("w/core/tests/it.rs", "fn t() {}\n");
    t.write("w/app/Cargo.toml", "[package]\nname = \"my-app\"\nversion = \"1.0.0\"\nedition = \"2018\"\n\n[dependencies]\ncore-lib.workspace = true\nserde = \"1\"\nrenamed = { package = \"other-name\", version = \"2\" }\n\n[dev-dependencies]\ntempfile = \"3\"\n\n[[bin]]\nname = \"tool\"\npath = \"src/tool.rs\"\n\n[features]\ndefault = []\nfancy = []\n");
    t.write("w/app/src/main.rs", "mod ui;\nfn main() {}\n");
    t.write("w/app/src/ui.rs", "pub fn ui() {}\n");
    t.write("w/app/src/tool.rs", "fn main() {}\n");
    t.write("w/Cargo.lock", "# generated\n[[package]]\nname = \"core\"\nversion = \"0.3.1\"\n\n[[package]]\nname = \"serde\"\nversion = \"1.0.200\"\nsource = \"registry+x\"\n");
}

#[test]
fn crates_are_read_with_names_versions_and_editions() {
    let t = TempDir::new("cg_crates");
    workspace(&t);
    let ix = open(&t, "w");
    let m = &ix.roots[0].rust;
    assert_eq!(m.crates.len(), 2);
    let core = m.crates.iter().find(|c| c.name == "core").expect("core");
    assert_eq!(core.version, "0.3.1");
    assert_eq!(core.edition, 2021);
    assert_eq!(core.dir, "core");
    let app = m.crates.iter().find(|c| c.name == "my-app").expect("app");
    assert_eq!(app.ident, "my_app");
    assert_eq!(app.edition, 2018);
    assert_eq!(app.features, vec!["default".to_string(), "fancy".to_string()]);
    assert!(m.lock.contains(&("serde".to_string(), "1.0.200".to_string())));
}

#[test]
fn dependencies_keep_renames_paths_and_kinds() {
    let t = TempDir::new("cg_deps");
    workspace(&t);
    let ix = open(&t, "w");
    let app = ix.roots[0].rust.crates.iter().find(|c| c.name == "my-app").expect("app");
    let d = |n: &str| app.deps.iter().find(|d| d.ident == n);
    let core = d("core_lib").expect("core_lib");
    assert_eq!(core.package, "core");
    assert!(core.path.as_ref().map(|p| p.ends_with("core")).unwrap_or(false));
    assert_eq!(core.kind, DepKind::Normal);
    assert_eq!(d("renamed").expect("renamed").package, "other-name");
    assert_eq!(d("tempfile").expect("tempfile").kind, DepKind::Dev);
    assert!(d("serde").expect("serde").path.is_none());
}

#[test]
fn targets_are_declared_and_discovered() {
    let t = TempDir::new("cg_targets");
    workspace(&t);
    let ix = open(&t, "w");
    let m = &ix.roots[0].rust;
    let core = m.crates.iter().find(|c| c.name == "core").expect("core");
    let srcs: Vec<&str> = core.targets.iter().map(|t| t.src_rel.as_str()).collect();
    assert!(srcs.contains(&"core/src/lib.rs"));
    assert!(srcs.contains(&"core/examples/demo.rs"));
    assert!(srcs.contains(&"core/tests/it.rs"));
    let app = m.crates.iter().find(|c| c.name == "my-app").expect("app");
    let kinds: Vec<(String, TargetKind)> = app.targets.iter().map(|t| (t.name.clone(), t.kind)).collect();
    assert!(kinds.contains(&("my-app".to_string(), TargetKind::Bin)));
    assert!(kinds.contains(&("tool".to_string(), TargetKind::Bin)));
    assert!(!kinds.iter().any(|(_, k)| *k == TargetKind::Lib), "no lib.rs, no lib target");
}

#[test]
fn module_tree_follows_mod_declarations_and_the_file_rules() {
    let t = TempDir::new("cg_tree");
    workspace(&t);
    let ix = open(&t, "w");
    assert_eq!(path_of(&ix, "core/src/lib.rs"), "crate");
    assert_eq!(path_of(&ix, "core/src/a.rs"), "crate::a");
    assert_eq!(path_of(&ix, "core/src/a/sub.rs"), "crate::a::sub");
    assert_eq!(path_of(&ix, "core/src/b/mod.rs"), "crate::b");
    assert_eq!(path_of(&ix, "core/src/b/c.rs"), "crate::b::c");
    assert_eq!(path_of(&ix, "core/src/other/odd.rs"), "crate::odd");
    assert_eq!(path_of(&ix, "app/src/ui.rs"), "crate::ui");
    assert_eq!(path_of(&ix, "core/examples/demo.rs"), "crate");
}

#[test]
fn inline_modules_are_nodes_of_their_file() {
    let t = TempDir::new("cg_inline");
    workspace(&t);
    let ix = open(&t, "w");
    let r = &ix.roots[0];
    let fid = r.by_rel["core/src/lib.rs"];
    let f = &r.files[fid as usize];
    let off = f.scan.items.iter().find(|i| f.scan.strings.text(i.name) == "f").expect("fn f").start;
    let n = r.rust.module_at(&r.files, fid, off);
    assert_eq!(r.rust.module_path(n), "crate::inline::deep");
    assert_eq!(r.rust.module_at(&r.files, fid, 0), r.rust.file_node[fid as usize]);
}

#[test]
fn a_file_no_target_reaches_is_an_orphan_of_its_crate() {
    let t = TempDir::new("cg_orphan");
    workspace(&t);
    let ix = open(&t, "w");
    let n = node_of(&ix, "core/src/lonely.rs").expect("a node");
    let m = &ix.roots[0].rust;
    assert!(m.mods[n as usize].orphan);
    let c = m.crate_of_file(ix.roots[0].by_rel["core/src/lonely.rs"]).expect("a crate");
    assert_eq!(m.crates[c as usize].name, "core");
}

#[test]
fn a_folder_without_manifest_makes_orphans_without_a_crate() {
    let t = TempDir::new("cg_nocrate");
    t.write("loose/a.rs", "pub fn a() {}\n");
    let ix = open(&t, "loose");
    let r = &ix.roots[0];
    let fid = r.by_rel["a.rs"];
    assert!(r.rust.crates.is_empty());
    assert_eq!(r.rust.crate_of_file(fid), None);
    assert_ne!(r.rust.file_node[fid as usize], NO_NODE);
}

#[test]
fn a_new_mod_line_connects_the_file_and_a_new_file_joins() {
    let t = TempDir::new("cg_update");
    workspace(&t);
    let mut ix = open(&t, "w");
    assert!(ix.roots[0].rust.mods[node_of(&ix, "core/src/lonely.rs").expect("n") as usize].orphan);
    let lib = t.join("w/core/src/lib.rs");
    ix.update_file(&lib, Some("pub mod a;\npub mod b;\npub mod lonely;\n"));
    assert_eq!(path_of(&ix, "core/src/lonely.rs"), "crate::lonely");
    let newf = t.write("w/core/src/fresh.rs", "pub fn fresh() {}\n");
    ix.update_file(&newf, None);
    assert!(ix.roots[0].rust.mods[node_of(&ix, "core/src/fresh.rs").expect("n") as usize].orphan);
    ix.update_file(&lib, Some("pub mod a;\npub mod b;\npub mod lonely;\npub mod fresh;\n"));
    assert_eq!(path_of(&ix, "core/src/fresh.rs"), "crate::fresh");
}

#[test]
fn an_edit_that_keeps_the_module_structure_does_not_rebuild_the_trees() {
    let t = TempDir::new("cg_sig");
    workspace(&t);
    let mut ix = open(&t, "w");
    let before = ix.roots[0].rust.mods.len();
    let a = t.join("w/core/src/a.rs");
    ix.update_file(&a, Some("pub mod sub;\npub fn in_a() {}\npub fn more() {}\n"));
    assert_eq!(ix.roots[0].rust.mods.len(), before);
    assert_eq!(path_of(&ix, "core/src/a/sub.rs"), "crate::a::sub");
}

#[test]
fn a_changed_manifest_is_read_again() {
    let t = TempDir::new("cg_manifest");
    workspace(&t);
    let mut ix = open(&t, "w");
    let p = t.write("w/core/Cargo.toml", "[package]\nname = \"core\"\nversion = \"0.4.0\"\nedition = \"2018\"\n");
    ix.update_file(&p, None);
    let core = ix.roots[0].rust.crates.iter().find(|c| c.name == "core").expect("core");
    assert_eq!(core.version, "0.4.0");
    assert_eq!(core.edition, 2018);
}

#[test]
fn removing_a_file_removes_its_module_from_the_tree() {
    let t = TempDir::new("cg_remove");
    workspace(&t);
    let mut ix = open(&t, "w");
    let sub = t.join("w/core/src/a/sub.rs");
    std::fs::remove_file(&sub).expect("remove");
    ix.update_file(&sub, None);
    let r = &ix.roots[0];
    let fid = r.by_rel["core/src/a/sub.rs"];
    assert_eq!(r.rust.file_node[fid as usize], NO_NODE);
    assert!(!r.rust.mods.iter().any(|m| m.name == "sub" && !m.orphan));
}

#[test]
fn join_rel_collapses_dots() {
    assert_eq!(join_rel("a/b", "../c.rs"), "a/c.rs");
    assert_eq!(join_rel("", "./x/./y"), "x/y");
    assert_eq!(join_rel("a", "../../b"), "b");
}

#[test]
fn a_mod_cycle_through_path_attributes_ends() {
    let t = TempDir::new("cg_cycle");
    t.write("cy/Cargo.toml", "[package]\nname = \"cy\"\n");
    t.write("cy/src/lib.rs", "#[path = \"lib.rs\"]\nmod again;\n#[path = \"x.rs\"]\nmod x;\n");
    t.write("cy/src/x.rs", "#[path = \"x.rs\"]\nmod x;\n");
    let ix = open(&t, "cy");
    assert_eq!(path_of(&ix, "src/lib.rs"), "crate");
    assert_eq!(path_of(&ix, "src/x.rs"), "crate::x");
}
