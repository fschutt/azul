//! The fields of signed things that say something about each other: receipts, maps, and rows of the tree over an account.

use azlin_cbor::{IntMapBuilder, Value};
use azlin_merkle::{
    verify_inclusion, Hash, InclusionProof, LeafIndex, MemStore, Tree, TreeAlg, TreeSize,
};
use azlin_seams::Hash48;
use azlin_wire::{
    bad::Bad,
    body::Body,
    head::{Header, Worth},
    ids::{MapEpoch, MapHash, MapMark, NodeId},
    refuse::MapStale,
    values::{List, Setting, ShardPlace, TeamStateRow, TreePlace, TreeRows},
    verbs::*,
};

use crate::samples::{list, map, papers, team, upload};

// ---- receipts ----

/// The receipt of the server with this id for these parts.
fn receipt(server: u8, parts: &[u64]) -> PackReceipt {
    let sample = papers::receipt();
    let places = parts
        .iter()
        .map(|place| ShardPlace::new(*place).unwrap())
        .collect();
    PackReceipt {
        text: ReceiptText {
            node: NodeId::from_bytes([server; 48]),
            parts: list(places),
            ..sample.text
        },
        ..sample
    }
}

fn read(receipts: Vec<PackReceipt>) -> Result<(), Bad> {
    let bytes = PackReceipts {
        receipts: list(receipts),
    }
    .encode()
    .unwrap();
    PackReceipts::read(&bytes).map(|_| ())
}

/// While a server is being emptied, a part lies there and already on another one, and both say so.
#[test]
fn two_receipts_for_one_piece_from_different_servers_are_taken() {
    assert_eq!(read(vec![receipt(1, &[0, 5]), receipt(2, &[0])]), Ok(()));
}

#[test]
fn the_same_piece_twice_from_one_server_is_refused() {
    let receipts = Err(Bad::NotAllowed { field: "receipts" });
    let parts = Err(Bad::NotAllowed { field: "parts" });
    assert_eq!(read(vec![receipt(1, &[0]), receipt(1, &[0])]), receipts);
    assert_eq!(read(vec![receipt(1, &[0]), receipt(1, &[1])]), receipts);
    assert_eq!(read(vec![receipt(2, &[0]), receipt(1, &[1])]), receipts);
    assert_eq!(read(vec![receipt(1, &[0, 0])]), parts);
    assert_eq!(read(vec![receipt(1, &[5, 0])]), parts);
}

/// The same for the servers that `object_locate` names.
#[test]
fn a_shard_stands_once_with_each_server() {
    let at = |place, server| ShardAt {
        place: ShardPlace::new(place).unwrap(),
        node: NodeId::from_bytes([server; 48]),
    };
    let check = |shards| {
        Stripe {
            id: azlin_wire::ids::StripeId::from_bytes(*upload().as_bytes()),
            length: azlin_wire::values::StripeLength::new(300).unwrap(),
            hash: azlin_wire::ids::ShardHash::from_bytes([7; 32]),
            shards: list(shards),
        }
        .check()
    };
    let wrong = Err(Bad::NotAllowed { field: "shards" });
    assert_eq!(check(vec![at(0, 1), at(0, 2), at(1, 1)]), Ok(()));
    assert_eq!(check(vec![at(0, 1), at(0, 1)]), wrong);
    assert_eq!(check(vec![at(1, 1), at(0, 2)]), wrong);
}

// ---- which map ----

/// Two maps can have one number, so the number alone says nothing, and the hash of no map says nothing either.
#[test]
fn a_map_mark_with_the_hash_of_no_map_is_refused() {
    let mark = |hash: [u8; 48]| {
        let entries = IntMapBuilder::new()
            .put(1, Value::Uint(25))
            .put(2, Value::Bytes(hash.to_vec()));
        MapMark::from_value(&entries.build().unwrap(), "map")
    };
    assert_eq!(mark([0; 48]), Err(Bad::NotAllowed { field: "hash" }));
    assert_eq!(mark([0x21; 48]), Ok(map(25)));
    let number = MapEpoch::new(25).unwrap();
    assert!(MapMark::new(number, MapHash::from_bytes([0; 48])).is_err());
}

#[test]
fn a_message_with_the_number_of_a_map_alone_is_refused() {
    let with = |map: Value| {
        let entries = IntMapBuilder::new().put(1, map);
        let limits = azlin_cbor::Limits {
            max_input: 1024,
            max_depth: 4,
            max_items: 16,
            max_total_items: 16,
            max_text: 1024,
        };
        MapStale::decode(&azlin_cbor::encode(&entries.build().unwrap(), &limits).unwrap())
    };
    assert_eq!(with(map(25).to_value()), Ok(MapStale { map: map(25) }));
    assert_eq!(with(Value::Uint(25)), Err(Bad::OtherKind { field: "map" }));
    let number = IntMapBuilder::new().put(1, Value::Uint(25));
    assert_eq!(
        with(number.build().unwrap()),
        Err(Bad::Missing { field: "hash" })
    );
}

// ---- the tree over an account ----

/// The rows of a tree, each with its own way to the root, and the root.
fn tree(rows: u64) -> (Vec<ProvenRow>, Hash) {
    let text = |place: u64| format!("row {place}").into_bytes();
    let mut tree = Tree::with_alg(TreeAlg::Sha384, MemStore::new()).unwrap();
    for place in 0..rows {
        tree.append(&text(place)).unwrap();
    }
    let proven = (0..rows)
        .map(|place| {
            let proof = tree
                .inclusion_proof(LeafIndex(place), TreeSize(rows))
                .unwrap();
            let path = proof
                .path
                .iter()
                .map(|hash| Hash48::from_bytes(hash.as_bytes().try_into().unwrap()))
                .collect();
            ProvenRow {
                row: TeamStateRow::new(text(place)).unwrap(),
                place: TreePlace::new(place).unwrap(),
                path: list(path),
            }
        })
        .collect();
    (proven, tree.root().unwrap())
}

/// What a device computes: whether the row stands in the tree with this root, when the tree has so many rows.
fn stands(row: &ProvenRow, rows: u64, root: &Hash) -> bool {
    let path = row
        .path
        .as_slice()
        .iter()
        .map(|hash| Hash::new(TreeAlg::Sha384, hash.as_bytes()).unwrap())
        .collect();
    let proof = InclusionProof {
        index: LeafIndex(row.place.get()),
        size: TreeSize(rows),
        path,
    };
    let leaf = TreeAlg::Sha384.leaf_hash(row.row.as_bytes());
    verify_inclusion(&leaf, &proof, root).is_ok()
}

/// "Carl does not belong to this account" is proven with two rows that stand side by side. The number of the rows in the answer is not signed, so a server
/// could say another one, and the ways to the root would have other sides. It gains nothing: with every number that a server can say, only true
/// neighbours, the true first row and the true last one pass.
///
/// For each tree with up to 25 rows, each row with its true way is put at each place under each number up to 33. No other way to the root is known to
/// anybody, because it would be two texts with one hash.
#[test]
fn a_wrong_size_never_makes_two_rows_neighbours() {
    let mut passed_with_a_wrong_size = 0;
    for rows in 1..=25_u64 {
        let (proven, root) = tree(rows);
        for said in 1..=33_u64 {
            let mut taken: Vec<(u64, ProvenRow)> = Vec::new();
            for place in 0..said {
                for (true_place, row) in (0..).zip(&proven) {
                    let row = ProvenRow {
                        place: TreePlace::new(place).unwrap(),
                        ..row.clone()
                    };
                    if stands(&row, said, &root) {
                        taken.push((true_place, row));
                    }
                }
            }
            if said != rows {
                passed_with_a_wrong_size += taken.len();
            }
            let check = |before: Option<&ProvenRow>, after: Option<&ProvenRow>| {
                let setting = |row: Option<&ProvenRow>| match row {
                    Some(row) => Setting::Is(row.clone()),
                    None => Setting::Unset,
                };
                MemberProof {
                    entries: list(vec![]),
                    size: TreeRows::new(said).unwrap(),
                    rows: list(vec![]),
                    neighbours: Setting::Is(Neighbours {
                        before: setting(before),
                        after: setting(after),
                    }),
                }
                .check()
                .is_ok()
            };
            for (one, row) in &taken {
                let said_so = format!("{rows} rows, {said} said, row {one}");
                assert!(!check(None, Some(row)) || *one == 0, "{said_so}: first");
                assert!(
                    !check(Some(row), None) || *one == rows - 1,
                    "{said_so}: last"
                );
                for (next, after) in &taken {
                    assert!(
                        !check(Some(row), Some(after)) || *next == one + 1,
                        "{said_so}: beside {next}"
                    );
                }
            }
            if said == rows {
                assert_eq!(taken.len() as u64, rows, "the true number shows every row");
            }
        }
    }
    // Otherwise the test would have looked at the true number only.
    assert!(passed_with_a_wrong_size > 0);
}

#[test]
fn a_proof_shows_a_row_or_two_neighbours() {
    let (proven, _) = tree(5);
    let proof = |rows: &[usize], neighbours| {
        MemberProof {
            entries: list(vec![]),
            size: TreeRows::new(5).unwrap(),
            rows: list(rows.iter().map(|at| proven[*at].clone()).collect()),
            neighbours,
        }
        .check()
    };
    let beside = |before: Option<usize>, after: Option<usize>| {
        let row = |at: Option<usize>| match at {
            Some(at) => Setting::Is(proven[at].clone()),
            None => Setting::Unset,
        };
        Setting::Is(Neighbours {
            before: row(before),
            after: row(after),
        })
    };
    assert_eq!(proof(&[1, 3], Setting::Unset), Ok(()));
    assert_eq!(
        proof(&[], Setting::Unset),
        Err(Bad::Missing { field: "rows" })
    );
    let wrong = Err(Bad::NotAllowed { field: "rows" });
    assert_eq!(proof(&[3, 1], Setting::Unset), wrong);
    assert_eq!(proof(&[1, 1], Setting::Unset), wrong);

    for (before, after) in [(None, Some(0)), (Some(1), Some(2)), (Some(4), None)] {
        assert_eq!(proof(&[], beside(before, after)), Ok(()));
    }
    let wrong = Err(Bad::NotAllowed {
        field: "neighbours",
    });
    for (before, after) in [
        (None, None),
        (None, Some(1)),
        (Some(1), Some(3)),
        (Some(2), Some(1)),
        (Some(3), None),
    ] {
        assert_eq!(
            proof(&[], beside(before, after)),
            wrong,
            "{before:?}, {after:?}"
        );
    }
    // The sample in `golden.txt` is such an answer too.
    assert_eq!(team::there().check(), Ok(()));
}

/// A device that is told that it is out erases nothing without the entry that says so.
#[test]
fn the_proof_that_a_right_has_ended_has_an_entry() {
    let good = papers::right_proof();
    assert_eq!(good.check(), Ok(()));
    let none = RightProof {
        team: List::new(vec![]).unwrap(),
        space: List::new(vec![]).unwrap(),
        ..good.clone()
    };
    assert_eq!(none.check(), Err(Bad::Missing { field: "team" }));
    let without_a_head = RightProof {
        space_head: Setting::Unset,
        ..good.clone()
    };
    assert_eq!(
        without_a_head.check(),
        Err(Bad::Missing {
            field: "space_head"
        })
    );
    let entry = good.team.as_slice()[0].clone();
    let too_many = RightProof {
        team: list(vec![entry; 32]),
        ..good
    };
    assert_eq!(too_many.check(), Err(Bad::OverLimit { field: "team" }));
}
