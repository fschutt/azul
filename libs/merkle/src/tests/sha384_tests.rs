//! A1-A8: the tree algorithms (CRYPTO-38). Algorithm 1 is SHA-256 (RFC 9162) and algorithm 2 is SHA-384 with
//! the same prefixes. The roots and proofs of algorithm 2 are pinned by the vectors of `sha384_vectors`, which
//! an independent implementation made, and every size and every proof is checked against the model of
//! `reference` (widened to the algorithm). The vectors of algorithm 1 stay in `hash_tests` and are not edited.

use super::sha384_vectors::{
    CT_CONSISTENCY, CT_INCLUSION, CT_ROOTS, EMPTY_LEAF, EMPTY_ROOT, RELEASE_CONSISTENCY,
    RELEASE_INCLUSION, RELEASE_ROOTS,
};
use super::{datas, flip, hex384, hex_bytes, li, tree_of, ts};
use crate::reference::SHA384;
use crate::{
    empty_root, leaf_hash, node_hash, verify_consistency, verify_inclusion, ConsistencyProof, Hash,
    HashLengthError, InclusionProof, LeafIndex, LeafStore, MemStore, ProofError, StoreError, Tree,
    TreeAlg, TreeError, TreeSize, UnknownTreeAlg, MAX_HASH_LEN, MAX_LEAVES, MAX_PROOF_HASHES,
    TREE_ALGS,
};

/// The eight leaves of the Certificate Transparency reference tests.
static CT_LEAVES: [&str; 8] = [
    "",
    "00",
    "10",
    "2021",
    "3031",
    "40414243",
    "5051525354555657",
    "606162636465666768696a6b6c6d6e6f",
];

fn ct_data() -> Vec<Vec<u8>> {
    CT_LEAVES.iter().map(|leaf| hex_bytes(leaf)).collect()
}

/// A tree of algorithm 2 grown one `append` at a time.
fn tree384(d: &[Vec<u8>]) -> Tree<MemStore> {
    let mut tree = Tree::with_alg(TreeAlg::Sha384, MemStore::new()).unwrap();
    for entry in d {
        tree.append(entry).unwrap();
    }
    tree
}

#[test]
fn a1_the_tree_algorithms_are_numbered_and_an_unknown_id_is_refused() {
    assert_eq!(TreeAlg::Sha256.id(), 1);
    assert_eq!(TreeAlg::Sha384.id(), 2);
    assert_eq!(TreeAlg::from_id(1), Ok(TreeAlg::Sha256));
    assert_eq!(TreeAlg::from_id(2), Ok(TreeAlg::Sha384));
    for id in [
        0u64,
        3,
        4,
        7,
        127,
        128,
        255,
        256,
        257,
        u64::from(u32::MAX),
        u64::MAX,
    ] {
        assert_eq!(TreeAlg::from_id(id), Err(UnknownTreeAlg(id)), "id {id}");
    }
    // the table has every algorithm once, in the order of the ids, and the ids round-trip
    for (position, alg) in TREE_ALGS.iter().enumerate() {
        assert_eq!(usize::from(alg.id()), position + 1);
        assert_eq!(TreeAlg::from_id(u64::from(alg.id())), Ok(*alg));
    }
    assert_eq!(TreeAlg::NEW_LOGS, TreeAlg::Sha384);
    // the widths and the names; the widths are all different, which `Hash::from_slice` relies on
    assert_eq!(TreeAlg::Sha256.hash_len(), 32);
    assert_eq!(TreeAlg::Sha384.hash_len(), 48);
    assert_eq!(MAX_HASH_LEN, 48);
    assert_eq!(
        TREE_ALGS.iter().map(|alg| alg.hash_len()).max(),
        Some(MAX_HASH_LEN)
    );
    for (i, a) in TREE_ALGS.iter().enumerate() {
        for b in TREE_ALGS.iter().skip(i + 1) {
            assert_ne!(a.hash_len(), b.hash_len());
            assert_ne!(a.name(), b.name());
        }
    }
    // the messages say the number
    assert_eq!(
        UnknownTreeAlg(9).to_string(),
        "the tree algorithm 9 is not known to this build"
    );
    assert_eq!(TreeAlg::Sha384.to_string(), "SHA-384 (tree algorithm 2)");
}

#[test]
fn a2_a_hash_has_the_width_of_its_algorithm_and_no_other_bytes_are_a_hash() {
    for alg in TREE_ALGS.iter().copied() {
        for got in 0..=64usize {
            let bytes = vec![0x5a; got];
            let made = Hash::new(alg, &bytes);
            if got == alg.hash_len() {
                let hash = made.unwrap();
                assert_eq!(hash.as_bytes(), &bytes[..]);
                assert_eq!(hash.alg(), alg);
            } else {
                assert_eq!(
                    made,
                    Err(HashLengthError {
                        alg: Some(alg),
                        got
                    }),
                    "{alg} with {got} bytes"
                );
            }
        }
    }
    // the width alone names the algorithm only through `from_slice`
    for got in 0..=64usize {
        let bytes = vec![0x5a; got];
        match got {
            32 => assert_eq!(Hash::from_slice(&bytes).unwrap().alg(), TreeAlg::Sha256),
            48 => assert_eq!(Hash::from_slice(&bytes).unwrap().alg(), TreeAlg::Sha384),
            _ => assert_eq!(
                Hash::from_slice(&bytes),
                Err(HashLengthError { alg: None, got }),
                "{got} bytes"
            ),
        }
    }
    assert_eq!(
        HashLengthError {
            alg: Some(TreeAlg::Sha384),
            got: 47
        }
        .to_string(),
        "a SHA-384 tree hash has 48 bytes, not 47"
    );
    assert_eq!(
        HashLengthError { alg: None, got: 40 }.to_string(),
        "no tree algorithm has a hash of 40 bytes"
    );
    // a hash of one algorithm is never equal to a hash of another, also with the same bytes at the front
    assert_ne!(Hash::from([0u8; 32]), Hash::from([0u8; 48]));
    assert_eq!(
        Hash::from([1u8; 32]),
        Hash::new(TreeAlg::Sha256, &[1u8; 32]).unwrap()
    );
    assert_eq!(Hash::from([1u8; 48]), Hash::from_slice(&[1u8; 48]).unwrap());
    // the printed form is the hex of the whole width
    assert_eq!(format!("{}", Hash::from([0xab; 48])), "ab".repeat(48));
    assert_eq!(format!("{:?}", Hash::from([0x01; 48])), "01".repeat(48));
    assert_eq!(format!("{}", Hash::from([0; 32])).len(), 64);
}

#[test]
fn a3_the_sha384_roots_are_the_known_answers() {
    let alg = TreeAlg::Sha384;
    assert_eq!(alg.empty_root(), hex384(EMPTY_ROOT));
    assert_eq!(alg.leaf_hash(b""), hex384(EMPTY_LEAF));
    assert_eq!(SHA384.empty(), hex384(EMPTY_ROOT));
    assert_eq!(SHA384.leaf(b""), hex384(EMPTY_LEAF));
    assert_ne!(alg.empty_root(), empty_root());
    assert_eq!(alg.empty_root().as_bytes().len(), 48);
    // the tree of no leaf
    let empty = Tree::with_alg(alg, MemStore::new()).unwrap();
    assert_eq!(empty.alg(), alg);
    assert_eq!(empty.root().unwrap(), hex384(EMPTY_ROOT));
    assert_eq!(empty.root_at(TreeSize(0)).unwrap(), hex384(EMPTY_ROOT));
    // the first one to eight leaves of the CT reference tests
    let data = ct_data();
    let mut tree = Tree::with_alg(alg, MemStore::new()).unwrap();
    for (n, expected) in CT_ROOTS.iter().enumerate() {
        tree.append(&data[n]).unwrap();
        let size = n + 1;
        assert_eq!(
            tree.root().unwrap(),
            hex384(expected),
            "root of the first {size} leaves"
        );
        assert_eq!(
            SHA384.mth(&data[..size]),
            hex384(expected),
            "model, first {size} leaves"
        );
    }
    for (n, expected) in CT_ROOTS.iter().enumerate() {
        assert_eq!(tree.root_at(ts(n + 1)).unwrap(), hex384(expected));
    }
    // a tree rebuilt over the same leaf hashes has the same roots
    let hashes: Vec<Hash> = data.iter().map(|leaf| alg.leaf_hash(leaf)).collect();
    let rebuilt = Tree::with_alg(alg, MemStore::from_leaves(hashes)).unwrap();
    assert_eq!(rebuilt.root().unwrap(), hex384(CT_ROOTS[7]));
    // a tree of one leaf has the hash of that leaf as its root
    assert_eq!(tree384(&data[..1]).root().unwrap(), alg.leaf_hash(&data[0]));
    // seven leaves and a hundred leaves
    for &(n, expected) in RELEASE_ROOTS.iter() {
        let d = datas(n);
        assert_eq!(tree384(&d).root().unwrap(), hex384(expected), "{n} leaves");
        assert_eq!(SHA384.mth(&d), hex384(expected), "model, {n} leaves");
    }
}

/// Checks the inclusion vectors over `data` against the tree, the model and the verifier.
fn check_inclusion(tree: &Tree<MemStore>, data: &[Vec<u8>], vectors: &[(usize, usize, &[&str])]) {
    let alg = tree.alg();
    for &(index, size, path) in vectors {
        let proof = tree.inclusion_proof(li(index), ts(size)).unwrap();
        let expected: Vec<Hash> = path.iter().map(|h| hex384(h)).collect();
        assert_eq!(proof.path, expected, "inclusion proof of {index} in {size}");
        assert_eq!(SHA384.path(index, &data[..size]), expected, "model");
        let root = tree.root_at(ts(size)).unwrap();
        assert_eq!(
            verify_inclusion(&alg.leaf_hash(&data[index]), &proof, &root),
            Ok(())
        );
    }
}

/// Checks the consistency vectors over `data` against the tree, the model and the verifier.
fn check_consistency(tree: &Tree<MemStore>, data: &[Vec<u8>], vectors: &[(usize, usize, &[&str])]) {
    for &(old, new, path) in vectors {
        let proof = tree.consistency_proof(ts(old), ts(new)).unwrap();
        let expected: Vec<Hash> = path.iter().map(|h| hex384(h)).collect();
        assert_eq!(
            proof.path, expected,
            "consistency proof from {old} to {new}"
        );
        assert_eq!(SHA384.proof(old, &data[..new]), expected, "model");
        let (old_root, new_root) = (
            tree.root_at(ts(old)).unwrap(),
            tree.root_at(ts(new)).unwrap(),
        );
        assert_eq!(verify_consistency(&proof, &old_root, &new_root), Ok(()));
    }
}

#[test]
fn a4_the_sha384_proofs_are_the_known_answers() {
    let data = ct_data();
    let tree = tree384(&data);
    check_inclusion(&tree, &data, &CT_INCLUSION);
    check_consistency(&tree, &data, &CT_CONSISTENCY);
    let d = datas(100);
    let tree = tree384(&d);
    check_inclusion(&tree, &d, &RELEASE_INCLUSION);
    check_consistency(&tree, &d, &RELEASE_CONSISTENCY);
}

#[test]
fn a5_the_sha384_tree_agrees_with_the_model_on_every_size_and_every_proof() {
    let alg = TreeAlg::Sha384;
    let d = datas(40);
    let tree = tree384(&d);
    let roots: Vec<Hash> = (0..=40).map(|m| SHA384.mth(&d[..m])).collect();
    for m in 0..=40 {
        assert_eq!(tree.root_at(ts(m)).unwrap(), roots[m], "root of {m}");
    }
    for n in 1..=34 {
        for i in 0..n {
            let leaf = alg.leaf_hash(&d[i]);
            let proof = tree.inclusion_proof(li(i), ts(n)).unwrap();
            assert_eq!(proof.path, SHA384.path(i, &d[..n]), "path {i} of {n}");
            assert_eq!(
                verify_inclusion(&leaf, &proof, &roots[n]),
                Ok(()),
                "inclusion {i} of {n}"
            );
            assert!(SHA384.inclusion_holds(i, n, leaf, &proof.path, roots[n]));
        }
    }
    for n in 0..=24 {
        for m in 0..=n {
            let proof = tree.consistency_proof(ts(m), ts(n)).unwrap();
            assert_eq!(proof.path, SHA384.proof(m, &d[..n]), "proof {m} to {n}");
            assert_eq!(
                verify_consistency(&proof, &roots[m], &roots[n]),
                Ok(()),
                "consistency {m} to {n}"
            );
            assert!(SHA384.consistency_holds(m, n, &proof.path, roots[m], roots[n]));
        }
    }
    // no root of this tree is a root of the tree of algorithm 1, at any size
    let other = tree_of(&d);
    for m in 0..=40 {
        assert_ne!(tree.root_at(ts(m)).unwrap(), other.root_at(ts(m)).unwrap());
    }
}

#[test]
fn a6_a_changed_bit_of_a_sha384_proof_or_root_is_refused() {
    let alg = TreeAlg::Sha384;
    let d = datas(13);
    let tree = tree384(&d);
    let root = tree.root().unwrap();
    let leaf = alg.leaf_hash(&d[6]);
    let proof = tree.inclusion_proof(li(6), tree.size()).unwrap();
    assert_eq!(verify_inclusion(&leaf, &proof, &root), Ok(()));
    let consistency = tree.consistency_proof(ts(5), ts(13)).unwrap();
    let old_root = tree.root_at(ts(5)).unwrap();
    assert_eq!(verify_consistency(&consistency, &old_root, &root), Ok(()));
    for bit in 0..384 {
        let bad = Err(ProofError::RootMismatch);
        assert_eq!(verify_inclusion(&flip(&leaf, bit), &proof, &root), bad);
        assert_eq!(verify_inclusion(&leaf, &proof, &flip(&root, bit)), bad);
        for k in 0..proof.path.len() {
            let mut damaged = proof.clone();
            damaged.path[k] = flip(&damaged.path[k], bit);
            assert_eq!(verify_inclusion(&leaf, &damaged, &root), bad, "{bit} {k}");
        }
        assert_eq!(
            verify_consistency(&consistency, &flip(&old_root, bit), &root),
            bad
        );
        assert_eq!(
            verify_consistency(&consistency, &old_root, &flip(&root, bit)),
            bad
        );
        for k in 0..consistency.path.len() {
            let mut damaged = consistency.clone();
            damaged.path[k] = flip(&damaged.path[k], bit);
            assert_eq!(
                verify_consistency(&damaged, &old_root, &root),
                bad,
                "{bit} {k}"
            );
        }
    }
    // a hash too many or too few is a wrong length, not a wrong root
    let mut longer = proof.clone();
    longer.path.push(leaf);
    assert_eq!(
        verify_inclusion(&leaf, &longer, &root),
        Err(ProofError::PathLength)
    );
    let mut shorter = proof.clone();
    shorter.path.pop();
    assert_eq!(
        verify_inclusion(&leaf, &shorter, &root),
        Err(ProofError::PathLength)
    );
}

#[test]
fn a7_hashes_of_two_algorithms_never_mix() {
    let d = datas(9);
    let (t384, t256) = (tree384(&d), tree_of(&d));
    let (r384, r256) = (t384.root().unwrap(), t256.root().unwrap());
    let (l384, l256) = (TreeAlg::Sha384.leaf_hash(&d[3]), leaf_hash(&d[3]));
    let p384 = t384.inclusion_proof(li(3), ts(9)).unwrap();
    let p256 = t256.inclusion_proof(li(3), ts(9)).unwrap();
    assert_eq!(verify_inclusion(&l384, &p384, &r384), Ok(()));
    assert_eq!(verify_inclusion(&l256, &p256, &r256), Ok(()));
    // every mix is refused as a mix, before any hashing
    let mix = Err(ProofError::HashAlgorithm);
    assert_eq!(verify_inclusion(&l256, &p384, &r384), mix);
    assert_eq!(verify_inclusion(&l384, &p256, &r384), mix);
    assert_eq!(verify_inclusion(&l384, &p384, &r256), mix);
    assert_eq!(verify_inclusion(&l256, &p256, &r384), mix);
    assert_eq!(verify_inclusion(&l384, &p256, &r256), mix);
    let mut one_wrong = p384.clone();
    one_wrong.path[1] = p256.path[1];
    assert_eq!(verify_inclusion(&l384, &one_wrong, &r384), mix);
    // a proof that is too long is refused for its length first
    let long = InclusionProof {
        index: LeafIndex(0),
        size: TreeSize(1),
        path: vec![r256; MAX_PROOF_HASHES + 1],
    };
    assert_eq!(
        verify_inclusion(&l384, &long, &r384),
        Err(ProofError::TooLong)
    );
    // the consistency verifier too
    let c384 = t384.consistency_proof(ts(4), ts(9)).unwrap();
    let c256 = t256.consistency_proof(ts(4), ts(9)).unwrap();
    let (o384, o256) = (t384.root_at(ts(4)).unwrap(), t256.root_at(ts(4)).unwrap());
    assert_eq!(verify_consistency(&c384, &o384, &r384), Ok(()));
    assert_eq!(verify_consistency(&c256, &o256, &r256), Ok(()));
    assert_eq!(verify_consistency(&c384, &o384, &r256), mix);
    assert_eq!(verify_consistency(&c384, &o256, &r384), mix);
    assert_eq!(verify_consistency(&c256, &o384, &r384), mix);
    assert_eq!(verify_consistency(&c384, &o256, &r256), mix);
    // the two edges check the algorithm as well, and each edge has the empty root of its own algorithm
    let from_nothing = ConsistencyProof {
        old: ts(0),
        new: ts(9),
        path: vec![],
    };
    assert_eq!(
        verify_consistency(&from_nothing, &TreeAlg::Sha384.empty_root(), &r384),
        Ok(())
    );
    assert_eq!(verify_consistency(&from_nothing, &empty_root(), &r384), mix);
    assert_eq!(
        verify_consistency(&from_nothing, &empty_root(), &r256),
        Ok(())
    );
    let wrong_empty = Hash::from([0u8; 48]);
    assert_eq!(
        verify_consistency(&from_nothing, &wrong_empty, &r384),
        Err(ProofError::RootMismatch)
    );
    // a tree refuses a hash of another algorithm and stays as it was
    let mut tree = tree384(&d);
    assert_eq!(tree.append_hash(l256), Err(TreeError::HashAlgorithm));
    assert_eq!(tree.size(), ts(9));
    assert_eq!(tree.root().unwrap(), r384);
    let mut tree = tree_of(&d);
    assert_eq!(tree.append_hash(l384), Err(TreeError::HashAlgorithm));
    assert_eq!(tree.size(), ts(9));
    assert_eq!(tree.root().unwrap(), r256);
    // a store of the other algorithm is refused at the start, wherever the leaf stands
    let refused = Some(TreeError::HashAlgorithm);
    assert_eq!(Tree::new(MemStore::from_leaves(vec![l384])).err(), refused);
    assert_eq!(
        Tree::with_alg(TreeAlg::Sha384, MemStore::from_leaves(vec![l256])).err(),
        refused
    );
    assert_eq!(
        Tree::with_alg(TreeAlg::Sha384, MemStore::from_leaves(vec![l384, l256])).err(),
        refused
    );
    // the algorithm is never taken from the store: the empty store is of the algorithm asked for
    assert_eq!(Tree::new(MemStore::new()).unwrap().alg(), TreeAlg::Sha256);
    assert_eq!(
        Tree::with_alg(TreeAlg::Sha384, MemStore::new())
            .unwrap()
            .alg(),
        TreeAlg::Sha384
    );
    // the node hash of a pair takes the algorithm of the hashes
    assert_eq!(
        node_hash(&l384, &l384),
        TreeAlg::Sha384.node_hash(&l384, &l384)
    );
    assert_eq!(
        node_hash(&l256, &l256),
        TreeAlg::Sha256.node_hash(&l256, &l256)
    );
    assert_eq!(node_hash(&l384, &l384).alg(), TreeAlg::Sha384);
}

/// A store that claims a size and panics when a leaf is read or written.
struct Claims(u64);

impl LeafStore for Claims {
    fn size(&self) -> Result<TreeSize, StoreError> {
        Ok(TreeSize(self.0))
    }

    fn leaf(&self, index: LeafIndex) -> Result<Hash, StoreError> {
        panic!("the store was read (leaf {index:?}) after the refusal point")
    }

    fn append(&mut self, _hash: Hash) -> Result<(), StoreError> {
        panic!("the store was written after the refusal point")
    }
}

#[test]
fn a8_the_limits_of_a_sha384_tree_cap_with_a_diagnostic() {
    // a store that claims more leaves than the tree holds is refused before one leaf is read
    for claim in [MAX_LEAVES.0 + 1, u64::MAX - 1, u64::MAX] {
        assert_eq!(
            Tree::with_alg(TreeAlg::Sha384, Claims(claim)).err(),
            Some(TreeError::TooManyLeaves),
            "claim {claim}"
        );
    }
    // a tree that is full refuses another leaf before the store is read or written
    let mut full = Tree::claiming_alg(TreeAlg::Sha384, Claims(MAX_LEAVES.0), MAX_LEAVES.0);
    assert_eq!(full.alg(), TreeAlg::Sha384);
    assert_eq!(full.append(b"one more"), Err(TreeError::TooManyLeaves));
    assert_eq!(
        full.append_hash(Hash::from([0; 48])),
        Err(TreeError::TooManyLeaves)
    );
    assert_eq!(full.size(), MAX_LEAVES);
    // a proof with more hashes than any tree needs is refused for its length, with 48-byte hashes as well
    let h = Hash::from([7; 48]);
    for len in [MAX_PROOF_HASHES + 1, MAX_PROOF_HASHES + 2, 1_000] {
        let proof = InclusionProof {
            index: LeafIndex(0),
            size: TreeSize(1),
            path: vec![h; len],
        };
        assert_eq!(verify_inclusion(&h, &proof, &h), Err(ProofError::TooLong));
        let proof = ConsistencyProof {
            old: ts(1),
            new: ts(2),
            path: vec![h; len],
        };
        assert_eq!(verify_consistency(&proof, &h, &h), Err(ProofError::TooLong));
    }
    // exactly the most is read, and then it is the length for the sizes that fails
    let at_limit = InclusionProof {
        index: LeafIndex(0),
        size: TreeSize(1),
        path: vec![h; MAX_PROOF_HASHES],
    };
    assert_eq!(
        verify_inclusion(&h, &at_limit, &h),
        Err(ProofError::PathLength)
    );
}
