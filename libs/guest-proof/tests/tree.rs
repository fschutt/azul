//! The tree over a team, with real trees of different sizes.

use azlin_guest_proof::testkit::group;
use azlin_seams::{ChainSeq, Hash48};
use azlin_teamlog::rows::{is_none, open, GroupRow, NoRow, Row, RowId, RowWay, Shown, TeamRows};
use azlin_teamlog::GroupKind;

fn tree(size: u8) -> TeamRows {
    let rows = (0..size).map(|n| {
        Row::Group(GroupRow {
            id: group(n),
            parent: None,
            kind: GroupKind::Department,
            ends: None,
            changed: ChainSeq::MIN,
        })
    });
    TeamRows::of(rows).expect("a tree")
}

/// Every row, in the order of the tree.
fn ways(tree: &TeamRows, size: u8) -> Vec<(RowId, RowWay)> {
    let mut ways: Vec<(RowId, RowWay)> = (0..size)
        .map(|n| {
            let id = RowId::Group(group(n));
            match tree.show(&id).expect("a tree") {
                Shown::There(way) => (id, way),
                Shown::NotThere { .. } => panic!("group {n} is there"),
            }
        })
        .collect();
    ways.sort_by_key(|(_, way)| way.place);
    ways
}

/// The number of rows is not signed. A storage writes another one into its answer, and other places, to make
/// neighbours out of two rows with somebody between them. It never works, whatever it writes.
#[test]
fn a_wrong_size_never_makes_two_rows_neighbours() {
    for size in [2, 3, 5, 6, 7, 8, 9] {
        let tree = tree(size);
        let (root, ways) = (tree.root(), ways(&tree, size));
        for (hidden, (id, _)) in ways.iter().enumerate() {
            let befores = std::iter::once(None).chain(ways[..hidden].iter().map(Some));
            for before in befores {
                let afters = std::iter::once(None).chain(ways[hidden + 1..].iter().map(Some));
                for after in afters {
                    tries_every_place(before, after, id, &root);
                }
            }
        }
    }
}

fn tries_every_place(
    before: Option<&(RowId, RowWay)>,
    after: Option<&(RowId, RowWay)>,
    id: &RowId,
    root: &Hash48,
) {
    let at = |row: Option<&(RowId, RowWay)>, place: u64| {
        row.map(|(_, way)| RowWay {
            place,
            ..way.clone()
        })
    };
    for claimed in 0..=18u64 {
        for place in 0..=claimed {
            let before = at(before, place);
            // The first row has none before it.
            let next = if before.is_some() { place + 1 } else { place };
            let after = at(after, next);
            let shown = is_none(id, before.as_ref(), after.as_ref(), claimed, root);
            assert!(
                shown.is_err(),
                "{id:?} is there, and {claimed} rows hide it"
            );
        }
    }
}

/// What the tree itself shows about a row that is not there holds, at both ends and in the middle.
#[test]
fn two_neighbours_show_that_there_is_none_between_them() {
    for size in 1..=9 {
        let tree = tree(size);
        for n in 100..140 {
            let id = RowId::Group(group(n));
            let Shown::NotThere { before, after } = tree.show(&id).expect("a tree") else {
                panic!("group {n} is not there");
            };
            let (before, after) = (before.as_ref(), after.as_ref());
            let shown = is_none(&id, before, after, tree.size(), &tree.root());
            assert_eq!(shown, Ok(()), "{size} rows, group {n}");
            // They came closed, so they do not say who they are.
            let closed = before.or(after).expect("one of them");
            let opened = open(closed, tree.size(), &tree.root());
            assert_eq!(opened, Err(NoRow::Closed));
        }
    }
}

/// A row leads to the root of its own tree, and one byte more or less leads to none.
#[test]
fn a_row_is_what_was_signed() {
    let (seven, eight) = (tree(7), tree(8));
    let id = RowId::Group(group(3));
    let Shown::There(way) = seven.show(&id).expect("a tree") else {
        panic!("group 3 is there");
    };
    let opened = open(&way, seven.size(), &seven.root()).expect("it is in the tree");
    assert_eq!(opened.id(), id);
    let of_another = open(&way, eight.size(), &eight.root());
    assert!(matches!(of_another, Err(NoRow::Way(_))), "{of_another:?}");
    for at in 0..way.row.len() {
        let mut changed = way.clone();
        changed.row[at] ^= 1;
        assert!(open(&changed, seven.size(), &seven.root()).is_err());
    }
}
