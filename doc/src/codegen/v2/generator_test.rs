//! `azul-doc codegen [all] [--only rust] [--out <dir>]`: the arguments, the rule for which folders a run may write into, and the Rust group
//! written alone into a folder of the caller's choosing: the three files an app type-checks against (11 MB of them) instead of 800 MB of every
//! language binding in each checkout, and nothing that was already in the folder replaced.

use std::fs;
use std::path::{Path, PathBuf};

use super::*;
use crate::api::ApiData;
use crate::codegen::v2::{build_ir_from_api, generate_all_v2_with, generate_dll_dynamic, generate_dll_internal, generate_reexports};

fn api() -> ApiData {
    ApiData::from_str(include_str!("../../../../api.json")).expect("api.json parses")
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("the folder is readable")
        .map(|entry| entry.expect("an entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn no_arguments_and_all_are_the_full_run_into_the_default_folder() {
    for args in [&[][..], &["all"][..]] {
        let options = CodegenOptions::parse(args).expect("the default run parses");
        assert_eq!(options, CodegenOptions::default());
        assert!(!options.rust_only);
        assert_eq!(options.dir(Path::new("/repo")), PathBuf::from("/repo/target/codegen"));
    }
}

#[test]
fn only_rust_and_out_are_read_in_either_order() {
    let one = CodegenOptions::parse(&["--only", "rust", "--out", "bindings"]).expect("parses");
    let other = CodegenOptions::parse(&["--out", "bindings", "--only", "rust"]).expect("parses");
    assert_eq!(one, other);
    assert!(one.rust_only);
    assert_eq!(one.dir(Path::new("/repo")), PathBuf::from("bindings"));

    let full = CodegenOptions::parse(&["all", "--out", "bindings"]).expect("parses");
    assert!(!full.rust_only);
    assert_eq!(full.out, Some(PathBuf::from("bindings")));
}

#[test]
fn only_rust_alone_is_the_rust_group_into_the_default_folder_and_all_may_stand_before_it() {
    let alone = CodegenOptions::parse(&["--only", "rust"]).expect("parses");
    assert_eq!(alone, CodegenOptions { out: None, rust_only: true, ..CodegenOptions::default() });
    assert_eq!(alone.dir(Path::new("/repo")), PathBuf::from("/repo/target/codegen"));

    // `all` is the command line's word for the default group: spelled out in front of a flag it changes nothing
    assert_eq!(CodegenOptions::parse(&["all", "--only", "rust"]).expect("parses"), alone);
    assert_eq!(CodegenOptions::parse(&["--only", "rust", "all"]).expect("parses"), alone);
    assert_eq!(CodegenOptions::parse(&["all", "all"]).expect("parses"), CodegenOptions::default());
}

#[test]
fn a_wrong_argument_is_refused_with_the_sentence_that_says_what_is_wrong() {
    let cases: [(&[&str], &str); 11] = [
        (&["c"], "does not know `c`"),
        (&["rust"], "does not know `rust`"),
        (&["--only"], "needs a group"),
        (&["--only", "java"], "not `java`"),
        (&["--out"], "needs a folder"),
        (&["--out", "--only", "rust"], "needs a folder"),
        (&["--out", ""], "needs a folder"),
        (&["--jobs"], "needs a number of threads"),
        (&["--jobs", "0"], "needs a number of threads"),
        (&["--jobs", "many"], "needs a number of threads"),
        (&["--force", "--now"], "does not know `--now`"),
    ];
    for (args, needle) in cases {
        let message = CodegenOptions::parse(args).expect_err("the arguments are wrong");
        assert!(message.contains(needle), "{args:?} gave `{message}`, which does not say `{needle}`");
    }
}

#[test]
fn a_full_run_takes_the_default_folder_or_a_missing_or_empty_one_and_refuses_any_other() {
    let root = tempfile::tempdir().expect("a temporary folder");
    let full_into = |dir: &Path| CodegenOptions { out: Some(dir.to_path_buf()), rust_only: false, ..CodegenOptions::default() };

    // the default folder is replaced, as it always was, whatever is in it
    let default = CodegenOptions::default();
    let target = default.dir(root.path());
    fs::create_dir_all(&target).expect("the default folder");
    fs::write(target.join("leftover.txt"), "x").expect("a leftover");
    assert!(default.check_folder(&target).is_ok());

    // a --out folder: missing and empty are fine, one with something in it is refused and the sentence names it and the way out
    let named = root.path().join("shared");
    assert!(full_into(&named).check_folder(&named).is_ok(), "a missing folder");
    fs::create_dir_all(&named).expect("the folder");
    assert!(full_into(&named).check_folder(&named).is_ok(), "an empty folder");
    fs::write(named.join("notes.txt"), "mine").expect("a file of the user's");
    let refusal = full_into(&named).check_folder(&named).expect_err("a folder with a file in it");
    assert!(refusal.contains(&named.display().to_string()), "the folder is named: {refusal}");
    assert!(refusal.contains("--only rust"), "the way out is named: {refusal}");

    // the Rust group only adds its own files, so it takes that folder too
    let rust = CodegenOptions { out: Some(named.clone()), rust_only: true, ..CodegenOptions::default() };
    assert!(rust.check_folder(&named).is_ok());
}

#[test]
fn a_full_run_into_a_folder_with_something_in_it_is_refused_before_anything_is_written() {
    let root = tempfile::tempdir().expect("a temporary folder");
    let named = root.path().join("mine");
    fs::create_dir_all(&named).expect("the folder");
    fs::write(named.join("notes.txt"), "mine").expect("a file of the user's");

    let options = CodegenOptions { out: Some(named.clone()), rust_only: false, ..CodegenOptions::default() };
    let error = generate_all_v2_with(&api(), root.path(), &options).expect_err("the folder is not empty");
    assert!(error.to_string().contains(&named.display().to_string()), "{error}");
    assert_eq!(names_in(&named), ["notes.txt"], "nothing was written into it, nothing was removed");
    assert_eq!(fs::read_to_string(named.join("notes.txt")).expect("the file"), "mine");
    assert!(!root.path().join("target").exists(), "and nothing went into the project's own target folder");
}

#[test]
fn only_rust_writes_the_three_files_and_their_input_into_the_named_folder_and_replaces_nothing() {
    let root = tempfile::tempdir().expect("a temporary folder");
    fs::write(root.path().join("api.json"), "{}").expect("the file that is listed as input");
    let out = root.path().join("shared");
    fs::create_dir_all(&out).expect("the folder");
    fs::write(out.join("keep.txt"), "kept").expect("a file that was there");

    let options = CodegenOptions { out: Some(out.clone()), rust_only: true, ..CodegenOptions::default() };
    let api = api();
    generate_all_v2_with(&api, root.path(), &options).expect("the Rust group generates");

    assert_eq!(names_in(&out), ["dll_api_external.rs", "dll_api_internal.rs", "inputs.json", "keep.txt", "reexports.rs"]);
    assert_eq!(fs::read_to_string(out.join("keep.txt")).expect("the file"), "kept");
    assert!(!root.path().join("target").exists(), "nothing went into the project's own target folder");

    // the files are what the full run writes: the same code the string generators give
    let ir = build_ir_from_api(&api).expect("the IR builds");
    let internal = fs::read_to_string(out.join("dll_api_internal.rs")).expect("the internal API");
    assert!(internal == generate_dll_internal(&api).expect("the internal API generates"));
    let external = fs::read_to_string(out.join("dll_api_external.rs")).expect("the external API");
    assert!(external == generate_dll_dynamic(&api).expect("the external API generates"));
    let reexports = fs::read_to_string(out.join("reexports.rs")).expect("the re-exports");
    assert!(reexports == generate_reexports(&ir).expect("the re-exports generate"));
}

#[test]
fn only_rust_into_the_default_folder_adds_its_files_and_leaves_the_other_bindings() {
    let root = tempfile::tempdir().expect("a temporary folder");
    let target = CodegenOptions::default().dir(root.path());
    fs::create_dir_all(&target).expect("the default folder");
    fs::write(target.join("azul.h"), "a header that a full run wrote").expect("another binding");

    let options = CodegenOptions { out: None, rust_only: true, ..CodegenOptions::default() };
    let ir = build_ir_from_api(&api()).expect("the IR builds");
    GenerationTargets::generate_all_with(&ir, root.path(), &options).expect("the Rust group generates");

    assert_eq!(names_in(&target), ["azul.h", "dll_api_external.rs", "dll_api_internal.rs", "reexports.rs"]);
    assert_eq!(fs::read_to_string(target.join("azul.h")).expect("the header"), "a header that a full run wrote");
}

#[test]
fn force_and_jobs_are_read_in_any_order_and_change_nothing_else() {
    let options = CodegenOptions::parse(&["--jobs", "4", "all", "--force", "--out", "bindings"]).expect("parses");
    assert!(options.force);
    assert_eq!(options.jobs, Some(4));
    assert_eq!(options.out, Some(PathBuf::from("bindings")));
    assert!(!options.rust_only);

    let plain = CodegenOptions::parse(&[]).expect("parses");
    assert!(!plain.force);
    assert_eq!(plain.jobs, None);
}

#[test]
fn a_full_run_takes_a_named_folder_that_holds_the_list_of_an_earlier_full_run() {
    let root = tempfile::tempdir().expect("a temporary folder");
    let named = root.path().join("shared");
    fs::create_dir_all(&named).expect("the folder");
    fs::write(named.join("azul.h"), "an earlier run wrote this").expect("an output");
    let options = CodegenOptions { out: Some(named.clone()), ..CodegenOptions::default() };
    assert!(options.check_folder(&named).is_err(), "a folder with a file and no list is not ours");

    fs::write(named.join(crate::codegen::v2::outputs::OUTPUTS_FILE), "{}").expect("the list");
    assert!(options.check_folder(&named).is_ok(), "the list of an earlier full run makes it ours");
}
