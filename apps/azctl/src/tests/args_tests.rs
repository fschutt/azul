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
