//! CRYPTO-13b: the `kem_pub` and `sig_pub` columns of suite 3. The lengths come from the suite, the
//! stored value is the value of `StrongPublic::to_bytes`, and a column of another length is refused.

use azlin_keys::strong::{StrongKeys, StrongPublic};
use azlin_keys::Secret;
use azlin_regbase::{
    bundle_lens, new_key_suite, strong_columns_len, strong_columns_len_max, BoundError, SealPublic,
    SignerPublic, StrongColumns,
};
use azul_crypto::kem::kem_public_len;
use azul_crypto::registry::{suites, SUITE_STRONG_1024};
use azul_crypto::sig::sig_public_len;
use azul_crypto::SuiteId;

/// The public keys of a member made from three seeds that follow `seed`.
fn public(seed: u8) -> StrongPublic {
    let sign = Secret::<32>::from_bytes([seed; 32]);
    let kx = Secret::<32>::from_bytes([seed.wrapping_add(1); 32]);
    let pq = Secret::<64>::from_bytes([seed.wrapping_add(2); 64]);
    StrongKeys::from_seeds(&sign, &kx, Some(&pq))
        .expect("strong keys")
        .public()
        .expect("public keys")
}

#[test]
fn the_lengths_of_suite_3_are_the_documented_ones() {
    assert_eq!(strong_columns_len(SUITE_STRONG_1024), Ok(2 + 1665 + 2624));
    assert_eq!(strong_columns_len(SUITE_STRONG_1024), Ok(4291));
    assert_eq!(
        strong_columns_len_max(),
        4291,
        "suite 3 is the longest suite a row may name"
    );
}

#[test]
fn the_stored_value_is_the_value_of_a_strong_public() {
    let card = public(1);
    let bytes = card.to_bytes();
    let columns = StrongColumns::from_bytes(&bytes).expect("a stored value");
    assert_eq!(columns.suite(), SUITE_STRONG_1024);
    assert_eq!(columns.kem_pub().len(), 1665);
    assert_eq!(columns.sig_pub().len(), 2624);
    assert_eq!(columns.sig_pub(), card.verify.to_bytes().as_slice());
    assert_eq!(columns.to_bytes(), bytes, "the same bytes both ways");
    assert_eq!(
        StrongPublic::from_bytes(&columns.to_bytes()).expect("reads back"),
        card,
        "azlin-keys reads what the registry stored"
    );
    let built = StrongColumns::new(
        SUITE_STRONG_1024,
        columns.kem_pub().to_vec(),
        columns.sig_pub().to_vec(),
    )
    .expect("two bundles of the suite's lengths");
    assert_eq!(built, columns);
}

#[test]
fn a_column_of_another_length_is_refused_and_never_cut_or_padded() {
    let card = public(2);
    let bytes = card.to_bytes();
    let columns = StrongColumns::from_bytes(&bytes).expect("a stored value");
    let kem = columns.kem_pub().to_vec();
    let sig = columns.sig_pub().to_vec();
    let cut = |v: &[u8], n: usize| v[..v.len() - n].to_vec();
    let grown = |v: &[u8]| [v, &[0u8][..]].concat();
    assert_eq!(
        StrongColumns::new(SUITE_STRONG_1024, cut(&kem, 1), sig.clone()),
        Err(BoundError::WrongLength {
            what: "kem_pub",
            len: 1664,
            want: 1665
        })
    );
    assert_eq!(
        StrongColumns::new(SUITE_STRONG_1024, grown(&kem), sig.clone()),
        Err(BoundError::WrongLength {
            what: "kem_pub",
            len: 1666,
            want: 1665
        })
    );
    assert_eq!(
        StrongColumns::new(SUITE_STRONG_1024, kem.clone(), cut(&sig, 1)),
        Err(BoundError::WrongLength {
            what: "sig_pub",
            len: 2623,
            want: 2624
        })
    );
    assert_eq!(
        StrongColumns::new(SUITE_STRONG_1024, kem, grown(&sig)),
        Err(BoundError::WrongLength {
            what: "sig_pub",
            len: 2625,
            want: 2624
        })
    );
    // The stored value: a byte short, a byte long, empty, and the suite alone.
    for bad in [
        bytes[..bytes.len() - 1].to_vec(),
        grown(&bytes),
        Vec::new(),
        bytes[..2].to_vec(),
        bytes[..1].to_vec(),
    ] {
        assert!(
            matches!(
                StrongColumns::from_bytes(&bad),
                Err(BoundError::WrongLength { .. })
            ),
            "{} bytes",
            bad.len()
        );
    }
}

#[test]
fn a_suite_the_registry_does_not_know_is_refused() {
    // An unknown suite has no lengths, so it has no columns.
    assert_eq!(
        strong_columns_len(SuiteId(999)),
        Err(BoundError::UnknownSuite {
            what: "StrongColumns",
            suite: 999
        })
    );
    let mut bytes = public(3).to_bytes();
    bytes[..2].copy_from_slice(&999u16.to_be_bytes());
    assert_eq!(
        StrongColumns::from_bytes(&bytes),
        Err(BoundError::UnknownSuite {
            what: "StrongColumns",
            suite: 999
        })
    );
}

#[test]
fn debug_prints_the_lengths_and_no_byte() {
    let columns = StrongColumns::from_bytes(&public(4).to_bytes()).expect("a stored value");
    assert_eq!(
        format!("{columns:?}"),
        "StrongColumns(suite 3, kem_pub 1665 bytes, sig_pub 2624 bytes)"
    );
}

/// The key that signs for a member or a device is read out of its row, and it is the key of the
/// `sig_pub` column: the same bytes, the same id.
#[test]
fn the_signer_of_a_row_is_its_sig_pub_column() {
    let columns = StrongColumns::from_bytes(&public(5).to_bytes()).expect("a stored value");
    let signer = columns.signer().expect("a suite that signs");
    assert_eq!(signer.keys(), columns.sig_pub());
    assert_eq!(
        signer.id(),
        SignerPublic::new(columns.suite(), columns.sig_pub())
            .expect("the column's length")
            .id()
    );
}

/// An audit or escrow key is the KEM bundle alone: it reads back from its stored form, and a signing
/// bundle, a cut one and one of an unknown suite are refused.
#[test]
fn a_key_to_seal_to_has_the_length_of_its_suite() {
    let suite = new_key_suite();
    let (kem_len, sig_len) = bundle_lens(suite).expect("the suite of new keys has bundles");
    let key = SealPublic::new(suite, vec![7; kem_len]).expect("a KEM bundle");
    assert_eq!(SealPublic::from_bytes(&key.to_bytes()), Ok(key.clone()));
    assert_eq!((key.suite(), key.keys().len()), (suite, kem_len));
    for len in [0, 32, kem_len - 1, kem_len + 1, sig_len] {
        assert_eq!(
            SealPublic::new(suite, vec![7; len]),
            Err(BoundError::WrongLength {
                what: "SealPublic",
                len,
                want: kem_len
            })
        );
    }
    assert!(matches!(
        SealPublic::new(SuiteId(999), vec![7; kem_len]),
        Err(BoundError::UnknownSuite { suite: 999, .. })
    ));
    assert!(SealPublic::from_bytes(&[0]).is_err());
    assert_eq!(
        format!("{key:?}"),
        "SealPublic(suite 3, 1665 bytes)",
        "the length, no byte of the key"
    );
}

/// A key that things are sealed to has suite 3, for a device as for a team. A bundle of another suite is refused although it has
/// exactly the length of its own suite, so that the length alone is not what refuses it.
#[test]
fn a_bundle_of_another_suite_is_refused() {
    let mut refused = Vec::new();
    for suite in suites()
        .iter()
        .filter(|suite| suite.id != SUITE_STRONG_1024)
    {
        let id = suite.id;
        let unknown = |what| Err::<(), _>(BoundError::UnknownSuite { what, suite: id.0 });
        // a suite without keys of its own is refused too, whatever is in the bundle
        let kem = vec![7; kem_public_len(id).unwrap_or(1_665)];
        let sig = vec![7; sig_public_len(id).unwrap_or(2_624)];
        assert_eq!(
            SealPublic::new(id, kem.clone()).map(drop),
            unknown("StrongColumns"),
            "a key to seal to of suite {}",
            id.0
        );
        assert_eq!(
            SealPublic::from_bytes(&[&id.0.to_be_bytes()[..], &kem].concat()).map(drop),
            unknown("StrongColumns"),
        );
        assert_eq!(
            StrongColumns::new(id, kem.clone(), sig.clone()).map(drop),
            unknown("StrongColumns"),
            "the keys of a device of suite {}",
            id.0
        );
        assert_eq!(
            StrongColumns::from_bytes(&[&id.0.to_be_bytes()[..], &kem, &sig].concat()).map(drop),
            unknown("StrongColumns"),
        );
        assert_eq!(
            SignerPublic::new(id, &sig).map(drop),
            unknown("SignerPublic"),
        );
        refused.push(id.0);
    }
    for id in [1, 2, 4, 5] {
        assert!(refused.contains(&id), "suite {id} was not tried");
    }
}
