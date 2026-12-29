use std::path::Path;

use azul_testroom::Room;

use super::*;
use crate::variables::{looks, Looks};

#[test]
fn only_those_of_ours_that_a_list_names_are_taken() {
    // cargo sets both for each test
    let Env::Named(variables) = Env::ours(&[&["CARGO_PKG_NAME", "RUN_PROGRAM_IS_NOT_SET"]]) else { panic!("named") };
    assert_eq!(variables.iter().collect::<Vec<_>>(), [("CARGO_PKG_NAME".as_ref(), "azlin-run-program".as_ref())]);
    assert!(std::env::var_os("CARGO_PKG_VERSION").is_some());
}

#[test]
fn a_relative_folder_of_the_path_is_not_passed_on() {
    let whole = Room::new("env");
    let given = std::env::join_paths([Path::new("bin"), whole.path(), Path::new("")]).unwrap();
    assert_eq!(full_paths(&given).as_deref(), Some(whole.as_os_str()));
    // an empty PATH would mean the current folder again
    assert_eq!(full_paths("bin".as_ref()), None);
}

#[test]
fn no_list_names_a_secret() {
    // the socket of the agent is a path and signs, it does not give a key away; its other name is a guess of `looks`
    for name in [SYSTEM, DESKTOP, NETWORK, SSH, GIT].concat().into_iter().filter(|name| *name != "SSH_AUTH_SOCK") {
        assert_eq!(looks(name), Looks::Plain, "{name}");
    }
}
