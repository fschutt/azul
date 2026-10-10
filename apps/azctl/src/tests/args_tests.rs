//! No azul types here: the switches and the azctl lookup, tested without a window or a disk.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use super::*;

/// A file system holding exactly `present`.
fn files(present: Vec<PathBuf>) -> impl Fn(&Path) -> bool {
    move |p: &Path| present.iter().any(|f| f.as_path() == p)
}

fn p(s: &str) -> PathBuf {
    PathBuf::from(s)
}

#[test]
fn the_apps_own_switches_are_taken_out_and_the_rest_left_to_the_kit() {
    let a = parse(["--azctl", "/opt/azctl", "--env", "live", "--size", "900x600"]).expect("valid");
    assert_eq!(a.azctl, Some(p("/opt/azctl")));
    assert_eq!(a.env.as_deref(), Some("live"));
    assert_eq!(a.kit.size, Some((900.0, 600.0)));
    assert!(!a.help);
    let b = parse(["--azctl=/x/azctl", "--env=dev", "--screen", "logs"]).expect("valid");
    assert_eq!(b.azctl, Some(p("/x/azctl")));
    assert_eq!(b.env.as_deref(), Some("dev"));
    assert_eq!(b.kit.screen.as_deref(), Some("logs"));
    assert!(parse(["--env", "prod"]).is_err(), "only dev, trial and live");
    assert!(parse(["--azctl"]).is_err(), "--azctl needs a path");
    assert!(parse(["--azctl="]).is_err(), "--azctl needs a path");
    assert!(parse(["--bogus"]).is_err());
    assert!(parse(["-h"]).expect("help").help);
    assert!(parse(Vec::<String>::new()).expect("valid").env.is_none());
    assert!(usage().contains("--azctl") && usage().contains("--env") && usage().contains("--size"));
}

#[test]
fn the_flag_wins_then_azctl_bin_then_path_then_the_repository_build() {
    let on_path = Path::new("/usr/local/bin").join(AZCTL_NAME);
    let debug = Path::new("/w/azul-apps/iso/target/debug").join(AZCTL_NAME);
    let release = Path::new("/w/azul-apps/iso/target/release").join(AZCTL_NAME);
    let disk = files(vec![
        p("/w/azul-apps/iso/PLAN.md"),
        debug.clone(),
        on_path.clone(),
    ]);
    let path_var = OsString::from("/usr/bin:/usr/local/bin");
    let exe = Path::new("/w/azul-apps/target/release/AzCtl");
    let all = LookupInputs {
        flag: Some(Path::new("/opt/azctl")),
        env_var: Some("/env/azctl"),
        setting: None,
        path_var: Some(path_var.as_os_str()),
        exe: Some(exe),
        cwd: Some(Path::new("/home/me")),
    };
    let l = find_azctl(&all, &disk);
    assert_eq!((l.path, l.rule), (Some(p("/opt/azctl")), Rule::Flag), "the flag, even unchecked");

    let l = find_azctl(&LookupInputs { flag: None, ..all }, &disk);
    assert_eq!((l.path, l.rule), (Some(p("/env/azctl")), Rule::EnvVar));

    let l = find_azctl(
        &LookupInputs {
            flag: None,
            env_var: Some("  "),
            ..all
        },
        &disk,
    );
    assert_eq!((l.path, l.rule), (Some(on_path.clone()), Rule::Path), "a blank variable is unset");

    let l = find_azctl(
        &LookupInputs {
            flag: None,
            env_var: None,
            path_var: None,
            ..all
        },
        &disk,
    );
    assert_eq!((l.path.clone(), l.rule), (Some(debug.clone()), Rule::Repo));
    assert!(l.tried.contains(&release), "release is tried before debug: {:?}", l.tried);

    let none = find_azctl(
        &LookupInputs {
            flag: None,
            env_var: None,
            setting: None,
            path_var: None,
            exe: Some(Path::new("/elsewhere/AzCtl")),
            cwd: Some(Path::new("/tmp")),
        },
        &disk,
    );
    assert_eq!((none.path, none.rule), (None, Rule::None));
    assert!(!Rule::None.describe().is_empty() && Rule::Repo.describe() != Rule::Path.describe());
}

#[test]
fn the_repository_is_found_from_the_current_folder_too() {
    let debug = Path::new("/src/azul-apps/iso/target/debug").join(AZCTL_NAME);
    let disk = files(vec![p("/src/azul-apps/iso/PLAN.md"), debug.clone()]);
    let l = find_azctl(
        &LookupInputs {
            exe: Some(Path::new("/Applications/AzCtl")),
            cwd: Some(Path::new("/src/azul-apps/apps/azctl")),
            ..LookupInputs::default()
        },
        &disk,
    );
    assert_eq!((l.path, l.rule), (Some(debug), Rule::Repo));
}

#[test]
fn the_repository_is_the_folder_holding_iso_plan_md() {
    let disk = files(vec![p("/w/azul-apps/iso/PLAN.md")]);
    assert_eq!(
        repo_root(Path::new("/w/azul-apps/target/release/AzCtl"), &disk),
        Some(p("/w/azul-apps"))
    );
    assert_eq!(repo_root(Path::new("/w/azul-apps"), &disk), Some(p("/w/azul-apps")));
    assert_eq!(repo_root(Path::new("/elsewhere/bin"), &disk), None);
}

/// A run that names no environment starts on dev, which touches nothing real: trial and live are
/// always chosen on purpose (--env, or the Settings page, remembered) - never taken from azctl's
/// own default, which is usually trial (the user's call, 2026-10-08).
#[test]
fn a_run_that_names_no_environment_starts_on_dev() {
    use crate::{initial_env, EnvSource};
    assert_eq!(initial_env(None, None), (Some(String::from("dev")), EnvSource::Fallback));
    assert_eq!(
        initial_env(None, Some(String::from("trial"))),
        (Some(String::from("trial")), EnvSource::Setting)
    );
    assert_eq!(
        initial_env(Some(String::from("live")), Some(String::from("trial"))),
        (Some(String::from("live")), EnvSource::Flag)
    );
}

#[test]
fn a_path_set_on_the_settings_page_then_one_beside_azctl_come_before_path() {
    let resources = Path::new("/Applications/AzCtl.app/Contents/Resources").join(AZCTL_NAME);
    let set = p("/opt/tools/azctl");
    let on_path = Path::new("/usr/local/bin").join(AZCTL_NAME);
    let disk = files(vec![resources.clone(), set.clone(), on_path.clone()]);
    let path_var = OsString::from("/usr/local/bin");
    let inputs = LookupInputs {
        setting: Some(set.as_path()),
        path_var: Some(path_var.as_os_str()),
        exe: Some(Path::new("/Applications/AzCtl.app/Contents/MacOS/AzCtl")),
        ..LookupInputs::default()
    };
    let l = find_azctl(&inputs, &disk);
    assert_eq!((l.path, l.rule), (Some(set.clone()), Rule::Setting));
    let l = find_azctl(&LookupInputs { setting: None, ..inputs }, &disk);
    assert_eq!(
        (l.path, l.rule),
        (Some(resources.clone()), Rule::Beside),
        "an app bundle keeps it in its Resources"
    );
    let gone = p("/opt/old/azctl");
    let l = find_azctl(&LookupInputs { setting: Some(gone.as_path()), ..inputs }, &disk);
    assert_eq!(l.rule, Rule::Beside, "a setting whose file is gone is skipped");
    assert!(l.tried.contains(&gone), "and said where it looked: {:?}", l.tried);
    let only_path = files(vec![on_path.clone()]);
    let l = find_azctl(&LookupInputs { setting: None, ..inputs }, &only_path);
    assert_eq!((l.path, l.rule), (Some(on_path), Rule::Path));
    assert!(l.tried.contains(&resources), "beside AzCtl was tried first");
}

/// On macOS and Windows a file name ignores case: `azctl` next to `AzCtl` is AzCtl itself, which
/// must never run as azctl.
#[test]
fn azctl_is_never_azctl_itself_beside_it() {
    let exe = Path::new("/w/azul-apps/target/release/AzCtl");
    let same_folder = Path::new("/w/azul-apps/target/release").join(AZCTL_NAME);
    let release = Path::new("/w/azul-apps/iso/target/release").join(AZCTL_NAME);
    // a case-blind disk: the folder "has" azctl, which is AzCtl
    let disk = files(vec![
        same_folder.clone(),
        release.clone(),
        p("/w/azul-apps/iso/PLAN.md"),
    ]);
    let l = find_azctl(
        &LookupInputs {
            exe: Some(exe),
            ..LookupInputs::default()
        },
        &disk,
    );
    assert_ne!(l.path.as_deref(), Some(same_folder.as_path()), "{:?}", l.tried);
    assert_eq!((l.path, l.rule), (Some(release), Rule::Repo));
}

#[test]
fn the_words_for_a_missing_azctl_name_no_shell_command() {
    let words = Rule::None.describe();
    assert!(words.contains("Settings page"), "{words}");
    assert!(!words.contains('`') && !words.contains("cargo") && !words.contains("AZCTL_BIN="));
}
