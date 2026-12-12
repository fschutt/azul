use super::*;

const SUITE: Suite = Suite::V1;

fn leaves(n: usize) -> Vec<[u8; 32]> {
    (0..n).map(|k| SUITE.leaf(&[k as u8; 4])).collect()
}

#[test]
fn a_tree_of_no_blocks_has_the_hash_of_nothing_as_its_root() {
    let tree = levels(SUITE, Vec::new());
    assert!(tree.is_empty());
    assert_eq!(root(SUITE, &tree), SUITE.digest(&[]));
    assert!(to_bytes(&tree).is_empty());
    assert_eq!(stored_hashes(0), 0);
}

#[test]
fn a_tree_of_one_block_is_its_leaf() {
    let tree = levels(SUITE, leaves(1));
    assert_eq!(tree.len(), 1);
    assert_eq!(root(SUITE, &tree), leaves(1)[0]);
    assert_eq!(stored_hashes(1), 1);
}

#[test]
fn two_three_and_five_leaves_follow_the_rule_of_the_odd_node() {
    let l = leaves(5);
    let n01 = SUITE.node(&l[0], &l[1]);
    let n23 = SUITE.node(&l[2], &l[3]);
    let n0123 = SUITE.node(&n01, &n23);
    let two = levels(SUITE, l[..2].to_vec());
    assert_eq!(root(SUITE, &two), n01);
    let three = levels(SUITE, l[..3].to_vec());
    // the odd leaf moves up unchanged and is paired at the next level
    assert_eq!(three[1], vec![n01, l[2]]);
    assert_eq!(root(SUITE, &three), SUITE.node(&n01, &l[2]));
    let five = levels(SUITE, l.clone());
    assert_eq!(five[1], vec![n01, n23, l[4]]);
    assert_eq!(five[2], vec![n0123, l[4]]);
    assert_eq!(root(SUITE, &five), SUITE.node(&n0123, &l[4]));
}

#[test]
fn the_stored_bytes_are_every_level_with_the_leaves_first() {
    let l = leaves(3);
    let tree = levels(SUITE, l.clone());
    let bytes = to_bytes(&tree);
    assert_eq!(bytes.len(), 32 * 6);
    assert_eq!(&bytes[..32], &l[0]);
    assert_eq!(&bytes[64..96], &l[2]);
    assert_eq!(&bytes[bytes.len() - 32..], &root(SUITE, &tree));
    assert_eq!(stored_hashes(3), 6);
}

#[test]
fn the_count_of_stored_hashes_matches_the_tree_for_many_sizes() {
    for n in [1usize, 2, 3, 4, 5, 7, 8, 9, 16, 17, 100, 1000] {
        let tree = levels(SUITE, leaves(n));
        let count: usize = tree.iter().map(Vec::len).sum();
        assert_eq!(stored_hashes(n as u64), count as u64, "{n} leaves");
    }
}

#[test]
fn a_changed_leaf_changes_the_root_and_a_leaf_is_no_node() {
    let mut l = leaves(8);
    let before = root(SUITE, &levels(SUITE, l.clone()));
    l[5] = SUITE.leaf(b"another block");
    assert_ne!(root(SUITE, &levels(SUITE, l)), before);
    // the prefixes keep a leaf from passing for a node over two leaves
    let (a, b) = (SUITE.leaf(b"a"), SUITE.leaf(b"b"));
    let mut both = a.to_vec();
    both.extend_from_slice(&b);
    assert_ne!(SUITE.leaf(&both), SUITE.node(&a, &b));
}
