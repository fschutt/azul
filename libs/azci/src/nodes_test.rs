use std::{fs, path::PathBuf};

use super::*;
use crate::scratch::{Held, Scratch};
use crate::job::{Job, Spec};

fn store(name: &str) -> Held<Store> {
    let root = Scratch::new(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-nodes-{name}-{}", std::process::id())));
    fs::create_dir_all(root.join("nodes")).unwrap();
    Held::new(Store { root: root.to_path_buf() }, root)
}

fn ssh_node(store: &Store, name: &str) {
    fs::write(store.root.join("nodes").join(name), format!("login=me@{name}\nport=22\nkey=/k\n")).unwrap();
}

fn forge_node(store: &Store, name: &str) {
    let dir = forge::folder(store).join(name);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("node"), "repo=a/b\n").unwrap();
}

fn members(names: &[&str]) -> Vec<String> {
    names.iter().map(ToString::to_string).collect()
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(ToString::to_string).collect()
}

#[test]
fn a_mesh_member_is_found_by_its_name() {
    let store = store("member");
    assert_eq!(resolve_in(&store, "box", Some("laptop"), &members(&["box", "laptop"])), Ok(Resolved::Mesh("box".to_string())));
}

#[test]
fn this_machine_is_here_or_its_own_name_and_never_dials_itself() {
    let store = store("here");
    ssh_node(&store, "vm");
    let list = members(&["box"]);
    assert_eq!(resolve_in(&store, "here", Some("laptop"), &list), Ok(Resolved::Here));
    assert_eq!(resolve_in(&store, "laptop", Some("laptop"), &list), Ok(Resolved::Here));
    // on the box the mesh lists the box itself: its own name is this machine, not a member to connect to
    assert_eq!(resolve_in(&store, "box", Some("box"), &list), Ok(Resolved::Here));
}

#[test]
fn each_kind_of_node_is_found_in_its_own_registry() {
    let store = store("kinds");
    ssh_node(&store, "vm");
    forge_node(&store, "gh");
    let list = members(&["box"]);
    assert!(matches!(resolve_in(&store, "vm", Some("laptop"), &list), Ok(Resolved::Ssh(node)) if node.login == "me@vm"));
    assert_eq!(resolve_in(&store, "gh", Some("laptop"), &list), Ok(Resolved::Forge("gh".to_string())));
}

#[test]
fn a_machine_added_over_ssh_and_in_the_mesh_is_one_node_with_two_ways() {
    let store = store("both");
    ssh_node(&store, "box");
    let found = resolve_in(&store, "box", Some("laptop"), &members(&["box"])).unwrap();
    assert!(matches!(found, Resolved::SshAndMesh(_)));
    // ssh has every verb, so it is the way without a word; --via mesh sends the job over the mesh
    assert!(matches!(pick("box", resolve_in(&store, "box", None, &members(&["box"])).unwrap(), None), Ok(Resolved::Ssh(_))));
    assert_eq!(pick("box", resolve_in(&store, "box", None, &members(&["box"])).unwrap(), Some(Via::Mesh)), Ok(Resolved::Mesh("box".to_string())));
    assert!(matches!(pick("box", resolve_in(&store, "box", None, &members(&["box"])).unwrap(), Some(Via::Ssh)), Ok(Resolved::Ssh(_))));
}

#[test]
fn via_must_fit_the_node() {
    let store = store("via");
    ssh_node(&store, "vm");
    let ssh = resolve_in(&store, "vm", None, &[]).unwrap();
    let why = pick("vm", ssh, Some(Via::Mesh)).unwrap_err();
    assert!(why.contains("is an ssh node") && why.contains("Next: azci join"), "{why}");
    let why = pick("box", Resolved::Mesh("box".to_string()), Some(Via::Ssh)).unwrap_err();
    assert!(why.contains("Next: azci install --ssh"), "{why}");
    assert!(pick("gh", Resolved::Forge("gh".to_string()), Some(Via::Ssh)).is_err());
    assert_eq!(pick("gh", Resolved::Forge("gh".to_string()), None), Ok(Resolved::Forge("gh".to_string())));
}

#[test]
fn an_unknown_name_lists_every_node_with_its_kind_and_a_next_line() {
    let store = store("unknown");
    ssh_node(&store, "vm");
    ssh_node(&store, "both");
    forge_node(&store, "gh");
    let why = resolve_in(&store, "ghost", Some("laptop"), &members(&["both", "pc"])).unwrap_err();
    assert!(why.starts_with("there is no node \"ghost\"; the nodes are: here (this machine), "), "{why}");
    for want in ["both (ssh, mesh)", "vm (ssh)", "pc (mesh)", "gh (forge)", "\nNext: azci list"] {
        assert!(why.contains(want), "{want}: {why}");
    }
}

#[test]
fn with_no_node_added_the_next_line_says_how_to_add_one() {
    let store = store("empty");
    let why = resolve_in(&store, "box", Some("laptop"), &[]).unwrap_err();
    assert!(why.contains("the nodes are: here (this machine)\nNext: azci install --ssh USER@HOST --key FILE"), "{why}");
    assert!(why.contains("azci join"), "{why}");
}

#[test]
fn a_node_file_that_is_damaged_says_so() {
    let store = store("damaged");
    fs::write(store.root.join("nodes").join("bad"), "port=x\n").unwrap();
    let why = resolve_in(&store, "bad", None, &[]).unwrap_err();
    assert!(why.contains("is damaged"), "{why}");
}

#[test]
fn a_name_that_could_leave_the_folder_is_not_a_node() {
    let store = store("escape");
    for bad in ["", "..", "a/b", "-x"] {
        let why = resolve_in(&store, bad, None, &[]).unwrap_err();
        assert!(why.starts_with("there is no node"), "{bad}: {why}");
    }
}

#[test]
fn via_is_taken_out_before_the_double_dash_only() {
    let (via, rest) = take_via(&words("run --via mesh --out d -- echo --via ssh")).unwrap();
    assert_eq!(via, Some(Via::Mesh));
    assert_eq!(rest, words("run --out d -- echo --via ssh"));
    assert_eq!(take_via(&words("run -- echo --via ssh")).unwrap(), (None, words("run -- echo --via ssh")));
    assert!(take_via(&words("run --via")).is_err());
    assert!(take_via(&words("run --via -- ls")).is_err(), "a flag at the double dash has no value");
    assert!(take_via(&words("run --via tcp")).unwrap_err().contains("ssh or mesh"));
}

/// A job of this machine that runs on `node` (or on no node when `node` is `None`).
fn job_on(store: &Store, node: Option<&str>) -> Job {
    let job = store.create(&Spec { command: "make".to_string(), ..Spec::default() }).unwrap();
    if let Some(node) = node {
        crate::remote::write(&job, &crate::remote::Record { node: node.to_string(), ..crate::remote::Record::default() }).unwrap();
    }
    job
}

#[test]
fn a_verb_with_the_code_of_a_job_on_a_mesh_member_is_the_verb_of_this_machine() {
    let store = store("member-jobs");
    let found = Resolved::Mesh("box".to_string());
    let on_box = job_on(&store, Some("box"));
    for verb in ["status", "wait", "watch", "logs", "files", "get", "cancel"] {
        assert_eq!(on_other(&store, &found, &words(&format!("{verb} {} -f", on_box.code)), &crate::secrets::Given::default()), Ok(None), "{verb} runs here, with the code");
    }
    // the code of a job on another member, or of a job of this machine, is no job on `box`
    let elsewhere = job_on(&store, Some("pc"));
    let why = on_other(&store, &found, &words(&format!("logs {}", elsewhere.code)), &crate::secrets::Given::default()).unwrap_err();
    assert!(why.contains("runs on pc, not on box") && why.contains(&format!("Next: azci logs {} --node pc", elsewhere.code)), "{why}");
    let here = job_on(&store, None);
    let why = on_other(&store, &found, &words(&format!("wait {}", here.code)), &crate::secrets::Given::default()).unwrap_err();
    assert!(why.contains("runs on this machine, not on box") && why.contains(&format!("Next: azci wait {}", here.code)), "{why}");
    let missing = Code::draw(&|_| false).unwrap();
    let why = on_other(&store, &found, &words(&format!("cancel {missing}")), &crate::secrets::Given::default()).unwrap_err();
    assert!(why.contains("there is no job"), "{why}");
}

#[test]
fn a_word_that_is_no_verb_of_a_member_says_what_works() {
    let store = store("member-verbs");
    for verb in ["metrics", "split", "install"] {
        let why = on_other(&store, &Resolved::Mesh("box".to_string()), &words(verb), &crate::secrets::Given::default()).unwrap_err();
        assert!(why.contains(&format!("`azci {verb} --node box`")) && why.contains("Next: azci run --node box -- "), "{why}");
    }
}

#[test]
fn a_forge_node_takes_its_own_run_verb() {
    let store = store("forge-verbs");
    forge_node(&store, "gh");
    let why = on_other(&store, &Resolved::Forge("gh".to_string()), &words("run -- ls"), &crate::secrets::Given::default()).unwrap_err();
    assert!(why.contains("Next: azci forge run gh REF RUNNER"), "{why}");
}

#[test]
fn the_nodes_are_listed_in_the_order_they_are_looked_up() {
    let store = store("order");
    ssh_node(&store, "b-vm");
    ssh_node(&store, "a-vm");
    forge_node(&store, "gh");
    let kinds: Vec<(String, Kind)> = known(&store, &members(&["z", "m"]));
    assert_eq!(
        kinds,
        [("here", Kind::Here), ("a-vm", Kind::Ssh), ("b-vm", Kind::Ssh), ("m", Kind::Mesh), ("z", Kind::Mesh), ("gh", Kind::Forge)].map(|(n, k)| (n.to_string(), k))
    );
}

#[test]
fn a_node_name_has_letters_digits_and_three_marks() {
    for name in ["box", "my-box.lan", "n_1"] {
        assert!(is_node_name(name), "{name}");
    }
    for name in ["", "a b", "box:abc", "user@host", &"n".repeat(MOST_NODE_NAME + 1)] {
        assert!(!is_node_name(name), "{name}");
    }
}

#[test]
fn any_is_the_word_for_the_choice_and_no_node() {
    let store = store("any");
    let why = resolve_in(&store, ANY, Some("laptop"), &members(&["any"])).unwrap_err();
    assert!(why.starts_with("--node any is for azci run"), "{why}");
}
