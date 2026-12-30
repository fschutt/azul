use super::*;
use crate::{
    codec::StoredOnly,
    index::samples_test::{chunk, entry, id, index, pack, space, Proof, Sealer},
};

fn proof(pack: &PackSummary) -> Proof {
    Proof {
        space: space(7),
        pack: pack.id,
    }
}

/// A device that has stored these packs itself.
fn knows(packs: &[PackSummary]) -> Trusted {
    let mut trusted = Trusted::new(space(7));
    for pack in packs {
        trusted.stored(pack);
    }
    trusted
}

fn stores(work: &mut Work, trusted: &mut Trusted, pack: &PackSummary) {
    work.stored(trusted, pack.clone(), &proof(pack)).unwrap();
}

fn ready(
    work: &mut Work,
    trusted: &Trusted,
    newest: &ChunkIndex,
    at: u64,
) -> (ChunkIndex, PackChange) {
    match work.on_top_of(newest, trusted, entry(at)).unwrap() {
        OnTop::Ready { index, change, .. } => (*index, change),
        other @ OnTop::NotYet { .. } => panic!("{other:?}"),
    }
}

/// What has to be stored again. All other chunks have a place that the device knows.
fn has_to_store(chunks: impl IntoIterator<Item = ChunkId>) -> OnTop {
    OnTop::NotYet {
        check: BTreeMap::new(),
        store: chunks.into_iter().collect(),
    }
}

#[test]
fn equal_content_is_stored_once() {
    let first = pack(1, 5000, &[(1, 1000), (2, 1000)]);
    let known = index(3, &[first.clone()]);
    let mut trusted = knows(&[first]);
    let mut work = Work::new(&known);
    let place = known.place(&chunk(1)).unwrap();
    let have = work.look_up(&known, &trusted, &chunk(1));
    assert_eq!(have, Ok(Have::MineStored(place)));
    assert_eq!(work.look_up(&known, &trusted, &chunk(3)), Ok(Have::New));

    let new = pack(2, 5000, &[(3, 1000)]);
    stores(&mut work, &mut trusted, &new);
    // The second file of the same upload has the chunk too.
    let own = match work.look_up(&known, &trusted, &chunk(3)).unwrap() {
        Have::MineStored(place) => place,
        other => panic!("stored a moment ago: {other:?}"),
    };
    assert_eq!(own.pack, id(2));

    let (index, change) = ready(&mut work, &trusted, &known, 4);
    assert_eq!(index.at(), Some(entry(4)));
    assert_eq!(index.place(&chunk(3)), Some(own));
    assert_eq!((change.needs, change.freed), (vec![new.name], vec![]));
}

/// Only names of chunks that are stored already: the entry changes no pack, and the index stays the one of the
/// entry before.
#[test]
fn a_copy_of_a_file_needs_no_new_pack() {
    let first = pack(1, 5000, &[(1, 1000)]);
    let known = index(3, &[first.clone()]);
    let trusted = knows(&[first]);
    let mut work = Work::new(&known);
    work.look_up(&known, &trusted, &chunk(1)).unwrap();
    let (index, change) = ready(&mut work, &trusted, &known, 9);
    assert!(change.is_empty());
    assert_eq!(index, known);
}

/// Bob has stored a text, and Anna has the same one. Her laptop has never read his pack, so it reads it once. From
/// then on it knows the place, also after a restart.
#[test]
fn what_only_others_have_named_is_read_once() {
    let text = b"The house is sold on Friday.".to_vec();
    let mut sealer = Sealer::new(space(7));
    let bobs = sealer.pack(1, &[text.clone(), b"another text".to_vec()]);
    let known = index(3, &[bobs.summary()]);
    let id = sealer.id(&text);
    let place = known.place(&id).unwrap();

    let mut trusted = Trusted::new(space(7));
    let mut work = Work::new(&known);
    let have = work.look_up(&known, &trusted, &id);
    assert_eq!(have, Ok(Have::OnlyNamedByOthers(place)));
    // Without the reading there is no entry.
    let on_top = work.on_top_of(&known, &trusted, entry(4)).unwrap();
    let not_yet = OnTop::NotYet {
        check: BTreeMap::from([(id, place)]),
        store: BTreeSet::new(),
    };
    assert_eq!(on_top, not_yet);

    let bytes = bobs.bytes();
    let read = ReadPack { place, bytes };
    let key = &sealer.key;
    let checked = work.check(&known, &mut trusted, key, &text, read, &StoredOnly);
    assert_eq!(checked, Ok(Checked::Right));
    let have = work.look_up(&known, &trusted, &id);
    assert_eq!(have, Ok(Have::OpenedOnce(place)));
    ready(&mut work, &trusted, &known, 4);

    let after_a_restart = Trusted::of_rows(space(7), trusted.rows());
    assert_eq!(after_a_restart, trusted);
}

/// The list of the pack says that a text is there, and there is another one.
#[test]
fn a_false_place_is_named_and_not_used() {
    let text = b"The house is sold on Friday.".to_vec();
    let mut sealer = Sealer::new(space(7));
    let (_, others) = sealer.seal(b"The house is sold on Monday.");
    let id = sealer.id(&text);
    let his = sealer.pack_that_says(1, vec![(id, others)]);
    let known = index(3, &[his.summary()]);
    let place = known.place(&id).unwrap();
    let mut trusted = Trusted::new(space(7));
    let mut work = Work::new(&known);
    work.look_up(&known, &trusted, &id).unwrap();

    // A place that the index does not name is not judged, whatever is there.
    let elsewhere = ChunkLoc {
        offset: crate::units::PackOffset::new(25),
        ..place
    };
    let read = ReadPack {
        place: elsewhere,
        bytes: his.bytes(),
    };
    let key = &sealer.key;
    let checked = work.check(&known, &mut trusted, key, &text, read, &StoredOnly);
    assert_eq!(checked, Err(NotChecked::NoSuchPlace));

    // The server sends wrong bytes. That says something about the server, and not about the member.
    let mut damaged = his.bytes().to_vec();
    damaged[30] ^= 1;
    let read = ReadPack {
        place,
        bytes: &damaged,
    };
    let checked = work.check(&known, &mut trusted, key, &text, read, &StoredOnly);
    assert_eq!(checked, Err(NotChecked::OtherBytes));

    let bytes = his.bytes();
    let read = ReadPack { place, bytes };
    let checked = work.check(&known, &mut trusted, key, &text, read, &StoredOnly);
    assert_eq!(checked, Ok(Checked::False));
    assert_eq!(work.look_up(&known, &trusted, &id), Ok(Have::New));
    let on_top = work.on_top_of(&known, &trusted, entry(4)).unwrap();
    assert_eq!(on_top, has_to_store([id]));

    let own = sealer.pack(1, &[text]);
    stores(&mut work, &mut trusted, &own.summary());
    match work.on_top_of(&known, &trusted, entry(4)).unwrap() {
        OnTop::Ready {
            index,
            change,
            falsely,
        } => {
            let pack = his.id();
            assert_eq!(falsely, [FalsePlace { chunk: id, pack }]);
            assert_eq!(change.needs, [own.name()]);
            let places: Vec<PackId> = index.places(&id).map(|place| place.pack).collect();
            assert_eq!(places, [own.id()]);
        }
        other @ OnTop::NotYet { .. } => panic!("{other:?}"),
    }
}

/// The device knows a place. Then the index says that the chunk is somewhere else in the same pack.
#[test]
fn a_known_place_is_not_another_place_in_the_same_pack() {
    let right = pack(1, 5000, &[(1, 1000), (2, 1000)]);
    let exchanged = pack(1, 5000, &[(2, 1000), (1, 1000)]);
    let trusted = knows(&[right]);
    let wrong = index(3, &[exchanged]);
    let mut work = Work::new(&wrong);
    let place = wrong.place(&chunk(1)).unwrap();
    let have = work.look_up(&wrong, &trusted, &chunk(1));
    assert_eq!(have, Ok(Have::OnlyNamedByOthers(place)));
}

/// Of two copies the one counts that this device knows, whichever comes first.
#[test]
fn a_known_copy_goes_before_one_that_others_have_named() {
    let copies = [1, 2].map(|number| pack(number, 5000, &[(1, 1000)]));
    let both = index(3, &copies);
    for own in &copies {
        let trusted = knows(&[own.clone()]);
        let mut work = Work::new(&both);
        match work.look_up(&both, &trusted, &chunk(1)).unwrap() {
            Have::MineStored(place) => assert_eq!(place.pack, own.id),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn places_that_are_not_used_any_more_are_forgotten() {
    let packs = [1, 2].map(|number| pack(number, 5000, &[(number, 1000)]));
    let mut trusted = knows(&packs);
    trusted.keep_only(&index(3, &packs[..1]));
    assert_eq!(trusted, knows(&packs[..1]));
    // The index of another space does not count here.
    trusted.keep_only(&ChunkIndex::of_a_new_space(space(8)));
    assert_eq!(trusted, knows(&packs[..1]));
}

/// The same text in a space of Anna and Bob, and in one of Anna alone. If the two were joined, Bob could find
/// out that Anna has the text too.
#[test]
fn equal_content_of_two_spaces_is_not_joined() {
    let text = b"The house is sold on Friday.".to_vec();
    let mut shared = Sealer::new(space(7));
    let mut alone = Sealer::new(space(8));
    let pack_7 = shared.pack(1, &[text.clone()]);
    let pack_8 = alone.pack(1, &[text.clone()]);
    let (id_7, id_8) = (shared.id(&text), alone.id(&text));
    assert_ne!(id_7, id_8);
    assert_ne!(pack_7.entries()[0].id, pack_8.entries()[0].id);

    let known_7 = index(3, &[pack_7.summary()]);
    let known_8 = ChunkIndex::of_a_new_space(space(8));
    let mut knows_7 = knows(&[pack_7.summary()]);
    let mut knows_8 = Trusted::new(space(8));
    // In her own space Anna has to store the text, although the other one has it.
    let mut work = Work::new(&known_8);
    assert_eq!(work.look_up(&known_8, &knows_8, &id_8), Ok(Have::New));
    // The index of the other space is not even asked, not for the id of there either.
    for id in [id_7, id_8] {
        let other_index = work.look_up(&known_7, &knows_8, &id);
        assert_eq!(other_index, Err(OtherSpace));
        let other_places = work.look_up(&known_8, &knows_7, &id);
        assert_eq!(other_places, Err(OtherSpace));
    }
    // A pack of there does not come into her entry.
    let foreign = Proof {
        space: space(7),
        pack: pack_7.id(),
    };
    for trusted in [&mut knows_7, &mut knows_8] {
        let taken = work.stored(trusted, pack_7.summary(), &foreign);
        assert_eq!(taken, Err(NotOurs::OtherSpace));
    }
    let on_top = work.on_top_of(&known_7, &knows_8, entry(4));
    assert_eq!(on_top, Err(NotOnTop::OtherSpace));
}

/// Somebody else was faster. The packs are stored, and only the last step is done again.
#[test]
fn after_a_lost_race_the_work_goes_on_top_of_the_other_entry() {
    let first = pack(1, 5000, &[(1, 1000)]);
    let known = index(3, &[first.clone()]);
    let mut trusted = knows(&[first]);
    let mut work = Work::new(&known);
    work.look_up(&known, &trusted, &chunk(1)).unwrap();
    let ours = pack(2, 5000, &[(2, 1000)]);
    stores(&mut work, &mut trusted, &ours);
    ready(&mut work, &trusted, &known, 4);

    let theirs = pack(3, 5000, &[(3, 1000)]);
    let mut newest = known.clone();
    let none = BTreeSet::new();
    newest
        .write_entry(entry(4), &[theirs], &none, &none)
        .unwrap();
    let (both, change) = ready(&mut work, &trusted, &newest, 5);
    for number in [1, 2, 3] {
        assert!(both.place(&chunk(number)).is_some(), "chunk {number}");
    }
    assert_eq!(change.needs, [ours.name]);
}

/// A cleaning has taken out a pack that the new file names, and one that this device has stored itself.
#[test]
fn a_pack_that_was_taken_out_does_not_come_back() {
    let packs = [1, 9].map(|number| pack(number, 5000, &[(number, 1000)]));
    let known = index(3, &packs);
    let mut trusted = knows(&packs);
    let mut work = Work::new(&known);
    work.look_up(&known, &trusted, &chunk(1)).unwrap();
    let ours = pack(2, 5000, &[(2, 1000)]);
    stores(&mut work, &mut trusted, &ours);

    let mut newest = known.clone();
    let out = BTreeSet::from([id(1)]);
    let broken_upload = BTreeSet::from([id(2)]);
    newest
        .write_entry(entry(4), &[], &out, &broken_upload)
        .unwrap();
    let on_top = work.on_top_of(&newest, &trusted, entry(5)).unwrap();
    assert_eq!(on_top, has_to_store([chunk(1), chunk(2)]));
    for number in [1, 2] {
        let have = work.look_up(&newest, &trusted, &chunk(number));
        assert_eq!(have, Ok(Have::New), "chunk {number}");
    }

    let new = pack(5, 5000, &[(1, 1000), (2, 1000)]);
    stores(&mut work, &mut trusted, &new);
    let (index, change) = ready(&mut work, &trusted, &newest, 5);
    assert_eq!(change.needs, [new.name]);
    assert_eq!(index.place(&chunk(1)).unwrap().pack, id(5));
    assert_eq!(index.place(&chunk(2)).unwrap().pack, id(5));
}

/// An index keeps only the latest packs that were taken out. When it has forgotten some since the pack was
/// stored, the pack could be one of them. It is stored again then, and that ends.
#[test]
fn a_pack_that_the_index_may_have_forgotten_is_not_used() {
    let known = index(3, &[pack(1, 5000, &[(1, 1000)])]);
    let mut trusted = Trusted::new(space(7));
    let mut work = Work::new(&known);
    let ours = pack(2, 5000, &[(2, 1000)]);
    stores(&mut work, &mut trusted, &ours);
    let newest = known.written_long_after(entry(900), entry(500));
    let on_top = work.on_top_of(&newest, &trusted, entry(901)).unwrap();
    assert_eq!(on_top, has_to_store([chunk(2)]));

    let again = pack(3, 5000, &[(2, 1000)]);
    stores(&mut work, &mut trusted, &again);
    let (index, _) = ready(&mut work, &trusted, &newest, 901);
    assert_eq!(index.place(&chunk(2)).unwrap().pack, id(3));

    // What was forgotten before the work began does not matter.
    let newest = known.written_long_after(entry(900), entry(3));
    let mut work = Work::new(&known);
    stores(&mut work, &mut trusted, &ours);
    ready(&mut work, &trusted, &newest, 901);
}

#[test]
fn a_pack_goes_in_only_for_a_chunk_that_a_file_needs() {
    let known = index(3, &[pack(1, 5000, &[(1, 1000)])]);
    let mut trusted = Trusted::new(space(7));
    let mut work = Work::new(&known);
    stores(&mut work, &mut trusted, &pack(2, 5000, &[(2, 1000)]));
    // The person removes the file before it is sent.
    work.not_needed(&chunk(2));
    let (_, change) = ready(&mut work, &trusted, &known, 4);
    assert!(change.is_empty());
}

#[test]
fn a_proof_for_another_pack_and_an_old_number_are_refused() {
    let known = index(3, &[pack(1, 5000, &[(1, 1000)])]);
    let mut trusted = Trusted::new(space(7));
    let mut work = Work::new(&known);
    let ours = pack(2, 5000, &[(2, 1000)]);
    let other = pack(3, 5000, &[(3, 1000)]);
    let taken = work.stored(&mut trusted, ours, &proof(&other));
    assert_eq!(taken, Err(NotOurs::OtherPack));
    assert_eq!(trusted, Trusted::new(space(7)));
    let on_top = work.on_top_of(&known, &trusted, entry(3));
    assert_eq!(on_top, Err(NotOnTop::OtherEntry));
}
