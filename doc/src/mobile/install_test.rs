//! What the install plans take from the network.

use std::path::PathBuf;

use super::*;
use crate::{mobile::plan::Action, settings::ToolSettings};

/// A computer with neither SDK nor Homebrew nor cargo-ndk: every step has to be done.
fn empty_computer() -> Toolchain {
    Toolchain {
        host_os: HostOs::Linux,
        host_abi: "x86_64",
        brew_prefix: None,
        java_home: None,
        android_home: PathBuf::from("/nowhere/android"),
        android_home_exists: false,
        rust_targets: Vec::new(),
        xcode_developer_dir: None,
        iphonesimulator_sdk: None,
        xcode_major: None,
        settings: ToolSettings::default(),
    }
}

/// Somebody publishes a new cargo-ndk, or a new version of a crate below it, with a build script
/// of theirs. A `cargo install` without a version or without `--locked` runs it the same hour.
#[test]
fn a_release_of_today_is_not_what_the_android_plan_installs() {
    let plan = android_plan(&empty_computer(), &Opts::default());
    let installs: Vec<Vec<String>> = plan
        .steps
        .into_iter()
        .filter_map(|step| match step.action {
            Action::Run(cmd) if cmd.program == "cargo" => Some(cmd.args),
            Action::Run(_) | Action::Satisfied(_) | Action::Manual { .. } | Action::Skipped(_) => {
                None
            }
        })
        .collect();
    assert_eq!(
        installs,
        [["install", "cargo-ndk", "--version", "4.1.2", "--locked"]]
    );
}
