//! `azctl payments case --month <number> --order <order>`: what we know when a customer writes and wants money back. He sends the
//! number of the order on his receipt and the numbers of the months that his app put on his account. The payer and the account are
//! in two books that do not know of each other (D37), so the two halves are found by what he sent, and nothing here finds one by the
//! other. A customer who has no such number says so: `--no-month`.
//!
//! Looking changes nothing. Money goes back with `payments refund` or `payments cash refund`, whose `--month` or `--no-month` says
//! where the months of the order end ([`ending`]).

use azlin_proto::args;
use azlin_proto::units::{UnixSecs, WorkerClock};
use azlin_token::ending::{self, On, Order, Refused, Settled};
use azlin_token::ending_months::MonthNumber;
use serde::Serialize;

use super::control::Ctl;
use super::out;
use super::payments::{dashboard_url, money, EventBrief};

/// Where the months of an order are, as the operator typed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Said<'a> {
    /// He did not say it.
    Nothing,
    /// `--no-month`: nobody has a number of these months.
    Nobody,
    /// `--month <number>`, once for each month.
    Months(&'a [MonthNumber]),
}

impl<'a> Said<'a> {
    /// The two options of the command line, which never come together.
    #[must_use]
    pub fn of(no_month: bool, months: &'a [MonthNumber]) -> Said<'a> {
        match (no_month, months) {
            (true, _) => Said::Nobody,
            (false, []) => Said::Nothing,
            (false, months) => Said::Months(months),
        }
    }

    /// The same as options, for a command that is shown.
    fn options(self) -> String {
        match self {
            Said::Nothing => String::new(),
            Said::Nobody => " --no-month".to_string(),
            Said::Months(months) => months
                .iter()
                .map(|month| format!(" --month {}", month.as_str()))
                .collect(),
        }
    }
}

/// Where the months of an order are. The months themselves are looked up by [`plan`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Held {
    /// Nobody can say: they count as used.
    Nobody,
    Months(Vec<MonthNumber>),
}

impl Held {
    fn on(&self) -> On<'_> {
        match self {
            Held::Nobody => On::Nobody,
            Held::Months(months) => On::Months(months),
        }
    }
}

/// The order.
#[derive(Debug, Clone, Serialize)]
pub struct OrderDoc {
    pub id: String,
    pub tier: String,
    pub months: i64,
    pub months_given: i64,
    pub status: String,
    pub currency: String,
    pub paid_cents: i64,
    pub back_cents: i64,
    pub ordered: String,
    /// What is known of who paid: never a name, that one is at the provider.
    pub payer: String,
    /// The payment on its provider's own page.
    pub dashboard: Option<String>,
    pub events: Vec<EventBrief>,
}

/// `payments case --json`.
#[derive(Debug, Clone, Serialize)]
pub struct CaseDoc {
    pub order: OrderDoc,
    /// What the end of the order comes to now, or came to when it was ended.
    pub settled: Settled,
    /// The commands that send the money back and end the order; none when nothing is due.
    pub commands: Vec<String>,
}

fn ymd(t: i64) -> String {
    azlin_proto::time::ymd(t)
}

/// The one connection of AzCtl as the databases of an end.
pub(crate) fn books(ctl: &Ctl) -> ending::Books<'_, azinit::util::http::Reqwest> {
    ending::Books {
        biz: &ctl.client,
        accounts: &ctl.client,
        ctl: &ctl.client,
    }
}

/// The time now for an end: the database's, never this computer's. The end itself never goes back behind what the books
/// know ([`ending::settle`]).
pub(crate) async fn clock(ctl: &Ctl) -> anyhow::Result<UnixSecs<WorkerClock>> {
    Ok(UnixSecs::new(ctl.db_now().await?.get()))
}

/// What is known of who paid with `method` through `provider`.
fn payer(
    method: &str,
    provider: Option<&str>,
    country: Option<&str>,
    vat_id: Option<&str>,
) -> String {
    let named = match (method, provider) {
        ("cash", _) => "paid in cash by post: nobody here knows who",
        ("voucher", _) => "paid with a voucher: nobody here knows who",
        (_, Some(p)) => {
            return format!(
                "{method} through {p}, which knows the name{}{}",
                country
                    .map(|c| format!("; country {c}"))
                    .unwrap_or_default(),
                vat_id.map(|v| format!("; VAT ID {v}")).unwrap_or_default(),
            )
        }
        (_, None) => "nobody here knows who",
    };
    format!(
        "{named}{}",
        country
            .map(|c| format!("; country {c}"))
            .unwrap_or_default()
    )
}

async fn order_doc(ctl: &Ctl, order: &Order) -> anyhow::Result<(OrderDoc, bool)> {
    let sql = "select method, provider, provider_ref, vat_country, business_vat_id, created_at from checkouts where id = ?";
    let rows = ctl.client.query(sql, args![order.id.clone()]).await?;
    let r = rows
        .first()
        .ok_or_else(|| out::err(out::NOT_FOUND, format!("no order {}", order.id)))?;
    let provider = r.opt_str("provider");
    let sql = "select object_id from provider_objects where checkout_id = ?";
    let objects: Vec<String> = ctl
        .client
        .query(sql, args![order.id.clone()])
        .await?
        .iter()
        .map(|o| o.str("object_id"))
        .collect();
    let sql = "select id, at, kind, amount_cents, action from payment_events where checkout_id = ? order by at, id";
    let events = ctl.client.query(sql, args![order.id.clone()]).await?;
    let cash = provider.as_deref() == Some("cash") || r.str("method") == "cash";
    let doc = OrderDoc {
        id: order.id.clone(),
        tier: order.tier.clone(),
        months: order.months,
        months_given: order.issued,
        status: order.status.clone(),
        currency: order.currency.clone(),
        paid_cents: order.paid,
        back_cents: order.back,
        ordered: ymd(r.i64("created_at")),
        payer: payer(
            &r.str("method"),
            provider.as_deref(),
            r.opt_str("vat_country").as_deref(),
            r.opt_str("business_vat_id").as_deref(),
        ),
        dashboard: provider
            .as_deref()
            .and_then(|p| dashboard_url(&ctl.env, p, None, &objects)),
        events: events
            .iter()
            .map(|e| EventBrief {
                id: e.i64("id"),
                at: e.i64("at"),
                kind: e.str("kind"),
                amount_cents: e.i64("amount_cents"),
                action: e.opt_str("action").filter(|a| !a.is_empty()),
            })
            .collect(),
    };
    Ok((doc, cash))
}

/// The token masters, the one in use first, where an account is read and written; an order without one needs none.
fn masters(ctl: &Ctl, at: &Held) -> anyhow::Result<Vec<azlin_proto::master::MasterKey>> {
    match at {
        Held::Months(_) => ctl.token_masters(),
        Held::Nobody => Ok(Vec::new()),
    }
}

/// Where the months are that the operator named.
pub(crate) fn named(said: Said<'_>) -> Held {
    match said {
        Said::Nothing | Said::Nobody => Held::Nobody,
        Said::Months(months) => Held::Months(months.to_vec()),
    }
}

/// What ending `order` with its months at `at` comes to; what it came to when it is ended.
pub(crate) async fn plan(ctl: &Ctl, order: &str, at: &Held) -> anyhow::Result<Settled> {
    let held = masters(ctl, at)?;
    ending::plan(books(ctl), &held, order, at.on(), clock(ctl).await?)
        .await
        .map_err(refused)
}

/// Ends `order` with its months at `at`; `agreed` is the sum the operator gave by hand. What it came to may be another sum than
/// [`plan`]'s: a month was handed out or put on the account in between.
pub(crate) async fn end(
    ctl: &Ctl,
    order: &str,
    at: &Held,
    agreed: Option<i64>,
) -> anyhow::Result<Settled> {
    let held = masters(ctl, at)?;
    ending::end(books(ctl), &held, order, at.on(), agreed, clock(ctl).await?)
        .await
        .map_err(refused)
}

fn refused(why: Refused) -> anyhow::Error {
    match why {
        Refused::NoOrder | Refused::NoMonth => out::err(out::NOT_FOUND, why.to_string()),
        Refused::Db(e) => e.into(),
        Refused::NotRunning(_)
        | Refused::Unverified
        | Refused::MonthGone
        | Refused::TwoAccounts
        | Refused::TooManyMonths
        | Refused::Moved => out::err(out::REFUSED, why.to_string()),
    }
}

/// The steps of a refund that ends its order, in words.
pub(crate) fn steps(order: &str, at: &Held, s: &Settled) -> Vec<String> {
    let mut out = vec![format!(
        "end order {order}: it gives no month any more, and a monthly plan is ended at its provider"
    )];
    out.push(match (at, s.until) {
        (Held::Months(_), Some(until)) => format!(
            "take {} day(s) off the account that has the {} month(s): it is paid until {} then, and it gets a new entitlement with the next `azctl pay deliver`; nothing in it is erased",
            s.back_hours / 24,
            months_shown(at),
            ymd(until.get())
        ),
        (Held::Months(_), None) if s.back_hours > 0 => {
            format!("{} day(s) are off the account already", s.back_hours / 24)
        }
        (Held::Months(_), None) => {
            "the account stays as it is: no day of these months is left on it".to_string()
        }
        // the order was ended before, with the months where they were named then
        (Held::Nobody, _) if s.back_hours > 0 => {
            format!("{} hour(s) of its months are taken back already", s.back_hours)
        }
        (Held::Nobody, _) => "nobody says where its months are: they count as used".to_string(),
    });
    out
}

/// How many months the customer has shown.
fn months_shown(at: &Held) -> usize {
    match at {
        Held::Months(months) => months.len(),
        Held::Nobody => 0,
    }
}

/// `payments case` for the order `id` and what the customer said of its months.
pub async fn doc(ctl: &Ctl, said: Said<'_>, id: &str) -> anyhow::Result<CaseDoc> {
    let id = id.trim();
    let found = ending::order(books(ctl), id)
        .await?
        .ok_or_else(|| out::err(out::NOT_FOUND, format!("no order {id}")))?;
    let (order, cash) = order_doc(ctl, &found).await?;
    let settled = plan(ctl, id, &named(said)).await?;
    let at = said.options();
    let mut commands = Vec::new();
    if settled.due_cents > 0 && cash {
        commands.push(format!(
            "azctl payments cash refund <the activation code>{at}"
        ));
    } else if settled.due_cents > 0 {
        commands.extend(
            order
                .events
                .iter()
                .rev()
                .filter(|e| e.kind == "paid")
                .take(1)
                .map(|e| format!("azctl payments refund {}{at}", e.id)),
        );
    }
    Ok(CaseDoc {
        order,
        settled,
        commands,
    })
}

/// `payments case` without an order: the orders that were ended and whose money is not back.
#[derive(Debug, Clone, Serialize)]
pub struct OpenDoc {
    pub open: Vec<ending::Open>,
}

pub async fn open_doc(ctl: &Ctl) -> anyhow::Result<OpenDoc> {
    Ok(OpenDoc {
        open: ending::open(&ctl.client).await?,
    })
}

pub fn open_text(doc: &OpenDoc) -> String {
    if doc.open.is_empty() {
        return "every order that was ended has its money back\n".into();
    }
    doc.open
        .iter()
        .map(|o| {
            let state = if o.cut {
                "its end was cut: run the refund again".to_string()
            } else {
                format!(
                    "{} go back, {} are back",
                    money(o.agreed_cents, &o.currency),
                    money(o.back_cents, &o.currency)
                )
            };
            format!("{}  {}  {state}\n", ymd(o.day * 86_400), o.order)
        })
        .collect()
}

pub fn text(doc: &CaseDoc) -> String {
    let (o, s) = (&doc.order, &doc.settled);
    let mut out = String::new();
    let sum = |cents: i64| money(cents, &o.currency);
    out.push_str(&format!(
        "order {}: {}, {} month(s), {} given out, {}, ordered {}\n  {}\n",
        o.id, o.tier, o.months, o.months_given, o.status, o.ordered, o.payer
    ));
    if let Some(d) = &o.dashboard {
        out.push_str(&format!("  at the provider: {d}\n"));
    }
    for e in &o.events {
        out.push_str(&format!(
            "  #{} {} {} {} {}\n",
            e.id,
            ymd(e.at),
            e.kind,
            sum(e.amount_cents),
            e.action.clone().unwrap_or_default()
        ));
    }
    out.push_str(&format!(
        "  used: {} of {} paid hour(s): {}\n  paid {}, back so far {}, can go back {}\n",
        s.used_hours,
        s.paid_hours,
        sum(s.value_cents),
        sum(o.paid_cents),
        sum(o.back_cents),
        sum(s.due_cents),
    ));
    out.push_str(&match s.until {
        Some(until) => format!(
            "  {} day(s) go off the account that has these months; it is paid until {} then\n",
            s.back_hours / 24,
            ymd(until.get())
        ),
        None => format!("  {} day(s) of these months go back\n", s.back_hours / 24),
    });
    for c in &doc.commands {
        out.push_str(&format!("  {c}\n"));
    }
    out
}

#[cfg(test)]
#[path = "case_tests.rs"]
mod tests;
