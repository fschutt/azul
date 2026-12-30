use azul_crypto::rng::OsRng;

use super::*;
use crate::{
    deploykey::bed::{Bed, CLOSED, NOW, WIDER},
    fixtures::HOST,
};

fn add(name: &str) -> Change {
    Change::Add { id: Secret::generate(HOST, &mut OsRng).unwrap().id().unwrap(), wish: Wish::new(name, May::Live) }
}

#[test]
fn the_next_list_has_the_change_and_a_number_above_every_other() {
    let servers = vec![crate::records::ForServer::alone("0a".repeat(16))];
    let first = next(HOST, &servers, None, &add("GitHub"), NOW).unwrap();
    assert_eq!((first.serial, first.issued, first.keys.len(), first.keys[0].until), (NOW, NOW, 1, NOW + list::DEFAULT_DAYS * 86_400));
    let second = next(HOST, &servers, Some(&first), &add("Forgejo"), NOW).unwrap();
    assert_eq!((second.serial, second.keys.len()), (NOW + 1, 2), "two changes in one second have an order");
    assert_eq!(next(HOST, &servers, Some(&second), &add("GitHub"), NOW).unwrap_err().code, "deploy-name");
    let third = next(HOST, &servers, Some(&second), &Change::Stop("GitHub".to_string()), NOW + 9).unwrap();
    assert_eq!((third.keys.len(), third.keys[0].name.as_str()), (1, "Forgejo"));
    assert_eq!(next(HOST, &servers, Some(&third), &Change::Stop("GitHub".to_string()), NOW).unwrap_err().code, "deploy-no-key");
    // A list that is made while no server says what it holds is still newer than an old one that turns up later.
    assert!(next(HOST, &servers, None, &Change::Servers, NOW + 60).unwrap().replaces(&third));
}

#[test]
fn a_wish_out_of_range_is_refused_and_ended_keys_make_room() {
    for wish in [
        Wish { name: String::new(), ..Wish::new("x", May::Live) },
        Wish { name: "x".repeat(list::MAX_NAME + 1), ..Wish::new("x", May::Live) },
        Wish { days: 0, ..Wish::new("x", May::Live) },
        Wish { days: MOST_DAYS + 1, ..Wish::new("x", May::Live) },
        Wish { previews: MOST_PREVIEWS + 1, ..Wish::new("x", May::Live) },
        Wish { mb_day: 0, ..Wish::new("x", May::Live) },
        Wish { mb_day: MOST_MB_DAY + 1, ..Wish::new("x", May::Live) },
    ] {
        assert!(new_key(HOST, wish.clone(), &mut OsRng).is_err(), "{wish:?}");
    }
    let servers = vec![crate::records::ForServer::alone("0a".repeat(16))];
    let full = (0..MAX_KEYS).fold(None, |held: Option<Keys>, at| Some(next(HOST, &servers, held.as_ref(), &add(&format!("key {at}")), NOW).unwrap())).unwrap();
    assert_eq!(next(HOST, &servers, Some(&full), &add("one more"), NOW).unwrap_err().code, "deploy-many");
    let later = next(HOST, &servers, Some(&full), &add("one more"), NOW + 91 * 86_400).unwrap();
    assert_eq!(later.keys.len(), 1);
    assert_eq!(Keys::parse_body(&full.body()).unwrap(), full, "the largest list is one that a server reads");
}

fn yes(at: u8) -> Yes {
    Yes { build: [at; 32], asks: [at; 32] }
}

#[test]
fn a_change_starts_from_the_newest_list_without_what_anybody_knows_to_be_over() {
    let servers = vec![crate::records::ForServer::alone("0a".repeat(16))];
    let old = next(HOST, &servers, None, &add("GitHub"), NOW).unwrap();
    let old = next(HOST, &servers, Some(&old), &add("Forgejo"), NOW).unwrap();
    let stopped = next(HOST, &servers, Some(&old), &Change::Stop("GitHub".to_string()), NOW + 5).unwrap();
    let names = |keys: Option<Keys>| keys.unwrap().keys.into_iter().map(|key| key.name).collect::<Vec<_>>();
    assert_eq!(names(base(HOST, &[old.clone(), stopped.clone()], &[])), ["Forgejo"]);
    // Only a server that is behind answers, and this computer remembers what it signed.
    assert_eq!(names(base(HOST, &[old.clone()], &[])), ["GitHub", "Forgejo"], "nobody knows better");
    assert_eq!(names(base(HOST, &[old.clone()], &[stopped.stopped[0]])), ["Forgejo"], "a server saw it stop");
    // A list that was signed on from the old one by mistake: the stop of before still counts.
    let mistake = next(HOST, &servers, Some(&old), &Change::Servers, NOW + 60).unwrap();
    let found = base(HOST, &[mistake, stopped.clone()], &[]).unwrap();
    assert_eq!((names(Some(found.clone())), found.stopped.len()), (vec!["Forgejo".to_string()], 1));
    assert!(base(HOST, &[], &[]).is_none());
    // No server has a list any more, and somebody still knows what is over: the next list says so.
    let only = base(HOST, &[], &stopped.stopped).unwrap();
    assert_eq!((only.site.as_str(), only.keys.len(), only.stopped.clone()), (HOST, 0, stopped.stopped.clone()));
    assert_eq!(next(HOST, &servers, Some(&only), &add("Haus"), NOW + 90).unwrap().stopped, stopped.stopped);
}

#[test]
fn a_new_key_takes_the_place_of_an_old_one_with_its_rights_and_its_end() {
    let servers = vec![crate::records::ForServer::alone("0a".repeat(16))];
    let wish = Wish { previews: 2, mb_day: 7, by: "ac-1f2e".to_string(), ..Wish::new("GitHub", May::Ask) };
    let id = Secret::generate(HOST, &mut OsRng).unwrap().id().unwrap();
    let first = next(HOST, &servers, None, &Change::Add { id, wish }, NOW).unwrap();
    let rotate = |by: &str| new_key_for(HOST, "GitHub", by, &mut OsRng).unwrap().1;
    let second = next(HOST, &servers, Some(&first), &rotate("ac-9b0c"), NOW + 60).unwrap();
    let (old, new) = (&first.keys[0], &second.keys[0]);
    assert_eq!((second.keys.len(), new.name.as_str(), new.may, new.until, new.previews, new.mb_day, new.by.as_str()), (1, "GitHub", May::Ask, old.until, 2, 7, "ac-9b0c"));
    assert!(new.id != old.id && second.stopped == [old.id] && new.made == NOW + 60);
    assert_eq!(Keys::parse_body(&second.body()).unwrap(), second, "who made it is on the signed list");
    // An address is no id: every server of the site reads the list.
    assert!(next(HOST, &servers, Some(&second), &rotate("ben@example.org"), NOW).is_err());
    assert_eq!(next(HOST, &servers, Some(&second), &rotate(""), old.until).unwrap_err().code, "deploy-ended");
    // The owner is nobody by name, and a list without the word is the owner's.
    let plain = next(HOST, &servers, None, &add("Forgejo"), NOW).unwrap();
    assert!(!plain.body().contains("\"by\"") && Keys::parse_body(&plain.body()).unwrap().keys[0].by.is_empty());
}

#[test]
fn the_yes_keeps_the_last_builds_only() {
    let servers = vec![crate::records::ForServer::alone("0a".repeat(16))];
    let keys = (0..=MAX_YES as u8).fold(None, |held: Option<Keys>, at| Some(next(HOST, &servers, held.as_ref(), &Change::Yes(yes(at)), NOW).unwrap())).unwrap();
    assert_eq!((keys.yes.len(), keys.yes[0], keys.yes[MAX_YES - 1]), (MAX_YES, yes(1), yes(MAX_YES as u8)));
    let again = next(HOST, &servers, Some(&keys), &Change::Yes(yes(3)), NOW).unwrap();
    assert_eq!((again.yes.len(), again.yes[MAX_YES - 1]), (MAX_YES, yes(3)));
}

#[test]
fn a_server_says_who_used_a_key_what_waits_and_what_is_open() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live);
    bed.upload(&secret, Do::Live, 2, CLOSED).unwrap();
    bed.upload(&secret, Do::Preview, 3, CLOSED).unwrap();
    bed.upload(&secret, Do::Ask, 4, WIDER).unwrap();
    let id = hex(&secret.id().unwrap());
    let said = state(&bed.site, NOW);
    assert_eq!((said["live"].as_u64(), said["live_by"].as_str()), (Some(2), Some(id.as_str())), "{said}");
    assert_eq!((said["previews"].as_array().unwrap().len(), said["waiting"].as_array().unwrap().len()), (1, 1), "{said}");
    assert_eq!(said["previews"][0]["until"].as_u64(), Some(NOW + 3_600));
    assert_eq!(crate::deploykey::ticket::read(said["waiting"][0]["ticket"].as_str().unwrap()).unwrap().ticket.version, 4);
    assert!(said["waiting"][0]["asks"].as_str().unwrap().contains("api.example.net") && !said["let"].as_str().unwrap().contains("api.example.net"), "{said}");
    // The secret of a preview link is not known here, and its hash is for nobody.
    assert!(!said["previews"].to_string().contains("token"));
}

#[test]
fn what_a_stop_needs_comes_before_what_a_key_can_fill() {
    // The second look of the review: four versions that wait, each asking for as much as fits, made the answer too long for the ssh of the owner.
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Ask);
    let gone = bed.key("old", May::Live);
    bed.change(&Change::Stop("old".to_string()), NOW).unwrap();
    let quotes = "\"".repeat(4_000);
    let full: String = (0..45).map(|at| format!("\n[[header]]\nmatch = \"/{at}\"\nset = {{ Access-Control-Allow-Origin = 'h{at}{quotes}' }}\n")).collect();
    for version in 2..6 {
        bed.upload(&secret, Do::Ask, version, &format!("{CLOSED}{full}")).unwrap();
    }
    let answer = raw(Some(&bed.site), NOW);
    assert!(answer.len() < 900 * 1024, "{} bytes", answer.len());
    let list_of = |answer: &str| {
        let (word, stopped, text, state) = parse_raw(answer).unwrap();
        assert_eq!((word, stopped), ("held", vec![gone.id().unwrap()]));
        (list::open(&bed.owner.verify_keys(), text, NOW).unwrap().keys.len(), state)
    };
    let (keys, state) = list_of(&answer);
    assert_eq!((keys, state["waiting"].as_array().unwrap().len()), (1, 4), "all four are named");
    // Cut anywhere in the state: the list is whole, and the state says that it is not.
    let from = answer.find("\nstate\n").unwrap() + 7;
    for cut in [from, from + 1, from + 1_000, answer.len() - 5] {
        let (keys, state) = list_of(&answer[..cut]);
        assert_eq!((keys, state), (1, json!({"cut": true})), "{cut}");
    }
    assert_eq!(parse_raw(&raw(None, NOW)).unwrap().0, "no-site");
    assert!(parse_raw("hello").is_none() && parse_raw(&answer[..60]).is_none());
}

#[cfg(feature = "install")]
mod on_servers {
    use super::*;
    use crate::{
        deploykey::{owner, take},
        outcome::End,
        store::Store,
        visitor::wiring::{
            owner_side::{owner as network, Ssh},
            Net,
        },
    };

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_string()).collect()
    }

    fn site_on(ssh: &Ssh<'_>, name: &str) -> Store {
        ssh.servers.iter().find(|(known, _)| known == name).unwrap().1.site(HOST).unwrap()
    }

    fn keys_on(ssh: &Ssh<'_>, name: &str, now: u64) -> Vec<String> {
        list::held(&site_on(ssh, name), now).unwrap().map(|held| held.keys.into_iter().map(|key| key.name).collect()).unwrap_or_default()
    }

    fn took(report: &Report) -> Vec<String> {
        report.answers.split().done.into_iter().map(|(server, ())| server.to_string()).collect()
    }

    fn others(report: &Report) -> Vec<String> {
        report.answers.split().others.into_iter().map(str::to_string).collect()
    }

    #[test]
    fn a_key_goes_to_the_servers_that_have_the_site_and_a_stop_ends_it_there() {
        let net = Net::new();
        let (home, ssh) = network(&net, &["a", "b", "c"], &["a", "b"]);
        let all = names(&["a", "b", "c"]);
        let change = |what: &Change, now: u64| owner::change(&ssh, &home, &all, HOST, what, now, &mut OsRng, &mut Vec::new());
        let report = change(&add("GitHub"), net.now()).unwrap();
        assert_eq!((took(&report), others(&report).len(), report.keys.servers.len()), (names(&["a", "b"]), 0, 2));
        assert_eq!((keys_on(&ssh, "a", net.now()), keys_on(&ssh, "b", net.now())), (names(&["GitHub"]), names(&["GitHub"])));
        assert!(!ssh.servers[2].1.site_names().contains(&HOST.to_string()), "c gets no folder for a site that it does not have");
        // b is off: it stays on the list, is named, and hears of the stop from a.
        ssh.off.lock().unwrap().push("b".to_string());
        let report = change(&Change::Stop("GitHub".to_string()), net.now() + 1).unwrap();
        assert_eq!((took(&report), others(&report), report.keys.servers.len()), (names(&["a"]), names(&["b"]), 2));
        assert_eq!(report.answers.end(), End::NotKnown, "the key opens b until b hears of the stop");
        ssh.off.lock().unwrap().clear();
        assert_eq!((keys_on(&ssh, "a", net.now()).len(), keys_on(&ssh, "b", net.now()).len()), (0, 1));
        // The next change starts from the newest list of all, not from the one of b.
        change(&add("Forgejo"), net.now() + 2).unwrap();
        assert_eq!(keys_on(&ssh, "b", net.now()), names(&["Forgejo"]));
    }

    /// The owner runs the stop again because a server did not hear of it. The newest list has no such key any more, and the server that is behind has.
    #[test]
    fn a_stop_that_is_said_again_reaches_the_server_that_missed_it() {
        let net = Net::new();
        let (home, ssh) = network(&net, &["a", "b"], &["a", "b"]);
        let stop = |now: u64| owner::change(&ssh, &home, &names(&["a", "b"]), HOST, &Change::Stop("GitHub".to_string()), now, &mut OsRng, &mut Vec::new());
        owner::change(&ssh, &home, &names(&["a", "b"]), HOST, &add("GitHub"), net.now(), &mut OsRng, &mut Vec::new()).unwrap();
        ssh.off.lock().unwrap().push("b".to_string());
        assert_eq!(others(&stop(net.now() + 1).unwrap()), names(&["b"]));
        // b is silent still: the list goes out once more, and b is not done. Of a key that nobody knows it is not known either.
        assert_eq!(others(&stop(net.now() + 2).unwrap()), names(&["b"]));
        let other = |now: u64| owner::change(&ssh, &home, &names(&["a", "b"]), HOST, &Change::Stop("Forgejo".to_string()), now, &mut OsRng, &mut Vec::new()).unwrap_err();
        assert_eq!((other(net.now() + 2).exit, other(net.now() + 2).code.as_str()), (75, "deploy-unsure"));
        ssh.off.lock().unwrap().clear();
        assert_eq!(keys_on(&ssh, "b", net.now()), names(&["GitHub"]));
        assert!(stop(net.now() + 3).unwrap().answers.all_done().is_some());
        assert!(keys_on(&ssh, "b", net.now()).is_empty());
        // Everybody has heard of it: a script that says it until it ends with 0 comes to an end.
        assert!(stop(net.now() + 4).unwrap().answers.all_done().is_some());
        assert_eq!(other(net.now() + 5).code, "deploy-no-key");
    }

    /// The site is in two networks of one owner, and the note of this computer has the name of the site alone. RED when a key that opens the site in the one
    /// network opens it in the other one too, without a word of the owner.
    #[test]
    fn the_keys_of_one_network_do_not_go_to_another_one() {
        let net = Net::new();
        let (home, ssh) = network(&net, &["a", "b"], &["a", "b"]);
        let owner = home.control_keys(false).unwrap().keys;
        for (name, id, server) in [("main", [0xa0; 16], "a"), ("other", [0xb0; 16], "b")] {
            home.save_network(&azlin_sdt::network::Network { name: name.to_string(), epoch: 0, members: names(&[server]) }).unwrap();
            let store = &ssh.servers.iter().find(|(known, _)| known == server).unwrap().1;
            let list = crate::serverlist::ServerList { origin: id, members: vec![crate::fixtures::member_of(server, store, "203.0.113.1")], ..crate::fixtures::no_servers(name) };
            crate::fixtures::give_list(&list, &owner, &[store]);
            crate::fixtures::keep_list(&home, &list, &owner);
        }
        let adds = |server: &str, key: &str| {
            owner::change(&ssh, &home, &names(&[server]), HOST, &add(key), net.now(), &mut OsRng, &mut Vec::new()).unwrap();
        };
        adds("b", "Codeberg");
        // The list for `a` has the higher number now, and it is the one that this computer noted.
        for key in ["GitHub", "GitLab", "Laptop"] {
            adds("a", key);
        }
        adds("b", "Sourcehut");
        assert_eq!(keys_on(&ssh, "b", net.now()), names(&["Codeberg", "Sourcehut"]));
        assert_eq!(keys_on(&ssh, "a", net.now()), names(&["GitHub", "GitLab", "Laptop"]));
        adds("a", "Phone");
        assert_eq!(keys_on(&ssh, "a", net.now()), names(&["GitHub", "GitLab", "Laptop", "Phone"]));
    }

    /// Puts servers of `ssh` into networks with these names and ids, on the servers and on the computer of the owner.
    fn in_networks(home: &crate::home::Home, ssh: &Ssh<'_>, networks: &[(&str, [u8; 16], &[&str])]) {
        let owner = home.control_keys(false).unwrap().keys;
        for (name, id, servers) in networks {
            home.save_network(&azlin_sdt::network::Network { name: name.to_string(), epoch: 0, members: names(servers) }).unwrap();
            let stores: Vec<&Store> = servers.iter().map(|server| &ssh.servers.iter().find(|(known, _)| known == server).unwrap().1).collect();
            let members = servers.iter().zip(&stores).enumerate().map(|(at, (server, store))| crate::fixtures::member_of(server, store, &format!("203.0.113.{}", at + 1))).collect();
            let list = crate::serverlist::ServerList { origin: *id, members, ..crate::fixtures::no_servers(name) };
            crate::fixtures::give_list(&list, &owner, &stores);
            crate::fixtures::keep_list(home, &list, &owner);
        }
    }

    /// `c` was off when a key of `main` was stopped. Then the site got a key in the other network, and the note of this computer is about that one. RED when the next
    /// change in `main`, which only `c` answers, signs the stopped key again.
    #[test]
    fn a_stop_in_one_network_holds_after_a_change_in_another_one() {
        let net = Net::new();
        let (home, ssh) = network(&net, &["a", "b", "c"], &["a", "b", "c"]);
        in_networks(&home, &ssh, &[("main", [0xa0; 16], &["a", "c"]), ("other", [0xb0; 16], &["b"])]);
        let changes = |servers: &[&str], what: &Change, now: u64| owner::change(&ssh, &home, &names(servers), HOST, what, now, &mut OsRng, &mut Vec::new()).unwrap();
        changes(&["a", "c"], &add("GitHub"), net.now());
        ssh.off.lock().unwrap().push("c".to_string());
        changes(&["a", "c"], &Change::Stop("GitHub".to_string()), net.now() + 1);
        changes(&["b"], &add("Codeberg"), net.now() + 2);
        *ssh.off.lock().unwrap() = names(&["a"]);
        assert_eq!(keys_on(&ssh, "c", net.now()), names(&["GitHub"]));
        changes(&["a", "c"], &add("Forgejo"), net.now() + 3);
        assert_eq!(keys_on(&ssh, "c", net.now()), names(&["Forgejo"]));
        // The same with a key that was replaced: somebody may have the old one, and that is why it was.
        let old = list::held(&site_on(&ssh, "c"), net.now()).unwrap().unwrap().keys[0].id;
        *ssh.off.lock().unwrap() = names(&["c"]);
        let id = Secret::generate(HOST, &mut OsRng).unwrap().id().unwrap();
        changes(&["a", "c"], &Change::Rotate { word: "Forgejo".to_string(), id, by: String::new() }, net.now() + 4);
        changes(&["b"], &add("Sourcehut"), net.now() + 5);
        *ssh.off.lock().unwrap() = names(&["a"]);
        changes(&["a", "c"], &add("Haus"), net.now() + 6);
        let there = list::held(&site_on(&ssh, "c"), net.now()).unwrap().unwrap();
        assert!(there.key(&old).is_none(), "{:?}", there.keys);
    }

    /// The site is in `main` and in `other`, each with keys of its own, and the note of this computer is the list of `other`. It is taken away from `main`. RED when the
    /// keys of `main` are not remembered as over, or when the ones of `other` are.
    #[test]
    fn a_site_that_leaves_one_of_two_networks_ends_the_keys_of_that_one() {
        let net = Net::new();
        let (home, ssh) = network(&net, &["a", "b"], &["a", "b"]);
        in_networks(&home, &ssh, &[("main", [0xa0; 16], &["a"]), ("other", [0xb0; 16], &["b"])]);
        let changes = |server: &str, what: &Change, now: u64| owner::change(&ssh, &home, &names(&[server]), HOST, what, now, &mut OsRng, &mut Vec::new()).unwrap();
        changes("a", &add("GitHub"), net.now());
        changes("b", &add("Codeberg"), net.now() + 1);
        let lists = owner::lists_on(&ssh, &home, &["a"], HOST, net.now() + 2);
        let from = [crate::control::proxy_fingerprint(&ssh.servers.iter().find(|(name, _)| name == "a").unwrap().1).unwrap()];
        std::fs::remove_dir_all(site_on(&ssh, "a").root()).unwrap();
        assert_eq!(owner::gone(&ssh, &home, &from, &lists, HOST, net.now() + 2, &mut OsRng, &mut Vec::new()).unwrap(), End::Done);
        let over: Vec<String> = owner::ended(&home).unwrap().into_iter().map(|key| key.name).collect();
        assert_eq!((over, keys_on(&ssh, "b", net.now() + 3)), (names(&["GitHub"]), names(&["Codeberg"])));
    }

    /// RED when a key that no server took in the place of the old one ends the old one here: the job that has it would be shut out by the next change.
    #[test]
    fn a_rotation_that_no_server_took_ends_nothing() {
        let net = Net::new();
        let (home, ssh) = network(&net, &["a"], &["a"]);
        let change = |what: &Change, now: u64| owner::change(&ssh, &home, &names(&["a"]), HOST, what, now, &mut OsRng, &mut Vec::new());
        change(&add("GitHub"), net.now()).unwrap();
        ssh.off.lock().unwrap().push("a".to_string());
        let id = Secret::generate(HOST, &mut OsRng).unwrap().id().unwrap();
        change(&Change::Rotate { word: "GitHub".to_string(), id, by: String::new() }, net.now() + 1).unwrap_err();
        assert_eq!(owner::ended(&home).unwrap(), []);
        ssh.off.lock().unwrap().clear();
        change(&Change::Rotate { word: "GitHub".to_string(), id, by: String::new() }, net.now() + 2).unwrap();
        assert_eq!(owner::ended(&home).unwrap().iter().map(|one| (one.site.as_str(), one.name.as_str())).collect::<Vec<_>>(), [(HOST, "GitHub")]);
    }

    /// RED when the list of the ended keys is not looked at right before the signature: an ended key that stands under another site there would be signed again.
    #[test]
    fn a_key_that_was_ended_is_signed_for_no_site() {
        let net = Net::new();
        let (home, ssh) = network(&net, &["a"], &["a"]);
        let change = |what: &Change, now: u64| owner::change(&ssh, &home, &names(&["a"]), HOST, what, now, &mut OsRng, &mut Vec::new()).unwrap();
        let keys = change(&add("GitHub"), net.now()).keys;
        owner::remember_ended(&home, &[owner::Ended { id: keys.keys[0].id, site: "other.example.org".to_string(), name: "GitHub".to_string() }]).unwrap();
        change(&add("Forgejo"), net.now() + 1);
        assert_eq!(keys_on(&ssh, "a", net.now()), names(&["Forgejo"]));
    }

    #[test]
    fn a_new_server_of_the_site_is_told_the_keys() {
        let net = Net::new();
        let (home, ssh) = network(&net, &["a", "b"], &["a", "b"]);
        assert!(matches!(owner::give(&ssh, &home, &names(&["a"]), "b", HOST, net.now(), &mut OsRng, &mut Vec::new()), Ok(Given::NoKeys)), "no keys, nothing to tell");
        owner::change(&ssh, &home, &names(&["a"]), HOST, &add("GitHub"), net.now(), &mut OsRng, &mut Vec::new()).unwrap();
        assert!(keys_on(&ssh, "b", net.now()).is_empty());
        // The one that has the keys does not answer: that is not "this site has no deploy keys".
        std::fs::remove_file(home.dir().join("deploy-keys").join(format!("{HOST}.txt"))).unwrap();
        ssh.off.lock().unwrap().push("a".to_string());
        assert!(owner::give(&ssh, &home, &names(&["a"]), "b", HOST, net.now(), &mut OsRng, &mut Vec::new()).is_err());
        ssh.off.lock().unwrap().clear();
        assert!(matches!(owner::give(&ssh, &home, &names(&["a"]), "b", HOST, net.now(), &mut OsRng, &mut Vec::new()), Ok(Given::Told(answers)) if answers.all_done().is_some()));
        assert_eq!(keys_on(&ssh, "b", net.now()), names(&["GitHub"]));
        assert_eq!(list::held(&site_on(&ssh, "a"), net.now()).unwrap().unwrap().servers.len(), 2);
    }

    #[test]
    fn a_third_server_takes_no_other_one_off_the_list_and_every_silent_one_is_named() {
        let net = Net::new();
        let (home, ssh) = network(&net, &["a", "b", "c"], &["a", "b", "c"]);
        let to = |servers: &[&str], what: &Change, now: u64| owner::change(&ssh, &home, &names(servers), HOST, what, now, &mut OsRng, &mut Vec::new()).unwrap();
        to(&["a", "b"], &add("GitHub"), net.now());
        // c joins, and the site is brought from a: b is not asked, and stays on the list.
        assert!(matches!(owner::give(&ssh, &home, &names(&["a"]), "c", HOST, net.now() + 1, &mut OsRng, &mut Vec::new()), Ok(Given::Told(_))));
        assert_eq!(list::held(&site_on(&ssh, "a"), net.now()).unwrap().unwrap().servers.len(), 3);
        assert_eq!(keys_on(&ssh, "c", net.now()), names(&["GitHub"]));
        // b is off when the key is stopped: it is named, also when the command names a and c only.
        ssh.off.lock().unwrap().push("b".to_string());
        let report = to(&["a", "c"], &Change::Stop("GitHub".to_string()), net.now() + 2);
        assert_eq!((others(&report), report.keys.servers.len()), (names(&["b"]), 3));
    }

    #[test]
    fn a_server_that_the_owner_took_out_is_waited_for_by_nobody_and_said_once() {
        let net = Net::new();
        let (home, ssh) = network(&net, &["a", "b"], &["a", "b"]);
        owner::change(&ssh, &home, &names(&["a", "b"]), HOST, &add("GitHub"), net.now(), &mut OsRng, &mut Vec::new()).unwrap();
        home.retire_record("b", net.now()).unwrap();
        let stop = |now: u64, what: &Change| {
            let mut err = Vec::new();
            let report = owner::change(&ssh, &home, &names(&["a"]), HOST, what, now, &mut OsRng, &mut err).unwrap();
            assert!(report.answers.all_done().is_some() && report.keys.servers.len() == 1, "{report:?}");
            String::from_utf8(err).unwrap()
        };
        let said = stop(net.now() + 1, &Change::Stop("GitHub".to_string()));
        assert!(said.contains("was taken out of this computer") && said.contains("stop azproxy on it"), "{said}");
        let said = stop(net.now() + 2, &add("Forgejo"));
        assert!(!said.contains("was taken out"), "once: {said}");
    }

    #[test]
    fn a_stopped_key_is_not_signed_again_when_only_a_server_that_is_behind_answers() {
        let net = Net::new();
        let (home, ssh) = network(&net, &["a", "b"], &["a", "b"]);
        let change = |what: &Change, now: u64| owner::change(&ssh, &home, &names(&["a", "b"]), HOST, what, now, &mut OsRng, &mut Vec::new());
        change(&add("GitHub"), net.now()).unwrap();
        ssh.off.lock().unwrap().push("b".to_string());
        change(&Change::Stop("GitHub".to_string()), net.now() + 1).unwrap();
        // Now a is off, and b has not heard of it.
        *ssh.off.lock().unwrap() = vec!["a".to_string()];
        assert_eq!(keys_on(&ssh, "b", net.now()), names(&["GitHub"]));
        change(&add("Forgejo"), net.now() + 2).unwrap();
        assert_eq!(keys_on(&ssh, "b", net.now()), names(&["Forgejo"]));
        // Another computer of the owner, which remembers nothing, and only b answers: b knows it too by now.
        std::fs::remove_file(home.dir().join("deploy-keys").join(format!("{HOST}.txt"))).unwrap();
        change(&add("Haus"), net.now() + 3).unwrap();
        assert_eq!(keys_on(&ssh, "b", net.now()), names(&["Forgejo", "Haus"]));
    }

    #[test]
    fn the_keys_of_a_site_that_was_taken_away_do_not_come_back_with_it() {
        let net = Net::new();
        let (home, ssh) = network(&net, &["a", "b"], &["a", "b"]);
        let change = |what: &Change, now: u64| owner::change(&ssh, &home, &names(&["a", "b"]), HOST, what, now, &mut OsRng, &mut Vec::new());
        change(&add("GitHub"), net.now()).unwrap();
        let old = list::held(&site_on(&ssh, "a"), net.now()).unwrap().unwrap().keys[0].id;
        // The site was made again on the servers; this computer still remembers the list.
        for name in ["a", "b"] {
            std::fs::remove_dir_all(list::dir(&site_on(&ssh, name))).unwrap();
        }
        assert!(matches!(owner::give(&ssh, &home, &names(&["a"]), "b", HOST, net.now() + 1, &mut OsRng, &mut Vec::new()), Ok(Given::NoKeys)), "a server that joins brings no key back");
        let report = change(&add("Forgejo"), net.now() + 2).unwrap();
        assert_eq!((report.keys.keys.len(), report.keys.keys[0].name.as_str(), report.keys.stopped.contains(&old)), (1, "Forgejo", true));
        // And `site remove` forgets the list and remembers that its keys are over.
        let both: Vec<String> = ssh.servers.iter().map(|(_, proxy)| crate::control::proxy_fingerprint(proxy).unwrap()).collect();
        let gone = |site: &str| owner::gone(&ssh, &home, &both, &[], site, net.now(), &mut OsRng, &mut Vec::new());
        assert_eq!(gone(HOST).unwrap(), End::Done);
        for name in ["a", "b"] {
            std::fs::remove_dir_all(list::dir(&site_on(&ssh, name))).unwrap();
        }
        let report = change(&add("Haus"), net.now() + 3).unwrap();
        assert_eq!((report.keys.keys.len(), report.keys.stopped.len()), (1, 2));
        assert_eq!(gone("other.example.org").unwrap(), End::Done);
        // What is over is in a file: one that cannot be read is an error, and never "nothing is over".
        assert_eq!(gone(HOST).unwrap(), End::Done);
        std::fs::write(home.dir().join("deploy-keys-ended"), "what?").unwrap();
        assert_eq!(change(&add("Garten"), net.now() + 4).unwrap_err().code, "deploy-note");
    }

    #[test]
    fn a_site_that_leaves_one_server_keeps_its_keys_on_the_others() {
        let net = Net::new();
        let (home, ssh) = network(&net, &["a", "b"], &["a", "b"]);
        owner::change(&ssh, &home, &names(&["a", "b"]), HOST, &add("GitHub"), net.now(), &mut OsRng, &mut Vec::new()).unwrap();
        let id = |at: usize| crate::control::proxy_fingerprint(&ssh.servers[at].1).unwrap();
        // `site remove --proxy a`: its folder is gone there.
        std::fs::remove_dir_all(site_on(&ssh, "a").root()).unwrap();
        assert_eq!(owner::gone(&ssh, &home, &[id(0)], &[], HOST, net.now() + 1, &mut OsRng, &mut Vec::new()).unwrap(), End::Done);
        let held = list::held(&site_on(&ssh, "b"), net.now()).unwrap().unwrap();
        assert_eq!((held.keys.len(), held.servers.clone()), (1, vec![crate::records::ForServer::alone(id(1))]), "a is off the list, and the key goes on");
        let read = owner::read(&ssh, &home, &names(&["b"]), HOST, net.now() + 2).unwrap();
        assert!(read.over.is_empty() && read.held.unwrap().keys.len() == 1);
        // The last one: now they are over.
        assert_eq!(owner::gone(&ssh, &home, &[id(1)], &[], HOST, net.now() + 2, &mut OsRng, &mut Vec::new()).unwrap(), End::Done);
        let read = owner::read(&ssh, &home, &names(&["b"]), HOST, net.now() + 3).unwrap();
        assert_eq!((read.over.len(), read.held.unwrap().keys.len()), (1, 0));
    }

    #[test]
    fn a_server_that_only_a_newer_list_names_is_asked_too() {
        let net = Net::new();
        let (home, ssh) = network(&net, &["a", "b", "c"], &["a", "b", "c"]);
        let id = |at: usize| crate::serverlist::here(&ssh.servers[at].1).unwrap();
        let put = |at: usize, keys: &Keys| {
            let text = list::sign(keys, &net.keys, net.now(), &mut OsRng).unwrap();
            list::accept(&ssh.servers[at].1, &text, net.now() + 9).unwrap();
        };
        // Another computer of the owner: a knows of a and b only, and b has the newer list, which names c.
        let first = next(HOST, &[id(0), id(1)], None, &add("GitHub"), net.now()).unwrap();
        put(0, &first);
        put(1, &next(HOST, &[id(0), id(1), id(2)], Some(&first), &Change::Servers, net.now() + 1).unwrap());
        ssh.off.lock().unwrap().push("c".to_string());
        let read = owner::read(&ssh, &home, &names(&["a"]), HOST, net.now() + 2).unwrap();
        let asked: Vec<(&str, &str)> = read.servers.rows().iter().map(|(name, holding)| (name.as_str(), holding.word())).collect();
        assert_eq!((asked.iter().map(|(name, _)| *name).collect::<Vec<_>>(), asked[0].1, asked[1].1, read.unknown.len()), (vec!["a", "b", "c"], "done", "done", 0));
        assert_ne!(asked[2].1, "done");
        let report = owner::change(&ssh, &home, &names(&["a"]), HOST, &Change::Stop("GitHub".to_string()), net.now() + 3, &mut OsRng, &mut Vec::new()).unwrap();
        assert!(report.keys.servers.contains(&id(2)) && others(&report) == names(&["c"]), "{:?}", report.answers);
    }

    #[test]
    fn a_server_that_this_computer_does_not_know_stays_on_the_list_and_is_named() {
        let net = Net::new();
        let (home, ssh) = network(&net, &["a", "b"], &["a", "b"]);
        owner::change(&ssh, &home, &names(&["a", "b"]), HOST, &add("GitHub"), net.now(), &mut OsRng, &mut Vec::new()).unwrap();
        let id = crate::control::proxy_fingerprint(&ssh.servers[1].1).unwrap();
        // Another computer of the owner, which has no record of b.
        std::fs::remove_file(home.proxies_dir().join("b")).unwrap();
        let report = owner::change(&ssh, &home, &names(&["a"]), HOST, &Change::Stop("GitHub".to_string()), net.now() + 1, &mut OsRng, &mut Vec::new()).unwrap();
        assert!(report.keys.names(&id));
        assert_eq!((took(&report), others(&report)), (names(&["a"]), vec![id[..12].to_string()]));
        assert_eq!(report.answers.end(), End::NotKnown, "nobody here knows whether the key is stopped there");
    }

    #[test]
    fn a_key_that_is_over_and_still_on_a_list_is_named_and_signed_off() {
        let net = Net::new();
        let (home, ssh) = network(&net, &["a", "b"], &["a", "b"]);
        let all = names(&["a", "b"]);
        owner::change(&ssh, &home, &all, HOST, &add("GitHub"), net.now(), &mut OsRng, &mut Vec::new()).unwrap();
        let old = list::held(&site_on(&ssh, "b"), net.now()).unwrap().unwrap();
        owner::change(&ssh, &home, &names(&["a", "b"]), HOST, &Change::Stop("GitHub".to_string()), net.now() + 1, &mut OsRng, &mut Vec::new()).unwrap();
        // Another computer signs the old list on by mistake: a and b refuse the key, and the list has it.
        let mistake = next(HOST, &old.servers, Some(&old), &Change::Servers, net.now() + 9).unwrap();
        let text = list::sign(&mistake, &net.keys, net.now(), &mut OsRng).unwrap();
        for (_, proxy) in &ssh.servers {
            list::accept(proxy, &text, net.now() + 9).unwrap();
        }
        let read = owner::read(&ssh, &home, &all, HOST, net.now() + 9).unwrap();
        assert_eq!(read.over, [("GitHub".to_string(), "a, b".to_string())]);
        assert!(read.held.unwrap().keys.is_empty());
        let mut said = Vec::new();
        let report = owner::change(&ssh, &home, &all, HOST, &Change::Stop("GitHub".to_string()), net.now() + 10, &mut OsRng, &mut said).unwrap();
        assert!(report.keys.keys.is_empty() && String::from_utf8_lossy(&said).contains("GitHub is off the list"), "{}", String::from_utf8_lossy(&said));
    }

    #[test]
    fn a_program_from_before_is_named_and_a_site_nowhere_is_refused() {
        let net = Net::new();
        let (home, ssh) = network(&net, &["a", "b"], &["a"]);
        let change = |servers: &[&str], site: &str| owner::change(&ssh, &home, &names(servers), site, &add("GitHub"), net.now(), &mut OsRng, &mut Vec::new());
        assert_eq!(change(&["b"], HOST).unwrap_err().code, "deploy-no-site");
        assert_eq!(change(&["a"], "other.example.org").unwrap_err().code, "deploy-no-site");
        ssh.old.lock().unwrap().push("a".to_string());
        let failure = change(&["a"], HOST).unwrap_err();
        assert!(failure.code == "command-old" && failure.message.contains("azproxy update a"), "{}", failure.message);
        assert!(take::tickets(&site_on(&ssh, "a")).is_empty());
    }

    #[test]
    fn a_list_that_another_key_signed_is_not_taken_over() {
        let net = Net::new();
        let (home, ssh) = network(&net, &["a"], &["a"]);
        owner::change(&ssh, &home, &names(&["a"]), HOST, &add("GitHub"), net.now(), &mut OsRng, &mut Vec::new()).unwrap();
        // The server was given to another owner: what this computer signs is refused there, and it is no longer one of its servers.
        let (public, _) = crate::records::generate_control_key(&mut OsRng).unwrap();
        crate::control::trust(&ssh.servers[0].1, &crate::records::public_text(&public), true).unwrap();
        assert_eq!(owner::change(&ssh, &home, &names(&["a"]), HOST, &add("Forgejo"), net.now() + 1, &mut OsRng, &mut Vec::new()).unwrap_err().code, "deploy-not-given");
    }
}
