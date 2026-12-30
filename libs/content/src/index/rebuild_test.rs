use std::collections::BTreeSet;

use super::{
    rebuild,
    samples_test::{chunk, entry, id, index, live, pack, seal_key, space, Sealer},
    summary_of, ChunkIndex, NotAdded, PackIs, WhyLeftOut,
};
use crate::{ids::ChunkId, pack::PackError, prune::LiveChunks};

#[test]
fn an_index_made_again_from_the_packs_is_the_same() {
    let mut sealer = Sealer::new(space(7));
    let content: Vec<Vec<u8>> = (0..12u8).map(|n| vec![n; 900 + usize::from(n)]).collect();
    let packs: Vec<_> = content.chunks(4).map(|some| sealer.pack(2, some)).collect();
    let summaries: Vec<_> = packs.iter().map(|pack| pack.summary()).collect();
    let known = index(5, &summaries);

    let key = seal_key(2);
    let found = || {
        packs.iter().map(|pack| {
            let summary = summary_of(pack.bytes(), &space(7), &key);
            (pack.id(), summary)
        })
    };
    let needed: Vec<ChunkId> = content.iter().map(|content| sealer.id(content)).collect();
    let needed = LiveChunks::made_of(space(7), entry(5), needed);
    let again = rebuild(space(7), found(), Some(&known));
    assert!(again.left_out.is_empty());
    assert_eq!(again.index(&needed), Ok(known.clone()));

    // One pack is missing in the list of the storage. The index is not given out, and the chunks are named.
    let short = rebuild(space(7), found().skip(1), None);
    let missing: BTreeSet<ChunkId> = summaries[0].entries.iter().map(|line| line.id).collect();
    assert_eq!(short.index(&needed), Err(missing));
}

#[test]
fn a_damaged_pack_and_one_of_another_key_are_left_out() {
    let mut sealer = Sealer::new(space(7));
    let pack = sealer.pack(2, &[vec![1; 900]]);
    let mut damaged = pack.bytes().to_vec();
    damaged[100] ^= 1;
    let bad: [(&[u8], _, u32); 5] = [
        (damaged.as_slice(), space(7), 2),
        (pack.bytes(), space(8), 2),
        (pack.bytes(), space(7), 3),
        (&pack.bytes()[..pack.bytes().len() - 1], space(7), 2),
        (&[], space(7), 2),
    ];
    for (bytes, space_id, epoch) in bad {
        let summary = summary_of(bytes, &space_id, &seal_key(epoch));
        let why = summary.clone().unwrap_err();
        let again = rebuild(space(7), [(pack.id(), summary)], None);
        assert_eq!(again.left_out, [(pack.id(), WhyLeftOut::NotRead(why))]);
        assert_eq!(
            again.index(&live(5, [])),
            Ok(ChunkIndex::of_a_new_space(space(7)))
        );
    }
}

/// The newest index is lost, and the storage still has a pack that was taken out years ago. It does not come back
/// into use.
#[test]
fn a_pack_that_was_taken_out_stays_out() {
    let packs = [1, 2, 3].map(|number| pack(number, 5000, &[(number, 1000)]));
    let mut old = index(5, &packs);
    let none = BTreeSet::new();
    let (out, gone) = (BTreeSet::from([id(1), id(2)]), BTreeSet::from([id(2)]));
    old.write_entry(entry(6), &[], &out, &none).unwrap();
    old.write_entry(entry(7), &[], &none, &gone).unwrap();
    let found = packs.map(|pack| (pack.id, Ok(pack)));
    let again = rebuild(space(7), found, Some(&old));
    let left_out = [(id(2), WhyLeftOut::NotAdded(NotAdded::WasTakenOut))];
    assert_eq!(again.left_out, left_out);
    let again = again.index(&live(7, [chunk(3)])).unwrap();
    assert!(matches!(again.pack(&id(1)), PackIs::Retired { at, .. } if at == entry(6)));
    assert!(matches!(again.pack(&id(3)), PackIs::Live(_)));
}

#[test]
fn a_pack_under_the_id_of_another_one_is_left_out() {
    let found = [
        (id(1), Ok(pack(2, 5000, &[(2, 1000)]))),
        (id(3), Err(PackError::Auth)),
    ];
    let again = rebuild(space(7), found, None);
    let left_out = [
        (id(1), WhyLeftOut::NotAdded(NotAdded::OtherName)),
        (id(3), WhyLeftOut::NotRead(PackError::Auth)),
    ];
    assert_eq!(again.left_out, left_out);
}
