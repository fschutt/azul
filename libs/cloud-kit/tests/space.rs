//! The drive of a space, from the files down to a storage that speaks azlin/1 over real QUIC. Everything of the drive is real: the seals, the
//! index, the signed entries and the client. The storage is the small one of the client's own tests, so that it can lose an answer or lie.

#[path = "../../storage-client/tests/common/mod.rs"]
mod common;

use std::{
    collections::BTreeMap,
    io::Read as _,
    num::NonZeroU64,
    sync::{Arc, Mutex},
};

use azcloud_kit::space::{self, Alarm, Keys, Left, Lists, ListsNow, SpaceDrive, SpaceParts};
use azlin_chain::LogEnd;
use azlin_client::{BadHead, Client, Refusal};
use azlin_cluster_map::fixture::map_key;
use azlin_content::pack::SealKey;
use azlin_contract::native::Verb;
use azlin_known::Read;
use azlin_regbase::DocumentKey;
use azlin_seams::{Epoch, RestoreEpoch, Secret};
use azlin_space_log::{
    testkit::{at, People, Person},
    EntryRef, KeyChange, Position, UpTo,
};
use azlin_wire::ids::ObjectName;
use azul_storage::{
    runtime::{block_on, shared},
    BatchStream, Drive, DriveError, ListRequest,
};
use azul_testroom::Room;
use common::{
    device::settings,
    person::ACCOUNT,
    storage::{Fate, Head, Storage},
    SPACE,
};

const ANNA: u8 = 1;
const BOB: u8 = 2;
const CARL: u8 = 3;

/// The storage, and what all members know of the space.
struct World {
    storage: Storage,
    people: Arc<Mutex<Arc<People>>>,
}

impl World {
    fn new() -> World {
        let _servers_run_here = shared().unwrap().enter();
        World {
            storage: Storage::start(1),
            people: Arc::default(),
        }
    }

    /// Something in the member list changes.
    fn change(&self, change: impl FnOnce(&mut People)) {
        let mut people = self.people.lock().unwrap();
        change(Arc::get_mut(&mut people).expect("nobody reads the list now"));
    }

    fn head(&self) -> Head {
        self.storage.state().heads[&SPACE].clone()
    }

    fn moves(&self) -> usize {
        self.storage.state().moves
    }

    /// The names of the objects that the storage has, up to the first slash.
    fn kinds(&self) -> Vec<String> {
        let state = self.storage.state();
        let names = state.objects.keys().map(|(_, name)| match name {
            ObjectName::Repository { name } => name.as_str().split('/').next().unwrap_or_default().to_string(),
            other => panic!("a drive stores no such object: {other:?}"),
        });
        let mut kinds: Vec<String> = names.collect();
        kinds.sort();
        kinds.dedup();
        kinds
    }

    /// From now on no head arrives and none is shown.
    fn goes_silent(&self) {
        let mut state = self.storage.state();
        for _ in 0..200 {
            state.fate(Verb::HeadSet, Fate::QuestionLost);
            state.fate(Verb::HeadGet, Fate::QuestionLost);
        }
    }

    fn is_back(&self) {
        self.storage.state().no_more_fates();
    }
}

fn entry_of(head: &Head) -> EntryRef {
    EntryRef::from_head_value(head.value.as_bytes()).unwrap()
}

/// How far a device has read the lists, and which key of the space it has.
struct Knows {
    people: Arc<Mutex<Arc<People>>>,
    who: Person,
    position: Mutex<Position>,
    newest: Mutex<Epoch>,
}

impl Lists for Knows {
    fn now(&self) -> Result<ListsNow, DriveError> {
        let people = Arc::clone(&self.people.lock().unwrap());
        Ok(ListsNow {
            account: ACCOUNT,
            members: people,
            position: *self.position.lock().unwrap(),
            author: self.who.author(),
        })
    }
}

impl Keys for Knows {
    fn newest(&self) -> Result<SealKey, DriveError> {
        Ok(key(*self.newest.lock().unwrap()))
    }

    fn numbered(&self, epoch: Epoch) -> Read<SealKey> {
        if epoch > *self.newest.lock().unwrap() {
            return Read::NotThere;
        }
        Read::Known(key(epoch))
    }
}

fn key(epoch: Epoch) -> SealKey {
    let mut bytes = [0x41; 32];
    bytes[..8].copy_from_slice(&u64::from(epoch.get()).to_le_bytes());
    SealKey {
        epoch,
        key: Secret::from_bytes(bytes),
    }
}

/// A computer with the drive on it.
struct Computer {
    knows: Arc<Knows>,
    client: Arc<Client>,
    drive: SpaceDrive,
    /// The folder of the client, and the one of the drive.
    of_client: Arc<Room>,
    of_drive: Arc<Room>,
}

impl Computer {
    /// The computer of a member who has never seen the space.
    fn new(world: &World, number: u8) -> Computer {
        let who = Person::new(number).unwrap();
        world.change(|people| people.let_in(&who, 0));
        let knows = Knows {
            people: Arc::clone(&world.people),
            who,
            position: Mutex::new(at(0, 0)),
            newest: Mutex::new(Epoch::FIRST),
        };
        let rooms = (Arc::new(Room::new("client")), Arc::new(Room::new("drive")));
        Computer::with(world, Arc::new(knows), rooms.0, rooms.1)
    }

    fn with(world: &World, knows: Arc<Knows>, of_client: Arc<Room>, of_drive: Arc<Room>) -> Computer {
        let client = block_on(Client::start(settings(&world.storage, &of_client))).unwrap().unwrap();
        client.sign_in(Arc::new(world.storage.person().clone()));
        let client = Arc::new(client);
        let signer = DocumentKey::from_secret(&knows.who.key().secret()).unwrap();
        let drive = space::open(SpaceParts {
            client: Arc::clone(&client),
            space: SPACE,
            signer: Arc::new(signer),
            lists: Arc::clone(&knows) as Arc<dyn Lists>,
            keys: Arc::clone(&knows) as Arc<dyn Keys>,
            device_name: String::from("Laptop"),
            folder: Some(of_drive.path().to_path_buf()),
        });
        Computer {
            knows,
            client,
            drive: drive.unwrap(),
            of_client,
            of_drive,
        }
    }

    /// The program ends and starts again.
    fn restarted(self, world: &World) -> Computer {
        block_on(self.client.stop()).unwrap();
        Computer::with(world, self.knows, self.of_client, self.of_drive)
    }

    /// The same, and the folder of the client is lost on the way.
    fn restarted_without_folder(self, world: &World) -> Computer {
        block_on(self.client.stop()).unwrap();
        Computer::with(world, self.knows, Arc::new(Room::new("client")), self.of_drive)
    }

    fn put(&self, name: &str, bytes: &[u8]) {
        self.drive.files().put(name, bytes).unwrap();
    }

    fn get(&self, name: &str) -> Vec<u8> {
        self.drive.files().get(name).unwrap()
    }

    /// The names of the files, as the storage has them now.
    fn looks(&self) -> Result<Vec<String>, DriveError> {
        let page = self.drive.files().list(&ListRequest::recursive("").from_the_bucket())?;
        let mut names: Vec<String> = page.objects.into_iter().map(|object| object.key).collect();
        names.sort();
        Ok(names)
    }

    fn names(&self) -> Vec<String> {
        self.looks().unwrap()
    }

    fn alarm(&self) -> Option<Alarm> {
        self.drive.standing().alarm
    }

    fn has_left(&self) -> Option<Left> {
        self.drive.standing().left.map(|(why, _)| why)
    }

    /// The new key of the space has come, and the place in the member list where it stands.
    fn reads(&self, change: &KeyChange) {
        *self.knows.newest.lock().unwrap() = change.epoch;
        *self.knows.position.lock().unwrap() = change.at;
    }
}

/// Bytes that no compression makes smaller.
fn film(length: usize) -> Vec<u8> {
    let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
    let bytes = std::iter::repeat_with(|| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (state >> 56) as u8
    });
    bytes.take(length).collect()
}

/// Whoever controls the storage shows Anna an older state, and after that none at all. A program that takes it deletes on her computer
/// whatever is not in there.
#[test]
fn an_older_or_vanished_head_is_an_alarm() {
    let world = World::new();
    let anna = Computer::new(&world, ANNA);
    anna.put("a.txt", b"first");
    let older = world.head();
    anna.put("b.txt", b"second");
    let newest = world.head();
    assert_eq!(anna.names(), ["a.txt", "b.txt"]);

    world.storage.state().heads.insert(SPACE, older);
    let said = anna.looks();
    assert!(matches!(said, Err(DriveError::Protocol(_))), "{said:?}");
    assert_eq!(anna.alarm(), Some(Alarm::Refused(Refusal::Head(BadHead::Rollback))));
    let written = anna.drive.files().put("c.txt", b"third");
    assert!(written.is_err(), "nothing is written on top of a state that is not to be believed");

    world.storage.state().heads.remove(&SPACE);
    // A new start of the program does not help the server.
    let anna = anna.restarted(&world);
    let said = anna.looks();
    assert!(matches!(said, Err(DriveError::Protocol(_))), "{said:?}");
    assert_eq!(anna.alarm(), Some(Alarm::Refused(Refusal::Head(BadHead::Vanished))));

    world.storage.state().heads.insert(SPACE, newest);
    assert_eq!(anna.names(), ["a.txt", "b.txt"]);
    assert_eq!((anna.alarm(), anna.has_left()), (None, None));
}

/// The way of every day: a folder goes up here and comes down there, with a file that is longer than one object of the storage may be.
#[test]
fn a_second_computer_reads_what_the_first_one_wrote() {
    let world = World::new();
    let film = film(9 * 1024 * 1024);
    let anna = Computer::new(&world, ANNA);
    anna.put("letters/may.txt", b"Dear Bob");
    anna.put("films/holiday.mp4", &film);
    anna.put("empty.txt", b"");

    let bob = Computer::new(&world, BOB);
    assert_eq!(bob.names(), ["empty.txt", "films/holiday.mp4", "letters/may.txt"]);
    assert_eq!(bob.get("letters/may.txt"), b"Dear Bob");
    assert_eq!(bob.get("empty.txt"), b"");
    assert!(bob.get("films/holiday.mp4") == film, "the film is the same");
    bob.drive.files().delete("letters/may.txt").unwrap();
    assert_eq!(anna.names(), ["empty.txt", "films/holiday.mp4"]);

    // The manifest of the index is made on each computer. The storage never sees one, and nothing else that says what is what.
    assert_eq!(world.kinds(), ["data", "log", "wal"]);
    let state = world.storage.state();
    let shows = |what: &[u8]| state.objects.values().any(|object| object.bytes.windows(what.len()).any(|part| part == what));
    assert!(!shows(b"Dear Bob") && !shows(b"holiday") && !shows(&film[..64]));
}

/// Anna and Bob write without having heard of each other. The storage takes the first head. The second computer brings the two together.
#[test]
fn two_computers_that_write_at_the_same_time_keep_both() {
    let world = World::new();
    let anna = Computer::new(&world, ANNA);
    anna.put("a.txt", b"first");
    let bob = Computer::new(&world, BOB);
    assert_eq!(bob.names(), ["a.txt"]);
    std::thread::scope(|threads| {
        threads.spawn(|| (0..5).for_each(|number| anna.put(&format!("anna {number}.txt"), b"anna")));
        threads.spawn(|| (0..5).for_each(|number| bob.put(&format!("bob {number}.txt"), b"bob")));
    });
    let names = anna.names();
    assert_eq!(names.len(), 11, "{names:?}");
    assert_eq!(bob.names(), names);
    assert_eq!((anna.has_left(), bob.has_left()), (None, None));
}

/// The answer to a head gets lost. The change is there once, and nobody hears of an error.
#[test]
fn a_lost_answer_is_no_second_change() {
    let world = World::new();
    let anna = Computer::new(&world, ANNA);
    anna.put("a.txt", b"first");
    let before = world.moves();
    world.storage.state().fate(Verb::HeadSet, Fate::AnswerLost);
    anna.put("b.txt", b"second");
    assert_eq!(world.moves(), before + 1);
    assert_eq!(anna.names(), ["a.txt", "b.txt"]);
}

/// The network ends in the middle of a change, and then the program too. At its next start it finds the entry in its note, asks what became
/// of it and sends it again.
#[test]
fn a_change_on_its_way_arrives_after_a_restart() {
    let world = World::new();
    let anna = Computer::new(&world, ANNA);
    anna.put("a.txt", b"first");
    world.goes_silent();
    let said = anna.drive.files().put("b.txt", b"second");
    assert!(matches!(said, Err(DriveError::Transport(_))), "{said:?}");
    world.is_back();

    let anna = anna.restarted(&world);
    assert_eq!(anna.names(), ["a.txt", "b.txt"]);
    let bob = Computer::new(&world, BOB);
    assert_eq!(bob.get("b.txt"), b"second");
}

/// The storage was set back to a copy from before `b.txt`. The sync of a folder hears of it before it reads the list, so it offers `b.txt`
/// again and does not take it for a file that somebody has deleted.
#[test]
fn a_restore_is_heard_before_the_list_is_read() {
    let world = World::new();
    let anna = Computer::new(&world, ANNA);
    anna.put("a.txt", b"first");
    let copy = world.head();
    anna.put("b.txt", b"second");
    assert_eq!(anna.drive.restore_notice(), None);

    let restore = RestoreEpoch::new(1);
    let point = entry_of(&copy).point;
    let end = LogEnd::Entry {
        number: NonZeroU64::new(point.number.get()).unwrap(),
        hash: point.hash,
    };
    let next = world.head().number.get() + 1;
    {
        let mut state = world.storage.state();
        state.restores.insert(SPACE, restore);
        state.show(SPACE, next, copy.value.clone(), 1);
    }
    // Nobody has signed that yet, so it can just as well be a server that hides the newest files.
    assert!(anna.looks().is_err());
    let unannounced = BadHead::UnannouncedRestore { restores: restore };
    assert_eq!(anna.alarm(), Some(Alarm::Refused(Refusal::Head(unannounced))));
    assert_eq!(anna.drive.restore_notice(), None);

    world.storage.announce(&[map_key(0)], 1, SPACE, end);
    assert_eq!(anna.names(), ["a.txt"]);
    assert_eq!((anna.alarm(), anna.has_left()), (None, Some(Left::SetBack)));
    let first = anna.drive.restore_notice().expect("the sync hears of it");
    // It stays one restore: after a new start the sync does not begin once more.
    let anna = anna.restarted(&world);
    assert_eq!(anna.names(), ["a.txt"]);
    assert_eq!(anna.drive.restore_notice(), Some(first));
    anna.put("b.txt", b"second");
    let bob = Computer::new(&world, BOB);
    assert_eq!(bob.names(), ["a.txt", "b.txt"]);
}

/// Bob was taken out of the space, and a server that works with him shows Carl one more entry of his, in which `a.txt` is gone. With the new
/// key of the space it comes out that this entry does not count. The file is back on Carl's computer, and he hears why.
#[test]
fn a_file_that_a_removed_member_took_away_comes_back() {
    let world = World::new();
    let anna = Computer::new(&world, ANNA);
    anna.put("a.txt", b"first");
    let first = world.head();
    let bob = Computer::new(&world, BOB);
    let carl = Computer::new(&world, CARL);
    assert_eq!(carl.names(), ["a.txt"]);
    bob.drive.files().delete("a.txt").unwrap();
    assert!(carl.names().is_empty());

    world.storage.state().heads.insert(SPACE, first.clone());
    let change = KeyChange {
        epoch: Epoch::new(2).unwrap(),
        at: at(2, 0),
        after: UpTo::Entry(entry_of(&first).point),
    };
    world.storage.state().key = change.epoch;
    world.change(|people| {
        people.take_out(&bob.knows.who, 1);
        people.new_key(change);
    });
    anna.reads(&change);
    anna.put("anna.txt", b"new");
    carl.reads(&change);
    assert_eq!(carl.names(), ["a.txt", "anna.txt"]);
    assert_eq!(carl.has_left(), Some(Left::NotAllowed));
    assert!(carl.drive.restore_notice().is_some(), "his sync takes no file for deleted");
    assert_eq!(carl.get("a.txt"), b"first");
}

/// The space gets a new key while Anna's computer still has the old one. The storage refuses her head. She cannot write until the new key is
/// here, and then the same change goes through.
#[test]
fn nothing_is_written_under_an_old_key() {
    let world = World::new();
    let anna = Computer::new(&world, ANNA);
    anna.put("a.txt", b"first");
    let change = KeyChange {
        epoch: Epoch::new(2).unwrap(),
        at: at(2, 0),
        after: UpTo::Entry(entry_of(&world.head()).point),
    };
    world.storage.state().key = change.epoch;
    world.change(|people| people.new_key(change));
    let said = anna.drive.files().put("b.txt", b"second");
    assert!(matches!(said, Err(DriveError::Transport(_))), "{said:?}");
    anna.reads(&change);
    anna.put("b.txt", b"second");
    assert_eq!(anna.names(), ["a.txt", "b.txt"]);
    assert_eq!(anna.get("a.txt"), b"first");
}

/// A head names at most 1,025 objects. When more have gone up, some heads come before that change no file.
#[test]
fn more_objects_than_one_head_can_name_are_named_by_several() {
    let world = World::new();
    let anna = Computer::new(&world, ANNA);
    anna.put("a.txt", b"first");
    let before = world.moves();
    let below = anna.drive.files().bucket();
    for number in 0..1030 {
        below.put(&format!("data/00/{number:032x}"), b"one of many").unwrap();
    }
    anna.put("b.txt", b"second");
    assert_eq!(world.moves(), before + 2);
    let bob = Computer::new(&world, BOB);
    assert_eq!(bob.names(), ["a.txt", "b.txt"]);
}

/// Runs something when the first byte of a file is read, and gives no byte.
struct Meanwhile<F>(Option<F>);

impl<F: FnOnce()> std::io::Read for Meanwhile<F> {
    fn read(&mut self, _into: &mut [u8]) -> std::io::Result<usize> {
        if let Some(run) = self.0.take() {
            run();
        }
        Ok(0)
    }
}

/// Two films go up as one change. After the first one the laptop sleeps for 15 days, and the storage clears away what no head has named. Then a letter
/// is saved. The change with the films must not say "saved" for bytes that are gone.
#[test]
fn a_file_whose_bytes_were_cleared_away_on_the_way_is_not_called_saved() {
    let world = World::new();
    let anna = Computer::new(&world, ANNA);
    anna.put("a.txt", b"first");
    let kept: Vec<_> = world.storage.state().objects.keys().cloned().collect();
    let film = film(5 * 1024 * 1024);
    let mut first = &film[..];
    // The beginning of each film is read before anything goes up. In the middle of the second one the first one is up.
    let (begins, goes_on) = film.split_at(film.len() / 2);
    let is_up = || world.storage.state().objects.len() >= kept.len() + 2;
    let mut second = begins.chain(Meanwhile(Some(|| {
        let mut looks = 0;
        while !is_up() && looks < 1000 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            looks += 1;
        }
        assert!(is_up(), "the first film has gone up");
        // so that the drive knows it too
        std::thread::sleep(std::time::Duration::from_millis(200));
        world.storage.state().objects.retain(|name, _| kept.contains(name));
        // The one that hears of it may have to be saved twice.
        if anna.drive.files().put("letter.txt", b"Dear Bob").is_err() {
            anna.put("letter.txt", b"Dear Bob");
        }
    })))
    .chain(goes_on);
    let mut items = [BatchStream::new("films/1.mp4", &mut first), BatchStream::new("films/2.mp4", &mut second)];
    let said = anna.drive.files().put_from_many(&mut items);

    let bob = Computer::new(&world, BOB);
    assert_eq!(bob.get("letter.txt"), b"Dear Bob");
    for (name, said) in ["films/1.mp4", "films/2.mp4"].into_iter().zip(said) {
        match said {
            Ok(_) => assert!(bob.get(name) == film, "{name} is said to be saved"),
            Err(_) => assert!(!bob.names().contains(&name.to_string()), "{name} is not there without its bytes"),
        }
    }
    // The same films, once more.
    anna.put("films/1.mp4", &film);
    assert!(bob.get("films/1.mp4") == film);
}

/// The storage gives out the bytes of one pack of the index under the name of another. Its seal is good, but its sum does not stand in the
/// signed entry.
#[test]
fn a_pack_in_the_place_of_another_is_noticed() {
    let world = World::new();
    let anna = Computer::new(&world, ANNA);
    anna.put("a.txt", b"first");
    anna.put("b.txt", b"second");
    {
        let mut state = world.storage.state();
        let is_pack = |name: &ObjectName| match name {
            ObjectName::Repository { name } => name.as_str().starts_with("wal/"),
            ObjectName::Pack { .. } | ObjectName::Drop { .. } => false,
        };
        let mut packs = BTreeMap::new();
        for (name, object) in state.objects.iter().filter(|((_, name), _)| is_pack(name)) {
            packs.insert(name.clone(), object.clone());
        }
        // Each one gets the bytes of the next one.
        let mut turned: Vec<_> = packs.values().cloned().collect();
        turned.rotate_left(1);
        for (name, object) in packs.into_keys().zip(turned) {
            state.objects.insert(name, object);
        }
    }
    let bob = Computer::new(&world, BOB);
    let said = bob.looks();
    assert!(matches!(said, Err(DriveError::Corrupt { .. })), "{said:?}");
}

/// The folder with the note of what this computer has seen is lost. It cannot tell an old state from the newest one any more, and it does
/// not take whatever comes. A person decides, and then no file counts as deleted.
#[test]
fn a_computer_that_lost_its_note_asks_a_person() {
    let world = World::new();
    let anna = Computer::new(&world, ANNA);
    anna.put("a.txt", b"first");
    let anna = anna.restarted_without_folder(&world);
    assert!(anna.looks().is_err());
    assert_eq!(anna.alarm(), Some(Alarm::NoteLost));
    assert!(anna.drive.files().put("b.txt", b"second").is_err());

    anna.drive.begin_anew().unwrap();
    assert_eq!(anna.names(), ["a.txt"]);
    assert_eq!((anna.alarm(), anna.has_left()), (None, Some(Left::BeganAnew)));
    assert!(anna.drive.restore_notice().is_some());
    anna.put("b.txt", b"second");
    assert_eq!(anna.names(), ["a.txt", "b.txt"]);
}
