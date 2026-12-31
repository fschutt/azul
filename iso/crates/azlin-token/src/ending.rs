//! Ending an order by hand: a customer wrote, a person decided that money goes back, and what the order gave ends with it.
//! No route comes here and no app: AzCtl calls [`end`] for `payments refund` and `payments cash refund`. Only a monthly plan whose months
//! no app fetches any more is ended by the tick ([`crate::unfetched`]).
//!
//! **A month that was handed out** is a token, and nobody can see which drive it went to (D37). So the customer names the
//! drive, and the rule needs no trust in what he says: money comes back only for time that is given back.
//! - Time that the drive still has from paid months is taken off it, at most as much as the order handed out. Whose month
//!   it was is all the same: it is gone from the drive.
//! - A month that is not there counts as used, whole. It may be on another drive, or somebody else has it.
//! - Time from a voucher, from a month of another size and the free first month are never given back for money (`drive_time`).
//! - A month on a drive without time counts from the next day. The rest of the day it was put there is not in the month, so
//!   an order that ends pays for that day ([`Place::began`]).
//! - The free first month is free for somebody who stays. In an order that ends, the hours in which something was stored
//!   in it are counted ([`azlin_proto::fill`]), and the rest of it ends. The drive has to be the one that came with the
//!   order, or one made in the same days that no order was ended on; without such a drive the whole free month counts.
//! - Months not handed out yet are not used.
//!
//! What is counted costs its part of what was paid, rounded up. The order gives no month any more, a plan is ended at its
//! provider by the tick ([`finish`]), and a drive without time left is read-only from now on: it goes the way of every
//! drive that is not paid for, and nothing on it is erased.
//!
//! The money and the drives are in two databases, so an end has four steps, and each may be the last one before a cut:
//! 1. the books say that it began;
//! 2. the order's months are stopped where they are counted: from here on none is handed out;
//! 3. the drive's time, with a note of what it came to, in one transaction. The note names the order's hash and no drive;
//! 4. the order's end in the books, with the sum that the operator sends.
//!
//! Run again, [`end`] goes on where it was cut, with the numbers of the note. Once it is through, it answers them again. An
//! end that was cut, and one whose money is not back, stays on the operator's daily page ([`waiting`]).

use azlin_contract::INSTALMENT_SECS;
use azlin_proto::args;
use azlin_proto::fill::Fill;
use azlin_proto::hrana::{Client, HranaError, HttpPost, Stmt, StmtKind, Tx, TxError};
use azlin_proto::master::MasterKey;
use azlin_proto::payment_events::standing_sql;
use azlin_proto::rowsig::{self, DriveMacs, DriveReading, DriveRow};
use azlin_proto::units::{Secs, UnixSecs, WorkerClock};

use crate::ending_months::{self, MonthNumber};
use crate::{archive, cash, db_err, drives, money_seal, paid, payments, pool, Response, Service};

/// How many plans one tick ends at their providers.
const PLANS_PER_TICK: i64 = 20;
const DAY: Secs = Secs::hours(24);
const HOUR: Secs = Secs::hours(1);
/// The longest free time a drive comes with: its free month from the last day it could be handed out.
const FREE_SECS: Secs = pool::POOL_MAX_AGE_DAYS
    .secs()
    .saturating_add(DAY)
    .saturating_add(pool::FREE_DAYS.secs());

/// A time on the clock of the token server.
type Now = UnixSecs<WorkerClock>;

/// The day `t` is in, counted from 1970.
fn day_of(t: Now) -> i64 {
    t.get().div_euclid(DAY.to_i64())
}

fn day_start(t: Now) -> Now {
    Now::new(azlin_proto::time::day_start(t.get()))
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
    /// A drive with a free month came with it.
    pub with_drive: bool,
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
        "select c.tier, c.months, c.status, c.currency, c.amount_cents, c.recurring, c.approved_at, c.renews, c.tokens_only, c.tokens_issued, \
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
        with_drive: r.opt_str("renews").is_none() && r.i64("tokens_only") == 0,
        issued: r.i64("tokens_issued").max(noted),
        price: r.i64("amount_cents"),
        recurring: r.i64("recurring") == 1,
        payments: r.i64("payments"),
        paid: r.i64("paid"),
        back: r.i64("back") + (r.i64("asked") - r.i64("answered")).max(0),
    }))
}

/// The drive the customer named, as the end of an order needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub tier: String,
    pub status: String,
    /// Paid until.
    pub until: Now,
    /// The day it was made: its free month counts from there.
    pub made: Now,
    /// The last day one of its devices was here.
    pub seen: Now,
    /// Until when its time came from vouchers or from months of another size.
    pub given_until: Now,
    /// The end of its free month where it is not the one it was made with.
    pub free_until: Option<Now>,
    /// The day its time began again on a drive that had none left; 0: never.
    pub began: Now,
    /// An order that came with a drive was ended on it.
    pub ended: bool,
}

impl Place {
    /// The end of its free first month.
    fn free_until(&self) -> Now {
        self.free_until
            .unwrap_or_else(|| Now::new(pool::pool_period_until(day_of(self.made))))
    }

    /// Whether it may be the drive that came with `order`: made in the days before it, its free month untouched.
    fn came_with(&self, order: &Order) -> bool {
        let ordered = order.approved_at.map_or(0, day_of);
        let made = day_of(self.made);
        order.with_drive
            && !self.ended
            && (ordered - pool::POOL_MAX_AGE_DAYS.to_i64()..=ordered).contains(&made)
            && self.until >= self.free_until()
    }
}

/// What the end of an order comes to.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Settled {
    /// Hours that count as used, and the hours the order was paid for.
    pub used_hours: i64,
    pub paid_hours: i64,
    /// Of the used ones: hours in which something was stored in the free first month.
    pub free_hours: i64,
    /// Paid hours taken off the drive.
    pub back_hours: i64,
    /// Until when the drive or the account is paid afterwards; at or before today a drive is read-only at once. None: neither
    /// changes, or the end of an order whose months were on an account is read again later.
    pub drive_until: Option<Now>,
    /// What the used hours cost, in the order's currency.
    pub value_cents: i64,
    /// What goes back.
    pub due_cents: i64,
    /// What becomes of the drive's time.
    #[serde(skip)]
    drive: Option<Cut>,
}

impl Settled {
    /// The end of an order whose months were on an account of a storage: `until`, when days of it go back, is when the account ends.
    pub(crate) fn of_account(
        used_hours: i64,
        paid_hours: i64,
        back_hours: i64,
        until: Option<Now>,
        value_cents: i64,
        due_cents: i64,
    ) -> Settled {
        Settled {
            used_hours,
            paid_hours,
            free_hours: 0,
            back_hours,
            drive_until: until,
            value_cents,
            due_cents,
            drive: None,
        }
    }
}

/// The time of the drive after the end of an order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Cut {
    /// Paid until; at or before today: read-only from now on.
    until: Now,
    /// Until when its time comes from vouchers.
    given_until: Now,
    /// It was the drive that came with the order: its free month ends too.
    came_with: bool,
}

/// The time that counts as used from `from` to `to`.
#[expect(
    clippy::disallowed_methods,
    reason = "X-ARCH30-1: the leaders stamp their hours on the nodes' clocks (kept in step by SNTP), and an order's hours are looked up in them by design"
)]
fn used(fill: &Fill, from: Now, to: Now) -> Secs {
    fill.hours(from.on(), to.on()).used()
}

/// The time an order is ended at: never before it was paid, nor before the newest hour in which somebody looked at the
/// drive or the last day a device of it was here. So a clock that was set back gives nothing back that is gone.
fn clock(order: &Order, place: Option<&Place>, fill: &Fill, now: Now) -> Now {
    #[expect(
        clippy::disallowed_methods,
        reason = "X-ARCH30-1: the hour a leader looked is on the node's clock, and the later of the two is wanted by design; the operator's reader drops looks from more than an hour ahead of the database"
    )]
    let looked = fill.newest().map_or(now, |t| t.on::<WorkerClock>());
    now.max(order.approved_at.unwrap_or(now))
        .max(looked)
        .max(place.map_or(now, |p| p.seen))
}

/// The hours of `span`, a begun one included.
fn begun(span: Secs) -> i64 {
    let hours = span.get().div_ceil(HOUR.get());
    i64::try_from(hours).unwrap_or(i64::MAX)
}

/// The end of `order` at `now`, its months on `place`. `fill`: what the leaders saw in it.
///
/// A clock that is behind the books is taken forward to them ([`clock`]).
#[must_use]
pub fn settle(order: &Order, place: Option<&Place>, fill: &Fill, now: Now) -> Settled {
    let approved = order.approved_at.unwrap_or(now);
    let now = clock(order, place, fill, now);
    let handed = order.issued.max(0).saturating_mul(INSTALMENT_SECS);
    let handed = Secs::from_i64(handed).unwrap_or_default();
    let paid_hours = order.paid_months() * INSTALMENT_SECS / HOUR.to_i64();
    // months beyond the ones that were paid for: no money goes back for them, so they stay where they are
    let unpaid = handed.saturating_sub(Secs::hours(u64::try_from(paid_hours).unwrap_or(0)));
    // a locked drive has no time left, and one of another size has other months
    let place = place.filter(|p| p.tier == order.tier && !archive::is_locked(&p.status));
    let mut free = if order.with_drive {
        FREE_SECS
    } else {
        Secs::ZERO
    };
    let (mut back, mut uncounted, mut drive) = (Secs::ZERO, Secs::ZERO, None);
    if let Some(p) = place {
        // its time in the order it runs: the free month, vouchers, months that were paid
        let given = p.until.min(p.free_until().max(p.given_until));
        let paid_left = p.until.since(given.max(now)).unwrap_or_default();
        back = Secs::hours(paid_left.min(handed).get() / HOUR.get()).saturating_sub(unpaid);
        let came_with = p.came_with(order);
        let mut left = p.until.minus(back);
        if came_with {
            free = used(fill, approved, now.min(p.free_until()));
            // the rest of the free month ends with the order
            left = left.minus(p.free_until().since(now).unwrap_or_default());
        }
        if came_with || back > Secs::ZERO {
            let voucher = given.since(now.max(p.free_until())).unwrap_or_default();
            let today = day_start(now);
            // whole days, and never one more than there was; what would end within a day ends now, for a drive has days to
            // write in after its time
            let day = day_start(left);
            let until = if day <= today.plus(DAY) { today } else { day };
            let given_until = if voucher > Secs::ZERO {
                until.minus(paid_left.saturating_sub(back))
            } else {
                Now::default()
            };
            drive = Some(Cut {
                until,
                given_until,
                came_with,
            });
        }
        // the day before its time began again was not in the month
        if back > Secs::ZERO && p.began >= day_start(approved) {
            uncounted = DAY;
        }
    }
    let free_hours = begun(free);
    let months = handed.saturating_sub(back).saturating_add(uncounted);
    let months = months.min(handed);
    let used_hours = (begun(months) + free_hours).min(paid_hours);
    let value_cents = cost(order, used_hours, paid_hours);
    Settled {
        used_hours,
        paid_hours,
        free_hours,
        back_hours: back.to_i64() / HOUR.to_i64(),
        value_cents,
        due_cents: due(order, value_cents),
        drive_until: drive.map(|cut: Cut| cut.until),
        drive,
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
    let hours = |months: i64| {
        months
            .max(0)
            .saturating_mul(INSTALMENT_SECS / HOUR.to_i64())
    };
    Settled::of_account(
        hours(paid - back),
        hours(paid),
        0,
        None,
        value_cents,
        due(order, value_cents),
    )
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
    NoDrive,
    /// The drive's record is not one of ours.
    Unverified,
    /// Which part of the drive's time was a gift is written down nowhere. Every drive has such a row from its first
    /// day, so somebody took it away.
    TimeNotKnown,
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
            Refused::NoDrive => f.write_str("there is no such drive"),
            Refused::Unverified => f.write_str(
                "the record of the drive or of the account does not verify; nothing was changed",
            ),
            Refused::NoMonth => f.write_str(
                "no account has one of these months; the numbers have to be of months that the customer's own app put on an account",
            ),
            Refused::MonthGone => f.write_str("one of these months went back already"),
            Refused::TwoAccounts => f.write_str(
                "these months are on more than one account; name those of one account, the others count as used",
            ),
            Refused::TooManyMonths => f.write_str("the order gave fewer months than these"),
            Refused::TimeNotKnown => f.write_str(
                "the row that says which part of the drive's time was a gift is gone; nothing was changed",
            ),
            Refused::Moved => f.write_str("the order or the drive changed meanwhile; run it again"),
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
    /// On a drive of the old servers.
    Drive(&'a str),
    /// On an account of a storage. The customer's app has the numbers of these months.
    Months(&'a [MonthNumber]),
}

/// What [`On`] names, read from the databases.
enum Found {
    Nobody,
    NoApp,
    Drive(DriveRow, Place),
    Months(ending_months::Months),
}

async fn found<H: HttpPost>(
    books: Books<'_, H>,
    macs: DriveMacs<'_>,
    order: &Order,
    on: On<'_>,
) -> Result<Found, Refused> {
    match on {
        On::Nobody => Ok(Found::Nobody),
        On::NoApp => Ok(Found::NoApp),
        On::Drive(id) => {
            let (row, place) = place(books, macs, id).await?;
            Ok(Found::Drive(row, place))
        }
        On::Months(shown) => ending_months::find(books, macs.held, order, shown)
            .await
            .map(Found::Months),
    }
}

/// The drive `id` with its verified row.
async fn place<H: HttpPost>(
    books: Books<'_, H>,
    macs: DriveMacs<'_>,
    id: &str,
) -> Result<(DriveRow, Place), Refused> {
    let read = azlin_proto::private::rows::read_drive(books.accounts, books.ctl, macs, id).await?;
    let read = match read {
        DriveReading::Absent => return Err(Refused::NoDrive),
        DriveReading::Unreadable(_) => return Err(Refused::Unverified),
        DriveReading::Read(read) => read,
    };
    if !read.row.trust(macs.held).allows(read.required) {
        return Err(Refused::Unverified);
    }
    let sql = "select d.created_at, t.drive as timed, t.until, t.free_until, t.began, t.ended, (select max(k.last_used_at) from drive_tokens k where k.drive = d.id) as seen from drives d left join drive_time t on t.drive = d.id where d.id = ?";
    let rows = books.accounts.query(sql, args![id]).await?;
    let r = rows.first().ok_or(Refused::NoDrive)?;
    if r.opt_str("timed").is_none() {
        // read as "no part of it was a gift", the gifts would be paid out as money
        return Err(Refused::TimeNotKnown);
    }
    let f = &read.row.fields;
    let time = |column: &str| r.opt_i64(column).map(Now::new);
    let place = Place {
        tier: f.tier.clone(),
        status: f.status.clone(),
        until: f.period_until.unwrap_or_default(),
        made: Now::new(r.i64("created_at")),
        seen: time("seen").unwrap_or_default(),
        given_until: time("until").unwrap_or_default(),
        free_until: time("free_until"),
        began: time("began").unwrap_or_default(),
        ended: r.opt_i64("ended") == Some(1),
    };
    Ok((read.row, place))
}

/// What [`end`] would do now, changing nothing.
///
/// # Errors
/// [`Refused`].
pub async fn plan<H: HttpPost>(
    books: Books<'_, H>,
    macs: DriveMacs<'_>,
    checkout: &str,
    on: On<'_>,
    fill: &Fill,
    now: Now,
) -> Result<Settled, Refused> {
    let order = order(books, checkout).await?.ok_or(Refused::NoOrder)?;
    if let Some(done) = noted(books, &order).await? {
        return Ok(done);
    }
    match found(books, macs, &order, on).await? {
        Found::Nobody => Ok(settle(&order, None, fill, now)),
        Found::NoApp => Ok(settle_unfetched(&order)),
        Found::Drive(_, place) => Ok(settle(&order, Some(&place), fill, now)),
        Found::Months(months) => ending_months::settle(&order, &months, now),
    }
}

/// Ends the order `checkout`, whose months are on `on`. `agreed`: what the operator sends, where it is not what is due.
///
/// # Errors
/// [`Refused`]. After [`Refused::Db`] it may be cut between two steps: run it again.
pub async fn end<H: HttpPost>(
    books: Books<'_, H>,
    macs: DriveMacs<'_>,
    checkout: &str,
    on: On<'_>,
    fill: &Fill,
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
    // a drive or a month that is none stops no order; once the third step is done, the months are gone and nobody looks for them
    if noted(books, &seen).await?.is_none() {
        found(books, macs, &seen, on).await?;
    }
    let day = day_of(now);
    let begun = "insert or ignore into ended_orders(checkout_id, day) values(?, ?)";
    books.biz.execute(begun, args![checkout, day]).await?;
    let stop = money_seal::stopped(checkout, true);
    books.accounts.execute(&stop.sql, stop.args).await?;
    let settled = take(books, macs, checkout, on, fill, now).await?;
    let mut tx = Tx::new();
    tx.push(Stmt::new(
        "update ended_orders set done = 1, value_cents = ?, agreed_cents = ?, used_hours = ?, paid_hours = ?, free_hours = ?, back_hours = ? where checkout_id = ? and done = 0",
        args![settled.value_cents, agreed.unwrap_or(settled.due_cents), settled.used_hours, settled.paid_hours, settled.free_hours, settled.back_hours, checkout],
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

/// The third step: what the end comes to, taken off the drive and noted, once.
async fn take<H: HttpPost>(
    books: Books<'_, H>,
    macs: DriveMacs<'_>,
    checkout: &str,
    on: On<'_>,
    fill: &Fill,
    now: Now,
) -> Result<Settled, Refused> {
    for _ in 0..rowsig::CAS_TRIES {
        // read after the stop: no month is handed out any more
        let order = order(books, checkout).await?.ok_or(Refused::NoOrder)?;
        if let Some(done) = noted(books, &order).await? {
            return Ok(done);
        }
        let (settled, tx) = match found(books, macs, &order, on).await? {
            Found::Nobody => {
                let settled = settle(&order, None, fill, now);
                let tx = taking(&order, None, &settled, macs.held, now)?;
                (settled, tx)
            }
            Found::NoApp => {
                let settled = settle_unfetched(&order);
                let tx = taking(&order, None, &settled, macs.held, now)?;
                (settled, tx)
            }
            Found::Drive(row, place) => {
                let settled = settle(&order, Some(&place), fill, now);
                let at = clock(&order, Some(&place), fill, now);
                let tx = taking(&order, Some(row), &settled, macs.held, at)?;
                (settled, tx)
            }
            Found::Months(months) => {
                let settled = ending_months::settle(&order, &months, now)?;
                // the day on which the account ends stays out of the note: with it, the note would show whose order it was (D37)
                let note = Settled {
                    drive_until: None,
                    ..settled.clone()
                };
                let mut tx = taking(&order, None, &note, macs.held, now)?;
                ending_months::taking(&mut tx, &order, &months, macs.held, now)?;
                (settled, tx)
            }
        };
        match books.accounts.commit(&tx).await {
            Ok(_) => return Ok(settled),
            // the drive was paid, or somebody else ended the order: read again
            Err(TxError::Refused(_)) => {}
            Err(TxError::Failed(e)) if e.kind() == Some(StmtKind::Unique) => {}
            Err(TxError::Failed(e)) => return Err(Refused::Db(e)),
        }
    }
    Err(Refused::Moved)
}

/// The transaction of [`take`]: the note, which there is once for an order, and the drive's time.
fn taking(
    order: &Order,
    row: Option<DriveRow>,
    settled: &Settled,
    masters: &[MasterKey],
    now: Now,
) -> Result<Tx, Refused> {
    let note = serde_json::to_string(settled)
        .map_err(|e| Refused::Db(HranaError::Protocol(e.to_string())))?;
    let mut tx = Tx::new();
    tx.push(Stmt::new(
        // the day only: nothing else ties the note to the drive's log
        "insert into entitlement_marks(kind, key, detail, at, finished) values('ended', ?, ?, cast(strftime('%s','now') as integer) / 86400 * 86400, 1)",
        args![money_seal::ticket(&order.id), note],
    ));
    let (Some(row), Some(cut)) = (row, settled.drive) else {
        return Ok(tx);
    };
    let master = masters.first().ok_or(Refused::Unverified)?;
    let over = cut.until <= day_start(now);
    let (_, step) = row.step(master, |f| {
        f.period_until = Some(cut.until);
        if over && f.status == "active" {
            f.status = "read_only".into();
        }
    });
    tx.cas(step, drives::entitlement::MOVED)
        .push(Stmt::new(
            "insert into drive_time(drive, until, free_until, ended) values(?, ?, ?, ?) on conflict(drive) do update set until = excluded.until, free_until = coalesce(excluded.free_until, free_until), ended = max(ended, excluded.ended)",
            args![row.fields.id.clone(), cut.given_until, cut.came_with.then_some(0i64), i64::from(cut.came_with)],
        ))
        .push(archive::logged_if_changed(
            &row.fields.id,
            now.get(),
            "time_given_back",
            "an order was ended by the operator: the time it paid for ends",
        ));
    Ok(tx)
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

/// The statement beside a new drive: nothing of its time was a gift yet. So a drive without this row is one whose row
/// was taken away.
#[must_use]
pub(crate) fn new_drive(drive: &str) -> Stmt {
    Stmt::new("insert into drive_time(drive) values(?)", args![drive])
}

/// The statement beside a voucher that is spent on `drive`: its time until `until` came from a voucher.
#[must_use]
pub(crate) fn given(drive: &str, until: Now) -> Stmt {
    Stmt::new(
        "insert into drive_time(drive, until) values(?, ?) on conflict(drive) do update set until = max(until, excluded.until)",
        args![drive, until],
    )
}

/// The statement beside a month that is put on `drive`, which had no time left: its time begins on `day`.
#[must_use]
pub(crate) fn began(drive: &str, day: Now) -> Stmt {
    Stmt::new(
        "insert into drive_time(drive, began) values(?, ?) on conflict(drive) do update set began = excluded.began",
        args![drive, day],
    )
}

/// The statement beside the return of a locked drive: what came from vouchers moves with its time, which ended
/// at `from` and ends at `to` now, and it begins on `day`.
#[must_use]
pub(crate) fn moved(drive: &str, from: Now, to: Now, day: Now) -> Stmt {
    Stmt::new(
        "insert into drive_time(drive, began) values(?, ?) on conflict(drive) do update set began = excluded.began, until = case when until = 0 then 0 else max(0, until + ?) end",
        args![drive, day, to.get() - from.get()],
    )
}

/// The statements beside a change of `drive` to a bigger size at `from`, its time worth `num / den` of what it was: the free
/// month and the vouchers' time shrink with it.
#[must_use]
pub(crate) fn resized(drive: &str, from: Now, num: i64, den: i64) -> [Stmt; 3] {
    let made = "(select created_at / 86400 * 86400 + ? from drives where id = ?)";
    let shrunk =
        |c: &str| format!("{c} = case when {c} > ? then ? + ({c} - ?) * ? / ? else {c} end");
    let den = den.max(1);
    [
        Stmt::new(
            "insert or ignore into drive_time(drive) values(?)",
            args![drive],
        ),
        Stmt::new(
            format!(
                "update drive_time set free_until = {made} where drive = ? and free_until is null"
            ),
            args![FREE_SECS, drive, drive],
        ),
        Stmt::new(
            format!(
                "update drive_time set {}, {} where drive = ?",
                shrunk("until"),
                shrunk("free_until")
            ),
            args![from, from, from, num, den, from, from, from, num, den, drive],
        ),
    ]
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
