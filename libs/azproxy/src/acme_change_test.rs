//! The account of a network is changed, against the authority of the tests. "RED when" names the fault that a test is there for.

use std::{
    cell::RefCell,
    sync::{Arc, Mutex},
};

use azul_crypto::rng::testing::SeqRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::ca::{ca, Ca, SharedCa};

const DIRECTORY: &str = "https://ca.test/dir";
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
    rng: RefCell<SeqRng>,
}

fn bed() -> Bed {
    let dir = TempDir::new("azproxy-acme-change");
    let home = Home::new(dir.path());
    let mut rng = SeqRng::counting(1, 1 << 16);
    let (key, _) = acme::account_key(&home, SCOPE, DIRECTORY, &mut rng, false).unwrap();
    let authority = Arc::new(ca(&Arc::new(Mutex::new(Vec::new()))));
    authority.with(|state| state.account_public = Some(key.public_sec1().to_vec()));
    let keys = ["web1", "web2", "web3"].iter().map(|name| ((*name).to_string(), acme::thumbprint(&key))).collect();
    Bed { _dir: dir, home, ca: authority, is_away: RefCell::new(false), off: RefCell::default(), keys: RefCell::new(keys), rng: RefCell::new(rng) }
}

impl Bed {
    fn key(&self) -> Option<String> {
        let file = acme::account_file(&self.home, SCOPE, DIRECTORY).unwrap();
        file.exists().then(|| acme::thumbprint(&acme::read_key(&file, "the key").unwrap()))
    }

    fn begin(&self, staying: &[&str]) -> usize {
        let staying: Vec<String> = staying.iter().map(ToString::to_string).collect();
        begin(&self.home, SCOPE, &staying, &mut *self.rng.borrow_mut()).unwrap().len()
    }

    /// One try, with what it said and what it warned of.
    fn finish(&self) -> (Left, String, String) {
        let connect = |_: &str| if *self.is_away.borrow() { Err("nobody answers".to_string()) } else { Ok(Box::new(SharedCa(self.ca.clone())) as Box<dyn azul_storage::Transport>) };
        let give = |server: &str, _: &AccountName, pem: &str| {
            if self.off.borrow().iter().any(|off| off == server) {
                return Err(Failure::new(75, "off", "it is off"));
            }
            let mut keys = self.keys.borrow_mut();
            let Some((_, key)) = keys.iter_mut().find(|(name, _)| name == server) else { return Ok(Had::None) };
            Ok(Had::Key(std::mem::replace(key, acme::thumbprint(&acme::key_from_pem(pem, "the key").unwrap()))))
        };
        let whose = |_: &AccountName| Whose { name: "the network main".to_string(), servers: self.keys.borrow().iter().map(|(name, _)| name.clone()).collect() };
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
    assert_eq!((left, err.as_str(), out.lines().count()), (Left::Nothing, "", 2), "the authority never had an account for the second one: {out}");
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
