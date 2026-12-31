use std::io::Cursor;

use azlin_content::prune::Takes;

use super::*;
use crate::{
    content::{
        is_full,
        shared_test::{chunk_files, clean_with, full, needs_of, newest_entry, noise, offline, store_of, Account, Computer, Lab, Out, MIB},
        NewFiles,
    },
    ctl::Quiet,
    meta::keys::MANIFEST,
    testing::TempDir,
    BatchPut, Drive, Precondition,
};

/// The packs that a file names today.
fn packs_of(computer: &Computer, path: &str) -> BTreeSet<PackId> {
    let file = Arc::clone(computer.entry(path).unwrap().chunks().unwrap());
    let chunks = store_of(computer).chunks_of(path, &file).unwrap();
    chunks.iter().map(|chunk| chunk.pack).collect()
}

fn chunks_of(computer: &Computer, path: &str) -> Vec<ChunkId> {
    let file = Arc::clone(computer.entry(path).unwrap().chunks().unwrap());
    store_of(computer).chunks_of(path, &file).unwrap().iter().map(ChunkRef::id).collect()
}

#[test]
fn a_file_is_cut_and_another_computer_reads_it() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    let film = noise(1, 9 * MIB);
    laptop.put("films/may.mp4", &film).unwrap();
    laptop.put("letters/may.txt", b"Dear Anna").unwrap();
    laptop.put("empty.txt", b"").unwrap();
    assert!(chunks_of(&laptop, "films/may.mp4").len() > 1);
    assert!(lab.shop.packs().len() >= 3, "nine MiB take three packs");
    assert!(lab.shop.inner.objects().iter().all(|(key, _)| !key.starts_with("data/")), "there is no object of the old kind");

    let phone = lab.computer("phone");
    assert_eq!(phone.get("films/may.mp4").unwrap(), film);
    assert_eq!(phone.get("letters/may.txt").unwrap(), b"Dear Anna");
    assert_eq!(phone.get("empty.txt").unwrap(), b"");
    assert_eq!(phone.head("films/may.mp4").unwrap().size, film.len() as u64);
    // The names and the bytes are in no object of the bucket.
    for (key, bytes) in lab.shop.inner.objects() {
        assert!(!bytes.windows(9).any(|part| part == b"Dear Anna"), "{key}");
        assert!(!key.contains("letters"), "{key}");
    }
}

#[test]
fn the_same_bytes_are_stored_once() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    let film = noise(1, 5 * MIB);
    laptop.put("film.mp4", &film).unwrap();
    let before = lab.shop.stored();
    laptop.put("copy of film.mp4", &film).unwrap();
    laptop.put("film.mp4", &film).unwrap();
    assert_eq!(lab.shop.stored(), before);
    assert_eq!(packs_of(&laptop, "copy of film.mp4"), packs_of(&laptop, "film.mp4"));
    assert_eq!(laptop.get("copy of film.mp4").unwrap(), film);
}

#[test]
fn a_change_in_the_middle_of_a_long_file_sends_a_small_part_of_it() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    let mut book = noise(1, 24 * MIB);
    laptop.put("book.pdf", &book).unwrap();
    let before = chunks_of(&laptop, "book.pdf");
    let packs = lab.shop.packs();
    // A page is changed, and another one comes in, so everything after it moves.
    let page = noise(2, 5_000);
    book.splice(12 * MIB..12 * MIB, page);
    laptop.put("book.pdf", &book).unwrap();
    let after = chunks_of(&laptop, "book.pdf");
    let same = after.iter().filter(|id| before.contains(id)).count();
    assert!(same * 2 > after.len(), "{same} of {}", after.len());
    let new: usize = lab.shop.packs().iter().filter(|(key, _)| !packs.contains_key(*key)).map(|(_, len)| len).sum();
    assert!(new < 12 * MIB, "{new}");
    assert_eq!(lab.computer("phone").get("book.pdf").unwrap(), book);
}

#[test]
fn a_text_takes_less_room_than_its_bytes() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    let text = "The rent for the flat on the third floor was paid.\n".repeat(20_000);
    laptop.put("rent.txt", text.as_bytes()).unwrap();
    assert!(lab.shop.bytes_of_packs() < text.len() / 2, "{}", lab.shop.bytes_of_packs());
    assert_eq!(laptop.get("rent.txt").unwrap(), text.as_bytes());
}

#[test]
fn many_small_files_share_a_pack_and_an_entry() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    let files: Vec<(String, Vec<u8>)> = (0..40).map(|nth| (format!("photos/{nth}.jpg"), noise(nth, 3_000))).collect();
    let items: Vec<BatchPut<'_>> = files.iter().map(|(path, bytes)| BatchPut::new(path, bytes)).collect();
    laptop.put("first.txt", b"first").unwrap();
    let before = newest_entry(&laptop);
    assert!(laptop.put_many(&items).iter().all(Result::is_ok));
    assert_eq!(lab.shop.stored().len(), 2);
    assert_eq!(Some(newest_entry(&laptop)), before.next());
    let phone = lab.computer("phone");
    for (path, bytes) in &files {
        assert_eq!(&phone.get(path).unwrap(), bytes, "{path}");
    }
}

#[test]
fn a_file_that_somebody_else_has_changed_is_refused_and_the_others_go_in() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    laptop.put("a.txt", b"one").unwrap();
    let seen = Precondition::Matches(laptop.head("a.txt").unwrap().etag.unwrap());
    lab.computer("phone").put("a.txt", b"the phone's").unwrap();
    let items = [
        BatchPut {
            key: "a.txt",
            bytes: b"the laptop's",
            condition: Some(&seen),
        },
        BatchPut::new("b.txt", b"another one"),
        BatchPut {
            key: "c.txt",
            bytes: b"new",
            condition: Some(&Precondition::Absent),
        },
    ];
    let answers = laptop.put_many(&items);
    assert!(matches!(&answers[0], Err(DriveError::Conflict { key }) if key == "a.txt"), "{answers:?}");
    assert!(answers[1].is_ok() && answers[2].is_ok(), "{answers:?}");
    assert_eq!(laptop.get("a.txt").unwrap(), b"the phone's");
    assert_eq!(laptop.get("b.txt").unwrap(), b"another one");
    assert_eq!(laptop.get("c.txt").unwrap(), b"new");
}

/// Between the look at the drive and the entry of the laptop comes an entry of the phone.
#[test]
fn two_computers_that_write_in_the_same_second_both_get_their_files_in() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    laptop.put("first.txt", b"first").unwrap();
    let phone = lab.computer("phone");
    lab.shop.inner.before_next_replace(MANIFEST, move || {
        phone.put("of the phone.bin", &noise(1, MIB)).unwrap();
    });
    laptop.put("of the laptop.bin", &noise(2, MIB)).unwrap();
    for computer in [laptop, lab.computer("tablet")] {
        assert_eq!(computer.get("of the phone.bin").unwrap(), noise(1, MIB));
        assert_eq!(computer.get("of the laptop.bin").unwrap(), noise(2, MIB));
        assert_eq!(computer.get("first.txt").unwrap(), b"first");
    }
}

/// The first files of a new drive, on two computers in the same second.
#[test]
fn the_first_chunks_of_a_drive_can_come_from_two_computers_at_once() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    laptop.create_folder("letters/").unwrap();
    let phone = lab.computer("phone");
    let film = noise(1, 2 * MIB);
    let same = film.clone();
    lab.shop.inner.before_next_replace(MANIFEST, move || {
        phone.put("of the phone.mp4", &same).unwrap();
    });
    laptop.put("of the laptop.mp4", &film).unwrap();
    let tablet = lab.computer("tablet");
    assert_eq!(tablet.get("of the phone.mp4").unwrap(), film);
    assert_eq!(tablet.get("of the laptop.mp4").unwrap(), film);
    // Both have the same names for the chunks, because their keys are the same.
    assert_eq!(chunks_of(&tablet, "of the phone.mp4"), chunks_of(&tablet, "of the laptop.mp4"));
}

/// The connection goes after two packs, and the program ends. The next start sends only what is missing.
#[test]
fn an_upload_that_broke_off_goes_on_after_a_restart() {
    let lab = Lab::new();
    let dir = TempDir::new("chunks-broken-off");
    let film = noise(1, 26 * MIB);
    let laptop = lab.computer_in("laptop", dir.path());
    laptop.put("first.txt", b"first").unwrap();
    lab.shop.set_door(|before| if before < 3 { Ok(()) } else { Err(offline()) });
    let why = laptop.put("film.mp4", &film).unwrap_err();
    assert!(matches!(why, DriveError::Transport(_)), "{why}");
    let sent = lab.shop.stored();
    assert_eq!(sent.len(), 3, "the small file and two packs of the film");
    assert!(matches!(laptop.entry("film.mp4"), Err(DriveError::NotFound { .. })), "nobody sees half a file");
    drop(laptop);

    lab.shop.open_door();
    let laptop = lab.computer_in("laptop", dir.path());
    laptop.put("film.mp4", &film).unwrap();
    let room = lab.shop.bytes_of_packs();
    assert!(room < film.len() + 6 * MIB, "{room}: the two packs were not stored a second time");
    let named: BTreeSet<String> = packs_of(&laptop, "film.mp4").iter().map(PackId::to_string).collect();
    for pack in &sent[1..] {
        assert!(named.iter().any(|id| pack.ends_with(id.as_str())), "{pack} is used");
    }
    assert_eq!(lab.computer("phone").get("film.mp4").unwrap(), film);
}

/// The packs of the broken upload are gone when it goes on: somebody has cleaned up, or the storage has lost them.
#[test]
fn an_upload_does_not_rely_on_a_pack_that_is_gone() {
    let lab = Lab::new();
    let dir = TempDir::new("chunks-gone");
    let film = noise(1, 18 * MIB);
    let laptop = lab.computer_in("laptop", dir.path());
    lab.shop.set_door(|before| if before < 2 { Ok(()) } else { Err(offline()) });
    laptop.put("film.mp4", &film).unwrap_err();
    lab.shop.open_door();
    for pack in lab.shop.stored() {
        lab.bucket().delete(&pack).unwrap();
    }
    laptop.put("film.mp4", &film).unwrap();
    assert_eq!(lab.computer("phone").get("film.mp4").unwrap(), film);
}

/// Reads a file and, after so many bytes, does something else first.
struct Between<'a> {
    bytes: Cursor<Vec<u8>>,
    after: usize,
    then: Option<Box<dyn FnOnce() + 'a>>,
}

impl Read for Between<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if usize::try_from(self.bytes.position()).unwrap() >= self.after {
            if let Some(then) = self.then.take() {
                then();
            }
        }
        let most = out.len().min(64 << 10);
        self.bytes.read(&mut out[..most])
    }
}

/// Another member says that a chunk is in a pack. The pack is damaged, so this device stores the chunk itself.
#[test]
fn a_pack_of_somebody_else_is_read_before_a_file_relies_on_it() {
    let lab = Lab::new();
    // Shorter than eight of the smallest chunks, so each of them is worth to read the pack.
    let film = noise(1, 1_500_000);
    lab.computer("phone").put("film.mp4", &film).unwrap();
    let before = lab.shop.stored();

    // The pack is right: nothing goes up.
    let laptop = lab.computer("laptop");
    laptop.put("copy.mp4", &film).unwrap();
    assert_eq!(lab.shop.stored(), before);
    assert!(lab.shop.bytes_read() > film.len() as u64);

    for pack in &before {
        lab.shop.damage(pack);
    }
    let tablet = lab.computer("tablet");
    tablet.put("another copy.mp4", &film).unwrap();
    assert!(lab.shop.stored().len() > before.len());
    // The old file is read from the new pack.
    let phone = lab.computer("another phone");
    assert_eq!(phone.get("another copy.mp4").unwrap(), film);
    assert_eq!(phone.get("film.mp4").unwrap(), film);
}

/// A member with bad intentions names a chunk at a place where something else lies, long before anybody has the real file.
#[test]
fn a_false_place_does_no_harm() {
    let lab = Lab::new();
    let mallory = lab.computer("mallory");
    mallory.put("first.txt", b"first").unwrap();
    let contract = noise(1, 200_000);
    let store = store_of(&mallory);
    let opened = store.opened(Look::Fresh).unwrap();
    let keys = Arc::clone(&opened.keys);
    let (_, id) = identity(keys.chunk(), &contract);
    let (_, other) = seal_chunk(&keys.space(), keys.chunk(), &noise(2, 200_000), &Squeeze::none(), CompressPolicy::plan()).unwrap();
    let mut pack = PackBuilder::new(
        keys.space(),
        PackClass::Content,
        keys.newest().unwrap(),
        PackGeometry::DEFAULT,
        Padding::default(),
    );
    assert_eq!(pack.add(id, &other).unwrap(), AddOutcome::Fits);
    let pack = pack.finish(true, &mut Dice).unwrap();
    let proof = store.shelf.store(keys.space(), &pack).unwrap();
    let mut work = Upload::new(store, opened, Compression::Never, &Quiet);
    work.take_up(vec![Ok((pack.summary(), proof))]).unwrap();
    assert!(matches!(work.put_on_top(Vec::new(), Vec::new()).unwrap(), Lands::Done(_)));

    let laptop = lab.computer("laptop");
    laptop.put("contract.pdf", &contract).unwrap();
    assert_eq!(laptop.get("contract.pdf").unwrap(), contract);
    assert_eq!(lab.computer("phone").get("contract.pdf").unwrap(), contract);
    assert!(!packs_of(&laptop, "contract.pdf").contains(&pack.id()));
}

/// An upload finds a chunk in a pack, and while it reads on, another device takes that pack out. In a bucket it is still there for two weeks.
#[test]
fn a_chunk_whose_pack_goes_during_the_upload_is_stored_again() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    let old = noise(1, 3 * MIB);
    laptop.put("old.bin", &old).unwrap();
    laptop.put("kept.txt", b"kept").unwrap();
    laptop.delete("old.bin").unwrap();
    let before = lab.shop.stored();
    let new = [old, noise(2, 3 * MIB)].concat();
    let mut body = Between {
        bytes: Cursor::new(new.clone()),
        after: 5 * MIB,
        then: Some(Box::new(|| {
            let cleaned = clean_with(&lab.computer("desktop"), &*lab.own_shelf(), lab.now(), &Out(None), &["kept.txt"]);
            assert_eq!(cleaned.taken_out, before.len() - 1, "all but the pack of the kept file");
        })),
    };
    laptop.write_from("new.bin", &mut body, Expect::Any).unwrap();
    assert_eq!(lab.computer("phone").get("new.bin").unwrap(), new);
    assert_eq!(lab.computer("phone").get("kept.txt").unwrap(), b"kept");
}

#[test]
fn a_file_that_cannot_be_read_does_not_stop_the_others() {
    /// Gives some bytes and then an error.
    struct Broken(usize);
    impl Read for Broken {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            let len = out.len().min(self.0);
            self.0 -= len;
            if len == 0 {
                return Err(io::Error::other("the disk is broken"));
            }
            out[..len].fill(1);
            Ok(len)
        }
    }
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    let (mut one, mut two, mut three) = (&b"one"[..], Broken(2 * MIB), &b"three"[..]);
    let mut files = [
        NewFile {
            path: "one.txt",
            body: &mut one,
            len: None,
            expect: Expect::Any,
        },
        NewFile {
            path: "two.bin",
            body: &mut two,
            len: Some(4 * MIB as u64),
            expect: Expect::Any,
        },
        NewFile {
            path: "three.txt",
            body: &mut three,
            len: Some(5),
            expect: Expect::Any,
        },
    ];
    let written = store_of(&laptop).write(&mut files, Compression::Never, &Quiet);
    assert!(matches!(&written.files[1], Err(DriveError::Io(why)) if why.contains("broken")), "{:?}", written.files[1]);
    assert!(written.files[0].is_ok() && written.files[2].is_ok());
    assert_eq!(laptop.get("one.txt").unwrap(), b"one");
    assert_eq!(laptop.get("three.txt").unwrap(), b"three");
    assert!(matches!(laptop.get("two.bin"), Err(DriveError::NotFound { .. })));
}

#[test]
fn an_upload_that_is_stopped_writes_no_entry() {
    /// Says stop after some questions.
    struct StopAfter(std::sync::atomic::AtomicUsize);
    impl Ctl for StopAfter {
        fn bytes(&self, _done: u64) {}
        fn cancelled(&self) -> bool {
            let left = self.0.load(std::sync::atomic::Ordering::SeqCst);
            self.0.store(left.saturating_sub(1), std::sync::atomic::Ordering::SeqCst);
            left == 0
        }
    }
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    let film = noise(1, 6 * MIB);
    let stop = StopAfter(std::sync::atomic::AtomicUsize::new(4));
    let why = laptop.write_from_ctl("film.mp4", &mut film.as_slice(), Expect::Any, &stop).unwrap_err();
    assert!(matches!(why, DriveError::Cancelled), "{why}");
    assert!(matches!(laptop.get("film.mp4"), Err(DriveError::NotFound { .. })));
    laptop.put("film.mp4", &film).unwrap();
    assert_eq!(laptop.get("film.mp4").unwrap(), film);
}

#[test]
fn new_files_stop_one_pack_before_the_end_of_the_plan() {
    let lab = Lab::new();
    let account = Account::with_plan(13 * MIB);
    let laptop = lab.computer_with("laptop", NewFiles::Chunks, None, Arc::<Account>::clone(&account));
    laptop.put("small.txt", b"small").unwrap();
    let why = laptop.put("film.mp4", &noise(1, 14 * MIB)).unwrap_err();
    assert!(is_full(&why), "{why}");
    let Takes::Plan { used, most, .. } = account.takes().unwrap() else { panic!("a plan") };
    assert!(used + 4 * MIB as u64 <= most, "{used} of {most}");
    assert_eq!(laptop.get("small.txt").unwrap(), b"small");
    // A smaller one still goes in.
    laptop.put("small too.txt", &noise(2, 10_000)).unwrap();
}

#[test]
fn the_storage_itself_says_that_it_is_full() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    lab.shop.set_door(|_| Err(full()));
    assert!(is_full(&laptop.put("a.txt", b"a").unwrap_err()));
    assert!(is_full(&laptop.put("film.mp4", &noise(1, 12 * MIB)).unwrap_err()));
}

/// The entry says which packs the files need, and a file that is written again frees none: its old version is still kept.
#[test]
fn an_account_hears_with_each_entry_which_packs_are_needed() {
    let lab = Lab::new();
    let account = Account::with_plan(100 * MIB);
    let laptop = lab.computer_with("laptop", NewFiles::Chunks, None, Arc::<Account>::clone(&account));
    laptop.put("a.bin", &noise(1, 9 * MIB)).unwrap();
    assert_eq!(account.needed(), packs_of(&laptop, "a.bin"));
    assert_eq!(account.needed(), account.packs());
    laptop.put("a.bin", &noise(2, MIB)).unwrap();
    assert_eq!(account.needed(), account.packs());
}

/// 1,000 packs fit into one entry. A longer upload brings the first ones ahead.
#[test]
fn packs_that_go_ahead_are_in_the_index_before_the_file_comes() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    laptop.put("first.txt", b"first").unwrap();
    let store = store_of(&laptop);
    let opened = store.opened(Look::Fresh).unwrap();
    let mut upload = Upload::new(store, opened, Compression::Never, &Quiet);
    // 901 packs would take 4 GB, so the same one stands in for them.
    let film = noise(1, 100_000);
    let cut = std::thread::scope(|scope| {
        let mut sending = Sending::new(scope, &*store.shelf, upload.space);
        let mut body = film.as_slice();
        let mut file = NewFile {
            path: "film.mp4",
            body: &mut body,
            len: None,
            expect: Expect::Any,
        };
        let Ok(cut) = upload.cut(&mut file, &mut sending) else { panic!("it is cut") };
        upload.end(&mut sending).unwrap();
        cut
    });
    let (pack, proof) = upload.stored.pop().unwrap();
    for _ in 0..PACKS_IN_ONE_ENTRY {
        let proof = store.shelf.stored_before(upload.space, &pack).unwrap().unwrap();
        upload.stored.push((pack.clone(), proof));
    }
    upload.stored.push((pack.clone(), proof));
    let before = newest_entry(&laptop);
    let mut answers = vec![None];
    let file = ToLand {
        nth: 0,
        path: String::from("film.mp4"),
        expect: Expect::Any,
        cut,
    };
    upload.land(vec![file], &mut answers).unwrap();
    assert!(matches!(&answers[0], Some(Ok(_))));
    assert_eq!(newest_entry(&laptop).get(), before.get() + 2);
    assert_eq!(lab.computer("phone").get("film.mp4").unwrap(), film);
}

#[test]
fn the_index_of_the_chunks_and_the_files_are_in_the_same_entry() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    for nth in 0..5 {
        laptop.put(&format!("{nth}.bin"), &noise(nth, 50_000)).unwrap();
        let paths: Vec<String> = (0..=nth).map(|nth| format!("{nth}.bin")).collect();
        let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
        let phone = lab.computer("phone");
        let keys = store_of(&phone).opened(Look::Fresh).unwrap();
        let index = crate::content::open_index(keys.keys.space(), &chunk_files(&phone)).unwrap();
        for needs in needs_of(&phone, &paths) {
            assert!(needs.chunks().all(|id| index.place(id).is_some()));
        }
    }
}
