//! The account of a network is changed, against the authority of the tests. "RED when" names the fault that a test is there for.

use std::{
    cell::RefCell,
    sync::{Arc, Mutex},
};

use azul_crypto::rng::testing::SeqRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::ca::{ca, Ca, SharedCa};

const DIRECTORY: &str = "https://ca.test/directory";
const SCOPE: &str = "b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0";

/// The computer of the owner with an account of the network, an authority that may be away, and servers that may be off.
struct Bed {
    _dir: TempDir,
    home: Home,
    ca: Arc<Ca>,
    is_away: RefCell<bool>,
    off: RefCell<Vec<String>>,
    /// The thumbprint of the key of each server.
    keys: RefCell<Vec<(String, String)>>,
    /// The servers of the network.
    members: RefCell<Vec<String>>,
    rng: RefCell<SeqRng>,
}

fn bed() -> Bed {
    let dir = TempDir::new("azproxy-acme-change");
    let home = Home::new(dir.path());
    let mut rng = SeqRng::counting(1, 1 << 16);
    let (key, _) = acme::account_key(&home, SCOPE, DIRECTORY, &mut rng, false).unwrap();
    let authority = Arc::new(ca(&Arc::new(Mutex::new(Vec::new()))));
    authority.with(|state| state.account_public = Some(key.public_sec1().to_vec()));
    let members: Vec<String> = ["web1", "web2", "web3"].iter().map(ToString::to_string).collect();
    let keys = members.iter().map(|name| (name.clone(), acme::thumbprint(&key))).collect();
    Bed { _dir: dir, home, ca: authority, is_away: RefCell::new(false), off: RefCell::default(), keys: RefCell::new(keys), members: RefCell::new(members), rng: RefCell::new(rng) }
}

impl Bed {
    fn key(&self) -> Option<String> {
        let file = acme::account_file(&self.home, SCOPE, DIRECTORY).unwrap();
        file.exists().then(|| acme::thumbprint(&acme::read_key(&file, "the key").unwrap()))
    }

    fn begin(&self, staying: &[&str]) -> usize {
        self.changed(staying).len()
    }

    fn changed(&self, staying: &[&str]) -> Vec<Changed> {
        let staying: Vec<String> = staying.iter().map(ToString::to_string).collect();
        self.members.borrow_mut().clone_from(&staying);
        let gone = leaving_of(&self.home, SCOPE).ok().flatten().map(|leaving| leaving.servers).unwrap_or_default();
        begin(&self.home, SCOPE, &gone, &staying, &mut *self.rng.borrow_mut()).unwrap()
    }

    /// One try, with what it said and what it warned of.
    fn finish(&self) -> (Left, String, String) {
        let connect = |_: &str| if *self.is_away.borrow() { Err("nobody answers".to_string()) } else { Ok(Box::new(SharedCa(self.ca.clone())) as Box<dyn azul_storage::Transport>) };
        let give = |server: &str, _: &AccountName, pem: &str| {
            if self.off.borrow().iter().any(|off| off == server) {
                return Err(Failure::new(75, "off", "it is off"));
            }
            let mut keys = self.keys.borrow_mut();
            let new = acme::thumbprint(&acme::key_from_pem(pem, "the key").unwrap());
            match keys.iter_mut().find(|(name, _)| name == server) {
                Some((_, key)) => Ok(Had::Key(std::mem::replace(key, new))),
                None => {
                    keys.push((server.to_string(), new));
                    Ok(Had::None)
                }
            }
        };
        let whose = |_: &AccountName| Whose { name: "the network main".to_string(), servers: Ok(self.members.borrow().clone()) };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let left = finish(&self.home, &Ways { connect: &connect, sleep: &|_| {}, give: &give, whose: &whose }, &mut *self.rng.borrow_mut(), &mut out, &mut err).unwrap();
        (left, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
    }

    fn has(&self, server: &str) -> String {
        self.keys.borrow().iter().find(|(name, _)| name == server).unwrap().1.clone()
    }

    fn ended(&self) -> usize {
        self.ca.state.lock().unwrap().ended.len()
    }
}

/// RED when the server that was taken out can still order certificates for the websites of the network.
#[test]
fn a_change_gives_the_servers_that_stay_a_new_key_and_ends_the_old_account() {
    let bed = bed();
    let old = bed.key().unwrap();
    assert_eq!(bed.begin(&["web1", "web2"]), 1);
    let new = bed.key().unwrap();
    assert_ne!(new, old);
    let (left, out, err) = bed.finish();
    assert_eq!((left, err.as_str(), bed.ended()), (Left::Nothing, "", 1));
    assert!(out.contains("The old ACME account of the network main is ended") && out.contains("is on web1, web2\n"), "{out}");
    assert_eq!((bed.has("web1"), bed.has("web2"), bed.has("web3")), (new.clone(), new, old), "web3 was taken out");
    assert!(open(&bed.home).unwrap().is_empty());
    let kept = stems(&ended_dir(&bed.home), ".key").unwrap();
    assert!(kept.is_empty(), "a key that is good for nothing is not kept: {kept:?}");
    assert_eq!(bed.ca.problems(), Vec::<String>::new());
}

/// RED when one server that is off, or the authority, keeps the rest from being done, or when the rest is forgotten.
#[test]
fn what_does_not_answer_stays_open_and_is_done_later() {
    let bed = bed();
    bed.begin(&["web1", "web2"]);
    *bed.is_away.borrow_mut() = true;
    bed.off.borrow_mut().push("web2".to_string());
    let (left, out, err) = bed.finish();
    assert_eq!((left, bed.ended()), (Left::Something, 0));
    assert!(out.contains("is on web1\n") && err.contains("is not ended yet") && err.contains("web2 does not have the new ACME account") && err.contains("azproxy acme go-on"), "{out}{err}");
    let rests = open(&bed.home).unwrap();
    let [rest] = rests.as_slice() else { panic!("one account") };
    let line = rest.line("the network main");
    assert!(line.contains("can still use its key") && line.contains("web2 does not have the key of the new account"), "{line}");
    // The account is ended although web2 is off still: whoever has the old key orders nothing more.
    *bed.is_away.borrow_mut() = false;
    let (left, _, err) = bed.finish();
    assert_eq!((left, bed.ended()), (Left::Something, 1), "{err}");
    bed.off.borrow_mut().clear();
    let (left, _, err) = bed.finish();
    assert_eq!((left, err.as_str(), bed.has("web2")), (Left::Nothing, "", bed.key().unwrap()), "its old key is known as one of this computer");
}

/// The power went in the middle of [`begin`]. RED when the old key stays the one of the network, and is ended at the authority while the servers use it.
#[test]
fn a_change_that_was_cut_off_goes_on() {
    let bed = bed();
    let account = AccountName::of(SCOPE, DIRECTORY).unwrap();
    let old = read_key(&bed.home, &account).unwrap();
    write_waits(&bed.home, &account, &["web1".to_string()]).unwrap();
    keep_old(&bed.home, &account, &old).unwrap();
    let (left, ..) = bed.finish();
    assert_eq!((left, bed.ended(), bed.has("web1")), (Left::Nothing, 1, bed.key().unwrap()));
    assert_ne!(bed.key().unwrap(), acme::thumbprint(&old));
}

#[test]
fn without_a_server_that_stays_the_key_goes_and_a_second_removal_ends_the_second_key_too() {
    let bed = bed();
    bed.begin(&["web1"]);
    let second = bed.key().unwrap();
    assert_eq!(bed.begin(&[]), 1);
    assert_eq!(bed.key(), None);
    let rests = open(&bed.home).unwrap();
    assert!(matches!(rests.as_slice(), [rest] if rest.old.len() == 2 && rest.old.iter().any(|old| old.thumbprint == second) && rest.waits.is_empty()));
    let (left, out, err) = bed.finish();
    assert_eq!((left, out.lines().count(), err.lines().count()), (Left::Nothing, 1, 1), "{out}{err}");
    assert!(err.contains(&format!("no account with the old key of the network main ({second})")), "nobody ordered with it: {err}");
    assert_eq!(bed.begin(&["web1"]), 0, "there is no account that could be changed");
}

/// RED when the owner believes that every old key is good for nothing: the one that another of his computers made is not.
#[test]
fn a_key_that_another_computer_made_is_named() {
    let bed = bed();
    let foreign = "x".repeat(43);
    bed.keys.borrow_mut()[0].1 = foreign.clone();
    bed.begin(&["web1", "web2"]);
    let (left, _, err) = bed.finish();
    assert_eq!(left, Left::Nothing);
    assert!(err.contains(&format!("web1 had an ACME account of the network main that this computer did not make (key {foreign})")) && !err.contains("web2"), "{err}");
}

#[test]
fn the_accounts_of_a_name_are_not_the_ones_of_a_longer_name() {
    let bed = bed();
    for scope in ["web", "web-1"] {
        let _key = acme::account_key(&bed.home, scope, DIRECTORY, &mut *bed.rng.borrow_mut(), false).unwrap();
    }
    let of = |scope: &str| accounts_of(&bed.home, scope).unwrap().iter().map(|account| account.as_str().to_string()).collect::<Vec<_>>();
    assert_eq!(of("web"), ["account-web-ca.test"]);
    assert_eq!(of("web-1"), ["account-web-1-ca.test"]);
    assert_eq!(of("other"), Vec::<String>::new());
    // Without the note of the address the id of a network is enough, and the name of a proxy is not.
    for name in ["account-web-ca.test", &format!("account-{SCOPE}-ca.test")] {
        std::fs::remove_file(acme::acme_dir(&bed.home).join(format!("{name}.directory"))).unwrap();
    }
    assert_eq!((of("web").len(), of(SCOPE).len()), (0, 1));
    bed.begin(&["web1"]);
    let (left, _, err) = bed.finish();
    assert!(left == Left::Something && err.contains("nobody noted the address of the authority"), "{err}");
}

#[test]
fn each_word_about_the_key_of_before_is_read_as_it_was_written() {
    for had in [Had::None, Had::Unread, Had::Key("a".repeat(43))] {
        assert_eq!(Had::of_word(had.word()), Some(had.clone()));
    }
    for bad in ["", "yes", &"a".repeat(42), &"/".repeat(43)] {
        assert_eq!(Had::of_word(bad), None, "{bad}");
    }
}

/// Whoever has the key of an account can give the account another one (RFC 8555, section 7.3.5). RED when the person reads "ended" about an account that goes on.
#[test]
fn an_account_whose_key_was_changed_by_somebody_else_is_not_said_to_be_ended() {
    let bed = bed();
    let old = bed.key().unwrap();
    bed.ca.with(|state| state.account_public = Some(acme::new_key(&mut *bed.rng.borrow_mut()).unwrap().public_sec1().to_vec()));
    bed.begin(&["web1"]);
    let (left, out, err) = bed.finish();
    assert_eq!((left, bed.ended()), (Left::Nothing, 0));
    assert!(!out.contains("is ended") && err.contains(&old) && err.contains("gave the account another key") && err.contains("only the authority can end the account"), "{out}{err}");
}

/// `web4` came into the network while `web2` was off. RED when `web4` gets no key: no other server gives it one.
#[test]
fn a_server_that_came_in_while_a_change_was_open_gets_the_new_key() {
    let bed = bed();
    bed.begin(&["web1", "web2"]);
    bed.off.borrow_mut().push("web2".to_string());
    let (left, ..) = bed.finish();
    assert_eq!(left, Left::Something);
    bed.members.borrow_mut().push("web4".to_string());
    for _ in 0..2 {
        came_in(&bed.home, SCOPE, &["web4".to_string()]).unwrap();
    }
    bed.off.borrow_mut().clear();
    let (left, out, err) = bed.finish();
    assert_eq!((left, err.as_str(), bed.has("web2"), bed.has("web4")), (Left::Nothing, "", bed.key().unwrap(), bed.key().unwrap()));
    assert!(out.contains("is on web2, web4\n"), "web1 has it already: {out}");
}

/// RED when `cert --new-account` stops at the very file that it is typed for.
#[test]
fn a_damaged_key_is_replaced_and_its_account_is_said_to_be_lost() {
    let bed = bed();
    let account = AccountName::of(SCOPE, DIRECTORY).unwrap();
    std::fs::write(key_file(&bed.home, &account), "torn").unwrap();
    let changed = bed.changed(&["web1"]);
    assert!(matches!(changed.as_slice(), [Changed { old: OldAccount::Lost(_), .. }]), "{changed:?}");
    let (left, _, err) = bed.finish();
    assert_eq!((left, bed.ended(), bed.has("web1")), (Left::Nothing, 0, bed.key().unwrap()));
    assert!(err.contains("web1 had an ACME account"), "nobody can tell any more that it is the lost one: {err}");
    // The power went after the note of who waits: the damaged file is there still.
    std::fs::write(key_file(&bed.home, &account), "torn").unwrap();
    write_waits(&bed.home, &account, &["web1".to_string()]).unwrap();
    assert_eq!(bed.finish().0, Left::Nothing);
    assert_eq!(bed.has("web1"), bed.key().unwrap());
}

/// A server that went out, with the key of its links made of one byte.
fn out(name: &str, byte: u8) -> Gone {
    Gone { name: name.to_string(), link: Some(crate::fixtures::link(byte)) }
}

/// RED when nobody knows after a power cut that a server which was taken out has the key.
#[test]
fn a_removal_is_noted_until_the_accounts_are_changed_or_the_server_stays() {
    let bed = bed();
    let alone = Gone { name: "web3".to_string(), link: None };
    went_out(&bed.home, SCOPE, Some("main"), &[out("web2", 2)]).unwrap();
    went_out(&bed.home, SCOPE, Some("main"), &[out("web3", 3)]).unwrap();
    went_out(&bed.home, SCOPE, Some("main"), &[out("web3", 3)]).unwrap();
    went_out(&bed.home, "web3", None, std::slice::from_ref(&alone)).unwrap();
    let note = |scope: &str, network: Option<&str>, servers: &[Gone]| Leaving { scope: scope.to_string(), network: network.map(str::to_string), servers: servers.to_vec(), elsewhere: Vec::new() };
    let noted = || leaving(&bed.home).unwrap().into_iter().map(|(_, leaving)| leaving.unwrap()).collect::<Vec<_>>();
    assert_eq!(noted(), [note(SCOPE, Some("main"), &[out("web2", 2), out("web3", 3)]), note("web3", None, &[alone])]);
    // It came back to this computer: it was out of the network all the same.
    stays(&bed.home, "web3").unwrap();
    assert_eq!(noted(), [note(SCOPE, Some("main"), &[out("web2", 2), out("web3", 3)])]);
    // The list still names web3.
    let _changed = begin(&bed.home, SCOPE, &[out("web2", 2)], &["web1".to_string(), "web3".to_string()], &mut *bed.rng.borrow_mut()).unwrap();
    assert_eq!(noted(), [note(SCOPE, Some("main"), &[out("web3", 3)])]);
    settled(&bed.home, SCOPE, &[out("web3", 3)]).unwrap();
    assert_eq!(noted(), []);
    *bed.is_away.borrow_mut() = true;
    let _open = bed.finish();
    assert!(open(&bed.home).unwrap()[0].line("the network main").contains("so web2 can still use its key"));
}

/// The account is one of another computer. RED when a change of an account of this one takes the note away, when a removal that is typed again forgets what the servers
/// said the first time, or when a second leaving gets the keys of the first.
#[test]
fn a_leaving_from_the_account_of_another_computer_keeps_the_keys_of_its_moment() {
    let bed = bed();
    let [first, second] = ["k", "m"].map(|letter| letter.repeat(43));
    let keys = |keys: &[&String]| Shown::Keys(keys.iter().map(ToString::to_string).collect());
    went_out(&bed.home, SCOPE, Some("main"), &[out("web2", 2)]).unwrap();
    went_out_elsewhere(&bed.home, SCOPE, "main", &[out("web3", 3)], &Shown::NotKnown).unwrap();
    went_out_elsewhere(&bed.home, SCOPE, "main", &[out("web3", 3)], &keys(&[&first])).unwrap();
    went_out_elsewhere(&bed.home, SCOPE, "main", &[out("web3", 3)], &Shown::NotKnown).unwrap();
    went_out_elsewhere(&bed.home, SCOPE, "main", &[out("web4", 4)], &keys(&[&first, &second])).unwrap();
    went_out_elsewhere(&bed.home, SCOPE, "main", &[out("web5", 5)], &Shown::NotKnown).unwrap();
    let noted = || leaving_of(&bed.home, SCOPE).unwrap().map(|leaving| (leaving.servers.len(), leaving.elsewhere));
    let all = vec![(out("web3", 3), Shown::Partly(vec![first.clone()])), (out("web4", 4), keys(&[&first, &second])), (out("web5", 5), Shown::NotKnown)];
    assert_eq!(noted(), Some((1, all.clone())));
    let _changed = begin(&bed.home, SCOPE, &[out("web2", 2)], &["web1".to_string()], &mut *bed.rng.borrow_mut()).unwrap();
    assert_eq!(noted(), Some((0, all.clone())));
    settled_elsewhere(&bed.home, SCOPE, &[out("web4", 4)]).unwrap();
    assert_eq!(noted(), Some((0, vec![all[0].clone(), all[2].clone()])));
    settled_elsewhere(&bed.home, SCOPE, &[out("web3", 3), out("web5", 5)]).unwrap();
    assert_eq!(noted(), None);
}

/// RED when answers that were not whole count as whole: the account was changed to `new` before the server went, and only a server with the key of before answered.
/// Then the first look at which all show a key settles nothing, and the next change does.
#[test]
fn a_leaving_with_silent_servers_is_compared_with_the_first_whole_look_too() {
    let bed = bed();
    let [old, new, next] = ["k", "m", "p"].map(|letter| letter.repeat(43));
    let (server, partly) = (out("web3", 3), Shown::Partly(vec![old.clone()]));
    went_out_elsewhere(&bed.home, SCOPE, "main", &[server.clone()], &partly).unwrap();
    let noted = || leaving_of(&bed.home, SCOPE).unwrap().unwrap().elsewhere;
    assert_eq!(noted(), [(server.clone(), partly.clone())]);
    let since = partly.compared(&[new.clone()]).expect("nobody knows whether web3 has it");
    assert_eq!(since, Shown::Since(vec![old.clone(), new.clone()]));
    known_since(&bed.home, SCOPE, &[(server.clone(), since.clone())]).unwrap();
    assert_eq!(noted(), [(server, since.clone())]);
    assert_eq!(since.compared(&[new.clone()]), Some(since.clone()));
    assert_eq!(since.compared(&[new.clone(), next.clone()]), Some(since.clone()), "one server still has a key that web3 may know");
    assert_eq!(since.compared(&[next.clone()]), None);
    // With whole answers the first other key is enough, and without any the owner has to say it.
    assert_eq!(Shown::Keys(vec![old]).compared(&[new]), None);
    assert_eq!(Shown::NotKnown.compared(&[next]), Some(Shown::NotKnown));
}

/// RED when a note that was cut off is read as one without servers, stops the change of another network, or is in the way of the command that writes it anew.
#[test]
fn a_torn_note_stops_the_change_of_its_own_network_alone() {
    let bed = bed();
    let other = "c".repeat(32);
    went_out(&bed.home, &other, Some("shop"), &[out("web9", 9)]).unwrap();
    let folder = acme::acme_dir(&bed.home).join("leaves");
    // What a power cut leaves behind while a note is written.
    std::fs::write(folder.join(format!(".{SCOPE}.azdrive-tmp-1-1")), "network main\nweb2\n").unwrap();
    for bad in ["", "network main\n", "network main\nout web2", "network ../x\nout web2\n", "somebody\nout web2\n", "network main\nout ../web2\n", "network main\nout web2 5b5b\n", "network main\nweb2\n", "network main\nelsewhere x web2\n", "network main\nelsewhere web2\n"] {
        std::fs::write(folder.join(SCOPE), bad).unwrap();
        let notes = leaving(&bed.home).unwrap();
        assert!(matches!(notes.as_slice(), [(torn, Err(failure)), (good, Ok(_))] if torn == SCOPE && failure.code == "acme-note" && *good == other), "{bad:?}: {notes:?}");
    }
    bed.begin(&["web1", "web2"]);
    assert_eq!(leaving(&bed.home).unwrap().len(), 1);
    // The same with the note of the servers that wait for the key.
    let account = AccountName::of(SCOPE, DIRECTORY).unwrap();
    let key = bed.key();
    std::fs::write(waits_file(&bed.home, &account), "web1\nwe").unwrap();
    let (left, _, err) = bed.finish();
    assert_eq!((left, bed.ended(), bed.key()), (Left::Something, 1, key), "the old account ends: that needs nobody of the note");
    assert!(err.contains("cannot be read") && err.contains("azproxy acme new-account"), "{err}");
    bed.begin(&["web1", "web2"]);
    assert_eq!((bed.finish().0, bed.has("web1"), bed.has("web2")), (Left::Nothing, bed.key().unwrap(), bed.key().unwrap()));
}

/// RED when a note of the network that goes stays and changes something later, or when the note of another network goes with it.
#[test]
fn a_network_that_goes_from_this_computer_takes_its_open_notes_with_it() {
    let bed = bed();
    let other = "c".repeat(32);
    let _key = acme::account_key(&bed.home, &other, DIRECTORY, &mut *bed.rng.borrow_mut(), false).unwrap();
    for scope in [SCOPE, other.as_str()] {
        went_out(&bed.home, scope, Some("main"), &[out("web3", 3)]).unwrap();
        let _changed = begin(&bed.home, scope, &[out("web3", 3)], &["web1".to_string()], &mut *bed.rng.borrow_mut()).unwrap();
        went_out(&bed.home, scope, Some("main"), &[out("web2", 2)]).unwrap();
    }
    let key = bed.key();
    drop_notes(&bed.home, SCOPE).unwrap();
    let rests = open(&bed.home).unwrap();
    assert!(matches!(rests.as_slice(), [rest] if rest.account == AccountName::of(&other, DIRECTORY).unwrap()));
    assert_eq!((leaving(&bed.home).unwrap().len(), bed.key()), (1, key), "the key of now stays");
}
