use azlin_sdt::{
    network::Network,
    sdtfile::{self, OpenOptions, SdtFile},
    BridgeKey, Limits as SdtLimits, Suite,
};
use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::{builds, home::ProxyRecord, store::Store};

struct Bench {
    dir: TempDir,
    folder: PathBuf,
    home: Home,
}

const SITE_FILE: &str = "{ \"format\": 3, \"site\": { \"name\": \"Pages\", \"hosts\": [\"pages.test\"], \"kind\": \"static\" } }";

fn bench() -> Bench {
    let dir = TempDir::new("azproxy-pages");
    let home = Home::new(dir.path().join("home"));
    let mut network = Network::new("main").unwrap();
    for name in ["one", "two"] {
        let bridge = BridgeKey::generate(Suite::DEFAULT, &mut OsRng).unwrap();
        home.save_record(&ProxyRecord { name: name.to_string(), login: "deploy@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "127.0.0.1".to_string(), port: 8080, link: Some(crate::fixtures::link_beside(&crate::records::fingerprint(&bridge.slot_public()))), bridge_public: bridge.slot_public(), version: "v".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System }).unwrap();
        network.add(name).unwrap();
    }
    home.save_network(&network).unwrap();
    std::fs::create_dir_all(dir.path().join("site")).unwrap();
    std::fs::write(dir.path().join("site/azproxy.json"), SITE_FILE).unwrap();
    std::fs::write(dir.path().join("site/index.html"), b"<h1>one</h1>").unwrap();
    let folder = dir.path().join("site");
    Bench { dir, folder, home }
}

fn request<'a>(bench: &'a Bench, out: &'a Path, version: u64) -> PackRequest<'a> {
    PackRequest { folder: &bench.folder, out, version: Some(version), allow: &[], now: 1_800_000_000, valid_days: None, php: crate::packager::PhpRequest::default() }
}

/// The file at `path`, opened as a proxy opens it (no key is needed: nothing in it is sealed).
fn opened(path: &Path) -> SdtFile {
    sdtfile::open(&std::fs::read(path).unwrap(), &OpenOptions { limits: SdtLimits::default(), program_version: env!("CARGO_PKG_VERSION").to_string(), publisher: None }).unwrap()
}

#[test]
fn a_folder_is_packed_with_the_owner_key_and_the_build_is_listed_by_its_number() {
    let bench = bench();
    let out = bench.dir.path().join("pages.sdt");
    let built = pack(&bench.home, &request(&bench, &out, 7), &mut OsRng).unwrap();
    let made = &built.made;
    assert_eq!((made.files, made.version), (1, 7));
    let file = opened(&out);
    assert_eq!((file.build_id, file.meta.generated.as_ref().unwrap().version), (made.build_id, 7));
    assert_eq!(file.sig.publisher, bench.home.owner_keys(false).unwrap().publisher());
    assert_eq!(builds::root_of(&bench.home, "pages.test", 7).unwrap(), made.build_id);
    let again = pack(&bench.home, &request(&bench, &out, 8), &mut OsRng).unwrap();
    assert_eq!(again.made.site_id, made.site_id, "a host keeps one id for its site");
}

#[test]
fn a_secret_is_refused_unless_named_and_no_file_is_made_for_a_refusal() {
    let bench = bench();
    std::fs::write(bench.folder.join(".env"), b"KEY=1").unwrap();
    let out = bench.dir.path().join("pages.sdt");
    let refused = pack(&bench.home, &request(&bench, &out, 1), &mut OsRng).unwrap_err();
    assert_eq!((refused.exit, refused.code.as_str()), (2, "sdt-secret-name"));
    assert!(!out.exists());
    let allow = [".env".to_string()];
    let named = PackRequest { allow: &allow, ..request(&bench, &out, 1) };
    pack(&bench.home, &named, &mut OsRng).unwrap();
    assert!(out.is_file());
}

#[test]
fn a_local_pack_is_signed_by_the_owner_key_and_the_site_keeps_one_id_and_no_build_is_listed() {
    let bench = bench();
    let out = bench.dir.path().join("local.sdt");
    let local = LocalRequest { folder: &bench.folder, out: &out, allow: Vec::new(), now: 1_800_000_000 };
    let made = pack_local(&bench.home, &local, &mut OsRng).unwrap();
    assert_eq!((made.files, made.version), (1, 1_800_000_000));
    let file = opened(&out);
    assert_eq!((file.build_id, file.sig.publisher), (made.build_id, bench.home.owner_keys(false).unwrap().publisher()));
    let again = pack_local(&bench.home, &LocalRequest { now: 1_800_000_005, ..local }, &mut OsRng).unwrap();
    assert_eq!((again.site_id, again.version), (made.site_id, 1_800_000_005));
    assert!(builds::read(&bench.home, LOCAL_SITE).unwrap().is_empty() && builds::read(&bench.home, "pages.test").unwrap().is_empty(), "a local file is in no list of builds");
    assert_eq!(local_state(&bench.home), bench.home.dir().join("serve"));
    let _ = Store::new(local_state(&bench.home));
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
        // Each server says first that the site has no sign-in settings.
        let open = || output(0, "azproxy-access-raw 1 none\n", "");
        let mut answers = vec![open()];
        answers.extend(took("accepted: version 1 is live (1 files)"));
        answers.extend([open(), output(0, "STAGE=ok\n", ""), output(0, "AZ-RC=2\nAZ-NOTE=azproxy: the file is not for the key of this proxy\nAZ-STATE=changed\n", "")]);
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
        // the two records, and the release that the two tell a server that was off
        assert_eq!(ssh.scripts().len(), 6);
        assert!(ssh.scripts()[4..].iter().all(|script| script.contains("azproxy-release 1") && script.contains("issued 1800000001")));
        for (what, result) in [
            ("a share over 100", rollout(&bench.home, &ssh, "main", "pages.test", 2, Some(1), 101, 1, &mut OsRng)),
            ("no old build below 100", rollout(&bench.home, &ssh, "main", "pages.test", 2, None, 50, 1, &mut OsRng)),
            ("the same build twice", rollout(&bench.home, &ssh, "main", "pages.test", 2, Some(2), 50, 1, &mut OsRng)),
        ] {
            assert_eq!(result.unwrap_err().exit, 64, "{what}");
        }
        let unknown = rollout(&bench.home, &ssh, "main", "pages.test", 99, Some(1), 50, 1, &mut OsRng).unwrap_err();
        assert_eq!((unknown.exit, unknown.code.as_str()), (2, "unknown-version"));
        assert_eq!(ssh.scripts().len(), 6, "a refusal here asks no server");
    }

    /// The site lives on `one` and is new on `two`, which has no database address.
    #[test]
    fn a_server_that_is_new_for_a_site_goes_on_with_it_when_the_site_lives_on_a_file() {
        for (word, goes_on) in [(format!(" {}", crate::app_database::ON_A_FILE), true), (String::new(), false)] {
            let bench = bench();
            bench.home.control_keys(true).unwrap();
            let out = bench.dir.path().join("pages.sdt");
            pack(&bench.home, &request(&bench, &out, 1), &mut OsRng).unwrap();
            let mut answers = vec![output(0, &format!("AZ-RC=0\nAZ-LINE=applied rollout seq 3: site pages.test: everyone gets the new version (100%){word}\nAZ-STATE=changed\n"), "")];
            answers.push(output(0, "AZ-RC=2\nAZ-LINE=refused: it stays a preview, because its app keeps its database in a file on this server (site-needs-database)\nAZ-STATE=changed\n", ""));
            answers.extend(applied());
            answers.extend(applied());
            let ssh = pinned(&bench, answers);
            let report = rollout(&bench.home, &ssh, "main", "pages.test", 1, None, 100, 1_800_000_000, &mut OsRng).unwrap();
            assert_eq!(report.proxies.iter().map(|proxy| proxy.ok).collect::<Vec<_>>(), [true, goes_on], "{report:?}");
            assert_eq!(report.proxies[1].lines.last().unwrap().contains("follows the release"), goes_on);
            let releases: Vec<String> = ssh.scripts().into_iter().filter(|script| script.contains("azproxy-release 1")).collect();
            assert_eq!(releases.len(), if goes_on { 2 } else { 1 });
            assert!(releases.iter().all(|script| script.contains("database file") == goes_on));
        }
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
