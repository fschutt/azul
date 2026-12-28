use super::*;
use crate::shell::{commands, Shell};

fn platform(os: Os, arch: Arch) -> Platform {
    Platform { os, arch, label: String::new() }
}

fn of(line: &str, env: Option<&str>, config: Option<&str>) -> Vec<Asked> {
    asked(&commands(line, Shell::Bash)[0], env, config, &platform(Os::Linux, Arch::X64))
}

fn name(text: &str) -> Asked {
    Asked::Named(text.to_string())
}

#[test]
fn the_words_of_a_command_come_before_its_variables_and_those_before_the_settings() {
    let (step, file) = (Some("from-step"), Some("from-file"));
    assert_eq!(of("cargo check --target a-b --target=c-d", step, file), [name("a-b"), name("c-d")]);
    assert_eq!(of("CARGO_BUILD_TARGET=own cargo check", step, file), [name("own")]);
    assert_eq!(of("cargo check", step, file), [name("from-step")]);
    assert_eq!(of("cargo check", None, file), [name("from-file")]);
    assert_eq!(of("cargo check", None, None), [Asked::Runner("x86_64-unknown-linux-gnu".to_string())]);
    // a word for the program of the test is none for cargo
    assert_eq!(of("cargo test -- --target x", None, None), [Asked::Runner("x86_64-unknown-linux-gnu".to_string())]);
    assert_eq!(of("cargo check --target $T", None, None), [Asked::InTheRun]);
    assert_eq!(of("cargo check --target", None, None), [Asked::InTheRun]);
}

#[test]
fn a_runner_has_the_name_that_rust_gives_it() {
    let on = |os, arch| asked(&commands("cargo check", Shell::Bash)[0], None, None, &platform(os, arch));
    let runner = |text: &str| vec![Asked::Runner(text.to_string())];
    assert_eq!(on(Os::Linux, Arch::Arm64), runner("aarch64-unknown-linux-gnu"));
    // no processor in the label: that of this machine, which the steps are told as well
    assert_eq!(on(Os::Linux, Arch::Unknown), runner(of_linux(crate::plan::this_arch()).unwrap()));
    assert_eq!(on(Os::Mac, Arch::Unknown), runner("aarch64-apple-darwin"));
    assert_eq!(on(Os::Windows, Arch::X64), runner("x86_64-pc-windows-msvc"));
    assert_eq!(on(Os::Unknown, Arch::Unknown), [Asked::InTheRun]);
}

#[test]
fn a_check_reads_the_code_of_the_runner_and_a_test_runs_as_webassembly() {
    let linux = "x86_64-unknown-linux-gnu".to_string();
    for asked in [Asked::Runner(linux.clone()), Asked::Named(linux.clone())] {
        assert_eq!(checked(Work::Checks, asked), Checked::AsAsked(linux.clone()));
    }
    assert_eq!(checked(Work::Builds, Asked::Runner(linux.clone())), Checked::Instead { asked: linux.clone(), got: "wasm32-wasip1" });
    // the documents of a plain `cargo doc` are those of the code for WebAssembly, and the result says so
    assert_eq!(checked(Work::Documents, Asked::Runner(linux.clone())), Checked::Instead { asked: linux.clone(), got: "wasm32-wasip1" });
    assert_eq!(checked(Work::Documents, Asked::Named(linux.clone())), Checked::AsAsked(linux.clone()));
    // a program for Linux has to be linked, and the guest has no linker for one
    assert_eq!(checked(Work::Builds, Asked::Named(linux.clone())), Checked::NotHere { asked: linux });
    for work in [Work::Checks, Work::Builds, Work::Documents] {
        assert_eq!(checked(work, name("aarch64-unknown-none")), Checked::NotHere { asked: "aarch64-unknown-none".to_string() });
        assert_eq!(checked(work, name("wasm32-unknown-unknown")), Checked::AsAsked("wasm32-unknown-unknown".to_string()));
        assert_eq!(checked(work, Asked::InTheRun), Checked::InTheRun);
    }
    assert_eq!((Work::of("clippy"), Work::of("test"), Work::of("doc"), Work::of("fmt")), (Some(Work::Checks), Some(Work::Builds), Some(Work::Documents), None));
}

#[test]
fn a_result_names_both_targets_when_they_differ() {
    let tested = checked(Work::Builds, Asked::Runner("x86_64-unknown-linux-gnu".to_string()));
    assert_eq!(tested.text().unwrap(), "Rust is built and tested for wasm32-wasip1, not for x86_64-unknown-linux-gnu");
    assert_eq!(tested.json(), serde_json::json!({"asked": "x86_64-unknown-linux-gnu", "checked": "wasm32-wasip1"}));
    assert_eq!(Checked::AsAsked("wasm32-wasip1".to_string()).text(), None);
}
