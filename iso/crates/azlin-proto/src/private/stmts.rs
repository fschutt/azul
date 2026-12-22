//! The rows of the private databases that more than one crate writes, each built in one place (REVIEW-AZCTL-2026-10 D6-D8; ARCH29 9.12.5, 4PD-9): a
//! drive's lockdown log (`accounts`) and a checkout's payment event without money (`biz`). They moved here out of [`crate::stmts`], which the node imports
//! and which now names no private table; the token server and AzCtl import this module and the node never does (the source gate `private_gates_tests`).
//! Each builder writes the row the hand-written statement it replaced wrote (`tests/stmts_tests.rs` compares them).

use crate::args;
use crate::hrana::Stmt;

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
