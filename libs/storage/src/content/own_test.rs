use azlin_content::{
    identity,
    pack::{PackBuilder, PackGeometry, Padding},
    seal_chunk, CompressPolicy, PackClass,
};

use super::*;
use crate::content::{
    shared_test::{chunk_files, noise, Lab, DAY, START},
    squeeze::Squeeze,
    Dice,
};

fn key(number: u8) -> DriveKey {
    DriveKey::from_bytes([number; 32])
}

fn shelf_with(key: &DriveKey) -> OwnShelf {
    OwnShelf::new(Arc::new(crate::meta::MemoryBucket::new()), key.clone())
}

/// The note after the first entry of a drive with this key.
fn first_note(key: &DriveKey) -> Vec<u8> {
    shelf_with(key).note(None).unwrap().expect("a new drive gets a note")
}

fn pack(keys: &ContentKeys, content: &[u8]) -> SealedPack {
    let (_, id) = identity(keys.chunk(), content);
    let (_, sealed) = seal_chunk(&keys.space(), keys.chunk(), content, &Squeeze::none(), CompressPolicy::plan()).unwrap();
    let mut pack = PackBuilder::new(
        keys.space(),
        PackClass::Content,
        keys.newest().unwrap(),
        PackGeometry::DEFAULT,
        Padding::default(),
    );
    pack.add(id, &sealed).unwrap();
    pack.finish(true, &mut Dice).unwrap()
}

#[test]
fn two_computers_make_the_same_first_keys() {
    let (one, two) = (first_note(&key(1)), first_note(&key(1)));
    assert_eq!(one, two);
    let shelf = shelf_with(&key(1));
    let (before, after) = (shelf.keys(None).unwrap(), shelf.keys(Some(&one)).unwrap());
    assert!(before.are_for_the_same_chunks(&after));
    assert_eq!(before.newest().unwrap().epoch, Epoch::FIRST);
    assert_eq!(shelf.note(Some(&one)).unwrap(), None, "the note stays as it is");
}

#[test]
fn another_drive_has_other_names_for_the_same_chunks() {
    let (one, two) = (shelf_with(&key(1)).keys(None).unwrap(), shelf_with(&key(2)).keys(None).unwrap());
    assert_ne!(one.space(), two.space());
    assert!(!one.are_for_the_same_chunks(&two));
}

#[test]
fn a_new_key_of_the_drive_seals_new_packs_and_leaves_the_chunks_their_names() {
    let before = first_note(&key(1));
    let shelf = shelf_with(&key(2));
    let after = shelf.note(Some(&before)).unwrap().expect("a line for the new key");
    let (old, new) = (shelf_with(&key(1)).keys(Some(&before)).unwrap(), shelf.keys(Some(&after)).unwrap());
    assert!(old.are_for_the_same_chunks(&new));
    let (first, second) = (old.newest().unwrap(), new.newest().unwrap());
    assert_eq!(Some(second.epoch), first.epoch.next());
    assert!(!first.key.ct_eq(&second.key));
    // The old key is still there, for the packs from before.
    let epochs: Vec<Epoch> = new.seal.iter().map(|seal| seal.epoch).collect();
    assert_eq!(epochs, [second.epoch, first.epoch]);
    assert!(new.seal[1].key.ct_eq(&first.key));
    assert_eq!(shelf.note(Some(&after)).unwrap(), None, "it is written once");
}

#[test]
fn a_note_that_is_damaged_gives_no_keys() {
    let text = String::from_utf8(first_note(&key(1))).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let [first, space, chunk, seal] = lines[..] else { panic!("{} lines", lines.len()) };
    let shelf = shelf_with(&key(1));
    let cases = [
        String::new(),
        String::from("another file\n"),
        format!("{first}\n{chunk}\n{space}\n{seal}\n"),
        format!("{first}\n{space}\n{chunk}\n"),
        format!("{first}\n{space}\n{chunk}\n{seal}\n{seal}\n"),
        format!("{first}\n{space}\n{chunk}\n{seal} 5\n"),
        format!("{first}\n{space}\n{}\n{seal}\n", &chunk[..chunk.len() - 2]),
        format!("{first}\n{space}0\n{chunk}\n{seal}\n"),
    ];
    for case in cases {
        let why = shelf.keys(Some(case.as_bytes())).unwrap_err();
        assert!(matches!(why, DriveError::Corrupt { .. }), "{case:?}: {why}");
        assert!(shelf.note(Some(case.as_bytes())).is_err(), "{case:?}: it is not written over");
    }
    let newer = text.replacen("azlin-chunk-keys 1", "azlin-chunk-keys 2", 1);
    let why = shelf.keys(Some(newer.as_bytes())).unwrap_err();
    assert!(matches!(why, DriveError::Unsupported(_)), "{why}");
}

#[test]
fn an_error_about_the_note_does_not_show_a_key() {
    let text = String::from_utf8(first_note(&key(1))).unwrap();
    let secret = text.lines().nth(2).unwrap().strip_prefix("chunk ").unwrap();
    let why = shelf_with(&key(1)).keys(Some(text.replacen("seal 1", "seal x", 1).as_bytes())).unwrap_err();
    assert!(!format!("{why} {why:?}").contains(&secret[..16]));
}

#[test]
fn two_notes_become_one_with_every_key() {
    let base = first_note(&key(1));
    let at_home = shelf_with(&key(2)).note(Some(&base)).unwrap().unwrap();
    assert_eq!(joined(&at_home, &base).unwrap(), at_home);
    assert_eq!(joined(&base, &at_home).unwrap(), at_home);
    assert_eq!(joined(&at_home, &at_home).unwrap(), at_home);
    assert_eq!(space_of(&at_home).unwrap(), space_of(&base).unwrap());
    let why = joined(&base, &first_note(&key(3))).unwrap_err();
    assert!(matches!(why, DriveError::Protocol(_)), "{why}");
}

#[test]
fn only_a_pack_is_taken_for_one() {
    let space = "0123456789abcdef0123456789abcdef";
    let id = "ab23456789abcdef0123456789abcdef";
    assert!(is_pack(&format!("s/{space}/p/ab/{id}")));
    for other in [
        format!("s/{space}/p/cd/{id}"),
        format!("s/{space}/p/ab/{id}0"),
        format!("s/{space}/p/ab/{id}/x"),
        format!("s/{space}/q/ab/{id}"),
        format!("s/{}/p/ab/{id}", &space[1..]),
        format!("s/{}/p/ab/{id}", space.to_uppercase()),
        String::from("s/letters/p/ab/report.pdf"),
        String::from("s/"),
        format!("x/s/{space}/p/ab/{id}"),
    ] {
        assert!(!is_pack(&other), "{other}");
    }
    assert!(is_folder_of_packs(&format!("s/{space}/")));
    for other in [String::from("s/letters/"), format!("s/{space}"), format!("s/{space}/p/"), String::from("s/")] {
        assert!(!is_folder_of_packs(&other), "{other}");
    }
}

#[test]
fn a_pack_goes_in_and_comes_out_in_parts() {
    let lab = Lab::new();
    let shelf = lab.own_shelf();
    let keys = shelf.keys(None).unwrap();
    let space = keys.space();
    let pack = pack(&keys, &noise(1, 5_000));
    assert!(shelf.stored_before(space, &pack.summary()).unwrap().is_none());
    let proof = shelf.store(space, &pack).unwrap();
    assert_eq!((proof.space(), proof.pack()), (space, pack.id()));
    assert_eq!(lab.shop.stored(), [storage_key(&space, &pack.id())]);
    assert!(is_pack(&lab.shop.stored()[0]));
    assert!(shelf.stored_before(space, &pack.summary()).unwrap().is_some());

    let len = pack.bytes().len() as u64;
    assert_eq!(shelf.read(space, pack.id(), 0..len).unwrap(), pack.bytes());
    assert_eq!(shelf.read(space, pack.id(), 100..228).unwrap(), &pack.bytes()[100..228]);
    let beyond = shelf.read(space, pack.id(), len - 5..len + 5).unwrap_err();
    assert!(matches!(beyond, DriveError::Corrupt { .. } | DriveError::InvalidRange { .. }), "{beyond}");
    let empty = shelf.read(space, pack.id(), 5..5).unwrap_err();
    assert!(matches!(empty, DriveError::InvalidRange { .. }), "{empty}");
    let other = shelf.read(space, PackId::from_bytes([3; 16]), 0..10).unwrap_err();
    assert!(matches!(other, DriveError::NotFound { .. }), "{other}");
}

#[test]
fn a_pack_that_was_cut_off_is_stored_again() {
    let lab = Lab::new();
    let shelf = lab.own_shelf();
    let keys = shelf.keys(None).unwrap();
    let pack = pack(&keys, &noise(1, 5_000));
    let place = storage_key(&keys.space(), &pack.id());
    lab.shop.inner.overwrite(&place, &pack.bytes()[..pack.bytes().len() - 1]);
    assert!(shelf.stored_before(keys.space(), &pack.summary()).unwrap().is_none());
}

#[test]
fn the_list_has_the_packs_of_the_drive_with_their_days() {
    let lab = Lab::new();
    let shelf = lab.own_shelf();
    let keys = shelf.keys(None).unwrap();
    let space = keys.space();
    let mut ids = Vec::new();
    for day in 0..3 {
        lab.day(day);
        let pack = pack(&keys, &noise(day, 2_000));
        shelf.store(space, &pack).unwrap();
        ids.push((pack.id(), START + day * DAY, u32::try_from(pack.bytes().len()).unwrap()));
    }
    let bucket = lab.bucket();
    bucket.put(&format!("{}zz/readme.txt", folder(space)), b"something else").unwrap();
    // Without a date: it is left alone.
    lab.shop.inner.overwrite(&storage_key(&space, &PackId::from_bytes([5; 16])), b"an old one");
    let mut listed: Vec<(PackId, u64, u32)> = Vec::new();
    for pack in shelf.listed(space).unwrap() {
        listed.push((pack_id(&pack.name), pack.since.as_secs(), pack.len.get()));
    }
    listed.sort_by_key(|(_, since, _)| *since);
    assert_eq!(listed, ids);

    let names: Vec<PackName> = shelf.listed(space).unwrap().iter().map(|pack| pack.name).collect();
    assert_eq!(shelf.delete(space, &names).unwrap(), [Became::Gone, Became::Gone, Became::Gone]);
    assert!(shelf.listed(space).unwrap().is_empty());
}

/// Anna changes the key at home while her laptop, still with the old key, writes the first file in chunks.
#[test]
fn a_key_change_before_the_first_chunk_writes_the_keys_down() {
    let lab = Lab::new();
    let home = lab.computer("home");
    home.create_folder("letters/").unwrap();
    assert!(chunk_files(&home).is_empty());
    let laptop = lab.copied().computer("laptop");

    let new = key(8);
    carry_over(home.index().as_ref(), &lab.key, &new).unwrap();
    let at_home = chunk_files(&home).remove(KEYS).expect("the note");
    laptop.put("a.txt", b"the first file in chunks").unwrap();
    let on_the_way = chunk_files(&laptop).remove(KEYS).expect("the note");

    let both = joined(&at_home, &on_the_way).unwrap();
    assert_eq!(both, at_home, "the note of the key change has the line of the laptop, too");
    let keys = OwnShelf::new(lab.bucket(), new.clone()).keys(Some(&both)).unwrap();
    assert!(keys.are_for_the_same_chunks(&lab.own_shelf().keys(Some(&on_the_way)).unwrap()));
    // A second time there is no new line.
    carry_over(home.index().as_ref(), &lab.key, &new).unwrap();
    assert_eq!(chunk_files(&home).remove(KEYS).unwrap(), at_home);
}

/// An index that keeps no places for chunks has no keys to carry over.
#[test]
fn an_index_without_chunks_changes_its_key_as_before() {
    let index = crate::encrypted::MemoryIndex::new();
    carry_over(&index, &key(1), &key(2)).unwrap();
    assert!(index.is_empty());
}
