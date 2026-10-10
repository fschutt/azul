//! `azctl drives` (CONTRACT ban v1): ban a drive with a grace period - its share links and
//! presigned links stop at once, it reads (and never writes) until the grace ends, then it locks
//! and the cancelled drives' rule deletes it -, lift a ban, and delete the objects behind a
//! reported share link (an encrypted drive's operator never sees names: the link's share key
//! opens its manifest, which names the objects by id). Every call goes to the drive's log
//! (`lockdown_log`, what `incident drive` shows) with the operator, and to `rollout_log`.

use azlin_proto::share::{self, ShareLink};

/// The longest list of keys one `delete-objects` takes.
pub const MAX_KEYS: usize = 1000;

/// A grace in hours: 0 (it locks at once) to `azlin_token::ban::MAX_GRACE_HOURS`.
pub fn grace_ok(hours: i64) -> Result<i64, String> {
    let _ = hours;
    Err("not built yet".into())
}

/// The share manifests among a bucket's `keys` (`.azlin/shares/<id>.azs`).
pub fn manifests_in(keys: &[String]) -> Vec<String> {
    let _ = keys;
    Vec::new()
}

/// The share a reported `link` names, when it is one of `bucket`'s.
pub fn share_target(link: &str, bucket: &str) -> Result<ShareLink, String> {
    let _ = (link, bucket);
    share::parse_link("").map_err(|e| e.to_string())
}

/// `--key` values: trimmed, each once, 1 to [`MAX_KEYS`].
pub fn keys_ok(keys: &[String]) -> Result<Vec<String>, String> {
    let _ = keys;
    Err("not built yet".into())
}

/// Who runs this, as the drive's log names them: `ctl:<login>`.
pub fn operator() -> String {
    String::new()
}

#[cfg(test)]
#[path = "drives_tests.rs"]
mod tests;
