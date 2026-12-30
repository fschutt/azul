use super::*;
use crate::{
    mesh::net::{keys::Identity, scratch},
    scratch::Scratch,
};

/// The two homes of a test, and what went over the "ssh" between them.
struct Two {
    owner: Home,
    server: Home,
    _held: (Scratch, Scratch),
}

fn two(name: &str) -> Two {
    let (a, b) = (scratch(&format!("{name}-owner")), scratch(&format!("{name}-server")));
    let homes = (Home::at(a.join("mesh")), Home::at(b.join("mesh")));
    Two { owner: homes.0, server: homes.1, _held: (a, b) }
}

fn ran(said: Result<Value, String>) -> Result<String, NoReach> {
    said.map(|value| format!("{value:#}\n")).map_err(NoReach::Ended)
}

/// azci on the server, with a listener on `port`.
fn there(server: &Home, port: u16) -> impl FnMut(&[&str], &str) -> Result<String, NoReach> + '_ {
    move |words, text| {
        assert!(!text.contains('\n'), "one line of text");
        match words {
            ["__join", "ask"] => ran(answer(server, text)),
            ["__join", "renew"] => ran(renew(server, text)),
            ["__join", "take"] => ran(take(server, text, &mut || Ok(port))),
            other => panic!("{other:?}"),
        }
    }
}

const AT: &str = "203.0.113.12";

#[test]
fn a_server_joins_and_a_second_time_changes_nothing_but_the_name() {
    let two = two("ssh-join");
    let mine = network::own_or_new(&two.owner, "main").unwrap();
    let brought = bring(&two.owner, "ci 1", Some(AT.parse().unwrap()), &mut there(&two.server, 7477)).unwrap();
    assert_eq!(brought, Brought { name: "ci-1".to_string(), network: "main".to_string(), listens: Listens::On(7477) });
    let theirs = network::summary(&two.server).unwrap().unwrap();
    assert_eq!((theirs.id.as_str(), theirs.this_name.as_str(), theirs.owner_here, theirs.machines), (mine.id.as_str(), "ci-1", false, 2));
    assert_eq!(client::hints_of(&two.owner, &theirs.this_id), vec![SocketAddr::new(AT.parse().unwrap(), 7477)]);
    assert!(!two.server.owner_key_file().exists(), "the owner key stays here");
    // the button is pressed again
    let again = bring(&two.owner, "ci 1", None, &mut there(&two.server, 7477)).unwrap();
    assert_eq!(again.name, "ci-1");
    assert_eq!(network::summary(&two.owner).unwrap().unwrap().machines, 2);
}

#[test]
fn a_server_that_was_taken_out_joins_again_with_new_keys_and_the_old_ones_stay_out() {
    let two = two("ssh-again");
    let _mine = network::own_or_new(&two.owner, "main").unwrap();
    let _first = bring(&two.owner, "ci", None, &mut there(&two.server, 7477)).unwrap();
    let old = keys::load_or_create(&two.server).unwrap().id();
    let Owned { network, owner, .. } = owned(&two.owner).unwrap();
    let _out = network.remove(&owner, "ci").unwrap();
    let again = bring(&two.owner, "ci", None, &mut there(&two.server, 7477)).unwrap();
    assert_eq!((again.name.as_str(), again.listens), ("ci", Listens::On(7477)));
    let new = keys::load_or_create(&two.server).unwrap().id();
    assert_ne!(new, old);
    let Owned { network, view, .. } = owned(&two.owner).unwrap();
    assert!(network.is_removed(&old).unwrap() && !network.is_removed(&new).unwrap());
    assert!(view.find(&old).is_none() && view.find(&new).is_some());
    assert_eq!(network::summary(&two.server).unwrap().unwrap().machines, 2);
}

#[test]
fn a_server_of_another_network_and_one_with_an_owner_key_make_no_new_keys() {
    let two = two("ssh-renew");
    let _mine = network::own_or_new(&two.owner, "main").unwrap();
    let Owned { view, .. } = owned(&two.owner).unwrap();
    let me = keys::load_or_create(&two.owner).unwrap();
    let text = Question::new(&view, me.id(), me.dial(), "ci").unwrap().text();
    let own = network::own_or_new(&two.server, "lab").unwrap();
    let theirs = keys::load_or_create(&two.server).unwrap().id();
    assert_eq!(renew(&two.server, &text).unwrap()["in"], "lab");
    // the owner of the very network that asks
    assert!(renew(&two.owner, &text).is_err());
    assert_eq!((keys::load_or_create(&two.server).unwrap().id(), network::summary(&two.server).unwrap().unwrap().id), (theirs, own.id));
    assert_eq!(keys::load_or_create(&two.owner).unwrap().id(), me.id());
}

#[test]
fn what_the_owner_approves_later_reaches_the_server_the_same_way() {
    let two = two("ssh-hand");
    let _mine = network::own_or_new(&two.owner, "main").unwrap();
    let _brought = bring(&two.owner, "ci", None, &mut there(&two.server, 7477)).unwrap();
    assert!(rights::load(&two.server).unwrap().is_none(), "joining approves nothing");
    let owner = keys::load_owner(&two.owner).unwrap().unwrap();
    let signed = rights::commit(&two.owner, &owner, rights::Part::Repositories, |_| Ok(())).unwrap();
    let _handed = hand(&two.owner, "ci", None, &mut there(&two.server, 7477)).unwrap();
    assert_eq!(rights::load(&two.server).unwrap().unwrap().record, signed.record);
}

#[test]
fn an_answer_to_another_question_or_with_other_keys_is_refused_and_nobody_is_added() {
    let two = two("ssh-forged");
    let _mine = network::own_or_new(&two.owner, "main").unwrap();
    let old = {
        let mut kept = String::new();
        let _stopped = bring(&two.owner, "ci", None, &mut |_, text| {
            kept = ran(answer(&two.server, text))?;
            Err(NoReach::Lost("cut".to_string()))
        });
        kept
    };
    let replayed = bring(&two.owner, "ci", None, &mut |_, _| Ok(old.clone()));
    assert_eq!(replayed, Err(NotJoined::Refused("the machine answered another question".to_string())));
    let other = Identity::generate().unwrap();
    let swapped = bring(&two.owner, "ci", None, &mut |_, text| {
        let mut said = answer(&two.server, text).unwrap();
        said["ask"]["keys"] = json!(other.keys_hex());
        ran(Ok(said))
    });
    assert!(matches!(swapped, Err(NotJoined::Refused(_))), "{swapped:?}");
    assert_eq!(network::summary(&two.owner).unwrap().unwrap().machines, 1);
}

#[test]
fn a_server_in_another_network_stays_there_and_takes_no_list_of_a_stranger() {
    let two = two("ssh-other");
    let _mine = network::own_or_new(&two.owner, "main").unwrap();
    let own = network::own_or_new(&two.server, "lab").unwrap();
    assert_eq!(bring(&two.owner, "ci", None, &mut there(&two.server, 7477)), Err(NotJoined::InAnother("lab".to_string())));
    // and one that is told to take a list all the same
    let Owned { network, view, .. } = owned(&two.owner).unwrap();
    let me = keys::load_or_create(&two.owner).unwrap();
    let member = view.members[0].clone();
    assert!(give(&two.owner, &network, &view, &me, &member, None, &mut there(&two.server, 7477)).is_err());
    assert_eq!(network::summary(&two.server).unwrap().unwrap().id, own.id);
}

#[test]
fn a_list_without_this_machine_or_with_another_owner_is_not_taken() {
    let two = two("ssh-list");
    let _mine = network::own_or_new(&two.owner, "main").unwrap();
    let Owned { network, view, .. } = owned(&two.owner).unwrap();
    let me = keys::load_or_create(&two.owner).unwrap();
    let mut sent = String::new();
    let alone = give(&two.owner, &network, &view, &me, &view.members[0].clone(), None, &mut |_, text| {
        sent = text.to_string();
        ran(take(&two.server, text, &mut || Ok(7477)))
    });
    assert_eq!(alone, Err(NotJoined::Listed("the list of members does not have this machine with its keys".to_string())));
    let mut value: Value = serde_json::from_str(&sent).unwrap();
    value["owner"] = json!(Identity::generate().unwrap().keys_hex());
    assert!(take(&two.server, &value.to_string(), &mut || Ok(7477)).is_err());
    assert!(network::summary(&two.server).unwrap().is_none());
}

#[test]
fn a_machine_whose_listener_does_not_start_is_in_the_network_and_says_so() {
    let two = two("ssh-listen");
    let _mine = network::own_or_new(&two.owner, "main").unwrap();
    let brought = bring(&two.owner, "ci", None, &mut |words, text| match words {
        ["__join", "ask"] => ran(answer(&two.server, text)),
        _ => ran(take(&two.server, text, &mut || Err("no systemd".to_string()))),
    });
    assert_eq!(brought.unwrap().listens, Listens::Not("no systemd".to_string()));
}

#[test]
fn without_a_network_or_its_owner_key_no_machine_is_asked() {
    let two = two("ssh-none");
    let mut asked = |_: &[&str], _: &str| -> Result<String, NoReach> { panic!("asked") };
    assert!(matches!(bring(&two.owner, "ci", None, &mut asked), Err(NotJoined::NoNetwork(_))));
    let _mine = network::own_or_new(&two.owner, "main").unwrap();
    std::fs::rename(two.owner.owner_key_file(), two.owner.dir.join("away")).unwrap();
    assert!(matches!(bring(&two.owner, "ci", None, &mut asked), Err(NotJoined::NotOwner { .. })));
}

#[cfg(unix)]
#[test]
fn a_machine_that_says_no_end_or_nothing_at_all_is_let_go() {
    let child = |words: &[&str], patience: u64| talk(std::process::Command::new(azul_testroom::child()).args(words), "one line", Duration::from_secs(patience)).unwrap();
    let (status, out, err) = child(&["copy", "err", "no", "code", "3"], 30);
    assert_eq!((status.code(), out.as_str(), err.as_str()), (Some(3), "one line", "no\n"));
    assert_eq!(child(&["wait", "60000"], 1).0.code(), None);
    let (_, out, _) = child(&["fill", "1000000000000"], 30);
    assert_eq!(out.len() as u64, MAX_TEXT);
}
