//! No azul types here: the switches, tested without a window.

use super::*;

#[test]
fn the_apps_own_switches_are_taken_out_and_the_rest_left_to_the_kit() {
    let a = parse(["--env", "live", "--size", "900x600"]).expect("valid");
    assert_eq!(a.env.as_deref(), Some("live"));
    assert_eq!(a.kit.size, Some((900.0, 600.0)));
    assert!(!a.help);
    let b = parse(["--env=dev", "--screen", "logs"]).expect("valid");
    assert_eq!(b.env.as_deref(), Some("dev"));
    assert_eq!(b.kit.screen.as_deref(), Some("logs"));
    // any environment azctl's configuration names, but no word that is not a name
    assert_eq!(parse(["--env", "staging"]).expect("a name").env.as_deref(), Some("staging"));
    assert!(parse(["--env", "two words"]).is_err());
    assert!(parse(["--env", ""]).is_err());
    assert!(parse(["--bogus"]).is_err());
    assert!(parse(["-h"]).expect("help").help);
    assert!(parse(Vec::<String>::new()).expect("valid").env.is_none());
    assert!(usage().contains("--env") && usage().contains("--size"));
}

/// AzCtl links azctl: there is no binary to name, so the switch that named one is gone.
#[test]
fn there_is_no_switch_for_an_azctl_binary() {
    assert!(parse(["--azctl", "/opt/azctl"]).is_err(), "--azctl is not a switch any more");
    assert!(parse(["--azctl=/opt/azctl"]).is_err());
    let text = usage();
    assert!(!text.contains("--azctl"), "{text}");
    assert!(!text.contains("AZCTL_BIN"), "{text}");
    assert!(!text.contains("iso/target"), "{text}");
}

/// `AzCtl --cli <azctl arguments>` runs one azctl command without a window: how the commands
/// AzCtl runs start azctl again (the local environment's servers, the scheduled jobs).
#[test]
fn the_cli_switch_hands_the_rest_to_azctl() {
    let argv = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<String>>();
    assert_eq!(
        cli_args(&argv(&["AzCtl", "--cli", "lb", "--listen", "127.0.0.1:9000"])),
        Some(argv(&["lb", "--listen", "127.0.0.1:9000"]))
    );
    assert_eq!(cli_args(&argv(&["AzCtl", "--cli"])), Some(Vec::new()));
    assert_eq!(cli_args(&argv(&["AzCtl", "--size", "900x600"])), None);
    // only the first argument: a window's switches never turn into a command
    assert_eq!(cli_args(&argv(&["AzCtl", "--env", "dev", "--cli"])), None);
    assert_eq!(cli_args(&argv(&["AzCtl"])), None);
}

/// `AzCtl <command> <azctl arguments>` runs one azctl command without a window, with no `--cli`:
/// AzCtl is the window and the command line in one program (the user's call, 2026-12-08). A first
/// argument that starts with a dash still never turns into a command.
#[test]
fn a_first_argument_that_is_a_word_is_the_command() {
    let argv = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<String>>();
    assert_eq!(cli_args(&argv(&["AzCtl", "disks"])), Some(argv(&["disks"])));
    assert_eq!(
        cli_args(&argv(&["AzCtl", "dev", "up", "--processes"])),
        Some(argv(&["dev", "up", "--processes"]))
    );
    assert_eq!(cli_args(&argv(&["AzCtl", "--cli", "disks"])), Some(argv(&["disks"])));
    assert_eq!(cli_args(&argv(&["AzCtl", "--env", "dev", "disks"])), None);
    assert_eq!(cli_args(&argv(&["AzCtl", ""])), None);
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

/// The environment switch offers dev, trial and live, then every other environment azctl's
/// configuration names, each once.
#[test]
fn the_environments_to_choose_are_azctls_own_and_the_configurations() {
    assert_eq!(env_choices(None), ["dev", "trial", "live"]);
    let mut c = crate::model::ConfigDoc::default();
    for name in ["trial", "staging", "eu-west"] {
        c.envs.insert(name.to_string(), crate::model::EnvConfig::default());
    }
    assert_eq!(env_choices(Some(&c)), ["dev", "trial", "live", "eu-west", "staging"]);
    assert!(env_name_ok("eu-west") && !env_name_ok("a b") && !env_name_ok(""));
}
