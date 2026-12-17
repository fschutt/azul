use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use azlin_sdt::{BridgeKey, OwnerKeys, Suite};
use azul_crypto::rng::OsRng;
use azul_storage::{testing::TempDir, ListPage, ListRequest, LocalDrive};

use super::*;
use crate::{
    fixtures::{container, keyset, put, Keyset, SITE},
    status::load_publisher,
};

/// A folder drive that counts what is read and can be taken down.
struct Counting {
    inner: LocalDrive,
    heads: AtomicUsize,
    ranges: AtomicUsize,
    down: AtomicBool,
}

impl Drive for Counting {
    fn list(&self, request: &ListRequest) -> Result<ListPage, DriveError> {
        self.inner.list(request)
    }

    fn get(&self, key: &str) -> Result<Vec<u8>, DriveError> {
        self.inner.get(key)
    }

    fn get_range(&self, key: &str, range: ByteRange) -> Result<Vec<u8>, DriveError> {
        self.ranges.fetch_add(1, Ordering::SeqCst);
        self.inner.get_range(key, range)
    }

    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), DriveError> {
        self.inner.put(key, bytes)
    }

    fn delete(&self, key: &str) -> Result<(), DriveError> {
        self.inner.delete(key)
    }

    fn head(&self, key: &str) -> Result<ObjectInfo, DriveError> {
        self.heads.fetch_add(1, Ordering::SeqCst);
        if self.down.load(Ordering::SeqCst) {
            return Err(DriveError::Transport("the network is down".to_string()));
        }
        self.inner.head(key)
    }
}

struct Setup {
    dir: TempDir,
    store: Store,
    keys: Keyset,
    drive: Counting,
    place: Place,
    limits: Limits,
    stamp: u64,
}

impl Setup {
    fn new() -> Setup {
        let dir = TempDir::new("azproxy-sync");
        let store = Store::new(dir.path().join("state"));
        store.ensure().unwrap();
        let drive_root = dir.path().join("drive");
        std::fs::create_dir_all(&drive_root).unwrap();
        let place = Place { source: crate::place::Source::Folder(drive_root.clone()), object: "pages/site.sdt".to_string(), publisher: None };
        let drive = Counting { inner: LocalDrive::without_manifest(&drive_root), heads: AtomicUsize::new(0), ranges: AtomicUsize::new(0), down: AtomicBool::new(false) };
        Setup { dir, store, keys: keyset(), drive, place, limits: Limits::default(), stamp: 1_700_000_000 }
    }

    fn syncer(&self) -> Syncer<'_> {
        Syncer { store: &self.store, place: &self.place, drive: &self.drive, limits: &self.limits }
    }

    fn publish(&mut self, bytes: &[u8]) {
        self.stamp += 10;
        put(&self.dir.path().join("drive"), "pages/site.sdt", bytes, self.stamp);
    }

    fn publish_version(&mut self, version: u64, files: &[(&str, &[u8])]) {
        let (bytes, _) = container(&self.keys, SITE, version, files);
        self.publish(&bytes);
    }

    fn ranges(&self) -> usize {
        self.drive.ranges.load(Ordering::SeqCst)
    }

    fn live(&self) -> Option<Site> {
        self.store.current().unwrap().map(|dir| Site::load(&dir).unwrap())
    }
}

fn refused(pass: &Pass) -> &str {
    assert_eq!(pass.status.state, State::Refused, "{:?}", pass.status);
    &pass.status.note
}

#[test]
fn a_place_with_no_file_is_waiting() {
    let setup = Setup::new();
    let pass = setup.syncer().pass(100, None);
    assert_eq!((pass.status.state, pass.status.version), (State::Waiting, 0));
    assert!(pass.switched.is_none());
    assert_eq!(Status::load(&setup.store).unwrap().unwrap().checked, 100);
}

#[test]
fn the_first_version_goes_live_and_pins_the_publisher() {
    let mut setup = Setup::new();
    setup.publish_version(1, &[("index.html", b"<h1>one</h1>")]);
    let pass = setup.syncer().pass(200, None);
    assert_eq!((pass.status.state, pass.status.version), (State::Serving, 1), "{:?}", pass.status);
    let site = pass.switched.expect("a version went live");
    assert_eq!(site.files().len(), 1);
    assert_eq!(setup.live().unwrap().root, site.root);
    assert_eq!(load_publisher(&setup.store).unwrap(), Some(setup.keys.owner.publisher()));
    assert!(setup.ranges() >= 1);
    assert!(!setup.store.incoming_dir().join("download.part").exists());
}

#[test]
fn a_look_at_the_same_file_reads_nothing() {
    let mut setup = Setup::new();
    setup.publish_version(1, &[("index.html", b"one")]);
    let site = setup.syncer().pass(1, None).switched.unwrap();
    let ranges = setup.ranges();
    let pass = setup.syncer().pass(2, Some(&site));
    assert!(pass.switched.is_none());
    assert_eq!((pass.status.state, pass.status.checked), (State::Serving, 2));
    assert_eq!(setup.ranges(), ranges, "no byte was read");
}

#[test]
fn a_newer_version_replaces_the_live_one_and_the_old_folder_is_kept() {
    let mut setup = Setup::new();
    setup.publish_version(1, &[("index.html", b"one")]);
    let first = setup.syncer().pass(1, None).switched.unwrap();
    setup.publish_version(2, &[("index.html", b"two"), ("more.txt", b"more")]);
    let pass = setup.syncer().pass(2, Some(&first));
    let second = pass.switched.expect("the second version went live");
    assert_eq!((second.version, second.files().len()), (2, 2));
    assert_eq!(setup.live().unwrap().version, 2);
    assert_eq!(setup.store.versions().len(), 2);
    assert!(first.dir().is_dir(), "the old version stays on disk");
}

#[test]
fn only_the_versions_kept_stay_on_disk() {
    let mut setup = Setup::new();
    setup.limits.versions_kept = 2;
    let mut live: Option<Site> = None;
    for version in 1..=4u64 {
        setup.publish_version(version, &[("index.html", format!("v{version}").as_bytes())]);
        live = setup.syncer().pass(version, live.as_ref()).switched.or(live);
    }
    assert_eq!(live.unwrap().version, 4);
    assert_eq!(setup.store.versions().len(), 2);
}

#[test]
fn an_older_version_is_refused_once_and_the_live_one_stays() {
    let mut setup = Setup::new();
    setup.publish_version(2, &[("index.html", b"two")]);
    let live = setup.syncer().pass(1, None).switched.unwrap();
    setup.publish_version(1, &[("index.html", b"one")]);
    let pass = setup.syncer().pass(2, Some(&live));
    assert!(refused(&pass).contains("older"), "{}", pass.status.note);
    assert_eq!(pass.status.version, 2);
    assert!(pass.switched.is_none());
    let ranges = setup.ranges();
    let again = setup.syncer().pass(3, Some(&live));
    assert_eq!(refused(&again), refused(&pass));
    assert_eq!(setup.ranges(), ranges, "a refused file is not read again");
    assert_eq!(setup.live().unwrap().version, 2);
}

#[test]
fn the_same_version_again_is_the_same_file_and_another_content_under_it_is_refused() {
    let mut setup = Setup::new();
    let files: [(&str, &[u8]); 1] = [("index.html", b"one")];
    setup.publish_version(1, &files);
    let live = setup.syncer().pass(1, None).switched.unwrap();
    setup.publish_version(1, &files);
    let pass = setup.syncer().pass(2, Some(&live));
    assert!(pass.switched.is_none());
    assert_eq!(pass.status.state, State::Serving, "{:?}", pass.status);
    setup.publish_version(1, &[("index.html", b"other")]);
    let pass = setup.syncer().pass(3, Some(&live));
    assert!(refused(&pass).contains("version number is used once"), "{}", pass.status.note);
}

#[test]
fn another_site_is_refused() {
    let mut setup = Setup::new();
    setup.publish_version(1, &[("index.html", b"one")]);
    let live = setup.syncer().pass(1, None).switched.unwrap();
    let (bytes, _) = container(&setup.keys, [0xb2; 16], 5, &[("index.html", b"another")]);
    setup.publish(&bytes);
    let pass = setup.syncer().pass(2, Some(&live));
    assert!(refused(&pass).contains("another site"), "{}", pass.status.note);
}

#[test]
fn a_signature_by_another_key_is_refused_after_the_first_version_pinned_the_publisher() {
    let mut setup = Setup::new();
    setup.publish_version(1, &[("index.html", b"one")]);
    let live = setup.syncer().pass(1, None).switched.unwrap();
    let intruder = Keyset { owner: OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap(), bridge: BridgeKey::from_text(&setup.keys.bridge.to_text()).unwrap() };
    let (bytes, _) = container(&intruder, SITE, 2, &[("index.html", b"hacked")]);
    setup.publish(&bytes);
    let pass = setup.syncer().pass(2, Some(&live));
    assert!(refused(&pass).contains("sdt-reject-signer"), "{}", pass.status.note);
    assert_eq!(setup.live().unwrap().version, 1);
}

#[test]
fn a_publisher_in_the_place_file_is_checked_from_the_first_version_on() {
    let mut setup = Setup::new();
    setup.place.publisher = Some([7; 32]);
    setup.publish_version(1, &[("index.html", b"one")]);
    let pass = setup.syncer().pass(1, None);
    assert!(refused(&pass).contains("sdt-reject-signer"), "{}", pass.status.note);
    assert_eq!(setup.live().map(|site| site.version), None);
    setup.place.publisher = Some(setup.keys.owner.publisher());
    setup.publish_version(1, &[("index.html", b"one")]);
    assert_eq!(setup.syncer().pass(2, None).status.state, State::Serving);
}

#[test]
fn a_file_that_is_no_zip_and_a_file_too_big_are_refused_and_not_read_again() {
    let mut setup = Setup::new();
    setup.publish(b"this is not a container, and it is not small enough to be cut short by the head size alone: ".repeat(200).as_slice());
    let pass = setup.syncer().pass(1, None);
    assert!(refused(&pass).contains("sdt-zip"), "{}", pass.status.note);
    let ranges = setup.ranges();
    assert_eq!(refused(&setup.syncer().pass(2, None)), refused(&pass));
    assert_eq!(setup.ranges(), ranges);

    setup.limits.sdt.container_bytes = 100;
    setup.publish_version(1, &[("index.html", b"x")]);
    let pass = setup.syncer().pass(4, None);
    assert!(refused(&pass).contains("container-bytes"), "{}", pass.status.note);
}

#[test]
fn a_drive_that_is_down_is_a_status_and_the_live_version_stays() {
    let mut setup = Setup::new();
    setup.publish_version(1, &[("index.html", b"one")]);
    let live = setup.syncer().pass(1, None).switched.unwrap();
    setup.drive.down.store(true, Ordering::SeqCst);
    let pass = setup.syncer().pass(2, Some(&live));
    assert_eq!((pass.status.state, pass.status.version), (State::Down, 1));
    assert!(pass.status.note.contains("did not answer") || pass.status.note.contains("looking at the place"), "{}", pass.status.note);
    setup.drive.down.store(false, Ordering::SeqCst);
    assert_eq!(setup.syncer().pass(3, Some(&live)).status.state, State::Serving);
}

#[test]
fn a_file_longer_than_one_range_is_put_together() {
    let mut setup = Setup::new();
    let big: Vec<u8> = (0..(CHUNK_BYTES as usize + 123_456)).map(|n| (n % 251) as u8).collect();
    setup.publish_version(1, &[("index.html", b"front"), ("big.bin", &big)]);
    let pass = setup.syncer().pass(1, None);
    let site = pass.switched.unwrap_or_else(|| panic!("{:?}", pass.status));
    assert_eq!(site.get("big.bin").unwrap().size, big.len() as u64);
    assert!(setup.ranges() >= 2, "{} ranges", setup.ranges());
}

#[cfg(unix)]
#[test]
fn the_part_file_of_a_download_is_0600_in_the_incoming_folder_under_umask_002() {
    use azul_storage::testing::{mode_bits, under_umask_002};

    under_umask_002(
        module_path!(),
        "the_part_file_of_a_download_is_0600_in_the_incoming_folder_under_umask_002",
        |_base| {
            let mut setup = Setup::new();
            setup.publish_version(1, &[("index.html", b"one")]);
            let key = setup.place.object.clone();
            let info = setup.drive.head(&key).unwrap();
            let part = setup.store.incoming_dir().join("download.part");
            setup.syncer().download(&key, &info, &part).unwrap();
            assert_eq!(mode_bits(&part), 0o600, "the part file");
            assert_eq!(mode_bits(&setup.store.incoming_dir()), 0o700, "the incoming folder");
        },
    );
}
