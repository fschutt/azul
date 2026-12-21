use azul_storage::testing::TempDir;

use super::*;
use crate::{
    fixtures::{authored, container_with, keyset, small_site, Keyset, HOST, PROGRAM, SITE},
    limits::Limits,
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
    crate::commands::keygen(proxy.root(), &mut Vec::new()).unwrap();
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
        accept(&self.site, &Limits::default(), NOW, file, false)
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
    accept(&setup.site, &limits, NOW, &three, false).unwrap();
    let (two, _) = setup.file(2, CLOSED);
    let failure = accept(&setup.site, &limits, NOW, &two, false).unwrap_err();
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
    assert_eq!(setup.accept(&two).unwrap(), Accepted::Staged { version: 2, files: 4 });
    set(&setup.proxy, HOST, None, &SdtLimits::default()).unwrap();
    assert_eq!(load(&setup.proxy, HOST).unwrap(), None);
    let (three, _) = setup.file(3, WIDER);
    assert_eq!(setup.accept(&three).unwrap(), Accepted::Staged { version: 3, files: 4 });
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
}

#[test]
fn a_damaged_approval_stops_the_site_and_is_never_no_approval() {
    let setup = setup();
    let (one, root) = setup.file(1, CLOSED);
    setup.approve(&setup.keys, root, true);
    let path = file(&setup.proxy, HOST);
    let good = fs::read_to_string(&path).unwrap();
    for bad in ["", "azproxy-approval 1\n", &good.replace("later yes", "later maybe"), &format!("{good}more\n")] {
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
    let fingerprint = crate::control::proxy_fingerprint(&setup.proxy).unwrap();
    let (one, root) = setup.file(1, CLOSED);
    let build = ApprovedBuild { publisher: setup.keys.owner.publisher(), root, later: true };
    let record = Record { proxy: fingerprint, seq: 7, issued: NOW, until: None, body: Body::Approval { host: HOST.to_string(), build: Some(build.clone()) } };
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
