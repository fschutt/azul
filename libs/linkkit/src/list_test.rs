use azlin_content::{
    pointer::{ChunkListRef, UnknownFields},
    FileTime,
};
use azlin_keys::{DeviceId, FailingEntropy, SeededEntropy, UnixTime};

use super::*;
use crate::testing::{shared, Packs, TurnedAround, PIECE, SPACE};

const LINK: [u8; 32] = [1; 32];

fn bytes(length: usize, seed: u8) -> Vec<u8> {
    let mut out = vec![0; length];
    SeededEntropy::from_u64(u64::from(seed))
        .fill(&mut out)
        .unwrap();
    out
}

/// The file as a visitor reads it, with what he may read of the packs.
fn read(list: &Arc<SharedList>, file: usize, packs: &Packs) -> Result<Vec<u8>, Unreadable> {
    let mut reading = Reading::new(Arc::clone(list), file).unwrap();
    let mut out = Vec::new();
    while let Some(need) = reading.needs() {
        let (from, length) = (need.from as usize, need.length as usize);
        out.extend_from_slice(
            &reading.give(&packs[&need.pack][from..from + length], &TurnedAround)?,
        );
    }
    reading.end()?;
    Ok(out)
}

#[test]
fn whoever_has_the_key_reads_the_files_of_the_list() {
    let mut entropy = SeededEntropy::from_u64(1);
    let (small, large) = (b"hello".to_vec(), bytes(PIECE * 3 + 17, 2));
    let (list, packs) = shared(
        &[("a.txt", &small), ("Photos/b.jpg", &large), ("empty", b"")],
        &mut entropy,
    );
    let sealed = list.seal(&LINK, &mut entropy).unwrap();
    assert_eq!(sealed.class(), PackClass::Repository);

    let opened = Arc::new(SharedList::open(sealed.bytes(), &SPACE, &LINK).unwrap());
    assert_eq!(*opened, list);
    assert_eq!(read(&opened, 0, &packs).unwrap(), small);
    assert_eq!(read(&opened, 1, &packs).unwrap(), large);
    assert_eq!(read(&opened, 2, &packs).unwrap(), b"");
    assert!(Reading::new(opened, 3).is_none());
}

#[test]
fn a_list_opens_with_its_key_in_its_space_and_unchanged() {
    let mut entropy = SeededEntropy::from_u64(2);
    let (list, _) = shared(&[("a.txt", b"hello")], &mut entropy);
    let sealed = list.seal(&LINK, &mut entropy).unwrap();
    assert_eq!(
        SharedList::open(sealed.bytes(), &SPACE, &[2; 32]),
        Err(NotRead::Closed)
    );
    assert_eq!(
        SharedList::open(sealed.bytes(), &SpaceId::from_bytes([8; 16]), &LINK),
        Err(NotRead::Closed)
    );
    assert_eq!(
        SharedList::open(&sealed.bytes()[1..], &SPACE, &LINK),
        Err(NotRead::Closed)
    );
    assert_eq!(SharedList::open(&[], &SPACE, &LINK), Err(NotRead::Closed));
    // One changed byte in the piece itself: the header has 24 bytes and the piece begins behind it.
    let mut changed = sealed.bytes().to_vec();
    changed[PackHeader::LEN + 40] ^= 1;
    assert_eq!(
        SharedList::open(&changed, &SPACE, &LINK),
        Err(NotRead::Closed)
    );
    // A list for a storage is none for a bucket.
    assert_eq!(
        SharedList::open_of_bucket(sealed.bytes(), &LINK),
        Err(NotRead::Closed)
    );
}

#[test]
fn a_newer_list_says_so() {
    let mut entropy = SeededEntropy::from_u64(3);
    let map = IntMapBuilder::new()
        .put(1, Value::Uint(3))
        .put(9, Value::Null)
        .build()
        .unwrap();
    let plain = encode(&map, &LIMITS).unwrap();
    let keys = Keys::of(&LINK).unwrap();
    let id = keys.piece.chunk_id();
    let piece = seal_stored(&SPACE, &keys.piece, &id, Codec::Stored, &plain).unwrap();
    let mut pack = PackBuilder::new(
        SPACE,
        PackClass::Repository,
        keys.trailer,
        PackGeometry::DEFAULT,
        Padding::default(),
    );
    pack.add(id, &piece).unwrap();
    let sealed = pack.finish(true, &mut entropy).unwrap();
    assert_eq!(
        SharedList::open(sealed.bytes(), &SPACE, &LINK),
        Err(NotRead::Newer)
    );
}

/// Two lists of one link, the newer one of a live folder: nobody who sees both learns whether they are the same.
#[test]
fn the_storage_sees_no_name_and_no_server() {
    let mut entropy = SeededEntropy::from_u64(4);
    let (list, packs) = shared(&[("Offer Mueller.pdf", b"hello")], &mut entropy);
    let sealed = list.seal(&LINK, &mut entropy).unwrap();
    let has = |bytes: &[u8], part: &[u8]| bytes.windows(part.len()).any(|window| window == part);
    assert!(!has(sealed.bytes(), b"Mueller"));
    let pack = packs.keys().next().unwrap();
    assert!(!has(sealed.bytes(), pack.as_bytes()));
    let shown = format!("{list:?}");
    assert!(!shown.contains("Mueller"), "{shown}");
}

#[test]
fn a_visitor_may_read_the_parts_of_his_files_and_no_other() {
    let mut entropy = SeededEntropy::from_u64(5);
    let (first, second, third) = (bytes(PIECE * 2, 1), bytes(PIECE, 2), bytes(10, 3));
    let (mut list, _) = shared(
        &[("a", &first), ("b", &second), ("c", &third)],
        &mut entropy,
    );
    let part = |grants: &List<LinkGrant, 0, LINK_GRANTS_MOST>| -> Vec<(u64, u64)> {
        let parts = grants.as_slice().iter().map(|grant| match grant.part {
            PartOfObject::Bytes { from, count } => (from.get(), from.get() + count.get()),
            PartOfObject::Whole => panic!("a whole pack"),
        });
        parts.collect()
    };
    // The pieces lie one behind the other, so this is one part.
    let all = part(&list.grants().unwrap());
    assert_eq!(all.len(), 1);

    // Without the second file there is a hole where it lies.
    let hidden = list.files.remove(1);
    let (from, end) = (
        u64::from(hidden.chunks[0].offset.get()),
        u64::from(hidden.chunks[0].end().unwrap().get()),
    );
    let parts = part(&list.grants().unwrap());
    assert_eq!(parts, [(all[0].0, from), (end, all[0].1)]);

    // A piece that two files have in common is granted once.
    list.files = vec![SharedFile {
        chunks: vec![hidden.chunks[0].duplicate()],
        ..hidden
    }];
    let chunk = list.files[0].chunks[0].duplicate();
    list.files.push(SharedFile {
        name: "copy".into(),
        size: list.files[0].size,
        blake3: list.files[0].blake3,
        transform: None,
        chunks: vec![chunk],
    });
    assert_eq!(part(&list.grants().unwrap()), [(from, end)]);
    assert_eq!(packs_of(&list.files).len(), 1);
}

#[test]
fn a_file_that_is_not_the_one_of_the_list_is_refused() {
    let mut entropy = SeededEntropy::from_u64(6);
    let large = bytes(PIECE * 2, 1);
    let (list, packs) = shared(&[("a", &large)], &mut entropy);
    let list = Arc::new(list);

    // A changed byte, and another part of the pack.
    let mut reading = Reading::new(Arc::clone(&list), 0).unwrap();
    let need = reading.needs().unwrap();
    let pack = &packs[&need.pack];
    let mut sealed = pack[need.from as usize..(need.from + need.length) as usize].to_vec();
    sealed[30] ^= 1;
    assert_eq!(
        reading.give(&sealed, &TurnedAround),
        Err(Unreadable::Changed)
    );
    assert_eq!(
        reading.give(
            &pack[need.length as usize..][..need.length as usize],
            &TurnedAround
        ),
        Err(Unreadable::Changed)
    );
    assert_eq!(reading.end(), Err(Unreadable::Changed), "it is not whole");

    // The pieces are right and the hash of the file is another one.
    let mut other = Arc::into_inner({
        drop(reading);
        list
    })
    .unwrap();
    other.files[0].blake3[0] ^= 1;
    assert_eq!(read(&Arc::new(other), 0, &packs), Err(Unreadable::Changed));
}

#[test]
fn a_file_that_was_stored_in_a_smaller_form_comes_back_whole() {
    let mut entropy = SeededEntropy::from_u64(7);
    let plain = bytes(PIECE + 5, 1);
    let turned: Vec<u8> = plain.iter().rev().copied().collect();
    let (mut list, packs) = shared(&[("photo.jpg", &turned)], &mut entropy);
    let file = &mut list.files[0];
    file.blake3 = azul_crypto::hash::blake3_256(&plain);
    file.transform = Some(TransformRef {
        id: 7,
        out_len: FileSize::new(turned.len() as u64),
        params: Value::Null,
    });
    let sealed = list.seal(&LINK, &mut entropy).unwrap();
    let mut opened = SharedList::open(sealed.bytes(), &SPACE, &LINK).unwrap();
    assert_eq!(opened, list);
    assert_eq!(
        read(
            &Arc::new(SharedList::open(sealed.bytes(), &SPACE, &LINK).unwrap()),
            0,
            &packs
        )
        .unwrap(),
        plain
    );

    opened.files[0].transform.as_mut().unwrap().id = 8;
    assert_eq!(
        read(&Arc::new(opened), 0, &packs),
        Err(Unreadable::NotInThisProgram),
        "a form of a later version"
    );
}

/// Whoever made the link has written these numbers.
#[test]
fn a_smaller_form_that_no_memory_holds_is_not_read() {
    let mut entropy = SeededEntropy::from_u64(8);
    let (mut list, packs) = shared(&[("photo.jpg", b"hello")], &mut entropy);
    let file = &mut list.files[0];
    file.size = FileSize::new(PACKED_MOST + 1);
    file.transform = Some(TransformRef {
        id: 7,
        out_len: FileSize::new(5),
        params: Value::Null,
    });
    assert_eq!(
        read(&Arc::new(list), 0, &packs),
        Err(Unreadable::NotInThisProgram)
    );
}

#[test]
fn a_list_of_a_bucket_has_an_address_for_each_pack() {
    let mut entropy = SeededEntropy::from_u64(8);
    let (mut list, packs) = shared(&[("a", b"hello")], &mut entropy);
    let pack = *packs.keys().next().unwrap();
    list.source = Source::Bucket(BTreeMap::new());
    assert_eq!(
        list.seal(&LINK, &mut entropy).unwrap_err(),
        NotMade::BadFile
    );

    let address = "https://bucket.example.org/x?signature=abc".to_string();
    list.source = Source::Bucket(BTreeMap::from([(pack, address.clone())]));
    let sealed = list.seal(&LINK, &mut entropy).unwrap();
    let opened = SharedList::open_of_bucket(sealed.bytes(), &LINK).unwrap();
    assert_eq!(
        opened, list,
        "with the space, which nobody tells the visitor of a bucket"
    );
    assert_eq!(
        Reading::new(Arc::new(opened), 0).unwrap().address(),
        Some(address.as_str())
    );
    assert_eq!(
        SharedList::open(sealed.bytes(), &SPACE, &LINK),
        Err(NotRead::Closed)
    );
    assert!(!format!("{list:?}").contains("signature"));
}

#[test]
fn a_list_that_no_visitor_could_open_is_not_made() {
    let mut entropy = SeededEntropy::from_u64(9);
    let seal = |list: &SharedList| {
        list.seal(&LINK, &mut SeededEntropy::from_u64(1))
            .map(|_| ())
    };
    let (mut list, _) = shared(&[("a", b"hello")], &mut entropy);
    assert_eq!(
        list.seal(&LINK, &mut FailingEntropy::after(0)).unwrap_err(),
        NotMade::Crypto
    );

    list.files[0].size = FileSize::new(6);
    assert_eq!(
        seal(&list),
        Err(NotMade::BadFile),
        "the pieces have five bytes"
    );
    list.files[0].size = FileSize::new(5);
    list.files[0].name = String::new();
    assert_eq!(seal(&list), Err(NotMade::BadFile));
    list.files[0].name = "x".repeat(NAME_MOST + 1);
    assert_eq!(seal(&list), Err(NotMade::BadFile));
    list.files.clear();
    assert_eq!(seal(&list), Err(NotMade::Empty));
    let empty = |n: usize| SharedFile {
        name: format!("{n}"),
        size: FileSize::ZERO,
        blake3: [0; 32],
        transform: None,
        chunks: Vec::new(),
    };
    list.files = (0..=FILES_MOST).map(empty).collect();
    assert_eq!(seal(&list), Err(NotMade::TooMuch));
    // As many files as may be, and names that are too long for one list together.
    list.files.truncate(FILES_MOST);
    assert_eq!(seal(&list), Ok(()));
    for file in &mut list.files {
        file.name = "x".repeat(500);
    }
    assert_eq!(seal(&list), Err(NotMade::TooMuch));
}

/// Whoever made the list chose the names. None of them leads out of the folder in which it is saved.
#[test]
fn the_names_of_an_opened_list_are_harmless() {
    let mut entropy = SeededEntropy::from_u64(10);
    let (list, _) = shared(
        &[
            ("../../.ssh/authorized_keys", b"a"),
            ("C:\\x", b"b"),
            ("in\u{202e}fdp.exe", b"c"),
        ],
        &mut entropy,
    );
    let sealed = list.seal(&LINK, &mut entropy).unwrap();
    let opened = SharedList::open(sealed.bytes(), &SPACE, &LINK).unwrap();
    let names: Vec<&str> = opened.files.iter().map(|file| file.name.as_str()).collect();
    assert_eq!(names, [".ssh/authorized_keys", "C_/x", "infdp.exe"]);
}

/// A version of a file as the index of a drive keeps it.
fn version(file: &SharedFile, chunks: ChunkList) -> PointerV2 {
    PointerV2 {
        size: file.size,
        mtime: FileTime::UNIX_EPOCH,
        mode: 0o644,
        blake3: file.blake3,
        transform: file.transform.clone(),
        chunks,
        author_device: DeviceId::from_bytes([1; 16]),
        previews: Vec::new(),
        streams: Vec::new(),
        xattrs: Vec::new(),
        labels: Vec::new(),
        derived: Vec::new(),
        created_at: UnixTime::from_secs(1),
        unknown: UnknownFields::none(),
        crit: Vec::new(),
    }
}

/// Of a very large file the version names only the object in which its pieces stand.
#[test]
fn a_file_of_the_drive_gets_into_the_list_with_all_its_pieces() {
    let mut entropy = SeededEntropy::from_u64(11);
    let (list, _) = shared(&[("Photos/b.jpg", &bytes(PIECE * 2 + 1, 2))], &mut entropy);
    let file = &list.files[0];
    let pieces = || -> Vec<ChunkRef> { file.chunks.iter().map(ChunkRef::duplicate).collect() };
    let of = |chunks, list: Option<&[ChunkRef]>| {
        SharedFile::of(file.name.clone(), &version(file, chunks), list)
    };
    assert_eq!(of(ChunkList::Inline(pieces()), None).as_ref(), Ok(file));

    let named = || {
        ChunkList::Object(ChunkListRef {
            name: [9; 32],
            count: 3,
            total_raw: file.size,
        })
    };
    assert_eq!(of(named(), Some(&pieces())).as_ref(), Ok(file));
    assert_eq!(of(named(), None), Err(NotMade::BadFile), "it was not read");
    let other = &pieces()[1..];
    assert_eq!(of(named(), Some(other)), Err(NotMade::BadFile));
    let short = pieces().split_off(1);
    assert_eq!(of(ChunkList::Inline(short), None), Err(NotMade::BadFile));
}
