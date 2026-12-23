use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    commands,
    control::trust,
    fixtures::{container, keyset, Keyset, SITE},
    proxylist::{accept as take_list, sign as sign_list, Member, ProxyList},
    records::{fingerprint, generate_control_key, public_text},
};

const NOW: u64 = 1_800_000_000;
const HOST: &str = "site.example.org";
const DAYS: u64 = 30;

fn sample() -> Release {
    Release { network: "main".to_string(), host: HOST.to_string(), new: [0xaa; 32], old: Some([0xbb; 32]), percent: 5, database: Database::NotOnAFile, issued: NOW }
}

/// A server that trusts the owner and is in the network `main`, with a site in the mode staged.
struct Bench {
    dir: TempDir,
    store: Store,
    keys: Keyset,
    owner: SigningKeys,
}

fn bench() -> Bench {
    let dir = TempDir::new("azproxy-released");
    let (public, owner) = generate_control_key(&mut OsRng).unwrap();
    let store = Store::new(dir.path().join("a"));
    commands::keygen(store.root(), &mut Vec::new()).unwrap();
    trust(&store, &public_text(&public), false).unwrap();
    let list = ProxyList {
        network: "main".to_string(),
        serial: 1,
        issued: NOW,
        members: vec![Member { name: "a".to_string(), id: fingerprint(&store.bridge_public().unwrap()), link: crate::fixtures::link(1), addresses: vec!["203.0.113.1".parse().unwrap()], place: None, port: None }],
    };
    take_list(&store, &sign_list(&list, &owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    store.ensure_site(HOST).unwrap();
    Bench { dir, store, keys: keyset(), owner }
}

impl Bench {
    fn site(&self) -> Store {
        self.store.site(HOST).unwrap()
    }

    /// Puts a version on the server and gives its root.
    fn push(&self, version: u64) -> [u8; 32] {
        let (bytes, _) = container(&self.keys, SITE, version, &[("index.html", format!("<h1>{version}</h1>").as_bytes())]);
        let path = self.dir.path().join(format!("{version}.sdt"));
        fs::write(&path, bytes).unwrap();
        crate::push::accept(&self.site(), &Limits::default(), NOW, &path, crate::push::Put::AsSet).unwrap();
        let name = self.site().versions().into_iter().find(|name| name.starts_with(&format!("{version:020}-"))).unwrap();
        unhex::<32>(name.split_once('-').unwrap().1).unwrap()
    }

    fn mode(&self, mode: Mode) {
        Plan::update(&self.site(), |plan| {
            plan.mode = mode;
            Ok(())
        })
        .unwrap();
    }

    fn signed(&self, release: &Release) -> String {
        sign(release, &self.owner, NOW, &mut OsRng).unwrap()
    }

    fn take(&self, release: &Release) -> Result<Taken, Failure> {
        accept(&self.store, &self.signed(release), NOW, DAYS)
    }

    /// Takes the release and follows it; what the plan of the site says then.
    fn follow(&self, release: &Release) -> Option<Rollout> {
        self.take(release).unwrap();
        settle(&self.store, HOST).unwrap();
        Plan::load(&self.site()).unwrap().rollout
    }
}

fn release(new: [u8; 32], old: Option<[u8; 32]>, percent: u8, issued: u64) -> Release {
    Release { network: "main".to_string(), host: HOST.to_string(), new, old, percent, database: Database::NotOnAFile, issued }
}

#[test]
fn a_release_is_written_the_one_way_and_anything_else_is_refused() {
    let one = sample();
    let text = one.body();
    assert_eq!(Release::parse_body(&text).unwrap(), one);
    let all = Release { old: None, percent: 100, ..sample() };
    assert!(all.body().contains("\nold -\npercent 100\ndatabase -\n"));
    let on_a_file = Release { database: Database::OnAFile, ..sample() };
    assert_eq!(Release::parse_body(&on_a_file.body()).unwrap(), on_a_file);
    assert_eq!(Release::parse_body(&all.body()).unwrap(), all);
    for (what, bad) in [
        ("another header", text.replace("azproxy-release 1", "azproxy-release 2")),
        ("a share over 100", text.replace("percent 5", "percent 101")),
        ("a zero in front", text.replace("percent 5", "percent 05")),
        ("another word for the database", text.replace("database -", "database none")),
        ("a line more", format!("{text}note x\n")),
        ("no line break at the end", text.trim_end().to_string()),
        ("a capital digit", text.replace(&"aa".repeat(32), &"AA".repeat(32))),
        ("the same version twice", text.replace(&"bb".repeat(32), &"aa".repeat(32))),
        ("a share without an old version", text.replace(&"bb".repeat(32), "-")),
        ("a path for a site", text.replace(HOST, "../../etc")),
        ("a path for a network", text.replace("network main", "network ../main")),
        ("nothing", String::new()),
    ] {
        assert_eq!(Release::parse_body(&bad).map_err(|refusal| refusal.code), Err("release-malformed"), "{what}");
    }
}

#[test]
fn only_the_key_of_the_owner_makes_a_release_and_every_byte_counts() {
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let (stranger, _) = generate_control_key(&mut OsRng).unwrap();
    let text = sign(&sample(), &secret, NOW, &mut OsRng).unwrap();
    assert_eq!(open(&public, &text, NOW).unwrap(), sample());
    assert_eq!(open(&stranger, &text, NOW).unwrap_err().code, "release-signature");
    assert_eq!(open(&public, &text.replace("percent 5", "percent 6"), NOW).unwrap_err().code, "release-signature");
    assert_eq!(open(&public, &text, NOW - 2 * 86_400).unwrap_err().code, "release-future");
    // The signature of a list is no signature of a release, whatever the text says.
    let list = ProxyList { network: "main".to_string(), serial: 1, issued: NOW, members: Vec::new() };
    let signature = sign_list(&list, &secret, NOW, &mut OsRng).unwrap().lines().last().unwrap().to_string();
    assert_eq!(open(&public, &format!("{}{signature}\n", sample().body()), NOW).unwrap_err().code, "release-signature");
}

#[test]
fn a_server_keeps_the_release_that_was_signed_last_and_none_of_another_network() {
    let bench = bench();
    let code = |release: &Release| bench.take(release).unwrap_err().code;
    assert!(matches!(bench.take(&sample()).unwrap(), Taken::New(_)));
    assert!(matches!(bench.take(&sample()).unwrap(), Taken::Same(_)), "the same one again is no error");
    assert_eq!(code(&Release { issued: NOW - 1, ..sample() }), "release-older");
    assert_eq!(code(&Release { percent: 50, ..sample() }), "release-conflict");
    assert_eq!(held(bench.store.root(), HOST), Some(sample()), "what is held stays");
    assert!(matches!(bench.take(&Release { percent: 50, issued: NOW + 1, ..sample() }).unwrap(), Taken::New(_)));
    assert_eq!(code(&Release { network: "other".to_string(), issued: NOW + 2, ..sample() }), "release-network");
    let old = bench.signed(&Release { issued: NOW + 3, ..sample() });
    assert_eq!(accept(&bench.store, &old, NOW + (DAYS + 1) * 86_400, DAYS).unwrap_err().code, "release-expired");
    // A server that was taken out of the network takes none of it any more.
    let out = ProxyList { network: "main".to_string(), serial: 2, issued: NOW, members: Vec::new() };
    take_list(&bench.store, &sign_list(&out, &bench.owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    assert_eq!(code(&Release { issued: NOW + 4, ..sample() }), "release-network");
}

#[test]
fn a_release_is_followed_when_its_version_is_here_and_not_before() {
    let bench = bench();
    let one = bench.push(1);
    bench.mode(Mode::Staged);
    let two_elsewhere = [0x22; 32];
    assert_eq!(bench.follow(&release(two_elsewhere, None, 100, NOW)), None, "the version is not here: the plan is left alone");
    let two = bench.push(2);
    assert_eq!(live_of(&bench.site()).unwrap().0, 1, "staged: nobody sees it");
    let rollout = bench.follow(&release(two, None, 100, NOW + 1)).unwrap();
    assert_eq!((rollout.new, rollout.percent, rollout.issued), (two, 100, NOW + 1));
    assert_eq!(settle(&bench.store, HOST).unwrap(), None, "followed once: the plan is not written again");
    // A share: both versions are here.
    let three = bench.push(3);
    let rollout = bench.follow(&release(three, Some(two), 10, NOW + 2)).unwrap();
    assert_eq!((rollout.new, rollout.old, rollout.percent), (three, Some(two), 10));
    assert_ne!(one, two);
}

/// The server was off while version 2 went live for everybody, and comes back while version 3 is given to 10 of 100 visitors.
#[test]
fn a_server_that_comes_back_during_a_share_shows_the_version_that_most_visitors_see() {
    let bench = bench();
    bench.push(1);
    bench.mode(Mode::Staged);
    let two = bench.push(2);
    let three_elsewhere = [0x33; 32];
    let rollout = bench.follow(&release(three_elsewhere, Some(two), 10, NOW)).unwrap();
    assert_eq!((rollout.new, rollout.old, rollout.percent), (two, None, 100));
    let three = bench.push(3);
    let rollout = bench.follow(&release(three, None, 100, NOW + 1)).unwrap();
    assert_eq!((rollout.new, rollout.percent), (three, 100), "and the new one when it is for all");
}

#[test]
fn a_release_never_wins_over_a_newer_word_or_over_the_mode_auto() {
    let bench = bench();
    bench.push(1);
    bench.mode(Mode::Staged);
    let two = bench.push(2);
    let own = Rollout { new: two, old: None, percent: 100, issued: NOW + 5 };
    Plan::update(&bench.site(), |plan| {
        plan.rollout = Some(own.clone());
        Ok(())
    })
    .unwrap();
    let three = bench.push(3);
    assert_eq!(bench.follow(&release(three, None, 100, NOW + 5)), Some(own.clone()), "the record of the same command, or a later one, stays");
    bench.mode(Mode::Auto);
    assert_eq!(bench.follow(&release(three, None, 100, NOW + 6)), Some(own), "in the mode auto nobody releases anything");
}

/// A server that took a share back by itself ([`crate::autoback`]) keeps the time of the owner's rollout: the release of that same command does
/// not put the version that fails back on it, and the next word of the owner counts again.
#[test]
fn a_share_that_the_server_took_back_itself_stays_taken_back() {
    let bench = bench();
    let one = bench.push(1);
    bench.mode(Mode::Staged);
    let two = bench.push(2);
    let share = bench.follow(&release(two, Some(one), 10, NOW)).unwrap();
    assert_eq!(share.percent, 10);
    Plan::update(&bench.site(), |plan| {
        plan.rollout = plan.rollout.take().map(|rollout| Rollout { percent: 0, ..rollout });
        Ok(())
    })
    .unwrap();
    assert_eq!(settle(&bench.store, HOST).unwrap(), None);
    assert_eq!(Plan::load(&bench.site()).unwrap().rollout.map(|rollout| rollout.percent), Some(0));
    assert_eq!(bench.follow(&release(two, None, 100, NOW + 1)).map(|rollout| rollout.percent), Some(100));
}

#[test]
fn a_release_that_was_held_back_does_not_bring_an_old_version_back() {
    let bench = bench();
    let one = bench.push(1);
    let two = bench.push(2);
    bench.mode(Mode::Staged);
    assert_eq!(live_of(&bench.site()).unwrap().0, 2);
    assert_eq!(bench.follow(&release(one, None, 100, NOW)), None, "version 1 for everybody, handed out late: version 2 is live");
    // Taken back: the owner names the version that is live here as the one that goes.
    let rollout = bench.follow(&release(two, Some(one), 0, NOW + 1)).unwrap();
    assert_eq!((rollout.new, rollout.old, rollout.percent), (two, Some(one), 0));
}

#[test]
fn a_rollback_reaches_a_server_that_never_had_the_version_that_was_taken_back() {
    let bench = bench();
    let one = bench.push(1);
    bench.mode(Mode::Staged);
    let two = bench.push(2);
    let three_elsewhere = [0x33; 32];
    let rollout = bench.follow(&release(three_elsewhere, Some(two), 0, NOW)).unwrap();
    assert_eq!((rollout.new, rollout.old, rollout.percent), (two, None, 100), "everybody gets the version the owner went back to");
    // And not when that version is older than the one that is live here.
    let other = self::bench();
    let first = other.push(1);
    other.push(2);
    other.mode(Mode::Staged);
    assert_eq!(other.follow(&release(three_elsewhere, Some(first), 0, NOW)), None);
    assert_ne!(one, two);
}

#[test]
fn a_site_that_is_taken_away_takes_its_release_with_it() {
    let bench = bench();
    bench.take(&sample()).unwrap();
    assert_eq!(list_text(&bench.store, "main"), format!("{HOST} {NOW} -\n"));
    assert_eq!(list_text(&bench.store, "other"), "", "a member of another network learns nothing");
    forget(&bench.store, HOST, NOW + 60).unwrap();
    assert!(held(bench.store.root(), HOST).is_none() && list_text(&bench.store, "main").is_empty());
    // Another server that was off hands out the release from before: it is not taken again, and the next one of the owner is.
    assert_eq!(bench.take(&sample()).unwrap_err().code, "release-older");
    assert_eq!(bench.take(&Release { issued: NOW + 60, ..sample() }).unwrap_err().code, "release-older");
    assert!(matches!(bench.take(&Release { issued: NOW + 61, ..sample() }).unwrap(), Taken::New(_)));
    // The clock of the owner was ahead when the release was signed that is held now, and is right when the site goes.
    forget(&bench.store, HOST, NOW + 10).unwrap();
    assert_eq!(bench.take(&Release { issued: NOW + 61, ..sample() }).unwrap_err().code, "release-older");
}

/// The clock of the owner was ten minutes ahead when version 2 went live for everybody, and is right when the owner takes it back on this
/// server: the release has the later time and is not followed again, or version 2 would be live for everybody within a minute.
#[test]
fn an_order_of_the_owner_is_the_last_word_whatever_the_clocks_said() {
    let bench = bench();
    let one = bench.push(1);
    bench.mode(Mode::Staged);
    let two = bench.push(2);
    assert_eq!(bench.follow(&release(two, None, 100, NOW + 600)).unwrap().new, two);
    let back = Rollout { new: two, old: Some(one), percent: 0, issued: NOW + 60 };
    Plan::update(&bench.site(), |plan| {
        ordered(&bench.store, HOST, back.issued)?;
        plan.rollout = Some(back.clone());
        Ok(())
    })
    .unwrap();
    assert_eq!(settle(&bench.store, HOST).unwrap(), None);
    assert_eq!(Plan::load(&bench.site()).unwrap().rollout, Some(back));
    assert_eq!(waits(&bench.store, HOST), None, "and nothing waits");
    assert_eq!(bench.follow(&release(two, None, 100, NOW + 601)).unwrap().percent, 100, "the next release counts");
}

/// `site mode auto` clears the rollout of the plan. When the site is staged again, the release that is held was followed long ago.
#[test]
fn a_release_is_followed_once_also_when_the_mode_was_changed_in_between() {
    let bench = bench();
    bench.push(1);
    bench.mode(Mode::Staged);
    let two = bench.push(2);
    assert!(bench.follow(&release(two, None, 100, NOW)).is_some());
    for mode in [Mode::Auto, Mode::Staged] {
        Plan::update(&bench.site(), |plan| {
            plan.mode = mode;
            plan.rollout = None;
            Ok(())
        })
        .unwrap();
    }
    assert_eq!(settle(&bench.store, HOST).unwrap(), None);
    assert_eq!(Plan::load(&bench.site()).unwrap().rollout, None);
}

/// `deploy --percent 100 --version 1` while version 2 is live: a server that was off has version 2 live and goes back, because the release
/// names version 2 as the one that goes. Without the name it stays, and the log says why.
#[test]
fn an_older_version_for_everybody_reaches_a_server_when_the_one_that_goes_is_named() {
    let bench = bench();
    let one = bench.push(1);
    let two = bench.push(2);
    bench.mode(Mode::Staged);
    assert_eq!(bench.follow(&release(one, None, 100, NOW)), None);
    assert!(waits(&bench.store, HOST).unwrap().contains("version 2 is live here"), "{:?}", waits(&bench.store, HOST));
    assert_eq!(bench.follow(&release(one, Some([0x33; 32]), 100, NOW + 1)), None, "another version goes, not the one that is live here");
    let rollout = bench.follow(&release(one, Some(two), 100, NOW + 2)).unwrap();
    assert_eq!((rollout.new, rollout.old, rollout.percent), (one, None, 100));
    assert_eq!(waits(&bench.store, HOST), None);
    bench.take(&release([0x44; 32], Some(one), 100, NOW + 3)).unwrap();
    assert!(waits(&bench.store, HOST).unwrap().contains("the version it names is not here"));
}

/// What the computer of the owner knows of the server `a`.
#[cfg(feature = "install")]
fn owner_record() -> crate::home::ProxyRecord {
    crate::home::ProxyRecord { name: "a".to_string(), login: "deploy@192.0.2.10".to_string(), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: vec![4; 32], link: Some(crate::fixtures::link(4)), version: "azproxy_0.1.0".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System }
}

/// The servers of the network behind the ssh of the owner: each script is `azproxy apply` with the release that it carries.
#[cfg(feature = "install")]
struct Reached<'a> {
    bench: &'a Bench,
    key: azworkspace_core::ssh::HostKey,
    /// What the servers were given, as they read it.
    given: std::sync::Mutex<Vec<Release>>,
}

#[cfg(feature = "install")]
impl azworkspace_core::ssh::SshTransport for Reached<'_> {
    fn scan_host_key(&self, _host: &str, _port: u16) -> azworkspace_core::words::Outcome<azworkspace_core::ssh::HostKey> {
        Ok(self.key.clone())
    }

    fn run(&self, _target: &azworkspace_core::ssh::Target, script: &str, _timeout: std::time::Duration) -> azworkspace_core::words::Outcome<azworkspace_core::ssh::Output> {
        let start = script.find(RELEASE_HEADER).unwrap();
        let end = start + script[start..].find("\nsig ").unwrap() + 1;
        let text = &script[start..end + script[end..].find('\n').unwrap() + 1];
        self.given.lock().unwrap().push(Release::parse_body(split_signed(text).unwrap().0).unwrap());
        let (code, lines) = match apply(&self.bench.store, text, NOW) {
            Ok(lines) => (0, lines),
            Err(failure) => (failure.exit, vec![format!("azproxy: {}", failure.message)]),
        };
        let said: String = lines.iter().map(|line| format!("AZ-LINE={line}\n")).collect();
        crate::scripted::output(0, &format!("AZ-RC={code}\n{said}"), "")
    }

    fn copy_file(&self, _target: &azworkspace_core::ssh::Target, _local: &Path, _remote: &str, _timeout: std::time::Duration) -> azworkspace_core::words::Outcome<()> {
        unreachable!("a release is in the script")
    }
}

/// The clock of the owner is set back between two commands, and then another computer of the owner has signed with a clock that is ahead: the
/// command that comes last is the one that the servers hold.
#[cfg(feature = "install")]
#[test]
fn the_release_of_the_last_command_is_the_one_that_the_servers_hold() {
    let mut bench = bench();
    let home = crate::home::Home::new(bench.dir.path().join("owner"));
    let keys = home.control_keys(true).unwrap().keys;
    let public = public_text(&keys.verify_keys());
    bench.owner = keys;
    trust(&bench.store, &public, true).unwrap();
    let list = ProxyList {
        network: "main".to_string(),
        serial: 2,
        issued: NOW,
        members: vec![Member { name: "a".to_string(), id: fingerprint(&bench.store.bridge_public().unwrap()), link: crate::fixtures::link(1), addresses: vec!["203.0.113.1".parse().unwrap()], place: None, port: None }],
    };
    take_list(&bench.store, &sign_list(&list, &bench.owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    home.save_record(&owner_record()).unwrap();
    let ssh = Reached { key: crate::scripted::Scripted::on("192.0.2.10", 22, 1).key, bench: &bench, given: std::sync::Mutex::new(Vec::new()) };
    azworkspace_core::ssh::pin(&home.known_hosts(), &ssh.key).unwrap();
    let mut err = Vec::new();
    let mut give = |new: [u8; 32], old: Option<[u8; 32]>, percent: u8, now: u64| tell(&ssh, &home, &release(new, old, percent, now), &["a".to_string()], now, &mut OsRng, &mut err).unwrap();
    let (one, two, three) = ([1; 32], [2; 32], [3; 32]);
    let (first, told) = give(one, None, 100, NOW + 600);
    assert_eq!((first.old, first.issued, told), (None, NOW + 600, vec!["a".to_string()]), "nothing was live as far as this computer knows");
    // The clock is right again.
    let (second, told) = give(two, None, 100, NOW + 30);
    assert_eq!((second.old, second.issued, told.len()), (Some(one), NOW + 601, 1), "after the one before, and it names the version that goes");
    let (back, _) = give(two, Some(one), 0, NOW + 40);
    assert_eq!((back.old, back.issued), (Some(one), NOW + 602));
    let (third, _) = give(three, None, 100, NOW + 50);
    assert_eq!(third.old, Some(one), "after a rollback the old version is the one that is live");
    // Another computer of the owner, an hour ahead.
    accept(&bench.store, &bench.signed(&release(one, None, 100, NOW + 3_600)), NOW, DAYS).unwrap();
    let before = ssh.given.lock().unwrap().len();
    let (last, told) = give(two, None, 100, NOW + 70);
    assert_eq!((last.issued, told.len(), ssh.given.lock().unwrap().len()), (NOW + 3_601, 1, before + 2), "refused once, then signed again");
    assert_eq!(held(bench.store.root(), HOST), Some(last));
    assert!(err.is_empty(), "{}", String::from_utf8_lossy(&err));
}

/// A server that a stranger took over refuses the release and names a day far ahead. A release for that day would be refused by the others and
/// kept by the stranger, to be handed out when the owner has long taken the version back.
#[cfg(feature = "install")]
#[test]
fn a_server_cannot_have_a_release_signed_for_a_day_far_ahead() {
    use crate::scripted::{output, Scripted};

    let dir = TempDir::new("azproxy-released");
    let home = crate::home::Home::new(dir.path());
    home.control_keys(true).unwrap();
    home.save_record(&owner_record()).unwrap();
    let refusal = |dated: u64| output(0, &format!("AZ-RC=2\nAZ-LINE=azproxy: the release of {HOST} is not taken: this server holds a later one, dated {dated}\n"), "");
    for (dated, texts) in [(NOW + 10 * 86_400, 1), (NOW + 86_400, 1), (u64::MAX, 1), (NOW + 600, 2)] {
        let ssh = Scripted::on("192.0.2.10", 22, 1).answering(vec![refusal(dated), refusal(dated)]);
        azworkspace_core::ssh::pin(&home.known_hosts(), &ssh.key).unwrap();
        let mut err = Vec::new();
        let (signed, told) = tell(&ssh, &home, &release([1; 32], None, 100, NOW), &["a".to_string()], NOW, &mut OsRng, &mut err).unwrap();
        assert_eq!((ssh.scripts().len(), told.len()), (texts, 0), "dated {dated}");
        assert!(signed.issued <= NOW + 86_400, "{}", signed.issued);
        let err = String::from_utf8(err).unwrap();
        assert!(err.contains("a does not pass this release on") && err.contains(&format!("dated {dated}")), "{err}");
    }
}

#[test]
fn apply_takes_a_release_and_says_what_it_did() {
    let bench = bench();
    bench.push(1);
    bench.mode(Mode::Staged);
    let two = bench.push(2);
    let lines = apply(&bench.store, &bench.signed(&release(two, None, 100, NOW)), NOW).unwrap();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[0].contains("release of site.example.org on the network main (100 of 100 visitors get the new version): taken"), "{lines:?}");
    assert!(lines[1].contains("is followed"), "{lines:?}");
}

/// The clock of the owner was ahead when the last release was signed. An order for one server that comes after it is dated after it, so that a
/// server that hears of the release only then does not follow it.
#[cfg(feature = "install")]
#[test]
fn an_order_of_the_owner_is_dated_after_the_last_release() {
    let bench = bench();
    let home = crate::home::Home::new(bench.dir.path().join("owner"));
    assert_eq!(after_last(&home, HOST, NOW), NOW);
    let folder = home.dir().join("releases");
    std::fs::create_dir_all(&folder).unwrap();
    let write = |issued: u64| std::fs::write(folder.join(format!("{HOST}.txt")), release([1; 32], None, 100, issued).body()).unwrap();
    write(NOW + 600);
    assert_eq!((after_last(&home, HOST, NOW), after_last(&home, "other.example.org", NOW)), (NOW + 601, NOW));
    write(NOW - 600);
    assert_eq!(after_last(&home, HOST, NOW), NOW);
    // one that no server takes is no word of the owner
    write(NOW + MAX_SKEW_SECONDS + 10);
    assert_eq!(after_last(&home, HOST, NOW), NOW);
    // An order for one server while the clock was ahead: the release after it is later, or that server would never follow it.
    write(NOW + 600);
    let order = after_last(&home, HOST, NOW + 60);
    note_order(&home, HOST, order);
    assert_eq!((order, after_last(&home, HOST, NOW + 120)), (NOW + 601, NOW + 602));
    ordered(&bench.store, HOST, order).unwrap();
    bench.mode(Mode::Staged);
    let (one, two) = (bench.push(1), bench.push(2));
    let _ = one;
    assert!(bench.follow(&release(two, None, 100, after_last(&home, HOST, NOW + 120))).is_some());
}

#[test]
fn a_line_of_the_list_is_read_as_a_whole() {
    assert_eq!(read_line("site.example.org 12 file"), Some(("site.example.org", 12, Database::OnAFile)));
    assert_eq!(read_line("site.example.org 12 -"), Some(("site.example.org", 12, Database::NotOnAFile)));
    for line in ["", "site.example.org", "site.example.org 12", "site.example.org x -", "site.example.org 12 sqlite", "site.example.org 12 - -"] {
        assert_eq!(read_line(line), None, "{line}");
    }
}
