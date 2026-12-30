//! What a library writes fits into the field that carries it. A limit that is smaller here than there would refuse something good, and only for
//! somebody who has much of it.

use azlin_contract::links::{LinkAudience, LinkNotify, LinkRights, LINK_OPTIONS};
use azlin_regbase::{strong_columns_len_max, SMALL_TEXT_MAX};
use azlin_wire::{
    head::{Header, Worth},
    limits::*,
    shape::Kind,
    verbs::{Audience, LinkKind, LinkOption, News, NodeLimits, Notify, Rights, SignedRestore},
};

#[test]
fn the_wire_carries_what_the_libraries_write() {
    for (what, here, there) in [
        (
            "an entry of the chain of a space",
            SPACE_ENTRY_MOST,
            u64::from(azlin_spaces::ENTRY_LIMITS.max_input),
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

/// The client takes at most `RESTORE_MOST` bytes for the answer, so the longest document has to be shorter.
#[test]
fn the_longest_restore_fits_into_its_answer() {
    assert!(
        SignedRestore::MOST <= u64::from(RESTORE_MOST),
        "{} bytes",
        SignedRestore::MOST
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

/// `FirstOpen` as the plan writes it: `first_open`.
fn as_in_the_plan(name: &str) -> String {
    let mut text = String::new();
    for letter in name.chars() {
        if letter.is_ascii_uppercase() && !text.is_empty() {
            text.push('_');
        }
        text.push(letter.to_ascii_lowercase());
    }
    text
}

fn names<T: Worth>() -> Vec<String> {
    let names: Vec<&str> = match T::KIND {
        Kind::Word(words) => words.iter().map(|(_, word)| *word).collect(),
        Kind::Choice(cases) => cases.iter().map(|case| case.name).collect(),
        other => panic!("{other:?} has no names"),
    };
    names.into_iter().map(as_in_the_plan).collect()
}

/// The contract has the plan's words for links, and the same ones stand here, in the same order.
#[test]
fn a_link_has_the_options_of_the_plan() {
    assert_eq!(names::<LinkKind>(), azlin_contract::links::LinkKind::NAMES);
    assert_eq!(names::<Rights>(), LinkRights::NAMES);
    assert_eq!(names::<Notify>(), LinkNotify::NAMES);
    // "This account, or chosen groups" is one word of the plan and two cases here.
    let mut audiences = names::<Audience>();
    audiences.retain(|name| name != "groups");
    assert_eq!(audiences, LinkAudience::NAMES);

    // Where the two have different names for one option: the plan's first.
    let other_names = [
        ("expires_at", "expires"),
        ("max_downloads", "most_downloads"),
        ("bytes_cap", "most_bytes"),
        ("max_devices", "most_devices"),
        ("allow_upload", "upload"),
        ("allow_reshare", "reshare"),
    ];
    let mut in_the_plan = Vec::new();
    for row in LINK_OPTIONS {
        // `download` and `preview_only` are the two values of one option.
        let options: &[&str] = if row.choice { &["rights"] } else { row.options };
        for name in options {
            let other = other_names.iter().find(|(plan, _)| plan == name);
            in_the_plan.push(other.map_or(*name, |(_, here)| *here).to_string());
        }
    }
    assert_eq!(names::<LinkOption>(), in_the_plan);
}
