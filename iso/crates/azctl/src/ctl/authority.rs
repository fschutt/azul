//! `azctl authority` (PLAN.md §18.10, D50): requests from police, prosecutors and courts, kept in
//! `authority_requests`: who asked, on what legal basis, for what (`scope`: drive, bucket, link ids),
//! by when, under a gag order or not, and what was decided and handed over. What exists to hand over
//! is little by design (§18.2): no names, no email, no IP logs, no payer-drive link, and contents are
//! end-to-end encrypted. Not legal advice (D41).

use serde::Serialize;
use serde_json::Value;

use super::control::Ctl;
use super::out::Action;

/// One `authority_requests` row with its status.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct RequestRow {
    pub id: i64,
    pub received_at: i64,
    pub authority: String,
    pub legal_basis: String,
    pub scope: String,
    pub deadline: Option<i64>,
    pub gag_order: bool,
    pub decision: Option<String>,
    pub provided: Option<String>,
    pub responded_at: Option<i64>,
    pub notes: Option<String>,
    /// `open` | `overdue` | `answered`.
    pub status: String,
    /// Whole days until the deadline (negative when overdue); none without one, or once answered.
    pub days_left: Option<i64>,
}

/// The counts by status (disjoint: an overdue request is not counted as open).
#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
pub struct Summary {
    pub open: i64,
    pub overdue: i64,
    pub answered: i64,
}

/// `authority list [--all]`.
#[derive(Debug, Clone, Serialize)]
pub struct ListDoc {
    pub all: bool,
    pub requests: Vec<RequestRow>,
    pub summary: Summary,
}

/// What we hold for one id of a request's scope.
#[derive(Debug, Clone, Serialize)]
pub struct Holding {
    pub id: String,
    /// `drive` | `bucket` | `link` | `unknown`.
    pub kind: String,
    pub exists: bool,
    pub facts: Option<Value>,
}

/// `authority show <id>`.
#[derive(Debug, Clone, Serialize)]
pub struct ShowDoc {
    pub request: RequestRow,
    pub holdings: Vec<Holding>,
    pub notes: Vec<String>,
}

/// What `authority add` records.
#[derive(Debug, Clone, Default)]
pub struct AddOpts {
    pub authority: String,
    pub legal_basis: String,
    pub scope: String,
    pub deadline: Option<String>,
    pub gag_order: bool,
    pub notes: Option<String>,
    pub received: Option<String>,
}

/// `(status, days_left)` of a request at `now`.
pub fn status_of(
    responded_at: Option<i64>,
    deadline: Option<i64>,
    now: i64,
) -> (&'static str, Option<i64>) {
    todo!("status_of({responded_at:?}, {deadline:?}, {now})")
}

/// A deadline or receipt date: `YYYY-MM-DD` (the end of that day, UTC), an RFC 3339 time, or unix
/// seconds.
pub fn parse_when(s: &str) -> Option<i64> {
    todo!("parse_when({s})")
}

/// The ids a scope names (split at white space and commas), each with the kind it looks like:
/// `d_...` a drive, `d-...` a bucket, anything else a public link.
pub fn scope_ids(scope: &str) -> Vec<(String, &'static str)> {
    todo!("scope_ids({scope})")
}

/// The plan's legal notes for one request (§18.1, §18.2, §18.5).
pub fn notes(req: &RequestRow) -> Vec<String> {
    todo!("notes({})", req.id)
}

/// `authority list [--all]`.
pub async fn list_doc(ctl: &Ctl, all: bool) -> anyhow::Result<ListDoc> {
    todo!("list_doc({}, {all})", ctl.env)
}

/// `authority show <id>`.
pub async fn show_doc(ctl: &Ctl, id: i64) -> anyhow::Result<ShowDoc> {
    todo!("show_doc({}, {id})", ctl.env)
}

/// `authority add ...`: a request received by letter, fax or mail (no question; `--dry-run` plans).
pub async fn add(ctl: &Ctl, o: &AddOpts, dry_run: bool) -> anyhow::Result<Action> {
    todo!("add({}, {}, {dry_run})", ctl.env, o.authority)
}

/// `authority respond <id> --decision .. --provided .. [--notes ..]` (asks first).
pub async fn respond(
    ctl: &Ctl,
    id: i64,
    decision: &str,
    provided: &str,
    notes: Option<&str>,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    todo!(
        "respond({}, {id}, {decision}, {provided}, {notes:?}, {yes}, {dry_run})",
        ctl.env
    )
}

pub fn list_text(doc: &ListDoc) -> String {
    todo!("list_text({})", doc.requests.len())
}

pub fn show_text(doc: &ShowDoc) -> String {
    todo!("show_text({})", doc.request.id)
}
