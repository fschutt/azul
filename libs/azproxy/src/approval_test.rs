use std::sync::Arc;

use azul_storage::testing::TempDir;

use super::*;
use crate::{
    fixtures::{authored, container_with, keyset, small_site, Keyset, HOST, PROGRAM, SITE},
    follow::LinkSyncer,
    limits::Limits,
    link::PublicLink,
    link_sim::LinkSim,
    place::{Place, Source},
    plan::{Plan, Rollout},
    push::{accept, Accepted},
    records::{self, Body, Record},
};

const NOW: u64 = 1_800_000_000;
/// A page that may reach nothing but itself.
const CLOSED: &str = "\n[[header]]\nmatch = \"/*\"\nset = { Content-Security-Policy = \"default-src 'self'; form-action 'self'\" }\n";
/// The same page with one host more.
const WIDER: &str = "\n[[header]]\nmatch = \"/*\"\nset = { Content-Security-Policy = \"default-src 'self'; form-action 'self'; connect-src 'self' https://api.example.net\" }\n";

struct Setup {
    dir: TempDir,
    proxy: Store,
    site: Store,
    keys: Keyset,
}

fn setup() -> Setup {
    let dir = TempDir::new("azproxy-approval");
    let proxy = Store::new(dir.path().join("root"));
    crate::commands::make_keys(&proxy, crate::commands::Keys::Missing, &mut Vec::new()).unwrap();
    let site = proxy.ensure_site(HOST).unwrap();
    Setup { dir, proxy, site, keys: keyset() }
}

impl Setup {
    fn file_of(&self, keys: &Keyset, site: [u8; 16], version: u64, more: &str) -> (PathBuf, [u8; 32]) {
        let (bytes, written) = container_with(keys, &authored(more), site, version, &small_site());
        let path = self.dir.path().join(format!("{version}-{}.sdt", hex(&written.root[..4])));
        fs::write(&path, bytes).unwrap();
        (path, written.root)
    }

    fn file(&self, version: u64, more: &str) -> (PathBuf, [u8; 32]) {
        self.file_of(&self.keys, SITE, version, more)
    }

    fn approve(&self, keys: &Keyset, root: [u8; 32], later: bool) {
        let build = ApprovedBuild { publisher: keys.owner.publisher(), root, later };
        set(&self.proxy, HOST, Some(&build), &SdtLimits::default()).unwrap();
    }

    fn accept(&self, file: &std::path::Path) -> Result<Accepted, Failure> {
        accept(&self.site, &Limits::default(), NOW, file, crate::push::Put::AsSet)
    }

    fn refused(&self, file: &std::path::Path) -> String {
        let failure = self.accept(file).unwrap_err();
        assert_eq!(failure.code, "refused", "{}", failure.message);
        failure.message
    }
}

#[test]
fn the_approved_build_goes_live_and_another_build_is_refused() {
    let setup = setup();
    let (one, root) = setup.file(1, CLOSED);
    let (swapped, _) = setup.file(1, WIDER);
    setup.approve(&setup.keys, root, false);
    let why = setup.refused(&swapped);
    assert!(why.contains("sdt-needs-approval"), "{why}");
    assert_eq!(setup.accept(&one).unwrap(), Accepted::Live { version: 1, files: 4 });
    // without --later every next version asks again, also one that asks for nothing new
    let (two, _) = setup.file(2, CLOSED);
    assert!(setup.refused(&two).contains("every version of this site needs the approval of an admin"));
}

#[test]
fn a_later_build_follows_when_it_asks_for_nothing_new_and_waits_when_it_does() {
    let setup = setup();
    let (one, root) = setup.file(1, CLOSED);
    setup.approve(&setup.keys, root, true);
    // before the approved build is there, nothing can be compared
    let (two, _) = setup.file(2, CLOSED);
    assert!(setup.refused(&two).contains("not on this server yet"));
    setup.accept(&one).unwrap();
    assert_eq!(setup.accept(&two).unwrap(), Accepted::Live { version: 2, files: 4 });
    let (three, wider_root) = setup.file(3, WIDER);
    let why = setup.refused(&three);
    assert!(why.contains("asks for something new") && why.contains("outgoing load api.example.net"), "{why}");
    // the live version keeps answering, and the approval of the third one lets it on
    assert_eq!(crate::site::Live::read(&setup.site.current().unwrap().unwrap()).unwrap().version, 2);
    setup.approve(&setup.keys, wider_root, true);
    assert_eq!(setup.accept(&three).unwrap(), Accepted::Live { version: 3, files: 4 });
    // asking for less is not new
    let (four, _) = setup.file(4, CLOSED);
    assert_eq!(setup.accept(&four).unwrap(), Accepted::Live { version: 4, files: 4 });
}

#[test]
fn another_publisher_gets_on_the_site_only_with_its_own_approval() {
    let setup = setup();
    let (one, root) = setup.file(5, CLOSED);
    setup.approve(&setup.keys, root, true);
    setup.accept(&one).unwrap();
    let other = keyset();
    // another key, another site id, a lower number: what a second person's computer makes
    let (theirs, their_root) = setup.file_of(&other, [0xb2; 16], 1, CLOSED);
    assert!(setup.refused(&theirs).contains("sdt-reject-signer"));
    setup.approve(&other, their_root, true);
    assert_eq!(setup.accept(&theirs).unwrap(), Accepted::Live { version: 1, files: 4 });
    // the site moved: the first publisher is out
    let (again, _) = setup.file(6, CLOSED);
    assert!(setup.refused(&again).contains("sdt-reject-signer"));
    assert_eq!(crate::status::load_publisher(&setup.site).unwrap(), Some(other.owner.publisher()));
}

#[test]
fn an_older_build_does_not_come_back_by_the_rule_for_later_builds() {
    let setup = setup();
    let limits = Limits { refuse_older: false, ..Limits::default() };
    let (three, root) = setup.file(3, CLOSED);
    setup.approve(&setup.keys, root, true);
    accept(&setup.site, &limits, NOW, &three, crate::push::Put::AsSet).unwrap();
    let (two, _) = setup.file(2, CLOSED);
    let failure = accept(&setup.site, &limits, NOW, &two, crate::push::Put::AsSet).unwrap_err();
    assert!(failure.message.contains("not newer than the approved version"), "{}", failure.message);
}

#[test]
fn a_build_that_a_rollout_record_names_needs_no_approval_and_off_ends_it() {
    let setup = setup();
    let (one, root) = setup.file(1, CLOSED);
    setup.approve(&setup.keys, root, false);
    setup.accept(&one).unwrap();
    let (two, wide_root) = setup.file(2, WIDER);
    setup.refused(&two);
    Plan::update(&setup.site, |plan| {
        plan.mode = crate::plan::Mode::Staged;
        plan.rollout = Some(Rollout { new: wide_root, old: Some(root), percent: 10, issued: NOW });
        Ok(())
    })
    .unwrap();
    assert_eq!(setup.accept(&two).unwrap(), Accepted::Staged { version: 2, files: 4, holds: crate::app_database::Holds::Nothing });
    set(&setup.proxy, HOST, None, &SdtLimits::default()).unwrap();
    assert_eq!(load(&setup.proxy, HOST).unwrap(), None);
    let (three, _) = setup.file(3, WIDER);
    assert_eq!(setup.accept(&three).unwrap(), Accepted::Staged { version: 3, files: 4, holds: crate::app_database::Holds::Nothing });
}

#[test]
fn an_approval_of_the_live_build_is_compared_with_at_once() {
    let setup = setup();
    let (one, root) = setup.file(1, CLOSED);
    setup.accept(&one).unwrap();
    setup.approve(&setup.keys, root, true);
    assert_eq!(load(&setup.proxy, HOST).unwrap().unwrap().version, Some(1));
    let (two, _) = setup.file(2, CLOSED);
    assert_eq!(setup.accept(&two).unwrap(), Accepted::Live { version: 2, files: 4 });
    // it was live when it was approved, so nothing waits for it: the file does not come back either
    assert!(setup.refused(&one).contains("an older version is refused"));
}

#[test]
fn a_damaged_approval_stops_the_site_and_is_never_no_approval() {
    let setup = setup();
    let (one, root) = setup.file(1, CLOSED);
    setup.approve(&setup.keys, root, true);
    let path = file(&setup.proxy, HOST);
    let good = fs::read_to_string(&path).unwrap();
    for bad in ["", "azproxy-approval 1\n", &good.replace("later yes", "later maybe"), &format!("{good}more\n"), &good.replace("taken no", "taken 1")] {
        fs::write(&path, bad).unwrap();
        assert_eq!(setup.accept(&one).unwrap_err().code, "approval-file", "{bad:?}");
    }
    fs::write(&path, good).unwrap();
    setup.accept(&one).unwrap();
}

#[test]
fn the_record_is_signed_text_that_reads_back_and_reaches_the_proxy() {
    let setup = setup();
    let (public, secret) = records::generate_control_key(&mut azul_crypto::rng::OsRng).unwrap();
    crate::control::trust(&setup.proxy, &records::public_text(&public), false).unwrap();
    let server = crate::serverlist::here(&setup.proxy).unwrap();
    let (one, root) = setup.file(1, CLOSED);
    let build = ApprovedBuild { publisher: setup.keys.owner.publisher(), root, later: true };
    let record = Record { proxy: server, seq: 7, issued: NOW, until: None, body: Body::Approval { host: HOST.to_string(), build: Some(build.clone()) } };
    assert_eq!(Record::from_line(&record.to_line()).unwrap(), record);
    let off = Record { body: Body::Approval { host: HOST.to_string(), build: None }, ..record.clone() };
    assert_eq!(Record::from_line(&off.to_line()).unwrap(), off);
    assert!(Record::from_line(&off.to_line().replace("\"later\":false", "\"later\":true")).is_err(), "no build and later is no approval");
    let entry = records::sign(&secret, &record, NOW, &mut azul_crypto::rng::OsRng).unwrap();
    let bundle = records::bundle_text(&[entry]);
    let report = crate::control::apply(&setup.proxy, &bundle, NOW).unwrap();
    assert_eq!((report.applied, report.refused), (1, 0), "{:?}", report.lines);
    assert_eq!(load(&setup.proxy, HOST).unwrap().unwrap().build, build);
    // the same record again is a replay, and one that another key signed is none
    assert_eq!(crate::control::apply(&setup.proxy, &bundle, NOW).unwrap().replayed, 1);
    let (_, forger) = records::generate_control_key(&mut azul_crypto::rng::OsRng).unwrap();
    let forged = Record { seq: 8, body: Body::Approval { host: HOST.to_string(), build: None }, ..record };
    let entry = records::sign(&forger, &forged, NOW, &mut azul_crypto::rng::OsRng).unwrap();
    assert_eq!(crate::control::apply(&setup.proxy, &records::bundle_text(&[entry]), NOW).unwrap().refused, 1);
    assert!(load(&setup.proxy, HOST).unwrap().is_some());
    setup.accept(&one).unwrap();
    assert_eq!(PROGRAM, env!("CARGO_PKG_VERSION"));
}

#[test]
fn the_approved_file_does_not_come_back_over_a_newer_version() {
    let setup = setup();
    let (one, root) = setup.file(1, CLOSED);
    setup.approve(&setup.keys, root, true);
    assert!(load(&setup.proxy, HOST).unwrap().unwrap().waits_for(&root), "nothing is live yet");
    setup.accept(&one).unwrap();
    assert!(!load(&setup.proxy, HOST).unwrap().unwrap().waits_for(&root));
    let (two, _) = setup.file(2, CLOSED);
    setup.accept(&two).unwrap();
    // whoever kept the first file and can put it where the proxy looks does not bring it back
    let why = setup.refused(&one);
    assert!(why.contains("an older version is refused"), "{why}");
    assert_eq!(crate::site::Live::read(&setup.site.current().unwrap().unwrap()).unwrap().version, 2);
    // the owner can: a new approval of it is a new decision, also when the proxy has the build already
    setup.approve(&setup.keys, root, true);
    assert_eq!(setup.accept(&one).unwrap(), Accepted::Live { version: 1, files: 4 });
}

#[test]
fn a_preview_link_opens_the_site_to_no_version() {
    let setup = setup();
    let (one, root) = setup.file(1, CLOSED);
    setup.approve(&setup.keys, root, false);
    setup.accept(&one).unwrap();
    let (wide, wide_root) = setup.file(2, WIDER);
    // the grant ran out long ago, or is good for a day: it is for one browser either way
    for until in [NOW - 1000, NOW + 86_400] {
        Plan::update(&setup.site, |plan| {
            plan.grants = vec![crate::plan::Grant { root: wide_root, token: [7; crate::plan::HASH_BYTES], until }];
            Ok(())
        })
        .unwrap();
        assert!(setup.refused(&wide).contains("(sdt-needs-approval)"));
    }
    // without an approval a preview names a version as before
    set(&setup.proxy, HOST, None, &SdtLimits::default()).unwrap();
    setup.accept(&wide).unwrap();
}

#[test]
fn an_approval_lets_a_follower_ask_again_for_a_file_that_it_refused() {
    let setup = setup();
    let seen = setup.site.seen_file();
    fs::create_dir_all(seen.parent().unwrap()).unwrap();
    fs::write(&seen, "refused before").unwrap();
    let (_, root) = setup.file(1, CLOSED);
    setup.approve(&setup.keys, root, false);
    assert!(!seen.exists());
}

#[test]
fn the_computer_of_the_owner_remembers_what_it_approved() {
    let dir = TempDir::new("azproxy-approval-home");
    let home = Home::new(dir.path().join("home"));
    assert_eq!(remembered(&home, HOST), None);
    remember(&home, HOST, None).unwrap();
    let build = ApprovedBuild { publisher: [1; 32], root: [2; 32], later: true };
    remember(&home, HOST, Some(&build)).unwrap();
    assert_eq!(remembered(&home, HOST), Some(build.clone()));
    assert_eq!(word_of(&build), format!("{} {} later", "01".repeat(32), "02".repeat(32)));
    // the listing of a proxy says the same words
    let setup = setup();
    let (one, root) = setup.file(1, CLOSED);
    setup.approve(&setup.keys, root, false);
    setup.accept(&one).unwrap();
    let ours = ApprovedBuild { publisher: setup.keys.owner.publisher(), root, later: false };
    let row = crate::sitelist::collect(&setup.proxy, NOW, None).unwrap().remove(0);
    assert_eq!(row.approval.as_deref(), Some(word_of(&ours).as_str()));
    assert_eq!(crate::sitelist::SiteInfo::from_json(&row.to_json()).unwrap().approval, row.approval);
    remember(&home, HOST, None).unwrap();
    assert_eq!(remembered(&home, HOST), None);
}

#[test]
fn a_later_version_without_a_limit_of_the_approved_one_waits() {
    let setup = setup();
    let guarded = format!("\n[[limit]]\nmatch = \"/login\"\nper_address = \"5/min\"\n{CLOSED}");
    let (one, root) = setup.file(1, &guarded);
    setup.approve(&setup.keys, root, true);
    setup.accept(&one).unwrap();
    let (open, _) = setup.file(2, CLOSED);
    let why = setup.refused(&open);
    assert!(why.contains("no longer closed limit /login ") && why.contains("(sdt-needs-approval)"), "{why}");
    let (same, _) = setup.file(3, &guarded);
    setup.accept(&same).unwrap();
}

#[test]
fn ask_again_closes_what_a_publisher_had_and_nothing_else() {
    let setup = setup();
    let key = setup.keys.owner.publisher();
    let (one, root) = setup.file(1, CLOSED);
    setup.approve(&setup.keys, root, true);
    setup.accept(&one).unwrap();
    ask_again(&setup.proxy, HOST, &[9; 32]).unwrap();
    assert!(load(&setup.proxy, HOST).unwrap().unwrap().build.later, "the record names another publisher");
    ask_again(&setup.proxy, HOST, &key).unwrap();
    let (two, _) = setup.file(2, CLOSED);
    assert!(setup.refused(&two).contains("(sdt-needs-approval)"));
    assert_eq!(setup.site.current().unwrap().map(|dir| crate::site::Live::read(&dir).unwrap().version), Some(1), "what is live stays live");
    // twice is the same as once, and an approval opens it again
    ask_again(&setup.proxy, HOST, &key).unwrap();
    let (three, root) = setup.file(3, CLOSED);
    setup.approve(&setup.keys, root, false);
    setup.accept(&three).unwrap();
}

#[test]
fn ask_again_closes_a_site_that_never_had_an_approval() {
    let setup = setup();
    let key = setup.keys.owner.publisher();
    ask_again(&setup.proxy, HOST, &key).unwrap();
    assert_eq!(load(&setup.proxy, HOST).unwrap(), None, "a site of nobody is no site of this publisher");
    let (one, root) = setup.file(1, CLOSED);
    setup.accept(&one).unwrap();
    ask_again(&setup.proxy, HOST, &key).unwrap();
    let approval = load(&setup.proxy, HOST).unwrap().unwrap();
    assert_eq!((approval.build.root, approval.build.later, approval.version, approval.taken), (root, false, Some(1), true));
    let (two, _) = setup.file(2, CLOSED);
    assert!(setup.refused(&two).contains("(sdt-needs-approval)"));
}

#[test]
fn an_approval_that_was_held_back_does_not_open_what_was_closed_after_it() {
    let build = ApprovedBuild { publisher: [1; 32], root: [2; 32], later: true };
    let record = |body| Record { proxy: crate::records::ForServer::alone("ab".repeat(16)), seq: 1, issued: NOW, until: None, body };
    let (open, close) = (record(Body::Approval { host: HOST.to_string(), build: Some(build) }), record(Body::AskAgain { host: HOST.to_string(), publisher: [1; 32] }));
    assert_eq!(open.counter(), close.counter());
    assert_eq!((close.kind(), close.to_line().contains("build")), ("ask-again", false));
    assert_eq!(Record::from_line(&close.to_line()).unwrap(), close);
    assert!(Record::from_line(&close.to_line().replace(&"01".repeat(32), "01")).is_err());
    let dir = TempDir::new("azproxy-approval-ended");
    let home = Home::new(dir.path().join("home"));
    remember(&home, HOST, Some(&ApprovedBuild { publisher: [1; 32], root: [2; 32], later: true })).unwrap();
    remember_ended(&home, HOST, &[3; 32]).unwrap();
    assert!(remembered(&home, HOST).unwrap().later);
    remember_ended(&home, HOST, &[1; 32]).unwrap();
    assert!(!remembered(&home, HOST).unwrap().later);
}

#[test]
fn a_site_that_follows_a_link_is_the_publishers_and_closes_like_the_others() {
    const ID: &str = "abcdefghijkl";
    // with a live version, and before the first one
    for live in [true, false] {
        let setup = setup();
        let key = setup.keys.owner.publisher();
        let place = Place { source: Source::Url(PublicLink { origin: "https://sim.test".to_string(), id: ID.to_string() }), object: String::new(), publisher: Some(key) };
        fs::create_dir_all(setup.site.place_file().parent().unwrap()).unwrap();
        fs::write(setup.site.place_file(), place.to_text()).unwrap();
        let sim: Arc<LinkSim> = LinkSim::new();
        let limits = Limits::default();
        let mut now = 100;
        let mut follow = |version: u64| {
            sim.put(ID, &fs::read(setup.file(version, CLOSED).0).unwrap());
            now += 100;
            let current = setup.site.current().unwrap().map(|dir| crate::site::Site::load(&dir).unwrap());
            LinkSyncer { store: &setup.site, place: &place, transport: &*sim, limits: &limits }.pass(now, current.as_ref()).switched.is_some()
        };
        if live {
            assert!(follow(1));
        }
        assert_eq!(load_publisher(&setup.site).unwrap(), None, "no file says whose it is, only the place");
        let row = crate::sitelist::collect(&setup.proxy, NOW, None).unwrap().remove(0);
        assert_eq!((row.publisher.as_deref(), row.follows.is_some(), row.approval), (Some(hex(&key).as_str()), true, None), "the list says whose it is");
        ask_again(&setup.proxy, HOST, &key).unwrap();
        assert!(!follow(2), "live before: {live}");
        assert_eq!(setup.site.current().unwrap().is_some(), live, "what is live stays live, and nothing new comes");
    }
}

/// No approval file means that the site needs none. So a disk that does not say whether the file is there must not read as one without it.
#[test]
fn an_approval_that_cannot_be_looked_at_is_a_failure_and_not_a_site_without_one() {
    let setup = setup();
    assert_eq!(load(&setup.proxy, HOST).unwrap().map(|_| ()), None);
    // where the folder of the approvals should be lies a file
    std::fs::create_dir_all(super::dir(&setup.proxy)).unwrap();
    std::fs::remove_dir(super::dir(&setup.proxy)).unwrap();
    std::fs::write(super::dir(&setup.proxy), b"").unwrap();
    assert_eq!(load(&setup.proxy, HOST).map(|_| ()).unwrap_err().exit, 74);
}
