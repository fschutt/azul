//! The rows more than one crate writes, each built in one place (REVIEW-AZCTL-2026-10 D6-D8): the
//! node's events, a drive's lockdown log, a checkout's payment event without money. Each builder
//! writes the row the hand-written statements it replaces wrote (tests/stmts_tests.rs compares
//! them).

use crate::args;
use crate::hrana::Stmt;
use crate::units::ByteSize;

/// The longest message a `node_events` row holds (ARCH27 K8 PATTERN: row LIMITs where the real
/// cap is sqld's 10 MB answer). Its readers page these rows by count - the compaction 1,000 at
/// a time, `azctl logs` 1,000 - so a page of them stays under the answer limit only while each
/// row's size has a bound; one message of an error body or a long key list made a page fail
/// for good. Cut at a character boundary, the cut said.
pub const EVENT_MESSAGE_MAX: ByteSize = ByteSize::kib(2);

/// `message` as a `node_events` row holds it: at most [`EVENT_MESSAGE_MAX`].
pub fn event_message(message: &str) -> String {
    let max = EVENT_MESSAGE_MAX.to_usize();
    if message.len() <= max {
        return message.to_string();
    }
    const CUT: &str = " ... (cut)";
    let mut end = max.saturating_sub(CUT.len());
    while end > 0 && !message.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{CUT}", message.get(..end).unwrap_or_default())
}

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
        args![node_id, at, level, kind, event_message(message), count],
    )
}

/// A `node_events` row as [`node_event`], written once however often it is sent (ARCH27 K2-7): a
/// node sends its events again after a lost answer or a failed statement of the batch, and a
/// row it already wrote (the same node, time, level, kind, message and count) is not written
/// twice, so the watcher's alerts and the rollups count each event once. The row carries the
/// control database's own stamp (`received_at`, [`crate::control::DB_NOW_SQL`], REVIEW28 B2-7): the
/// node's `at` is its clock's, and the watcher ages an event by the receipt, so a node whose clock
/// runs hours ahead or behind neither keeps a page open past the fault nor hides one. The receipt
/// is not part of the key that finds the row sent before: the first insert sets it, and a repeat
/// that finds the row writes nothing.
pub fn node_event_once(
    node_id: i64,
    at: crate::units::UnixSecs<crate::units::NodeClock>,
    level: &str,
    kind: &str,
    message: &str,
    count: i64,
) -> Stmt {
    let at = at.get();
    // cut as `node_event` cuts it, and the cut message is the one compared and written: the node
    // writes through this statement, and a message of an error body was a row without a bound
    // (REVIEW28 P1-TS5)
    let message = event_message(message);
    Stmt::new(
        format!(
            "insert into node_events(node_id, at, level, kind, message, count, received_at) \
             select ?1, ?2, ?3, ?4, ?5, ?6, {} where not exists (select 1 from node_events \
             where node_id = ?1 and at = ?2 and level = ?3 and kind = ?4 and message = ?5 and count = ?6)",
            crate::control::DB_NOW_SQL
        ),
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
/// A block's box secret sealed to node `node_id` (`block_keys`), written only while the node is
/// there with the box key `box_pubkey` it was sealed to (ARCH27 K2-11): a node fenced or given
/// another key after the read gets nothing.
pub fn block_key_sealed(block_id: i64, node_id: i64, box_pubkey: &str, sealed: &str) -> Stmt {
    Stmt::new(
        "insert or replace into block_keys(block_id, node_id, sealed_key) select ?, ?, ? where exists (select 1 from nodes where id = ? and box_pubkey = ?)",
        args![block_id, node_id, sealed, node_id, box_pubkey],
    )
}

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
