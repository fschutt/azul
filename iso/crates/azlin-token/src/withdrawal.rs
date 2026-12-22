//! Withdrawing from an order in its first days (§ 355 BGB; the button of § 356a BGB). The rule of the days and the messages
//! are the contract's (`azlin_contract::withdrawal_last_day`), so the app shows the button exactly as long as this
//! server takes the declaration.
//!
//! - **The declaration is one row**, written before any provider is asked for anything: it is received when it stands
//!   there, whether or not the provider answers. Declared twice it is the first one, with its date and time.
//! - **It ends the payment side**: the checkout is reversed in the same transaction, so no more months are issued, a payment
//!   that arrives later is booked as late money (`payments::approve_noted`), and a refund that fails does not
//!   approve it again (`payments::restore_reversal`). A running plan is ended at its provider; the tick asks again
//!   until it is ([`finish`]).
//! - **The refund is the operator's step** (`azctl payments withdrawals`): what was paid, less what the used days cost, less
//!   what went back already ([`due`]). It is computed from the books at every look, never stored, so a chargeback
//!   before it, a debit that arrives after it and a refund that failed are all counted as they stand.
//! - **It touches no drive** (D37): the payment side knows none. The drive is one that is not paid for any more:
//!   read-only after its paid time, then locked and kept offline, never erased for that.
//! - **The name** is asked for because § 356a BGB says so. It stands in this row and in the confirmation, on no other
//!   side, and is erased after [`NAME_KEPT_DAYS`]. The setting [`NAME_KEY`] = `off` asks for none.
//!
//! Who may declare: whoever holds the order's issue key (the app), its withdrawal code (printed on the receipt, for the
//! web page) or, for an order that is not paid yet, its id, which is what the app has then ([`Proof`]).

use azlin_contract::{
    withdrawal_in_time, withdrawal_last_day, withdrawal_name, Cents, CheckoutId, Currency,
    DaysUsed, Rfc3339, WithdrawalReceipt, WithdrawalRefusal, WithdrawalView,
    WITHDRAWAL_CODE_PREFIX, WITHDRAWAL_REFUND_DAYS,
};
use azlin_proto::args;
use azlin_proto::hrana::{Check, Client, HranaError, HttpPost, Stmt, StmtKind, Tx, TxError};
use azlin_proto::payment_events::standing_sql;
use azlin_proto::units::{Days, UnixSecs, WorkerClock};
use data_encoding::BASE32_NOPAD;
use serde_json::Value;

use crate::{cash, db_err, log_err, payments, pool, tx_err, ApiResult, Request, Response, Service};

/// `tax_settings`: `off` when the operator's page asks for no name.
pub const NAME_KEY: &str = "withdrawal_name";
/// How long the name of a declaration is kept.
pub const NAME_KEPT_DAYS: Days = Days::new(90);
/// How many plans one tick ends at their providers.
const PLANS_PER_TICK: i64 = 20;
const DAY: i64 = 86_400;

/// A time on the clock of the token server.
type Now = UnixSecs<WorkerClock>;
const CODE_MAC: usize = 10;
/// The base32 characters of a code: 16 bytes of the order's id and its check.
const CODE_CHARS: usize = 42;
/// Why a declaration's transaction is refused: the order changed after it was read.
const MOVED: &str = "the order changed meanwhile";

/// What proves that a declaration is the buyer's.
#[derive(Clone, Copy)]
pub enum Proof<'a> {
    /// The order's issue key, or none for an order that is not paid yet.
    App(Option<&'a str>),
    /// The code of its receipt or of the letter with the cash, checked by [`order_of_code`].
    Code,
}

/// An order as its withdrawal needs it.
#[derive(Debug, Clone)]
struct Order {
    id: CheckoutId,
    tier: String,
    months: i64,
    status: String,
    currency: Currency,
    created_at: Now,
    approved_at: Option<Now>,
    /// A drive that comes with it has a free month.
    free_days: Days,
    key_hash: Option<String>,
}

impl Order {
    /// The day the fourteen days start: the order, or its approval when that came later.
    fn ordered(&self) -> i64 {
        self.approved_at
            .unwrap_or(self.created_at)
            .max(self.created_at)
            .get()
            .div_euclid(DAY)
    }

    /// The days its price pays for.
    fn paid_days(&self) -> Days {
        Days::new(u32::try_from(self.months.max(0) * 365 / 12).unwrap_or(u32::MAX))
    }

    fn used_at(&self, now: Now) -> DaysUsed {
        match self.approved_at {
            Some(from) => DaysUsed::at(
                from.get().div_euclid(DAY),
                self.free_days.get(),
                self.paid_days().get(),
                now.get(),
            ),
            None => DaysUsed {
                used: 0,
                of: self.paid_days().get(),
            },
        }
    }

    /// Whether money of it may still come or go: a declaration changes something.
    fn stands(&self) -> bool {
        matches!(
            self.status.as_str(),
            "approved" | "pending" | cash::AWAITING
        )
    }

    fn waits(&self) -> bool {
        matches!(self.status.as_str(), "pending" | cash::AWAITING)
    }
}

/// What the books say of an order's money, in its currency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Money {
    /// Every payment that arrived, corrections of the books left out.
    pub paid: i64,
    /// What went back already: refunds, returned debits and chargebacks that stand.
    pub back: i64,
}

/// What still has to go back: what was paid, less the value of the used days, less what went back.
#[must_use]
pub fn due(money: Money, value: i64) -> i64 {
    (money.paid - value.max(0) - money.back).max(0)
}

/// SQL, `c` an alias of `checkouts`: [`Money::paid`] and [`Money::back`] of the order.
fn money_sql(c: &str) -> (String, String) {
    let paid = format!(
        "(select coalesce(sum(p.amount_cents), 0) from payment_events p where p.checkout_id = {c}.id and p.kind = 'paid' and not {})",
        payments::correction_sql("p")
    );
    let back = format!(
        "(select coalesce(sum(r.amount_cents), 0) from payment_events r where r.checkout_id = {c}.id and {})",
        standing_sql("r")
    );
    (paid, back)
}

/// A refusal as the contract words it, with a sentence for logs.
fn refused(refusal: &WithdrawalRefusal) -> Response {
    let (status, why) = match refusal {
        WithdrawalRefusal::WithdrawalOver { .. } => {
            (409, "the time to withdraw from this order is over")
        }
        WithdrawalRefusal::NameRequired => (400, "the declaration needs a name"),
        WithdrawalRefusal::IssueKeyWrong => (403, "not this order's key"),
        WithdrawalRefusal::NoSuchCheckout | WithdrawalRefusal::Unknown => (404, "unknown order"),
    };
    let mut body = serde_json::to_value(refusal).unwrap_or(Value::Null);
    body["message"] = Value::from(why);
    Response::json(status, body)
}

fn no_such() -> Response {
    refused(&WithdrawalRefusal::NoSuchCheckout)
}

/// A name as § 356a BGB wants it, unless the operator's setting says `off`.
async fn name_asked<H: HttpPost>(db: &Client<H>) -> Result<bool, Response> {
    let set = crate::tax::setting(db, NAME_KEY).await.map_err(db_err)?;
    Ok(set.is_none_or(|v| v.trim() != "off"))
}

async fn order<H: HttpPost>(svc: &Service<H>, id: &str) -> Result<(Order, Money), Response> {
    let id = CheckoutId::parse(id).map_err(|_| no_such())?;
    let (paid, back) = money_sql("c");
    let sql = format!(
        "select c.tier, c.months, c.status, c.currency, c.created_at, c.approved_at, c.renews, c.tokens_only, c.issue_key_hash, {paid} as paid, {back} as back from checkouts c where c.id = ?"
    );
    let rows = svc
        .dbs
        .biz
        .query(&sql, args![id.as_str()])
        .await
        .map_err(db_err)?;
    let row = rows.first().ok_or_else(no_such)?;
    let currency = row
        .opt_str("currency")
        .unwrap_or_else(|| cash::CURRENCY.to_string());
    let currency = Currency::parse(&currency)
        .map_err(|e| Response::error(500, "internal", format!("an order's currency: {e}")))?;
    let with_drive = row.opt_str("renews").is_none() && row.i64("tokens_only") == 0;
    let order = Order {
        id,
        tier: row.str("tier"),
        months: row.i64("months"),
        status: row.str("status"),
        currency,
        created_at: Now::new(row.i64("created_at")),
        approved_at: row.opt_i64("approved_at").map(Now::new),
        free_days: if with_drive {
            pool::FREE_DAYS
        } else {
            Days::new(0)
        },
        key_hash: row.opt_str("issue_key_hash"),
    };
    Ok((
        order,
        Money {
            paid: row.i64("paid"),
            back: row.i64("back"),
        },
    ))
}

/// Whether `proof` is good for `order` as it stands now.
fn proven(order: &Order, proof: Proof<'_>) -> Result<(), Response> {
    let good = match proof {
        Proof::Code => true,
        // before the approval there is no key: the id is what the app holds, as for `abandon`
        Proof::App(_) if order.key_hash.is_none() && order.waits() => true,
        Proof::App(key) => payments::issue_key_ok(order.key_hash.as_deref(), key),
    };
    if good {
        Ok(())
    } else {
        Err(refused(&WithdrawalRefusal::IssueKeyWrong))
    }
}

/// A declaration that was received.
struct Declared {
    at: Now,
    name: Option<String>,
    value: i64,
    days: DaysUsed,
}

async fn declared<H: HttpPost>(svc: &Service<H>, id: &str) -> Result<Option<Declared>, Response> {
    let sql =
        "select at, name, value_cents, used_days, paid_days from withdrawals where checkout_id = ?";
    let rows = svc.dbs.biz.query(sql, args![id]).await.map_err(db_err)?;
    Ok(rows.first().map(|r| Declared {
        at: Now::new(r.i64("at")),
        name: r.opt_str("name"),
        value: r.i64("value_cents"),
        days: DaysUsed {
            used: u32::try_from(r.i64("used_days")).unwrap_or(0),
            of: u32::try_from(r.i64("paid_days")).unwrap_or(0),
        },
    }))
}

/// A sum of the books in the order's currency. The books hold no negative payment; one would be nothing to pay back.
fn cents_of(amount: i64, currency: &Currency) -> Cents {
    Cents {
        amount: u64::try_from(amount).unwrap_or(0),
        currency: currency.clone(),
    }
}

/// The page's view of `order` at `now`.
fn view_of(
    order: &Order,
    money: Money,
    done: Option<Declared>,
    name_asked: bool,
    now: Now,
) -> WithdrawalView {
    let ordered = order.ordered();
    let paid = cents_of(money.paid, &order.currency);
    let (days, refund) = match &done {
        // what goes back in all, also when it went back already
        Some(d) => (d.days, (money.paid - d.value).max(0)),
        None => {
            let days = order.used_at(now);
            let value = i64::try_from(days.value(&paid).amount).unwrap_or(i64::MAX);
            (days, due(money, value))
        }
    };
    WithdrawalView {
        checkout_id: order.id.clone(),
        tier: order.tier.clone(),
        months: u32::try_from(order.months).unwrap_or(0),
        ordered_at: Rfc3339::from_unix(ordered * DAY),
        last_day: Rfc3339::from_unix(withdrawal_last_day(ordered) * DAY),
        open: done.is_none() && order.stands() && withdrawal_in_time(ordered, now.get()),
        name_asked,
        refund: cents_of(refund, &order.currency),
        paid,
        days,
        code: order
            .key_hash
            .as_deref()
            .and_then(|hash| code_for(order.id.as_str(), hash)),
        withdrawn: done.map(|d| WithdrawalReceipt {
            received_at: Rfc3339::from_unix(d.at.get()),
            name: d.name,
            refund_by: Rfc3339::from_unix(
                (d.at.get().div_euclid(DAY) + WITHDRAWAL_REFUND_DAYS) * DAY,
            ),
        }),
    }
}

/// The order `id` as its withdrawal page shows it.
pub async fn view<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    proof: Proof<'_>,
    now: Now,
) -> Result<WithdrawalView, Response> {
    let (order, money) = order(svc, id).await?;
    let done = declared(svc, order.id.as_str()).await?;
    // a pending order that was withdrawn has no key to ask for either
    if !(done.is_some() && order.key_hash.is_none()) {
        proven(&order, proof)?;
    }
    Ok(view_of(
        &order,
        money,
        done,
        name_asked(&svc.dbs.biz).await?,
        now,
    ))
}

/// Withdraws from the order `id`: the declaration is written, then the provider is told. Declared before, it is that
/// declaration again.
pub async fn declare<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    proof: Proof<'_>,
    name: Option<&str>,
    now: Now,
) -> Result<WithdrawalView, Response> {
    let asked = name_asked(&svc.dbs.biz).await?;
    let name = if asked {
        name.and_then(withdrawal_name)
    } else {
        None
    };
    for _ in 0..azlin_proto::rowsig::CAS_TRIES {
        let seen = view(svc, id, proof, now).await?;
        if seen.withdrawn.is_some() {
            return Ok(seen);
        }
        let (order, _) = order(svc, id).await?;
        proven(&order, proof)?;
        if !withdrawal_in_time(order.ordered(), now.get()) {
            return Err(refused(&WithdrawalRefusal::WithdrawalOver {
                last_day: seen.last_day,
            }));
        }
        if asked && name.is_none() {
            return Err(refused(&WithdrawalRefusal::NameRequired));
        }
        let days = order.used_at(now);
        let value = i64::try_from(days.value(&seen.paid).amount).unwrap_or(i64::MAX);
        let way = if matches!(proof, Proof::Code) {
            "web"
        } else {
            "app"
        };
        let mut tx = Tx::new();
        tx.push(Stmt::new(
            "insert into withdrawals(checkout_id, at, name, way, value_cents, used_days, paid_days) values(?,?,?,?,?,?,?)",
            args![order.id.as_str(), now.get(), name.clone(), way, value, i64::from(days.used), i64::from(days.of)],
        ));
        // the order as it was read: an approval in between has a key this declaration may not have shown
        let status = order.status.clone();
        if order.stands() {
            tx.push(Stmt::new(
                "update checkouts set status = 'reversed', claim_key = null where id = ? and status = ?",
                args![order.id.as_str(), status],
            ))
            .check(Check::Changed(1), MOVED);
        }
        match svc.dbs.biz.commit(&tx).await {
            Ok(_) => {
                // the months stop in the other database too: the order put back by somebody gives none
                crate::money_seal::note_stopped(svc, order.id.as_str(), true).await;
                end_at_provider(svc, order.id.as_str(), now).await;
                return view(svc, id, Proof::Code, now).await;
            }
            // changed meanwhile, or declared at the same moment: read again
            Err(TxError::Refused(_)) => {}
            Err(TxError::Failed(e)) if e.kind() == Some(StmtKind::Unique) => {}
            Err(e) => return Err(tx_err(e)),
        }
    }
    Err(Response::error(503, "try_again", "try the request again"))
}

/// Whether somebody withdrew from the order `id` after it was paid or its debit was submitted: money of it may still
/// come back.
pub(crate) async fn withdrawn<H: HttpPost>(svc: &Service<H>, id: &str) -> Result<bool, Response> {
    let sql = "select 1 as n from withdrawals w join checkouts c on c.id = w.checkout_id where c.id = ? and c.approved_at is not null";
    let rows = svc.dbs.biz.query(sql, args![id]).await.map_err(db_err)?;
    Ok(!rows.is_empty())
}

/// Ends what still runs at the provider: a monthly plan, a payment page that is open. The declaration stands whatever
/// comes of it.
async fn end_at_provider<H: HttpPost>(svc: &Service<H>, id: &str, now: Now) {
    if let Err(e) = crate::providers::routes::end_withdrawn(svc, id, now).await {
        // no order in the line (D37); the tick asks again
        log_err(&format!(
            "withdrawal: the provider did not end an order yet: {}",
            crate::error_code(&e)
        ));
    }
}

/// The tick's part: plans of withdrawn orders that still run are ended at their providers, and names that were kept
/// long enough are erased. What it cannot do comes back in words.
pub async fn finish<H: HttpPost>(svc: &Service<H>, now: Now) -> Vec<String> {
    let mut out = Vec::new();
    let sql = "select c.id from withdrawals w join checkouts c on c.id = w.checkout_id where c.recurring = 1 and c.recurring_ended is null limit ?";
    match svc.dbs.biz.query(sql, args![PLANS_PER_TICK]).await {
        Ok(rows) => {
            let ids: Vec<String> = rows.iter().map(|r| r.str("id")).collect();
            for id in ids {
                if let Err(e) = crate::providers::routes::end_withdrawn(svc, &id, now).await {
                    out.push(format!(
                        "withdrawal: a plan still runs at its provider: {}",
                        crate::error_code(&e)
                    ));
                }
            }
        }
        Err(e) if e.is_schema_gap() => return out,
        Err(e) => out.push(format!("withdrawals: {e}")),
    }
    let erase = "update withdrawals set name = null where name is not null and at < ?";
    if let Err(e) = svc
        .dbs
        .biz
        .execute(erase, args![now.minus(NAME_KEPT_DAYS.secs()).get()])
        .await
    {
        out.push(format!("withdrawals: a name was not erased: {e}"));
    }
    out
}

/// One withdrawal as the operator sees it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Case {
    pub checkout_id: String,
    pub received_at: UnixSecs<WorkerClock>,
    pub name: Option<String>,
    pub way: String,
    pub tier: String,
    pub months: i64,
    pub currency: String,
    pub paid_cents: i64,
    pub value_cents: i64,
    pub back_cents: i64,
    /// What still has to go back.
    pub due_cents: i64,
    /// The day it has to be back by, seconds since 1970.
    pub refund_by: i64,
    /// `stripe`, `cash`, ...
    pub paid_through: String,
    /// A refund was asked of the provider and is not booked yet.
    pub asked: bool,
    /// A refund was asked for and booked, and something is due all the same: it failed, or it was a part. azctl asks a
    /// provider once per payment, so the rest goes back on the provider's own page.
    pub by_hand: bool,
    /// The months it handed out before the withdrawal.
    pub issued_months: i64,
}

/// The withdrawals, the oldest first. `open`: only those whose money is not back yet.
///
/// # Errors
/// The database did not answer.
pub async fn cases<H: HttpPost>(
    db: &Client<H>,
    open: bool,
    limit: i64,
) -> Result<Vec<Case>, HranaError> {
    let (paid, back) = money_sql("c");
    let filter = if open {
        format!("where {paid} - w.value_cents > {back}")
    } else {
        String::new()
    };
    read_cases(db, &filter, args![limit]).await
}

/// The withdrawal of the order `id`, however old it is.
///
/// # Errors
/// The database did not answer.
pub async fn case_of<H: HttpPost>(db: &Client<H>, id: &str) -> Result<Option<Case>, HranaError> {
    Ok(read_cases(db, "where w.checkout_id = ?", args![id, 1i64])
        .await?
        .pop())
}

async fn read_cases<H: HttpPost>(
    db: &Client<H>,
    filter: &str,
    values: Vec<azlin_proto::hrana::Value>,
) -> Result<Vec<Case>, HranaError> {
    let (paid, back) = money_sql("c");
    // a refund that was booked since the request answers it, also one that did not stand
    let answered = "exists (select 1 from payment_events r where r.checkout_id = c.id and r.kind = 'refund' and r.at >= q.day * 86400)";
    let sql = format!(
        "select w.checkout_id, w.at, w.name, w.way, w.value_cents, c.tier, c.months, c.currency, c.method, c.provider, c.tokens_issued, {paid} as paid, {back} as back, \
         exists (select 1 from refund_requests q where q.checkout_id = c.id and not {answered}) as asked, \
         exists (select 1 from refund_requests q where q.checkout_id = c.id and {answered}) as by_hand \
         from withdrawals w join checkouts c on c.id = w.checkout_id {filter} order by w.at limit ?"
    );
    let rows = db.query(&sql, values).await?;
    Ok(rows
        .iter()
        .map(|r| {
            let money = Money {
                paid: r.i64("paid"),
                back: r.i64("back"),
            };
            let (at, value) = (r.i64("at"), r.i64("value_cents"));
            Case {
                checkout_id: r.str("checkout_id"),
                received_at: Now::new(at),
                name: r.opt_str("name"),
                way: r.str("way"),
                tier: r.str("tier"),
                months: r.i64("months"),
                currency: r
                    .opt_str("currency")
                    .unwrap_or_else(|| cash::CURRENCY.to_string()),
                paid_cents: money.paid,
                value_cents: value,
                back_cents: money.back,
                due_cents: due(money, value),
                refund_by: (at.div_euclid(DAY) + WITHDRAWAL_REFUND_DAYS) * DAY,
                paid_through: r.opt_str("provider").unwrap_or_else(|| r.str("method")),
                asked: r.i64("asked") == 1,
                by_hand: r.i64("by_hand") == 1,
                issued_months: r.i64("tokens_issued"),
            }
        })
        .collect())
}

/// The page of the operator's day: withdrawals whose money is not back, with the day it has to be.
pub(crate) async fn waiting<H: HttpPost>(db: &Client<H>) -> Result<Option<String>, HranaError> {
    let open = cases(db, true, 1_000).await?;
    let Some(first) = open.first() else {
        return Ok(None);
    };
    Ok(Some(format!(
        "{} withdrawal(s) wait for their refund, the first one until {}: `azctl payments withdrawals` names them",
        open.len(),
        azlin_proto::time::ymd(first.refund_by)
    )))
}

// ---- the code of the web page ----

fn code_mac(id: &[u8; 16], key_hash: &str) -> [u8; CODE_MAC] {
    let mut said = b"azlin withdrawal code v1:".to_vec();
    said.extend_from_slice(key_hash.as_bytes());
    said.extend_from_slice(id);
    let full = azlin_proto::sha256(&said);
    let mut mac = [0u8; CODE_MAC];
    mac.copy_from_slice(&full[..CODE_MAC]);
    mac
}

/// The withdrawal code of a paid order: its id and a check that only this server and the app that has the order can make
/// (from the hash of the issue key). It can withdraw and nothing else.
#[must_use]
pub fn code_for(checkout_id: &str, key_hash: &str) -> Option<String> {
    let id = cash::id_bytes(checkout_id)?;
    let mut bytes = id.to_vec();
    bytes.extend_from_slice(&code_mac(&id, key_hash));
    let text = BASE32_NOPAD.encode(&bytes);
    let blocks: Vec<&str> = text
        .as_bytes()
        .chunks(4)
        .filter_map(|c| std::str::from_utf8(c).ok())
        .collect();
    Some(format!("{WITHDRAWAL_CODE_PREFIX}{}", blocks.join("-")))
}

/// The id and the check of a code as it was typed: any case, dashes and spaces anywhere, `0`, `1` and `8` for `O`, `I`
/// and `B`.
fn read_code(code: &str) -> Option<([u8; 16], [u8; CODE_MAC])> {
    let squeezed: String = code
        .chars()
        .take(200)
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect::<String>()
        .to_ascii_uppercase();
    let fixed: String = squeezed
        .strip_prefix(WITHDRAWAL_CODE_PREFIX.trim_end_matches('-'))?
        .chars()
        .map(|c| match c {
            '0' => 'O',
            '1' => 'I',
            '8' => 'B',
            c => c,
        })
        .collect();
    if fixed.len() != CODE_CHARS {
        return None;
    }
    let raw = BASE32_NOPAD.decode(fixed.as_bytes()).ok()?;
    Some((
        raw.get(..16)?.try_into().ok()?,
        raw.get(16..)?.try_into().ok()?,
    ))
}

/// The order a typed code names: a receipt's withdrawal code, or the activation code of a letter with cash. Every code
/// that is not one of this server gets the same answer.
pub async fn order_of_code<H: HttpPost>(svc: &Service<H>, code: &str) -> Result<String, Response> {
    let wrong = || refused(&WithdrawalRefusal::IssueKeyWrong);
    if let Ok(letter) = cash::parse_code(code) {
        let cash = svc.config().cash.ok_or_else(wrong)?;
        if !letter.mac_ok(cash.key.expose().as_bytes()) {
            return Err(wrong());
        }
        return Ok(letter.checkout_id);
    }
    let (id, mac) = read_code(code).ok_or_else(wrong)?;
    let checkout = format!("ck_{}", azlin_proto::b32(&id));
    let sql = "select issue_key_hash from checkouts where id = ?";
    let rows = svc
        .dbs
        .biz
        .query(sql, args![checkout.clone()])
        .await
        .map_err(db_err)?;
    let hash = rows
        .first()
        .and_then(|r| r.opt_str("issue_key_hash"))
        .ok_or_else(wrong)?;
    if azlin_proto::ct_eq(&code_mac(&id, &hash), &mac) {
        Ok(checkout)
    } else {
        Err(wrong())
    }
}

// ---- the routes ----

/// `POST /v1/checkout/{id}/withdrawal {"issue_key"}`.
pub async fn view_route<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    req: &Request,
    now: Now,
) -> ApiResult {
    let body = req.json();
    let key = body.get("issue_key").and_then(Value::as_str);
    Ok(Response::answer(
        200,
        &view(svc, id, Proof::App(key), now).await?,
    ))
}

/// `POST /v1/checkout/{id}/withdraw`, the contract's `WithdrawalRequest`.
pub async fn withdraw_route<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    req: &Request,
    now: Now,
) -> ApiResult {
    let body = req.json();
    let key = body.get("issue_key").and_then(Value::as_str);
    let name = body.get("name").and_then(Value::as_str);
    Ok(Response::answer(
        200,
        &declare(svc, id, Proof::App(key), name, now).await?,
    ))
}

#[cfg(test)]
#[path = "tests/withdrawal_tests.rs"]
mod tests;
