//! The numbers of the group's keys on the disk: they survive a restart, a lost disk and a database of last week, and a server that has
//! lost them says no.

use azlin_proto::placement::fixture::{dc, first, server};
use azlin_proto::placement::map::{GroupNumbers, Rule, ServerState};
use azlin_proto::placement::names::MapHash;
use azlin_regbase::{LeaderTime, MapEpoch};
use azlin_registry::rows::{KeyEpochRow, KeyKind, KeyState};
use azlin_registry::testkit::filler_signer;
use azlin_registry::{Change, MemRegistry, RegistryStore};
use tempfile::TempDir;

use super::*;

const ME: ServerId = 1;

/// Map `number` of a cluster of servers 1 to 3 with these numbers for the credential key of group 0.
fn map(number: u64, given_out: u32, signs_from: u32) -> (ClusterMap, MapMark) {
    let mut map = first("eu1", Rule::ONE_SERVER, 1);
    map.epoch = number;
    map.dcs.push(dc(1));
    map.servers.extend((1..=3).map(|id| server(id, 1)));
    let credential = KeyNumbers {
        given_out,
        signs_from,
    };
    map.key_numbers = vec![GroupNumbers {
        credential,
        ..GroupNumbers::none_yet(0)
    }];
    let hash = MapHash::from_bytes([u8::try_from(number).unwrap(); 48]);
    let mark = MapMark::new(MapEpoch::new(number).unwrap(), hash);
    (map, mark.unwrap())
}

/// The keys of the group, of which `active` is the one that signs and the others have ended.
fn rows(active: u32, ended: impl IntoIterator<Item = u32>) -> KeyRows {
    let row = |epoch: u32, state| KeyEpochRow {
        group: MetaGroupId::FIRST,
        kind: KeyKind::Credential,
        epoch: KeyEpoch::new(epoch),
        public: filler_signer(u8::try_from(epoch).unwrap()),
        cert: None,
        not_before: LeaderTime::from_secs(1),
        not_after: LeaderTime::from_secs(2),
        state,
        failure: None,
        sealed: Vec::new(),
    };
    let mut all = vec![Change::PutKeyEpoch(row(active, KeyState::Active))];
    let ended = ended.into_iter();
    all.extend(ended.map(|epoch| Change::PutKeyEpoch(row(epoch, KeyState::Retired))));
    let mut reg = MemRegistry::default();
    reg.commit(&all).unwrap();
    KeyRows::read(&reg, MetaGroupId::FIRST).unwrap()
}

/// Two folders, the home of the node's state and the mirror, and the seed of the server.
struct Disks {
    home: TempDir,
    mirror: TempDir,
    seed: Seed,
}

impl Disks {
    fn new() -> Disks {
        Disks {
            home: tempfile::tempdir().unwrap(),
            mirror: tempfile::tempdir().unwrap(),
            seed: Seed::generate(),
        }
    }

    fn folders(&self) -> [PathBuf; 2] {
        [
            self.home.path().to_path_buf(),
            self.mirror.path().to_path_buf(),
        ]
    }

    fn start(&self, before: Before) -> Pins {
        Pins::open(&self.folders(), self.seed.clone(), ME, before)
    }
}

/// The two numbers of the credential key.
fn credential(pinned: Pinned) -> (u32, u32) {
    match pinned {
        Pinned::Known(pins) => {
            let pin = pins.pin(KeyKind::Credential);
            (pin.given_out().get(), pin.signs_from().get())
        }
        Pinned::Missing => panic!("this server has no numbers"),
    }
}

#[test]
fn a_new_server_takes_its_numbers_from_the_first_map_that_names_it() {
    let disks = Disks::new();
    let pins = disks.start(Before::New);
    let (mut without_me, mark) = map(4, 6, 5);
    without_me.servers.retain(|server| server.id != ME);
    assert_eq!(
        pins.seen_map(&without_me, mark).unwrap(),
        Pinned::Missing,
        "a map that does not name this server gives it no numbers"
    );
    // a restart in between is no reason to say that the numbers are lost
    let pins = disks.start(Before::Known);
    let (named, mark) = map(5, 7, 6);
    assert_eq!(credential(pins.seen_map(&named, mark).unwrap()), (7, 6));
    assert_eq!(credential(disks.start(Before::Known).now()), (7, 6));
}

/// The example of the module: key 5 was revoked and key 6 took over, then the database is that of last week.
#[test]
fn a_database_of_last_week_lowers_no_number() {
    let disks = Disks::new();
    let pins = disks.start(Before::New);
    let (first, mark) = map(1, 0, 0);
    pins.seen_map(&first, mark).unwrap();
    assert_eq!(credential(pins.looked_at(&rows(6, [5])).unwrap()), (6, 6));
    drop(pins);
    let pins = disks.start(Before::Known);
    assert_eq!(credential(pins.looked_at(&rows(5, [])).unwrap()), (6, 6));
    assert_eq!(
        credential(pins.seen_map(&first, mark).unwrap()),
        (6, 6),
        "and neither does the map, which knows less than the log"
    );
}

#[test]
fn a_server_that_lost_its_numbers_does_not_begin_again() {
    let disks = Disks::new();
    let (named, mark) = map(1, 3, 3);
    disks.start(Before::New).seen_map(&named, mark).unwrap();
    for folder in disks.folders() {
        std::fs::remove_file(folder.join(FILE)).unwrap();
    }
    let pins = disks.start(Before::Known);
    assert_eq!(pins.now(), Pinned::Missing);
    let (next, mark) = map(2, 9, 9);
    assert_eq!(pins.seen_map(&next, mark).unwrap(), Pinned::Missing);
    assert_eq!(pins.looked_at(&rows(9, [])).unwrap(), Pinned::Missing);
    assert!(
        disks.folders().iter().all(|f| !f.join(FILE).exists()),
        "and it writes no file that would look like a new server's at the next start"
    );
}

#[test]
fn one_lost_disk_loses_no_number() {
    let disks = Disks::new();
    let (named, mark) = map(1, 3, 3);
    let pins = disks.start(Before::New);
    pins.seen_map(&named, mark).unwrap();
    let home = disks.home.path().join(FILE);
    let old = std::fs::read(&home).unwrap();
    pins.looked_at(&rows(4, [3])).unwrap();
    drop(pins);
    // the first disk is new, or gives an older copy back
    std::fs::remove_file(&home).unwrap();
    assert_eq!(credential(disks.start(Before::Known).now()), (4, 4));
    assert!(home.exists(), "the new disk has its copy again");
    std::fs::write(&home, old).unwrap();
    assert_eq!(credential(disks.start(Before::Known).now()), (4, 4));
}

/// Whoever can write on the disk, but does not know the seed, gives this server no numbers. Before each of the three changes the file
/// counts.
#[test]
fn a_file_that_this_server_did_not_write_does_not_count() {
    let disks = Disks::new();
    let (named, mark) = map(1, 3, 3);
    let written = |seed: &Seed, me| {
        let bed = tempfile::tempdir().unwrap();
        let folder = [bed.path().to_path_buf()];
        let pins = Pins::open(&folder, seed.clone(), me, Before::New);
        pins.seen_map(&named, mark).unwrap();
        std::fs::read(bed.path().join(FILE)).unwrap()
    };
    let mine = written(&disks.seed, ME);
    let mut edited = mine.clone();
    let place = LABEL.len() + 60;
    edited[place] ^= 1;
    for (bytes, whose) in [
        (edited, "one bit is another one"),
        (mine[..mine.len() - 1].to_vec(), "the end is missing"),
        (written(&Seed::generate(), ME), "another seed"),
        (written(&disks.seed, 2), "another server"),
    ] {
        for folder in disks.folders() {
            std::fs::write(folder.join(FILE), &mine).unwrap();
        }
        assert_eq!(credential(disks.start(Before::Known).now()), (3, 3));
        for folder in disks.folders() {
            std::fs::write(folder.join(FILE), &bytes).unwrap();
        }
        // also for a server that says that it is new
        for before in [Before::New, Before::Known] {
            assert_eq!(disks.start(before).now(), Pinned::Missing, "{whose}");
        }
    }
}

#[test]
fn numbers_that_are_on_no_disk_do_not_count() {
    let disks = Disks::new();
    let pins = disks.start(Before::New);
    let (named, mark) = map(1, 3, 3);
    pins.seen_map(&named, mark).unwrap();
    let as_before = pins.now();
    // a folder stands where the file belongs: no write replaces it, also not one of root
    for folder in disks.folders() {
        std::fs::remove_file(folder.join(FILE)).unwrap();
        std::fs::create_dir(folder.join(FILE)).unwrap();
    }
    pins.looked_at(&rows(4, [3])).unwrap_err();
    assert_eq!(pins.now(), as_before);
    std::fs::remove_dir(disks.mirror.path().join(FILE)).unwrap();
    assert_eq!(
        credential(pins.looked_at(&rows(4, [3])).unwrap()),
        (4, 4),
        "one disk is enough"
    );
}

/// Two servers whose mirror did not take the numbers 4, 4. Its older copy says 3, 3, and the disk with the newest one is lost afterwards.
#[test]
fn an_older_copy_is_never_the_last_one() {
    let (named, mark) = map(1, 3, 3);
    let failed = |disks: &Disks| {
        let pins = disks.start(Before::New);
        pins.seen_map(&named, mark).unwrap();
        let mirror = disks.mirror.path().join(FILE);
        crate::util::durable::fail_next_stage(&mirror);
        assert_eq!(credential(pins.looked_at(&rows(4, [3])).unwrap()), (4, 4));
        assert!(!mirror.exists(), "the older copy is gone");
        pins
    };
    // also when a store that was taken over says that this server is new
    for before in [Before::Known, Before::New] {
        let disks = Disks::new();
        drop(failed(&disks));
        std::fs::remove_file(disks.home.path().join(FILE)).unwrap();
        for start in ["first", "second"] {
            assert_eq!(disks.start(before).now(), Pinned::Missing, "{start} start");
        }
        let folders = disks.folders();
        assert_eq!(folders.each_ref().map(|f| were_in(f)), [false, true]);
    }
    // with a look in between, the mirror has the newest one
    let disks = Disks::new();
    let pins = failed(&disks);
    pins.catch_up();
    drop(pins);
    std::fs::remove_file(disks.home.path().join(FILE)).unwrap();
    assert_eq!(credential(disks.start(Before::Known).now()), (4, 4));
}

/// When no place takes the new numbers, the old ones are all that this server has.
#[test]
fn a_copy_is_removed_only_when_another_disk_has_the_newest() {
    let disks = Disks::new();
    let pins = disks.start(Before::New);
    let (named, mark) = map(1, 3, 3);
    pins.seen_map(&named, mark).unwrap();
    for folder in disks.folders() {
        crate::util::durable::fail_next_stage(&folder.join(FILE));
    }
    pins.looked_at(&rows(4, [3])).unwrap_err();
    drop(pins);
    assert!(disks.folders().iter().all(|f| f.join(FILE).exists()));
    assert_eq!(credential(disks.start(Before::Known).now()), (3, 3));
}

#[test]
fn a_server_that_was_taken_out_keeps_its_numbers() {
    let disks = Disks::new();
    let pins = disks.start(Before::New);
    let (named, mark) = map(1, 3, 3);
    pins.seen_map(&named, mark).unwrap();
    let (mut without, mark) = map(2, 5, 4);
    without.servers[0].state = ServerState::Removed;
    assert_eq!(credential(pins.seen_map(&without, mark).unwrap()), (5, 4));
}

/// init reads the file without the seed, before this program runs. RED when a server that had numbers looks like one that never joined: its clock could then be
/// moved by years, and its store would call old what is new.
#[test]
fn the_file_says_without_the_seed_whether_a_map_has_named_this_server() {
    let disks = Disks::new();
    let copy = || std::fs::read(disks.home.path().join(FILE)).unwrap();
    let pins = disks.start(Before::New);
    assert_eq!(named_by(&copy()), Named::NotYet);
    let (named, mark) = map(1, 0, 0);
    pins.seen_map(&named, mark).unwrap();
    let with_numbers = copy();
    assert_eq!(named_by(&with_numbers), Named::Yes, "also with zeros");
    // what does not read may have had numbers
    let cut = with_numbers.get(..with_numbers.len() - 1).unwrap();
    for unclear in [&b""[..], b"x", LABEL.as_bytes(), cut, &[0; 87]] {
        assert_eq!(named_by(unclear), Named::Yes, "{unclear:?}");
    }
}
