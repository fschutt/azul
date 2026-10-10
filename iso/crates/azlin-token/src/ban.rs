//! Abuse: a drive banned with a grace period (CONTRACT ban v1). `azctl drives ban` writes the
//! ban (its reason, the end of its grace, MAC'd by a token master) with [`ban_drive`]; the token
//! server then answers every refresh with read-only credentials that end with the grace at the
//! latest, names the ban in the drive's status, refuses new members, keys and restores, and once
//! the grace is over gives no credentials at all; its tick marks the bucket deleted then, so the
//! cancelled drives' rule purges it 30 days later (PLAN.md §18.1). A ban whose MAC does not
//! verify is no ban: a database writer can neither ban a drive nor change a ban.

use azlin_proto::hrana::{Client, HranaError, HttpPost, Row};
use azlin_proto::master::MasterKey;

use crate::{ApiResult, Request, Response, Service};

/// The longest reason, in characters (the app shows it: "due to <reason>, your account has been
/// banned, but you have <n> hours to migrate your stuff").
pub const REASON_MAX_CHARS: usize = 300;
/// The longest grace, in hours.
pub const MAX_GRACE_HOURS: i64 = 30 * 24;
/// A banned drive's credentials last at most this long (and never past the grace): a link
/// presigned with them during the grace dies within the hour.
pub const CRED_SECS: i64 = 3600;
/// What the reason of a link block a ban makes starts with (an unban lifts these only).
pub const LINK_BLOCK_PREFIX: &str = "ban: ";

/// A drive's ban, its MAC verified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ban {
    pub reason: String,
    /// The end of the grace (unix seconds): reads until then, nothing after.
    pub until: i64,
}

impl Ban {
    /// Whether the grace is over.
    pub fn locked(&self, now: i64) -> bool {
        now >= self.until
    }
}

/// The ban of drive `drive` in its row (`ban_reason`, `ban_until`, `ban_mac`), when a master of
/// `held` MAC'd it.
pub fn ban_of(row: &Row<'_>, drive: &str, held: &[MasterKey]) -> Option<Ban> {
    let _ = (row, drive, held);
    None
}

/// A ban's reason as the app shows it: trimmed, 1 to [`REASON_MAX_CHARS`] characters, one line.
pub fn reason_ok(reason: &str) -> Result<String, String> {
    let _ = reason;
    Err("not built yet".into())
}

/// Writes the ban of drive `drive` (bucket `bucket`), MAC'd by `master`, and cuts its links:
/// every credential issued before `now` (a signed `revocations` row: presigned links die with
/// them), its long-lived keys, its public links. `azctl drives ban` adds the link blocks of its
/// share manifests (it lists the bucket).
pub async fn ban_drive<H: HttpPost>(
    db: &Client<H>,
    master: &MasterKey,
    drive: &str,
    bucket: &str,
    reason: &str,
    until: i64,
    now: i64,
) -> Result<(), HranaError> {
    let _ = (db, master, drive, bucket, reason, until, now);
    Ok(())
}

/// Lifts the ban of drive `drive`: its fields cleared, the link blocks it made lifted (signed),
/// its bucket back from deleted when the end of the grace marked it so (before the 30 days).
pub async fn unban_drive<H: HttpPost>(
    db: &Client<H>,
    master: &MasterKey,
    drive: &str,
    bucket: &str,
    now: i64,
) -> Result<(), HranaError> {
    let _ = (db, master, drive, bucket, now);
    Ok(())
}

/// The tick: every ban whose grace is over and whose bucket is not marked deleted yet - the
/// bucket marked deleted at the grace's end (signed), every credential cut, the drive's log.
pub async fn lock_bans<H: HttpPost>(svc: &Service<H>, now: i64) -> Result<(), Response> {
    let _ = (svc, now);
    Ok(())
}

/// `POST /v1/drives/{id}/ban {"reason", "grace_secs"}` (dev servers only, like `read_only`): the
/// ban `azctl drives ban` writes, for the conformance suite.
pub async fn dev_ban<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    req: &Request,
    now: i64,
) -> ApiResult {
    let _ = (svc, id, req, now);
    Err(Response::error(404, "not_found", "no such route"))
}

/// `POST /v1/drives/{id}/unban` (dev servers only).
pub async fn dev_unban<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    req: &Request,
    now: i64,
) -> ApiResult {
    let _ = (svc, id, req, now);
    Err(Response::error(404, "not_found", "no such route"))
}

#[cfg(test)]
#[path = "tests/ban_tests.rs"]
mod tests;
