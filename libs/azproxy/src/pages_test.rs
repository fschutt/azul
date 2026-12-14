use azlin_sdt::{network::Network, BridgeKey, Container, OpenOptions, Suite};
use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::home::ProxyRecord;

struct Bench {
    dir: TempDir,
    folder: PathBuf,
    home: Home,
    keys: Vec<BridgeKey>,
}

fn bench() -> Bench {
    let dir = TempDir::new("azproxy-pages");
    let home = Home::new(dir.path().join("home"));
    let mut keys = Vec::new();
    let mut network = Network::new("main").unwrap();
    for name in ["one", "two"] {
        let bridge = BridgeKey::generate(Suite::DEFAULT, &mut OsRng).unwrap();
        home.save_record(&ProxyRecord { name: name.to_string(), login: "deploy@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "127.0.0.1".to_string(), port: 8080, bridge_public: bridge.slot_public(), version: "v".to_string(), object: None, drive: None, publisher: None, instance: None }).unwrap();
        network.add(name).unwrap();
        keys.push(bridge);
    }
    home.save_network(&network).unwrap();
    std::fs::create_dir_all(dir.path().join("site")).unwrap();
    std::fs::write(dir.path().join("site/index.html"), b"<h1>one</h1>").unwrap();
    let folder = dir.path().join("site");
    Bench { dir, folder, home, keys }
}

fn request<'a>(bench: &'a Bench, out: &'a Path, version: u64) -> PackRequest<'a> {
    PackRequest { folder: &bench.folder, out, network: "main", site: "pages.test", version: Some(version), name: None, allow: Vec::new(), now: 1_800_000_000 }
}

#[test]
fn a_folder_is_packed_for_every_proxy_of_a_network_and_the_build_is_listed_by_its_number() {
    let bench = bench();
    let out = bench.dir.path().join("pages.sdt");
    let made = pack(&bench.home, &request(&bench, &out, 7), &mut OsRng).unwrap();
    assert_eq!((made.files, made.version, made.proxies), (1, 7, 2));
    for key in &bench.keys {
        let container = Container::open(std::fs::read(&out).unwrap(), &key.slot_secret, &OpenOptions::default()).unwrap();
        assert_eq!((container.version(), container.root()), (7, made.root));
    }
    assert_eq!(builds::root_of(&bench.home, "pages.test", 7).unwrap(), made.root);
    let again = pack(&bench.home, &request(&bench, &out, 8), &mut OsRng).unwrap();
    assert_eq!(again.site_id, made.site_id, "the network keeps one id for the site");
}

#[test]
fn a_secret_is_refused_unless_named_and_a_bad_site_or_network_is_refused_before_a_file_is_made() {
    let bench = bench();
    std::fs::write(bench.folder.join(".env"), b"KEY=1").unwrap();
    let out = bench.dir.path().join("pages.sdt");
    let refused = pack(&bench.home, &request(&bench, &out, 1), &mut OsRng).unwrap_err();
    assert_eq!((refused.exit, refused.code.as_str()), (2, "sdt-secret-name"));
    assert!(!out.exists());
    let named = PackRequest { allow: vec![".env".to_string()], ..request(&bench, &out, 1) };
    pack(&bench.home, &named, &mut OsRng).unwrap();
    assert!(out.is_file());
    assert_eq!(pack(&bench.home, &PackRequest { site: "A B", ..request(&bench, &out, 2) }, &mut OsRng).unwrap_err().exit, 64);
    assert_eq!(pack(&bench.home, &PackRequest { network: "nope", ..request(&bench, &out, 2) }, &mut OsRng).unwrap_err().exit, 2);
}

#[test]
fn a_local_pack_opens_with_the_throwaway_key_of_this_computer_and_keeps_it() {
    let bench = bench();
    let out = bench.dir.path().join("local.sdt");
    let local = LocalRequest { folder: &bench.folder, out: &out, version: Some(4), name: Some("Debug"), allow: Vec::new(), now: 1_800_000_000 };
    let made = pack_local(&bench.home, &local, &mut OsRng).unwrap();
    assert_eq!((made.files, made.version, made.proxies, made.epoch), (1, 4, 1, 0));
    let key = Store::new(local_state(&bench.home)).bridge_key().unwrap();
    let container = Container::open(std::fs::read(&out).unwrap(), &key.slot_secret, &OpenOptions::default()).unwrap();
    assert_eq!((container.version(), container.manifest().name.as_str(), container.root()), (4, "Debug", made.root));
    assert_eq!(container.signed_by(), Some(bench.home.owner_keys(false).unwrap().publisher()));
    // The same key the second time, and a file of this key does not open with the key of a proxy.
    assert_eq!(local_public(&bench.home).unwrap(), Store::new(local_state(&bench.home)).bridge_public().unwrap());
    let again = pack_local(&bench.home, &LocalRequest { version: Some(5), ..local }, &mut OsRng).unwrap();
    assert_eq!(again.site_id, made.site_id);
    assert!(Container::open(std::fs::read(&out).unwrap(), &bench.keys[0].slot_secret, &OpenOptions::default()).is_err());
    assert!(builds::read(&bench.home, LOCAL_SITE).unwrap().is_empty(), "a local file is in no list of builds");
}

#[cfg(feature = "install")]
mod remote {
    use azworkspace_core::{ssh::pin, words::Outcome};

    use super::*;
    use crate::scripted::{output, Scripted};

    type Answers = Vec<Outcome<azworkspace_core::ssh::Output>>;

    fn pinned(bench: &Bench, answers: Answers) -> Scripted {
        let ssh = Scripted::new(1).answering(answers);
        pin(&bench.home.known_hosts(), &ssh.key).unwrap();
        ssh
    }

    fn took(note: &str) -> Answers {
        vec![output(0, "STAGE=ok\n", ""), output(0, &format!("AZ-RC=0\nAZ-NOTE={note}\nAZ-SITE=pages.test\nAZ-STATE=changed\n"), "")]
    }

    #[test]
    fn a_push_goes_to_every_proxy_in_turn_and_a_proxy_that_refuses_is_a_row_not_a_failure() {
        let bench = bench();
        let out = bench.dir.path().join("pages.sdt");
        pack(&bench.home, &request(&bench, &out, 1), &mut OsRng).unwrap();
        let mut answers = took("accepted: version 1 is live (1 files)");
        answers.extend([output(0, "STAGE=ok\n", ""), output(0, "AZ-RC=2\nAZ-NOTE=azproxy: the file is not for the key of this proxy\nAZ-STATE=changed\n", "")]);
        let ssh = pinned(&bench, answers);
        let report = push(&bench.home, &ssh, "main", "pages.test", &out, &mut OsRng).unwrap();
        assert_eq!(report.network, "main");
        assert_eq!(report.proxies.iter().map(|proxy| (proxy.name.as_str(), proxy.ok)).collect::<Vec<_>>(), [("one", true), ("two", false)]);
        assert_eq!(report.proxies[0].lines, ["one (site pages.test): accepted: version 1 is live (1 files)", "Next: azproxy status --proxy one --site pages.test"]);
        assert!(report.proxies[1].failure.as_deref().is_some_and(|why| why.contains("refused") && why.contains("not for the key")), "{:?}", report.proxies[1]);
        assert!(!report.all_ok());
        assert_eq!(ssh.copies().len(), 2);
    }

    #[test]
    fn a_push_for_a_network_that_is_not_there_or_a_site_that_is_none_is_a_failure_of_the_call() {
        let bench = bench();
        let out = bench.dir.path().join("pages.sdt");
        pack(&bench.home, &request(&bench, &out, 1), &mut OsRng).unwrap();
        let ssh = pinned(&bench, Vec::new());
        assert_eq!(push(&bench.home, &ssh, "nope", "pages.test", &out, &mut OsRng).unwrap_err().exit, 2);
        assert_eq!(push(&bench.home, &ssh, "main", "A B", &out, &mut OsRng).unwrap_err().exit, 64);
        assert!(ssh.scripts().is_empty(), "nothing was asked of a server");
    }

    fn applied() -> Answers {
        vec![output(0, "AZ-RC=0\nAZ-LINE=applied page seq 3\nAZ-LINE=1 applied, 0 refused\nAZ-STATE=changed\n", "")]
    }

    #[test]
    fn the_mode_and_a_rollout_are_signed_for_each_proxy_and_a_build_this_computer_did_not_make_is_refused() {
        let bench = bench();
        bench.home.control_keys(true).unwrap();
        let out = bench.dir.path().join("pages.sdt");
        pack(&bench.home, &request(&bench, &out, 1), &mut OsRng).unwrap();
        std::fs::write(bench.folder.join("index.html"), b"<h1>two</h1>").unwrap();
        pack(&bench.home, &request(&bench, &out, 2), &mut OsRng).unwrap();
        let mut answers = applied();
        answers.extend(applied());
        let ssh = pinned(&bench, answers);
        let report = set_mode(&bench.home, &ssh, "main", "pages.test", Mode::Staged, 1_800_000_000, &mut OsRng).unwrap();
        assert!(report.all_ok(), "{report:?}");
        assert_eq!(report.proxies[0].lines, ["one: applied page seq 3", "one: 1 applied, 0 refused"]);
        assert_eq!(ssh.scripts().len(), 2);
        assert!(ssh.scripts().iter().all(|script| script.contains("azproxy-records 1")), "{:?}", ssh.scripts());
        let mut more = applied();
        more.extend(applied());
        *ssh.answers.lock().unwrap() = more;
        let rolled = rollout(&bench.home, &ssh, "main", "pages.test", 2, Some(1), 5, 1_800_000_001, &mut OsRng).unwrap();
        assert!(rolled.all_ok() && rolled.proxies.len() == 2, "{rolled:?}");
        assert_eq!(ssh.scripts().len(), 4);
        for (what, result) in [
            ("a share over 100", rollout(&bench.home, &ssh, "main", "pages.test", 2, Some(1), 101, 1, &mut OsRng)),
            ("no old build below 100", rollout(&bench.home, &ssh, "main", "pages.test", 2, None, 50, 1, &mut OsRng)),
            ("the same build twice", rollout(&bench.home, &ssh, "main", "pages.test", 2, Some(2), 50, 1, &mut OsRng)),
        ] {
            assert_eq!(result.unwrap_err().exit, 64, "{what}");
        }
        let unknown = rollout(&bench.home, &ssh, "main", "pages.test", 99, Some(1), 50, 1, &mut OsRng).unwrap_err();
        assert_eq!((unknown.exit, unknown.code.as_str()), (2, "unknown-version"));
        assert_eq!(ssh.scripts().len(), 4, "a refusal here asks no server");
    }

    #[test]
    fn a_computer_without_a_control_key_cannot_send_records_and_the_message_says_so() {
        let bench = bench();
        let ssh = pinned(&bench, Vec::new());
        let failure = set_mode(&bench.home, &ssh, "main", "pages.test", Mode::Auto, 1, &mut OsRng).unwrap_err();
        assert!(failure.exit != 0, "{}", failure.message);
        assert!(ssh.scripts().is_empty());
    }
}
