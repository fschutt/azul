//! A credential and an assertion name the newest entry of the team log that the metadata group had when it
//! gave them out. A server that has not read that far does not decide with its older rights.

use azlin_cbor::{IntMapBuilder, ShapeError, Value};
use azlin_creds::{verify_credential_bytes, CredError, Credential, WireError};

use crate::support::*;

/// The payload of the fixture's credential with `place` as it stands there, or without one.
fn answer(place: Option<Value>) -> (Option<WireError>, Option<CredError>) {
    let f = fixture();
    let claims = claims_of(grant());
    let mut map = IntMapBuilder::new()
        .put(1, Value::Bytes(claims.account.as_bytes().to_vec()))
        .put(2, Value::Bytes(claims.member.as_bytes().to_vec()))
        .put(3, Value::Bytes(DEVICE.as_bytes().to_vec()))
        .put(4, Value::Bytes(vec![0x44; 16]))
        .put(5, Value::Uint(3))
        .put(7, Value::Uint(ISSUED))
        .put(8, Value::Uint(ISSUED + LIFETIME))
        .put(9, Value::Uint(u64::from(EPOCH.get())))
        .put(10, Value::Bytes(vec![0x55; 16]))
        .put(13, holder_value(&claims.holder))
        .crit(&[13]);
    if let Some(place) = place {
        map = map.put(14, place);
    }
    let bytes = craft_credential(&f.cred, &f.cert, &map.build().expect("a payload"));
    let verdict = verify_credential_bytes(
        &bytes,
        &shown(),
        &f.anchors,
        &placement(),
        now(ISSUED),
        &f.rules,
    );
    (Credential::decode(&bytes).err(), verdict.err())
}

fn of(entry: Value, hash: Value, restores: Value) -> Value {
    IntMapBuilder::new()
        .put(1, entry)
        .put(2, hash)
        .put(3, restores)
        .build()
        .expect("a map")
}

/// A credential of the old form names no place. It is not read, and nobody says that its signature is
/// wrong. The same with a place that lacks a part or has one too many.
#[test]
fn a_credential_without_a_whole_place_is_refused() {
    assert_eq!(answer(Some(place_value(&place()))), (None, None));
    assert_eq!(
        answer(None),
        (
            Some(WireError::Shape(ShapeError::Missing(14))),
            Some(CredError::Malformed)
        )
    );
    let hash = || Value::Bytes(vec![0xB7; 48]);
    let not_whole = [
        ("a number alone", Value::Uint(58)),
        (
            "no restore",
            IntMapBuilder::new()
                .put(1, Value::Uint(58))
                .put(2, hash())
                .build()
                .expect("a map"),
        ),
        (
            "a hash of zeros",
            of(Value::Uint(58), Value::Bytes(vec![0; 48]), Value::Uint(2)),
        ),
        (
            "a hash of 32 bytes",
            of(
                Value::Uint(58),
                Value::Bytes(vec![0xB7; 32]),
                Value::Uint(2),
            ),
        ),
        (
            "a restore that is no number",
            of(Value::Uint(58), hash(), Value::Null),
        ),
        (
            "a fourth part",
            with_key(&place_value(&place()), 4, Value::Uint(0)),
        ),
    ];
    for (what, place) in not_whole {
        assert_eq!(
            answer(Some(place)),
            (Some(WireError::Malformed), Some(CredError::Malformed)),
            "{what}"
        );
    }
}
