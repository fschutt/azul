//! The rows more than one crate writes, each built in one place (REVIEW-AZCTL-2026-10 D6-D8): the
//! node's events, a drive's lockdown log, a checkout's payment event without money. Each builder
//! writes the row the hand-written statements it replaces wrote (tests/stmts_tests.rs compares
//! them).

use crate::args;
use crate::hrana::Stmt;

/// A `node_events` row (§7.8). `node_id` 0 is the control plane itself (the token server).
pub fn node_event(
    node_id: i64,
    at: i64,
    level: &str,
    kind: &str,
    message: &str,
    count: i64,
) -> Stmt {
    Stmt::new(
        "insert into node_events(node_id, at, level, kind, message, count) values(?,?,?,?,?,?)",
        args![node_id, at, level, kind, message, count],
    )
}

/// A `lockdown_log` row (§18.7; `ctl incident drive <id>` reads them): what happened to the drive,
/// who asked (`ctl`, a member, `recovery`, `ban`, ...; the column is `not null`) and what with.
pub fn lockdown_log(
    drive: &str,
    at: i64,
    action: &str,
    authorized_by: &str,
    detail: Option<&str>,
) -> Stmt {
    Stmt::new(
        "insert into lockdown_log(drive, at, action, authorized_by, detail) values(?,?,?,?,?)",
        args![drive, at, action, authorized_by, detail],
    )
}

/// A checkout's payment event that moves no money (`declined`, the cash `rejected`), at a day
/// start (D37).
pub fn payment_without_money(day: i64, checkout_id: &str, kind: &str, reason: &str) -> Stmt {
    Stmt::new(
        "insert into payment_events(at, checkout_id, kind, amount_cents, reason) values(?,?,?,0,?)",
        args![day, checkout_id, kind, reason],
    )
}

/// A payment attempt that failed (`declined`) at the provider: `reason` in words, `attempt` the
/// provider's id of the attempt (once per attempt).
pub fn payment_declined(day: i64, checkout_id: &str, reason: &str, attempt: Option<&str>) -> Stmt {
    Stmt::new(
        "insert into payment_events(at, checkout_id, kind, amount_cents, reason, provider_ref) values(?,?,?,0,?,?)",
        args![day, checkout_id, "declined", reason, attempt.map(String::from)],
    )
}

/// A long-lived S3 key's `access_keys` row (§4.9): `sig` is the token master's signature over
/// `fields` ([`crate::master::MasterKey::sign_access_key`]); `None` writes an unsigned row (a
/// keychain without a master), which nodes that know generations refuse.
pub fn access_key(fields: &crate::master::AccessKeyFields<'_>, sig: Option<&str>) -> Stmt {
    Stmt::new(
        "insert into access_keys(id, bucket, secret_sealed, perms, created_at, expires_at, sig) values(?,?,?,?,?,?,?)",
        args![
            fields.id,
            fields.bucket,
            fields.secret_sealed,
            fields.perms,
            fields.created_at,
            fields.expires_at,
            sig
        ],
    )
}
