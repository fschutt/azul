//! The account policy (V7): what the token server does to a drive whose paid period ran out
//! (a plan that expired, a payment that failed), that is over its quota, idle, or banned for
//! abuse. None of them deletes a customer's data on its own; only the owner's own word does.
//!
//! - **Unpaid:** the period ends, then [`GRACE_SECS`] of grace, then the drive is read-only: reads
//!   and the owner's deletes still work, writes wait for a payment. Each step is a numbered notice
//!   in every refresh and in the drive's info, and the step to read-only is in the drive's log.
//!   When the read-only time of the contract is over, the drive is locked
//!   (`archive::lock_lapsed`): nothing is read or written, and the operator may move its files to
//!   one offline copy by hand, a move that keeps every file (`azctl archive`). Its owner who
//!   proves it is theirs and pays gets it back. No time of keeping is promised, and nothing
//!   deletes an archive on its own (the owner, 2026-10-29).
//! - **Over quota, or a smaller plan:** the nodes refuse the writes that do not fit; reads and
//!   deletes go on. No tier change lowers a drive's quota here, and no usage counter changes a
//!   drive's status, so a counter that lags can never push an active drive anywhere. Only a
//!   share the drive itself accepts takes its cap from its quota (shares.rs), until it ends.
//! - **Idle:** an idle device's token family is forgotten (the device signs in again with the
//!   recovery code); the drive and its data stay.
//! - **Abuse:** only a ban an operator wrote (MAC'd by a token master: a human decision with a
//!   reason and a grace, `azctl drives ban`) ends in deletion: read-only through the grace, then
//!   locked, then purged by the nodes [`BAN_PURGE_SECS`] later unless the operator lifts it.
//!
//! - **Closed by its owner** (`close.rs`): signed with the drive's recovery key, called off by any device for 14 days, then
//!   erased. Not paying is never a closing.
//!
//! The only other rows marked deleted are pool drives nobody ever took (no data). The policy tests
//! hold every path to this, and fail when a new one appears.

use serde_json::{json, Value as J};

use crate::ban::Ban;

/// Grace after the paid period before the drive turns read-only: the contract's, which the
/// apps show too.
pub const GRACE_SECS: azlin_proto::units::Secs = crate::drives::READ_ONLY_GRACE_SECS;
/// How long before the period ends the first notice shows.
pub const ENDS_SOON_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(7 * 86_400);
/// How long after a ban's grace the nodes purge its bucket (the cancelled drives' rule,
/// D48): the time an operator has to lift a mistaken ban.
pub const BAN_PURGE_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(30 * 86_400);

/// One notice of the policy, numbered in the order a drive meets them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// 1, 2, 3 ...: the app shows "notice 2" and so on, so a customer can tell how far it went.
    pub n: u32,
    /// `period_ends_soon`, `period_ended`, `read_only`, `archived`, `banned`, `ban_locked`.
    pub kind: &'static str,
    /// When this step began.
    pub since: i64,
    /// What comes next, and when: the next step, or none.
    pub next: Option<(&'static str, i64)>,
}

/// Whether an active drive turns read-only now: unpaid past its grace.
pub fn read_only_due(status: &str, period_until: Option<i64>, now: i64) -> bool {
    status == "active" && period_until.is_some_and(|p| now > p.saturating_add(GRACE_SECS.to_i64()))
}

/// The notices of a drive at `now`, every step it has reached so far, oldest first.
pub fn notices(
    status: &str,
    period_until: Option<i64>,
    ban: Option<&Ban>,
    now: i64,
) -> Vec<Notice> {
    let mut out = Vec::new();
    if let Some(b) = ban {
        // a ban speaks for itself: its reason and its end are in the answer's ban fields
        out.push(Notice {
            n: 1,
            kind: "banned",
            since: now.min(b.until),
            next: Some(("ban_locked", b.until)),
        });
        if b.locked(now) {
            out.push(Notice {
                n: 2,
                kind: "ban_locked",
                since: b.until,
                next: Some(("purged", b.until.saturating_add(BAN_PURGE_SECS.to_i64()))),
            });
        }
        return out;
    }
    // a pool drive nobody took yet has no period of its own to speak of
    if status == "pool" {
        return out;
    }
    let Some(p) = period_until else {
        return out;
    };
    let read_only_at = p.saturating_add(GRACE_SECS.to_i64());
    if now >= p.saturating_sub(ENDS_SOON_SECS.to_i64()) {
        out.push(Notice {
            n: 1,
            kind: "period_ends_soon",
            since: p.saturating_sub(ENDS_SOON_SECS.to_i64()),
            next: Some(("period_ended", p)),
        });
    }
    if now >= p {
        out.push(Notice {
            n: 2,
            kind: "period_ended",
            since: p,
            next: Some(("read_only", read_only_at)),
        });
    }
    if now > read_only_at || status == "read_only" {
        // read-only waits for a payment; past the read-only time the drive is locked and its
        // files moved to one offline copy
        out.push(Notice {
            n: 3,
            kind: "read_only",
            since: read_only_at.min(now),
            next: Some((
                "archived",
                read_only_at.saturating_add(azlin_contract::READ_ONLY_SECS),
            )),
        });
    }
    out
}

/// The notice of a locked drive (the step after read-only), since the day it was locked. Nothing
/// comes next on its own: its owner who proves it and pays gets it back.
pub fn locked_notices(locked_at: i64) -> Vec<Notice> {
    vec![Notice {
        n: 4,
        kind: "archived",
        since: locked_at,
        next: None,
    }]
}

/// The notices as an answer carries them (`notices`).
pub fn notices_json(notices: &[Notice]) -> J {
    J::Array(
        notices
            .iter()
            .map(|x| {
                json!({
                    "n": x.n,
                    "kind": x.kind,
                    "since": azlin_proto::time::rfc3339(x.since),
                    "next": x.next.map(|(k, at)| json!({"kind": k, "at": azlin_proto::time::rfc3339(at)})),
                })
            })
            .collect(),
    )
}

/// The promise to an unpaid drive's owner, in the words every text that states it uses: the
/// contract's ([`azlin_contract::unpaid_promise`], the apps' strings say the same), its days
/// from the contract's constants: "14 days after the paid period ends, the drive becomes
/// read-only. 90 days after that (day 104), it is locked and its files are moved to one offline
/// copy. Paying restores them." No time of keeping the copy is promised (the owner, 2026-10-29).
/// The documents that state it are checked against this (policy_tests).
pub fn unpaid_promise() -> String {
    azlin_contract::unpaid_promise()
}

/// The detail of the drive log's `read_only` entry: why, and since when.
pub fn read_only_detail(period_until: i64) -> String {
    format!(
        "unpaid since {}; the {}-day grace is over; reads and deletes go on, writes wait for a payment",
        azlin_proto::time::rfc3339(period_until),
        GRACE_SECS.to_i64() / 86_400
    )
}
