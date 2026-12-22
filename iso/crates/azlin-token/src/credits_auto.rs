//! The automatic top-up: off until the account's owner sets it, one charge at a time, within a
//! monthly maximum, and off again after one charge that failed. The payer agreed to it with a
//! top-up that keeps its way to pay; the provider's names of that way stand sealed on the payer
//! side.
//!
//! The ledger decides and remembers the charge (`Event::AutoStart`, `AutoEnd`), so two ticks never
//! start two. Its name is the order of an ordinary top-up, whose row is there once and says how far
//! the charge is (`credit_topups.charge`): `tried` before the provider is asked, with the way to pay
//! it is asked with; `asked` once the provider took it; `refused` once it judged it. An answer that
//! says nothing leaves it `tried`: the next tick looks the charge up by our reference before it asks
//! again, so no charge is made twice and none is given up because the provider was away. The money
//! counts when the provider's verified webhook says so, as for every top-up.

use azlin_contract::Currency;
use azlin_credits::{AutoCharge, ChargeEnd, Event, Micros, Source};
use azlin_proto::args;
use azlin_proto::hrana::{HttpPost, Stmt, Tx};
use azlin_proto::units::Secs;
use serde::{Deserialize, Serialize};

use crate::credits::{self, day, marks, refuse, tags, today, Now};
use crate::credits_money::{bring, said};
use crate::credits_tick::late;
use crate::credits_topup::{self as topup, minor, NewTopup, Pay, Topup, TIER};
use crate::providers::{ChargeState, KeptCharge};
use crate::{credits_book as book, db_err, log_err, tx_err, Response, Service};

/// How long a charge the provider took may wait for its webhook before it counts as failed. Money
/// that comes later is credited as every payment is.
const WAIT: Secs = Secs::new(3 * 86_400);

/// Whether the account keeps a way to pay.
pub(crate) async fn has_method<H: HttpPost>(
    svc: &Service<H>,
    account: &str,
) -> Result<bool, Response> {
    Ok(method(svc, account).await?.is_some())
}

/// What a kept way to pay seals: whose it is, so that it is found from its row, and the provider's
/// names of it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Keeps {
    pub account: String,
    pub kept: String,
}

fn unread() -> Response {
    refuse(500, "internal", "A record of the credits does not read.")
}

struct Kept {
    provider: String,
    method: String,
    /// The provider's names of it.
    kept: String,
}

async fn method<H: HttpPost>(svc: &Service<H>, account: &str) -> Result<Option<Kept>, Response> {
    let tags = tags(svc, "account", account);
    let sql = format!(
        "select * from credit_methods where account_tag in ({}) order by paid_event desc limit 1",
        marks(tags.len())
    );
    let rows = svc
        .dbs
        .biz
        .query(&sql, tags.into_iter().map(Into::into).collect())
        .await
        .map_err(db_err)?;
    let Some(r) = rows.first() else {
        return Ok(None);
    };
    let text = credits::unseal(svc, r.i64("gen"), &r.str("account_tag"), &r.str("kept"))?;
    let keeps: Keeps = serde_json::from_str(&text).map_err(|_| unread())?;
    Ok(Some(Kept {
        provider: r.str("provider"),
        method: r.str("method"),
        kept: keeps.kept,
    }))
}

/// Keeps the way a paid top-up was paid with, as its payer agreed.
pub(crate) async fn keep<H: HttpPost>(
    svc: &Service<H>,
    t: &Topup,
    now: Now,
) -> Result<(), Response> {
    let found = t.provider.as_deref().and_then(|p| svc.providers.get(p));
    let (Some(p), Some(http)) = (found, svc.provider_http.as_deref()) else {
        return Err(refuse(
            503,
            "provider_unavailable",
            "The payment provider is not reachable.",
        ));
    };
    let sql = "select object_id from provider_objects where checkout_id = ? limit 64";
    let rows = svc
        .dbs
        .biz
        .query(sql, args![t.checkout.as_str()])
        .await
        .map_err(db_err)?;
    let objects: Vec<String> = rows.iter().map(|r| r.str("object_id")).collect();
    let kept = match p.adapter.kept_method(http, &p.keys, &objects).await {
        Ok(kept) => kept,
        Err(e) => {
            log_err(&format!(
                "{}: a kept way to pay was not read: {e}",
                p.keys.id
            ));
            if e.retryable() {
                return Err(refuse(
                    503,
                    "provider_unavailable",
                    "The payment provider did not answer.",
                ));
            }
            None
        }
    };
    if let Some(kept) = kept {
        store(svc, t, &p.keys.id, kept, now).await?;
    }
    let sql = "update credit_topups set keep_method = 2 where topup = ? and keep_method = 1";
    svc.dbs
        .biz
        .execute(sql, args![t.topup.as_str()])
        .await
        .map(|_| ())
        .map_err(db_err)
}

/// Stores the way to pay `kept` for the account of `t`. The payment it came from decides: a later
/// one replaces it, under whichever token master it stands, and an earlier one changes nothing.
async fn store<H: HttpPost>(
    svc: &Service<H>,
    t: &Topup,
    provider: &str,
    kept: String,
    now: Now,
) -> Result<(), Response> {
    let sql = "select coalesce(max(id), 0) as id from payment_events where checkout_id = ? and kind = 'paid'";
    let rows = svc
        .dbs
        .biz
        .query(sql, args![t.checkout.as_str()])
        .await
        .map_err(db_err)?;
    let paid = rows.first().map_or(0, |r| r.i64("id"));
    let account = t.link(svc)?.account;
    let master = svc.current_master().await?;
    let tag = credits::tag(&master, "account", &account);
    let all = tags(svc, "account", &account);
    let list = marks(all.len());
    let keeps = Keeps { account, kept };
    let text = serde_json::to_string(&keeps).map_err(|_| unread())?;
    let sealed = credits::seal(&master, &tag, &text);
    let with = |rest: Vec<azlin_proto::hrana::Value>| {
        let mut a: Vec<azlin_proto::hrana::Value> = all.iter().map(|t| t.as_str().into()).collect();
        a.extend(rest);
        a
    };
    let older =
        format!("delete from credit_methods where account_tag in ({list}) and paid_event <= ?");
    let insert = format!(
        "insert into credit_methods(account_tag, provider, method, kept, gen, paid_event, day) \
         select ?, ?, ?, ?, ?, ?, ? where not exists (select 1 from credit_methods where account_tag in ({list}))"
    );
    let mut row = args![
        tag,
        provider,
        t.method.clone().unwrap_or_default(),
        sealed,
        i64::from(master.gen),
        paid,
        today(now)
    ];
    row.extend(with(Vec::new()));
    let tx = Tx::from([Stmt::new(older, with(args![paid])), Stmt::new(insert, row)]);
    svc.dbs.biz.commit(&tx).await.map(|_| ()).map_err(tx_err)
}

/// The tick's part: every account whose balance is low or whose charge is under way.
pub(crate) async fn tick<H: HttpPost>(svc: &Service<H>, now: Now) -> Vec<String> {
    // the ones under way first, so that no crowd of new ones holds them up
    // the rest in no order: an account that fails every time takes nobody's place for good
    let sql = "select account from credit_accounts where auto_state > 0 and (auto_day <= ?1 or auto_day > ?1 + 31) order by auto_state desc, random() limit 40";
    let rows = match svc
        .dbs
        .accounts
        .query(sql, args![i64::from(day(now).0)])
        .await
    {
        Ok(rows) => rows,
        Err(e) => return vec![format!("credits: the automatic top-ups were not read: {e}")],
    };
    let mut problems = Vec::new();
    for account in rows.iter().map(|r| r.str("account")) {
        if late(svc, now) {
            break;
        }
        if let Err(e) = one(svc, &account, now).await {
            problems.push(format!("credits: an automatic top-up waits: {}", said(&e)));
        }
    }
    problems
}

async fn one<H: HttpPost>(svc: &Service<H>, account: &str, now: Now) -> Result<(), Response> {
    let mut b = book::load(svc, account, now)
        .await?
        .ok_or_else(book::no_account)?;
    if b.ledger.auto().pending.is_none() {
        if b.ledger.auto_due(day(now)).is_none() {
            return Ok(());
        }
        let source = Source(azlin_proto::random_id("auto:"));
        match book::movement(
            svc,
            account,
            Event::AutoStart { source },
            None,
            &|_| Ok(Tx::new()),
            now,
        )
        .await
        {
            Ok(_) => {}
            // not due any more, or another tick's is under way
            Err(e) if e.status == 409 => return Ok(()),
            Err(e) => return Err(e),
        }
        b = book::load(svc, account, now)
            .await?
            .ok_or_else(book::no_account)?;
    }
    let Some(charge) = b.ledger.auto().pending.clone() else {
        return Ok(());
    };
    let currency = b.ledger.currency().clone();
    let on = b.ledger.auto().rule.on;
    let Some(end) = charge_once(svc, account, &charge, &currency, on, now).await? else {
        return Ok(());
    };
    let source = Source(format!("{}:end", charge.source.0));
    let event = Event::AutoEnd {
        source,
        charge: charge.source,
        end,
    };
    book::movement(svc, account, event, None, &|_| Ok(Tx::new()), now)
        .await
        .map(|_| ())
}

/// The top-up of a charge, made and asked for once: how it ended, or none while that is open. A
/// charge the provider was not asked for yet is dropped once the owner switched the automatic
/// top-up off (`on`).
async fn charge_once<H: HttpPost>(
    svc: &Service<H>,
    account: &str,
    charge: &AutoCharge,
    currency: &Currency,
    on: bool,
    now: Now,
) -> Result<Option<ChargeEnd>, Response> {
    let request = format!("{account}\n{}", charge.source.0);
    let tags = tags(svc, "request", &request);
    let sql = format!(
        "{} where t.request in ({})",
        topup::SELECT,
        marks(tags.len())
    );
    let read = || async {
        let a = tags.iter().map(|t| t.as_str().into()).collect();
        let rows = svc.dbs.biz.query(&sql, a).await.map_err(db_err)?;
        Ok::<_, Response>(rows.first().map(|r| Topup::of(&r)))
    };
    let t = match read().await? {
        Some(t) => t,
        None if !on => return Ok(Some(ChargeEnd::Dropped)),
        None => {
            let Some(kept) = method(svc, account).await? else {
                return Ok(Some(ChargeEnd::Failed));
            };
            let cents = minor(currency.as_str(), charge.amount.0);
            let new = NewTopup {
                account,
                device: None,
                request: &request,
                said: "auto",
                currency,
                amount: Micros(charge.amount.0),
                cents,
                keep: false,
            };
            let ladder = crate::providers::ladder_method(&svc.providers.registry, &kept.method)
                .unwrap_or("card");
            let (country, rate) = evidence(svc, account).await?;
            let pay = Pay {
                status: "pending",
                method: ladder.to_string(),
                provider: Some((kept.provider.clone(), kept.method.clone())),
                rate,
                country,
            };
            match topup::insert(svc, &new, &pay, now).await? {
                Some(t) => {
                    // the sale's country is the one the payer's own top-ups had
                    if let Some(c) = pay.country.as_deref() {
                        let sql = "insert or ignore into tax_evidence(checkout_id, item, country, day) values(?, 'declared', ?, ?)";
                        svc.dbs
                            .biz
                            .execute(sql, args![t.checkout.as_str(), c, today(now)])
                            .await
                            .map_err(db_err)?;
                    }
                    t
                }
                None => read().await?.ok_or_else(book::busy)?,
            }
        }
    };
    bring(svc, &t.topup, now).await?;
    let waits = now.get() < t.day * 86_400 + WAIT.to_i64();
    match (t.status.as_str(), t.charge.as_deref()) {
        ("approved" | "reversed", _) => Ok(Some(ChargeEnd::Paid)),
        // the provider tried it and it failed: nobody is there to try another card
        ("pending", Some("asked")) if t.failed => end(svc, &t, ChargeEnd::Failed).await,
        ("pending", Some("asked")) if waits => Ok(None),
        // cut behind the provider's refusal: nothing was charged and nothing will be
        ("pending", Some("refused")) => end(svc, &t, ChargeEnd::Failed).await,
        ("pending", None) if !on => end(svc, &t, ChargeEnd::Dropped).await,
        ("pending", None) => {
            let Some(kept) = method(svc, account).await? else {
                return end(svc, &t, ChargeEnd::Failed).await;
            };
            let t = begin(svc, &t, kept.kept).await?;
            ask(svc, &t, now).await
        }
        ("pending", Some("tried")) => match look_up(svc, &t).await? {
            Look::Made(id) => took(svc, &t, &[id], now).await,
            Look::Failed => refused(svc, &t).await,
            Look::Nothing if !on => end(svc, &t, ChargeEnd::Dropped).await,
            Look::Nothing if waits => ask(svc, &t, now).await,
            Look::NoAnswer if waits => Ok(None),
            Look::Nothing | Look::NoAnswer => end(svc, &t, ChargeEnd::Failed).await,
        },
        _ => Ok(Some(ChargeEnd::Failed)),
    }
}

/// Notes that the provider is asked now, and with which way to pay: one that is kept later is not
/// the one a charge under way is looked up by.
async fn begin<H: HttpPost>(svc: &Service<H>, t: &Topup, kept: String) -> Result<Topup, Response> {
    let mut link = t.link(svc)?;
    link.kept = Some(kept);
    let text = serde_json::to_string(&link).map_err(|_| unread())?;
    let sealed = credits::seal_as(svc, t.gen, &t.topup, &text)?;
    let sql = "update credit_topups set charge = 'tried', link = ? where topup = ? and charge is null and link = ?";
    let a = args![sealed, t.topup.as_str(), t.link.as_str()];
    if svc.dbs.biz.execute(sql, a).await.map_err(db_err)? != 1 {
        // another run, or its seal was written again: the next look goes on
        return Err(book::busy());
    }
    topup::read(svc, &t.topup).await?.ok_or_else(book::busy)
}

/// The provider took the charge: what the hourly read-back asks it about when the webhook is lost.
async fn took<H: HttpPost>(
    svc: &Service<H>,
    t: &Topup,
    objects: &[String],
    now: Now,
) -> Result<Option<ChargeEnd>, Response> {
    let provider = t.provider.as_deref().unwrap_or("");
    for o in objects.iter().take(8) {
        let sql = "insert or ignore into provider_objects(provider, object_id, checkout_id, day) values(?,?,?,?)";
        let a = args![provider, o.as_str(), t.checkout.as_str(), today(now)];
        svc.dbs.biz.execute(sql, a).await.map_err(db_err)?;
        let sql =
            "update checkouts set provider_session = coalesce(provider_session, ?) where id = ?";
        svc.dbs
            .biz
            .execute(sql, args![o.as_str(), t.checkout.as_str()])
            .await
            .map_err(db_err)?;
    }
    said_so(svc, t, "asked").await?;
    Ok(None)
}

async fn refused<H: HttpPost>(svc: &Service<H>, t: &Topup) -> Result<Option<ChargeEnd>, Response> {
    said_so(svc, t, "refused").await?;
    end(svc, t, ChargeEnd::Failed).await
}

async fn said_so<H: HttpPost>(svc: &Service<H>, t: &Topup, what: &str) -> Result<(), Response> {
    let sql = "update credit_topups set charge = ? where topup = ? and charge = 'tried'";
    svc.dbs
        .biz
        .execute(sql, args![what, t.topup.as_str()])
        .await
        .map(|_| ())
        .map_err(db_err)
}

/// Closes the checkout of a charge that was not made.
async fn end<H: HttpPost>(
    svc: &Service<H>,
    t: &Topup,
    how: ChargeEnd,
) -> Result<Option<ChargeEnd>, Response> {
    let sql =
        "update checkouts set status = 'declined' where id = ? and tier = ? and status = 'pending'";
    svc.dbs
        .biz
        .execute(sql, args![t.checkout.as_str(), TIER])
        .await
        .map_err(db_err)?;
    Ok(Some(how))
}

/// The country and the VAT rate the payer's own top-ups have: a charge without the payer brings no
/// new evidence.
async fn evidence<H: HttpPost>(
    svc: &Service<H>,
    account: &str,
) -> Result<(Option<String>, u32), Response> {
    let tags = tags(svc, "account", account);
    let sql = format!(
        "select c.vat_country, c.vat_rate_permille from credit_topups t join checkouts c on c.id = t.checkout_id where t.account_tag in ({}) and t.keep_method > 0 and c.status = 'approved' order by t.day desc limit 1",
        marks(tags.len())
    );
    let rows = svc
        .dbs
        .biz
        .query(&sql, tags.into_iter().map(Into::into).collect())
        .await
        .map_err(db_err)?;
    Ok(rows.first().map_or((None, 0), |r| {
        (
            r.opt_str("vat_country"),
            u32::try_from(r.opt_i64("vat_rate_permille").unwrap_or(0)).unwrap_or(0),
        )
    }))
}

/// The charge as the provider reads it.
fn charge<'a>(t: &'a Topup, kept: &'a str) -> KeptCharge<'a> {
    KeptCharge {
        provider_ref: t.provider_ref.as_deref().unwrap_or(""),
        kept,
        amount_cents: minor(&t.currency, u64::try_from(t.amount).unwrap_or(0)),
        currency: &t.currency,
        description: "Azlin credits",
    }
}

/// Asks the provider for the charge.
async fn ask<H: HttpPost>(
    svc: &Service<H>,
    t: &Topup,
    now: Now,
) -> Result<Option<ChargeEnd>, Response> {
    let kept = t.link(svc)?.kept.unwrap_or_default();
    let p = t.provider.as_deref().and_then(|p| svc.providers.get(p));
    let (Some(p), Some(http)) = (p, svc.provider_http.as_deref()) else {
        log_err("credits: an automatic charge whose provider this server has no settings for");
        return Ok(None);
    };
    match p
        .adapter
        .charge_kept(http, &p.keys, &charge(t, &kept))
        .await
    {
        Ok(objects) => took(svc, t, &objects, now).await,
        Err(e) => {
            log_err(&format!("{}: an automatic charge: {e}", p.keys.id));
            if e.judged() {
                refused(svc, t).await
            } else {
                Ok(None)
            }
        }
    }
}

/// What the provider has of a charge it was asked for before.
enum Look {
    Made(String),
    Failed,
    /// It never made it.
    Nothing,
    NoAnswer,
}

async fn look_up<H: HttpPost>(svc: &Service<H>, t: &Topup) -> Result<Look, Response> {
    let kept = t.link(svc)?.kept.unwrap_or_default();
    let p = t.provider.as_deref().and_then(|p| svc.providers.get(p));
    let (Some(p), Some(http)) = (p, svc.provider_http.as_deref()) else {
        log_err("credits: an automatic charge whose provider this server has no settings for");
        return Ok(Look::NoAnswer);
    };
    let from = Now::new(t.day * 86_400);
    let c = charge(t, &kept);
    Ok(match p.adapter.find_charge(http, &p.keys, &c, from).await {
        Ok(Some(ChargeState::Made(id))) => Look::Made(id),
        Ok(Some(ChargeState::Failed)) => Look::Failed,
        Ok(None) => Look::Nothing,
        Err(e) => {
            log_err(&format!(
                "{}: an automatic charge was not looked up: {e}",
                p.keys.id
            ));
            Look::NoAnswer
        }
    })
}
