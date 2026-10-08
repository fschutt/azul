//! `azctl authority` (PLAN.md §18.10, D50): requests from police, prosecutors and courts, kept in
//! `authority_requests`: who asked, on what legal basis, for what (`scope`: drive, bucket, link ids),
//! by when, under a gag order or not, and what was decided and handed over. What exists to hand over
//! is little by design (§18.2): no names, no email, no IP logs, no payer-drive link, and contents are
//! end-to-end encrypted. Not legal advice (D41).

use azlin_proto::args;
use azlin_proto::hrana::Row;
use azlin_proto::time::{parse_iso, rfc3339};
use serde::Serialize;
use serde_json::{json, Value};

use super::config;
use super::control::Ctl;
use super::out::{self, Action};
use azinit::util::now;

const DAY: i64 = 86_400;

/// The notes every `show` and `respond` repeats (§18.10).
const LEGAL_NOTES: [&str; 3] = [
    "Hand over only what exists (§18.2): no names, no email addresses, no IP logs beyond RAM, no link between a payer and a drive (D37). Contents are end-to-end encrypted: Azlin holds no key to them.",
    "Deletion before the retention ends happens only by court order, recorded here (§18.1, D48); azctl has no command that purges early.",
    "Not legal advice: this process is part of the lawyer's review (§18.5, D41).",
];

/// Open ones first (deadline first, none last, then the oldest); the answered ones get sorted after.
const LIST_SQL: &str = "select * from authority_requests order by responded_at is not null, deadline is null, deadline, received_at";

const ADD_SQL: &str = "insert into authority_requests(received_at, authority, legal_basis, scope, deadline, gag_order, notes) values(?,?,?,?,?,?,?)";

const ADDED_SQL: &str =
    "select max(id) as id from authority_requests where authority = ? and received_at = ?";

const RESPOND_SQL: &str = "update authority_requests set decision = ?, provided = ?, responded_at = ?, notes = coalesce(?, notes) where id = ? and responded_at is null";

const DRIVE_SQL: &str =
    "select bucket, tier, status, created_at, period_until from drives where id = ?";

const MEMBERS_SQL: &str =
    "select count(*) as n from drive_members where drive = ? and removed_at is null";

const BUCKET_SQL: &str = "select block_id, quota_bytes, read_only, retention_days, created_at, deleted_at from buckets where name = ?";

const LINK_SQL: &str = "select bucket, object_key, created_at, expires_at, downloads, revoked_at from public_links where id = ?";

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
    if responded_at.is_some() {
        return ("answered", None);
    }
    match deadline {
        None => ("open", None),
        Some(d) if now > d => ("overdue", Some((d - now).div_euclid(DAY))),
        Some(d) => ("open", Some((d - now).div_euclid(DAY))),
    }
}

/// A deadline or receipt date: `YYYY-MM-DD` (the end of that day, UTC), a UTC time
/// (`YYYY-MM-DDTHH:MM:SSZ`), or unix seconds.
pub fn parse_when(s: &str) -> Option<i64> {
    let s = s.trim();
    if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) {
        return s.parse().ok();
    }
    let b = s.as_bytes();
    if b.len() == 10 && b[4] == b'-' && b[7] == b'-' {
        return parse_iso(&format!("{s}T23:59:59Z"));
    }
    parse_iso(s)
}

/// The ids a scope names (split at white space and commas), each with the kind it looks like:
/// `d_...` a drive, `d-...` a bucket, anything else a public link.
pub fn scope_ids(scope: &str) -> Vec<(String, &'static str)> {
    let words = scope.split(|c: char| c == ',' || c.is_whitespace());
    words
        .filter(|w| !w.is_empty())
        .map(|w| (w.to_string(), kind_of(w)))
        .collect()
}

fn kind_of(id: &str) -> &'static str {
    if id.starts_with("d_") {
        "drive"
    } else if id.starts_with("d-") {
        "bucket"
    } else {
        "link"
    }
}

/// The plan's legal notes for one request (§18.1, §18.2, §18.5), a missed deadline and a gag order
/// first.
pub fn notes(req: &RequestRow) -> Vec<String> {
    let mut out = Vec::new();
    if req.status == "overdue" {
        out.push(format!("The deadline passed on {}.", date(req.deadline)));
    }
    if req.gag_order {
        out.push("A gag order is on file: the customer is not told.".to_string());
    }
    out.extend(LEGAL_NOTES.iter().map(|n| n.to_string()));
    out
}

fn date(t: Option<i64>) -> String {
    t.map(rfc3339).unwrap_or_else(|| "-".to_string())
}

fn request_of(r: Row<'_>, now: i64) -> RequestRow {
    let responded_at = r.opt_i64("responded_at");
    let deadline = r.opt_i64("deadline");
    let (status, days_left) = status_of(responded_at, deadline, now);
    RequestRow {
        id: r.i64("id"),
        received_at: r.i64("received_at"),
        authority: r.str("authority"),
        legal_basis: r.str("legal_basis"),
        scope: r.str("scope"),
        deadline,
        gag_order: r.bool("gag_order"),
        decision: r.opt_str("decision"),
        provided: r.opt_str("provided"),
        responded_at,
        notes: r.opt_str("notes"),
        status: status.to_string(),
        days_left,
    }
}

/// `authority list [--all]`: the open ones (deadline first, then the oldest); `--all` the answered
/// ones after them (newest first). The summary counts every request.
pub async fn list_doc(ctl: &Ctl, all: bool) -> anyhow::Result<ListDoc> {
    let rows = ctl.client.query(LIST_SQL, vec![]).await?;
    let t = now();
    let every: Vec<RequestRow> = rows.iter().map(|r| request_of(r, t)).collect();
    let mut summary = Summary::default();
    for r in &every {
        match r.status.as_str() {
            "answered" => summary.answered += 1,
            "overdue" => summary.overdue += 1,
            _ => summary.open += 1,
        }
    }
    let (open, mut answered): (Vec<_>, Vec<_>) =
        every.into_iter().partition(|r| r.responded_at.is_none());
    let mut requests = open;
    if all {
        answered.sort_by(|a, b| b.responded_at.cmp(&a.responded_at));
        requests.extend(answered);
    }
    Ok(ListDoc {
        all,
        requests,
        summary,
    })
}

async fn request(ctl: &Ctl, id: i64) -> anyhow::Result<RequestRow> {
    let sql = "select * from authority_requests where id = ?";
    let rows = ctl.client.query(sql, args![id]).await?;
    let t = now();
    rows.first()
        .map(|r| request_of(r, t))
        .ok_or_else(|| out::err(out::NOT_FOUND, format!("no authority request {id}")))
}

/// The facts of one drive: tier, status, dates, how many members (never who pays, D37).
async fn drive_facts(ctl: &Ctl, id: &str) -> anyhow::Result<Option<Value>> {
    let rows = ctl.client.query(DRIVE_SQL, args![id]).await?;
    let Some(r) = rows.first() else {
        return Ok(None);
    };
    let members = ctl.client.query(MEMBERS_SQL, args![id]).await?;
    let n = members.first().map(|m| m.i64("n")).unwrap_or(0);
    Ok(Some(json!({
        "bucket": r.str("bucket"),
        "tier": r.str("tier"),
        "status": r.str("status"),
        "created_at": r.i64("created_at"),
        "period_until": r.opt_i64("period_until"),
        "members": n,
    })))
}

/// What exists for one id of a scope: only what we have (§18.2).
async fn holding(ctl: &Ctl, id: &str, kind: &'static str) -> anyhow::Result<Holding> {
    let facts = match kind {
        "drive" => drive_facts(ctl, id).await?,
        "bucket" => {
            let rows = ctl.client.query(BUCKET_SQL, args![id]).await?;
            rows.first().map(|r| {
                json!({
                    "block_id": r.i64("block_id"),
                    "quota_bytes": r.i64("quota_bytes"),
                    "read_only": r.bool("read_only"),
                    "retention_days": r.i64("retention_days"),
                    "created_at": r.i64("created_at"),
                    "deleted_at": r.opt_i64("deleted_at"),
                })
            })
        }
        _ => {
            let rows = ctl.client.query(LINK_SQL, args![id]).await?;
            rows.first().map(|r| {
                json!({
                    "bucket": r.str("bucket"),
                    "object_key": r.str("object_key"),
                    "created_at": r.i64("created_at"),
                    "expires_at": r.opt_i64("expires_at"),
                    "downloads": r.i64("downloads"),
                    "revoked_at": r.opt_i64("revoked_at"),
                })
            })
        }
    };
    let kind = if facts.is_none() && kind == "link" {
        "unknown"
    } else {
        kind
    };
    Ok(Holding {
        id: id.to_string(),
        kind: kind.to_string(),
        exists: facts.is_some(),
        facts,
    })
}

/// `authority show <id>`.
pub async fn show_doc(ctl: &Ctl, id: i64) -> anyhow::Result<ShowDoc> {
    let request = request(ctl, id).await?;
    let mut holdings = Vec::new();
    for (sid, kind) in scope_ids(&request.scope) {
        holdings.push(holding(ctl, &sid, kind).await?);
    }
    let notes = notes(&request);
    Ok(ShowDoc {
        request,
        holdings,
        notes,
    })
}

/// `--deadline` / `--received` as the operator typed it.
fn when_arg(flag: &str, value: &str) -> anyhow::Result<i64> {
    parse_when(value).ok_or_else(|| {
        let why = format!("{flag} {value}: YYYY-MM-DD, YYYY-MM-DDTHH:MM:SSZ or unix seconds");
        out::err(out::USAGE, why)
    })
}

/// `authority add ...`: a request received by letter, fax or mail (no question; `--dry-run` plans).
pub async fn add(ctl: &Ctl, o: &AddOpts, dry_run: bool) -> anyhow::Result<Action> {
    let (authority, basis, scope) = (o.authority.trim(), o.legal_basis.trim(), o.scope.trim());
    if authority.is_empty() || basis.is_empty() || scope.is_empty() {
        let why = "--authority, --legal-basis and --scope must not be empty";
        return Err(out::err(out::USAGE, why));
    }
    let deadline = match &o.deadline {
        Some(d) => Some(when_arg("--deadline", d)?),
        None => None,
    };
    let received_at = match &o.received {
        Some(d) => when_arg("--received", d)?,
        None => now(),
    };
    let summary = format!("Record a request of {authority} ({basis}) for {scope}");
    let mut a = Action::new("authority add", dry_run, summary);
    a.steps
        .push("record it in authority_requests, open until `authority respond`".into());
    if o.gag_order {
        let gag = "a gag order: the customer is not told";
        a.warnings.push(gag.into());
    }
    if deadline.is_some_and(|d| d < now()) {
        a.warnings.push("the deadline has passed already".into());
    }
    a.details = json!({
        "authority": authority,
        "legal_basis": basis,
        "scope": scope,
        "deadline": deadline,
        "gag_order": o.gag_order,
        "received_at": received_at,
        "notes": o.notes,
    });
    if dry_run {
        return Ok(a);
    }
    let fields = args![
        received_at,
        authority,
        basis,
        scope,
        deadline,
        o.gag_order,
        o.notes.clone()
    ];
    ctl.client.execute(ADD_SQL, fields).await?;
    let rows = ctl
        .client
        .query(ADDED_SQL, args![authority, received_at])
        .await?;
    let id = rows.first().map(|r| r.i64("id")).unwrap_or(0);
    let detail = format!("#{id} {authority}");
    ctl.rollout_log("ctl", "authority-add", Some(&detail))
        .await?;
    a.finish(json!({ "id": id }));
    Ok(a)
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
    let req = request(ctl, id).await?;
    if let Some(at) = req.responded_at {
        let why = format!("authority request {id} was answered on {}", rfc3339(at));
        return Err(out::err(out::REFUSED, why));
    }
    let (decision, provided) = (decision.trim(), provided.trim());
    if decision.is_empty() || provided.is_empty() {
        let why = "--decision and --provided must not be empty";
        return Err(out::err(out::USAGE, why));
    }
    let summary = format!(
        "Record the response to request #{id} of {}: {decision}",
        req.authority
    );
    let mut a = Action::new("authority respond", dry_run, summary);
    a.steps.push(format!(
        "record on request #{id}: decision \"{decision}\", handed over \"{provided}\", answered now"
    ));
    a.warnings.extend(self::notes(&req));
    a.details = json!({
        "id": id,
        "authority": req.authority,
        "decision": decision,
        "provided": provided,
        "gag_order": req.gag_order,
        "deadline": req.deadline,
        "overdue": req.status == "overdue",
    });
    if dry_run {
        return Ok(a);
    }
    let question = format!("record the response to request #{id} ({decision})?");
    anyhow::ensure!(config::confirm(&question, yes)?, "cancelled");
    let t = now();
    let note = notes.map(str::trim).filter(|n| !n.is_empty());
    let n = ctl
        .client
        .execute(RESPOND_SQL, args![decision, provided, t, note, id])
        .await?;
    if n == 0 {
        let why = format!("authority request {id} was answered meanwhile");
        return Err(out::err(out::REFUSED, why));
    }
    let detail = format!("#{id} {decision}");
    ctl.rollout_log("ctl", "authority-respond", Some(&detail))
        .await?;
    a.finish(json!({ "responded_at": t }));
    Ok(a)
}

pub fn list_text(doc: &ListDoc) -> String {
    let s = &doc.summary;
    let mut out = format!(
        "authority requests: {} open, {} overdue, {} answered\n",
        s.open, s.overdue, s.answered
    );
    for r in &doc.requests {
        let left = match r.days_left {
            Some(d) if d < 0 => format!("{} day(s) late", -d),
            Some(d) => format!("{d} day(s) left"),
            None => "-".to_string(),
        };
        let gag = if r.gag_order { ", GAG ORDER" } else { "" };
        out.push_str(&format!(
            "#{:<4} {:<8} {} ({}), scope {}, deadline {} ({left}){gag}\n",
            r.id,
            r.status,
            r.authority,
            r.legal_basis,
            r.scope,
            date(r.deadline)
        ));
    }
    out
}

pub fn show_text(doc: &ShowDoc) -> String {
    let r = &doc.request;
    let gag = if r.gag_order { "yes" } else { "no" };
    let mut out = format!(
        "authority request #{} ({}): {} ({})\n",
        r.id, r.status, r.authority, r.legal_basis
    );
    out.push_str(&format!(
        "  received {}, deadline {}, gag order {gag}\n  scope: {}\n",
        date(Some(r.received_at)),
        date(r.deadline),
        r.scope
    ));
    if let Some(d) = &r.decision {
        out.push_str(&format!(
            "  decision: {d}; handed over: {} ({})\n",
            r.provided.clone().unwrap_or_default(),
            date(r.responded_at)
        ));
    }
    for h in &doc.holdings {
        let facts = match &h.facts {
            Some(f) => f.to_string(),
            None => "nothing held".to_string(),
        };
        out.push_str(&format!("  {} {}: {facts}\n", h.kind, h.id));
    }
    for n in &doc.notes {
        out.push_str(&format!("  note: {n}\n"));
    }
    out
}
