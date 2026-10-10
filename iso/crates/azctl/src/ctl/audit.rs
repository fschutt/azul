//! `azctl audit`: the operator's actions (`rollout_log`), every one of a window, newest first
//! (REVIEW-AZCTL-2026-10 "Coverage"): who did what and when, beside the logs of the nodes.

use azlin_proto::args;
use azlin_proto::hrana::{Rows, Stmt};
use serde::Serialize;

use super::control::Ctl;

/// The entries one answer carries at most (the newest).
pub const AUDIT_CAP: usize = 1000;

/// `audit [--days N] [--action <prefix>]`.
#[derive(Debug, Clone, Serialize)]
pub struct AuditDoc {
    pub days: i64,
    pub action: Option<String>,
    pub entries: Vec<AuditEntry>,
    /// More entries than [`AUDIT_CAP`] fall in the window: the oldest are left out.
    pub truncated: bool,
}

/// One `rollout_log` row.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AuditEntry {
    pub at: i64,
    pub actor: String,
    pub action: String,
    pub detail: Option<String>,
}

/// `value` for a `like ... escape '\'` that matches it literally.
fn like_literal(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        if matches!(c, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The query of the last `days` days (one more row than [`AUDIT_CAP`], to know it was cut),
/// only actions starting with `action` when given.
pub fn audit_query(days: i64, action: Option<&str>, now: i64) -> Stmt {
    let since = now.saturating_sub(days.max(0).saturating_mul(86_400));
    let limit = AUDIT_CAP + 1;
    match action.map(str::trim).filter(|a| !a.is_empty()) {
        Some(prefix) => Stmt::new(
            format!("select at, actor, action, detail from rollout_log where at >= ? and action like ? escape '\\' order by at desc, id desc limit {limit}"),
            args![since, format!("{}%", like_literal(prefix))],
        ),
        None => Stmt::new(
            format!("select at, actor, action, detail from rollout_log where at >= ? order by at desc, id desc limit {limit}"),
            args![since],
        ),
    }
}

/// The document of the rows [`audit_query`] answered.
pub fn audit_doc(rows: &Rows, days: i64, action: Option<&str>) -> AuditDoc {
    let entries: Vec<AuditEntry> = rows
        .iter()
        .take(AUDIT_CAP)
        .map(|r| AuditEntry {
            at: r.i64("at"),
            actor: r.str("actor"),
            action: r.str("action"),
            detail: r.opt_str("detail"),
        })
        .collect();
    AuditDoc {
        days,
        action: action.map(String::from),
        truncated: rows.len() > AUDIT_CAP,
        entries,
    }
}

/// `azctl audit`.
pub async fn audit(ctl: &Ctl, days: i64, action: Option<&str>) -> anyhow::Result<AuditDoc> {
    let q = audit_query(days, action, azinit::util::now());
    let mut r = ctl.client.execute_many(&[q]).await?;
    let rows = r.pop().unwrap_or_default();
    Ok(audit_doc(&rows, days, action))
}

pub fn audit_text(d: &AuditDoc) -> String {
    let mut out = format!(
        "{} operator action(s) in the last {} day(s){}\n",
        d.entries.len(),
        d.days,
        d.action
            .as_deref()
            .map(|a| format!(" starting with {a}"))
            .unwrap_or_default()
    );
    for e in &d.entries {
        out.push_str(&format!(
            "  {}  {:<6} {:<24} {}\n",
            azlin_proto::time::rfc3339(e.at),
            e.actor,
            e.action,
            e.detail.as_deref().unwrap_or("")
        ));
    }
    if d.truncated {
        out.push_str(&format!(
            "  (the newest {AUDIT_CAP}; --days or --action narrows it)\n"
        ));
    }
    out
}
