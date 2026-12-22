//! The answers of the credits routes that come from a ledger.

use azlin_contract::credits::{
    AutoWire, CreditsRefusal, CreditsStatus, LimitWire, NoticeWire, ProjectLimitWire, RunCostWire,
};
use azlin_contract::Currency;

use crate::{
    day::Day,
    ledger::{AutoStop, Ledger, LimitView, StorageMode},
    refusal::Refusal,
    rule::StorageRule,
};

/// The latest charged runs a status lists.
pub const MOST_RUNS: usize = 20;

/// Who looks at the account.
#[derive(Debug, Clone, Copy)]
pub struct Viewer<'a> {
    pub device: &'a str,
    pub owner: bool,
}

fn limit(v: &LimitView) -> LimitWire {
    LimitWire { monthly_micros: v.limit.monthly.0, on: v.limit.on, used_micros: v.used.0 }
}

/// `GET /v1/credits/status`: a member sees its own limit, an owner machine every member's.
#[must_use]
pub fn status_answer(l: &Ledger, today: Day, runs: Vec<RunCostWire>, viewer: Viewer<'_>, rule: &StorageRule) -> CreditsStatus {
    let s = l.status(today);
    let named = |list: &[(String, LimitView)]| -> Vec<ProjectLimitWire> {
        list.iter().map(|(name, v)| ProjectLimitWire { name: name.clone(), limit: limit(v) }).collect()
    };
    let mut members = named(&s.members);
    members.retain(|m| viewer.owner || m.name == viewer.device);
    let a = l.auto();
    let set = a.rule.amount.0 > 0;
    CreditsStatus {
        currency: s.currency.as_str().to_string(),
        month: s.month.to_string(),
        balance_micros: s.balance.0,
        held_micros: s.held.0,
        owed_micros: s.owed.0,
        available_micros: s.available.0,
        account: limit(&s.account),
        projects: named(&s.projects),
        storage_writable: s.storage_writable,
        last_runs: runs,
        members,
        notices: notices(l, rule),
        auto: set.then(|| AutoWire {
            on: a.rule.on,
            below_micros: a.rule.below.0,
            amount_micros: a.rule.amount.0,
            month_max_micros: a.rule.month_max.0,
            month_micros: l.auto_charged(today).0,
        }),
    }
}

/// What the account's people have to know now.
#[must_use]
pub fn notices(l: &Ledger, rule: &StorageRule) -> Vec<NoticeWire> {
    let mut out = Vec::new();
    if let Some(why) = l.auto().stopped {
        let message = match why {
            AutoStop::Failed => "The last automatic top-up failed, so it is switched off.",
            AutoStop::MoneyBack => "Money of this account went back, so the automatic top-up is switched off.",
        };
        out.push(NoticeWire {
            kind: "auto_off".into(),
            message: message.into(),
            days_left: None,
        });
    }
    let days = l.unpaid_days();
    if l.unpaid() && days > 0 {
        let left = rule.days_left(days);
        let (kind, message) = if left == 0 {
            ("storage_archived", "The stored files are in offline storage. A top-up brings them back.".to_string())
        } else {
            let kind = if days >= rule.remind_after { "storage_reminder" } else { "storage_read_only" };
            (kind, format!("No credit: storage is read-only. The files go to offline storage in {left} days."))
        };
        out.push(NoticeWire { kind: kind.into(), message, days_left: Some(left) });
    }
    out
}

/// The word of a storage mode on the wire.
#[must_use]
pub fn storage_word(mode: StorageMode) -> &'static str {
    match mode {
        StorageMode::Writable => "writable",
        StorageMode::ReadOnly => "read_only",
        StorageMode::Archived => "archived",
    }
}

/// The status and the body a refused event is answered with.
#[must_use]
pub fn refusal_answer(r: &Refusal, currency: &Currency) -> (u16, CreditsRefusal) {
    let (status, code) = match r {
        Refusal::Spend { .. } => (402, "spend_limit"),
        Refusal::OwnerOnly { .. } | Refusal::AutoOwnerOnly => (403, "owner_only"),
        Refusal::UnknownHold { .. } => (409, "hold_closed"),
        Refusal::Currency { .. } => (409, "other_currency"),
        Refusal::RefundAboveAvailable { .. } => (409, "above_available"),
        Refusal::AutoNotDue => (409, "not_due"),
        Refusal::Full { .. } => (429, "full"),
        Refusal::LimitTooHigh { .. } | Refusal::BadName { .. } | Refusal::AutoAmounts | Refusal::Overflow => (400, "refused"),
    };
    (status, CreditsRefusal { code: code.to_string(), message: r.message(currency) })
}
