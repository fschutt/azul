use super::*;
use crate::scratch::{Held, Scratch};

/// A store of its own under the target folder.
fn store(name: &str) -> Held<Store> {
    let root = Scratch::new(std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/azci-tests")
        .join(format!("{name}-{}-{}", std::process::id(), crate::clock::now_ms())));
    Held::new(Store { root: root.to_path_buf() }, root)
}

fn put_node(store: &Store, name: &str, text: &str) {
    let nodes = store.root.join("nodes");
    std::fs::create_dir_all(&nodes).unwrap();
    std::fs::write(nodes.join(name), text).unwrap();
}

#[test]
fn the_old_words_say_the_new_ones() {
    let words = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(hint(&words(&["add", "me@box"])), Some("also: azci install --ssh USER@HOST --key FILE"));
    assert_eq!(hint(&words(&["ls"])), Some("also: azci list"));
    assert_eq!(hint(&words(&["requests"])), None);
    assert_eq!(hint(&[]), None);
}

#[test]
fn a_name_means_one_kind_of_machine() {
    assert_eq!(pick("pc", true, false, false, false), Ok("ssh"));
    assert_eq!(pick("pc", false, true, false, false), Ok("mesh"));
    assert!(pick("pc", true, true, false, false).is_err(), "both kinds need a word");
    assert_eq!(pick("pc", true, true, true, false), Ok("ssh"));
    assert_eq!(pick("pc", true, true, false, true), Ok("mesh"));
    assert!(pick("pc", true, false, false, true).is_err(), "--mesh on a name that is only an ssh machine");
    assert!(pick("pc", false, false, false, false).is_err());
    assert!(pick("pc", true, true, true, true).is_err());
}

#[test]
fn the_ssh_machines_are_listed_with_their_login() {
    let store = store("verbs-list");
    put_node(&store, "vm", "login=me@10.0.0.2\nport=5022\nkey=/home/me/key\n");
    put_node(&store, "broken", "port=1\n");
    let machines = ssh_machines(&store);
    assert_eq!(machines.len(), 2);
    let broken = &machines[0];
    assert_eq!((broken["name"].as_str(), broken["online"].as_bool()), (Some("broken"), Some(false)));
    let vm = &machines[1];
    assert_eq!(vm["kind"], "ssh");
    assert_eq!(vm["login"], "me@10.0.0.2");
    assert_eq!(vm["port"], 5022);
    assert!(vm["online"].is_null(), "an ssh machine is not asked");
    assert_eq!(vm["this_machine"], false);
}

#[test]
fn an_ssh_machine_is_forgotten_here_and_nowhere_else() {
    let store = store("verbs-forget");
    put_node(&store, "vm", "login=me@10.0.0.2\nport=22\nkey=/k\n");
    put_node(&store, "keep", "login=me@10.0.0.3\nport=22\nkey=/k\n");
    let status = store.root.join("node-status");
    std::fs::create_dir_all(&status).unwrap();
    std::fs::write(status.join("vm"), "1\tunreachable\n").unwrap();
    assert_eq!(forget_ssh(&store, "vm", true), Ok(0));
    assert_eq!(node::names(&store), vec!["keep".to_string()]);
    assert!(!status.join("vm").exists());
    assert!(forget_ssh(&store, "vm", true).is_err(), "it is gone");
}

#[test]
fn remove_needs_one_name_and_an_existing_machine() {
    let store = store("verbs-remove");
    put_node(&store, "vm", "login=me@10.0.0.2\nport=22\nkey=/k\n");
    let words = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert!(remove(&store, &words(&[])).is_err());
    assert!(remove(&store, &words(&["a", "b"])).is_err());
    assert!(remove(&store, &words(&["../vm"])).is_err(), "a path is no name");
    assert!(remove(&store, &words(&["nobody", "--ssh"])).is_err());
    assert_eq!(remove(&store, &words(&["vm", "--ssh"])), Ok(0));
    assert!(node::names(&store).is_empty());
}

#[test]
fn a_command_asked_for_json_answers_its_error_in_json_with_exit_code_one() {
    let store = store("verbs-json");
    let words = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(command(&store, "remove", &words(&["nobody", "--json"])), Ok(1));
    assert!(command(&store, "remove", &words(&["nobody"])).is_err(), "without --json the error is the program's");
}

#[test]
fn install_needs_its_target_after_ssh() {
    let store = store("verbs-install");
    let words = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert!(install(&store, &words(&["--ssh"])).is_err());
    assert_eq!(install(&store, &words(&["--ssh", "--json"])), Ok(1), "a value is missing, and the answer is JSON");
}
