//! A node's signed statement of a bucket's bytes: taken only as the node signed it, and fresh.

use crate::keys::Seed;
use crate::usage::{UsageProof, UsageRefused, USAGE_PROOF_MAX_AGE_SECS};

const NOW: i64 = 1_791_255_600;

fn signed(seed: &Seed, bucket: &str, held: u64, at: i64) -> String {
    UsageProof {
        node_id: 3,
        bucket: bucket.into(),
        held,
        at,
    }
    .header(seed)
}

#[test]
fn a_nodes_statement_of_a_buckets_bytes_is_taken_only_as_it_signed_it() {
    let seed = Seed::generate();
    let (pubkey, _) = seed.public_keys();
    let key_of = |id: i64| (id == 3).then(|| pubkey.clone());
    let header = signed(&seed, "drive-a", 1_600, NOW - 60);
    let proof = UsageProof::verify(&header, "drive-a", NOW, key_of).unwrap();
    assert_eq!((proof.node_id, proof.held, proof.at), (3, 1_600, NOW - 60));

    // another bucket, other bytes, another node's key, no node of that id: not signed
    assert_eq!(
        UsageProof::verify(&header, "drive-b", NOW, key_of),
        Err(UsageRefused::Unsigned)
    );
    let lowered = header.replacen(".1600.", ".16.", 1);
    assert_eq!(
        UsageProof::verify(&lowered, "drive-a", NOW, key_of),
        Err(UsageRefused::Unsigned)
    );
    let other = Seed::generate();
    assert_eq!(
        UsageProof::verify(
            &signed(&other, "drive-a", 1_600, NOW),
            "drive-a",
            NOW,
            key_of
        ),
        Err(UsageRefused::Unsigned)
    );
    assert_eq!(
        UsageProof::verify(&header, "drive-a", NOW, |_| None),
        Err(UsageRefused::Unsigned)
    );

    // too old, from the future, not a statement
    let old = signed(&seed, "drive-a", 1_600, NOW - USAGE_PROOF_MAX_AGE_SECS - 1);
    assert_eq!(
        UsageProof::verify(&old, "drive-a", NOW, key_of),
        Err(UsageRefused::Stale)
    );
    let ahead = signed(&seed, "drive-a", 1_600, NOW + 3_600);
    assert_eq!(
        UsageProof::verify(&ahead, "drive-a", NOW, key_of),
        Err(UsageRefused::Stale)
    );
    for bad in ["", "3.1.2", "x.1.2.sig", "3.1.-5.sig", "3.1.2."] {
        assert_eq!(
            UsageProof::verify(bad, "drive-a", NOW, key_of),
            Err(UsageRefused::Unreadable),
            "{bad:?}"
        );
    }
}
