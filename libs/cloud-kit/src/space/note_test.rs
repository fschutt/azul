use azlin_seams::SpaceId;
use azlin_space_log::testkit::{Log, People, Person};
use azul_testroom::Room;

use super::*;

/// The first entry of a space, as a device remembers it.
fn first_entry() -> Remembered {
    use azlin_known::Read;
    use azlin_space_log::{check, Place, ShownHead, Space};

    let anna = Person::new(1).unwrap();
    let mut people = People::default();
    people.let_in(&anna, 0);
    let mut log = Log::new(1);
    let body = log.change(&anna);
    let written = body.sign(anna.key(), &mut azlin_seams::OsEntropy).unwrap();
    let entry = written.at(azlin_space_log::EntryName::from_bytes([3; 16]));
    let space = Space {
        id: SpaceId::from_bytes([1; 16]),
        place: Place::AtTheSameTime,
        members: &people,
        restores: &[],
    };
    let head = ShownHead::from_folder(&entry.to_head_value()).unwrap();
    check(Read::Known(written.bytes()), &space, &head).unwrap().entry().remember()
}

fn state(entry: &Remembered) -> State {
    State {
        entry: Hex::of(&entry.entry().to_head_value()),
        number: 1,
        root: Hex::of(&[9; 32]),
        made_at: 1_800_000_000,
        packs: vec![LivePack {
            name: Hex::of(&[5; 32]),
            data: Sum::of(&Sealed::of(b"the pack")),
            index: Sum::of(&Sealed::of(b"its index")),
            pack_size: 8,
            idx_size: 9,
            number: 1,
        }],
    }
}

fn key(byte: u8) -> DriveKey {
    DriveKey::from_bytes([byte; 32])
}

#[test]
fn a_note_comes_back_from_the_disk_and_opens_with_its_own_key_only() {
    let room = Room::new("note");
    let folder = Some(room.path().join("space"));
    let file = NoteFile::new(folder.clone(), key(1));
    assert_eq!(file.read(), Read::NotThere);

    let entry = first_entry();
    let mut note = Note::default();
    note.stand_on(Some(&entry), Some(state(&entry)));
    file.write(&note).unwrap();
    assert_eq!(file.read(), Read::Known(note));
    assert_eq!(NoteFile::new(folder.clone(), key(2)).read(), Read::NotKnown(Why::Unreadable));
    std::fs::write(room.path().join("space").join(FILE), b"something else").unwrap();
    // A damaged note is not a new device.
    assert_eq!(file.read(), Read::NotKnown(Why::Unreadable));
}

#[test]
fn the_client_hears_what_this_device_has() {
    let entry = first_entry();
    let mut note = Note::default();
    assert_eq!(note.ours(), Ok(None));
    note.stand_on(Some(&entry), Some(state(&entry)));
    assert_eq!(note.ours(), Ok(Some(Ours::At(entry.clone()))));

    note.unsent = Some(Unsent {
        state: state(&entry),
        needs: Vec::new(),
        freed: Vec::new(),
    });
    let root = FilesRoot::from_bytes([9; 32]);
    let after = Some(entry.clone());
    assert_eq!(note.ours(), Ok(Some(Ours::Unsent { after, root })));
    note.stand_on(Some(&entry), Some(state(&entry)));
    assert_eq!(note.ours(), Ok(Some(Ours::At(entry))));

    note.at = Some(Hex(String::from("no entry")));
    assert_eq!(note.ours(), Err(Why::Unreadable));
}

/// The copy of the index and the sync take a break in the history only when its number is higher than the last one that they know. A clock
/// that was set back does not hide one from them.
#[test]
fn every_break_has_a_higher_number_than_the_one_before() {
    let mut note = Note::default();
    note.leave(Left::SetBack, 1_800_000_000);
    assert_eq!((note.left, note.why), (1_800_000_000, Some(Left::SetBack)));
    note.leave(Left::NotAllowed, 1_700_000_000);
    assert_eq!((note.left, note.why), (1_800_000_001, Some(Left::NotAllowed)));
}

#[test]
fn a_pack_comes_back_as_the_entry_named_it() {
    let pack = Pack {
        name: [5; 32],
        data: Sealed::of(b"the pack"),
        index: Sealed::of(b"its index"),
    };
    let state = state(&first_entry());
    assert_eq!(state.packs[0].pack(), Some(pack));
    let mut short = state.packs[0].clone();
    short.name = Hex(String::from("05"));
    assert_eq!(short.pack(), None);
    for text in ["0", "0g", "é"] {
        assert_eq!(Hex(text.to_string()).bytes(), None, "{text}");
    }
}
