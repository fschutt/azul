//! The refund of a top-up, asked for by the account's owner: what is not spent goes back to the way
//! it was paid, less what the provider keeps. One at a time for a top-up; after one that came back
//! another may be asked for. Its steps, each noted before the next (`credit_refunds.state`), so that
//! a cut one goes on where it was:
//!
//! 1. the provider's payment is found; without one nothing is noted and nothing moves;
//! 2. `asked`: the row, with the amounts, while the top-up is paid and worth them;
//! 3. the credit leaves the ledger (source `refund:<name>:<n>`): from here nobody spends it. A
//!    ledger that refuses makes the row `refused`;
//! 4. `debited`: noted together with the `refund_requests` row that tells the webhook whose wish
//!    the provider's refund is;
//! 5. the provider is asked. One that was asked before is asked what became of it first;
//! 6. `sent`; or, when nothing went out, `returning`, the credit back in the ledger
//!    (`refund:<name>:<n>:back`), and `returned`. A refund that was sent and did not arrive takes the
//!    same way back, whenever the provider says so.
//!
//! One run at a time carries a refund (`busy_until`): two of them asking the provider at once get a
//! conflict, which says nothing about the money. The steps hold without it too: each is a
//! compare-and-set, and a row marked `refused` whose credit left all the same goes on. An answer
//! that says nothing is never read as "nothing went out": the row stays `debited`, and the next tick
//! looks the refund up by its name.
//!
//! The provider's event about this refund is tied to the row (`event_id`), so it is counted here
//! and not a second time as money the provider took back ([`crate::credits_money`]): by the provider's
//! name of the refund, and until it told us, by the cents. For [`WATCHED`] a sent refund is looked up
//! once a day: a bank sends money back weeks later, and the event about it may be lost, or come
//! before the one it corrects.

use azlin_contract::credits::{RefundAnswer, RefundRequest};
use azlin_contract::minor_digits;
use azlin_credits::server::orders::{self, Split};
use azlin_credits::{Event, Micros, Source};
use azlin_proto::args;
use azlin_proto::hrana::{Check, HttpPost, Row, Stmt, StmtKind, Tx, TxError};
use azlin_proto::payment_events::answered_sql;
use azlin_proto::units::Secs;

use crate::credits::{body, claim, member, no, refuse, source_of, today, Now, Settings};
use crate::credits_money::{bring, said};
use crate::credits_tick::late;
use crate::credits_topup::{self as topup, minor, Topup};
use crate::providers::{NamedRefund, Provider, RefundState};
use crate::{credits_book as book, db_err, log_err, ApiResult, Request, Response, Service};

const CHANGED: &str = "the top-up changed meanwhile";
/// How long one run has a refund for itself, from the moment it takes it: longer than the three
/// answers of the provider it may wait for.
const BUSY: Secs = Secs::new(600);
/// How long after it was asked for a sent refund is looked up once a day.
const WATCHED: Secs = Secs::new(45 * 86_400);
/// SQL: the event tied to a refund, while it is the one the provider names it by (`?1`, or what the
/// row has); one that was tied by its cents alone may be about another refund.
const NAMED: &str = "(select e.id from payment_events e where e.id = credit_refunds.event_id and e.provider_ref = coalesce(credit_refunds.provider_refund, ?1))";

#[derive(Debug, Clone)]
struct Refund {
    n: i64,
    request: String,
    amount: i64,
    paid_cents: i64,
    payment: String,
    state: String,
    tried: bool,
    /// The provider's event says that the refund did not stand.
    undone: bool,
    asked_day: i64,
    checked_day: i64,
}

fn select() -> String {
    // a refund's event is undone by the correction that names it
    format!("select f.*, exists (select 1 from payment_events e where e.id = f.event_id and {}) as undone from credit_refunds f", answered_sql("e"))
}

impl Refund {
    fn of(r: &Row<'_>) -> Refund {
        Refund {
            n: r.i64("n"),
            request: r.str("request"),
            amount: r.i64("amount_micros"),
            paid_cents: r.i64("paid_cents"),
            payment: r.str("payment"),
            state: r.str("state"),
            tried: r.i64("tried") == 1,
            undone: r.i64("undone") == 1,
            asked_day: r.i64("asked_day"),
            checked_day: r.i64("checked_day"),
        }
    }

    fn micros(&self) -> Micros {
        Micros(u64::try_from(self.amount).unwrap_or(0))
    }
}

/// The latest refund of a top-up.
async fn latest<H: HttpPost>(svc: &Service<H>, id: &str) -> Result<Option<Refund>, Response> {
    let sql = format!("{} where f.topup = ? order by f.n desc limit 1", select());
    let rows = svc.dbs.biz.query(&sql, args![id]).await.map_err(db_err)?;
    Ok(rows.first().map(|r| Refund::of(&r)))
}

fn answer(t: &Topup, r: &Refund) -> Response {
    let micros = |v: i64| u64::try_from(v).unwrap_or(0);
    let paid =
        Micros::from_minor(micros(r.paid_cents), minor_digits(&t.currency)).map_or(0, |m| m.0);
    let state = match r.state.as_str() {
        "sent" => "sent",
        "returned" => "returned",
        _ => "waiting",
    };
    let a = RefundAnswer {
        topup: t.topup.clone(),
        amount_micros: micros(r.amount),
        paid_micros: paid,
        fee_micros: micros(r.amount).saturating_sub(paid),
        state: state.to_string(),
    };
    Response::answer(200, &a)
}

/// `POST /v1/credits/refund`.
pub(crate) async fn ask<H: HttpPost>(
    svc: &Service<H>,
    set: &Settings,
    req: &Request,
    now: Now,
) -> ApiResult {
    let b: RefundRequest = body(req)?;
    let caller = member(svc, set, req, &b.account, now).await?;
    orders::owner(&caller).map_err(no)?;
    let request = source_of(req, &claim(req, now)?, None).0;
    let unknown = || refuse(404, "no_such_topup", "This top-up is unknown.");
    let t = topup::read(svc, &b.topup).await?.ok_or_else(unknown)?;
    if t.link(svc)?.account != b.account {
        return Err(unknown());
    }
    // the ledger first follows what the provider said, so the refund is judged on it
    bring(svc, &t.topup, now).await?;
    match latest(svc, &t.topup).await? {
        // the same signed request again: what became of it
        Some(r) if r.request == request && matches!(r.state.as_str(), "sent" | "returned") => {
            return Ok(answer(&t, &r))
        }
        Some(r) if r.state == "sent" => return Err(went_back(&t, &r)),
        // under way: this request looks after it too
        Some(r) if !matches!(r.state.as_str(), "returned" | "refused") => {
            if u64::try_from(r.amount) != Ok(b.amount_micros) {
                return Err(went_back(&t, &r));
            }
        }
        _ => {
            let t = topup::read(svc, &t.topup).await?.ok_or_else(unknown)?;
            let known = book::load(svc, &b.account, now)
                .await?
                .ok_or_else(book::no_account)?;
            let worth = Micros(u64::try_from(t.credited).unwrap_or(0));
            let split = orders::refund(&b, worth, &known.ledger, &set.config).map_err(no)?;
            let payment = payment_of(svc, &t, now).await?;
            note(svc, &t, &request, &split, &payment, now).await?;
        }
    }
    carry(svc, &t.topup, now).await?;
    let r = latest(svc, &t.topup).await?.ok_or_else(book::busy)?;
    if u64::try_from(r.amount) != Ok(b.amount_micros) {
        return Err(went_back(&t, &r));
    }
    if r.state == "refused" {
        let why = "The credit was spent meanwhile: nothing goes back.";
        return Err(refuse(409, "above_available", why));
    }
    Ok(answer(&t, &r))
}

/// The answer to another wish for a top-up whose refund is out or on its way.
fn went_back(t: &Topup, r: &Refund) -> Response {
    let cents = u64::try_from(r.paid_cents).unwrap_or(0);
    let paid = Micros::from_minor(cents, minor_digits(&t.currency)).unwrap_or(Micros::ZERO);
    no(orders::refunded(paid, &t.currency))
}

fn by_hand() -> Response {
    refuse(
        409,
        "by_hand",
        "This way to pay is refunded by hand: write to the support address.",
    )
}

/// Step 1: the provider's payment the refund names. A provider that cannot say later what became of
/// a refund is not asked for one by this server.
async fn payment_of<H: HttpPost>(
    svc: &Service<H>,
    t: &Topup,
    now: Now,
) -> Result<String, Response> {
    let found = t.provider.as_deref().and_then(|p| svc.providers.get(p));
    let p = found
        .filter(|p| p.adapter.refunds_by_name())
        .ok_or_else(by_hand)?;
    let http = svc
        .provider_http
        .as_deref()
        .ok_or_else(unreachable_provider)?;
    let sql = "select object_id from provider_objects where checkout_id = ? limit 64";
    let rows = svc
        .dbs
        .biz
        .query(sql, args![t.checkout.as_str()])
        .await
        .map_err(db_err)?;
    let objects: Vec<String> = rows.iter().map(|r| r.str("object_id")).collect();
    match p
        .adapter
        .refund_target(http, &p.keys, None, &objects, now.get())
        .await
    {
        Ok(Some(payment)) => Ok(payment),
        // too old for the provider's names to be here still, or more than one of them
        Ok(None) => Err(by_hand()),
        Err(e) => {
            log_err(&format!(
                "{}: a credits refund's payment was not found: {e}",
                p.keys.id
            ));
            Err(if e.retryable() {
                unreachable_provider()
            } else {
                by_hand()
            })
        }
    }
}

fn unreachable_provider() -> Response {
    refuse(
        503,
        "provider_unavailable",
        "The payment provider did not answer; try again.",
    )
}

/// Step 2. Another refund of the same top-up at the same moment keeps the row it made.
async fn note<H: HttpPost>(
    svc: &Service<H>,
    t: &Topup,
    request: &str,
    split: &Split,
    payment: &str,
    now: Now,
) -> Result<(), Response> {
    let mut tx = Tx::new();
    tx.check(
        Check::Exists(
            "select 1 from credit_topups t join checkouts c on c.id = t.checkout_id where t.topup = ? and t.moves = ? and t.intent_micros is null and c.status = 'approved'".into(),
            args![t.topup.as_str(), t.moves],
        ),
        CHANGED,
    );
    tx.push(Stmt::new(
        "insert into credit_refunds(topup, n, request, amount_micros, paid_cents, payment, state, before_event, asked_day, checked_day) \
         select ?, (select coalesce(max(f.n), 0) + 1 from credit_refunds f where f.topup = ?), ?, ?, ?, ?, 'asked', \
         (select coalesce(max(e.id), 0) from payment_events e where e.checkout_id = ?), ?, ?",
        args![
            t.topup.as_str(),
            t.topup.as_str(),
            request,
            book::int(split.amount.0)?,
            minor(&t.currency, split.paid.0),
            payment,
            t.checkout.as_str(),
            today(now),
            today(now)
        ],
    ));
    match svc.dbs.biz.commit(&tx).await {
        Ok(_) => Ok(()),
        Err(TxError::Refused(_)) => Err(refuse(
            409,
            "not_paid",
            "This top-up is not paid, or changed just now.",
        )),
        Err(TxError::Failed(e)) if e.kind() == Some(StmtKind::Unique) => Ok(()),
        Err(TxError::Failed(e)) => Err(db_err(e)),
    }
}

/// Ties the provider's event about an own refund to its row: by the provider's name of the refund,
/// whatever became of it, and until the provider told us one, the first refund of these cents
/// booked after it was asked.
pub(crate) async fn tie<H: HttpPost>(svc: &Service<H>, t: &Topup) -> Result<(), Response> {
    let event = "(select min(e.id) from payment_events e where e.checkout_id = ?1 and e.kind = 'refund' \
                 and not exists (select 1 from credit_refunds o where o.event_id = e.id) \
                 and (e.provider_ref = credit_refunds.provider_refund or (credit_refunds.provider_refund is null \
                 and credit_refunds.state in ('debited', 'sent') \
                 and e.id > credit_refunds.before_event and e.amount_cents = credit_refunds.paid_cents)))";
    let sql = format!("update credit_refunds set event_id = {event} where topup = ?2 and event_id is null and {event} is not null");
    let a = args![t.checkout.as_str(), t.topup.as_str()];
    svc.dbs
        .biz
        .execute(&sql, a)
        .await
        .map(|_| ())
        .map_err(db_err)
}

/// Moves the refund `n` on from the state `from`; whether this call did it.
async fn step<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    n: i64,
    from: &str,
    to: &str,
) -> Result<bool, Response> {
    let sql = "update credit_refunds set state = ? where topup = ? and n = ? and state = ?";
    svc.dbs
        .biz
        .execute(sql, args![to, id, n, from])
        .await
        .map(|changed| changed == 1)
        .map_err(db_err)
}

/// Whether the refund has something left to do.
fn open(r: &Refund) -> bool {
    matches!(r.state.as_str(), "asked" | "debited" | "returning") || (r.state == "sent" && r.undone)
}

/// Carries the top-up's refund on from wherever it stands, unless another run has it.
pub(crate) async fn carry<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    now: Now,
) -> Result<(), Response> {
    let Some(r) = latest(svc, id).await?.filter(open) else {
        return Ok(());
    };
    // from this moment: a tick that waited for a provider is behind its own start
    let start = svc.clock_after(now);
    let until = start.plus(BUSY).get();
    // a time further ahead than any run sets is of a clock that was wrong
    let sql = "update credit_refunds set busy_until = ?1 where topup = ?2 and n = ?3 and (coalesce(busy_until, 0) < ?4 or busy_until > ?1 + ?5)";
    let a = args![until, id, r.n, start.get(), BUSY.to_i64()];
    if svc.dbs.biz.execute(sql, a).await.map_err(db_err)? != 1 {
        return Ok(());
    }
    let done = steps(svc, id, now).await;
    let sql =
        "update credit_refunds set busy_until = null where topup = ? and n = ? and busy_until = ?";
    let freed = svc.dbs.biz.execute(sql, args![id, r.n, until]).await;
    done.and(freed.map(|_| ()).map_err(db_err))
}

/// Steps 3 to 6 under the run's own time.
async fn steps<H: HttpPost>(svc: &Service<H>, id: &str, now: Now) -> Result<(), Response> {
    // each round ends one state; there are five
    for _ in 0..6 {
        let (Some(t), Some(r)) = (
            topup::read(svc, id).await?,
            latest(svc, id).await?.filter(open),
        ) else {
            return Ok(());
        };
        let (account, name) = named(svc, &t, &r)?;
        match r.state.as_str() {
            "asked" => {
                let event = Event::Refund {
                    source: name.clone(),
                    amount: r.micros(),
                };
                match book::movement(svc, &account, event, None, &|_| Ok(Tx::new()), now).await {
                    Ok(_) => {}
                    Err(e) if e.status == 409 => {
                        // spent meanwhile, and the owner may ask for less; unless another run took
                        // the credit out between the two, which goes on then
                        step(svc, id, r.n, "asked", "refused").await?;
                        if book::by_source(svc, &account, &name).await?.is_none() {
                            return Err(e);
                        }
                    }
                    Err(e) => return Err(e),
                }
                debited(svc, &t, &r, now).await?;
            }
            "debited" => match provider(svc, &t, &r).await? {
                Said::Out(refund) => {
                    let sql = format!("update credit_refunds set state = 'sent', event_id = {NAMED}, provider_refund = coalesce(provider_refund, ?1) where topup = ?2 and n = ?3 and state = 'debited'");
                    let a = args![refund, id, r.n];
                    svc.dbs.biz.execute(&sql, a).await.map_err(db_err)?;
                    tie(svc, &t).await?;
                }
                Said::NotOut(refund) => returning(svc, id, &r, refund).await?,
                Said::Nothing => return Ok(()),
            },
            "sent" => returning(svc, id, &r, None).await?,
            _ => {
                let event = Event::Returned {
                    source: back(&name),
                    amount: r.micros(),
                };
                book::movement(svc, &account, event, None, &|_| Ok(Tx::new()), now).await?;
                step(svc, id, r.n, "returning", "returned").await?;
            }
        }
    }
    Ok(())
}

/// The account of a refund, and the source its credit leaves the ledger under.
fn named<H: HttpPost>(
    svc: &Service<H>,
    t: &Topup,
    r: &Refund,
) -> Result<(String, Source), Response> {
    let link = t.link(svc)?;
    let name = Source(format!("refund:{}:{}", link.name, r.n));
    Ok((link.account, name))
}

/// The source its credit comes back under.
fn back(name: &Source) -> Source {
    Source(format!("{}:back", name.0))
}

/// Nothing arrived: the credit comes back next. An event that was tied by its cents alone is
/// somebody else's refund, and counts as what it is.
async fn returning<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    r: &Refund,
    refund: Option<String>,
) -> Result<(), Response> {
    let sql = format!("update credit_refunds set state = 'returning', event_id = {NAMED}, provider_refund = coalesce(provider_refund, ?1) where topup = ?2 and n = ?3 and state = ?4");
    let a = args![refund, id, r.n, r.state.as_str()];
    svc.dbs
        .biz
        .execute(&sql, a)
        .await
        .map(|_| ())
        .map_err(db_err)
}

/// Step 4.
async fn debited<H: HttpPost>(
    svc: &Service<H>,
    t: &Topup,
    r: &Refund,
    now: Now,
) -> Result<(), Response> {
    let mut tx = Tx::new();
    tx.cas(
        Stmt::new("update credit_refunds set state = 'debited' where topup = ? and n = ? and state in ('asked', 'refused')", args![t.topup.as_str(), r.n]),
        CHANGED,
    );
    tx.push(Stmt::new(
        "insert or ignore into refund_requests(checkout_id, payment, cents, day) values(?,?,?,?)",
        args![
            t.checkout.as_str(),
            format!("credits {}", r.n),
            r.paid_cents,
            today(now)
        ],
    ));
    match svc.dbs.biz.commit(&tx).await {
        Ok(_) | Err(TxError::Refused(_)) => Ok(()),
        Err(TxError::Failed(e)) => Err(db_err(e)),
    }
}

/// What the provider says about a refund it was asked for.
enum Said {
    /// It is out, under this name.
    Out(String),
    /// Nothing went out, and nothing will; its name, if the provider had made it.
    NotOut(Option<String>),
    /// Nothing that decides it: asked again later.
    Nothing,
}

/// Step 5: what became of the refund, asking for it if nobody did.
async fn provider<H: HttpPost>(svc: &Service<H>, t: &Topup, r: &Refund) -> Result<Said, Response> {
    let said = |s: RefundState| match s {
        RefundState::Made(id) => Said::Out(id),
        RefundState::Failed(id) => Said::NotOut(Some(id)),
    };
    if r.tried {
        match look_up(svc, t, r).await {
            Ok(Some(s)) => return Ok(said(s)),
            Ok(None) => {}
            Err(()) => return Ok(Said::Nothing),
        }
    } else {
        let sql =
            "update credit_refunds set tried = 1 where topup = ? and n = ? and state = 'debited'";
        svc.dbs
            .biz
            .execute(sql, args![t.topup.as_str(), r.n])
            .await
            .map_err(db_err)?;
    }
    let Some((p, http)) = desk(svc, t) else {
        return Ok(Said::Nothing);
    };
    let e = match p.adapter.refund_named(http, &p.keys, &query(t, r)).await {
        Ok(s) => return Ok(said(s)),
        Err(e) => e,
    };
    log_err(&format!("{}: a credits refund: {e}", p.keys.id));
    if !e.judged() {
        return Ok(Said::Nothing);
    }
    // "already refunded" may mean this very refund
    Ok(match look_up(svc, t, r).await {
        Ok(Some(s)) => said(s),
        Ok(None) => Said::NotOut(None),
        Err(()) => Said::Nothing,
    })
}

/// The provider a top-up was paid at, and the way to it.
fn desk<'a, H: HttpPost>(
    svc: &'a Service<H>,
    t: &Topup,
) -> Option<(&'a Provider, &'a dyn crate::providers::Http)> {
    let found = t.provider.as_deref().and_then(|p| svc.providers.get(p));
    let desk = found.zip(svc.provider_http.as_deref());
    if desk.is_none() {
        log_err("credits: a refund whose provider this server has no settings for");
    }
    desk
}

fn query<'a>(t: &'a Topup, r: &'a Refund) -> NamedRefund<'a> {
    NamedRefund {
        provider_ref: t.provider_ref.as_deref().unwrap_or(""),
        payment: &r.payment,
        n: r.n,
        cents: r.paid_cents,
        currency: &t.currency,
    }
}

/// What the provider has of the refund by its name; an error when it did not say.
async fn look_up<H: HttpPost>(
    svc: &Service<H>,
    t: &Topup,
    r: &Refund,
) -> Result<Option<RefundState>, ()> {
    let (p, http) = desk(svc, t).ok_or(())?;
    p.adapter
        .find_refund(http, &p.keys, &query(t, r))
        .await
        .map_err(|e| {
            log_err(&format!(
                "{}: a credits refund was not looked up: {e}",
                p.keys.id
            ));
        })
}

/// Once a day: whether a sent refund arrived, and whether the ledger has the rows its state says. A
/// `refused` one whose credit left the ledger goes on; what does not fit otherwise is said.
async fn watch<H: HttpPost>(
    svc: &Service<H>,
    t: &Topup,
    r: &Refund,
    now: Now,
) -> Result<Option<&'static str>, Response> {
    let (account, name) = named(svc, t, r)?;
    let out = book::by_source(svc, &account, &name).await?.is_some();
    let came_back = book::by_source(svc, &account, &back(&name))
        .await?
        .is_some();
    let mut wrong = None;
    match r.state.as_str() {
        "refused" if out && !came_back => debited(svc, t, r, now).await?,
        "sent" if out && !came_back => match look_up(svc, t, r).await {
            Ok(Some(RefundState::Made(_))) => {}
            Ok(Some(RefundState::Failed(id))) => returning(svc, &t.topup, r, Some(id)).await?,
            Ok(None) => {
                wrong = Some("the provider does not know a refund it said it made");
            }
            // asked again at the next tick
            Err(()) => return Ok(None),
        },
        "refused" if !out => {}
        "returned" if out && came_back => {}
        _ => wrong = Some("a refund and the ledger do not fit"),
    }
    let sql = "update credit_refunds set checked_day = ? where topup = ? and n = ?";
    svc.dbs
        .biz
        .execute(sql, args![today(now), t.topup.as_str(), r.n])
        .await
        .map_err(db_err)?;
    Ok(wrong)
}

/// The tick's part: every refund that did not come to its end, every sent one the provider says did
/// not arrive, and the ones whose look of the day is due.
pub(crate) async fn tick<H: HttpPost>(svc: &Service<H>, first: bool, now: Now) -> Vec<String> {
    let mut problems = Vec::new();
    let sql = format!(
        "{} where f.state in ('asked', 'debited', 'returning') or (f.state = 'sent' and undone) \
         or (f.checked_day != ?1 and f.asked_day >= ?2) order by random() limit 40",
        select()
    );
    let a = args![today(now), today(now.minus(WATCHED))];
    let rows = match svc.dbs.biz.query(&sql, a).await {
        Ok(rows) => rows,
        Err(e) => return vec![format!("credits: the open refunds were not read: {e}")],
    };
    for row in rows.iter() {
        if late(svc, now) {
            break;
        }
        let (id, r) = (row.str("topup"), Refund::of(&row));
        match one(svc, &id, &r, now).await {
            Ok(None) => {}
            Ok(Some(why)) => problems.push(format!("credits: {why}")),
            Err(e) => problems.push(format!("credits: a refund waits: {}", said(&e))),
        }
        if r.asked_day < today(now)
            && first
            && matches!(latest(svc, &id).await, Ok(Some(r)) if open(&r))
        {
            problems.push("credits: a refund asked for on an earlier day did not come to its end; the credit has left the account: look at the provider's dashboard".into());
        }
    }
    problems
}

async fn one<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    r: &Refund,
    now: Now,
) -> Result<Option<&'static str>, Response> {
    let mut wrong = None;
    if !open(r) && r.checked_day != today(now) {
        let t = topup::read(svc, id).await?.ok_or_else(book::busy)?;
        wrong = watch(svc, &t, r, now).await?;
    }
    bring(svc, id, now).await?;
    Ok(wrong)
}
