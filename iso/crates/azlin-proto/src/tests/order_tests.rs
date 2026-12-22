//! RF18 step 1: an order is valid from its issue through its `valid_until` on the executor's clock,
//! a stamp from the future is never fresh, and each kind's memory outlives its validity.

use crate::order::{
    check, ledger_covers, Expired, Validity, ORDERS, REQUEST_MEMORY, RESTORE_MAX_AGE,
};
use crate::pins::{gate, source};
use crate::units::{NodeClock, Secs, UnixSecs};

fn at(n: i64) -> UnixSecs<NodeClock> {
    UnixSecs::new(n)
}

#[test]
fn an_order_is_valid_from_its_issue_through_its_last_second_and_a_future_stamp_never_is() {
    let v = Validity::new(at(1_000), Secs::new(600));
    assert_eq!(v.valid_until, at(1_600));
    assert_eq!(check(&v, at(999)), Err(Expired::FromTheFuture));
    assert_eq!(check(&v, at(1_000)), Ok(()));
    assert_eq!(check(&v, at(1_600)), Ok(()), "the last second is within");
    assert_eq!(
        check(&v, at(1_601)),
        Err(Expired::Past { by: Secs::new(1) })
    );
    assert_eq!(
        check(&v, at(2_600)),
        Err(Expired::Past {
            by: Secs::new(1_000)
        })
    );
    // the extremes saturate, they do not wrap into validity
    let late = Validity::new(at(i64::MAX - 5), Secs::new(600));
    assert_eq!(check(&late, at(i64::MAX)), Ok(()));
    let early = Validity::new(at(i64::MIN), Secs::new(1));
    assert!(check(&early, at(i64::MAX)).is_err());
}

#[test]
fn the_memory_must_be_strictly_longer_than_the_validity() {
    assert!(ledger_covers(Secs::new(5), Secs::new(6)));
    assert!(!ledger_covers(Secs::new(6), Secs::new(6)));
    assert!(!ledger_covers(Secs::new(7), Secs::new(6)));
    for o in ORDERS {
        assert!(ledger_covers(o.validity, o.memory), "{}", o.name);
    }
    assert_eq!(
        RESTORE_MAX_AGE,
        REQUEST_MEMORY.saturating_sub(Secs::hours(24))
    );
    assert!(
        RESTORE_MAX_AGE >= Secs::hours(24),
        "a day or more is left to act in"
    );
}

/// Rule 25: the number is written down once. `repair.rs` writes the restore bound too (it was
/// there first); until it takes this one it must be the same expression, and afterwards it may
/// only name it.
#[test]
fn the_restore_bound_has_one_owner_or_a_twin_that_reads_the_same() {
    let path = gate::repo().join("iso/crates/azinit/src/s3d/repair.rs");
    let src = std::fs::read_to_string(&path).unwrap();
    let toks = source::lex(&src);
    let flat = |t: &[source::Tok]| -> String {
        t.iter()
            .map(|t| match t {
                source::Tok::Ident(s) | source::Tok::Str(s) => s.clone(),
                source::Tok::Punct(c) => c.to_string(),
            })
            .collect()
    };
    let named = toks
        .windows(2)
        .position(|w| w[0].is_ident("const") && w[1].is_ident("RESTORE_MAX_AGE"));
    match named {
        Some(i) => {
            let eq = toks[i..].iter().position(|t| t.is_punct('=')).unwrap() + i;
            let end = toks[eq..].iter().position(|t| t.is_punct(';')).unwrap() + eq;
            assert_eq!(
                flat(&toks[eq + 1..end]),
                "azlin_proto::raft::REQUEST_TTL_SECS.saturating_sub(azlin_proto::units::Secs::hours(24))",
                "repair.rs spells the restore bound differently from azlin_proto::order::RESTORE_MAX_AGE"
            );
        }
        None => {
            let uses_owner = flat(&toks).contains("azlin_proto::order::RESTORE_MAX_AGE")
                || flat(&toks).contains("order::RESTORE_MAX_AGE");
            assert!(
                uses_owner,
                "repair.rs neither defines nor names RESTORE_MAX_AGE"
            );
        }
    }
}
