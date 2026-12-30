use super::*;
use crate::{
    outcome::End,
    serving::Gives,
    sitelist::{Monitor, PreviewInfo, ProxySites, VersionRef},
};

const HOST: &str = "a.test";
static QUICK: Patience = Patience { soon: Duration::from_millis(40), ready: Duration::from_millis(400), pause: Duration::from_millis(5) };

fn root(version: u64) -> [u8; 32] {
    [u8::try_from(version).unwrap(); 32]
}

fn named(version: u64) -> VersionRef {
    VersionRef { version, root: hex(&root(version)) }
}

/// A server that gives `gives` and holds the versions `kept` beside it.
fn row(gives: Option<Gives>, live: u64, kept: &[u64]) -> SiteInfo {
    SiteInfo { host: HOST.to_string(), mode: "staged".to_string(), live: Some(named(live)), staged: kept.iter().filter(|one| **one > live).map(|one| named(*one)).collect(), older: kept.iter().filter(|one| **one < live).map(|one| named(*one)).collect(), highest: 0, with_setup: Vec::new(), rollout: None, previews: PreviewInfo::default(), bytes: 1, changed: 1, follows: None, certificate: None, problem: None, publisher: None, approval: None, pinned: false, paused: None, memory_index_bytes: 0, memory_body_bytes: 0, app_cache_bytes: 0, services: crate::service_state::Services::default(), monitor: Monitor { gives: gives.map_or(Runs::NoServer, Runs::Gives), ..Monitor::default() } }
}

fn live(version: u64) -> Gives {
    Gives { live: Some((version, root(version))), ..Gives::default() }
}

fn server(name: &str, sites: Result<Vec<SiteInfo>, String>) -> ProxySites {
    ProxySites { proxy: name.to_string(), address: String::new(), sites, memory: None, peers: None, disk: None, before: Ok(Vec::new()) }
}

/// The rows after a command that all of `servers` took, when a look finds what `found` gives for the number of the look.
fn after(servers: &[&str], want: &Want<'_>, mut found: impl FnMut(usize, &str) -> Result<Vec<SiteInfo>, String>) -> (Answers<()>, Vec<Vec<String>>) {
    let mut asked: Vec<Vec<String>> = Vec::new();
    let answers = settle(Answers::ask(servers, |_| Answer::Done(())), want, &QUICK, &mut |names| {
        asked.push(names.to_vec());
        let number = asked.len();
        Ok(Listing { proxies: names.iter().map(|name| server(name, found(number, name))).collect() })
    });
    (answers, asked)
}

/// The fault that this module is for: b never had v4, so a rollback changes nothing there, and both servers wrote the record.
#[test]
fn a_rollback_to_a_version_that_one_server_lacks_is_not_done_for_everybody() {
    let numbers = [(4, root(4))];
    let want = Want { host: HOST, everybody: Some(root(4)), numbers: &numbers, ..Want::default() };
    let (answers, _) = after(&["a", "b"], &want, |_, name| Ok(vec![if name == "a" { row(Some(live(4)), 4, &[5]) } else { row(Some(live(5)), 5, &[]) }]));
    assert!(answers.all_done().is_none());
    assert_eq!(answers.end(), End::NotDone);
    let words = words_of(HOST, &answers);
    assert!(words.contains("done on a, and not on every server") && words.contains("b: not done: v4 is not on this server, so it goes on with v5"), "{words}");
}

#[test]
fn a_server_that_does_not_run_gives_nobody_anything() {
    let want = Want { host: HOST, everybody: Some(root(5)), ..Want::default() };
    let (answers, _) = after(&["a"], &want, |_, _| Ok(vec![row(None, 5, &[])]));
    assert_eq!(answers.end(), End::NotDone, "the file is there, and no program");
    assert!(words_of(HOST, &answers).contains("azproxy does not run there"));
    // one that starts again is asked again
    let (answers, asked) = after(&["a"], &want, |round, _| Ok(vec![row((round > 1).then(|| live(5)), 5, &[])]));
    assert!(answers.all_done().is_some() && asked.len() > 1, "{answers:?}");
}

/// The same server, whose app says this of the version.
fn with_app(row: SiteInfo, version: u64, word: Word, note: &str) -> SiteInfo {
    SiteInfo { services: crate::service_state::Services { app: Some(ServiceState::new(1, word, version, note)), ..Default::default() }, ..row }
}

/// "live for everybody", and visitors got 503: nobody had set the password that the app waits for.
#[test]
fn a_version_whose_app_lacks_a_secret_is_not_live() {
    let want = Want { host: HOST, everybody: Some(root(5)), ..Want::default() };
    let (answers, asked) = after(&["a", "b"], &want, |_, name| Ok(vec![with_app(row(Some(live(5)), 5, &[]), 5, Word::NoSecret, if name == "a" { "DB_PASSWORD" } else { "DB_PASSWORD, DB_URL" })]));
    assert_eq!((answers.end(), asked.len()), (End::NotDone, 1), "it does not come by itself");
    assert!(words_of(HOST, &answers).contains("a: not done: not live yet: DB_PASSWORD is not set"), "{}", words_of(HOST, &answers));
    assert_eq!(unset_secrets(&answers), ["DB_PASSWORD", "DB_URL"]);
    assert!(is_out(&answers), "the certificate and the rest go on");
    // The server holds it back and goes on with the version before.
    let held = Gives { next: Some((5, root(5))), ..live(4) };
    let (answers, _) = after(&["a"], &want, |_, _| Ok(vec![with_app(row(Some(held), 4, &[5]), 5, Word::NoSecret, "DB_PASSWORD")]));
    assert_eq!((answers.end(), unset_secrets(&answers)), (End::NotDone, vec!["DB_PASSWORD".to_string()]));
}

#[test]
fn an_app_that_starts_gets_time_and_one_that_does_not_answer_is_not_live() {
    let want = Want { host: HOST, everybody: Some(root(5)), ..Want::default() };
    let app = |word: Word, note: &str| Ok(vec![with_app(row(Some(live(5)), 5, &[]), 5, word, note)]);
    // The look 12 comes after the time that a server without a word gets.
    let (answers, asked) = after(&["a"], &want, |number, _| app(if number < 12 { Word::Starting } else { Word::Ready }, "x"));
    assert!(answers.all_done().is_some() && asked.len() == 12);
    let (answers, _) = after(&["a"], &want, |_, _| app(Word::Starting, "visitors get it when / answers with 200"));
    assert_eq!((answers.end(), unset_secrets(&answers).len(), is_out(&answers)), (End::NotKnown, 0, true));
    assert!(words_of(HOST, &answers).contains("its app is starting; visitors get it when / answers with 200"), "{}", words_of(HOST, &answers));
    let (answers, _) = after(&["a"], &want, |number, _| app(if number < 3 { Word::Failed } else { Word::Ready }, "ended"));
    assert!(answers.all_done().is_some(), "the server starts it again by itself");
    let (answers, _) = after(&["a"], &want, |_, _| app(Word::Failed, "ended with 255"));
    assert!(answers.end() == End::NotDone && words_of(HOST, &answers).contains("its app does not answer: ended with 255"));
}

#[test]
fn a_site_that_is_closed_until_its_setup_is_live_only_when_the_setup_comes_next() {
    for (app, end) in [(AppIs::Open, End::NotDone), (AppIs::OpenOrNotSetUp, End::Done)] {
        let want = Want { host: HOST, everybody: Some(root(5)), app, ..Want::default() };
        for word in [Word::Unset, Word::NotSaid] {
            assert_eq!(after(&["a"], &want, |_, _| Ok(vec![with_app(row(Some(live(5)), 5, &[]), 5, word, "x")])).0.end(), end);
        }
    }
}

#[test]
fn what_the_app_of_another_version_says_is_not_about_this_one() {
    let want = Want { host: HOST, everybody: Some(root(5)), ..Want::default() };
    let (answers, _) = after(&["a", "b"], &want, |_, name| Ok(vec![if name == "a" { row(Some(live(5)), 5, &[]) } else { with_app(row(Some(live(5)), 5, &[]), 4, Word::Failed, "ended") }]));
    assert!(answers.all_done().is_some());
}

#[test]
fn a_server_is_asked_until_it_gives_the_version_and_the_ones_that_do_are_not_asked_again() {
    let want = Want { host: HOST, everybody: Some(root(5)), ..Want::default() };
    let (answers, asked) = after(&["a", "b"], &want, |number, name| Ok(vec![row(Some(live(if name == "a" || number > 2 { 5 } else { 4 })), 5, &[4])]));
    assert!(answers.all_done().is_some());
    assert_eq!(asked[0], ["a", "b"]);
    assert_eq!(asked[1..], [["b"], ["b"]]);
}

#[test]
fn a_server_that_goes_on_with_the_old_version_is_not_known_yet() {
    let want = Want { host: HOST, everybody: Some(root(5)), ..Want::default() };
    let (answers, asked) = after(&["a"], &want, |_, _| Ok(vec![row(Some(live(4)), 5, &[4])]));
    assert_eq!(answers.end(), End::NotKnown);
    assert!(asked.len() > 1);
    assert!(words_of(HOST, &answers).contains("still gives v4"));
}

#[test]
fn a_server_that_makes_its_pages_first_gets_more_time() {
    let want = Want { host: HOST, everybody: Some(root(5)), ..Want::default() };
    let began = Instant::now();
    let (answers, _) = after(&["a"], &want, |_, _| Ok(vec![row(Some(Gives { next: Some((5, root(5))), ..live(4) }), 4, &[5])]));
    assert!(began.elapsed() >= QUICK.ready);
    assert_eq!(answers.end(), End::NotKnown);
    assert!(words_of(HOST, &answers).contains("it makes v5 ready"));
}

#[test]
fn a_share_has_to_be_the_one_that_was_ordered() {
    let share = Some((25, root(5), root(4)));
    let want = Want { host: HOST, share, ..Want::default() };
    let gives = |share| Ok(vec![row(Some(Gives { share, ..live(4) }), 4, &[5])]);
    assert!(after(&["a"], &want, |_, _| gives(share)).0.all_done().is_some());
    for other in [None, Some((5, root(5), root(4)))] {
        assert_eq!(after(&["a"], &want, |_, _| gives(other)).0.end(), End::NotKnown);
    }
    let everybody = Want { host: HOST, everybody: Some(root(4)), ..Want::default() };
    assert_eq!(after(&["a"], &everybody, |_, _| gives(share)).0.end(), End::NotKnown, "a share that goes on is not everybody");
}

#[test]
fn a_server_that_falls_silent_after_the_order_is_not_done() {
    let want = Want { host: HOST, everybody: Some(root(5)), ..Want::default() };
    let (answers, _) = after(&["a", "b"], &want, |_, name| if name == "a" { Ok(vec![row(Some(live(5)), 5, &[])]) } else { Err("b did not answer".to_string()) });
    assert_eq!(answers.end(), End::NotKnown);
    assert!(matches!(&answers.rows()[1].1, Answer::Partly { left, .. } if matches!(&left[..], [Left::Open(reason)] if reason.why == Cause::NotSeen)));
    let whole = settle(Answers::ask(&["a"], |_| Answer::Done(())), &want, &QUICK, &mut |_| Err(Failure::usage("no list")));
    assert_eq!(whole.end(), End::NotKnown);
}

#[test]
fn a_server_that_did_not_take_the_order_is_not_asked_and_keeps_its_row() {
    let want = Want { host: HOST, kept: Some(root(5)), ..Want::default() };
    let first = Answers::ask(&["a", "b"], |name| if name == "a" { Answer::Done(()) } else { Answer::Refused(Reason::new(Cause::MemoryFull, "no room")) });
    let answers = settle(first, &want, &QUICK, &mut |names| {
        assert_eq!(names, ["a"]);
        Ok(Listing { proxies: vec![server("a", Ok(vec![row(None, 4, &[5])]))] })
    });
    assert_eq!(answers.rows()[0].1, Answer::Done(()), "a file that waits needs no running server");
    assert!(matches!(&answers.rows()[1].1, Answer::Refused(reason) if reason.why == Cause::MemoryFull));
}

/// A server of an earlier version does not say what visitors get. That is no "it does not run", and asking again changes nothing.
#[test]
fn a_server_that_does_not_say_what_it_gives_is_not_known_and_is_asked_once() {
    let unsaid = |kept: &[u64]| SiteInfo { monitor: Monitor::default(), ..row(None, 4, kept) };
    let want = Want { host: HOST, everybody: Some(root(5)), ..Want::default() };
    let (answers, asked) = after(&["a"], &want, |_, _| Ok(vec![unsaid(&[5])]));
    assert_eq!((answers.end(), asked.len()), (End::NotKnown, 1));
    let words = words_of(HOST, &answers);
    assert!(words.contains("too old to say what visitors get") && !words.contains("does not run"), "{words}");
    // the version is not among those that it holds: that much it says
    assert_eq!(after(&["a"], &want, |_, _| Ok(vec![unsaid(&[])])).0.end(), End::NotDone);
}

#[test]
fn a_version_that_waits_for_a_share_does_not_come_by_itself() {
    let want = Want { host: HOST, everybody: Some(root(5)), ..Want::default() };
    let (answers, asked) = after(&["a"], &want, |_, _| Ok(vec![row(Some(live(4)), 4, &[5])]));
    assert_eq!((answers.end(), asked.len()), (End::NotDone, 1));
    assert!(words_of(HOST, &answers).contains("in the mode staged there, so v5 waits for a share and visitors get v4 (azproxy deploy --percent 100 --site a.test)"));
}

/// The commands themselves, for the servers of a network behind an ssh.
#[cfg(feature = "install")]
mod commands {
    use std::sync::{Arc, Mutex};

    use azlin_sdt::network::Network;
    use azul_storage::testing::TempDir;
    use azworkspace_core::{
        ssh::{pin, HostKey, Output, SshTransport, Target},
        words::{Outcome, Words},
    };

    use super::*;
    use crate::{
        cli::{self, Env, OwnSsh},
        home::{Home, ProxyRecord},
        scripted::{output, Scripted},
    };

    /// How a server behaves when a command comes.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Mood {
        Takes,
        Refuses,
        /// It is not there.
        Off,
        /// The line breaks after the command went out.
        Breaks,
        /// It takes the order and gives v5 still when it is looked at for the first time after it.
        Slow,
    }

    struct Net {
        key: Scripted,
        /// Its mood, and the site that it lists.
        servers: Vec<(&'static str, Mood, SiteInfo)>,
        /// The servers that got a record.
        ordered: Mutex<Vec<String>>,
        /// The slow servers that were looked at after it.
        looked: Mutex<Vec<String>>,
    }

    impl SshTransport for Net {
        fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
            Ok(self.key.key.clone())
        }
        fn run(&self, target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
            let (name, mood, site) = self.servers.iter().find(|(name, _, _)| *name == target.user).unwrap();
            if script.contains("AZ-JSON=") {
                let mut looked = self.looked.lock().unwrap();
                let first = *mood == Mood::Slow && self.ordered.lock().unwrap().iter().any(|one| one == name) && !looked.iter().any(|one| one == name);
                let mut site = site.clone();
                if first {
                    looked.push((*name).to_string());
                    site.monitor.gives = Runs::Gives(live(5));
                }
                let listing = Listing { proxies: vec![super::server(name, Ok(vec![site]))] };
                return output(0, &format!("AZ-RC=0\nAZ-JSON={}\n", serde_json::to_string(&listing.to_json()).unwrap()), "");
            }
            if !script.contains("records.txt") {
                return output(1, "", "AZ-ERROR=not-installed\n");
            }
            self.ordered.lock().unwrap().push((*name).to_string());
            match mood {
                Mood::Takes | Mood::Slow => output(0, "AZ-RC=0\nAZ-LINE=applied\n", ""),
                Mood::Refuses => output(0, "AZ-RC=2\nAZ-LINE=refused: no\n", ""),
                Mood::Off => Err(Words::new("azworkspace-ssh-unreachable").arg("host", &target.host).arg("user", &target.user)),
                Mood::Breaks => Err(Words::new("azworkspace-ssh-failed").arg("host", &target.host).arg("user", &target.user)),
            }
        }
        fn copy_file(&self, _target: &Target, _local: &std::path::Path, _remote: &str, _timeout: Duration) -> Outcome<()> {
            Ok(())
        }
    }

    /// Runs `line` for a network of `servers`: the status, the text, and the rows that a program reads.
    fn go(line: &str, servers: Vec<(&'static str, Mood, SiteInfo)>) -> (i32, String, Vec<(String, &'static str)>) {
        let dir = TempDir::new("azproxy-shows");
        let home = Home::new(dir.path().join("home"));
        let mut network = Network::new("main").unwrap();
        for (number, (name, _, _)) in (1u8..).zip(&servers) {
            home.save_record(&ProxyRecord { name: (*name).to_string(), login: format!("{name}@example.org"), ssh_port: 22, key: "/k".into(), bind: "127.0.0.1".to_string(), port: 8080, bridge_public: vec![number; 32], link: crate::fixtures::link(number), version: "azproxy 0.3.2".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System }).unwrap();
            network.add(name).unwrap();
        }
        std::fs::create_dir_all(home.networks_dir()).unwrap();
        home.save_network(&network).unwrap();
        home.control_keys(true).unwrap();
        let net = Net { key: Scripted::new(1), servers, ordered: Mutex::default(), looked: Mutex::default() };
        pin(&home.known_hosts(), &net.key.key).unwrap();
        let env = Env { home: Some(home.dir().to_path_buf()), now: 1_800_000_000, ssh: Some(OwnSsh(Arc::new(net))), patience: QUICK, ..Env::default() };
        let args: Vec<String> = line.split_whitespace().map(ToString::to_string).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let status = cli::run(&args, &env, &mut out, &mut err);
        let rows = env.heard.rows().iter().map(|(name, answer)| (name.clone(), answer.word())).collect();
        (status, String::from_utf8(out).unwrap() + &String::from_utf8(err).unwrap(), rows)
    }

    fn rows(of: &[(&str, &'static str)]) -> Vec<(String, &'static str)> {
        of.iter().map(|(name, word)| ((*name).to_string(), *word)).collect()
    }

    const BACK: &str = "rollback --site a.test --network main";

    #[test]
    fn everybody_is_back_only_when_every_server_was_seen_to_give_the_old_version() {
        let good = || row(Some(live(4)), 5, &[4]);
        let (status, text, heard) = go(BACK, vec![("a", Mood::Takes, good()), ("b", Mood::Takes, good())]);
        assert_eq!((status, heard), (0, rows(&[("a", "done"), ("b", "done")])), "{text}");
        assert!(text.contains("everybody is back on v4"), "{text}");
        // b takes the record and shows v5 still.
        let (status, text, heard) = go(BACK, vec![("a", Mood::Takes, good()), ("b", Mood::Takes, row(Some(live(5)), 5, &[4]))]);
        assert_eq!((status, heard), (75, rows(&[("a", "done"), ("b", "partly")])), "{text}");
        assert!(!text.contains("everybody is back") && text.contains("done on a, and not on every server") && text.contains("still gives v5"), "{text}");
    }

    #[test]
    fn each_end_of_a_server_has_its_row_and_the_status_says_the_worst() {
        let good = || row(Some(live(4)), 5, &[4]);
        for (mood, word, code) in [(Mood::Refuses, "refused", 1), (Mood::Off, "not-reached", 75), (Mood::Breaks, "no-answer", 75)] {
            let (status, text, heard) = go(BACK, vec![("a", Mood::Takes, good()), ("b", mood, good())]);
            assert_eq!((status, heard), (code, rows(&[("a", "done"), ("b", word)])), "{text}");
            assert!(!text.contains("everybody is back"), "{text}");
        }
    }

    /// a missed that the site goes on. It is ready at the first look, and the second one asks only b.
    #[test]
    fn a_site_that_is_paused_on_one_server_is_not_said_to_be_open_when_another_one_is_ready_later() {
        let good = || row(Some(live(4)), 5, &[4]);
        let paused = SiteInfo { paused: Some(1_800_000_000), ..good() };
        let (status, text, _) = go(BACK, vec![("a", Mood::Takes, paused), ("b", Mood::Slow, good())]);
        assert_eq!(status, 0, "{text}");
        assert!(text.contains("a.test: the site is paused; when it goes on"), "{text}");
    }

    #[test]
    fn a_preview_link_that_one_server_still_opens_is_not_called_taken_back() {
        let site = || row(Some(live(4)), 5, &[4]);
        let revoke = "site preview a.test --revoke --network main";
        let (status, text, _) = go(revoke, vec![("a", Mood::Takes, site()), ("b", Mood::Takes, site())]);
        assert!(status == 0 && text.contains("every preview link of a.test is taken back"), "{text}");
        let (status, text, heard) = go(revoke, vec![("a", Mood::Takes, site()), ("b", Mood::Off, site())]);
        assert_eq!((status, heard), (75, rows(&[("a", "done"), ("b", "not-reached")])), "{text}");
        assert!(!text.contains("is taken back") && text.contains("still opens on the servers that did not take it back"), "{text}");
    }
}
