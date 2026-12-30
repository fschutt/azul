use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use azul_crypto::{rng::OsRng, sig::SigningKeys};
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    issue::{issue, merge},
    link_sim::{Fault, LinkSim},
    records::{generate_control_key, public_text, Body, PageState},
};

const ID: &str = "abcdefghijkl";
const LINK: &str = "https://sim.test/l/abcdefghijkl";
const NOW: u64 = 1_800_000_000;

struct Setup {
    dir: TempDir,
    store: Store,
    sim: Arc<LinkSim>,
    secret: SigningKeys,
    public: String,
    proxy: crate::records::ForServer,
    limits: Limits,
    /// The bundle that is at the link.
    published: RefCell<Option<String>>,
}

fn setup(trusting: bool) -> Setup {
    let dir = TempDir::new("azproxy-pull");
    let store = Store::new(dir.path().join("lib"));
    store.ensure().unwrap();
    perm::write_file(&store.bridge_key_file(), crate::fixtures::keyset().bridge.to_text().as_bytes(), 0o600, true).unwrap();
    let proxy = crate::serverlist::here(&store).unwrap();
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let public = public_text(&public);
    if trusting {
        control::trust(&store, &public, false).unwrap();
    }
    set_link(&store, LINK).unwrap();
    Setup { dir, store, sim: LinkSim::new(), secret, public, proxy, limits: Limits::default(), published: RefCell::new(None) }
}

fn removal(host: &str) -> Body {
    Body::Page { host: host.to_string(), state: PageState::Removed }
}

fn settings(poll: u64) -> Body {
    Body::Proxy { limits: vec![("poll-seconds".to_string(), poll)] }
}

impl Setup {
    fn puller(&self) -> Puller<'_> {
        Puller { store: &self.store, limits: &self.limits, transport: &*self.sim }
    }

    /// Signs the bodies and puts the bundle at the link, after the records that are there (the way `--out` does).
    fn publish(&self, bodies: Vec<Body>) {
        let new = issue(&self.secret, &self.proxy, &self.dir.path().join("issued.txt"), bodies, NOW, &mut OsRng).unwrap();
        let text = match self.published.borrow().as_deref() {
            Some(before) => merge(before, &new, &self.proxy.id).unwrap().0,
            None => new,
        };
        self.sim.put(ID, text.as_bytes());
        *self.published.borrow_mut() = Some(text);
    }

    fn look(&self) -> Looked {
        self.puller().look(NOW).expect("the proxy has a control link")
    }

    fn site(&self, host: &str) {
        self.store.ensure_site(host).unwrap();
    }
}

#[test]
fn a_proxy_with_no_link_looks_at_nothing() {
    let setup = setup(true);
    assert!(clear_link(&setup.store).unwrap());
    assert!(setup.puller().look(NOW).is_none());
    assert!(setup.sim.seen().is_empty(), "nothing was asked");
    assert!(!clear_link(&setup.store).unwrap(), "a link that is not there is taken away already");
    assert!(Pull::load(&setup.store).unwrap().is_none());
}

#[test]
fn a_link_that_holds_no_file_yet_is_gone_and_nothing_changes() {
    let setup = setup(true);
    setup.site("a.example.org");
    let looked = setup.look();
    assert_eq!(looked.pull.state, PullState::Gone);
    assert!(looked.pull.note.contains("404"), "{}", looked.pull.note);
    assert!(!looked.restart && looked.lines.is_empty());
    assert_eq!(setup.store.site_names(), ["a.example.org"]);
    assert_eq!(Pull::load(&setup.store).unwrap().unwrap(), looked.pull, "the look is kept in pull.txt");
}

#[test]
fn a_bundle_is_taken_once_and_the_next_look_asks_with_the_tag_and_changes_nothing() {
    let setup = setup(true);
    setup.site("a.example.org");
    setup.publish(vec![removal("a.example.org")]);
    let looked = setup.look();
    assert_eq!(looked.pull.state, PullState::Ok, "{:?}", looked.pull);
    assert!(looked.pull.note.contains("1 applied, 0 refused"), "{}", looked.pull.note);
    assert!(looked.lines[0].contains("applied page seq") && looked.lines[0].contains("a.example.org taken away"), "{:?}", looked.lines);
    assert!(setup.store.site_names().is_empty());
    assert!(looked.pull.etag.is_some());
    let again = setup.puller().look(NOW + 60).unwrap();
    assert_eq!((again.pull.state, again.pull.note.as_str(), again.pull.checked), (PullState::Ok, looked.pull.note.as_str(), NOW + 60));
    assert!(again.lines.is_empty() && !again.restart);
    let seen = setup.sim.seen();
    assert_eq!(seen.last().unwrap().status, 304, "{seen:?}");
    assert_eq!(seen.last().unwrap().if_none_match, looked.pull.etag);
    assert!(!control::dir(&setup.store).join("download.part").exists());
}

#[test]
fn a_bundle_that_holds_the_records_of_before_applies_the_new_one_and_no_old_one_is_an_error() {
    let setup = setup(true);
    setup.site("a.example.org");
    setup.site("b.example.org");
    setup.publish(vec![removal("a.example.org")]);
    assert_eq!(setup.look().pull.state, PullState::Ok);
    setup.publish(vec![removal("b.example.org")]);
    let looked = setup.look();
    assert_eq!(looked.pull.state, PullState::Ok, "{:?}", looked.pull);
    assert!(looked.pull.note.contains("1 applied, 1 already applied, 0 refused"), "{}", looked.pull.note);
    assert!(setup.store.site_names().is_empty());
}

#[test]
fn a_settings_record_asks_for_a_restart_and_is_not_asked_for_twice() {
    let setup = setup(true);
    setup.publish(vec![settings(30)]);
    let looked = setup.look();
    assert!(looked.restart && looked.pull.state == PullState::Ok, "{:?}", looked.pull);
    let mut limits = Limits::default();
    control::load_limits(&setup.store, &mut limits).unwrap();
    assert_eq!(limits.poll_seconds, 30);
    let again = setup.look();
    assert!(!again.restart, "the same bundle is a 304: no restart loop");
}

#[test]
fn a_record_that_the_owner_key_did_not_sign_is_refused_and_the_bundle_is_not_asked_for_again() {
    let setup = setup(true);
    setup.site("a.example.org");
    let (_, other) = generate_control_key(&mut OsRng).unwrap();
    let forged = issue(&other, &setup.proxy, &setup.dir.path().join("forged.txt"), vec![removal("a.example.org")], NOW, &mut OsRng).unwrap();
    setup.sim.put(ID, forged.as_bytes());
    let looked = setup.look();
    assert_eq!(looked.pull.state, PullState::Refused);
    assert!(looked.pull.note.contains("0 applied, 1 refused") && looked.lines[0].contains("record-signature"), "{:?} {:?}", looked.pull, looked.lines);
    assert_eq!(setup.store.site_names(), ["a.example.org"], "the site is still there");
    let again = setup.look();
    assert_eq!((again.pull.state, setup.sim.seen().last().unwrap().status), (PullState::Refused, 304), "a refused bundle is not read again until it changes");
}

#[test]
fn a_record_that_is_older_than_the_days_of_the_proxy_is_refused_at_the_look() {
    let day = 86_400;
    let setup = setup(true);
    setup.site("a.example.org");
    setup.publish(vec![removal("a.example.org")]);
    let looked = setup.puller().look(NOW + 31 * day).expect("the proxy has a control link");
    assert_eq!(looked.pull.state, PullState::Refused);
    assert!(looked.pull.note.contains("0 applied, 1 refused"), "{:?}", looked.pull);
    assert!(looked.lines[0].contains("record-expired") && looked.lines[0].contains("record-days=30") && looked.lines[0].contains("31 days"), "{:?}", looked.lines);
    assert_eq!(setup.store.site_names(), ["a.example.org"], "the site is still there");
    // The setting of the proxy is what the look uses.
    let mut longer = self::setup(true);
    longer.limits.record_days = 90;
    longer.site("a.example.org");
    longer.publish(vec![removal("a.example.org")]);
    let looked = longer.puller().look(NOW + 31 * day).expect("the proxy has a control link");
    assert_eq!((looked.pull.state, looked.pull.note.contains("1 applied, 0 refused")), (PullState::Ok, true), "{:?} {:?}", looked.pull, looked.lines);
    assert!(longer.store.site_names().is_empty());
}

#[test]
fn a_proxy_that_trusts_nobody_keeps_the_bundle_for_the_key_that_comes() {
    let setup = setup(false);
    setup.site("a.example.org");
    setup.publish(vec![removal("a.example.org")]);
    let looked = setup.look();
    assert_eq!(looked.pull.state, PullState::Refused);
    assert!(looked.pull.note.contains("trusts no owner key"), "{}", looked.pull.note);
    assert_eq!(looked.pull.etag, None, "the tag is not kept: the same bundle must be taken when a key comes");
    control::trust(&setup.store, &setup.public, false).unwrap();
    let after = setup.look();
    assert_eq!(after.pull.state, PullState::Ok, "{:?}", after.pull);
    assert!(setup.store.site_names().is_empty());
}

#[test]
fn a_link_that_cannot_be_reached_is_down_with_a_longer_wait_and_comes_back_when_it_answers() {
    let setup = setup(true);
    setup.site("a.example.org");
    setup.publish(vec![removal("a.example.org")]);
    setup.sim.fault(ID, Fault::Status(503));
    let looked = setup.look();
    assert_eq!(looked.pull.state, PullState::Down);
    assert!(looked.pull.note.contains("503"), "{}", looked.pull.note);
    assert_eq!(setup.store.site_names(), ["a.example.org"]);
    assert_eq!((setup.limits.wait_seconds(0), setup.limits.wait_seconds(1), setup.limits.wait_seconds(2)), (60, 60, 120));
    setup.sim.clear_fault(ID);
    assert_eq!(setup.look().pull.state, PullState::Ok);
    assert!(setup.store.site_names().is_empty());
}

#[test]
fn a_redirect_a_file_that_is_too_big_and_a_file_that_is_no_bundle_are_refused_with_the_reason() {
    let setup = setup(true);
    setup.sim.put(ID, &vec![b'x'; MAX_BUNDLE_BYTES + 1]);
    let big = setup.look();
    assert_eq!(big.pull.state, PullState::Refused);
    assert!(big.pull.note.contains(&format!("{}", MAX_BUNDLE_BYTES + 1)) && big.pull.note.contains(&MAX_BUNDLE_BYTES.to_string()), "{}", big.pull.note);
    setup.sim.put(ID, b"hello\n");
    let text = setup.look();
    assert_eq!(text.pull.state, PullState::Refused);
    assert!(text.pull.note.contains("azproxy-records 1") || text.pull.note.contains("bundle"), "{}", text.pull.note);
    assert!(text.pull.etag.is_some(), "a file that is no bundle is not read again until it changes");
    setup.sim.put(ID, b"");
    setup.sim.fault(ID, Fault::Redirect);
    assert_eq!(setup.look().pull.state, PullState::Down);
}

#[test]
fn the_link_is_checked_when_it_is_set_and_a_new_link_forgets_the_tag_of_the_old_one() {
    let setup = setup(true);
    let with_key = format!("https://sim.test/l/abcdefghijkl#pk={}", "ab".repeat(32));
    for (text, said) in [
        ("https://sim.test/l/abcdefghijkl#pk=00", "pk"),
        (with_key.as_str(), "no #pk"),
        ("http://example.org/l/abcdefghijkl", "http"),
        ("https://sim.test/l/abcdefghijkl?x=1", "query"),
        ("https://sim.test/page", "/l/"),
        ("notalink", "https://"),
    ] {
        let failure = set_link(&setup.store, text).unwrap_err();
        assert_eq!(failure.exit, 64, "{text}");
        assert!(failure.message.contains(said), "{text}: {}", failure.message);
    }
    assert_eq!(read_link(&setup.store).unwrap().unwrap().endpoint(), LINK, "a link that was refused leaves the old one");
    setup.publish(vec![settings(30)]);
    assert!(setup.look().pull.etag.is_some());
    set_link(&setup.store, "https://sim.test/l/zzzzzzzzzzzz").unwrap();
    let fresh = Pull::load(&setup.store).unwrap().unwrap();
    assert_eq!((fresh.state, fresh.etag, fresh.checked), (PullState::New, None, 0));
}

#[test]
fn the_files_are_strict_and_a_damaged_one_is_a_failure_that_names_it() {
    let setup = setup(true);
    let pull = Pull { checked: 5, state: PullState::Refused, etag: Some("\"abc\"".to_string()), note: "x".to_string() };
    assert_eq!(Pull::parse(&pull.to_text()).unwrap(), pull);
    let quiet = Pull { note: String::new(), ..pull };
    assert_eq!(Pull::parse(&quiet.to_text()).unwrap(), quiet);
    for text in ["", "azproxy-pull 2\nchecked 1\nstate ok\netag -\nnote x\n", "azproxy-pull 1\nchecked x\nstate ok\netag -\nnote x\n", "azproxy-pull 1\nchecked 1\nstate fine\netag -\nnote x\n", "azproxy-pull 1\nchecked 1\nstate ok\netag -\nnote x\nmore y\n"] {
        assert_eq!(Pull::parse(text).unwrap_err().exit, 78, "{text:?}");
    }
    perm::write_file(&control::dir(&setup.store).join("link.txt"), b"azproxy-control-link 1\nlink http://example.org/l/abc\n", 0o600, true).unwrap();
    let looked = setup.look();
    assert_eq!(looked.pull.state, PullState::Down);
    assert!(looked.pull.note.contains("link.txt"), "{}", looked.pull.note);
}

#[test]
fn a_counter_file_that_is_damaged_stops_the_records_and_is_no_refusal_of_the_bundle() {
    let setup = setup(true);
    setup.publish(vec![settings(30)]);
    perm::write_file(&control::dir(&setup.store).join("seen.txt"), b"damaged\n", 0o600, true).unwrap();
    let looked = setup.look();
    assert_eq!(looked.pull.state, PullState::Down, "{:?}", looked.pull);
    assert!(looked.pull.note.contains("seen.txt") && looked.pull.etag.is_none(), "{:?}", looked.pull);
}

#[test]
fn the_status_lines_say_who_the_proxy_takes_records_from_and_how_the_last_look_went() {
    let setup = setup(false);
    let text = |setup: &Setup, now: u64| describe(&setup.store, now).join("\n");
    assert!(text(&setup, NOW).contains("follows https://sim.test/l/abcdefghijkl, and has no owner key"), "{}", text(&setup, NOW));
    control::trust(&setup.store, &setup.public, false).unwrap();
    assert!(text(&setup, NOW).contains("not looked at yet"), "{}", text(&setup, NOW));
    setup.publish(vec![settings(30)]);
    setup.look();
    let said = text(&setup, NOW + 7);
    assert!(said.contains("ok, looked 7 s ago: a bundle of") && said.contains("1 applied"), "{said}");
    clear_link(&setup.store).unwrap();
    assert!(text(&setup, NOW).contains("takes records from the owner key it was given; no control link"), "{}", text(&setup, NOW));
    let bare = setup_bare();
    assert!(describe(&bare.store, NOW).join("\n").contains("no owner key and no link"));
}

fn setup_bare() -> Setup {
    let setup = setup(false);
    clear_link(&setup.store).unwrap();
    setup
}

#[test]
fn the_loop_applies_a_bundle_and_ends_with_the_restart_flag_when_settings_changed_and_stops_when_told() {
    let setup = setup(true);
    setup.publish(vec![settings(30)]);
    let clock: Clock = Arc::new(|| NOW);
    let (stop, restart) = (AtomicBool::new(false), AtomicBool::new(false));
    let mut log = Vec::new();
    setup.puller().run(&clock, &stop, &restart, &mut |line| log.push(line.to_string()));
    assert!(restart.load(Ordering::SeqCst), "{log:?}");
    assert!(log.iter().any(|line| line.contains("applied proxy seq")) && log.iter().any(|line| line.contains("ends now")), "{log:?}");
    let stopped = AtomicBool::new(true);
    let mut quiet = Vec::new();
    setup.puller().run(&clock, &stopped, &AtomicBool::new(false), &mut |line| quiet.push(line.to_string()));
    assert!(quiet.is_empty());
}

#[cfg(feature = "install")]
mod remote {
    use azworkspace_core::ssh::pin;

    use super::*;
    use crate::{
        home::{Home, ProxyRecord},
        pull::remote_link::link_script,
        scripted::{output, Scripted},
        unit::Instance,
    };

    fn record() -> ProxyRecord {
        ProxyRecord { name: "web".to_string(), login: "deploy@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: vec![4; 32], link: crate::fixtures::link(4), version: "azproxy_0.1.0".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System }
    }

    fn told(answers: Vec<azworkspace_core::words::Outcome<azworkspace_core::ssh::Output>>, link: Option<&str>) -> (Result<(), Failure>, Scripted, String) {
        let dir = TempDir::new("azproxy-pull-home");
        let home = Home::new(dir.path());
        home.save_record(&record()).unwrap();
        let ssh = Scripted::new(1).answering(answers);
        pin(&home.known_hosts(), &ssh.key).unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let result = link_remote(&ssh, &home, "web", link, &mut out, &mut err);
        (result, ssh, String::from_utf8(out).unwrap())
    }

    #[test]
    fn the_script_runs_control_link_as_the_user_of_the_proxy() {
        let script = link_script(&Instance::default(), Some("https://drive.azlin.io/l/abcdefghijkl"));
        assert!(script.contains("AS='runuser -u azproxy --'") && script.contains("AS='sudo -n -u azproxy'"), "{script}");
        assert!(script.contains("control-link 'https://drive.azlin.io/l/abcdefghijkl' --root \"$ROOT\" </dev/null"), "{script}");
        assert!(script.contains("AZ-ERROR=not-installed"));
        assert!(link_script(&Instance::default(), None).contains("control-link --remove --root"));
    }

    #[test]
    fn a_link_the_proxy_took_is_reported_and_one_it_refused_is_told_apart_from_a_failure() {
        let (result, ssh, out) = told(vec![output(0, "AZ-RC=0\nAZ-NOTE=this proxy takes records from the bundle at https://sim.test/l/abcdefghijkl\nAZ-STATE=changed\n", "")], Some("https://sim.test/l/abcdefghijkl"));
        result.unwrap();
        assert!(out.starts_with("web: this proxy takes records from the bundle at") && out.ends_with("Next: azproxy status --proxy web\n"), "{out}");
        assert_eq!(ssh.scripts().len(), 1);
        let (refused, ..) = told(vec![output(0, "AZ-RC=64\nAZ-NOTE=azproxy: control-link: a control link has no #pk\nAZ-STATE=changed\n", "")], Some("x"));
        assert_eq!(refused.unwrap_err().exit, 2);
        let (failed, ..) = told(vec![output(0, "AZ-RC=74\nAZ-NOTE=azproxy: the disk is full\nAZ-STATE=changed\n", "")], None);
        let failed = failed.unwrap_err();
        assert_eq!(failed.exit, 1);
        assert!(failed.message.contains("the disk is full"), "{}", failed.message);
        let (missing, ..) = told(vec![output(40, "", "AZ-ERROR=not-installed\n")], None);
        assert_eq!(missing.unwrap_err().code, "not-installed");
    }
}

#[cfg(feature = "install")]
mod instance {
    use crate::{pull::remote_link::link_script, unit::Instance};

    #[test]
    fn the_control_link_script_of_an_instance_runs_as_its_own_user_in_its_own_folder() {
        let script = link_script(&Instance::new(Some("two")).unwrap(), Some("https://drive.azlin.io/l/abcdefghijkl"));
        for line in ["AS='runuser -u azproxy-two --'", "AS='sudo -n -u azproxy-two'", "ROOT='/var/lib/azproxy-two'\n", "control-link 'https://drive.azlin.io/l/abcdefghijkl' --root \"$ROOT\""] {
            assert!(script.contains(line), "{line:?}\n{script}");
        }
        for never in ["u azproxy --", "u azproxy'", "ROOT='/var/lib/azproxy'\n"] {
            assert!(!script.contains(never), "{never:?}\n{script}");
        }
    }
}

/// The server got another folder while its program still ran in the one from before. The order waits at the link for the next start.
#[test]
fn an_order_is_not_used_up_in_a_folder_that_the_server_went_out_of() {
    let dir = TempDir::new("azproxy-pull");
    let base = rooms::Base::new(dir.path().join("lib"));
    let store = base.begin(&mut OsRng).unwrap().store().clone();
    perm::write_file(&store.bridge_key_file(), crate::fixtures::keyset().bridge.to_text().as_bytes(), 0o600, true).unwrap();
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let public = public_text(&public);
    control::trust(&store, &public, false).unwrap();
    set_link(&store, LINK).unwrap();
    let proxy = crate::serverlist::here(&store).unwrap();
    let mut setup = Setup { dir, store, sim: LinkSim::new(), secret, public, proxy, limits: Limits::default(), published: RefCell::new(None) };
    setup.publish(vec![removal("a.example.org")]);
    base.enter(rooms::no_network(&mut OsRng).unwrap(), rooms::PATIENCE, &|_| Ok(())).unwrap();
    assert_eq!(setup.look().pull.state, PullState::Down);
    setup.store = rooms::again(&setup.store).unwrap();
    assert_eq!(setup.look().pull.state, PullState::Ok);
}
