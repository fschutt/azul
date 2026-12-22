//! The stored form of a ledger: one JSON text beside its journal. The sources of applied events
//! are not in it - the journal has every one, and [`crate::Ledger::note_applied`] tells the ledger
//! about the one at hand.

use std::collections::BTreeMap;

use azlin_contract::Currency;
use serde::{Deserialize, Serialize};

use crate::{
    amount::Micros,
    day::{Day, Month},
    ledger::{Auto, AutoCharge, AutoRule, AutoStop, ByMonth, Hold, HoldId, Ledger, Limit, Source, Spend},
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SpendText {
    monthly: u64,
    on: bool,
    /// Year, month, amount.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    spent: Vec<(u32, u32, u64)>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct HoldText {
    id: u64,
    source: String,
    job: String,
    project: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    member: Option<String>,
    cap: u64,
    day: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AutoText {
    on: bool,
    below: u64,
    amount: u64,
    month_max: u64,
    /// `failed` or `money_back`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stopped: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    charged: Vec<(u32, u32, u64)>,
    /// Source, amount, year, month.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending: Option<(String, u64, u32, u32)>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Text {
    v: u32,
    currency: String,
    paid: bool,
    balance: u64,
    held: u64,
    owed: u64,
    account: SpendText,
    projects: BTreeMap<String, SpendText>,
    members: BTreeMap<String, SpendText>,
    holds: Vec<HoldText>,
    next_hold: u64,
    next_seq: u64,
    auto: AutoText,
    stores: bool,
    unpaid_days: u32,
    unpaid_day: Option<u32>,
}

fn months(m: &ByMonth) -> Vec<(u32, u32, u64)> {
    m.0.iter().map(|(m, a)| (m.year, m.month, a.0)).collect()
}

fn by_month(list: Vec<(u32, u32, u64)>) -> ByMonth {
    ByMonth(list.into_iter().map(|(year, month, a)| (Month { year, month }, Micros(a))).collect())
}

fn spend_text(s: &Spend) -> SpendText {
    SpendText { monthly: s.limit.monthly.0, on: s.limit.on, spent: months(&s.spent) }
}

fn spend(t: SpendText) -> Spend {
    Spend { limit: Limit { monthly: Micros(t.monthly), on: t.on }, spent: by_month(t.spent) }
}

/// The ledger as text.
#[must_use]
pub fn save(l: &Ledger) -> String {
    let r = l.auto.rule;
    let text = Text {
        v: 1,
        currency: l.currency.as_str().to_string(),
        paid: l.paid,
        balance: l.balance.0,
        held: l.held.0,
        owed: l.owed.0,
        account: spend_text(&l.account),
        projects: l.projects.iter().map(|(n, s)| (n.clone(), spend_text(s))).collect(),
        members: l.members.iter().map(|(n, s)| (n.clone(), spend_text(s))).collect(),
        holds: l
            .holds
            .values()
            .map(|h| HoldText {
                id: h.id.0,
                source: h.source.0.clone(),
                job: h.job.clone(),
                project: h.project.clone(),
                member: h.member.clone(),
                cap: h.cap.0,
                day: h.day.0,
            })
            .collect(),
        next_hold: l.next_hold,
        next_seq: l.next_seq,
        auto: AutoText {
            on: r.on,
            below: r.below.0,
            amount: r.amount.0,
            month_max: r.month_max.0,
            stopped: l.auto.stopped.map(|why| match why {
                AutoStop::Failed => "failed".to_string(),
                AutoStop::MoneyBack => "money_back".to_string(),
            }),
            charged: months(&l.auto.charged),
            pending: l.auto.pending.as_ref().map(|p| (p.source.0.clone(), p.amount.0, p.month.year, p.month.month)),
        },
        stores: l.stores,
        unpaid_days: l.unpaid_days,
        unpaid_day: l.unpaid_day.map(|d| d.0),
    };
    // numbers, texts and lists with text keys: this always serializes, and a reader refuses ""
    serde_json::to_string(&text).unwrap_or_default()
}

/// Reads a stored ledger and checks what it says of itself: the holds add up to what is held, and
/// the balance covers them.
///
/// # Errors
/// What does not fit, without a value of the account.
pub fn load(text: &str) -> Result<Ledger, String> {
    let t: Text = serde_json::from_str(text).map_err(|e| format!("a stored ledger does not read (column {})", e.column()))?;
    if t.v != 1 {
        return Err(format!("a stored ledger is of version {}", t.v));
    }
    let mut l = Ledger::new(Currency::parse(&t.currency).map_err(|_| "a stored ledger has no currency")?);
    for h in t.holds {
        let id = HoldId(h.id);
        let source = Source(h.source);
        let hold = Hold { id, source: source.clone(), job: h.job, project: h.project, member: h.member, cap: Micros(h.cap), day: Day(h.day) };
        if h.id >= t.next_hold || l.open.insert(source, id).is_some() || l.holds.insert(id, hold).is_some() {
            return Err("a stored ledger has a hold twice".to_string());
        }
    }
    let caps: u128 = l.holds.values().map(|h| u128::from(h.cap.0)).sum();
    if caps != u128::from(t.held) || t.held > t.balance {
        return Err("a stored ledger's holds do not add up".to_string());
    }
    l.paid = t.paid;
    l.balance = Micros(t.balance);
    l.held = Micros(t.held);
    l.owed = Micros(t.owed);
    l.account = spend(t.account);
    l.projects = t.projects.into_iter().map(|(n, s)| (n, spend(s))).collect();
    l.members = t.members.into_iter().map(|(n, s)| (n, spend(s))).collect();
    l.next_hold = t.next_hold;
    l.next_seq = t.next_seq;
    let stopped = match t.auto.stopped.as_deref() {
        None => None,
        Some("failed") => Some(AutoStop::Failed),
        Some("money_back") => Some(AutoStop::MoneyBack),
        Some(_) => return Err("a stored ledger's automatic top-up does not read".to_string()),
    };
    l.auto = Auto {
        rule: AutoRule { on: t.auto.on, below: Micros(t.auto.below), amount: Micros(t.auto.amount), month_max: Micros(t.auto.month_max) },
        pending: t.auto.pending.map(|(source, amount, year, month)| AutoCharge { source: Source(source), amount: Micros(amount), month: Month { year, month } }),
        stopped,
        charged: by_month(t.auto.charged),
    };
    l.stores = t.stores;
    l.unpaid_days = t.unpaid_days;
    l.unpaid_day = t.unpaid_day.map(Day);
    Ok(l)
}
