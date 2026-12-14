use std::sync::Arc;

use azlin_sdt::{BridgeKey, OwnerKeys, Suite};
use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    fixtures::{container, keyset, Keyset, SITE},
    link::PublicLink,
    link_sim::{Fault, HttpSim, LinkSim},
    status::load_publisher,
};

const ID: &str = "abcdefghijkl";

struct Setup {
    _dir: TempDir,
    store: Store,
    keys: Keyset,
    sim: Arc<LinkSim>,
    place: Place,
    limits: Limits,
}

impl Setup {
    fn new() -> Setup {
        let dir = TempDir::new("azproxy-follow");
        let store = Store::new(dir.path().join("state"));
        store.ensure().unwrap();
        let keys = keyset();
        let link = PublicLink { origin: "https://sim.test".to_string(), id: ID.to_string() };
        let place = Place { source: Source::Url(link), object: String::new(), publisher: Some(keys.owner.publisher()) };
        Setup { _dir: dir, store, keys, sim: LinkSim::new(), place, limits: Limits::default() }
    }

    fn syncer(&self) -> LinkSyncer<'_> {
        LinkSyncer { store: &self.store, place: &self.place, transport: &*self.sim, bridge: &self.keys.bridge, limits: &self.limits }
    }

    fn publish_version(&self, version: u64, files: &[(&str, &[u8])]) {
        let (bytes, _) = container(&self.keys, SITE, version, files);
        self.sim.put(ID, &bytes);
    }

    fn live(&self) -> Option<Site> {
        self.store.current().unwrap().map(|dir| Site::load(&dir).unwrap())
    }

    fn asked(&self) -> usize {
        self.sim.seen().len()
    }
}

fn refused(pass: &Pass) -> &str {
    assert_eq!(pass.status.state, State::Refused, "{:?}", pass.status);
    &pass.status.note
}

#[test]
fn a_link_with_no_file_is_waiting_and_says_what_the_link_answered() {
    let setup = Setup::new();
    let pass = setup.syncer().pass(100, None);
    assert_eq!((pass.status.state, pass.status.version), (State::Waiting, 0), "{:?}", pass.status);
    assert!(pass.status.note.contains("404"), "{}", pass.status.note);
    assert!(pass.switched.is_none());
    assert_eq!(Status::load(&setup.store).unwrap().unwrap().checked, 100);
}

#[test]
fn the_first_version_goes_live_and_the_key_of_the_link_is_the_publisher() {
    let setup = Setup::new();
    setup.publish_version(1, &[("index.html", b"<h1>one</h1>")]);
    let pass = setup.syncer().pass(200, None);
    assert_eq!((pass.status.state, pass.status.version), (State::Serving, 1), "{:?}", pass.status);
    let site = pass.switched.expect("a version went live");
    assert_eq!(site.files().len(), 1);
    assert_eq!(setup.live().unwrap().root, site.root);
    assert_eq!(load_publisher(&setup.store).unwrap(), None, "the key of the link is not written as a pin of the first file");
    let seen = setup.sim.seen();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].range.is_some() && seen[0].if_none_match.is_none(), "{:?}", seen[0]);
    assert!(!setup.store.incoming_dir().join("download.part").exists());
}

#[test]
fn an_index_over_the_share_of_memory_of_a_site_is_refused_with_the_settings_that_raise_it_and_the_live_version_stays() {
    let mut setup = Setup::new();
    // 16 MiB for 256 sites is 64 KiB for each: a value for the test, lower than `set_all` takes.
    setup.limits.memory_mb = 16;
    setup.limits.sites = 256;
    assert_eq!(setup.limits.site_memory_bytes(), 64 * 1024);
    let names: Vec<String> = (0..800).map(|number| format!("p{number:04}.html")).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|name| (name.as_str(), &b"x"[..])).collect();
    setup.publish_version(1, &files[..50]);
    let site = setup.syncer().pass(1, None).switched.expect("50 files fit the share");
    assert!(site.memory_bytes() < setup.limits.site_memory_bytes(), "{} bytes", site.memory_bytes());
    setup.publish_version(2, &files);
    let pass = setup.syncer().pass(2, Some(&site));
    let note = refused(&pass).to_string();
    assert!(note.contains("memory-mb=16") && note.contains("sites=256") && note.contains("raise memory-mb"), "{note}");
    assert!(note.contains("800 files"), "{note}");
    assert_eq!((pass.status.version, setup.live().unwrap().version), (1, 1));
    assert!(setup.store.versions().len() == 1, "the refused file was not decoded: {:?}", setup.store.versions());
}

#[test]
fn the_indexes_of_all_the_sites_of_a_proxy_stay_in_the_total_when_each_one_stays_in_its_share() {
    let limits = Limits { sites: 4, memory_mb: 16, ..Limits::default() };
    limits.check().unwrap();
    let names: Vec<String> = (0..300).map(|number| format!("p{number:04}.html")).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|name| (name.as_str(), &b"x"[..])).collect();
    let mut total = 0;
    for index in 0..limits.sites {
        let mut setup = Setup::new();
        setup.limits = limits.clone();
        setup.publish_version(1 + index as u64, &files);
        let site = setup.syncer().pass(1, None).switched.expect("300 files fit a share of 4 MiB");
        assert!(site.memory_bytes() <= limits.site_memory_bytes());
        total += site.memory_bytes();
    }
    assert!(total <= limits.memory_mb * 1024 * 1024, "{total} bytes for {} sites", limits.sites);
}

#[test]
fn the_second_look_sends_the_etag_and_a_304_changes_nothing() {
    let setup = Setup::new();
    setup.publish_version(1, &[("index.html", b"one")]);
    let site = setup.syncer().pass(1, None).switched.unwrap();
    let before = setup.asked();
    let pass = setup.syncer().pass(2, Some(&site));
    assert!(pass.switched.is_none());
    assert_eq!((pass.status.state, pass.status.checked, pass.status.version), (State::Serving, 2, 1));
    assert_eq!(setup.asked(), before + 1, "one small request");
    let last = setup.sim.seen().pop().unwrap();
    assert!(last.if_none_match.is_some(), "{last:?}");
    assert_eq!(last.status, 304);
}

#[test]
fn a_newer_version_replaces_the_live_one_and_the_old_folder_is_kept() {
    let setup = Setup::new();
    setup.publish_version(1, &[("index.html", b"one")]);
    let first = setup.syncer().pass(1, None).switched.unwrap();
    setup.publish_version(2, &[("index.html", b"two"), ("more.txt", b"more")]);
    let second = setup.syncer().pass(2, Some(&first)).switched.expect("the second version went live");
    assert_eq!((second.version, second.files().len()), (2, 2));
    assert_eq!(setup.live().unwrap().version, 2);
    assert_eq!(setup.store.versions().len(), 2);
    assert!(first.dir().is_dir());
}

#[test]
fn an_older_version_is_refused_by_default_and_not_read_again() {
    let setup = Setup::new();
    setup.publish_version(2, &[("index.html", b"two")]);
    let live = setup.syncer().pass(1, None).switched.unwrap();
    setup.publish_version(1, &[("index.html", b"one")]);
    let pass = setup.syncer().pass(2, Some(&live));
    assert!(refused(&pass).contains("older") && pass.status.note.contains("refuse-older"), "{}", pass.status.note);
    assert_eq!(pass.status.version, 2);
    let ranges = setup.sim.seen().iter().filter(|seen| seen.range.is_some() && seen.status != 304).count();
    let again = setup.syncer().pass(3, Some(&live));
    assert_eq!(refused(&again), refused(&pass));
    assert_eq!(setup.sim.seen().iter().filter(|seen| seen.range.is_some() && seen.status != 304).count(), ranges, "a refused file is not read again");
    assert_eq!(setup.sim.seen().last().unwrap().status, 304);
    assert_eq!(setup.live().unwrap().version, 2);
}

#[test]
fn an_older_version_is_taken_when_refuse_older_is_off() {
    let mut setup = Setup::new();
    setup.limits.refuse_older = false;
    setup.publish_version(2, &[("index.html", b"two")]);
    let live = setup.syncer().pass(1, None).switched.unwrap();
    setup.publish_version(1, &[("index.html", b"one")]);
    let pass = setup.syncer().pass(2, Some(&live));
    assert_eq!((pass.status.state, pass.status.version), (State::Serving, 1), "{:?}", pass.status);
    assert_eq!(setup.live().unwrap().version, 1);
}

#[test]
fn a_file_signed_by_another_key_is_refused_and_a_304_keeps_it_refused() {
    let setup = Setup::new();
    setup.publish_version(1, &[("index.html", b"one")]);
    let live = setup.syncer().pass(1, None).switched.unwrap();
    let intruder = Keyset { owner: OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap(), bridge: BridgeKey::from_text(&setup.keys.bridge.to_text()).unwrap() };
    let (bytes, _) = container(&intruder, SITE, 2, &[("index.html", b"hacked")]);
    setup.sim.put(ID, &bytes);
    let pass = setup.syncer().pass(2, Some(&live));
    assert!(refused(&pass).contains("sdt-reject-signer"), "{}", pass.status.note);
    let again = setup.syncer().pass(3, Some(&live));
    assert_eq!(refused(&again), refused(&pass));
    assert_eq!(setup.sim.seen().last().unwrap().status, 304);
    assert_eq!(setup.live().unwrap().version, 1);
}

#[test]
fn a_link_that_is_gone_keeps_the_live_version_answering() {
    let setup = Setup::new();
    setup.publish_version(1, &[("index.html", b"one")]);
    let live = setup.syncer().pass(1, None).switched.unwrap();
    setup.sim.remove(ID);
    let pass = setup.syncer().pass(2, Some(&live));
    assert_eq!((pass.status.state, pass.status.version), (State::Serving, 1), "{:?}", pass.status);
    assert!(pass.status.note.contains("404") && pass.status.note.contains("still answers"), "{}", pass.status.note);
    setup.publish_version(1, &[("index.html", b"one")]);
    setup.sim.fault(ID, Fault::Status(410));
    let pass = setup.syncer().pass(3, Some(&live));
    assert!(pass.status.note.contains("410"), "{}", pass.status.note);
    assert_eq!(setup.live().unwrap().version, 1);
}

#[test]
fn a_link_that_cannot_answer_is_down_and_the_live_version_stays() {
    let setup = Setup::new();
    setup.publish_version(1, &[("index.html", b"one")]);
    let live = setup.syncer().pass(1, None).switched.unwrap();
    setup.sim.fault(ID, Fault::Status(503));
    let pass = setup.syncer().pass(2, Some(&live));
    assert_eq!((pass.status.state, pass.status.version), (State::Down, 1), "{:?}", pass.status);
    setup.sim.fault(ID, Fault::Redirect);
    let pass = setup.syncer().pass(3, Some(&live));
    assert_eq!(pass.status.state, State::Down, "{:?}", pass.status);
    assert!(pass.status.note.contains("redirect"), "{}", pass.status.note);
    setup.sim.clear_fault(ID);
    let pass = setup.syncer().pass(4, Some(&live));
    assert_eq!(pass.status.state, State::Serving, "{:?}", pass.status);
    assert_eq!(setup.live().unwrap().version, 1);
}

#[test]
fn a_file_over_the_cap_is_refused_with_the_setting_that_raises_it_and_not_read_again() {
    let mut setup = Setup::new();
    setup.limits.sdt.container_bytes = 100;
    setup.publish_version(1, &[("index.html", b"one")]);
    let pass = setup.syncer().pass(1, None);
    assert!(refused(&pass).contains("container-bytes"), "{}", pass.status.note);
    let asked = setup.asked();
    let again = setup.syncer().pass(2, None);
    assert_eq!(refused(&again), refused(&pass));
    assert_eq!(setup.asked(), asked + 1);
    assert_eq!(setup.sim.seen().last().unwrap().status, 304, "the second look is one small request");
    assert!(setup.live().is_none());
}

#[test]
fn what_a_server_says_with_a_410_or_a_403_is_shown_and_the_live_version_stays() {
    let setup = Setup::new();
    setup.publish_version(1, &[("index.html", b"one")]);
    let site = setup.syncer().pass(1, None).switched.expect("version 1 is live");
    setup.sim.fault(ID, Fault::StatusText(410, "this link is paused: ask the owner".to_string()));
    let paused = setup.syncer().pass(2, Some(&site));
    assert_eq!(paused.status.state, State::Serving, "{:?}", paused.status);
    assert!(paused.status.note.contains("(the server says: \"this link is paused: ask the owner\")") && paused.status.note.contains("the live version still answers"), "{}", paused.status.note);
    assert!(paused.switched.is_none());
    setup.sim.fault(ID, Fault::StatusText(403, "your plan allows 10 downloads a day".to_string()));
    let denied = setup.syncer().pass(3, Some(&site));
    assert_eq!(denied.status.state, State::Down);
    assert!(denied.status.note.contains("The server says: \"your plan allows 10 downloads a day\""), "{}", denied.status.note);
    assert_eq!(denied.status.version, 1, "the live version is named and keeps answering");
}

#[test]
fn a_file_that_is_no_container_is_refused() {
    let setup = Setup::new();
    setup.sim.put(ID, &b"this is not a container, and it is not small enough to be cut short by the head size alone: ".repeat(200));
    let pass = setup.syncer().pass(1, None);
    assert!(refused(&pass).contains("sdt-reject"), "{}", pass.status.note);
    assert!(setup.live().is_none());
}

#[test]
fn a_place_that_is_no_link_is_a_config_failure() {
    let mut setup = Setup::new();
    setup.place.source = Source::Folder(std::path::PathBuf::from("/nowhere"));
    let failure = setup.syncer().look(None).unwrap_err();
    assert_eq!(failure.code, "place-url");
}

#[test]
fn the_same_look_over_real_http_gives_the_same_answers() {
    let mut setup = Setup::new();
    let server = HttpSim::start(&setup.sim);
    let link = PublicLink { origin: format!("http://{}", server.addr), id: ID.to_string() };
    setup.place.source = Source::Url(link);
    let transport = azdrive_cli::transport::UreqTransport::new();
    let syncer = LinkSyncer { store: &setup.store, place: &setup.place, transport: &transport, bridge: &setup.keys.bridge, limits: &setup.limits };
    assert_eq!(syncer.pass(1, None).status.state, State::Waiting);
    setup.publish_version(1, &[("index.html", b"over http")]);
    let pass = syncer.pass(2, None);
    let site = pass.switched.expect("a version went live over http");
    assert_eq!(site.version, 1);
    let same = syncer.pass(3, Some(&site));
    assert!(same.switched.is_none());
    assert_eq!(setup.sim.seen().last().unwrap().status, 304);
    setup.publish_version(2, &[("index.html", b"two over http")]);
    assert_eq!(syncer.pass(4, Some(&site)).switched.unwrap().version, 2);
}
