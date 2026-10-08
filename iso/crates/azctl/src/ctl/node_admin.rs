//! `azctl secrets rotate node-admin <node>|--all` and `azctl secrets anchor <node>|--all` (PLAN.md
//! §7.2, §4.9, §18.9, X26): changes a node accepts only through its admin endpoint and its CURRENT
//! admin token, never through Turso.
//!
//! The rotation never loses both tokens: the new one waits in the keychain beside the current one
//! (`<env>/node/<name>/admin-token-next`; dev: dev.json) before the node is asked; the node persists
//! the new hash in node.toml first and answers; azctl checks that the new token works, and only then
//! replaces the keychain entry. Whatever leaves the outcome open keeps both, and the next run asks
//! the node which one it takes.

use super::config::CtlConfig;
use super::out::Action;

/// What to do after the node answered `POST /admin/admin-token`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AfterPost {
    /// The node took the new token: check it, then replace the keychain entry.
    Promote,
    /// The node did not take it (a bad request, a wrong current token, a release without the
    /// endpoint, node.toml unchanged): drop the new token, keep the current one.
    DiscardNext(String),
    /// The outcome is open (no answer, a server error, init too slow): keep both; the next run asks.
    KeepBoth(String),
}

/// Which of the two tokens a node takes (an interrupted rotation).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resume {
    Current,
    Pending,
    Neither,
}

/// `status`: the node's HTTP status (none: no answer); `body`: what it said.
pub fn after_post(status: Option<u16>, body: &str) -> AfterPost {
    todo!("after_post({status:?}, {})", body.len())
}

/// Which token to keep, from whether the node takes the current and the pending one.
pub fn resume(current_ok: bool, pending_ok: bool) -> Resume {
    todo!("resume({current_ok}, {pending_ok})")
}

/// A new admin token: 24 random bytes, base64url (as `node add` makes them).
pub fn new_token() -> String {
    todo!("new_token")
}

/// `secrets rotate node-admin <node>|--all`.
pub async fn rotate(
    cfg: &CtlConfig,
    env: &str,
    node: Option<&str>,
    all: bool,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    todo!(
        "rotate({}, {env}, {node:?}, {all}, {yes}, {dry_run})",
        cfg.env
    )
}

/// `secrets anchor <node>|--all`: the keychain's token-master generation as the node's anchor.
pub async fn anchor(
    cfg: &CtlConfig,
    env: &str,
    node: Option<&str>,
    all: bool,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    todo!(
        "anchor({}, {env}, {node:?}, {all}, {yes}, {dry_run})",
        cfg.env
    )
}
