use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    fixtures::{container, in_network, keyset, server_at, Keyset, SITE},
    peers::takes::tests::{leaves, moves_to},
    records::generate_control_key,
};

const NOW: u64 = 1_800_000_000;
const HOST: &str = "site.example.org";

fn text(keys: &Keyset, issued: u64) -> NetworkSite {
    NetworkSite { network: "main".to_string(), origin: crate::fixtures::ORIGIN, list: 1, host: HOST.to_string(), publisher: keys.owner.publisher(), mode: Mode::Staged, closed: false, approval: None, start: None, gone: false, issued }
}

/// A server that trusts the owner and is in the network `main`, without a site.
fn bench(owner: &SigningKeys, dir: &TempDir) -> Store {
    let store = Store::new(dir.path().join("a"));
    in_network("main", 1, owner, &[("a", &store)]);
    store
}

#[test]
fn a_text_is_written_the_one_way_and_anything_else_is_refused() {
    let site = NetworkSite { closed: true, approval: Some(ApprovedBuild { publisher: [3; 32], root: [4; 32], later: true }), ..text(&keyset(), NOW) };
    let body = site.body();
    assert_eq!(NetworkSite::parse_body(&body).unwrap(), site);
    for (from, to) in [("closed yes", "closed YES"), ("list 1\n", "list 01\n"), ("list 1\n", ""), ("mode staged", "mode later"), ("state here", "state away"), ("issued 1", "issued 01"), ("network main", "network ma in"), ("site site.", "site ../"), (" later\n", " sometimes\n"), ("azproxy-network-site 1", "azproxy-network-site 2")] {
        let bad = body.replacen(from, to, 1);
        assert_ne!(bad, body, "{from}");
        assert!(NetworkSite::parse_body(&bad).is_err(), "{to}");
    }
    assert!(NetworkSite::parse_body(&format!("{body}more\n")).is_err());
    assert!(site.says_the_same(&NetworkSite { issued: 5, list: 9, ..site.clone() }) && !site.says_the_same(&NetworkSite { closed: false, ..site.clone() }));
}

/// What the site begins with is a line only when the owner was asked, so every other text is written as before.
#[test]
fn the_answer_about_the_files_from_before_is_signed_with_the_site() {
    let plain = text(&keyset(), NOW);
    assert!(!plain.body().contains("start"));
    for start in [Start::Empty, Start::FromBefore("0f".repeat(16))] {
        let site = NetworkSite { start: Some(start), ..plain.clone() };
        assert_eq!(NetworkSite::parse_body(&site.body()).unwrap(), site);
        assert!(!site.says_the_same(&plain));
    }
    for start in ["", "from-before", "from-before 0F", "perhaps"] {
        assert!(NetworkSite::parse_body(&plain.body().replacen("state here", &format!("start {start}\nstate here"), 1)).is_err(), "{start:?}");
    }
}

#[test]
fn only_the_owner_puts_a_site_on_a_network_and_the_last_word_stays() {
    let dir = TempDir::new("azproxy-netsite");
    let (_, owner) = generate_control_key(&mut OsRng).unwrap();
    let (_, stranger) = generate_control_key(&mut OsRng).unwrap();
    let store = bench(&owner, &dir);
    let keys = keyset();
    let give = |site: &NetworkSite, keys: &SigningKeys| accept(&store, &sign(site, keys, NOW, &mut OsRng).unwrap(), NOW).map_err(|failure| failure.code);
    assert_eq!(give(&text(&keys, NOW), &stranger), Err("network-site-signature".to_string()));
    assert_eq!(give(&NetworkSite { network: "other".to_string(), origin: crate::fixtures::ORIGIN, ..text(&keys, NOW) }, &owner), Err("network-site-network".to_string()));
    assert_eq!(give(&text(&keys, NOW + 2 * MAX_SKEW_SECONDS), &owner), Err("network-site-future".to_string()));
    assert_eq!(give(&text(&keys, NOW), &owner), Ok(Taken::New(text(&keys, NOW))));
    assert_eq!(give(&text(&keys, NOW), &owner), Ok(Taken::Same(text(&keys, NOW))));
    assert_eq!(give(&NetworkSite { closed: true, ..text(&keys, NOW) }, &owner), Err("network-site-conflict".to_string()));
    assert_eq!(give(&text(&keys, NOW - 1), &owner), Err("network-site-older".to_string()));
    // a release is no such text, and the other way round
    let body = text(&keys, NOW + 5).body();
    let as_release = released::sign_body(released::DOMAIN, &body, &owner, NOW, &mut OsRng).unwrap();
    assert_eq!(accept(&store, &as_release, NOW).map_err(|failure| failure.code), Err("network-site-signature".to_string()));
    assert_eq!(list_text(&store, &crate::fixtures::no_servers("main")), format!("{HOST} {NOW}\n"));
    assert_eq!(list_text(&store, &crate::fixtures::no_servers("other")), "");
}

#[test]
fn a_site_that_was_taken_from_this_server_comes_back_by_a_later_word_only() {
    let dir = TempDir::new("azproxy-netsite");
    let (_, owner) = generate_control_key(&mut OsRng).unwrap();
    let store = bench(&owner, &dir);
    let keys = keyset();
    let give = |site: &NetworkSite| apply(&store, &sign(site, &owner, NOW, &mut OsRng).unwrap(), NOW);
    assert!(give(&text(&keys, NOW)).unwrap()[1].contains("a new site here"));
    assert!(waits_for_first(&store.site(HOST).unwrap()));
    assert_eq!(load_publisher(&store.site(HOST).unwrap()).unwrap(), Some(keys.owner.publisher()));
    control::remove_site(&store, HOST, NOW, NOW + 3).unwrap();
    assert!(held(&store, HOST).unwrap().is_none() && settle_all(&store, &Limits::default(), NOW).is_empty());
    assert_eq!(give(&text(&keys, NOW + 2)).unwrap_err().code, "network-site-older");
    assert!(store.site_names().is_empty());
    assert_eq!(give(&text(&keys, NOW + 4)).unwrap().len(), 2);
    assert_eq!(store.site_names(), [HOST]);
}

/// The power goes between the folder of a site and its publisher.
#[test]
fn a_site_that_was_begun_is_finished_at_the_next_look_and_a_full_server_says_so_once() {
    let dir = TempDir::new("azproxy-netsite");
    let (_, owner) = generate_control_key(&mut OsRng).unwrap();
    let store = bench(&owner, &dir);
    let keys = keyset();
    accept(&store, &sign(&text(&keys, NOW), &owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    store.ensure_site(HOST).unwrap();
    assert_eq!(settle_all(&store, &Limits::default(), NOW).len(), 1);
    assert!(waits_for_first(&store.site(HOST).unwrap()) && settle_all(&store, &Limits::default(), NOW).is_empty());
    let other = NetworkSite { host: "two.example.org".to_string(), ..text(&keys, NOW) };
    accept(&store, &sign(&other, &owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    let full = Limits { sites: 1, ..Limits::default() };
    let lines = settle_all(&store, &full, NOW);
    assert!(lines.len() == 1 && lines[0].contains("setting sites"), "{lines:?}");
    assert!(settle_all(&store, &full, NOW).is_empty(), "not every minute");
    assert_eq!(settle_all(&store, &Limits::default(), NOW).len(), 1, "there is room now");
}

/// A site that was here before the text keeps its versions, its mode and its publisher.
#[test]
fn a_text_changes_nothing_of_a_site_that_is_here() {
    let dir = TempDir::new("azproxy-netsite");
    let (_, owner) = generate_control_key(&mut OsRng).unwrap();
    let store = bench(&owner, &dir);
    let keys = keyset();
    let site = store.ensure_site(HOST).unwrap();
    let (bytes, _) = container(&keys, SITE, 1, &[("index.html", b"<h1>1</h1>")]);
    let path = dir.path().join("1.sdt");
    fs::write(&path, bytes).unwrap();
    crate::push::accept(&site, &Limits::default(), NOW, &path, crate::push::Put::AsSet).unwrap();
    let lines = apply(&store, &sign(&NetworkSite { publisher: [9; 32], ..text(&keys, NOW) }, &owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!((load_publisher(&site).unwrap(), Plan::load(&site).unwrap().mode), (Some(keys.owner.publisher()), Mode::Auto));
}

/// The state folder of a server that is in the network `main`, with a folder for each network.
fn server(owner: &SigningKeys, dir: &TempDir) -> PathBuf {
    let root = dir.path().join("server");
    crate::store::rooms::Base::new(&root).begin(&mut OsRng).unwrap();
    in_network("main", 1, owner, &[("a", &server_at(&root))]);
    root
}

/// The owner moved the server from the network `main` to the network `other`. What he said of the site in `main` stays there with the site: in `other` the site comes
/// and goes by the words of `other` alone, and a word of `main` is refused.
#[test]
fn a_site_comes_and_goes_by_the_words_of_the_network_that_the_server_is_in() {
    let dir = TempDir::new("azproxy-netsite");
    let (_, owner) = generate_control_key(&mut OsRng).unwrap();
    let root = server(&owner, &dir);
    let keys = keyset();
    let signed = |network: &str, issued: u64, gone: bool| sign(&NetworkSite { network: network.to_string(), gone, ..text(&keys, issued) }, &owner, NOW, &mut OsRng).unwrap();
    let give = |network: &str, issued: u64, gone: bool| apply(&server_at(&root), &signed(network, issued, gone), NOW);
    give("main", NOW + 50, false).unwrap();
    let main = server_at(&root);
    moves_to(&main, "other", 1, &owner);
    let other = server_at(&root);
    assert_ne!(main.root(), other.root());
    assert!(hosts(&other).unwrap().is_empty() && other.site_names().is_empty() && settle_all(&other, &Limits::default(), NOW).is_empty());
    assert_eq!(give("main", NOW + 60, true).unwrap_err().code, "network-site-network");
    // earlier than the word of the other network, which says nothing here
    give("other", NOW + 1, false).unwrap();
    assert_eq!(other.site_names(), [HOST]);
    let lines = give("other", NOW + 2, true).unwrap();
    assert!(lines.iter().any(|line| line.contains("took it away")) && other.site_names().is_empty(), "{lines:?}");
    assert!(settle_all(&other, &Limits::default(), NOW).is_empty() && other.site_names().is_empty());
    leaves(&other, &owner);
    let alone = server_at(&root);
    assert!(settle_all(&alone, &Limits::default(), NOW).is_empty() && alone.site_names().is_empty(), "nor does it come back when the server is in no network");
    // The word that the site is gone ended the copy from the first network too. Its folder is kept, and what the owner said in that network lies there as it was.
    assert_eq!((main.site_names(), held(&main, HOST).unwrap().map(|text| (text.gone, text.issued))), (Vec::new(), Some((false, NOW + 50))));
    assert_eq!(fs::read_dir(main.room_root().join("sites/.removed")).unwrap().count(), 1);
}

/// The network `other` had a site of this name long ago, and the owner took it away there. Then he put it on `main`, and now a server of `main` moves to `other`: its new
/// neighbours tell it the old word, and the folder of the site in `main` stays with its files.
#[test]
fn a_word_from_before_takes_no_site_away_that_the_owner_put_here_later() {
    let dir = TempDir::new("azproxy-netsite");
    let (_, owner) = generate_control_key(&mut OsRng).unwrap();
    let root = server(&owner, &dir);
    let keys = keyset();
    let signed = |network: &str, issued: u64, gone: bool| sign(&NetworkSite { network: network.to_string(), gone, ..text(&keys, issued) }, &owner, NOW, &mut OsRng).unwrap();
    let main = server_at(&root);
    apply(&main, &signed("main", NOW, false), NOW).unwrap();
    // The word is signed under list 1 of `other`, and the server comes in with list 5.
    moves_to(&main, "other", 5, &owner);
    let other = server_at(&root);
    apply(&other, &signed("other", NOW - 500, true), NOW).unwrap();
    assert!(settle_all(&other, &Limits::default(), NOW).is_empty() && other.site_names().is_empty());
    assert_eq!(main.site_names(), [HOST]);
}

/// The text cannot be read, or the marks cannot: nobody knows then that the site is gone, and it stays.
#[test]
fn a_site_stays_as_long_as_its_text_or_its_marks_cannot_be_read() {
    let dir = TempDir::new("azproxy-netsite");
    let (_, owner) = generate_control_key(&mut OsRng).unwrap();
    let store = bench(&owner, &dir);
    let keys = keyset();
    let signed = |issued: u64, gone: bool| sign(&NetworkSite { gone, ..text(&keys, issued) }, &owner, NOW, &mut OsRng).unwrap();
    let look = || settle_all(&store, &Limits::default(), NOW);
    let main = crate::fixtures::no_servers("main");
    apply(&store, &signed(NOW, false), NOW).unwrap();
    let path = file(&store, HOST);
    // a folder in its place is an error of the disk for whoever reads it
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(apply(&store, &signed(NOW + 2, true), NOW).is_err());
    assert!(held(&store, HOST).is_err() && is_wanted(&store, &main, HOST, NOW + 9).is_err());
    assert!(look().len() == 1 && look().is_empty(), "said once");
    assert_eq!(store.site_names(), [HOST]);
    // damaged: it is asked for anew, and the next one takes its place
    fs::remove_dir(&path).unwrap();
    fs::write(&path, "azproxy-netw").unwrap();
    assert_eq!((look().len(), store.site_names()), (1, vec![HOST.to_string()]));
    assert_eq!(list_text(&store, &main), "");
    assert!(is_wanted(&store, &main, HOST, NOW).unwrap());
    accept(&store, &signed(NOW + 3, true), NOW).unwrap();
    // now it says that the site is gone, and the marks cannot be read
    let marks = marks_file(&store, HOST);
    fs::create_dir_all(marks.parent().unwrap()).unwrap();
    fs::write(&marks, "take 5\n").unwrap();
    assert_eq!((look().len(), store.site_names()), (1, vec![HOST.to_string()]));
    fs::remove_file(&marks).unwrap();
    assert!(look()[0].contains("took it away") && store.site_names().is_empty());
}

/// The text of the network that the server is in cannot be read: it may say that the site is here, and the site stays until the next text takes its place.
#[test]
fn a_site_stays_while_the_word_of_its_own_network_cannot_be_read() {
    let dir = TempDir::new("azproxy-netsite");
    let (_, owner) = generate_control_key(&mut OsRng).unwrap();
    let store = bench(&owner, &dir);
    let keys = keyset();
    let signed = |issued: u64, gone: bool| sign(&NetworkSite { gone, ..text(&keys, issued) }, &owner, NOW, &mut OsRng).unwrap();
    apply(&store, &signed(NOW, false), NOW).unwrap();
    fs::write(file(&store, HOST), "azproxy-netw").unwrap();
    assert_eq!((settle_all(&store, &Limits::default(), NOW).len(), store.site_names()), (1, vec![HOST.to_string()]));
    let lines = apply(&store, &signed(NOW + 1, true), NOW).unwrap();
    assert!(lines.iter().any(|line| line.contains("took it away")) && store.site_names().is_empty(), "{lines:?}");
}

/// The order of the owner to this server holds, whatever lies in its files, and a text that can be read again later does not bring the site back.
#[test]
fn an_order_to_this_server_holds_when_its_files_cannot_be_read() {
    let dir = TempDir::new("azproxy-netsite");
    let (_, owner) = generate_control_key(&mut OsRng).unwrap();
    let store = bench(&owner, &dir);
    let signed = sign(&text(&keyset(), NOW), &owner, NOW, &mut OsRng).unwrap();
    apply(&store, &signed, NOW).unwrap();
    let main = file(&store, HOST);
    fs::remove_file(&main).unwrap();
    fs::create_dir(&main).unwrap();
    fs::create_dir_all(marks_file(&store, HOST).parent().unwrap()).unwrap();
    fs::write(marks_file(&store, HOST), "take 5\n").unwrap();
    control::remove_site(&store, HOST, NOW + 9, NOW + 9).unwrap();
    assert!(store.site_names().is_empty() && main.is_dir());
    assert_eq!(super::marks(&store, HOST).unwrap().take, NOW + 10);
    fs::remove_dir(&main).unwrap();
    fs::write(&main, &signed).unwrap();
    assert!(settle_all(&store, &Limits::default(), NOW + 20).is_empty() && store.site_names().is_empty());
}

/// More texts than one answer holds: the sites that are there come first.
#[test]
fn the_sites_that_are_there_are_told_before_those_that_are_gone() {
    let dir = TempDir::new("azproxy-netsite");
    let (_, owner) = generate_control_key(&mut OsRng).unwrap();
    let store = bench(&owner, &dir);
    let keys = keyset();
    for (host, gone, issued) in [("a.test", true, NOW), ("b.test", true, NOW + 2), ("z.test", false, NOW - 9)] {
        let site = NetworkSite { host: host.to_string(), gone, ..text(&keys, issued) };
        accept(&store, &sign(&site, &owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    }
    assert_eq!(list_text(&store, &crate::fixtures::no_servers("main")), format!("z.test {}\nb.test {}\na.test {NOW}\n", NOW - 9, NOW + 2));
}

/// The word that a site is gone reaches a server that never had it. What the owner puts there by hand later stays.
#[test]
fn a_word_that_a_site_is_gone_does_not_take_a_later_site_of_that_name() {
    let dir = TempDir::new("azproxy-netsite");
    let (_, owner) = generate_control_key(&mut OsRng).unwrap();
    let store = bench(&owner, &dir);
    let keys = keyset();
    apply(&store, &sign(&NetworkSite { gone: true, ..text(&keys, NOW) }, &owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    store.ensure_site(HOST).unwrap();
    assert!(settle_all(&store, &Limits::default(), NOW).is_empty());
    assert_eq!(store.site_names(), [HOST]);
}

/// The power goes after the marks and before the folder of the site is moved.
#[test]
fn a_removal_that_was_cut_off_is_finished_at_the_next_look() {
    let dir = TempDir::new("azproxy-netsite");
    let (_, owner) = generate_control_key(&mut OsRng).unwrap();
    let store = bench(&owner, &dir);
    let keys = keyset();
    apply(&store, &sign(&text(&keys, NOW), &owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    accept(&store, &sign(&NetworkSite { gone: true, ..text(&keys, NOW + 1) }, &owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    forget(&store, HOST, NOW + 1).unwrap();
    assert_eq!(store.site_names(), [HOST]);
    assert_eq!(settle_all(&store, &Limits::default(), NOW).len(), 1);
    assert!(store.site_names().is_empty());
}

#[cfg(feature = "install")]
#[test]
fn the_owner_signs_a_site_once_and_again_when_something_changed() {
    use std::sync::Mutex;

    use azworkspace_core::{ssh, words::Outcome};

    /// The server behind the ssh of the owner: each script is `azproxy apply` with the text that it carries.
    struct Reached<'a> {
        store: &'a Store,
        key: ssh::HostKey,
        given: Mutex<Vec<u64>>,
    }

    impl ssh::SshTransport for Reached<'_> {
        fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<ssh::HostKey> {
            Ok(self.key.clone())
        }

        fn run(&self, _target: &ssh::Target, script: &str, _timeout: std::time::Duration) -> Outcome<ssh::Output> {
            let start = script.find(HEADER).unwrap();
            let end = start + script[start..].find("\nsig ").unwrap() + 1;
            let text = &script[start..end + script[end..].find('\n').unwrap() + 1];
            self.given.lock().unwrap().push(NetworkSite::parse_body(released::body_of(text).unwrap()).unwrap().issued);
            let (code, lines) = match apply(self.store, text, NOW) {
                Ok(lines) => (0, lines),
                Err(failure) => (failure.exit, vec![format!("azproxy: {}", failure.message)]),
            };
            let said: String = lines.iter().map(|line| format!("AZ-LINE={line}\n")).collect();
            crate::scripted::output(0, &format!("AZ-RC={code}\n{said}"), "")
        }

        fn copy_file(&self, _target: &ssh::Target, _local: &Path, _remote: &str, _timeout: std::time::Duration) -> Outcome<()> {
            unreachable!("the text is in the script")
        }
    }

    let dir = TempDir::new("azproxy-netsite");
    let home = crate::home::Home::new(dir.path().join("owner"));
    let owner = home.control_keys(true).unwrap().keys;
    crate::fixtures::keep_list(&home, &crate::fixtures::no_servers("main"), &owner);
    let store = bench(&owner, &dir);
    let record = crate::home::ProxyRecord { name: "a".to_string(), login: "deploy@192.0.2.10".to_string(), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: vec![4; 32], link: crate::fixtures::link(4), version: "azproxy_0.3.0".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System };
    home.save_record(&record).unwrap();
    let ssh = Reached { key: crate::scripted::Scripted::on("192.0.2.10", 22, 1).key, store: &store, given: Mutex::new(Vec::new()) };
    ssh::pin(&home.known_hosts(), &ssh.key).unwrap();
    let keys = keyset();
    let servers = ["a".to_string()];
    let say = |site: &NetworkSite, now: u64| tell(&ssh, &home, site, &servers, now, &mut OsRng, &mut Vec::new()).unwrap();
    assert_eq!(say(&text(&keys, NOW), NOW), Some(servers.to_vec()));
    assert_eq!(say(&text(&keys, NOW + 60), NOW + 60), None, "the servers know it");
    // The owner takes the site away: the record of that comes first, then the word for the network.
    control::remove_site(&store, HOST, NOW + 70, NOW + 70).unwrap();
    let gone = NetworkSite { gone: true, ..text(&keys, NOW + 70) };
    assert_eq!(say(&gone, NOW + 70), Some(servers.to_vec()));
    assert!(held(&store, HOST).unwrap().is_some_and(|held| held.gone) && store.site_names().is_empty());
    // Taken from one server after that: the note says still that the network does not have it.
    forget_last(&home, "main", HOST).unwrap();
    assert_eq!(last(&home, "main", HOST).unwrap().map(|site| site.gone), Some(true));
    assert_eq!(say(&text(&keys, NOW + 71), NOW + 71), Some(servers.to_vec()));
    assert_eq!(store.site_names(), [HOST]);
    assert_eq!(last(&home, "main", HOST).unwrap().map(|site| site.gone), Some(false));
    // Taken from this server alone: the next deploy says it again, though this computer said it before.
    control::remove_site(&store, HOST, NOW + 80, NOW + 80).unwrap();
    assert_eq!(say(&text(&keys, NOW + 81), NOW + 81), None);
    forget_last(&home, "main", HOST).unwrap();
    assert_eq!(say(&text(&keys, NOW + 81), NOW + 81), Some(servers.to_vec()));
    assert_eq!(store.site_names(), [HOST]);
    // No server takes the word that the site is gone: it is noted, and said again at the next try.
    let gone = NetworkSite { gone: true, ..text(&keys, NOW + 82) };
    assert_eq!(tell(&ssh, &home, &gone, &[], NOW + 82, &mut OsRng, &mut Vec::new()).unwrap(), Some(Vec::new()));
    assert_eq!(last(&home, "main", HOST).unwrap().map(|site| site.gone), Some(true));
    assert_eq!(say(&gone, NOW + 83), Some(servers.to_vec()));
    assert!(store.site_names().is_empty());
    assert_eq!(say(&text(&keys, NOW + 84), NOW + 84), Some(servers.to_vec()));
    // The network was deleted and founded again: what was said to the one from before does not count in it, whatever it says.
    let again = crate::serverlist::ServerList { origin: [9; 16], ..crate::fixtures::no_servers("main") };
    crate::fixtures::keep_list(&home, &again, &home.control_keys(false).unwrap().keys);
    assert_eq!(last(&home, "main", HOST).unwrap(), None);
    crate::fixtures::keep_list(&home, &crate::fixtures::no_servers("main"), &home.control_keys(false).unwrap().keys);
    assert!(last(&home, "main", HOST).unwrap().is_some());
    // Another computer of the owner has a clock that is ahead: this command is the last word all the same.
    accept(&store, &sign(&NetworkSite { closed: true, ..text(&keys, NOW + 3_600) }, &owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    assert_eq!(say(&NetworkSite { mode: Mode::Auto, ..text(&keys, NOW + 90) }, NOW + 90), Some(servers.to_vec()));
    assert_eq!(held(&store, HOST).unwrap().map(|held| (held.issued, held.closed)), Some((NOW + 3_601, false)));
    let given = ssh.given.lock().unwrap().clone();
    assert!(given.windows(2).all(|two| two[0] < two[1]), "{given:?}");
}

/// The site is closed in `main` and open in another network, which wrote the note about its settings last. RED when the next text for `main` says that it is open: a
/// server that joins `main` would show it before it has the settings.
#[cfg(feature = "install")]
#[test]
fn a_site_that_is_closed_in_its_network_stays_closed_in_the_next_text() {
    use crate::visitor::known::{self, Known};
    let dir = TempDir::new("azproxy-netsite-closed");
    let home = crate::home::Home::new(dir.path());
    let owner = home.control_keys(true).unwrap().keys;
    crate::fixtures::keep_list(&home, &crate::fixtures::no_servers("main"), &owner);
    crate::fixtures::keep_list(&home, &ServerList { origin: [0x0b; 16], ..crate::fixtures::no_servers("other") }, &owner);
    let closed = |network: &str| stays_closed(&home, network, HOST);
    assert!(!closed("main"));
    known::note(&home, HOST, &Known::Out).unwrap();
    let before = NetworkSite { closed: true, ..text(&keyset(), NOW) };
    note(&home, &before).unwrap();
    assert_eq!((closed("main"), closed("other")), (true, false));
    // The owner opened it here, or took it away.
    note(&home, &NetworkSite { closed: false, ..before.clone() }).unwrap();
    assert!(!closed("main"));
    note(&home, &NetworkSite { gone: true, ..before.clone() }).unwrap();
    assert!(!closed("main"));
    std::fs::write(home.notes_of(&before.origin).site_file(HOST), "torn").unwrap();
    assert!(closed("main"));
}
