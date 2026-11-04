//! A node's signed statement of a bucket's bytes: taken only as the node signed it, and fresh.

use crate::keys::Seed;
use crate::usage::{UsageProof, UsageRefused, USAGE_PROOF_MAX_AGE_SECS};

const NOW: i64 = 1_791_255_600;

fn signed(seed: &Seed, bucket: &str, held: u64, at: i64) -> String {
    UsageProof {
        node_id: 3,
        bucket: bucket.into(),
        held,
        retained: None,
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
    let old = signed(
        &seed,
        "drive-a",
        1_600,
        NOW - USAGE_PROOF_MAX_AGE_SECS.to_i64() - 1,
    );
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

/// REVIEW28 P2-12: `now - at` on the header's number overflowed for `i64::MIN` (a panic in a debug or
/// native build, a wrap in a release one). The extremes are stale, whatever the signature says, and
/// so is a header read at the extremes of the clock.
#[test]
fn p2_12_a_header_at_the_extremes_is_stale_not_an_overflow() {
    let seed = Seed::generate();
    let (pubkey, _) = seed.public_keys();
    let key_of = |id: i64| (id == 3).then(|| pubkey.clone());
    for at in [i64::MIN, i64::MAX] {
        let header = format!("3.{at}.2.sig");
        assert_eq!(
            UsageProof::verify(&header, "drive-a", NOW, key_of),
            Err(UsageRefused::Stale),
            "{at}"
        );
    }
    for now in [i64::MIN, i64::MAX] {
        let header = format!("3.{NOW}.2.sig");
        assert_eq!(
            UsageProof::verify(&header, "drive-a", now, key_of),
            Err(UsageRefused::Stale),
            "read at {now}"
        );
    }
}

/// ARCH27 K1-3: a node names the bytes of deleted and overwritten versions it keeps, signed with
/// the held bytes; a smaller tier counts them past its quota as the write gate does.
#[test]
fn a_statement_names_the_retained_bytes_signed_and_they_count_past_the_quota() {
    let seed = Seed::generate();
    let (pubkey, _) = seed.public_keys();
    let key_of = |id: i64| (id == 3).then(|| pubkey.clone());
    let proof = UsageProof {
        node_id: 3,
        bucket: "drive-a".into(),
        held: 150,
        retained: Some(300),
        at: NOW - 60,
    };
    let header = proof.header(&seed);
    assert_eq!(header.split('.').count(), 5, "{header}");
    let told = UsageProof::verify(&header, "drive-a", NOW, key_of).unwrap();
    assert_eq!(told, proof);
    // ARCH27's example: quota 200, held 150, retained 300: the gate counts 150 + 100
    assert_eq!(told.counted_against(200), 250);
    assert_eq!(
        told.counted_against(1_000),
        150,
        "retained under the quota counts nothing"
    );
    // the retained bytes are signed: lowered, the statement is refused
    let lowered = header.replacen(".300.", ".0.", 1);
    assert_eq!(
        UsageProof::verify(&lowered, "drive-a", NOW, key_of),
        Err(UsageRefused::Unsigned)
    );
    // dropped, the four-part statement is signed over other words: refused too
    let parts: Vec<&str> = header.split('.').collect();
    let dropped = format!("{}.{}.{}.{}", parts[0], parts[1], parts[2], parts[4]);
    assert_eq!(
        UsageProof::verify(&dropped, "drive-a", NOW, key_of),
        Err(UsageRefused::Unsigned)
    );
    // a statement from a node before them still reads, and names none
    let old = signed(&seed, "drive-a", 150, NOW - 60);
    let told = UsageProof::verify(&old, "drive-a", NOW, key_of).unwrap();
    assert_eq!((told.retained, told.counted_against(200)), (None, 150));
    for bad in ["3.1.2.x.sig", "3.1.2.-5.sig", "3.1.2.4.5.sig", "3.1.2.4."] {
        assert_eq!(
            UsageProof::verify(bad, "drive-a", NOW, key_of),
            Err(UsageRefused::Unreadable),
            "{bad}"
        );
    }
}
