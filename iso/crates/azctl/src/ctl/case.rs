//! `azctl payments case --month <number> --order <order>`: what we know when a customer writes and wants money back. He sends the
//! number of the order on his receipt and the numbers of the months that his app put on his account. The payer and the account are
//! in two books that do not know of each other (D37), so the two halves are found by what he sent, and nothing here finds one by the
//! other. Somebody with a drive on the old servers sends the key of his account (AzDrive, "Copy account key") in place of the months.
//!
//! Looking changes nothing. Money goes back with `payments refund` or `payments cash refund`, whose `--month` or `--account` says
//! where the months of the order end ([`ending`]).

use azinit::util::human_bytes;
use azlin_proto::args;
use azlin_proto::fill::{Fill, Hours, COMPLETE};
use azlin_proto::rowsig;
use azlin_proto::units::{ByteSize, NodeClock, UnixSecs, WorkerClock};
use azlin_token::ending::{self, On, Order, Refused, Settled};
use azlin_token::ending_months::MonthNumber;
use serde::Serialize;

use super::control::Ctl;
use super::out;
use super::payments::{dashboard_url, money, EventBrief};

/// What `--account` takes when nobody can say where the months of an order are.
pub const NOBODY: &str = "none";

/// Where the months of an order are, as the operator typed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Said<'a> {
    /// He did not say it.
    Nothing,
    /// `--account none`: nobody knows it.
    Nobody,
    /// `--account <key>`: on the drive that has this account key.
    Key(&'a str),
    /// `--month <number>`, once for each month.
    Months(&'a [MonthNumber]),
}

impl<'a> Said<'a> {
    /// The two options of the command line, which never come together.
    #[must_use]
    pub fn of(account: Option<&'a str>, months: &'a [MonthNumber]) -> Said<'a> {
        match account.map(str::trim) {
            Some(NOBODY) => Said::Nobody,
            Some(key) => Said::Key(key),
            None if months.is_empty() => Said::Nothing,
            None => Said::Months(months),
        }
    }

    /// The same as options, for a command that is shown.
    fn options(self) -> String {
        match self {
            Said::Nothing => String::new(),
            Said::Nobody => format!(" --account {NOBODY}"),
            Said::Key(key) => format!(" --account {key}"),
            Said::Months(months) => months
                .iter()
                .map(|month| format!(" --month {}", month.as_str()))
                .collect(),
        }
    }
}

/// Where the months of an order are, after a look into the books.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Held {
    /// Nobody can say: they count as used.
    Nobody,
    Drive(String),
    Months(Vec<MonthNumber>),
}

impl Held {
    fn on(&self) -> On<'_> {
        match self {
            Held::Nobody => On::Nobody,
            Held::Drive(id) => On::Drive(id),
            Held::Months(months) => On::Months(months),
        }
    }
}
/// The days of bytes the text shows.
const SHOWN: usize = 31;

/// What a drive held on a day.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct DayBytes {
    pub day: String,
    pub bytes: ByteSize,
}

/// The account of the old servers: one drive.
#[derive(Debug, Clone, Serialize)]
pub struct Account {
    pub drive: String,
    pub tier: String,
    pub status: String,
    pub made: String,
    pub paid_until: Option<String>,
    /// Something was in it for the first time, and it was found empty again.
    pub first_upload: Option<String>,
    pub end: Option<String>,
    /// Since it was made: hours in which something was stored, and hours nobody looked.
    pub hours_stored: u32,
    pub hours_unknown: u32,
    pub days: Vec<DayBytes>,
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
    /// The drive of an account key. A month is looked up in the books of the payments, which do not know what is stored.
    pub account: Option<Account>,
    pub order: Option<OrderDoc>,
    /// What the end of the order comes to now, or came to when it was ended.
    pub settled: Option<Settled>,
    /// The commands that send the money back and end the order; none when nothing is due.
    pub commands: Vec<String>,
}

/// The day `t` is in, counted from 1970.
fn day_of(t: i64) -> i64 {
    t.div_euclid(86_400)
}

fn ymd(t: i64) -> String {
    azlin_proto::time::ymd(t)
}

fn hour(t: UnixSecs<NodeClock>) -> String {
    azlin_proto::time::rfc3339(t.get())
}

/// The drive whose account key is `key`. The key has to be of a device that bought the drive or picked it up, and that was
/// not removed since: every member has a key, and the time on a shared drive is not a member's to give back. The id of a
/// drive is no key, for whoever it shares a folder with sees it.
///
/// # Errors
/// No such key, one of somebody else on the drive, or one that a token master did not write.
pub async fn find(ctl: &Ctl, key: &str) -> anyhow::Result<String> {
    let sql = "select k.id, k.drive, k.family, k.pubkey, k.mac, t.member, t.revoked_at is null and t.family is not null as live from device_keys k left join drive_tokens t on t.family = k.family where k.pubkey = ?";
    let rows = ctl.client.query(sql, args![key.trim()]).await?;
    let held = ctl.token_masters()?;
    let mut why = "no account has this key".to_string();
    for r in rows.iter() {
        let drive = r.str("drive");
        let msg = azlin_token::archive::device_key_msg(
            &r.str("id"),
            &drive,
            &r.str("family"),
            &r.str("pubkey"),
        );
        if !rowsig::mac_ok(&held, &msg, r.opt_str("mac").as_deref()) {
            return Err(out::err(
                out::REFUSED,
                "the record of this key is not one our server wrote: do not act on it",
            ));
        }
        let member = r.opt_str("member").unwrap_or_default();
        if r.i64("live") != 1 {
            why = "this key is of a device that was removed from its drive".into();
        } else if !azlin_token::drives::bought_it(&member) {
            return Err(out::err(out::REFUSED, format!(
                "this key is of the member {member} of a drive that somebody else bought: ask for the key from the computer it was bought on"
            )));
        } else {
            return Ok(drive);
        }
    }
    Err(out::err(out::NOT_FOUND, why))
}

/// What the leaders saw in the bucket of `drive`. A row that does not open is left out, which makes its hours unknown, and
/// one that names an hour after the database took it is of a node whose clock runs ahead: it says nothing.
pub(crate) async fn fill_of(ctl: &Ctl, drive: &str) -> anyhow::Result<Fill> {
    // the drive in the accounts, then its bucket in the control database: no statement reads two databases
    let books = books(ctl);
    let sql = "select bucket from drives where id = ?";
    let rows = books.accounts.query(sql, args![drive]).await?;
    let Some(bucket) = rows.first().map(|r| r.str("bucket")) else {
        return Ok(Fill::default());
    };
    let sql = "select block_id from buckets where name = ?";
    let rows = books.ctl.query(sql, args![bucket.clone()]).await?;
    let names: std::collections::BTreeMap<i64, String> = ctl
        .blocks()
        .await?
        .iter()
        .map(|b| (b.id, b.name.clone()))
        .collect();
    let Some(block) = rows
        .first()
        .map(|r| r.i64("block_id"))
        .filter(|id| names.contains_key(id))
    else {
        return Ok(Fill::default());
    };
    let looks = ctl
        .client
        .query(
            "select at from bucket_fill where bucket = ? and block_id = ? and at <= coalesce(received_at, at) + 3600",
            args![COMPLETE, block],
        )
        .await?;
    let seen = ctl
        .client
        .query(
            "select at, sealed, block_id from bucket_fill where bucket = ? and at <= coalesce(received_at, at) + 3600 order by at",
            args![bucket],
        )
        .await?;
    let mut bytes = Vec::new();
    let mut shut = Vec::new();
    for r in seen.iter() {
        let read = names
            .get(&r.i64("block_id"))
            .and_then(|name| ctl.block_key(name).ok())
            .and_then(|key| key.unseal_b64(&r.str("sealed")).ok())
            .and_then(|text| String::from_utf8(text).ok()?.parse::<u64>().ok());
        match read {
            Some(n) => bytes.push((UnixSecs::new(r.i64("at")), n)),
            None => shut.push(day_of(r.i64("at"))),
        }
    }
    let looks = looks
        .iter()
        .map(|r| r.i64("at"))
        .filter(|at| !shut.contains(&day_of(*at)))
        .map(UnixSecs::new);
    let fill = Fill::new(looks.collect::<Vec<_>>(), bytes);
    // the leader's hourly rows of the whole block: a look that found nothing new leaves none of its own
    let beat = ctl
        .client
        .query(
            "select max(at) as at from quota_usage where block_id = ? and at <= coalesce(received_at, at) + 3600",
            args![block],
        )
        .await?;
    Ok(match beat.first().and_then(|r| r.opt_i64("at")) {
        Some(at) => fill.looked(UnixSecs::new(at)),
        None => fill,
    })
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

async fn account(ctl: &Ctl, drive: &str, now: UnixSecs<WorkerClock>) -> anyhow::Result<Account> {
    let sql = "select tier, status, created_at, period_until from drives where id = ?";
    let rows = ctl.client.query(sql, args![drive]).await?;
    let r = rows
        .first()
        .ok_or_else(|| out::err(out::NOT_FOUND, format!("no drive {drive}")))?;
    let fill = fill_of(ctl, drive).await?;
    let made = r.i64("created_at");
    let Hours { held, unknown } = fill.hours(UnixSecs::new(made), UnixSecs::new(now.get()));
    Ok(Account {
        drive: drive.to_string(),
        tier: r.str("tier"),
        status: r.str("status"),
        made: ymd(made),
        paid_until: r.opt_i64("period_until").map(ymd),
        first_upload: fill.first().map(hour),
        end: fill.end().map(hour),
        hours_stored: held,
        hours_unknown: unknown,
        days: fill
            .days()
            .into_iter()
            .map(|(day, bytes)| DayBytes {
                day: ymd(day.get()),
                bytes,
            })
            .collect(),
    })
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

/// The token masters, the one in use first, where a drive or an account is read and written; an order without one needs none.
fn masters(ctl: &Ctl, at: &Held) -> anyhow::Result<Vec<azlin_proto::master::MasterKey>> {
    match at {
        Held::Drive(_) | Held::Months(_) => ctl.token_masters(),
        Held::Nobody => Ok(Vec::new()),
    }
}

/// Where the months are that the operator named. The months themselves are looked up by [`plan`].
pub(crate) async fn named(ctl: &Ctl, said: Said<'_>) -> anyhow::Result<Held> {
    match said {
        Said::Nothing | Said::Nobody => Ok(Held::Nobody),
        Said::Key(key) => find(ctl, key).await.map(Held::Drive),
        Said::Months(months) => Ok(Held::Months(months.to_vec())),
    }
}

/// What ending `order` with its months at `at` comes to; what it came to when it is ended.
pub(crate) async fn plan(ctl: &Ctl, order: &str, at: &Held) -> anyhow::Result<(Fill, Settled)> {
    let fill = match at {
        Held::Drive(id) => fill_of(ctl, id).await?,
        Held::Nobody | Held::Months(_) => Fill::default(),
    };
    let held = masters(ctl, at)?;
    let settled = ending::plan(
        books(ctl),
        ctl.drive_macs(&held)?,
        order,
        at.on(),
        &fill,
        clock(ctl).await?,
    )
    .await
    .map_err(refused)?;
    Ok((fill, settled))
}

/// Ends `order` with its months at `at`; `agreed` is the sum the operator gave by hand. What it came to may be another sum than
/// [`plan`]'s: a month was handed out or put on the drive in between.
pub(crate) async fn end(
    ctl: &Ctl,
    order: &str,
    at: &Held,
    fill: &Fill,
    agreed: Option<i64>,
) -> anyhow::Result<Settled> {
    let held = masters(ctl, at)?;
    ending::end(
        books(ctl),
        ctl.drive_macs(&held)?,
        order,
        at.on(),
        fill,
        agreed,
        clock(ctl).await?,
    )
    .await
    .map_err(refused)
}

fn refused(why: Refused) -> anyhow::Error {
    match why {
        Refused::NoOrder | Refused::NoDrive | Refused::NoMonth => {
            out::err(out::NOT_FOUND, why.to_string())
        }
        Refused::Db(e) => e.into(),
        _ => out::err(out::REFUSED, why.to_string()),
    }
}

/// The steps of a refund that ends its order, in words.
pub(crate) fn steps(order: &str, at: &Held, s: &Settled) -> Vec<String> {
    let mut out = vec![format!(
        "end order {order}: it gives no month any more, and a monthly plan is ended at its provider"
    )];
    out.push(match (at, s.drive_until) {
        (Held::Drive(d), Some(until)) if until.get() <= azinit::util::now() => format!(
            "take {} paid hour(s) and what is left of a free month off drive {d}: it has no time left and is read-only from now on; nothing on it is erased",
            s.back_hours
        ),
        (Held::Drive(d), Some(until)) => format!(
            "take {} paid hour(s) and what is left of a free month off drive {d}: it is paid until {} then",
            s.back_hours,
            ymd(until.get())
        ),
        (Held::Drive(d), None) => format!("drive {d} stays as it is: it has no time that this order can give back"),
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
        Held::Nobody | Held::Drive(_) => 0,
    }
}

/// `payments case` for what the customer sent, `said`, and the number of his order.
pub async fn doc(ctl: &Ctl, said: Said<'_>, order: Option<&str>) -> anyhow::Result<CaseDoc> {
    let at = named(ctl, said).await?;
    let account = match &at {
        Held::Drive(drive) => Some(account(ctl, drive, clock(ctl).await?).await?),
        Held::Nobody | Held::Months(_) => None,
    };
    let Some(id) = order.map(str::trim) else {
        return Ok(CaseDoc {
            account,
            order: None,
            settled: None,
            commands: Vec::new(),
        });
    };
    let found = ending::order(books(ctl), id)
        .await?
        .ok_or_else(|| out::err(out::NOT_FOUND, format!("no order {id}")))?;
    let (doc, cash) = order_doc(ctl, &found).await?;
    let (_, settled) = plan(ctl, id, &at).await?;
    let at = said.options();
    let mut commands = Vec::new();
    if settled.due_cents > 0 && cash {
        commands.push(format!(
            "azctl payments cash refund <the activation code>{at}"
        ));
    } else if settled.due_cents > 0 {
        commands.extend(
            doc.events
                .iter()
                .rev()
                .filter(|e| e.kind == "paid")
                .take(1)
                .map(|e| format!("azctl payments refund {}{at}", e.id)),
        );
    }
    Ok(CaseDoc {
        account,
        order: Some(doc),
        settled: Some(settled),
        commands,
    })
}

/// `payments case` without a key: the orders that were ended and whose money is not back.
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

/// The drive of an account key, in words.
fn account_text(a: &Account) -> String {
    let or = |t: &Option<String>| t.clone().unwrap_or_else(|| "-".into());
    let mut out = format!(
        "drive {}: {}, {}, made {}, paid until {}\n  stored: {} hour(s) since then, first upload {}, empty since {}\n",
        a.drive,
        a.tier,
        a.status,
        a.made,
        or(&a.paid_until),
        a.hours_stored,
        or(&a.first_upload),
        or(&a.end),
    );
    if a.hours_unknown > 0 {
        out.push_str(&format!(
            "  {} hour(s) were not looked at; they count as used\n",
            a.hours_unknown
        ));
    }
    for d in a.days.iter().skip(a.days.len().saturating_sub(SHOWN)) {
        out.push_str(&format!("  {}  {}\n", d.day, human_bytes(d.bytes.get())));
    }
    out
}

pub fn text(doc: &CaseDoc) -> String {
    let mut out = doc.account.as_ref().map(account_text).unwrap_or_default();
    let (Some(o), Some(s)) = (&doc.order, &doc.settled) else {
        return out;
    };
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
        "  used: {} of {} paid hour(s), {} of them in the free month: {}\n  paid {}, back so far {}, can go back {}\n",
        s.used_hours,
        s.paid_hours,
        s.free_hours,
        sum(s.value_cents),
        sum(o.paid_cents),
        sum(o.back_cents),
        sum(s.due_cents),
    ));
    if doc.account.is_none() {
        out.push_str(&match s.drive_until {
            Some(until) => format!(
                "  {} day(s) go off the account that has these months; it is paid until {} then\n",
                s.back_hours / 24,
                ymd(until.get())
            ),
            None => format!("  {} day(s) of these months go back\n", s.back_hours / 24),
        });
    }
    if doc.account.as_ref().is_some_and(|a| a.tier != o.tier) {
        out.push_str("  the drive has another size than the order, so the months of the order are not found on it\n");
    }
    for c in &doc.commands {
        out.push_str(&format!("  {c}\n"));
    }
    out
}

#[cfg(test)]
#[path = "case_tests.rs"]
mod tests;
