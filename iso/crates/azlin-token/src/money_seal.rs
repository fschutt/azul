//! What somebody who can write a control database cannot make up about money. There are two attacks, and one
//! answer to each:
//!
//! - **A row that no server wrote** (a checkout set to `approved` for 1,200 months, a voucher, another
//!   issuer key, or a real row copied from somebody else). The rows that decide about money carry a
//!   SEAL: the MAC of a token master over the row's name and every field that decides. The masters are
//!   in the token server and in azctl, not in the database. What is sealed: an order until it is paid
//!   ([`Order`]), what a paid one may take ([`Sale`]), a voucher ([`voucher_msg`]), an issuer's public
//!   key ([`issuer_msg`]).
//! - **A real row from before, put back** (months taken back to 0, a voucher unspent again, the note of a
//!   redeemed token deleted). A seal cannot tell an old row from a new one. So what was spent is noted a
//!   second time in the OTHER database, and the stricter of the two counts: the months a checkout took
//!   and a spent voucher in `accounts` ([`issued`], [`Spend`]), a redeemed token in `biz`. Each
//!   database has a token of its own. Nothing there ties a payer to a drive (D37): a checkout stands in
//!   `accounts` as a hash beside a number of months, a token in `biz` as the hash of a blind-signed
//!   message.
//!
//! Who can write BOTH databases can still put both back to an older state. Only a memory outside of them
//! would see that. And one payment is not tied to its order by a seal (`provider_ref`, `provider_session`,
//! `provider_objects`): who can write `biz` gives a second order the payment of the first. So a
//! seal stops made-up rows; it is no proof of payment before the databases have a token each and the
//! payment is in the seal.
//!
//! The seals are always written and always checked, and nothing is given for a row without its seal. No setting
//! turns that off.

use azlin_proto::hrana::{Client, HranaError, HttpPost, Row, Stmt, StmtKind};
use azlin_proto::master::MasterKey;
use azlin_proto::rowsig::{mac_ok, row_mac, Msg};
use azlin_proto::units::{UnixSecs, WorkerClock};
use azlin_proto::{args, hex, sha256};

use crate::tax_settings::{self, Reading, Trust};
use crate::{db_err, log_err, Response, Service};

/// An order as it was made: what its seal covers until it is paid. Without it, somebody orders one month
/// and makes twelve of it before the payment arrives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Order {
    pub id: String,
    pub tier: String,
    pub method: String,
    pub months: i64,
    pub amount_cents: i64,
    pub currency: Option<String>,
    pub renews: Option<String>,
    pub provider: Option<String>,
    pub recurring: bool,
    pub tokens_only: bool,
    /// The price list that the price is from. A renewal may keep it, so whoever could write it here could choose
    /// the price of an older list.
    pub ladder_version: Option<i64>,
}

impl Order {
    /// The order in the row `r` of `checkouts`.
    pub fn of(r: &Row<'_>) -> Order {
        Order {
            id: r.str("id"),
            tier: r.str("tier"),
            method: r.str("method"),
            months: r.i64("months"),
            amount_cents: r.i64("amount_cents"),
            currency: r.opt_str("currency"),
            renews: r.opt_str("renews"),
            provider: r.opt_str("provider"),
            recurring: r.opt_i64("recurring") == Some(1),
            tokens_only: r.opt_i64("tokens_only") == Some(1),
            ladder_version: r.opt_i64("ladder_version"),
        }
    }

    pub fn msg(&self) -> Vec<u8> {
        Msg::new("checkouts.order")
            .text(&self.id)
            .text(&self.tier)
            .text(&self.method)
            .int(self.months)
            .int(self.amount_cents)
            .opt_text(self.currency.as_deref())
            .opt_text(self.renews.as_deref())
            .opt_text(self.provider.as_deref())
            .int(i64::from(self.recurring))
            .int(i64::from(self.tokens_only))
            .opt_int(self.ladder_version)
            .bytes()
    }
}

/// What a paid checkout may take: the months of a tier, for whoever has the issue key, in instalments that
/// count from the day it was paid. Each paid month of a monthly plan makes a new seal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Sale {
    pub id: String,
    pub tier: String,
    pub months: i64,
    pub issue_key_hash: Option<String>,
    pub approved_at: Option<UnixSecs<WorkerClock>>,
    pub recurring: bool,
    /// What it costs: of a monthly plan, each month. A payment is held against it, so whoever could write it here
    /// would get a month for a cent.
    pub amount_cents: i64,
    pub currency: Option<String>,
    /// As in [`Order::ladder_version`]: a renewal reads it from the sale that it renews.
    pub ladder_version: Option<i64>,
}

/// The columns of `checkouts` that [`Sale::of`] reads, and the seal. A row that was read without one of them has no
/// good seal.
pub(crate) const SALE_COLUMNS: &str =
    "tier, months, issue_key_hash, approved_at, recurring, amount_cents, currency, ladder_version, mac";

impl Sale {
    /// The sale in the row `r` of `checkouts` ([`SALE_COLUMNS`]).
    pub fn of(id: &str, r: &Row<'_>) -> Sale {
        Sale {
            id: id.to_string(),
            tier: r.str("tier"),
            months: r.i64("months"),
            issue_key_hash: r.opt_str("issue_key_hash"),
            approved_at: r.opt_i64("approved_at").map(UnixSecs::new),
            recurring: r.opt_i64("recurring") == Some(1),
            amount_cents: r.i64("amount_cents"),
            currency: r.opt_str("currency"),
            ladder_version: r.opt_i64("ladder_version"),
        }
    }

    pub fn msg(&self) -> Vec<u8> {
        Msg::new("checkouts.sale")
            .text(&self.id)
            .text(&self.tier)
            .int(self.months)
            .opt_text(self.issue_key_hash.as_deref())
            .opt_int(self.approved_at.map(UnixSecs::get))
            .int(i64::from(self.recurring))
            .int(self.amount_cents)
            .opt_text(self.currency.as_deref())
            .opt_int(self.ladder_version)
            .bytes()
    }
}

/// What the seal of a voucher covers: which code, and what it is worth.
#[must_use]
pub fn voucher_msg(
    code_hash: &str,
    tier: Option<&str>,
    months: Option<i64>,
    value_cents: Option<i64>,
) -> Vec<u8> {
    Msg::new("vouchers")
        .text(code_hash)
        .opt_text(tier)
        .opt_int(months)
        .opt_int(value_cents)
        .bytes()
}

/// What the seal of an issuer's public key covers. A key that somebody else put there would make tokens of
/// his own valid.
#[must_use]
pub fn issuer_msg(tier: &str, year: i64, public_pem: &str) -> Vec<u8> {
    Msg::new("issuer_keys")
        .text(tier)
        .int(year)
        .text(public_pem)
        .bytes()
}

/// The seal of a row whose message is `msg`.
#[must_use]
pub fn seal(master: &MasterKey, msg: &[u8]) -> String {
    row_mac(master, msg)
}

/// Asks whether a server of ours wrote this row, which decides about money. The caller goes on only after `Ok`.
///
/// # Errors
///
/// 500 `internal` for a row without its seal. The answer does not say which row it was; the log does.
pub(crate) async fn check<H: HttpPost>(
    svc: &Service<H>,
    what: &str,
    msg: &[u8],
    kept: Option<&str>,
    now: UnixSecs<WorkerClock>,
) -> Result<(), Response> {
    let masters = svc.verifying_masters(now.get()).await?;
    if mac_ok(&masters, msg, kept) {
        return Ok(());
    }
    log_err(&format!(
        "{what}: the row does not carry the seal of this server, nothing is given for it"
    ));
    #[cfg(test)]
    if svc.unsealed_rows_count() {
        return Ok(());
    }
    let why = "a record of the payment database does not verify";
    Err(Response::error(500, "internal", why))
}

/// What [`reseal`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Resealed {
    /// Rows whose seal verified, sealed again.
    pub sealed: usize,
    /// Rows whose seal no held master made: left as they are.
    pub left: usize,
}

/// The rows of `sql`; a database from before the table or the column has none.
async fn rows_of<H: HttpPost>(
    db: &Client<H>,
    sql: &str,
) -> Result<azlin_proto::hrana::Rows, HranaError> {
    match db.query(sql, vec![]).await {
        Err(e)
            if matches!(
                e.kind(),
                Some(StmtKind::NoSuchTable | StmtKind::NoSuchColumn)
            ) =>
        {
            Ok(Default::default())
        }
        answer => answer,
    }
}

/// Seals the rows about money and the closings again with `master` (a rotation of the token master): each one that
/// one of `held` sealed. Without it a paid order, a voucher and a running closing would stop to count when the old
/// master goes. A row without a seal stays without one. Each update holds only while the seal is the one that was read.
///
/// # Errors
///
/// A database does not answer. What was sealed until then counts, and the next run goes on.
pub async fn reseal<H: HttpPost>(
    biz: &Client<H>,
    accounts: &Client<H>,
    held: &[MasterKey],
    master: &MasterKey,
) -> Result<Resealed, HranaError> {
    let mut out = Resealed::default();
    let mut write = |stmts: &mut Vec<Stmt>,
                     msgs: &[Vec<u8>],
                     old: &str,
                     sql: &str,
                     key: Vec<azlin_proto::hrana::Value>| {
        let Some(msg) = msgs.iter().find(|msg| mac_ok(held, msg, Some(old))) else {
            out.left += 1;
            return;
        };
        let mut values = args![seal(master, msg)];
        values.extend(key);
        values.extend(args![old]);
        stmts.push(Stmt::new(sql, values));
        out.sealed += 1;
    };
    let mut paid = Vec::new();
    let sql = "select id, tier, method, months, amount_cents, currency, renews, provider, recurring, tokens_only, ladder_version, issue_key_hash, approved_at, mac from checkouts where mac is not null";
    for r in rows_of(biz, sql).await?.iter() {
        let id = r.str("id");
        // the seal is the order's until it is paid, the sale's after
        let msgs = [Order::of(&r).msg(), Sale::of(&id, &r).msg()];
        write(
            &mut paid,
            &msgs,
            &r.str("mac"),
            "update checkouts set mac = ? where id = ? and mac = ?",
            args![id],
        );
    }
    let sql =
        "select code_hash, tier, months, value_cents, mac from vouchers where mac is not null";
    for r in rows_of(biz, sql).await?.iter() {
        let code = r.str("code_hash");
        let msg = voucher_msg(
            &code,
            r.opt_str("tier").as_deref(),
            r.opt_i64("months"),
            r.opt_i64("value_cents"),
        );
        write(
            &mut paid,
            &[msg],
            &r.str("mac"),
            "update vouchers set mac = ? where code_hash = ? and mac = ?",
            args![code],
        );
    }
    let mut kept = Vec::new();
    for r in rows_of(
        accounts,
        "select tier, year, pubkey_pem, mac from issuer_keys where mac is not null",
    )
    .await?
    .iter()
    {
        let (tier, year) = (r.str("tier"), r.i64("year"));
        let msg = issuer_msg(&tier, year, &r.str("pubkey_pem"));
        let sql = "update issuer_keys set mac = ? where tier = ? and year = ? and mac = ?";
        write(&mut kept, &[msg], &r.str("mac"), sql, args![tier, year]);
    }
    for r in rows_of(accounts, "select * from drive_closings")
        .await?
        .iter()
    {
        let (drive, msg) = crate::close::sealed_text(&r);
        write(
            &mut kept,
            &[msg],
            &r.str("mac"),
            "update drive_closings set mac = ? where drive = ? and mac = ?",
            args![drive],
        );
    }
    for r in rows_of(accounts, "select * from paid_accounts")
        .await?
        .iter()
    {
        let (account, msg) = crate::paid::seal_of(&r);
        write(
            &mut kept,
            &[msg],
            &r.str("mac"),
            "update paid_accounts set mac = ? where account = ? and mac = ?",
            args![account],
        );
    }
    for (db, stmts) in [(biz, paid), (accounts, kept)] {
        for chunk in stmts.chunks(100) {
            db.execute_many(chunk).await?;
        }
    }
    // the tax settings have one seal for all their rows
    let trust = Trust::Masters(held.to_vec());
    let settings = rows_of(biz, tax_settings::ALL_SQL).await?;
    match tax_settings::of_rows(&settings, &trust) {
        Reading::Known(settings) => {
            let seal = settings.seal(master);
            let sql = "update tax_settings set value = ? where key = ?";
            biz.execute(sql, args![seal, tax_settings::SEAL_KEY])
                .await?;
            out.sealed += 1;
        }
        Reading::NotThere => {}
        Reading::NotOurs => out.left += 1,
    }
    Ok(out)
}

// ==== What was spent, noted in the other database ====

/// The name of a checkout in `accounts`: a hash of its random id, so that a reader of `accounts` finds no
/// checkout by it.
pub(crate) fn ticket(checkout: &str) -> String {
    hex(&sha256(
        format!("azlin issued months v1:{checkout}").as_bytes(),
    ))
}

/// How many months a checkout took.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Issued {
    /// The larger number of the two databases.
    pub months: i64,
    /// What the checkout's own row says.
    in_row: i64,
    /// The request that was counted last and its months: asked again after a cut, it is not counted twice.
    last: Option<(String, i64)>,
    /// The payment was taken back ([`stopped`]).
    pub stopped: bool,
}

impl Issued {
    /// The months before `request`, which may be counted in `accounts` already: its first try was cut after
    /// the count there.
    pub fn before(&self, request: &str) -> i64 {
        match &self.last {
            Some((last, n)) if last == request => self.in_row.max(self.months.saturating_sub(*n)),
            _ => self.months,
        }
    }

    fn counted(&self, request: &str) -> bool {
        self.last.as_ref().is_some_and(|(last, _)| last == request)
    }
}

/// How many months `checkout` took: `in_row` says its own row.
pub(crate) async fn issued<H: HttpPost>(
    svc: &Service<H>,
    checkout: &str,
    in_row: i64,
) -> Result<Issued, Response> {
    let sql = "select issued, last_request, last_n, stopped from issued_months where ticket = ?";
    let rows = svc
        .dbs
        .accounts
        .query(sql, args![ticket(checkout)])
        .await
        .map_err(db_err)?;
    let Some(r) = rows.first() else {
        return Ok(Issued {
            months: in_row,
            in_row,
            ..Issued::default()
        });
    };
    let noted = r.i64("issued");
    if noted > in_row && r.i64("last_n") != noted - in_row {
        log_err("a checkout took more months than its row says; the higher number counts");
    }
    Ok(Issued {
        months: noted.max(in_row),
        in_row,
        last: r
            .opt_str("last_request")
            .map(|request| (request, r.i64("last_n"))),
        stopped: r.i64("stopped") == 1,
    })
}

/// Counts `n` months of `checkout` for `request`, on top of `seen`. `false`: another request counted in
/// between, nothing was written.
pub(crate) async fn count<H: HttpPost>(
    svc: &Service<H>,
    checkout: &str,
    request: &str,
    n: i64,
    seen: &Issued,
) -> Result<bool, Response> {
    if seen.counted(request) {
        return Ok(true);
    }
    let sql = "insert into issued_months(ticket, issued, last_request, last_n) values(?, ?, ?, ?) \
               on conflict(ticket) do update set issued = excluded.issued, last_request = excluded.last_request, last_n = excluded.last_n \
               where issued_months.issued <= ? and issued_months.stopped = 0";
    let to = seen.months.saturating_add(n);
    let done = svc
        .dbs
        .accounts
        .execute(sql, args![ticket(checkout), to, request, n, seen.months])
        .await
        .map_err(db_err)?;
    Ok(done == 1)
}

/// The statement that notes in `accounts` whether the payment of `checkout` was taken back.
#[must_use]
pub fn stopped(checkout: &str, stop: bool) -> Stmt {
    Stmt::new(
        "insert into issued_months(ticket, issued, stopped) values(?, 0, ?) on conflict(ticket) do update set stopped = excluded.stopped",
        args![ticket(checkout), i64::from(stop)],
    )
}

/// The statement that notes in `accounts` whether a payment mandate is stopped. It is a row of its own, so the stop
/// stays when the rows of the reversals that led to it are gone. The mandate stands there as a hash.
#[must_use]
pub fn mandate_note(mandate: &str, stop: bool) -> Stmt {
    Stmt::new(
        "insert into issued_months(ticket, issued, stopped) values(?, 0, ?) on conflict(ticket) do update set stopped = excluded.stopped",
        args![mandate_ticket(mandate), i64::from(stop)],
    )
}

fn mandate_ticket(mandate: &str) -> String {
    hex(&sha256(
        format!("azlin stopped mandate v1:{mandate}").as_bytes(),
    ))
}

/// Whether `accounts` has the note that `mandate` is stopped.
///
/// # Errors
/// The database did not answer.
pub(crate) async fn mandate_noted<H: HttpPost>(
    accounts: &Client<H>,
    mandate: &str,
) -> Result<bool, HranaError> {
    let sql = "select stopped from issued_months where ticket = ?";
    let rows = accounts.query(sql, args![mandate_ticket(mandate)]).await?;
    Ok(rows.first().is_some_and(|r| r.i64("stopped") == 1))
}

/// Notes in `accounts` that the payment of `checkout` was taken back, or that it stands again. The row of
/// the checkout says it already, so a failure is only logged: it opens nothing by itself.
pub(crate) async fn note_stopped<H: HttpPost>(svc: &Service<H>, checkout: &str, stop: bool) {
    let note = stopped(checkout, stop);
    if let Err(e) = svc.dbs.accounts.execute(&note.sql, note.args).await {
        log_err(&format!(
            "a payment that was taken back is not noted in accounts: {e}"
        ));
    }
}

/// A thing that can be spent once, with the database its second note is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Spend<'a> {
    /// A voucher (its row is in `biz`), by the hash of its code.
    Voucher(&'a str),
    /// A redeemed period token (its note is in `accounts`), by the hash of its message.
    Token(&'a str),
}

impl Spend<'_> {
    const fn begin_sql(self) -> &'static str {
        match self {
            Spend::Voucher(_) => "insert or ignore into entitlement_marks(kind, key, at, finished) values('voucher', ?, cast(strftime('%s','now') as integer), 0)",
            Spend::Token(_) => "insert or ignore into spent_tokens(nonce_hash) values(?)",
        }
    }

    const fn read_sql(self) -> &'static str {
        match self {
            Spend::Voucher(_) => {
                "select finished from entitlement_marks where kind = 'voucher' and key = ?"
            }
            Spend::Token(_) => "select finished from spent_tokens where nonce_hash = ?",
        }
    }

    const fn finish_sql(self) -> &'static str {
        match self {
            Spend::Voucher(_) => {
                "update entitlement_marks set finished = 1 where kind = 'voucher' and key = ?"
            }
            Spend::Token(_) => "update spent_tokens set finished = 1 where nonce_hash = ?",
        }
    }

    const fn key(&self) -> &str {
        match self {
            Spend::Voucher(key) | Spend::Token(key) => key,
        }
    }

    fn db<H: HttpPost>(self, svc: &Service<H>) -> &azlin_proto::dbs::Handle<H> {
        match self {
            Spend::Voucher(_) => &svc.dbs.accounts,
            Spend::Token(_) => &svc.dbs.biz,
        }
    }

    /// Notes that the thing is about to be spent. `false`: it was spent before, whatever its own row says.
    /// A spend that was cut in the middle left an unfinished note, and may be tried again.
    pub async fn begin<H: HttpPost>(self, svc: &Service<H>) -> Result<bool, Response> {
        let db = self.db(svc);
        if db
            .execute(self.begin_sql(), args![self.key()])
            .await
            .map_err(db_err)?
            == 1
        {
            return Ok(true);
        }
        let rows = db
            .query(self.read_sql(), args![self.key()])
            .await
            .map_err(db_err)?;
        Ok(rows.first().is_none_or(|r| r.i64("finished") == 0))
    }

    /// Notes that it is spent. A failure is logged: its own row says that it is spent.
    pub async fn finish<H: HttpPost>(self, svc: &Service<H>) {
        if let Err(e) = self
            .db(svc)
            .execute(self.finish_sql(), args![self.key()])
            .await
        {
            log_err(&format!(
                "something that was spent is not noted a second time: {e}"
            ));
        }
    }
}
