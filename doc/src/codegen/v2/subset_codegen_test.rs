//! `codegen --subset`: the arguments, the folder, and the files of the subset `sync` written under the library name `azlin_sync` while the
//! main library's outputs keep theirs.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::*;
use crate::api::ApiData;
use crate::codegen::v2::abi_guard::hex_literal;

fn api() -> ApiData {
    ApiData::from_str(include_str!("../../../../api.json")).expect("api.json parses")
}

fn read(dir: &Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).unwrap_or_else(|e| panic!("{name} was not written: {e}"))
}

#[test]
fn a_subset_run_without_a_group_writes_all_three_and_the_groups_come_in_a_fixed_order() {
    let run = SubsetRun::parse(&["--subset", "sync"]).expect("parses");
    assert_eq!(run, SubsetRun { name: "sync".into(), groups: vec!["c".into(), "rust".into(), "python".into()], out: None });

    let words = SubsetRun::parse(&["--only", "python,c", "--subset", "sync", "--out", "bindings"]).expect("parses");
    assert_eq!(words.groups, ["c", "python"]);
    assert_eq!(words.out, Some(PathBuf::from("bindings")));
    assert_eq!(SubsetRun::parse(&["--subset", "sync", "--only", "rust", "--only", "rust,c"]).expect("parses").groups, ["c", "rust"]);
}

#[test]
fn the_files_of_a_subset_go_below_subsets_and_its_name() {
    let run = SubsetRun::parse(&["--subset", "sync"]).expect("parses");
    assert_eq!(run.dir(Path::new("/repo")), PathBuf::from("/repo/target/codegen/subsets/sync"));
    let out = SubsetRun::parse(&["--subset", "sync", "--out", "/elsewhere"]).expect("parses");
    assert_eq!(out.dir(Path::new("/repo")), PathBuf::from("/elsewhere/subsets/sync"));
}

#[test]
fn a_relative_out_folder_is_relative_to_the_folder_the_tool_was_started_in() {
    let mut run = SubsetRun::parse(&["--subset", "sync", "--out", "subset-out/codegen"]).expect("parses");
    run.out_relative_to(Path::new("/work/azul"));
    assert_eq!(run.out, Some(PathBuf::from("/work/azul/subset-out/codegen")));
    let mut absolute = SubsetRun::parse(&["--subset", "sync", "--out", "/elsewhere"]).expect("parses");
    absolute.out_relative_to(Path::new("/work/azul"));
    assert_eq!(absolute.out, Some(PathBuf::from("/elsewhere")));
    let mut none = SubsetRun::parse(&["--subset", "sync"]).expect("parses");
    none.out_relative_to(Path::new("/work/azul"));
    assert_eq!(none.out, None, "without --out the folder is below the project root");
}

#[test]
fn a_wrong_subset_argument_is_refused_with_the_sentence_that_says_what_is_wrong() {
    let cases: [(&[&str], &str); 7] = [
        (&["--only", "c"], "--subset needs the name"),
        (&["--subset"], "--subset needs the name"),
        (&["--subset", "--only", "c"], "--subset needs the name"),
        (&["--subset", "sync", "--only", "java"], "not `java`"),
        (&["--subset", "sync", "--only"], "--only needs a group"),
        (&["--subset", "sync", "--out"], "--out needs a folder"),
        (&["--subset", "sync", "all"], "does not know `all`"),
    ];
    for (args, needle) in cases {
        let message = SubsetRun::parse(args).expect_err("the arguments are wrong");
        assert!(message.contains(needle), "{args:?} gave `{message}`, which does not say `{needle}`");
    }
}

#[test]
fn the_main_library_keeps_its_names_and_a_subset_config_changes_only_the_library() {
    let main = CodegenConfig::c_header();
    assert_eq!(main.library_stem(), "azul");
    assert_eq!(CodegenConfig::dll_internal().library_stem(), "azul", "a config that links no library names the main one");
    let sub = CodegenConfig::c_header().for_library("azlin_sync");
    assert_eq!(sub.library_stem(), "azlin_sync");
    assert_eq!(sub.type_prefix, "Az", "the C symbols keep their prefix");
    assert_eq!(PythonConfig::python_extension().module, "azul");

    let ir = build_ir_from_api(&api()).expect("the IR builds");
    let header = CodeGenerator::generate(&ir, &main).expect("the main header generates");
    for line in ["#ifndef AZUL_H", "#define AZUL_H", "#endif /* AZUL_H */", "#ifdef AZUL_EXPORTS"] {
        assert!(header.contains(line), "azul.h lost `{line}`");
    }
}

#[test]
fn the_sync_subset_is_written_under_its_library_name_and_leaves_the_gui_out() {
    let api = api();
    let root = tempfile::tempdir().expect("a temporary folder");
    let out = root.path().join("out");
    let run = SubsetRun { name: "sync".into(), groups: GROUPS.iter().map(|g| (*g).to_string()).collect(), out: Some(out.clone()) };
    generate_subset(&api, root.path(), &run).expect("the subset generates");
    let dir = run.dir(root.path());
    assert_eq!(dir, out.join("subsets").join("sync"));

    let ir = build_ir_from_api(&api).expect("the IR builds");
    let version = api.get_latest_version_str().expect("a version");
    let spec = api.get_version(version).expect("the version").subsets.get("sync").expect("the subset sync").clone();
    let subset = subset_ir(&ir, "sync", &spec).expect("the subset cuts");
    let hash = hex_literal(subset.abi_hash);

    // the C header: its own guard, the same Az symbols, the hash of the subset, and no GUI
    let header = read(&dir, "azlin_sync.h");
    for line in ["#ifndef AZLIN_SYNC_H", "#define AZLIN_SYNC_H", "#endif /* AZLIN_SYNC_H */", "#ifdef AZLIN_SYNC_EXPORTS"] {
        assert!(header.contains(line), "azlin_sync.h lacks `{line}`");
    }
    assert!(!header.contains("#ifndef AZUL_H") && !header.contains("AZUL_EXPORTS"), "no guard of the main library is left");
    assert!(header.contains("AzSyncFolder_syncNow"), "the functions of the module storage are declared");
    assert!(header.contains("AzString_delete"), "the base types keep their functions");
    assert!(header.contains(&hash), "the header carries the hash of the subset ({hash})");
    for gui in ["AzDom_new", "AzResumeCallback", "AzCallbackInfo", "AzWindowCreateOptions"] {
        assert!(!header.contains(gui), "{gui} must not be in the header of the subset");
    }

    // the Rust files: the bodies that named azul_dll:: name the subset crate, and no import names a GUI crate
    let internal = read(&dir, "dll_api_internal.rs");
    assert!(!internal.contains("azul_dll::"), "azul_dll:: is replaced by crate::");
    assert!(!internal.contains("azul_layout::"), "no GUI crate in the subset's Rust file");
    assert!(internal.contains("crate::unified::storage::"), "the host seams are the subset crate's own module");
    assert!(internal.contains(&hash), "the Rust file carries the same hash");
    assert!(internal.contains("AzSyncFolder_syncNow"));
    let external = read(&dir, "dll_api_external.rs");
    assert!(external.contains("fn AzSyncFolder_syncNow"), "the dynamic binding declares the subset's functions");
    assert!(!external.contains("AzDom_new"));
    let public = read(&dir, "azlin_sync.rs");
    assert!(public.contains("SyncFolder"), "the public Rust API has the classes of the module");

    // the Python extension: PyInit_azlin_sync, and no class says it is in the module azul
    let python = read(&dir, "python_api.rs");
    assert!(python.contains("generates PyInit_azlin_sync"));
    assert!(python.contains("pub fn azlin_sync(py: Python<'_>"));
    assert!(python.contains("module = \"azlin_sync\""));
    assert!(!python.contains("module = \"azul\""), "no class names the main module");
    assert!(!python.contains("pub fn azul("));

    let manifest: serde_json::Value = serde_json::from_str(&read(&dir, "subset.json")).expect("subset.json is JSON");
    assert_eq!(manifest["name"], "sync");
    assert_eq!(manifest["library"], "azlin_sync");
    assert_eq!(manifest["abi_hash"], hash.as_str());
    assert_eq!(manifest["own_types"], subset.own_types.len());
}

#[test]
fn the_header_of_the_subset_compiles_as_c() {
    let api = api();
    let root = tempfile::tempdir().expect("a temporary folder");
    let run = SubsetRun { name: "sync".into(), groups: vec!["c".into()], out: Some(root.path().join("out")) };
    generate_subset(&api, root.path(), &run).expect("the subset generates");
    let dir = run.dir(root.path());
    std::fs::write(
        dir.join("use_it.c"),
        "#include \"azlin_sync.h\"\nint main(void) { AzString s; (void)s; return 0; }\n",
    )
    .expect("the C file is written");
    let compile = |standard: &str| Command::new("cc").args(["-fsyntax-only", standard, "-I"]).arg(&dir).arg(dir.join("use_it.c")).output();
    let Ok(first) = compile("-std=c11") else {
        eprintln!("no C compiler in PATH: the header of the subset was not compiled");
        return;
    };
    assert!(first.status.success(), "azlin_sync.h does not compile as C11:\n{}", String::from_utf8_lossy(&first.stderr));
}

#[test]
fn every_function_the_header_of_the_subset_declares_is_declared_the_same_way_in_the_main_header() {
    let api = api();
    let ir = build_ir_from_api(&api).expect("the IR builds");
    let main = CodeGenerator::generate(&ir, &CodegenConfig::c_header()).expect("the main header generates");
    let in_main: BTreeSet<&str> = main.lines().map(str::trim_start).filter(|l| l.starts_with("extern DLLIMPORT ")).collect();
    let version = api.get_latest_version_str().expect("a version");
    let spec = api.get_version(version).expect("the version").subsets.get("sync").expect("the subset sync").clone();
    let subset = subset_ir(&ir, "sync", &spec).expect("the subset cuts");
    let header = CodeGenerator::generate(&subset.ir, &CodegenConfig::c_header().for_library("azlin_sync")).expect("the subset header generates");
    let declared: Vec<&str> = header.lines().map(str::trim_start).filter(|l| l.starts_with("extern DLLIMPORT ")).collect();
    assert!(declared.len() >= subset.ir.functions.len(), "{} declarations for {} functions", declared.len(), subset.ir.functions.len());
    for line in declared {
        assert!(in_main.contains(line), "the subset declares `{line}`, the main header does not");
    }
}

#[test]
fn an_unknown_subset_is_refused_with_the_names_api_json_has() {
    let root = tempfile::tempdir().expect("a temporary folder");
    let out = root.path().to_string_lossy().into_owned();
    let run = SubsetRun::parse(&["--subset", "nonesuch", "--out", out.as_str()]).expect("parses");
    let message = generate_subset(&api(), root.path(), &run).expect_err("there is no such subset").to_string();
    assert!(message.contains("no subset `nonesuch`") && message.contains("sync"), "{message}");
    assert!(!root.path().join("subsets").exists(), "nothing was written");
}
