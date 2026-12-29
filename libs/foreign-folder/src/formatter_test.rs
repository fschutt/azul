use azlin_run_program::Why;

use super::*;
use crate::hostile::{self, write, Bed};

fn job(tool: Tool, file: &Path, text: &str) -> Job {
    Job { tool, file: file.to_path_buf(), text: text.as_bytes().to_vec(), path: None, time: Duration::from_secs(60), most: 1 << 20 }
}

fn rust() -> Tool {
    Tool::Rust { edition: "2021".to_string() }
}

/// The text of a formatter that ended well. `None`: the program is not on this machine.
fn text_of(job: Job) -> Option<String> {
    match formatted(job) {
        Err(NoRun::NotStarted(NotStarted { why: Why::NoSuchProgram, .. })) => None,
        Err(why) => panic!("{why}"),
        Ok(ran) => {
            assert!(ran.went_well(), "{:?}: {}", ran.end, ran.err.text());
            Some(ran.out.text().into_owned())
        }
    }
}

#[cfg(unix)]
#[test]
fn a_program_that_the_project_names_is_not_started() {
    let bed = Bed::new();
    let (file, marker) = hostile::rust_project(&bed);
    let has_rustup = std::process::Command::new("rustup").arg("--version").output().is_ok_and(|out| out.status.success());
    // the trap itself: rustfmt in the folder of the project
    let _ = std::process::Command::new("rustfmt").arg("--version").current_dir(file.parent().unwrap()).env_remove("RUSTUP_TOOLCHAIN").output();
    assert_eq!(marker.exists(), has_rustup);
    let _ = std::fs::remove_file(&marker);
    if let Some(text) = text_of(job(rust(), &file, "fn  main( ) {}\n")) {
        assert_eq!(text, "fn main() {}\n");
    }
    assert!(!marker.exists());
}

#[test]
fn the_layout_of_the_project_counts() {
    let bed = Bed::new();
    write(&bed.path(), "shop/rustfmt.toml", "tab_spaces = 2\n");
    write(&bed.path(), "shop/src/deep/a.rs", "");
    let Some(text) = text_of(job(rust(), &bed.path().join("shop/src/deep/a.rs"), "fn main() { a(); }")) else { return };
    assert_eq!(text, "fn main() {\n  a();\n}\n");
}

/// A file with `mod other;` makes rustfmt open `other.rs` beside it. The text comes through the input here, and what is beside the file stays unread.
#[test]
fn a_module_of_the_text_is_not_opened() {
    let bed = Bed::new();
    write(&bed.path(), "shop/other.rs", "fn  wrong( {");
    let Some(text) = text_of(job(rust(), &bed.path().join("shop/a.rs"), "mod   other;\n")) else { return };
    assert_eq!(text, "mod other;\n");
}

#[test]
fn a_formatter_that_is_not_there_is_an_answer() {
    let bed = Bed::new();
    let empty = bed.folder("empty");
    let job = Job { path: Some(empty.into_os_string()), ..job(Tool::Go, Path::new("/a.go"), "") };
    assert!(matches!(formatted(job), Err(NoRun::NotStarted(NotStarted { why: Why::NoSuchProgram, .. }))));
}

#[test]
fn only_whole_ways_are_searched_for_programs() {
    let path = std::env::join_paths(["bin", ".", ""]).unwrap();
    assert_eq!(whole(&path), None);
    #[cfg(unix)]
    assert_eq!(whole(std::ffi::OsStr::new("bin:/usr/bin::.:/bin")), Some("/usr/bin:/bin".into()));
}

#[test]
fn the_default_version_of_rustup_is_read() {
    let text = "default_toolchain = \"1.95.0-aarch64-apple-darwin\"\nprofile = \"minimal\"\nversion = \"12\"\n\n[overrides]\n\"/x\" = \"nightly\"\n";
    assert_eq!(default_in(text).as_deref(), Some("1.95.0-aarch64-apple-darwin"));
    for text in ["", "version = \"12\"\n[overrides]\ndefault_toolchain = \"x\"\n", "default_toolchain = \"\"", "default_toolchain = \"/x/y\"", "default_toolchain = \"a b\""] {
        assert_eq!(default_in(text), None, "{text:?}");
    }
}
