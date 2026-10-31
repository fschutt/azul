//! RF2 (ARCH27, classes K5 and K6): the outcome types keep "failed" apart from "absent" and
//! "refused" apart from "may have applied".

use crate::hrana::HranaError;
use crate::outcome::{MayHaveApplied, Outcome, Read, ReadFailed};

#[test]
fn k5_a_failed_lookup_is_failed_never_absent() {
    let failed: Read<u64> = Read::lookup(Err::<Option<u64>, _>("disk I/O error"));
    assert_eq!(failed, Read::Failed("disk I/O error".into()));
    assert!(failed.is_failed());
    assert_eq!(failed.failure(), Some("disk I/O error"));
    let absent: Read<u64> = Read::lookup(Ok::<_, String>(None));
    assert_eq!(absent, Read::Absent);
    assert!(!absent.is_failed());
    assert_eq!(Read::lookup(Ok::<_, String>(Some(7u64))), Read::Found(7));
}

#[test]
fn k5_a_total_is_found_or_failed() {
    assert_eq!(Read::total(Ok::<_, String>(0u64)), Read::Found(0));
    assert_eq!(
        Read::total(Err::<u64, _>("no such table: objects")),
        Read::Failed("no such table: objects".into())
    );
}

#[test]
fn k5_absent_is_keeps_a_failure_an_error() {
    // the K5-1 shape: "no rows" may read as 0, a failed read may not
    assert_eq!(Read::<u64>::Absent.absent_is(0), Ok(0));
    assert_eq!(Read::Found(5u64).absent_is(0), Ok(5));
    assert_eq!(
        Read::<u64>::Failed("database is locked".into()).absent_is(0),
        Err(ReadFailed("database is locked".into()))
    );
}

#[test]
fn k5_required_refuses_absent_and_failed() {
    assert_eq!(Read::Found(3u8).required("x"), Ok(3));
    let absent = Read::<u8>::Absent.required("chunk 00");
    assert_eq!(absent, Err(ReadFailed("chunk 00: absent".into())));
    let failed = Read::<u8>::Failed("EIO".into()).required("chunk 00");
    assert_eq!(failed, Err(ReadFailed("chunk 00: EIO".into())));
}

#[test]
fn k5_failed_is_names_the_failure_value_and_keeps_absent_apart() {
    assert_eq!(
        Read::<u64>::Failed("x".into()).failed_is(u64::MAX),
        Some(u64::MAX)
    );
    assert_eq!(Read::<u64>::Absent.failed_is(u64::MAX), None);
    assert_eq!(Read::Found(1u64).failed_is(u64::MAX), Some(1));
}

#[test]
fn k5_map_and_and_then_carry_absent_and_failed_through() {
    let f: Read<u64> = Read::Failed("bad".into());
    assert_eq!(f.clone().map(|v| v + 1), Read::Failed("bad".into()));
    assert_eq!(Read::<u64>::Absent.map(|v| v + 1), Read::Absent);
    assert_eq!(Read::Found(1u64).map(|v| v + 1), Read::Found(2));
    // a value that does not decode is a failure, not an absence
    let decoded = Read::Found(vec![0xffu8]).and_then(|b| match String::from_utf8(b) {
        Ok(s) => Read::Found(s),
        Err(e) => Read::Failed(e.to_string()),
    });
    assert!(decoded.is_failed());
    assert_eq!(f.as_ref().failure(), Some("bad"));
}

#[test]
fn k6_a_hrana_statement_failure_is_refused_a_transport_error_unknown() {
    let refused: Outcome<(), HranaError> = Outcome::of(Err(HranaError::Stmt(
        "UNIQUE constraint failed".into(),
        "insert".into(),
    )));
    assert!(matches!(refused, Outcome::Refused(_)));
    assert!(refused.may_compensate());
    let lost: Outcome<(), HranaError> =
        Outcome::of(Err(HranaError::Transport("operation timed out".into())));
    assert!(matches!(lost, Outcome::Unknown(_)));
    assert!(
        !lost.may_compensate(),
        "a write that may have committed is never undone"
    );
    let undecodable: Outcome<(), HranaError> =
        Outcome::of(Err(HranaError::Protocol("expected value".into())));
    assert!(!undecodable.may_compensate());
    assert!(!Outcome::<(), HranaError>::of(Ok(())).may_compensate());
    assert!(Outcome::<(), HranaError>::of(Ok(())).is_done());
}

#[test]
fn k6_hrana_http_5xx_may_have_applied_4xx_did_not() {
    for s in [500u16, 502, 503, 504] {
        assert!(HranaError::Http(s, String::new()).may_have_applied(), "{s}");
    }
    for s in [400u16, 401, 403, 404, 408, 429] {
        assert!(
            !HranaError::Http(s, String::new()).may_have_applied(),
            "{s}"
        );
    }
}

/// RF2 + RF5: a transaction's failure is sorted by the one trait too: a check that did not hold
/// wrote nothing, a request whose answer was lost may have.
#[test]
fn k6_a_transaction_is_sorted_by_the_one_outcome_type() {
    use crate::hrana::TxError;
    let refused: Outcome<(), TxError> = Outcome::of(Err(TxError::Refused("changed".into())));
    assert!(refused.may_compensate());
    let lost: Outcome<(), TxError> =
        Outcome::of(Err(TxError::Failed(HranaError::Transport("reset".into()))));
    assert!(matches!(lost, Outcome::Unknown(_)));
    let rolled_back: Outcome<(), TxError> = Outcome::of(Err(TxError::Failed(HranaError::Stmt(
        "UNIQUE".into(),
        "insert".into(),
    ))));
    assert!(rolled_back.may_compensate());
}

#[test]
fn k6_into_result_keeps_the_error_of_either_kind() {
    let u: Outcome<u8, HranaError> = Outcome::of(Err(HranaError::Transport("t".into())));
    assert!(u.into_result().is_err());
    let d: Outcome<u8, HranaError> = Outcome::of(Ok(4));
    assert_eq!(d.into_result().ok(), Some(4));
}
