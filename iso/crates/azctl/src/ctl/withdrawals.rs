//! `azctl payments withdrawals`: the orders their buyers withdrew from (§ 355 BGB), and the way their money goes back. The
//! token server received the declaration and ended the order (`azlin_token::withdrawal`); the refund is the operator's
//! step, inside the days the law gives. What is due comes from the books at every look, so a chargeback, a debit that
//! arrived late and a refund that failed are counted as they stand.
//!
//! The money goes back the way it came: through the provider that was paid, or as cash. A voucher is no order here: who
//! bought one gives the unused code back to the seller.

use azlin_proto::args;
use azlin_token::cash;
use azlin_token::payments::correction_sql;
use azlin_token::withdrawal::{case_of, cases, Case};
use azul_pay_methods::currency::decimal_text;
use serde::Serialize;
use serde_json::json;

use super::config;
use super::control::Ctl;
use super::out::{self, Action};
use super::payments;

/// The most cases one list shows.
const SHOWN: i64 = 500;

/// `payments withdrawals --json`.
#[derive(Debug, Clone, Serialize)]
pub struct Doc {
    pub withdrawals: Vec<Case>,
}

/// The withdrawals whose money is not back yet, or all of them.
pub async fn doc(ctl: &Ctl, all: bool) -> anyhow::Result<Doc> {
    Ok(Doc {
        withdrawals: cases(&ctl.client, !all, SHOWN).await?,
    })
}

/// The list as text: what goes back until when, and the command that sends it.
pub fn text(doc: &Doc) -> String {
    if doc.withdrawals.is_empty() {
        return "no withdrawal waits for its refund\n".into();
    }
    let mut out = String::new();
    for c in &doc.withdrawals {
        let sum = |cents: i64| format!("{} {}", decimal_text(cents, &c.currency), c.currency);
        let day = |at: i64| azlin_proto::time::ymd(at);
        let state = match (c.due_cents, c.asked) {
            (0, _) => "nothing is due".to_string(),
            (due, true) => format!(
                "{} asked for, the provider has not booked it yet; due {}",
                sum(due),
                day(c.refund_by)
            ),
            (due, false) => format!("{} go back until {}", sum(due), day(c.refund_by)),
        };
        out.push_str(&format!(
            "{}  {}  {}, {} month(s), {}  {state}\n    paid {}, kept for the used days {}, back so far {}, months handed out {}\n",
            day(c.received_at.get()),
            c.checkout_id,
            c.tier,
            c.months,
            c.name.as_deref().unwrap_or("no name"),
            sum(c.paid_cents),
            sum(c.value_cents),
            sum(c.back_cents),
            c.issued_months,
        ));
        if c.due_cents > 0 && !c.asked {
            out.push_str(&format!("    {}\n", command(c)));
        }
    }
    out
}

/// The command that sends the money of `case` back.
fn command(case: &Case) -> String {
    if case.paid_through == cash::METHOD {
        format!(
            "send the cash back, then: azctl payments cash refund <the activation code> --amount {}",
            case.due_cents
        )
    } else if case.by_hand {
        format!(
            "refund {} {} on the page of {}: a refund was asked for before, and it failed or was a part; what is sent there is booked by its webhook",
            decimal_text(case.due_cents, &case.currency),
            case.currency,
            case.paid_through
        )
    } else {
        format!("azctl payments withdrawal-refund {}", case.checkout_id)
    }
}

/// A payment of an order that can go back: its event and what of it is left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Paid {
    pub event: i64,
    pub cents: i64,
}

/// Which payments the `due` cents go back from: the newest first, each once.
///
/// # Errors
/// The payments do not reach the sum.
pub fn parts(due: i64, paid: &[Paid]) -> Result<Vec<Paid>, String> {
    let mut left = due;
    let mut out = Vec::new();
    let mut newest = paid.to_vec();
    newest.sort_by_key(|p| std::cmp::Reverse(p.event));
    for p in newest {
        let cents = left.min(p.cents);
        if cents > 0 {
            out.push(Paid {
                event: p.event,
                cents,
            });
            left -= cents;
        }
    }
    if left > 0 {
        return Err(format!(
            "{left} of {due} cents belong to no payment that can go back"
        ));
    }
    Ok(out)
}

/// `payments withdrawal-refund <checkout>`: what is due of a withdrawn order, through its provider, once per payment.
pub async fn refund(
    cfg: &config::CtlConfig,
    ctl: &Ctl,
    env: &str,
    checkout: &str,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let refuse = |why: String| out::err(out::REFUSED, why);
    let case = case_of(&ctl.client, checkout.trim())
        .await?
        .ok_or_else(|| out::err(out::NOT_FOUND, format!("nobody withdrew from {checkout}")))?;
    if case.due_cents == 0 {
        return Err(refuse(format!(
            "nothing of {checkout} is due: the money is back, or none was paid"
        )));
    }
    if case.paid_through == cash::METHOD || (case.by_hand && !case.asked) {
        return Err(refuse(command(&case)));
    }
    if case.asked {
        return Err(refuse(format!(
            "a refund of {checkout} was asked for and is not booked yet: look at the provider's dashboard (`azctl payments list --all`)"
        )));
    }
    let sql = format!(
        "select p.id, p.amount_cents from payment_events p where p.checkout_id = ? and p.kind = 'paid' and not {}",
        correction_sql("p")
    );
    let rows = ctl
        .client
        .query(&sql, args![case.checkout_id.clone()])
        .await?;
    let paid: Vec<Paid> = rows
        .iter()
        .map(|r| Paid {
            event: r.i64("id"),
            cents: r.i64("amount_cents"),
        })
        .collect();
    let parts = parts(case.due_cents, &paid).map_err(refuse)?;
    let summary = format!(
        "refund {} {} of the withdrawn order {checkout}",
        decimal_text(case.due_cents, &case.currency),
        case.currency
    );
    let mut a = Action::new("payments withdrawal-refund", dry_run, summary);
    for part in &parts {
        let amount = decimal_text(part.cents, &case.currency);
        let one = payments::refund(
            cfg,
            ctl,
            env,
            part.event,
            None,
            Some(&amount),
            false,
            yes,
            dry_run,
        )
        .await?;
        a.steps.extend(one.steps);
    }
    a.details = json!({
        "checkout": case.checkout_id,
        "due_cents": case.due_cents,
        "currency": case.currency,
        "events": parts.iter().map(|p| p.event).collect::<Vec<_>>(),
    });
    if !dry_run {
        a.finish(json!({"asked": true}));
    }
    Ok(a)
}

#[cfg(test)]
#[path = "withdrawals_tests.rs"]
mod tests;
