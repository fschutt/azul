use std::{collections::BTreeMap, path::Path};

use super::*;

fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: BTreeMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    move |name| map.get(name).cloned()
}

fn here() -> std::path::PathBuf {
    std::path::absolute(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/azci-nodehome-test")).unwrap()
}

#[test]
fn with_azci_home_the_node_folder_is_below_it() {
    let home = here();
    let get = env(&[("AZCI_HOME", home.to_str().unwrap()), ("HOME", "/users/me")]);
    assert_eq!(node_dir_in(&get).unwrap(), home.join("node"));
}

#[test]
fn the_node_home_of_the_parent_wins_over_azci_home() {
    let home = here();
    let given = home.join("given");
    let get = env(&[("AZCI_NODE_HOME", given.to_str().unwrap()), ("AZCI_HOME", home.to_str().unwrap()), ("HOME", "/users/me")]);
    assert_eq!(node_dir_in(&get).unwrap(), given);
}

#[test]
fn without_azci_home_it_is_azlin_ci_in_the_folder_of_the_user() {
    let get = env(&[("HOME", "/users/me")]);
    assert_eq!(node_dir_in(&get).unwrap(), Path::new("/users/me").join(".azlin").join("ci"));
    // an empty variable is no variable
    let get = env(&[("AZCI_HOME", ""), ("AZCI_NODE_HOME", ""), ("HOME", "/users/me")]);
    assert_eq!(node_dir_in(&get).unwrap(), Path::new("/users/me").join(".azlin").join("ci"));
}

#[test]
fn a_missing_home_says_which_variable_to_set() {
    let why = node_dir_in(&env(&[])).unwrap_err();
    assert!(why.contains("HOME is not set") && why.contains("AZCI_HOME"), "{why}");
    assert!(node_dir_in(&env(&[("AZCI_HOME", "")])).is_err());
}

#[test]
fn a_relative_azci_home_is_made_absolute() {
    let dir = node_dir_in(&env(&[("AZCI_HOME", "state/azci")])).unwrap();
    assert!(dir.is_absolute() && dir.ends_with("state/azci/node"), "{}", dir.display());
}

#[test]
fn a_program_that_azci_starts_gets_the_node_folder_of_the_one_that_starts_it() {
    let pairs = pairs();
    assert!(pairs.iter().all(|(name, dir)| matches!(*name, "AZCI_NODE_HOME" | "WASMER_CACHE_DIR" | "WASMER_DIR") && dir.is_absolute()), "{pairs:?}");
    assert!(pairs.iter().any(|(name, _)| *name == "AZCI_NODE_HOME"));
}

/// With AZCI_HOME set, no file of the node is placed in the folder of the user: the key and members of the mesh, the tools
/// database with the scratch and apt folders next to it, the runs, the compile cache, the secrets.
#[test]
fn every_file_of_the_node_is_below_azci_home_when_it_is_set() {
    let home = here();
    let node = home.join("node");
    let get = env(&[("AZCI_HOME", home.to_str().unwrap()), ("HOME", "/users/me"), ("USERPROFILE", "/users/me")]);
    let cache = crate::replicate::cache_file_in(&get).unwrap();
    let places = vec![
        cache.clone(),
        cache.with_file_name("scratch"),
        cache.with_file_name("apt"),
        crate::metrics_flow::runs_root_in(&get).unwrap(),
        crate::rustc_cache::cache_dir_in(&get).unwrap(),
        crate::secrets::root_in(&get).unwrap(),
        crate::compiled::cache_dir(&get).unwrap(),
        crate::nodehome::wasmer_cache_in(&get).unwrap(),
        #[cfg(feature = "mesh")]
        crate::mesh::net::util::Home::dir_in(&get).unwrap(),
    ];
    for place in places {
        assert!(place.starts_with(&node), "{} is not below {}", place.display(), node.display());
        assert!(!place.to_string_lossy().contains(".azlin"), "{}", place.display());
    }
}

#[test]
fn the_cache_of_wasmer_moves_only_with_azci_home_and_only_when_wasmer_is_not_told_where() {
    let home = here();
    let given = |extra: &[(&str, &str)]| {
        let mut all = vec![("AZCI_HOME", home.to_str().unwrap()), ("HOME", "/users/me")];
        all.extend_from_slice(extra);
        wasmer_cache_in(&env(&all))
    };
    assert_eq!(given(&[]), Some(home.join("node").join("wasmer-cache")));
    assert_eq!(given(&[("WASMER_DIR", "/w")]), None);
    assert_eq!(given(&[("WASMER_CACHE_DIR", "/c")]), None);
    assert_eq!(wasmer_cache_in(&env(&[("HOME", "/users/me")])), None);
    // the program of Wasmer gets both folders below the node folder, and none when a variable of Wasmer decides
    let both = wasmer_env_in(&env(&[("AZCI_HOME", home.to_str().unwrap())]));
    assert_eq!(both, vec![("WASMER_CACHE_DIR", home.join("node").join("wasmer-cache")), ("WASMER_DIR", home.join("node").join("wasmer-dir"))]);
    assert!(wasmer_env_in(&env(&[("AZCI_HOME", home.to_str().unwrap()), ("WASMER_DIR", "/w")])).is_empty());
}

/// Seen on a server with the umask 002: AzWorkspace asked the engine what it can do, the engine made the node folder with mode 0775, and every
/// run after that was refused.
#[cfg(unix)]
#[test]
fn the_node_folder_is_there_for_one_user_before_wasmer_starts() {
    use std::os::unix::fs::PermissionsExt;
    let place = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-nodehome-ready-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&place);
    let dir = crate::scratch::Scratch::new(place);
    let home = dir.join("azci");
    let get = [("AZCI_HOME", home.to_str().unwrap())];
    assert_eq!(wasmer_env_ready_in(&env(&get)), wasmer_env_in(&env(&get)));
    let node = home.join("node");
    assert_eq!(std::fs::metadata(&node).unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(crate::private::check_root(&node), Ok(()));
    // Wasmer keeps its files in a place of its own: nothing is made
    let other = dir.join("other");
    assert!(wasmer_env_ready_in(&env(&[("AZCI_HOME", other.to_str().unwrap()), ("WASMER_DIR", "/w")])).is_empty());
    assert!(!other.exists());
}

#[test]
fn the_names_of_the_places_that_a_person_sets_still_win() {
    let home = here();
    let get = env(&[("AZCI_HOME", home.to_str().unwrap()), ("AZLIN_CI_RUNS", "/runs"), ("AZCI_CACHE_DIR", "/cache")]);
    assert_eq!(crate::metrics_flow::runs_root_in(&get).unwrap(), Path::new("/runs"));
    assert_eq!(crate::rustc_cache::cache_dir_in(&get).unwrap(), Path::new("/cache"));
}

#[test]
fn the_folder_above_the_default_node_folder_is_azlin_in_the_folder_of_the_user() {
    let get = env(&[("HOME", "/users/me")]);
    assert_eq!(default_parent_in(&get), Some(Path::new("/users/me").join(".azlin")));
    assert_eq!(default_parent_in(&env(&[])), None, "a missing home folder gives an empty answer");
}

#[test]
fn a_node_folder_that_a_variable_names_leaves_the_folder_above_it_to_its_owner() {
    let home = here();
    assert_eq!(default_parent_in(&env(&[("AZCI_HOME", home.to_str().unwrap()), ("HOME", "/users/me")])), None);
    assert_eq!(default_parent_in(&env(&[("AZCI_NODE_HOME", "/n/azci"), ("HOME", "/users/me")])), None);
    assert_eq!(default_parent_in(&env(&[("AZCI_HOME", ""), ("HOME", "/users/me")])), Some(Path::new("/users/me").join(".azlin")));
}

#[test]
fn the_home_folder_is_home_and_then_userprofile() {
    assert_eq!(home_folder_in(&env(&[("HOME", "/users/me")])), Some(std::path::PathBuf::from("/users/me")));
    assert_eq!(home_folder_in(&env(&[("USERPROFILE", "/users/you")])), Some(std::path::PathBuf::from("/users/you")));
    assert_eq!(home_folder_in(&env(&[("HOME", "/users/me"), ("USERPROFILE", "/users/you")])), Some(std::path::PathBuf::from("/users/me")));
}

#[test]
fn an_empty_home_variable_is_skipped_and_an_absent_one_answers_none() {
    assert_eq!(home_folder_in(&env(&[("HOME", ""), ("USERPROFILE", "/users/you")])), Some(std::path::PathBuf::from("/users/you")));
    assert_eq!(home_folder_in(&env(&[("HOME", "")])), None);
    assert_eq!(home_folder_in(&env(&[])), None);
}
