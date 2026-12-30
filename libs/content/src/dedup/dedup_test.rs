use super::*;
use crate::index::samples_test::{chunk, entry, id, index, pack, space, Proof, Sealer};

fn proof(pack: &PackSummary) -> Proof {
    Proof {
        space: space(7),
        pack: pack.id,
    }
}

fn ready(work: &mut Work, newest: &ChunkIndex, at: u64) -> (ChunkIndex, PackChange) {
    match work.on_top_of(newest, entry(at)).unwrap() {
        OnTop::Ready { index, change } => (*index, change),
        OnTop::StoreAgain(chunks) => panic!("without a place: {chunks:?}"),
    }
}

#[test]
fn equal_content_is_stored_once() {
    let known = index(3, &[pack(1, 5000, &[(1, 1000), (2, 1000)])]);
    let mut work = Work::new(&known);
    let place = known.place(&chunk(1)).unwrap();
    assert_eq!(work.look_up(&known, &chunk(1)), Ok(Have::Yes(place)));
    assert_eq!(work.look_up(&known, &chunk(3)), Ok(Have::No));

    let new = pack(2, 5000, &[(3, 1000)]);
    work.stored(new.clone(), &proof(&new)).unwrap();
    // The second file of the same upload has the chunk too.
    let own = match work.look_up(&known, &chunk(3)).unwrap() {
        Have::Yes(place) => place,
        Have::No => panic!("stored a moment ago"),
    };
    assert_eq!(own.pack, id(2));

    let (index, change) = ready(&mut work, &known, 4);
    assert_eq!(index.at(), Some(entry(4)));
    assert_eq!(index.place(&chunk(3)), Some(own));
    assert_eq!((change.needs, change.freed), (vec![new.name], vec![]));
}

/// Only names of chunks that are stored already: the entry changes no pack, and the index stays the one of the
/// entry before.
#[test]
fn a_copy_of_a_file_needs_no_new_pack() {
    let known = index(3, &[pack(1, 5000, &[(1, 1000)])]);
    let mut work = Work::new(&known);
    work.look_up(&known, &chunk(1)).unwrap();
    let (index, change) = ready(&mut work, &known, 9);
    assert!(change.is_empty());
    assert_eq!(index, known);
}

/// The same text in a space of Anna and Bob, and in one of Anna alone. If the two were joined, Bob could find
/// out that Anna has the text too.
#[test]
fn equal_content_of_two_spaces_is_not_joined() {
    let text = b"The house is sold on Friday.".to_vec();
    let mut shared = Sealer::new(space(7));
    let mut alone = Sealer::new(space(8));
    let (pack_7, pack_8) = (
        shared.pack(1, &[text.clone()]),
        alone.pack(1, &[text.clone()]),
    );
    let (id_7, id_8) = (shared.id(&text), alone.id(&text));
    assert_ne!(id_7, id_8);
    assert_ne!(pack_7.entries()[0].id, pack_8.entries()[0].id);

    let known_7 = index(3, &[pack_7.summary()]);
    let known_8 = ChunkIndex::of_a_new_space(space(8));
    // In her own space Anna has to store the text, although the other one has it.
    let mut work = Work::new(&known_8);
    assert_eq!(work.look_up(&known_8, &id_8), Ok(Have::No));
    // The index of the other space is not even asked, not for the id of there either.
    assert_eq!(work.look_up(&known_7, &id_8), Err(OtherSpace));
    assert_eq!(work.look_up(&known_7, &id_7), Err(OtherSpace));
    // A pack of there does not come into her entry.
    let foreign = Proof {
        space: space(7),
        pack: pack_7.id(),
    };
    let taken = work.stored(pack_7.summary(), &foreign);
    assert_eq!(taken, Err(NotOurs::OtherSpace));
    let on_top = work.on_top_of(&known_7, entry(4));
    assert_eq!(on_top, Err(NotOnTop::OtherSpace));
}

/// Somebody else was faster. The packs are stored, and only the last step is done again.
#[test]
fn after_a_lost_race_the_work_goes_on_top_of_the_other_entry() {
    let known = index(3, &[pack(1, 5000, &[(1, 1000)])]);
    let mut work = Work::new(&known);
    work.look_up(&known, &chunk(1)).unwrap();
    let ours = pack(2, 5000, &[(2, 1000)]);
    work.stored(ours.clone(), &proof(&ours)).unwrap();
    ready(&mut work, &known, 4);

    let theirs = pack(3, 5000, &[(3, 1000)]);
    let mut newest = known.clone();
    let none = BTreeSet::new();
    newest
        .write_entry(entry(4), &[theirs], &none, &none)
        .unwrap();
    let (both, change) = ready(&mut work, &newest, 5);
    for number in [1, 2, 3] {
        assert!(both.place(&chunk(number)).is_some(), "chunk {number}");
    }
    assert_eq!(change.needs, [ours.name]);
}

/// A cleaning has taken out a pack that the new file names, and one that this device has stored itself.
#[test]
fn a_pack_that_was_taken_out_does_not_come_back() {
    let known = index(
        3,
        &[pack(1, 5000, &[(1, 1000)]), pack(9, 5000, &[(9, 1000)])],
    );
    let mut work = Work::new(&known);
    work.look_up(&known, &chunk(1)).unwrap();
    let ours = pack(2, 5000, &[(2, 1000)]);
    work.stored(ours.clone(), &proof(&ours)).unwrap();

    let mut newest = known.clone();
    let out = BTreeSet::from([id(1)]);
    let broken_upload = BTreeSet::from([id(2)]);
    newest
        .write_entry(entry(4), &[], &out, &broken_upload)
        .unwrap();
    let again = BTreeSet::from([chunk(1), chunk(2)]);
    let on_top = work.on_top_of(&newest, entry(5)).unwrap();
    assert_eq!(on_top, OnTop::StoreAgain(again));

    let new = pack(5, 5000, &[(1, 1000), (2, 1000)]);
    work.stored(new.clone(), &proof(&new)).unwrap();
    let (index, change) = ready(&mut work, &newest, 5);
    assert_eq!(change.needs, [new.name]);
    assert_eq!(index.place(&chunk(1)).unwrap().pack, id(5));
    assert_eq!(index.place(&chunk(2)).unwrap().pack, id(5));
}

/// An index keeps only the latest packs that were taken out. When it has forgotten some since the pack was
/// stored, the pack could be one of them. It is stored again then, and that ends.
#[test]
fn a_pack_that_the_index_may_have_forgotten_is_not_used() {
    let known = index(3, &[pack(1, 5000, &[(1, 1000)])]);
    let mut work = Work::new(&known);
    let ours = pack(2, 5000, &[(2, 1000)]);
    work.stored(ours.clone(), &proof(&ours)).unwrap();
    let mut newest = known.written_long_after(entry(900), entry(500));
    let on_top = work.on_top_of(&newest, entry(901)).unwrap();
    assert_eq!(on_top, OnTop::StoreAgain(BTreeSet::from([chunk(2)])));

    let again = pack(3, 5000, &[(2, 1000)]);
    work.stored(again.clone(), &proof(&again)).unwrap();
    let (index, _) = ready(&mut work, &newest, 901);
    assert_eq!(index.place(&chunk(2)).unwrap().pack, id(3));

    // What was forgotten before the work began does not matter.
    newest = known.written_long_after(entry(900), entry(3));
    let mut work = Work::new(&known);
    work.stored(ours.clone(), &proof(&ours)).unwrap();
    ready(&mut work, &newest, 901);
}

#[test]
fn a_pack_goes_in_only_for_a_chunk_that_a_file_needs() {
    let known = index(3, &[pack(1, 5000, &[(1, 1000)])]);
    let mut work = Work::new(&known);
    let ours = pack(2, 5000, &[(2, 1000)]);
    work.stored(ours.clone(), &proof(&ours)).unwrap();
    // The person removes the file before it is sent.
    work.not_needed(&chunk(2));
    let (_, change) = ready(&mut work, &known, 4);
    assert!(change.is_empty());
}

#[test]
fn a_proof_for_another_pack_and_an_old_number_are_refused() {
    let known = index(3, &[pack(1, 5000, &[(1, 1000)])]);
    let mut work = Work::new(&known);
    let (ours, other) = (pack(2, 5000, &[(2, 1000)]), pack(3, 5000, &[(3, 1000)]));
    let taken = work.stored(ours, &proof(&other));
    assert_eq!(taken, Err(NotOurs::OtherPack));
    let on_top = work.on_top_of(&known, entry(3));
    assert_eq!(on_top, Err(NotOnTop::OtherEntry));
}
