//! Ending an order by hand: a customer wrote, a person decided that money goes back, and what the order gave ends with it.
//! No route comes here and no app: AzCtl calls [`end`] for `payments refund` and `payments cash refund`. Only a monthly plan whose months
//! no app fetches any more is ended by the tick ([`crate::unfetched`]).
//!
//! **A month that was handed out** is a token, and nobody can see which account it went to (D37). Only the customer's app knows
//! it. So the customer shows the numbers of his months, and money comes back only for time that is given back
//! ([`crate::ending_months`]):
//! - Days that nobody has used yet go off the account and are paid back.
//! - A month whose number nobody shows counts as used, whole. It may be on any account, or somebody else has it.
//! - Months not handed out yet are not used.
//!
//! What is counted costs its part of what was paid, rounded up. The order gives no month any more, a plan is ended at its
//! provider by the tick ([`finish`]), and an account without time left goes the way of every account that is not paid for:
//! nothing on it is erased.
//!
//! The money and the accounts are in two databases, so an end has four steps, and each may be the last one before a cut:
//! 1. the books say that it began;
//! 2. the order's months are stopped where they are counted: from here on none is handed out;
//! 3. the account's time, with a note of what it came to, in one transaction. The note names the order's hash and no account;
//! 4. the order's end in the books, with the sum that the operator sends.
//!
//! Run again, [`end`] goes on where it was cut, with the numbers of the note. Once it is through, it answers them again. An
//! end that was cut, and one whose money is not back, stays on the operator's daily page ([`waiting`]).

use azlin_contract::INSTALMENT_SECS;
use azlin_proto::args;
use azlin_proto::hrana::{Client, HranaError, HttpPost, Stmt, StmtKind, Tx, TxError};
use azlin_proto::master::MasterKey;
use azlin_proto::payment_events::standing_sql;
use azlin_proto::rowsig;
use azlin_proto::units::{UnixSecs, WorkerClock};

use crate::ending_months::{self, MonthNumber};
use crate::{cash, db_err, money_seal, paid, payments, Response, Service};

/// How many plans one tick ends at their providers.
const PLANS_PER_TICK: i64 = 20;
/// The hours of one month that an order hands out.
const MONTH_HOURS: i64 = INSTALMENT_SECS / 3_600;

/// A time on the clock of the token server.
type Now = UnixSecs<WorkerClock>;

/// The day `t` is in, counted from 1970.
fn day_of(t: Now) -> i64 {
    t.get().div_euclid(86_400)
}

/// An order as its end needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    pub id: String,
    pub tier: String,
    /// The months it gives. A plan that is paid every month gets one more with each payment, and begins with a free one where that is
    /// offered.
    pub months: i64,
    pub status: String,
    pub currency: String,
    pub approved_at: Option<Now>,
    /// The months it handed out, the larger number of the two databases.
    pub issued: i64,
    /// Its price, in its currency's smallest unit; of a monthly plan, one month's.
    price: i64,
    /// A plan that is paid every month.
    recurring: bool,
    /// How many payments arrived for it, corrections of the books left out.
    payments: i64,
    /// What arrived for it, corrections of the books left out.
    pub paid: i64,
    /// What went back already: refunds, returned debits and chargebacks that stand, and the refunds that were asked of a
    /// provider and are not booked yet.
    pub back: i64,
}

impl Order {
    /// The months that were paid for so far. Example: a plan that is paid every month was paid six times. It has given seven months, the free
    /// one and six that were paid.
    pub(crate) fn paid_months(&self) -> i64 {
        if self.recurring {
            self.payments.max(1)
        } else {
            self.months.max(1)
        }
    }
}

/// The databases an end reads and writes. AzCtl has one connection that reaches all of them.
pub struct Books<'a, H: HttpPost> {
    pub biz: &'a Client<H>,
    pub accounts: &'a Client<H>,
    pub ctl: &'a Client<H>,
}

impl<H: HttpPost> Clone for Books<'_, H> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<H: HttpPost> Copy for Books<'_, H> {}

/// The order `id` with its money, or none.
///
/// # Errors
/// The database did not answer.
pub async fn order<H: HttpPost>(
    books: Books<'_, H>,
    id: &str,
) -> Result<Option<Order>, HranaError> {
    let sql = format!(
        "select c.tier, c.months, c.status, c.currency, c.amount_cents, c.recurring, c.approved_at, c.tokens_issued, \
         (select coalesce(sum(p.amount_cents), 0) from payment_events p where p.checkout_id = c.id and p.kind = 'paid' and not {}) as paid, \
         (select count(*) from payment_events p where p.checkout_id = c.id and p.kind = 'paid' and not {}) as payments, \
         (select coalesce(sum(r.amount_cents), 0) from payment_events r where r.checkout_id = c.id and {}) as back, \
         (select coalesce(sum(q.cents), 0) from refund_requests q where q.checkout_id = c.id) as asked, \
         (select coalesce(sum(r.amount_cents), 0) from payment_events r where r.checkout_id = c.id and r.kind = 'refund') as answered \
         from checkouts c where c.id = ?",
        payments::correction_sql("p"),
        payments::correction_sql("p"),
        standing_sql("r")
    );
    let rows = books.biz.query(&sql, args![id]).await?;
    let Some(r) = rows.first() else {
        return Ok(None);
    };
    let noted = books
        .accounts
        .query(
            "select issued from issued_months where ticket = ?",
            args![money_seal::ticket(id)],
        )
        .await?
        .first()
        .map_or(0, |n| n.i64("issued"));
    Ok(Some(Order {
        id: id.to_string(),
        tier: r.str("tier"),
        months: r.i64("months"),
        status: r.str("status"),
        currency: r
            .opt_str("currency")
            .unwrap_or_else(|| cash::CURRENCY.to_string()),
        approved_at: r.opt_i64("approved_at").map(Now::new),
        issued: r.i64("tokens_issued").max(noted),
        price: r.i64("amount_cents"),
        recurring: r.i64("recurring") == 1,
        payments: r.i64("payments"),
        paid: r.i64("paid"),
        back: r.i64("back") + (r.i64("asked") - r.i64("answered")).max(0),
    }))
}

/// What the end of an order comes to.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Settled {
    /// Hours that count as used, and the hours the order was paid for.
    pub used_hours: i64,
    pub paid_hours: i64,
    /// Paid hours taken off the account.
    pub back_hours: i64,
    /// Until when the account is paid afterwards. None: no account changes, or the end of an order is read again later.
    pub until: Option<Now>,
    /// What the used hours cost, in the order's currency.
    pub value_cents: i64,
    /// What goes back.
    pub due_cents: i64,
}

/// The end of `order` when nobody can say where its months are: each that was handed out counts as used.
#[must_use]
pub fn settle(order: &Order) -> Settled {
    let paid_hours = order.paid_months().saturating_mul(MONTH_HOURS);
    let used_hours = order
        .issued
        .max(0)
        .saturating_mul(MONTH_HOURS)
        .min(paid_hours);
    let value_cents = cost(order, used_hours, paid_hours);
    Settled {
        used_hours,
        paid_hours,
        back_hours: 0,
        until: None,
        value_cents,
        due_cents: due(order, value_cents),
    }
}

/// The end of `order` when no app comes for its months. The ones that were fetched stay paid. A free month is no reason to keep money: the
/// person did not use what he paid for after it.
fn settle_unfetched(order: &Order) -> Settled {
    let paid = order.paid_months();
    let waiting = order.months.saturating_sub(order.issued);
    // Of the months of a plan the newest are paid last, so these are the last payments.
    let back = waiting.clamp(0, order.payments.max(0));
    let value_cents = order.paid - order.price.max(0).saturating_mul(back).min(order.paid);
    Settled {
        used_hours: (paid - back).max(0).saturating_mul(MONTH_HOURS),
        paid_hours: paid.saturating_mul(MONTH_HOURS),
        back_hours: 0,
        until: None,
        value_cents,
        due_cents: due(order, value_cents),
    }
}

/// What `used` of the `paid` hours of `order` cost, in its currency, rounded up.
pub(crate) fn cost(order: &Order, used: i64, paid: i64) -> i64 {
    // a second payment of the same order is no price: all of it goes back
    let price = if order.recurring {
        order.paid
    } else {
        order.paid.min(order.price)
    };
    let part = i128::from(price.max(0)) * i128::from(used);
    let hours = i128::from(paid.max(1));
    let value = part.div_euclid(hours) + i128::from(part.rem_euclid(hours) > 0);
    i64::try_from(value).unwrap_or(price)
}

/// What still has to go back of `order`: what was paid, less what was used, less what went back.
#[must_use]
pub fn due(order: &Order, value_cents: i64) -> i64 {
    (order.paid - value_cents.max(0) - order.back).max(0)
}

/// Why an order is not ended.
#[derive(Debug)]
pub enum Refused {
    NoOrder,
    /// Its status: nothing of it runs that could end.
    NotRunning(String),
    /// The record of the account is not one of ours.
    Unverified,
    /// No account has one of the months that the customer showed.
    NoMonth,
    /// One of them went back before.
    MonthGone,
    /// They are on more than one account.
    TwoAccounts,
    /// More months than the order gave.
    TooManyMonths,
    /// Something changed in between, again and again.
    Moved,
    Db(HranaError),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::NoOrder => f.write_str("there is no such order"),
            Refused::NotRunning(status) => {
                write!(f, "the order is {status}: it gives nothing that could end")
            }
            Refused::Unverified => {
                f.write_str("the record of the account does not verify; nothing was changed")
            }
            Refused::NoMonth => f.write_str(
                "no account has one of these months; the numbers have to be of months that the customer's own app put on an account",
            ),
            Refused::MonthGone => f.write_str("one of these months went back already"),
            Refused::TwoAccounts => f.write_str(
                "these months are on more than one account; name those of one account, the others count as used",
            ),
            Refused::TooManyMonths => f.write_str("the order gave fewer months than these"),
            Refused::Moved => {
                f.write_str("the order or the account changed meanwhile; run it again")
            }
            Refused::Db(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Refused {}

impl From<HranaError> for Refused {
    fn from(e: HranaError) -> Refused {
        Refused::Db(e)
    }
}

impl From<paid::NotRead> for Refused {
    fn from(why: paid::NotRead) -> Refused {
        match why {
            paid::NotRead::Db(e) => Refused::Db(e),
            paid::NotRead::NotOurs => Refused::Unverified,
        }
    }
}

/// Where the months of an order are, as the customer says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum On<'a> {
    /// Nobody can say: they count as used.
    Nobody,
    /// No app comes for the months any more ([`crate::unfetched`]). What was paid for the ones that wait goes back whole.
    NoApp,
    /// On an account of a storage. The customer's app has the numbers of these months.
    Months(&'a [MonthNumber]),
}

/// What [`end`] would do now, changing nothing. `masters` seal the rows of the accounts, the newest first.
///
/// # Errors
/// [`Refused`].
pub async fn plan<H: HttpPost>(
    books: Books<'_, H>,
    masters: &[MasterKey],
    checkout: &str,
    on: On<'_>,
    now: Now,
) -> Result<Settled, Refused> {
    let order = order(books, checkout).await?.ok_or(Refused::NoOrder)?;
    if let Some(done) = noted(books, &order).await? {
        return Ok(done);
    }
    match on {
        On::Nobody => Ok(settle(&order)),
        On::NoApp => Ok(settle_unfetched(&order)),
        On::Months(shown) => {
            let months = ending_months::find(books, masters, &order, shown).await?;
            ending_months::settle(&order, &months, now)
        }
    }
}

/// Ends the order `checkout`, whose months are on `on`. `agreed`: what the operator sends, where it is not what is due.
///
/// # Errors
/// [`Refused`]. After [`Refused::Db`] it may be cut between two steps: run it again.
pub async fn end<H: HttpPost>(
    books: Books<'_, H>,
    masters: &[MasterKey],
    checkout: &str,
    on: On<'_>,
    agreed: Option<i64>,
    now: Now,
) -> Result<Settled, Refused> {
    let seen = order(books, checkout).await?.ok_or(Refused::NoOrder)?;
    if is_ended(books.biz, checkout).await? {
        return noted(books, &seen).await?.ok_or(Refused::Moved);
    }
    if seen.status != "approved" {
        return Err(Refused::NotRunning(seen.status));
    }
    // a month that is none stops no order; once the third step is done, the months are gone and nobody looks for them
    if let On::Months(shown) = on {
        if noted(books, &seen).await?.is_none() {
            ending_months::find(books, masters, &seen, shown).await?;
        }
    }
    let day = day_of(now);
    let begun = "insert or ignore into ended_orders(checkout_id, day) values(?, ?)";
    books.biz.execute(begun, args![checkout, day]).await?;
    let stop = money_seal::stopped(checkout, true);
    books.accounts.execute(&stop.sql, stop.args).await?;
    let settled = take(books, masters, checkout, on, now).await?;
    let mut tx = Tx::new();
    tx.push(Stmt::new(
        "update ended_orders set done = 1, value_cents = ?, agreed_cents = ?, used_hours = ?, paid_hours = ?, back_hours = ? where checkout_id = ? and done = 0",
        args![settled.value_cents, agreed.unwrap_or(settled.due_cents), settled.used_hours, settled.paid_hours, settled.back_hours, checkout],
    ))
    .push(Stmt::new(
        "update checkouts set status = 'reversed', claim_key = null where id = ? and status = 'approved'",
        args![checkout],
    ));
    if on == On::NoApp {
        let at = azlin_proto::time::day_start(now.get());
        tx.push(azlin_proto::private::stmts::payment_without_money(
            at,
            checkout,
            ENDED,
            NOBODY_FETCHED,
        ));
    }
    books.biz.commit(&tx).await.map_err(|e| match e {
        TxError::Failed(e) => Refused::Db(e),
        TxError::Refused(_) => Refused::Moved,
    })?;
    Ok(settled)
}

/// The third step: what the end comes to, taken off the account and noted, once.
async fn take<H: HttpPost>(
    books: Books<'_, H>,
    masters: &[MasterKey],
    checkout: &str,
    on: On<'_>,
    now: Now,
) -> Result<Settled, Refused> {
    for _ in 0..rowsig::CAS_TRIES {
        // read after the stop: no month is handed out any more
        let order = order(books, checkout).await?.ok_or(Refused::NoOrder)?;
        if let Some(done) = noted(books, &order).await? {
            return Ok(done);
        }
        let mut tx = Tx::new();
        let settled = match on {
            On::Nobody => {
                let settled = settle(&order);
                tx.push(note(&order, &settled)?);
                settled
            }
            On::NoApp => {
                let settled = settle_unfetched(&order);
                tx.push(note(&order, &settled)?);
                settled
            }
            On::Months(shown) => {
                let months = ending_months::find(books, masters, &order, shown).await?;
                let settled = ending_months::settle(&order, &months, now)?;
                // the day on which the account ends stays out of the note: with it, the note would show whose order it was (D37)
                let noted = Settled {
                    until: None,
                    ..settled.clone()
                };
                tx.push(note(&order, &noted)?);
                ending_months::taking(&mut tx, &order, &months, masters, now)?;
                settled
            }
        };
        match books.accounts.commit(&tx).await {
            Ok(_) => return Ok(settled),
            // the account was paid, or somebody else ended the order: read again
            Err(TxError::Refused(_)) => {}
            Err(TxError::Failed(e)) if e.kind() == Some(StmtKind::Unique) => {}
            Err(TxError::Failed(e)) => return Err(Refused::Db(e)),
        }
    }
    Err(Refused::Moved)
}

/// The note of the third step, which there is once for an order: a second one refuses its transaction.
fn note(order: &Order, settled: &Settled) -> Result<Stmt, Refused> {
    let detail = serde_json::to_string(settled)
        .map_err(|e| Refused::Db(HranaError::Protocol(e.to_string())))?;
    Ok(Stmt::new(
        // the day only: nothing else ties the note to a change of an account
        "insert into entitlement_marks(kind, key, detail, at, finished) values('ended', ?, ?, cast(strftime('%s','now') as integer) / 86400 * 86400, 1)",
        args![money_seal::ticket(&order.id), detail],
    ))
}

/// What the end of `order` came to, once the second step is done, with what is due now.
async fn noted<H: HttpPost>(
    books: Books<'_, H>,
    order: &Order,
) -> Result<Option<Settled>, HranaError> {
    let sql = "select detail from entitlement_marks where kind = 'ended' and key = ?";
    let rows = books
        .accounts
        .query(sql, args![money_seal::ticket(&order.id)])
        .await?;
    let Some(r) = rows.first() else {
        return Ok(None);
    };
    let mut done: Settled = serde_json::from_str(&r.str("detail"))
        .map_err(|e| HranaError::Protocol(format!("the note of an ended order: {e}")))?;
    done.due_cents = due(order, done.value_cents);
    Ok(Some(done))
}

/// The kind of an event that ends a plan, and its reason when no app came for the months.
const ENDED: &str = "recurring_cancelled";
const NOBODY_FETCHED: &str = "no app fetched its months";

/// Whether the order `id` ended because no app came for its months. An app says that to the person: his payment was in order.
pub(crate) async fn nobody_fetched<H: HttpPost>(
    biz: &Client<H>,
    id: &str,
) -> Result<bool, HranaError> {
    let sql =
        "select 1 as n from payment_events where checkout_id = ? and kind = ? and reason = ? limit 1";
    let rows = biz.query(sql, args![id, ENDED, NOBODY_FETCHED]).await?;
    Ok(!rows.is_empty())
}

/// Whether the order `id` was ended by hand.
///
/// # Errors
/// The database did not answer.
pub async fn is_ended<H: HttpPost>(db: &Client<H>, id: &str) -> Result<bool, HranaError> {
    let sql = "select 1 as n from ended_orders where checkout_id = ? and done = 1";
    Ok(!db.query(sql, args![id]).await?.is_empty())
}

/// An order whose end is not through, as the operator's list has it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Open {
    pub order: String,
    /// The day it was ended on (unix seconds / 86400).
    pub day: i64,
    /// Its end was cut: `payments refund` or `payments cash refund` once more.
    pub cut: bool,
    pub currency: String,
    pub agreed_cents: i64,
    pub back_cents: i64,
}

/// The orders that were ended and whose money is not back, or whose end was cut; the oldest first.
///
/// # Errors
/// The database did not answer.
pub async fn open<H: HttpPost>(biz: &Client<H>) -> Result<Vec<Open>, HranaError> {
    let back = format!(
        "(select coalesce(sum(r.amount_cents), 0) from payment_events r where r.checkout_id = w.checkout_id and {})",
        standing_sql("r")
    );
    let sql = format!(
        "select w.checkout_id, w.day, w.done, w.agreed_cents, c.currency, {back} as back from ended_orders w join checkouts c on c.id = w.checkout_id where w.done = 0 or w.agreed_cents > {back} order by w.day limit 500"
    );
    let rows = biz.query(&sql, args![]).await?;
    Ok(rows
        .iter()
        .map(|r| Open {
            order: r.str("checkout_id"),
            day: r.i64("day"),
            cut: r.i64("done") == 0,
            currency: r
                .opt_str("currency")
                .unwrap_or_else(|| cash::CURRENCY.to_string()),
            agreed_cents: r.i64("agreed_cents"),
            back_cents: r.i64("back"),
        })
        .collect())
}

/// The line of the operator's daily page about [`open`]; it names no order (D37).
pub(crate) async fn waiting<H: HttpPost>(biz: &Client<H>) -> Result<Option<String>, HranaError> {
    let open = open(biz).await?;
    Ok((!open.is_empty()).then(|| {
        format!(
            "{} order(s) were ended and their money is not back, or their end was cut: `azctl payments case` names them",
            open.len()
        )
    }))
}

/// The tick's part: plans of ended orders that still run are ended at their providers. What it cannot do comes back in
/// words.
pub async fn finish<H: HttpPost>(svc: &Service<H>, now: Now) -> Vec<String> {
    let sql = "select c.id from ended_orders w join checkouts c on c.id = w.checkout_id where c.recurring = 1 and c.recurring_ended is null limit ?";
    let ids: Vec<String> = match svc.dbs.biz.query(sql, args![PLANS_PER_TICK]).await {
        Ok(rows) => rows.iter().map(|r| r.str("id")).collect(),
        Err(e) if e.is_schema_gap() => return Vec::new(),
        Err(e) => return vec![format!("ended orders: {e}")],
    };
    let mut out = Vec::new();
    for id in ids {
        if let Err(e) = crate::providers::routes::end_plan(svc, &id, now).await {
            out.push(format!(
                "an order was ended and its plan still runs at its provider: {}",
                crate::error_code(&e)
            ));
        }
    }
    out
}

/// Whether the order `id` was ended by hand after its debit was submitted: money of it may still come back.
pub(crate) async fn was_ended<H: HttpPost>(svc: &Service<H>, id: &str) -> Result<bool, Response> {
    is_ended(&svc.dbs.biz, id).await.map_err(db_err)
}

#[cfg(test)]
#[path = "tests/ending_tests.rs"]
pub(crate) mod tests;
