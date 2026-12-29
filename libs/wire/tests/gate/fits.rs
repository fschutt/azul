//! What a library writes fits into the field that carries it. A limit that is smaller here than there would refuse something good, and only for
//! somebody who has much of it.

use azlin_regbase::{strong_columns_len_max, SMALL_TEXT_MAX};
use azlin_wire::{
    limits::*,
    shape::Kind,
    verbs::{News, NodeLimits},
};

#[test]
fn the_wire_carries_what_the_libraries_write() {
    for (what, here, there) in [
        (
            "an entry of the chain of a space",
            SPACE_ENTRY_MOST,
            azlin_spaces::PREIMAGE_MAX.get(),
        ),
        (
            "its other signers",
            COSIGNERS_MOST,
            azlin_spaces::COSIGS_MAX as u64,
        ),
        (
            "an entry of the team log",
            TEAM_ENTRY_MOST,
            azlin_teamlog::PREIMAGE_MAX.get(),
        ),
        (
            "its other signers",
            COSIGNERS_MOST,
            azlin_teamlog::COSIGS_MAX as u64,
        ),
        (
            "its passkeys",
            COSIGNERS_MOST,
            azlin_teamlog::ASSERTIONS_MAX as u64,
        ),
        (
            "its sealed names",
            NAMES_SEALED_MOST,
            azlin_teamlog::SEALED_MAX.get(),
        ),
        (
            "a credential",
            CREDENTIAL_MOST,
            u64::from(azlin_creds::DOCUMENT_MAX),
        ),
        (
            "an entitlement",
            DOCUMENT_MOST,
            u64::from(azlin_creds::DOCUMENT_MAX),
        ),
    ] {
        assert_eq!(u64::from(here), there, "{what}");
    }
    let longest_keys = strong_columns_len_max();
    assert!(
        longest_keys <= DEVICE_KEYS_MOST as usize,
        "the keys of a device have {longest_keys} bytes"
    );
}

/// A node says in its answer to `hello` how long a record may be. It is the same number.
#[test]
fn a_node_does_not_promise_a_longer_record_than_the_field_takes() {
    let promised = NodeLimits::of_the_contract().log_append_record.get();
    assert_eq!(promised, u64::from(RECORD_MOST));
}

/// `SmallText` keeps its own limit, and the shape repeats it.
#[test]
fn a_short_text_ends_where_its_type_says() {
    use azlin_wire::head::Worth;
    let Kind::Choice(cases) = News::KIND else {
        panic!("another kind")
    };
    let op = cases
        .iter()
        .flat_map(|case| case.parts)
        .find(|part| part.name == "op")
        .unwrap();
    let Kind::Text { most, .. } = op.kind else {
        panic!("another kind")
    };
    assert_eq!(u64::from(most), SMALL_TEXT_MAX.get());
}
