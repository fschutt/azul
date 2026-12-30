//! The token / account server (§10.1, D37, D54): the same code runs natively (`azctl token`) and as a
//! Cloudflare Worker. It speaks JSON over HTTP, keeps its records in the control database (Hrana) and
//! never sees a payer next to a drive.
//!
//! The HTTP layer is abstract (`Request` / `Response`); the host maps hyper or `worker::Request` to it.

#![forbid(unsafe_code)]
// RCONTROL17 RC20: no request may panic (the Worker answers 500 and drops the isolate)
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]
#![allow(
    clippy::type_complexity,
    clippy::too_many_arguments,
    clippy::large_enum_variant
)]
// ARCH30-3: the one place the test targets are excused (scripts/lints.py counts every other call): a test asks the file system it just
// built, and a failed stat fails its assertion. Production code is not under it: the lib built without `cfg(test)` still reports.
#![cfg_attr(
    test,
    allow(
        clippy::disallowed_methods,
        reason = "a test asserts on the files it made: a failed stat fails the assertion"
    )
)]

pub mod archive;
pub mod ban;
pub mod blind;
pub mod cash;
mod claim_key;
pub mod close;
pub mod credits;
mod credits_auto;
mod credits_book;
mod credits_money;
mod credits_page;
mod credits_refund;
mod credits_tick;
pub mod credits_topup;
pub mod drives;
pub mod ending;
pub mod idempotent;
pub mod latch;
pub mod limits;
pub mod links;
pub mod money_seal;
pub mod paid;
pub mod payments;
pub mod policy;
pub mod pool;
pub mod providers;
pub mod recovery;
pub mod renew;
pub mod shares;
pub mod tax;
pub mod tax_settings;
pub mod tiers;
pub mod upkeep;

pub use tiers::{MapRoot, PriceConfig};

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use azlin_proto::args;
use azlin_proto::hrana::{Client, HttpPost};
use azlin_proto::master::{self, MasterKey};
use azlin_proto::units::{UnixSecs, WorkerClock};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Every table of the set: all schema files in one script (`azlin_proto::schema::all()`), the schema of the ONE
/// physical database that holds all of it until the physical split (ARCH29 9.12.4).
pub const SCHEMA_SQL: &str = azlin_proto::schema::all();

/// The `create table` statement of `table` as the schema files have it (RCONTROL17 RC22): the one
/// definition of the token server's tables, for the calls that make one a database `schema
/// apply` has not reached yet. A name no schema file has gives a statement that does nothing.
pub fn schema_table(table: &str) -> String {
    static TABLES: std::sync::OnceLock<Vec<(String, String)>> = std::sync::OnceLock::new();
    let tables = TABLES.get_or_init(|| {
        azlin_proto::hrana::split_sql(SCHEMA_SQL)
            .into_iter()
            .filter_map(|s| Some((azlin_proto::hrana::table_of(&s)?, s)))
            .collect()
    });
    match tables.iter().find(|(t, _)| t == table) {
        Some((_, sql)) => sql.clone(),
        None => {
            log_err(&format!(
                "schema_table: no schema file has the table {table}"
            ));
            "select 1".to_string()
        }
    }
}

#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub query: Option<String>,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub client_ip: Option<String>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
    /// The client's hello (`x-azlin-client`): `None` without one, an error for one that does
    /// not read as a hello.
    pub fn client_hello(
        &self,
    ) -> Option<Result<azlin_contract::ClientHello, azlin_contract::InvalidValue>> {
        self.header(azlin_contract::CLIENT_HEADER)
            .map(azlin_contract::ClientHello::parse)
    }
    pub fn bearer(&self) -> Option<&str> {
        self.header("authorization").and_then(|v| {
            v.strip_prefix("Bearer ")
                .or_else(|| v.strip_prefix("bearer "))
        })
    }
    pub fn json(&self) -> Value {
        if self.body.is_empty() {
            return json!({});
        }
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
    pub fn query_param(&self, name: &str) -> Option<String> {
        self.query.as_deref()?.split('&').find_map(|kv| {
            let (k, v) = kv.split_once('=')?;
            (k == name).then(|| azlin_proto::sigv4::uri_decode(v).unwrap_or_default())
        })
    }
}

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// What a refusal of this server says, sorted as `ClusterError` and `HranaError` sort a status: a 5xx is a failure of this
/// server (the database did not answer), 400 and its like say that the request is wrong, 429 says "not now", and any other
/// one, as 401 and 404, refuses the caller.
impl azlin_proto::outcome::Classified for Response {
    fn failure(&self) -> azlin_proto::outcome::Failure {
        use azlin_proto::outcome::Failure;
        match self.status {
            400 | 413 | 414 | 415 | 422 => Failure::Rejected,
            408 | 425 | 429 => Failure::Busy,
            500.. => Failure::NoAnswer,
            _ => Failure::Denied,
        }
    }
}

impl Response {
    pub fn json(status: u16, v: Value) -> Response {
        Response {
            status,
            headers: vec![
                ("content-type".into(), "application/json".into()),
                ("cache-control".into(), "no-store".into()),
            ],
            // a Value always serializes (string keys); the fallback is still a JSON body
            body: serde_json::to_vec(&v).unwrap_or_else(|_| br#"{"error":"internal"}"#.to_vec()),
        }
    }
    pub fn error(status: u16, code: &str, message: impl Into<String>) -> Response {
        Response::json(status, json!({"error": code, "message": message.into()}))
    }
    /// An answer of the contract (azlin-contract's types) as its JSON.
    pub fn answer<T: Serialize>(status: u16, answer: &T) -> Response {
        match serde_json::to_value(answer) {
            Ok(v) => Response::json(status, v),
            Err(e) => Response::error(500, "internal", e.to_string()),
        }
    }
    /// An order refused as the contract words it (`error` and its details), at its status, with
    /// an English sentence for logs and old apps (the apps show their own text per refusal).
    pub fn refused(
        refusal: azlin_contract::CheckoutRefusal,
        message: impl Into<String>,
    ) -> Response {
        let mut v =
            serde_json::to_value(&refusal).unwrap_or_else(|_| json!({"error": refusal.as_str()}));
        v["message"] = json!(message.into());
        Response::json(refusal.status(), v)
    }
    pub fn text(status: u16, body: &str, content_type: &str) -> Response {
        Response {
            status,
            headers: vec![("content-type".into(), content_type.into())],
            body: body.as_bytes().to_vec(),
        }
    }
}

pub type ApiResult = Result<Response, Response>;

/// The largest request body the token server takes (RCONTROL17 RC8): the largest it needs is an
/// issue of 24 blinded messages, about 10 KiB. Hosts refuse a larger `content-length` before
/// reading; [`Service::handle`] answers 413 `body_too_large` above it whatever the host did.
pub const MAX_BODY_BYTES: azlin_proto::units::ByteSize =
    azlin_proto::units::ByteSize::new(256 * 1024);

/// Why a host refuses a request body before it holds it whole (ARCH27 K8-16).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyRefusal {
    /// Over [`MAX_BODY_BYTES`], declared or as it streamed in: 413.
    TooLarge,
    /// A `content-length` that is not a number: 400.
    BadLength,
}

impl BodyRefusal {
    pub fn response(self) -> Response {
        match self {
            BodyRefusal::TooLarge => {
                Response::error(413, "body_too_large", "the request body is too large")
            }
            BodyRefusal::BadLength => Response::error(
                400,
                "bad_request",
                "the request's content-length is not a number",
            ),
        }
    }
}

/// What a host does with a request's declared `content-length` before it reads the body: one
/// over [`MAX_BODY_BYTES`] or one that does not parse is refused unread; none declared (a chunked
/// body) is read through [`CappedBody`]. The Worker read a body whole whenever the length was
/// missing or did not parse, so the cap held only for bodies that declared a small one (K8-16).
pub fn declared_body(content_length: Option<&str>) -> Result<(), BodyRefusal> {
    match content_length.map(|v| v.trim().parse::<u64>()) {
        None => Ok(()),
        Some(Ok(n)) if n > MAX_BODY_BYTES.to_usize() as u64 => Err(BodyRefusal::TooLarge),
        Some(Ok(_)) => Ok(()),
        Some(Err(_)) => Err(BodyRefusal::BadLength),
    }
}

/// A request body taken in pieces as it streams in, refused at the first piece that passes
/// [`MAX_BODY_BYTES`]: it never holds more than the cap (ARCH27 K8-16).
#[derive(Debug, Default)]
pub struct CappedBody {
    bytes: Vec<u8>,
}

impl CappedBody {
    /// Takes the next piece of the body.
    pub fn push(&mut self, piece: &[u8]) -> Result<(), BodyRefusal> {
        if self.bytes.len().saturating_add(piece.len()) > MAX_BODY_BYTES.to_usize() {
            return Err(BodyRefusal::TooLarge);
        }
        self.bytes.extend_from_slice(piece);
        Ok(())
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }
}

/// A request body as its host hands it over, one piece at a time (the Worker's byte stream).
pub trait BodyPieces {
    type Error;
    /// The next piece; none at the end of the body.
    fn next_piece(
        &mut self,
    ) -> impl std::future::Future<Output = Option<Result<Vec<u8>, Self::Error>>>;
}

/// Why [`read_capped`] gave no body.
#[derive(Debug, PartialEq, Eq)]
pub enum CappedRead<E> {
    /// Past [`MAX_BODY_BYTES`]: no further piece was pulled.
    Refused(BodyRefusal),
    /// The host could not read it.
    Broken(E),
}

/// `body` read through [`CappedBody`]: the pieces are pulled one by one, and the first that
/// passes [`MAX_BODY_BYTES`] ends the read, the rest never pulled (ARCH27 K8-16; the Worker's
/// `read_body`, kept here so the loop the Worker runs is the one the tests run).
pub async fn read_capped<B: BodyPieces>(body: &mut B) -> Result<Vec<u8>, CappedRead<B::Error>> {
    let mut capped = CappedBody::default();
    while let Some(piece) = body.next_piece().await {
        let piece = piece.map_err(CappedRead::Broken)?;
        capped.push(&piece).map_err(CappedRead::Refused)?;
    }
    Ok(capped.into_bytes())
}

/// How long a host waits for one answer of the control database before it gives up (n13): a
/// Turso that hangs must not hold every request and the tick. The Worker aborts the exchange.
pub const DB_TIMEOUT_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(10);

/// `work`'s output, or none when `timer` ends first (the host then aborts what `work` started).
pub async fn within<F: std::future::Future, T: std::future::Future<Output = ()>>(
    work: F,
    timer: T,
) -> Option<F::Output> {
    let mut work = std::pin::pin!(work);
    let mut timer = std::pin::pin!(timer);
    std::future::poll_fn(|cx| {
        if let std::task::Poll::Ready(v) = std::future::Future::poll(work.as_mut(), cx) {
            return std::task::Poll::Ready(Some(v));
        }
        std::future::Future::poll(timer.as_mut(), cx).map(|()| None)
    })
    .await
}

/// How long the token server's own `node_events` (node id 0) are kept (AZLINSEC17 F18).
pub const EVENTS_KEPT_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(30 * 86_400);

/// How long rows that only grow are kept (RCONTROL17 RC12), by table.
pub mod kept {
    /// `revocations`: the nodes read 3 days of them; signed ones they remember themselves.
    pub const REVOCATIONS_SECS: azlin_proto::units::Secs =
        azlin_proto::units::Secs::new(7 * 86_400);
    /// `client_error_rollups`: the daily report's counts.
    pub const ERROR_ROLLUPS_DAYS: azlin_proto::units::Days = azlin_proto::units::Days::new(90);
    /// `pages`, once resolved.
    pub const PAGES_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(90 * 86_400);
    /// Revoked `drive_tokens` families.
    pub const REVOKED_FAMILIES_SECS: azlin_proto::units::Secs =
        azlin_proto::units::Secs::new(90 * 86_400);
    /// Families unused past their 90 days, which open nothing any more.
    pub const IDLE_FAMILIES_SECS: azlin_proto::units::Secs =
        azlin_proto::units::Secs::new(crate::drives::FAMILY_IDLE_SECS.get() + 30 * 86_400);
    /// Long-lived keys past their `expires_at`.
    pub const EXPIRED_KEYS_SECS: azlin_proto::units::Secs =
        azlin_proto::units::Secs::new(30 * 86_400);
    /// Finished `restore_requests` (done, failed, refused).
    pub const RESTORES_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(30 * 86_400);
    /// Waiting `restore_requests` (queued, running): the age after which the leader refuses a request
    /// (`azlin_proto::order::RESTORE_MAX_AGE`, repair.rs `restore_rows`) and a day more, so a leader
    /// that is there has refused a queued one a day before it goes (X-DELTA-OFFSITE4-5).
    pub const RESTORES_WAITING_SECS: azlin_proto::units::Secs =
        azlin_proto::order::RESTORE_MAX_AGE.saturating_add(azlin_proto::units::Secs::hours(24));
    /// A waiting `restore_requests` row without a signature of the shape this server writes goes this long
    /// after it was written: the leader refuses a queued one within seconds and has told it by then
    /// (X-DELTA-OFFSITE4-5).
    pub const RESTORES_UNSIGNED_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::hours(1);
    /// Checkouts that moved no money (pending, expired or declined: no sale) with their tax
    /// evidence, their failed attempts and their provider objects (RC9), and every failed attempt
    /// (`declined` payment events, no money). 90 days: a late bank transfer's webhook must still
    /// find its checkout.
    pub const UNPAID_CHECKOUTS_SECS: azlin_proto::units::Secs =
        azlin_proto::units::Secs::new(90 * 86_400);
    /// A paid checkout's provider objects and the operator's refund notes, once its last payment
    /// is this old and its plan does not run any more: what a reversal needs to find its checkout
    /// (a card's chargeback within 540 days at most, a SEPA debit's refund right 13 months). The
    /// books themselves (the checkout, its money events, the journal, the evidence) stay 10 years
    /// (§ 147 AO, § 14b UStG, Art. 63c of Implementing Regulation 282/2011 for OSS).
    pub const PAYMENT_LINKS_SECS: azlin_proto::units::Secs =
        azlin_proto::units::Secs::new(548 * 86_400);
    /// `quota_usage` and `capacity_refusals`: more than a year, so the fill and the demand can be
    /// compared with the year before. `bucket_fill` the same: the longest prepaid year and its end.
    pub const CAPACITY_HISTORY_SECS: azlin_proto::units::Secs =
        azlin_proto::units::Secs::new(400 * 86_400);
}

/// The deletes of the token server's retention at `now` (RCONTROL17 RC12): every table that only
/// grows and that no node compacts. Run by the tick, which gives [`retention_at`] the clock it reads at the delete.
pub fn retention(now: i64) -> Vec<azlin_proto::hrana::Stmt> {
    let now = azlin_proto::units::UnixSecs::new(now);
    retention_at(now, now)
}

/// The drops of `restore_requests` at `now`, in batches ([`azlin_proto::restore_status::DROP_BATCH_ROWS`] rows a
/// statement, [`azlin_proto::restore_status::DROP_BATCHES`] statements of each kind): a flood of N rows is no
/// longer one delete of N rows under the control database's write lock while the payments' webhooks write
/// (X-DELTA-OFFSITE5-6). What the batches leave is dropped by the next tick and said ([`restore_report`]). `at` is the
/// clock AT THE DELETE, which bounds the stamps no request has yet: the tick's own start is older than the delete by
/// everything the steps before it took, and a request a customer queued meanwhile is no row from the future.
fn restore_drops(
    now: azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>,
    at: azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>,
) -> Vec<azlin_proto::hrana::Stmt> {
    use azlin_proto::hrana::Stmt;
    use azlin_proto::restore_latch as rl;
    use azlin_proto::restore_status as rs;
    let (now, at) = (now.get(), at.get());
    let kinds = [
        (rs::drop_finished_sql(), now - kept::RESTORES_SECS.to_i64()),
        // the requests that still wait, once the leader would refuse them anyway, and the rows a node token wrote whose
        // stamp is none the token server writes: a `running` row has no other end, and 103 of them shut a drive's cap of
        // restores for good (X-DELTA-OFFSITE4-5)
        (
            rs::drop_waiting_sql(),
            now - kept::RESTORES_WAITING_SECS.to_i64(),
        ),
        (
            rs::drop_unsigned_waiting_sql(),
            now - kept::RESTORES_UNSIGNED_SECS.to_i64(),
        ),
        (rs::drop_unshaped_sql(), at),
        // the latch rows of requests that are gone with them (the same 30 days)
        (rl::drop_outcomes_sql(), now - kept::RESTORES_SECS.to_i64()),
    ];
    let mut out = Vec::with_capacity(kinds.len() * rs::DROP_BATCHES);
    for (sql, arg) in kinds {
        for _ in 0..rs::DROP_BATCHES {
            out.push(Stmt::new(sql.clone(), args![arg]));
        }
    }
    out
}

/// What the tick's batched drops of `restore_requests` say, from the answers of the statements [`retention_at`] made
/// (`results` answers `stmts`, one each): a problem for the rows a node token wrote that were dropped (no signature of the
/// shape the token server writes, or a shape no request has: counted, never silent), and one when the last batch of a
/// kind took its full [`azlin_proto::restore_status::DROP_BATCH_ROWS`] and rows over their retention are left for the
/// next tick (X-DELTA-OFFSITE5-6).
pub fn restore_report(
    stmts: &[azlin_proto::hrana::Stmt],
    results: &[azlin_proto::hrana::Rows],
) -> Vec<String> {
    use azlin_proto::restore_status as rs;
    let mut dropped: std::collections::BTreeMap<&str, (u64, u64)> = Default::default();
    for (s, r) in stmts.iter().zip(results) {
        if s.sql.starts_with("delete from restore_requests ") {
            let e = dropped.entry(s.sql.as_str()).or_default();
            e.0 += r.affected_rows;
            e.1 = r.affected_rows;
        }
    }
    let junk = [rs::drop_unsigned_waiting_sql(), rs::drop_unshaped_sql()];
    let mut out = Vec::new();
    let wrote: u64 = junk
        .iter()
        .filter_map(|j| dropped.get(j.as_str()))
        .map(|(all, _)| *all)
        .sum();
    if wrote > 0 {
        out.push(format!(
            "restore_requests: {wrote} row(s) a node token wrote were dropped (no signature of the shape this server writes, or a shape no request has): a compromised node token writes rows into the table; rotate it"
        ));
    }
    let full = rs::DROP_BATCH_ROWS as u64;
    let behind = dropped.values().filter(|(_, last)| *last >= full).count();
    if behind > 0 {
        out.push(format!(
            "restore_requests: {behind} kind(s) of row over their retention may remain after this tick's {} batches of {} rows (the last batch of each was full: a flood of rows): the next tick goes on",
            rs::DROP_BATCHES,
            rs::DROP_BATCH_ROWS
        ));
    }
    out
}

/// [`retention`] with the clock `at` the restore drops read the stamps against: the tick passes the clock at the delete.
pub fn retention_at(
    now: azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>,
    at: azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>,
) -> Vec<azlin_proto::hrana::Stmt> {
    use azlin_proto::hrana::Stmt;
    let (stamp, at_delete) = (now, at);
    let now = now.get();
    let rollup_day = azlin_proto::time::ymd(now - kept::ERROR_ROLLUPS_DAYS.secs().to_i64());
    let mut out = vec![
        Stmt::new(
            "delete from revocations where created_at < ?",
            args![now - kept::REVOCATIONS_SECS.to_i64()],
        ),
        Stmt::new(
            "delete from client_error_rollups where day < ?",
            args![rollup_day],
        ),
        Stmt::new(
            "delete from pages where resolved_at is not null and resolved_at < ?",
            args![now - kept::PAGES_SECS.to_i64()],
        ),
        Stmt::new(
            "delete from drive_tokens where revoked_at is not null and revoked_at < ?",
            args![now - kept::REVOKED_FAMILIES_SECS.to_i64()],
        ),
        // a family of a drive paid or in its read-only grace does not run out idle
        Stmt::new(
            "delete from drive_tokens where revoked_at is null and last_used_at < ? and not exists (select 1 from drives d where d.id = drive_tokens.drive and d.period_until >= ?)",
            args![
                now - kept::IDLE_FAMILIES_SECS.to_i64(),
                now - crate::drives::READ_ONLY_GRACE_SECS.to_i64()
                    - (kept::IDLE_FAMILIES_SECS.to_i64() - crate::drives::FAMILY_IDLE_SECS.to_i64())
            ],
        ),
        // a family nobody ever held - the code of an "Add a device" that never reached its device - runs out after its join
        // deadline, on a paid drive too, where the rule above never reaches it (X-DELTA-KEYS5-5): the family and nothing else
        Stmt::new(
            crate::drives::join_deadline_sql(),
            args![now - crate::drives::JOIN_DEADLINE_SECS.to_i64()],
        ),
        Stmt::new(
            "delete from access_keys where expires_at < ?",
            args![now - kept::EXPIRED_KEYS_SECS.to_i64()],
        ),
    ];
    // the restore requests, in batches
    out.extend(restore_drops(stamp, at_delete));
    out.extend([
        // checkouts that moved no money (RC9): their evidence, attempts and objects while the
        // checkout still names them, then the checkout
        Stmt::new(
            format!("delete from tax_evidence where checkout_id in (select id from checkouts where {UNPAID})"),
            args![now - kept::UNPAID_CHECKOUTS_SECS.to_i64()],
        ),
        Stmt::new(
            format!("delete from provider_objects where checkout_id in (select id from checkouts where {UNPAID})"),
            args![now - kept::UNPAID_CHECKOUTS_SECS.to_i64()],
        ),
        Stmt::new(
            format!("delete from payment_events where kind = 'declined' and checkout_id in (select id from checkouts where {UNPAID})"),
            args![now - kept::UNPAID_CHECKOUTS_SECS.to_i64()],
        ),
        Stmt::new(
            format!("delete from checkouts where {UNPAID}"),
            args![now - kept::UNPAID_CHECKOUTS_SECS.to_i64()],
        ),
        // a failed attempt moved no money: not the books
        Stmt::new(
            "delete from payment_events where kind = 'declined' and at < ?",
            args![now - kept::UNPAID_CHECKOUTS_SECS.to_i64()],
        ),
        // what lets a late reversal find a paid checkout, once none can come
        Stmt::new(format!("delete from provider_objects where checkout_id in ({QUIET})"), args![now - kept::PAYMENT_LINKS_SECS.to_i64()]),
        Stmt::new(format!("delete from refund_requests where checkout_id in ({QUIET})"), args![now - kept::PAYMENT_LINKS_SECS.to_i64()]),
        // a grant's kept answer: a lost answer is asked for again within minutes, not months
        Stmt::new(
            "delete from idempotent_answers where day < ?",
            args![now.div_euclid(86_400) - crate::idempotent::ANSWERS_KEPT_DAYS.to_i64()],
        ),
        // by the control database's receipt of the row, not the node's own stamp: a node whose clock
        // is far ahead kept its rows for ever and one far behind lost them at once
        // (X-DELTA-SCHEMA-MONEY2-22)
        Stmt::new(
            format!(
                "delete from quota_usage where {} < ?",
                azlin_proto::watcher::SEEN_AT
            ),
            args![now - kept::CAPACITY_HISTORY_SECS.to_i64()],
        ),
        Stmt::new(
            "delete from bucket_fill where received_at < ?",
            args![now - kept::CAPACITY_HISTORY_SECS.to_i64()],
        ),
        Stmt::new(
            "delete from capacity_refusals where day < ?",
            args![(now - kept::CAPACITY_HISTORY_SECS.to_i64()).div_euclid(86_400)],
        ),
    ]);
    out
}

/// A checkout that moved no money and is older than the argument: pending, expired or declined,
/// never approved, no payment event but failed attempts (a sale, kept 10 years, always has one).
const UNPAID: &str = "status in ('pending', 'expired', 'declined') and approved_at is null and created_at < ? and not exists (select 1 from payment_events pe where pe.checkout_id = checkouts.id and pe.kind != 'declined')";

/// The checkouts whose last money moved before the argument (their creation, without any) and
/// whose recurring plan does not run any more: no reversal can reach them now.
const QUIET: &str = "select c.id from checkouts c where not (c.recurring = 1 and c.recurring_ended is null) and coalesce((select max(pe.at) from payment_events pe where pe.checkout_id = c.id and pe.kind != 'declined'), c.created_at) < ?";

/// The `node_events` kind of a failure of the [`Service::upkeep`] (node tokens, block secrets).
pub const EVENT_UPKEEP: &str = "token_upkeep";
/// The `node_events` kind of a failure of the rest of the [`Service::tick`].
pub const EVENT_TICK: &str = "token_tick";
/// The event of the tick that opens the page `restore-unreported` (ARCH29 9.11.5): requests older than the reach that nobody reported on.
pub const EVENT_RESTORE_UNREPORTED: &str = "restore_unreported";

/// Something the periodic work could not do (RCONTROL17 RC6), recorded by [`Service::record`].
/// Its message names no drive and no checkout (D37).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub kind: &'static str,
    pub message: String,
}

impl Problem {
    pub fn new(kind: &'static str, message: String) -> Problem {
        Problem { kind, message }
    }
}

/// The `error` code of an error answer (`unavailable`, `no_such_checkout`, ...), for a message
/// that must not carry what the answer's text may name.
pub fn error_code(r: &Response) -> String {
    let v: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
    let code = v.get("error").and_then(|c| c.as_str()).unwrap_or("error");
    format!("{code} (HTTP {})", r.status)
}

/// Where [`log_err`] writes in a Worker (RCONTROL17 RC6): the host installs `console.error`
/// with [`set_log_sink`]. Natively it writes to stderr.
static LOG_SINK: std::sync::OnceLock<fn(&str)> = std::sync::OnceLock::new();

/// Installs the log sink; the first one stays (every event of an isolate calls this).
pub fn set_log_sink(sink: fn(&str)) {
    // already installed by an earlier event of this isolate: that one is the same function
    let _ = LOG_SINK.set(sink);
}

/// The token server's configuration. Its keys and secrets are [`Secret`](azlin_proto::Secret)s:
/// the derived `Debug` shows none of them, and `token.json` writes the ones it keeps through
/// `secret::exposed` (ARCH27 RF10).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    /// Derives the block secrets (§4.9); from the secrets repo via `ctl secrets push`, or the dev state.
    /// The newest of [`Config::token_masters`] (kept for a `token.json` from before generations).
    #[serde(serialize_with = "azlin_proto::secret::exposed")]
    pub token_master: azlin_proto::Secret<[u8; 32]>,
    /// Every token-master generation this server was given (`g<N>:<base64>`, newest first): it mints
    /// with the newest one `master_generations` lists ([`pick_master`], §4.9 "Generations").
    #[serde(default, serialize_with = "azlin_proto::secret::exposed")]
    pub token_masters: Vec<azlin_proto::Secret<String>>,
    /// Dev mode: the fake payment provider, `POST /v1/drives` without payment, test vouchers.
    pub dev: bool,
    /// Return long-lived keys for today's AzDrive (`{"type": "keyring"}`), §10.1.
    pub long_lived: bool,
    /// Every drive row must carry its MAC (WO-1), held HERE - the Worker var `DRIVE_MAC_REQUIRED` (`0`, `false`, `1` or `true`,
    /// read by [`Config::from_settings`], which refuses to start without one of them) or this field of `token.json` - and not
    /// in the control database. The knob's row there (`node_config.drive_mac_required`, which the signing run sets) can raise
    /// the requirement; no row can lower what this says: a requirement that lives in the database it guards is no requirement,
    /// whoever can write the database deletes it (X-DELTA-SCHEMA-MONEY2-1). It ships `1` in every environment of the Worker's
    /// wrangler.toml and `azctl golive worker deploy` refuses a live deploy without it (X-DELTA-MONEY11-2, D-MONEY11 point 3:
    /// nothing is launched, no row without a MAC exists anywhere); a `token.json` from before the field and a configuration
    /// a unit test builds read as off. A server that has it refuses (500) a drive row without a MAC and the tick holds that
    /// drive's bucket as unpaid.
    #[serde(default)]
    pub drive_mac_required: bool,
    /// A row about money without this server's seal ([`money_seal`]) counts. Only this crate's own tests can say so, for
    /// rows that they write by hand: no setting and no file of a server reaches it.
    #[cfg(test)]
    #[serde(skip)]
    pub unsealed_rows_count: bool,
    /// Blind-RSA issuer keys per tier: PEM private keys (one per tier and year, D37).
    #[serde(default, serialize_with = "azlin_proto::secret::exposed")]
    pub issuer_keys: BTreeMap<String, azlin_proto::Secret<String>>,
    /// The public base URL of this server (for `pay_url`).
    #[serde(default)]
    pub base_url: String,
    /// Where the fake provider writes its state when running natively (none in a Worker).
    #[serde(default)]
    pub state_dir: Option<String>,
    /// The issuer year set by hand (`--issuer-year`, `ISSUER_YEAR`); 0: the clock's
    /// ([`Config::issuer_year`], AZLINSEC17 F31).
    #[serde(default = "default_year")]
    pub year: i64,
    /// The payment provider's webhook secret (`token-webhook-secret`): `x-provider-signature` is the
    /// HMAC-SHA256 of the raw body under it; without one every webhook is refused. Never written to
    /// `token.json`: it comes from `--webhook-secret` / the Worker's `WEBHOOK_SECRET` at each start.
    #[serde(default, skip_serializing)]
    pub webhook_secret: Option<azlin_proto::Secret<String>>,
    /// Cash by post (CONTRACT cash v1): the activation codes' key and the operator's postal
    /// address; without them `method: "cash"` is refused. Like the webhook secret never written to
    /// `token.json`: `--cash-key` / `--cash-mail-to`, the Worker's `CASH_KEY` / `CASH_MAIL_TO`.
    #[serde(default, skip_serializing)]
    pub cash: Option<cash::CashConfig>,
    /// The credits' prices, the machines of Azlin that settle holds, and the refund's fee: the JSON
    /// of `azlin_credits::server::Config` (the Worker's `CREDITS`). Without it, or without the key
    /// below, this server has no credits.
    #[serde(default, skip_serializing)]
    pub credits: Option<String>,
    /// The key the hold tickets are signed with, `<suite>:<hex>` (the Worker's
    /// `CREDITS_TICKET_KEY`).
    #[serde(default, skip_serializing)]
    pub credits_ticket_key: Option<azlin_proto::Secret<String>>,
}

/// No issuer year set: the clock's ([`Config::issuer_year`]).
fn default_year() -> i64 {
    0
}

/// The Worker setting that holds [`Config::drive_mac_required`].
pub const DRIVE_MAC_REQUIRED_VAR: &str = "DRIVE_MAC_REQUIRED";

/// A switch that guards money (X-DELTA-MONEY11-2): `0`, `false`, `1` or `true`, those spellings exactly. A setting that is not
/// there, is empty or is anything else - `" 1"`, `yes`, `on`, `True` - is no answer: a money switch that a missing line or a
/// typo turns off is no switch, so the caller refuses to start.
///
/// # Errors
/// The setting is absent or is none of the four spellings; the text names it and says what to write.
pub fn money_switch(name: &str, value: Option<&str>) -> Result<bool, String> {
    match value {
        Some("1" | "true") => Ok(true),
        Some("0" | "false") => Ok(false),
        Some(other) => {
            let shown: String = other.chars().take(24).collect();
            Err(format!(
                "{name} is {shown:?}: it must be 0, false, 1 or true - this switch guards money and is never read as off by guessing"
            ))
        }
        None => Err(format!(
            "{name} is not set: it must be 0, false, 1 or true (wrangler.toml names it in every environment) - this switch guards money and is never off by being missing"
        )),
    }
}

/// The master to mint with (§4.9 "Generations"): the newest generation of `rows` (`(gen, public
/// key)` of `master_generations`) whose key belongs to a master this server holds. Without such a row
/// (a database before generations, or a generation this server was not given) its newest master.
pub fn pick_master(held: &[MasterKey], rows: &[(u32, String)]) -> Option<MasterKey> {
    let mut newest_first: Vec<&(u32, String)> = rows.iter().collect();
    newest_first.sort_by_key(|r| std::cmp::Reverse(r.0));
    for (gen, pubkey) in newest_first {
        let ours = held
            .iter()
            .find(|m| m.gen == *gen && m.public_b64() == *pubkey);
        if let Some(m) = ours {
            return Some(m.clone());
        }
    }
    held.iter().max_by_key(|m| m.gen).cloned()
}

/// The masters of `held` whose MACs and signatures count at `now` (RCONTROL17 RC3), by the
/// nodes' rule: a generation counts from its listing in `master_generations` (`rows`, with its
/// key) until its successor's activation plus the overlap. Only a successor this server holds,
/// whose vouch verifies under the voucher's key, retires anything, so a Turso writer can neither
/// retire a generation nor stretch one. A master that is not listed does not count, so with an empty
/// table none does.
pub fn counting_masters(
    held: &[MasterKey],
    rows: &[master::GenerationRow],
    now: i64,
) -> Vec<MasterKey> {
    let listed = |m: &MasterKey| {
        let key = m.public_b64();
        rows.iter().find(|r| r.gen == m.gen && r.pubkey == key)
    };
    // the activation of the next generation this server holds, its vouch checked
    let successor = |m: &MasterKey| -> Option<i64> {
        let vouched = |r: &&master::GenerationRow| {
            let Some(by) = r.vouched_by else {
                return false;
            };
            held.iter()
                .any(|v| v.gen == by && r.vouch_verifies(&v.public_b64()))
        };
        held.iter()
            .filter(|h| h.gen > m.gen)
            .filter_map(listed)
            .filter(vouched)
            .map(|r| r.activated_at)
            .min()
    };
    let overlap = master::DEFAULT_OVERLAP_SECS.to_i64();
    held.iter()
        .filter(|m| listed(m).is_some())
        .filter(|m| successor(m).is_none_or(|t| now < t.saturating_add(overlap)))
        .cloned()
        .collect()
}

/// Whether the dev switches may be on for a server its clients reach at `base_url`
/// (AZLINSEC17 F28): only at a loopback address. A server on a public hostname (trial, live) never
/// runs them, whatever `DEV` / `--dev` says.
pub fn dev_allowed(base_url: &str) -> bool {
    let url = base_url.trim();
    let scheme = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"));
    let Some(rest) = scheme else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') {
        return false;
    }
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => authority.split(':').next().unwrap_or(""),
    };
    let loopback = |ip: std::net::IpAddr| ip.is_loopback();
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    name == "localhost"
        || name.ends_with(".localhost")
        || name.ends_with(".test")
        || host.parse().is_ok_and(loopback)
}

/// Why a token server refuses to start: its dev switches on (`DEV=1`, `--dev`) while its clients
/// reach it at `base_url`, no address of this machine and no `.test` name ([`dev_allowed`]). The
/// dev switches (the well-known test vouchers, the unpaid sign-up, local payment stand-ins) never
/// run on a public server, and one configured so was meant to be something else: it does not
/// start, rather than run with them quietly off ([`Config::dev_scoped`] stays the second line).
pub fn dev_refusal(dev: bool, base_url: &str) -> Option<String> {
    (dev && !dev_allowed(base_url)).then(|| {
        format!(
            "DEV is on, but {base_url:?} is no loopback or .test address: the dev switches never \
             run on a public server (unset DEV, or give this server a loopback BASE_URL)"
        )
    })
}

impl Config {
    /// The configuration a Worker starts with, from its settings: `get` answers a setting by name (the Worker's secrets first,
    /// then its vars), none when there is none. Every name the Worker reads for the configuration is read HERE, so the step
    /// from a setting to a field is native code a test runs - the Worker's own part is the getter and nothing else; its line
    /// `drive_mac_required: flag("DRIVE_MAC_REQUIRED")` was exercised by no test (X-DELTA-MONEY11-2).
    ///
    /// `DRIVE_MAC_REQUIRED` is read strictly ([`money_switch`]): absent, empty or mistyped is an error and the Worker does not
    /// start - every request is answered 500 with the one line this says - never one with the requirement silently off.
    /// `DEV` and `LONG_LIVED` are the loose switches they were: anything but `1` and `true` is off.
    ///
    /// # Errors
    /// A setting the server cannot start with: `TOKEN_MASTER` missing or not a master list, `ISSUER_KEYS` that is not the JSON
    /// of `azctl token keys`, `DRIVE_MAC_REQUIRED` absent or none of `0`, `false`, `1`, `true`.
    pub fn from_settings(get: &dyn Fn(&str) -> Option<String>) -> Result<Config, String> {
        let masters_text = get("TOKEN_MASTER").ok_or("TOKEN_MASTER missing")?;
        // every generation it was given; it mints with the newest one master_generations lists (§4.9)
        let masters =
            MasterKey::parse_list(&masters_text).map_err(|e| format!("TOKEN_MASTER: {e}"))?;
        // parse_list answers at least one master (else an error), newest first
        let token_master = masters
            .first()
            .map(|m| m.key.clone())
            .ok_or("TOKEN_MASTER: no master")?;
        let token_masters: Vec<azlin_proto::Secret<String>> =
            masters.iter().map(|m| m.entry().into()).collect();
        // a malformed ISSUER_KEYS says so (RCONTROL17 RC24), not "no key for <tier>"
        let issuer_keys: BTreeMap<String, azlin_proto::Secret<String>> = match get("ISSUER_KEYS") {
            // serde's message without the values it quotes: they are the private issuer keys (K11)
            Some(j) => serde_json::from_str(&j).map_err(|e| {
                format!(
                    "ISSUER_KEYS is not the JSON of `azctl token keys`: {}",
                    azlin_proto::scrub::serde_message(&e.to_string())
                )
            })?,
            None => BTreeMap::new(),
        };
        let flag =
            |name: &str| get(name).is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
        // 0, unset or no number: the clock's year (AZLINSEC17 F31); a number pins it
        let year = match get("ISSUER_YEAR").map(|y| y.parse::<i64>()) {
            Some(Ok(year)) => year,
            // policy: a year that is no number pins nothing, the clock's year is the safe reading (as it was in the Worker)
            Some(Err(_)) | None => 0,
        };
        Ok(Config {
            token_master,
            token_masters,
            dev: flag("DEV"),
            long_lived: flag("LONG_LIVED"),
            // the requirement that drive rows carry their MAC, held in the Worker's own settings and not in the database it
            // guards (X-DELTA-SCHEMA-MONEY2-1); strict, X-DELTA-MONEY11-2
            drive_mac_required: money_switch(
                DRIVE_MAC_REQUIRED_VAR,
                get(DRIVE_MAC_REQUIRED_VAR).as_deref(),
            )?,
            #[cfg(test)]
            unsealed_rows_count: false,
            issuer_keys,
            base_url: get("BASE_URL").unwrap_or_default(),
            state_dir: None,
            year,
            webhook_secret: get("WEBHOOK_SECRET")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .map(Into::into),
            // cash by post (CONTRACT cash v1): the codes' key and the operator's postal address; a broken address turns cash
            // off (and says so), not the whole server
            cash: cash::CashConfig::from_parts(get("CASH_KEY"), get("CASH_MAIL_TO").as_deref())
                .unwrap_or_else(|e| {
                    log_err(&format!("CASH_MAIL_TO: {e}; cash payments are off"));
                    None
                }),
            credits: get("CREDITS").filter(|t| !t.trim().is_empty()),
            credits_ticket_key: get("CREDITS_TICKET_KEY")
                .filter(|t| !t.trim().is_empty())
                .map(Into::into),
        })
    }

    /// This config with the dev switches off unless [`dev_allowed`] (AZLINSEC17 F28).
    pub fn dev_scoped(mut self) -> Config {
        if self.dev && !dev_allowed(&self.base_url) {
            let why = format!(
                "dev switches off: {:?} is not a loopback address (AZLINSEC17 F28)",
                self.base_url
            );
            log_err(&why);
            self.dev = false;
        }
        self
    }

    /// The issuer year at `now` (AZLINSEC17 F31): `year` when set (`--issuer-year`,
    /// `ISSUER_YEAR`), else the clock's. A Worker cannot make keys (`state_dir` none): without
    /// keys for the clock's year it keeps issuing with the newest earlier year it holds, until the
    /// next year's keys are pushed (`azctl token keys --year <y>`, `secrets push token-server`).
    pub fn issuer_year(&self, now: i64) -> i64 {
        if self.year > 0 {
            return self.year;
        }
        let current = azlin_proto::time::parts(now).0;
        if self.state_dir.is_some() {
            return current;
        }
        let held = self
            .issuer_keys
            .keys()
            .filter_map(|k| k.rsplit_once('/')?.1.parse::<i64>().ok());
        let mut newest = None;
        for y in held.filter(|y| *y <= current) {
            if y == current {
                return current;
            }
            newest = newest.max(Some(y));
        }
        newest.unwrap_or(current)
    }

    /// Every master this server holds, newest first: [`Config::token_masters`], else (a `token.json`
    /// from before generations) `token_master` as generation 0.
    pub fn masters(&self) -> Vec<MasterKey> {
        let entries: Vec<&str> = self
            .token_masters
            .iter()
            .map(|m| m.expose().as_str())
            .collect();
        match MasterKey::parse_list(&entries.join(",")) {
            Ok(keys) => keys,
            Err(_) => vec![MasterKey::new(0, *self.token_master.expose())],
        }
    }

    /// Native: `state/token.json` holds everything; keys are generated lazily per tier. `masters`:
    /// every token-master generation the server holds (`--token-master`).
    ///
    /// The file has three answers and only one of them makes a new config: the file system says
    /// there is no such entry (NotFound). A file that is there is read, and one that cannot be read
    /// or does not parse refuses the start; a stat that FAILS (EIO, ELOOP, a stale mount, a link
    /// whose target is gone) is no "no file" either (X-ARCH30-2: it was, and `save` renamed fresh
    /// state over the private issuer keys and the token master). A refusal writes nothing. A new
    /// file is made only where none is ([`create_state_file`]), so a second start at the same time
    /// reads what the first made and never replaces it.
    pub fn load_or_create(
        dir: &std::path::Path,
        masters: &[MasterKey],
        dev: bool,
        long_lived: bool,
    ) -> Result<Config, String> {
        Config::load_or_create_at(dir, masters, dev, long_lived, &|_| ())
    }

    /// [`Config::load_or_create`] with the one seam its race test needs: `between` runs after
    /// the file was found absent and before this start makes it (what another start does in that
    /// window). Production passes a function that does nothing.
    fn load_or_create_at(
        dir: &std::path::Path,
        masters: &[MasterKey],
        dev: bool,
        long_lived: bool,
        between: &dyn Fn(&std::path::Path),
    ) -> Result<Config, String> {
        Config::load_or_create_with(dir, masters, dev, long_lived, between, &|from, to| {
            std::fs::hard_link(from, to)
        })
    }

    /// [`Config::load_or_create_at`] with the second seam of the tests: `link` is the hard link that puts the written file
    /// into place (`std::fs::hard_link`; a file system that refuses it - a VirtualBox shared folder, FAT, some network
    /// mounts - answers PermissionDenied or Unsupported, which the make answers by creating the file itself).
    fn load_or_create_with(
        dir: &std::path::Path,
        masters: &[MasterKey],
        dev: bool,
        long_lived: bool,
        between: &dyn Fn(&std::path::Path),
        link: &dyn Fn(&std::path::Path, &std::path::Path) -> std::io::Result<()>,
    ) -> Result<Config, String> {
        let newest = masters
            .iter()
            .max_by_key(|m| m.gen)
            .ok_or("no token master")?;
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        // what a cut start left beside the file (a new name each time): only those names, only here, never token.json
        for said in remove_state_leftovers(dir) {
            log_err(&said);
        }
        let p = dir.join("token.json");
        // ENV27 leftover: an older token.json readable by others is tightened, and said
        if let Some(mode) = tighten_state_file(&p)? {
            log_err(&format!(
                "{} was readable by others (mode {mode:o}): now 0600. It holds the token master and the issuer keys: rotate them if others share this machine",
                p.display()
            ));
        }
        let mut cfg = match read_state_file(&p)? {
            Some(cfg) => cfg,
            None => {
                let mut fresh = Config {
                    token_master: newest.key.clone(),
                    token_masters: Vec::new(),
                    dev,
                    long_lived,
                    drive_mac_required: false,
                    #[cfg(test)]
                    unsealed_rows_count: false,
                    issuer_keys: BTreeMap::new(),
                    base_url: String::new(),
                    state_dir: None,
                    year: default_year(),
                    webhook_secret: None,
                    cash: None,
                    credits: None,
                    credits_ticket_key: None,
                };
                fresh.adopt_flags(dir, masters, newest, dev, long_lived);
                between(&p);
                if create_state_file_with(&p, &fresh.state_body()?, link)? {
                    return Ok(fresh);
                }
                // another start made the file between our look and our make: this start reads what
                // that one made, as a start that found it would, and replaces nothing blind
                read_state_file(&p)?.ok_or_else(|| {
                    format!(
                        "{}: made by another start and gone again: nothing was written; start again",
                        p.display()
                    )
                })?
            }
        };
        cfg.adopt_flags(dir, masters, newest, dev, long_lived);
        cfg.save()?;
        Ok(cfg)
    }

    /// What every start sets from its own flags, whatever the file says: the masters it was
    /// given, the clock's issuer year (unless `--issuer-year` sets one again: an older token.json
    /// kept 2026), the dev and long-lived switches, and where this state lives.
    fn adopt_flags(
        &mut self,
        dir: &std::path::Path,
        masters: &[MasterKey],
        newest: &MasterKey,
        dev: bool,
        long_lived: bool,
    ) {
        self.token_master = newest.key.clone();
        self.token_masters = masters.iter().map(|m| m.entry().into()).collect();
        self.year = default_year();
        self.dev = dev;
        self.long_lived = long_lived;
        self.state_dir = Some(dir.to_string_lossy().to_string());
    }

    /// The bytes `token.json` holds: the private keys are written through `secret::exposed`.
    fn state_body(&self) -> Result<Vec<u8>, String> {
        serde_json::to_vec_pretty(self).map_err(|e| e.to_string())
    }

    pub fn save(&self) -> Result<(), String> {
        if let Some(d) = &self.state_dir {
            write_state_file(
                &std::path::Path::new(d).join("token.json"),
                &self.state_body()?,
            )?;
        }
        Ok(())
    }
}

/// The sentence a state file that cannot be used ends the start with: which file, what was wrong,
/// and that nothing was written (the file holds the token master and the private issuer keys, so a
/// start never makes a new one over what it could not look at).
fn state_file_refusal(path: &std::path::Path, what: &str, why: &str) -> String {
    format!(
        "{}: {what}: {why}. The token server does not start and writes nothing: this file holds the token master and the private issuer keys, and a new one would replace them. Fix the cause (the disk, the permissions, the link), or move the file away on purpose, and start again",
        path.display()
    )
}

/// The state file: `Ok(None)` only when the file system says there is no such entry (NotFound of the
/// entry itself: a link is an entry, so a link whose target is gone is there and refuses); the config
/// it holds when it is there; an error naming the file for everything else - a stat that fails, an
/// entry that is no regular file (a read of a FIFO would wait for ever), a file that cannot be read,
/// one that does not parse (the parse error is scrubbed: serde quotes the values it chokes on, and
/// these are private keys).
fn read_state_file(path: &std::path::Path) -> Result<Option<Config>, String> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(state_file_refusal(
                path,
                "cannot be looked at",
                &e.to_string(),
            ))
        }
    }
    // an entry is there: where it points is looked at too (a link whose target is gone, or that loops,
    // is an error here and no missing file)
    let meta = std::fs::metadata(path).map_err(|e| {
        state_file_refusal(
            path,
            "is there but what it points to cannot be looked at",
            &e.to_string(),
        )
    })?;
    if !meta.is_file() {
        return Err(state_file_refusal(
            path,
            "is no regular file",
            "a folder, a pipe or a device stands where the state file should be",
        ));
    }
    let bytes = std::fs::read(path)
        .map_err(|e| state_file_refusal(path, "cannot be read", &e.to_string()))?;
    serde_json::from_slice::<Config>(&bytes)
        .map(Some)
        .map_err(|e| {
            state_file_refusal(
                path,
                "is no token server state file",
                &format!(
                    "{}. {CUT_START}",
                    azlin_proto::scrub::serde_message(&e.to_string())
                ),
            )
        })
}

/// What a state file that does not parse may be, said in its refusal (X-DELTA-STRUCT4-10): the file of a first start that was cut
/// (a kill, a full disk) while it wrote it, on a file system that refuses hard links, is short and is refused like this, never
/// replaced; and a first start on any other file system leaves `token.json.new.<hex>` when it is cut, which the next start removes
/// (those names only, never this file).
const CUT_START: &str = "A first start that was cut while it made this file leaves it short: if it never held a complete state, moving it away on purpose is the fix; the temporary names `token.json.new.*` of a cut start beside it are removed by the next start, this file never";

/// Writes the native server's state file (`token.json`: the token master, the private issuer
/// keys) whole and readable by its owner only (0600): a temporary file beside it, synced, renamed
/// over it, the folder synced (ENV27 leftover: it was written with the default permissions, and a
/// cut write left half a file).
pub fn write_state_file(path: &std::path::Path, body: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension("json.tmp");
    write_private_tmp(&tmp, body, false)?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))?;
    sync_folder_of(path);
    Ok(())
}

/// Makes the state file `path` with `body` ONLY where nothing is: `Ok(true)` when this call made it,
/// `Ok(false)` when an entry is there already (another start made it first): what is there is never
/// replaced and never touched. The body is written whole, 0600, synced, to a file of its own and
/// then linked into place: `link` fails where `rename` would replace, so two starts at once on a
/// missing file cannot both win, and a reader never meets half a file (a file made empty first and
/// written after would leave one for ever when the run is cut in between). A file system that
/// refuses the link gets the file made in place instead ([`create_state_file_with`]).
pub fn create_state_file(path: &std::path::Path, body: &[u8]) -> Result<bool, String> {
    create_state_file_with(path, body, &|from, to| std::fs::hard_link(from, to))
}

/// [`create_state_file`] with the hard link of the tests' own (`link(existing, new)` as `std::fs::hard_link` takes them). A file
/// system that REFUSES it (PermissionDenied: EPERM, Unsupported:
/// EOPNOTSUPP - a VirtualBox shared folder, FAT, some network mounts; the old rename worked there) is answered by creating the file
/// itself: `create_new`, written whole, synced. A cut run then leaves a short `token.json`, which the reader refuses and nothing
/// replaces (X-DELTA-STRUCT4-10); every other failure of the link is the refusal it was.
fn create_state_file_with(
    path: &std::path::Path,
    body: &[u8],
    link: &dyn Fn(&std::path::Path, &std::path::Path) -> std::io::Result<()>,
) -> Result<bool, String> {
    let tmp = path.with_extension(format!(
        "json.new.{}",
        azlin_proto::hex(&azlin_proto::random_vec(8))
    ));
    write_private_tmp(&tmp, body, true)?;
    let linked = link(&tmp, path);
    // our own temporary name has done its work either way; a name that cannot be removed is litter
    // beside the file, never a reason to call the made file unmade
    let removed = std::fs::remove_file(&tmp);
    match linked {
        Ok(()) => {
            if let Err(e) = removed {
                log_err(&format!(
                    "{}: made, but its temporary name stays: {e}",
                    tmp.display()
                ));
            }
            sync_folder_of(path);
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::Unsupported
            ) =>
        {
            create_state_file_in_place(path, body).map_err(|in_place| {
                format!(
                    "{}: cannot be made: the hard link into place is refused ({e}) and the file cannot be created in place either ({in_place})",
                    path.display()
                )
            })
        }
        Err(e) => Err(format!("{}: cannot be made ({e})", path.display())),
    }
}

/// The state file made in place, for a file system that refuses hard links: created NEW (`Ok(false)` where an entry is there
/// already: it is never replaced, never touched), 0600, written whole and synced, the folder synced. There is no step between
/// "made" and "whole": a run cut in between, or a write that fails (a full disk), leaves a short file, which [`read_state_file`]
/// refuses in words that say what it may be, and nothing replaces.
fn create_state_file_in_place(path: &std::path::Path, body: &[u8]) -> Result<bool, String> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = match o.open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Ok(false),
        Err(e) => return Err(e.to_string()),
    };
    f.write_all(body).and_then(|()| f.sync_all()).map_err(|e| {
        format!("the write failed ({e}); the short file stays for the reader to refuse: move it away on purpose and start again")
    })?;
    sync_folder_of(path);
    Ok(true)
}

/// A start's temporary files of [`create_state_file`], `token.json.new.` and the 16 hex digits of one random name per start (the old
/// fixed name was written over by the next start; a new one stays where a run was cut): nothing else matches.
fn is_state_leftover(name: &str) -> bool {
    name.strip_prefix("token.json.new.").is_some_and(|hex| {
        hex.len() == 16 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// How old such a file is before a start removes it: a start that is making the file right now has its temporary name for some
/// milliseconds, and a second start must not take it from under the link.
const STATE_LEFTOVER_AGE: std::time::Duration = std::time::Duration::from_secs(60);

/// Removes the temporary files a cut start left in the state folder `dir` (X-DELTA-STRUCT4-10: a kill between the write of
/// `token.json.new.<hex>` and its link left a 0600 copy of the token master under a NEW random name each time). Only those names
/// ([`is_state_leftover`]), only directly in `dir`, only regular files (a link or a folder of that name is left and said), only
/// ones older than [`STATE_LEFTOVER_AGE`] - and never `token.json` or `token.json.tmp`, which no such name matches. A name that
/// was linked to `token.json` before the kill is a second name of the same file: removing it leaves the state where it is. One
/// sentence per file removed, left or not removable, for the start to say: litter is never a reason to refuse the start.
fn remove_state_leftovers(dir: &std::path::Path) -> Vec<String> {
    let mut said = Vec::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) => {
            said.push(format!(
                "{}: the temporary files of a cut start cannot be looked for ({e})",
                dir.display()
            ));
            return said;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                said.push(format!(
                    "{}: a folder entry cannot be read ({e})",
                    dir.display()
                ));
                continue;
            }
        };
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str().filter(|n| is_state_leftover(n)) else {
            continue;
        };
        let path = dir.join(name);
        // the entry itself, not what it points to
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) => {
                said.push(format!(
                    "{}: cannot be looked at ({e}): left",
                    path.display()
                ));
                continue;
            }
        };
        if !meta.file_type().is_file() {
            said.push(format!("{}: is no regular file: left", path.display()));
            continue;
        }
        // an age that cannot be read (no mtime, one in the future) is no old file: it stays
        let old = match meta
            .modified()
            .map(|m| std::time::SystemTime::now().duration_since(m))
        {
            Ok(Ok(age)) => age >= STATE_LEFTOVER_AGE,
            _ => false,
        };
        if !old {
            continue;
        }
        match std::fs::remove_file(&path) {
            Ok(()) => said.push(format!(
                "{}: the temporary file of a start that was cut, removed",
                path.display()
            )),
            Err(e) => said.push(format!("{}: cannot be removed ({e}): left", path.display())),
        }
    }
    said
}

/// `tmp` written whole and synced, readable by its owner only. `new`: the file must not exist yet
/// (a unique name, so the only one that finds it is a leftover of a cut run of this same name,
/// which is refused and named); otherwise a leftover of a cut run is written over.
fn write_private_tmp(tmp: &std::path::Path, body: &[u8], new: bool) -> Result<(), String> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true);
    if new {
        o.create_new(true);
    } else {
        o.create(true).truncate(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    // a temporary file a cut run left keeps its mode: 0600 whatever it had
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        f.set_permissions(std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("{}: {e}", tmp.display()))?;
    }
    f.write_all(body)
        .and_then(|()| f.sync_all())
        .map_err(|e| format!("{}: {e}", tmp.display()))
}

/// The folder of `path` synced, so a rename or link into it survives a power cut.
fn sync_folder_of(path: &std::path::Path) {
    if let Some(dir) = path.parent() {
        if let Ok(d) = std::fs::File::open(dir) {
            // the rename is in the folder once it is synced; a folder that cannot sync is no error
            let _ = d.sync_all();
        }
    }
}

/// An existing state file readable by its group or by others is set to 0600: its old mode, none
/// when it was owner-only already or is not there (the file system says NotFound). A stat that
/// FAILS (EIO, EACCES, ENOTDIR, ELOOP) is the error: it is no "not there" and no "owner-only"
/// (X-ARCH30-2: it was `Ok(None)`, and the start went on to make a new file over the old one).
pub fn tighten_state_file(path: &std::path::Path) -> Result<Option<u32>, String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = match std::fs::metadata(path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                return Err(state_file_refusal(
                    path,
                    "cannot be looked at",
                    &e.to_string(),
                ))
            }
        };
        // a folder, a pipe or a device is no state file to tighten: the reader refuses it, in words
        if !meta.is_file() {
            return Ok(None);
        }
        let mode = meta.permissions().mode() & 0o777;
        if mode & 0o077 == 0 {
            return Ok(None);
        }
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Some(mode))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(None)
    }
}

/// Mutable in-memory state: the fake provider's switches and pending checkouts, the issuer keys.
#[derive(Default)]
pub struct State {
    pub fail_next_debit: bool,
    pub issuer_keys: BTreeMap<String, blind::Issuer>,
    /// Checkouts approved after a delay (bank transfer 5 s, non-test IBAN 2 s): `checkout_id -> approve at`.
    pub pending_approvals: BTreeMap<String, i64>,
    pub rate: BTreeMap<String, (i64, u32)>,
    /// A drive-pool refill is running (one at a time per server, `pool::ensure_pools`).
    pub pool_refilling: bool,
    /// When [`upkeep`] last ran (block secrets ahead, node tokens).
    pub last_upkeep: i64,
    /// The price view ([`tiers::view`]): the verified ladders, the map's capacity, the sold quota.
    pub prices: Option<std::sync::Arc<tiers::PriceView>>,
    /// When reading the price view last failed (the last good one serves meanwhile).
    pub prices_failed_at: i64,
    /// The highest ladder version this server took under each map key: a lower newest version later means rows were
    /// deleted, and what it had read stays.
    pub ladder_marks: tiers::ListMarks,
    /// The rows of the map keys this server believed: a row that is deleted later still counts here.
    pub map_key_rows: Vec<azlin_proto::placement::sign::KeyRow>,
    /// The newest cluster-map epoch this server took, so deleted rows cannot roll it back.
    pub map_memory: Option<azlin_proto::placement::sign::MapMemory>,
    /// The usable capacity of that map: what the capacity gate sells against.
    pub capacity: Option<azlin_proto::prices::Capacity>,
    /// When the fill of the watched tiers was last read, and what it was.
    pub last_fill_at: i64,
    pub fills: Vec<tiers::FillReport>,
    /// When pending provider checkouts were last read back from their providers
    /// ([`providers::routes::reconcile`]): the cadence is this isolate's memory (a recycled isolate
    /// reads at its first tick). Where the walk over the pending checkouts stands is not: that cursor
    /// is in the control database (MONEY5-3).
    pub last_reconcile: i64,
    /// A development server's webhook fault (`POST /v1/dev/fail-next-webhook-apply`).
    pub webhook_fault: WebhookFault,
    /// A development server's last provider events and what became of each (`GET
    /// /v1/dev/webhooks`): the end-to-end checks' view of one checkout's deliveries.
    pub webhook_journal: std::collections::VecDeque<Value>,
    /// The tiers a paid checkout still owes months of, and when they were read
    /// ([`blind::keys`]; the question scans `checkouts` and anyone may ask it).
    pub owed_tiers: Option<(i64, Vec<String>)>,
    /// The issuer keys (tier, year, public PEM) this isolate wrote to `issuer_keys` already.
    pub published_keys: BTreeSet<(String, i64, String)>,
    /// When the control database's schema version was last read ([`Service::schema_problems`]).
    pub last_schema_check: i64,
}

/// The most entries [`State::webhook_journal`] keeps.
pub const WEBHOOK_JOURNAL_MAX: usize = 64;

/// A development server's webhook fault, for the end-to-end check of ARCH27 K2-17: the next
/// delivery of one provider event type fails before its effect (as a database refusing the
/// effect's transaction would), and what the provider's retry of that event became.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct WebhookFault {
    /// The provider event type whose next delivery fails (`payment_intent.succeeded`).
    pub armed: Option<String>,
    /// The event it failed (`<provider>:<event id>`).
    pub failed: Option<String>,
    /// That event's next delivery: `applied`, or `duplicate` (taken for one applied before:
    /// the provider's retry of a failed event lost, the bug K2-17 fixed).
    pub retry: Option<String>,
}

impl WebhookFault {
    /// The fault as `/v1/dev/fail-next-webhook-apply` answers it.
    fn json(&self) -> Value {
        json!({"armed": self.armed, "failed": self.failed, "retry": self.retry})
    }
}

/// The databases the token server holds a handle for (ARCH29 9.12.3, planning/architecture.md 4.1): `ctl`, `accounts` and `biz`. `ops` is AzCtl's alone, so there is no field for it: the token
/// server cannot name it. Every statement goes through the handle of the database its table lives in, and the handle's guard reads it ([`azlin_proto::dbs`]).
pub struct Stores<H: HttpPost> {
    pub ctl: azlin_proto::dbs::Handle<H>,
    pub accounts: azlin_proto::dbs::Handle<H>,
    pub biz: azlin_proto::dbs::Handle<H>,
}

impl<H: HttpPost> Clone for Stores<H> {
    fn clone(&self) -> Self {
        Stores {
            ctl: self.ctl.clone(),
            accounts: self.accounts.clone(),
            biz: self.biz.clone(),
        }
    }
}

impl<H: HttpPost> Stores<H> {
    /// The three over ONE physical database (the dev stack, the tests and the expand phase of 9.12.4): a handle of each over `client`, each under its own guard in `mode`.
    pub fn one_physical(client: &Client<H>, mode: azlin_proto::dbs::Mode) -> Stores<H> {
        use azlin_proto::dbs::Handle;
        use azlin_proto::q::Db;
        Stores {
            ctl: Handle::new(Db::Ctl, client.clone(), mode),
            accounts: Handle::new(Db::Accounts, client.clone(), mode),
            biz: Handle::new(Db::Biz, client.clone(), mode),
        }
    }

    /// The three from a set of handles (a deployment that names each database): the first database of the three that the set has no handle for.
    pub fn from_dbs(dbs: &azlin_proto::dbs::Dbs<H>) -> Result<Stores<H>, azlin_proto::q::Db> {
        use azlin_proto::q::Db;
        let take = |db: Db| dbs.get(db).cloned().ok_or(db);
        Ok(Stores {
            ctl: take(Db::Ctl)?,
            accounts: take(Db::Accounts)?,
            biz: take(Db::Biz)?,
        })
    }

    /// The three handles, `ctl` first.
    pub fn all(&self) -> [&azlin_proto::dbs::Handle<H>; 3] {
        [&self.ctl, &self.accounts, &self.biz]
    }

    /// `statements` that belong to different databases (the tick's retention sweeps are one statement per table), each on the handle of its own database, independently as
    /// [`Client::execute_many`] runs them: a statement that fails does not stop the others, also not those of another database. The answers come back in the order of `statements`;
    /// where any failed, the error is the first that is not a schema gap (a table an older database lacks), else the first.
    pub async fn execute_routed(
        &self,
        statements: &[azlin_proto::hrana::Stmt],
    ) -> Result<Vec<azlin_proto::hrana::Rows>, azlin_proto::hrana::HranaError> {
        use azlin_proto::q::Db;
        let mut groups: [Vec<usize>; 3] = Default::default();
        for (i, s) in statements.iter().enumerate() {
            let at = match azlin_proto::authority::databases_of(&s.sql).first() {
                Some(Db::Accounts) => 1,
                Some(Db::Biz) => 2,
                _ => 0,
            };
            groups[at].push(i);
        }
        let mut rows: Vec<Option<azlin_proto::hrana::Rows>> = vec![None; statements.len()];
        let mut errors = Vec::new();
        for (group, handle) in groups.iter().zip(self.all()) {
            if group.is_empty() {
                continue;
            }
            let own: Vec<azlin_proto::hrana::Stmt> =
                group.iter().map(|&i| statements[i].clone()).collect();
            match handle.execute_many(&own).await {
                Ok(answers) => {
                    for (&i, r) in group.iter().zip(answers) {
                        rows[i] = Some(r);
                    }
                }
                Err(e) => errors.push(e),
            }
        }
        if !errors.is_empty() {
            let at = errors.iter().position(|e| !e.is_schema_gap()).unwrap_or(0);
            return Err(errors.swap_remove(at));
        }
        Ok(rows.into_iter().map(Option::unwrap_or_default).collect())
    }
}

pub struct Service<H: HttpPost> {
    /// The databases this server holds a handle for: every statement goes through the handle of its table's database ([`Stores`]).
    pub dbs: Stores<H>,
    /// The ONE physical client of a test, UNGUARDED: the tests seed and read the stand-in through it, so what a handle's guard counts is what the server sent. There is no such
    /// field outside the tests: the server's code reaches a database through [`Service::dbs`] only.
    #[cfg(test)]
    pub db: Client<H>,
    pub cfg: Mutex<Config>,
    pub state: Mutex<State>,
    /// Where node Turso tokens are minted ([`upkeep`]); none: they are not renewed here.
    pub platform: Option<upkeep::TursoPlatform>,
    /// The operator's root key and the cluster: what the price ladders and the map are
    /// verified with ([`tiers`]).
    pub prices: PriceConfig,
    /// Where the nodes' certificates are ordered ([`renew`]); none: the cron renews none.
    pub renewer: Option<renew::Renewer>,
    /// The payment providers this server offers, with their secrets ([`providers`]); none: the
    /// v1 checkout with the dev provider only.
    pub providers: providers::Providers,
    /// The host's transport to the providers' APIs (the same seam as ACME's); none: no
    /// provider session can be made.
    pub provider_http: Option<Box<dyn providers::Http>>,
    /// The rate limit across isolates (the Worker's bindings, [`limits`]); none: each server's
    /// own memory only.
    pub limiter: Option<Box<dyn limits::Limiter>>,
    /// The host's clock, read AFTER a commit where the request's own second is too old to date a row
    /// (a member's removal: `drives::remove_member`, EDGE2-3); none: the request's own second, and
    /// no second row.
    pub clock: Option<Box<dyn Fn() -> i64 + Send + Sync>>,
    /// The credits' settings, read from [`Config`] at the first request that needs them.
    pub(crate) credits: std::sync::OnceLock<Option<credits::Settings>>,
}

/// What only the scheduler holds: the hosts' periodic loops (the native server's 5-second loop,
/// the Worker's cron) and a development server's `POST /v1/dev/tick`, which asks for one tick
/// now. [`Service::tick`] takes it, so a route handler that would run the periodic work on the
/// way to its answer has to make one, where a review sees it.
pub struct SchedulerToken(());

impl SchedulerToken {
    /// For the hosts' scheduled loops only - never on a request's way.
    #[must_use]
    pub fn scheduler() -> SchedulerToken {
        SchedulerToken(())
    }
}

/// The most client addresses the in-memory rate limit remembers (RCONTROL17 RC10); past it the
/// oldest windows are dropped first.
pub const RATE_MAP_MAX: usize = 10_000;

/// How often [`Service::tick`] runs the [`upkeep`] (the Worker's cron fires every 5 minutes).
pub const UPKEEP_EVERY_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(3600);

/// How often [`Service::tick`] reads the control database's schema version.
pub const SCHEMA_CHECK_EVERY_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(3600);

impl<H: HttpPost> Service<H> {
    pub fn new(db: Client<H>, cfg: Config) -> Service<H> {
        let cfg = cfg.dev_scoped();
        let mut st = State::default();
        for (tier, pem) in &cfg.issuer_keys {
            match blind::Issuer::from_pem(pem.expose()) {
                Ok(i) if cfg.dev || i.bits() >= blind::ISSUER_BITS => {
                    st.issuer_keys.insert(tier.clone(), i);
                }
                Ok(i) => log_err(&format!(
                    "the issuer key {tier} has {} bits, not {}: it signs nothing (`azctl token keys` makes a new one)",
                    i.bits(),
                    blind::ISSUER_BITS
                )),
                Err(_) => {}
            }
        }
        Service {
            dbs: Stores::one_physical(&db, azlin_proto::dbs::Mode::Count),
            #[cfg(test)]
            db,
            cfg: Mutex::new(cfg),
            state: Mutex::new(st),
            platform: None,
            prices: PriceConfig::default(),
            renewer: None,
            providers: providers::Providers::default(),
            provider_http: None,
            limiter: None,
            clock: None,
            credits: std::sync::OnceLock::new(),
        }
    }

    /// The host's clock ([`Service::clock_after`]): the Worker's, the native server's.
    pub fn with_clock(mut self, clock: Box<dyn Fn() -> i64 + Send + Sync>) -> Self {
        self.clock = Some(clock);
        self
    }

    /// The second it is now, read after a commit, for a row a request writes once it is done: the
    /// host's clock if it gave one ([`Service::with_clock`]), never before `started` (the request's
    /// own second: a clock that stepped back dates nothing earlier); a host with no clock knows no
    /// later second, and the answer is `started` itself.
    pub fn clock_after(
        &self,
        started: azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>,
    ) -> azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock> {
        let secs = self.clock.as_ref().map_or(started.get(), |f| f());
        azlin_proto::units::UnixSecs::new(secs.max(started.get()))
    }

    /// The rate limit across isolates ([`limits::Limiter`]).
    pub fn with_limiter(mut self, limiter: Option<Box<dyn limits::Limiter>>) -> Self {
        self.limiter = limiter;
        self
    }

    /// The payment providers ([`providers::Providers::build`]) and the transport to them.
    pub fn with_providers(
        mut self,
        list: providers::Providers,
        http: Option<Box<dyn providers::Http>>,
    ) -> Self {
        self.providers = list;
        self.provider_http = http;
        self
    }

    /// The price ladders and the cluster map count only when the operator's key, anchored here,
    /// signed them ([`tiers`]).
    pub fn with_prices(mut self, prices: PriceConfig) -> Self {
        self.prices = prices;
        self
    }

    /// The nodes' certificates are renewed by the cron, ordered through `renewer` ([`renew`]).
    pub fn with_renewer(mut self, renewer: Option<renew::Renewer>) -> Self {
        self.renewer = renewer;
        self
    }

    /// Node tokens are renewed through Turso's Platform API ([`upkeep::renew_node_tokens`]).
    pub fn with_turso_platform(mut self, platform: Option<upkeep::TursoPlatform>) -> Self {
        self.platform = platform;
        self
    }

    /// The [`upkeep`] at most once per [`UPKEEP_EVERY_SECS`]: the next block-secret epoch sealed
    /// ahead with the minting generation, node tokens renewed before they end.
    pub async fn upkeep(&self, now: i64) -> Vec<Problem> {
        let mut problems = Vec::new();
        {
            let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
            if now - st.last_upkeep < UPKEEP_EVERY_SECS.to_i64() {
                return problems;
            }
            st.last_upkeep = now;
        }
        let mut fail = |what: String| problems.push(Problem::new(EVENT_UPKEEP, what));
        // only to rows a master signed (RCONTROL17 RC1, RC2): never to a key a Turso writer chose
        let signers = match self.signers(now).await {
            Ok(s) => s,
            Err(e) => {
                fail(format!("upkeep: no generations: {}", error_code(&e)));
                return problems;
            }
        };
        match self.current_master().await {
            Ok(master) => match upkeep::seal_epochs(&self.dbs.ctl, &master, &signers, now).await {
                Ok((n, refused)) => {
                    if n > 0 {
                        log_err(&format!("upkeep: {n} block secret(s) sealed ahead"));
                    }
                    if !refused.is_empty() {
                        fail(format!(
                                "upkeep: no block secret sealed for block(s) {refused:?}: no master signed their rows"
                            ));
                    }
                }
                Err(e) => fail(format!("upkeep: block secrets: {e}")),
            },
            Err(e) => fail(format!("upkeep: no master: {}", error_code(&e))),
        }
        if let Some(p) = &self.platform {
            let renewed =
                upkeep::renew_node_tokens(&self.dbs.ctl, self.dbs.ctl.http(), p, &signers, now);
            match renewed.await {
                Ok(done) => {
                    if !done.renewed.is_empty() {
                        log_err(&format!(
                            "upkeep: node tokens renewed for {:?}",
                            done.renewed
                        ));
                    }
                    if !done.refused.is_empty() {
                        fail(format!(
                            "upkeep: no node token for node(s) {:?}: no master signed their rows",
                            done.refused
                        ));
                    }
                    for (id, e) in &done.failed {
                        fail(format!("upkeep: node token of node {id}: {e}"));
                    }
                }
                Err(e) => fail(format!("upkeep: node tokens: {e}")),
            }
            // B10: the read-only token of the daily export, for the nodes node_config names
            let renewed =
                upkeep::renew_export_tokens(&self.dbs.ctl, self.dbs.ctl.http(), p, &signers, now);
            match renewed.await {
                Ok(done) => {
                    if !done.renewed.is_empty() {
                        log_err(&format!(
                            "upkeep: export tokens renewed for {:?}",
                            done.renewed
                        ));
                    }
                    if !done.refused.is_empty() {
                        fail(format!(
                            "upkeep: no export token for node(s) {:?}: no master signed their rows",
                            done.refused
                        ));
                    }
                    for (id, e) in &done.failed {
                        fail(format!("upkeep: export token of node {id}: {e}"));
                    }
                }
                Err(e) => fail(format!("upkeep: export tokens: {e}")),
            }
        }
        problems
    }

    /// Whether the control database is at the schema this build expects, read once an hour from
    /// `schema_meta` (REVIEW28 X-AR3-N6, ARCH28 RF14 step 5): a database behind
    /// ([`azlin_proto::hrana::SCHEMA_EPOCH`], [`azlin_proto::hrana::SCHEMA_VERSION`]) is a problem
    /// of the tick - it pages as `token-server:errors` - and every guard that reads what the
    /// database lacks answers 503; an out-of-order deploy (the database comes first) is loud on
    /// the first tick, not a guard turned off in silence. A database ahead of the server is
    /// logged and not paged: the documented rollout migrates the database FIRST, so every rollout
    /// shows an older server under a newer database for a while (X-DELTA-OPS-CMD-29); a version
    /// that could not be read is not "up to date".
    pub async fn schema_problems(&self, now: i64) -> Vec<Problem> {
        {
            let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
            if st.last_schema_check != 0
                && now - st.last_schema_check < SCHEMA_CHECK_EVERY_SECS.to_i64()
            {
                return Vec::new();
            }
            st.last_schema_check = now;
        }
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        for h in self.dbs.all() {
            // one physical database is read once (the three handles of the expand phase share its URL)
            if seen.insert(h.base_url().to_string()) {
                out.extend(Self::schema_problem_of(h).await);
            }
        }
        out
    }

    /// [`Service::schema_problems`] for one database: its own `schema_meta` against this build.
    async fn schema_problem_of(db: &azlin_proto::dbs::Handle<H>) -> Vec<Problem> {
        // the database is named where it is not `ctl` (the first and, until the physical split, the only one)
        let which = if db.db() == azlin_proto::q::Db::Ctl {
            String::new()
        } else {
            format!(" ({})", db.db().name())
        };
        let ours = (
            azlin_proto::hrana::SCHEMA_EPOCH,
            azlin_proto::hrana::SCHEMA_VERSION,
        );
        let found = match db
            .query("select * from schema_meta where id = 1", vec![])
            .await
        {
            Ok(rows) => match rows.first() {
                None => None,
                Some(r) => {
                    // collapse-ok: epoch 0's table had no epoch column, a row without one is of epoch 0 (azctl's rule)
                    let epoch = r.opt_i64("epoch").unwrap_or(0);
                    match r.int("version") {
                        Ok(version) => Some((epoch, version)),
                        Err(e) => {
                            let what =
                                format!("schema: the database's{which} version does not read: {e}");
                            return vec![Problem::new(EVENT_TICK, what)];
                        }
                    }
                }
            },
            // tables from before versions
            Err(e) if e.kind() == Some(azlin_proto::hrana::StmtKind::NoSuchTable) => None,
            Err(e) => {
                let what = format!("schema: the database's{which} version was not read: {e}");
                return vec![Problem::new(EVENT_TICK, what)];
            }
        };
        let (epoch, version) = found.unwrap_or((0, 0));
        let said = |word: &str| {
            let what = format!(
                "schema {word}: the database{which} is at {epoch}.{version}, this build expects {}.{}",
                ours.0, ours.1
            );
            vec![Problem::new(EVENT_TICK, what)]
        };
        match (epoch, version).cmp(&ours) {
            std::cmp::Ordering::Less => {
                said("behind (`azctl schema apply`; the database comes first)")
            }
            std::cmp::Ordering::Greater => {
                // expected during a rollout (the database comes first): said in the log, no page
                log_err(&format!(
                    "schema ahead: the database{which} is at {epoch}.{version}, this build expects {}.{} (this server is older than its database: expected until the rollout reaches it)",
                    ours.0, ours.1
                ));
                Vec::new()
            }
            std::cmp::Ordering::Equal => Vec::new(),
        }
    }

    /// Writes `problems` as error events of node 0 (RCONTROL17 RC6): the watcher pages on them
    /// (`token-server:errors`), the tick deletes them after [`EVENTS_KEPT_SECS`]. Each is logged
    /// too; when the database is what failed, the log is all there is.
    pub async fn record(&self, problems: &[Problem], now: i64) {
        self.record_noted(problems, &[], azlin_proto::units::UnixSecs::new(now))
            .await;
    }

    /// [`Service::record`], with `noted`: the statements that note the states the problems page as
    /// paged ([`payments::Page::noted`]). The events and the notes go in ONE transaction: a page whose
    /// write failed leaves its rows unnoted and the next tick pages it again, and a note never goes
    /// in without its page (MONEY3-8). Without notes the events are independent statements, as
    /// before. Whether the events are written.
    pub async fn record_noted(
        &self,
        problems: &[Problem],
        noted: &[azlin_proto::hrana::Stmt],
        now: azlin_proto::units::UnixSecs<azlin_proto::units::WorkerClock>,
    ) -> bool {
        if problems.is_empty() {
            return true;
        }
        let mut stmts: Vec<azlin_proto::hrana::Stmt> = problems
            .iter()
            .map(|p| {
                log_err(&p.message);
                let message: String = p.message.chars().take(500).collect();
                azlin_proto::stmts::node_event(0, now.get(), "error", p.kind, &message, 1)
            })
            .collect();
        let written = if noted.is_empty() {
            self.dbs.ctl.execute_many(&stmts).await.map(|_| ())
        } else {
            stmts.extend(noted.iter().cloned());
            self.dbs.ctl.transaction(&stmts).await.map(|_| ())
        };
        if let Err(e) = written {
            log_err(&format!(
                "events: {} problem(s) not recorded: {e}",
                problems.len()
            ));
            return false;
        }
        true
    }

    /// `master_generations`; none while the table is empty. A database without the table is behind
    /// the code (503, REVIEW28 X-AR3-N6).
    pub async fn generation_rows(&self) -> Result<Vec<master::GenerationRow>, Response> {
        let sql = "select * from master_generations order by gen";
        let rows = self.dbs.ctl.query(sql, vec![]).await.map_err(db_err)?;
        Ok(rows
            .iter()
            .filter_map(azlin_proto::control::rows::row_generation)
            .collect())
    }

    /// The masters whose signatures count for this server's own checks of node-trusted rows
    /// (RCONTROL17 RC1): those it holds that are not retired at `now` ([`counting_masters`], RC3).
    /// Where the table of the generations was emptied, no row counts and the server answers 503
    /// ([`master::published`]).
    pub async fn signers(&self, now: i64) -> Result<Vec<MasterKey>, Response> {
        let rows = self.generation_rows().await?;
        let held = self.config().masters();
        if let Err(why) = master::published(&held, &rows) {
            log_err(&format!(
                "{why}: no row counts until `azctl` writes it again"
            ));
            return Err(Response::error(
                503,
                "not_verified",
                "this is not verified yet; try again later",
            ));
        }
        Ok(counting_masters(&held, &rows, now))
    }

    /// Who signs a row this server changes, and whose signature the row must carry before
    /// ([`azlin_proto::rowsig::Signer`]).
    pub async fn signer(
        &self,
        now: UnixSecs<WorkerClock>,
    ) -> Result<azlin_proto::rowsig::SignerKeys, Response> {
        let now = now.get();
        Ok(azlin_proto::rowsig::SignerKeys {
            master: self.current_master().await?,
            counts: self.signers(now).await?,
        })
    }

    /// The masters whose MACs count at `now` (the token server's own rows: families, recovery
    /// keys, claim tickets, bans; RCONTROL17 RC3): the same as [`Service::signers`].
    pub async fn verifying_masters(&self, now: i64) -> Result<Vec<MasterKey>, Response> {
        self.signers(now).await
    }

    /// Whose seal the tax settings must carry ([`tax_settings`]).
    pub(crate) async fn tax_trust(&self, now: i64) -> Result<tax_settings::Trust, Response> {
        #[cfg(test)]
        if self.unsealed_rows_count() {
            return Ok(tax_settings::Trust::Anything);
        }
        let masters = self.verifying_masters(now).await?;
        Ok(tax_settings::Trust::Masters(masters))
    }

    /// A development server sells at once: it seals an empty set of tax settings when nobody has set any. A server that
    /// is no development server never does; there the operator says what is sold where.
    pub async fn dev_tax_settings(&self, now: i64) -> Result<(), Response> {
        if !self.config().dev {
            return Ok(());
        }
        let trust = self.tax_trust(now).await?;
        let there = tax_settings::read(&self.dbs.biz, &trust)
            .await
            .map_err(db_err)?;
        match there {
            tax_settings::Reading::Known(_) | tax_settings::Reading::NotOurs => Ok(()),
            tax_settings::Reading::NotThere => {
                let day = azlin_tax::Day::from_unix(now);
                let master = self.current_master().await?;
                let tx = tax_settings::Settings::default().replace(&master, day);
                self.dbs.biz.commit(&tx).await.map(|_| ()).map_err(tx_err)
            }
        }
    }

    pub fn config(&self) -> Config {
        self.cfg.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// [`Config::drive_mac_required`]: the requirement this server holds OUTSIDE the control database, which every read and
    /// write of a drive row takes through `drives::entitlement::macs` (X-DELTA-SCHEMA-MONEY2-1).
    pub fn drive_mac_required(&self) -> bool {
        self.cfg
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .drive_mac_required
    }

    /// [`Config::unsealed_rows_count`].
    #[cfg(test)]
    pub(crate) fn unsealed_rows_count(&self) -> bool {
        self.cfg
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .unsealed_rows_count
    }

    /// The master to mint with now: [`pick_master`] over `master_generations` (§4.9). A database
    /// without the table (before `schema apply`) is behind the code: 503, not a database before
    /// generations (REVIEW28 X-AR3-N6).
    pub async fn current_master(&self) -> Result<MasterKey, Response> {
        let held = self.config().masters();
        let sql = "select gen, pubkey from master_generations";
        let rows: Vec<(u32, String)> = self
            .dbs
            .ctl
            .query(sql, vec![])
            .await
            .map_err(db_err)?
            .iter()
            .map(|r| (r.i64("gen") as u32, r.str("pubkey")))
            .collect();
        let picked = pick_master(&held, &rows)
            .ok_or_else(|| Response::error(500, "internal", "no token master"))?;
        if rows.iter().any(|(gen, _)| *gen > picked.gen) {
            log_err(&format!(
                "minting with generation {}; a newer one is active (`secrets push token-server`)",
                picked.gen
            ));
        }
        Ok(picked)
    }

    pub async fn ensure_schema(&self) -> Result<(), String> {
        // each database what lies at its address: its own tables and the common ones, and for `ctl` those of the four databases
        // beside it as well
        for h in self.dbs.all() {
            h.apply_schema(azlin_proto::schema::at_address(h.db()))
                .await
                .map_err(|e| e.to_string())?;
        }
        // the plaintext handoff from before CLAIM CONTRACT v1 goes (payments::migrate_handoff)
        if payments::migrate_handoff(&self.dbs.biz)
            .await
            .map_err(|e| e.to_string())?
        {
            log_err("signup_handoff: dropped the table from before CLAIM CONTRACT v1");
        }
        Ok(())
    }

    /// Periodic work: delayed checkout approvals, recovery-key lockdowns past 48 h, the tax
    /// journal (PRICES §26), sealed signups past their 30 days, the drive pool (D37), its own
    /// events past theirs, the reports, the upkeep, the certificates, the providers' reconcile.
    /// Only the scheduler runs it ([`SchedulerToken`]): a request that ran it would wait for
    /// all of it, outbound calls included.
    pub async fn tick(&self, now: i64, _scheduler: &SchedulerToken) {
        // one tick at a time across this server's isolates (RF5): one that finds another's lease
        // skips its turn, so two never refill the pools, book the journal or take a step of the
        // account policy side by side. A database without the leases table (schema apply has
        // not reached it) ticks unguarded, as before, and says so; any other failure to ask - a
        // rate limit, a 5xx, a blip - is not knowing whether another isolate holds the lease, and
        // ticking beside it is what the lease is for: the turn is skipped, the next one asks again
        // (X-DELTA-OPS-CMD-29).
        let holder = azlin_proto::lease::holder("token-tick");
        let lease = match azlin_proto::lease::take(
            &self.dbs.accounts,
            TICK_LEASE,
            &holder,
            TICK_LEASE_SECS,
        )
        .await
        {
            Ok(azlin_proto::lease::Taken::Ours(l)) => Some(l),
            Ok(azlin_proto::lease::Taken::Held { .. }) => return,
            Err(e) if e.is_schema_gap() => {
                log_err(&format!(
                        "tick: the leases table is not there ({e}); ticking unguarded until `azctl schema apply`"
                    ));
                None
            }
            Err(e) => {
                log_err(&format!(
                    "tick: the lease could not be asked ({e}); this turn is skipped"
                ));
                return;
            }
        };
        self.tick_held(now).await;
        if let Some(l) = lease {
            if let Err(e) = l.release(&self.dbs.accounts).await {
                log_err(&format!(
                    "tick: the lease was not given back ({e}); it ends by itself"
                ));
            }
        }
    }

    /// [`Service::tick`] under its lease.
    async fn tick_held(&self, now: i64) {
        let mut problems: Vec<Problem> = Vec::new();
        let mut fail = |what: String| problems.push(Problem::new(EVENT_TICK, what));
        let due: Vec<String> = {
            let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
            let due: Vec<String> = st
                .pending_approvals
                .iter()
                .filter(|(_, t)| **t <= now)
                .map(|(id, _)| id.clone())
                .collect();
            for id in &due {
                st.pending_approvals.remove(id);
            }
            due
        };
        for id in due {
            if let Err(e) = payments::approve(self, &id, now).await {
                // the code only: a checkout id next to an exact time is a payment's second (D37)
                fail(format!("a delayed approval failed: {}", error_code(&e)));
            }
        }
        if let Err(e) = drives::finish_pending_lockdowns(self, now).await {
            fail(format!("lockdowns: {}", error_code(&e)));
        }
        // banned drives whose grace is over (CONTRACT ban v1)
        if let Err(e) = ban::lock_bans(self, now).await {
            fail(format!("bans: {}", error_code(&e)));
        }
        // the drives their owners close (close.rs): the only way a drive that can be paid for is erased
        if let Err(e) = close::tick(self, UnixSecs::new(now)).await {
            fail(format!("closings: {}", error_code(&e)));
        }
        // unpaid drives past their grace: read-only on the server whatever their devices do (M22)
        if let Err(e) = drives::read_only_lapsed(self, now).await {
            fail(format!("read-only: {}", error_code(&e)));
        }
        // unpaid drives past their read-only time: locked, their files moved to offline storage
        // by the operator (the documented expiry under the account policy, which deletes
        // nothing)
        if let Err(e) = archive::lock_lapsed(self, now).await {
            fail(format!("expiry: {}", error_code(&e)));
        }
        // PRICES §26: the payment events into the journal, at most a tick behind; a run that
        // fails, or events that stay behind, reach the watcher (REVIEW28 T2-4)
        match self.tax_trust(now).await {
            Ok(trust) => {
                for what in tax::tick(&self.dbs.biz, &trust, now).await {
                    fail(what);
                }
            }
            Err(e) => fail(format!("the tax journal: {}", error_code(&e))),
        }
        // the money states that raise no page of their own (MONEY2-5); the rows a page counted are
        // noted as paged only once its event is written, below (MONEY3-8)
        let mut noted: Vec<azlin_proto::hrana::Stmt> = Vec::new();
        for page in payments::money_problems(self, azlin_proto::units::UnixSecs::new(now)).await {
            fail(page.what);
            noted.extend(page.noted);
        }
        // before the look: what an earlier token master proved is proven by the one in use
        if let Err(e) = claim_key::prove_again(self, azlin_proto::units::UnixSecs::new(now)).await {
            fail(format!("the waiting orders: {}", error_code(&e)));
        }
        if let Some(what) = claim_key::problem(self, azlin_proto::units::UnixSecs::new(now)).await {
            fail(what);
        }
        payments::purge_handoffs(self, now).await;
        // plans of ended orders that still run at their provider
        for what in ending::finish(self, UnixSecs::new(now)).await {
            fail(what);
        }
        blind::purge_issues(self, now).await;
        pool::ensure_pools(self, now).await;
        // its own events (node id 0, e.g. a pending recovery lockdown) after 30 days: no node's
        // compaction takes them (AZLINSEC17 F18)
        let sql = "delete from node_events where node_id = 0 and at < ?";
        if let Err(e) = self
            .dbs
            .ctl
            .execute(sql, args![now - EVENTS_KEPT_SECS.to_i64()])
            .await
        {
            fail(format!("events: {e}"));
        }
        // what only grows (RCONTROL17 RC12); each on its own, a table an older database lacks
        // fails alone
        // the restore drops read the stamps against the clock at the delete, not the tick's start (X-DELTA-OFFSITE5-6)
        let at = self.clock_after(azlin_proto::units::UnixSecs::new(now));
        let kept = retention_at(azlin_proto::units::UnixSecs::new(now), at);
        match self.dbs.execute_routed(&kept).await {
            Ok(results) => {
                for what in restore_report(&kept, &results) {
                    fail(what);
                }
            }
            // what only grows, swept: a table the database lacks has nothing to sweep, and the
            // statements around it ran (the schema gap itself is the tick's to say)
            Err(e) if e.is_schema_gap() => {}
            Err(e) => fail(format!("retention: {e}")),
        }
        // the requests that wait and do not verify under any master this server holds: a node token's rows with a
        // signature's length of garbage, which no statement can tell from a real one (X-DELTA-OFFSITE5-3)
        for what in
            drives::drop_unverified_restores(self, azlin_proto::units::UnixSecs::new(now)).await
        {
            fail(what);
        }
        // the restore latch (ARCH29 9.11, ARCH31-4R): the verified terminal report of every request becomes a signed row of
        // `restore_outcomes`, and the requests nobody reported on are said as a page (the only writer of the latch is this tick)
        match latch::tick(self, azlin_proto::units::UnixSecs::new(now)).await {
            Ok(found) => {
                if found.unreported > 0 {
                    problems.push(Problem::new(
                        EVENT_RESTORE_UNREPORTED,
                        latch::unreported_message(&found),
                    ));
                }
                if found.junk > latch::JUNK_TELL {
                    problems.push(Problem::new(
                        EVENT_TICK,
                        format!(
                            "restore_requests: {} rows of the newest window have the shape of a request and verify under no token master this server holds (a node token's rows, or a generation retired): rotate the node token that wrote them",
                            found.junk
                        ),
                    ));
                }
            }
            Err(e) => problems.push(Problem::new(EVENT_TICK, format!("restore latch: {e}"))),
        }
        // the price view, the capacity gate, the growth and fill alerts (capacity_status)
        problems.extend(tiers::report(self, now).await);
        problems.extend(self.upkeep(now).await);
        // the database at the schema this build expects, hourly
        problems.extend(self.schema_problems(now).await);
        // the nodes' certificates, one ACME step per order and tick
        problems.extend(renew::renew(self, now).await);
        // pending provider checkouts read back hourly: a lost webhook only delays a drive
        for p in providers::routes::reconcile(self, now).await {
            problems.push(Problem::new(EVENT_TICK, p));
        }
        // the credits, behind everything the drives need: they may wait for a payment provider
        for what in credits_tick::run(self, azlin_proto::units::UnixSecs::new(now)).await {
            problems.push(Problem::new(EVENT_TICK, what));
        }
        self.record_noted(&problems, &noted, azlin_proto::units::UnixSecs::new(now))
            .await;
        // the token server's own heartbeat: the watcher alerts when the upkeep stops and before
        // this server's Turso token ends
        let token_until = self
            .dbs
            .all()
            .iter()
            .filter_map(|h| h.token().as_deref().and_then(azlin_proto::hrana::jwt_exp))
            .min();
        let stmts = [
            azlin_proto::hrana::Stmt::new(schema_table("service_status"), vec![]),
            azlin_proto::watcher::service_stmt(
                azlin_proto::watcher::SERVICE_TOKEN_SERVER,
                now,
                token_until,
            ),
        ];
        if let Err(e) = self.dbs.ctl.execute_many(&stmts).await {
            log_err(&format!("service_status not written: {e}"));
        }
    }

    /// The in-memory rate limit (S1): whether a request of `scope` from `client`
    /// ([`limits::client_key`]) is past `max` in its window, counting it. Each scope and client
    /// has its own window.
    fn counted(&self, scope: &str, max: u32, client: &str, now: i64) -> bool {
        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        // windows that are over are forgotten, and at most RATE_MAP_MAX addresses are kept, the
        // least counted window dropped first, the oldest of those (RCONTROL17 RC10). Never the
        // oldest alone: that is the client being limited, and a flood of other addresses would
        // free it (TESTREVIEW27 limits_tests.rs:73).
        let window = limits::WINDOW_SECS.to_i64();
        st.rate.retain(|_, (start, _)| now - *start <= window);
        let key = format!("{scope}:{client}");
        if !st.rate.contains_key(&key) && st.rate.len() >= RATE_MAP_MAX {
            let oldest = st
                .rate
                .iter()
                .min_by_key(|(_, (start, count))| (*count, *start))
                .map(|(k, _)| k.clone());
            if let Some(k) = oldest {
                st.rate.remove(&k);
            }
        }
        let e = st.rate.entry(key).or_insert((now, 0));
        if now - e.0 > window {
            *e = (now, 0);
        }
        e.1 = e.1.saturating_add(1);
        e.1 > max
    }

    /// Whether a request of `scope` from `ip` is over its limit (M03): this server's memory first,
    /// then the limit across isolates ([`Service::limiter`]). A limiter that fails lets it
    /// through (said once per isolate): the memory still counted it. A development server does
    /// not limit loopback clients (the local stack's suites). Requests that name no address
    /// share one window ([`limits::NO_ADDRESS`]): they were never limited at all (TESTREVIEW27
    /// limits_tests.rs:73), and a host that lost the address is no reason to lift the limit.
    async fn limited(&self, scope: &str, class: limits::Class, ip: Option<&str>, now: i64) -> bool {
        let ip = ip.unwrap_or(limits::NO_ADDRESS);
        let dev = self.cfg.lock().unwrap_or_else(|p| p.into_inner()).dev;
        if dev && limits::is_loopback(ip) {
            return false;
        }
        let client = limits::client_key(ip);
        if self.counted(scope, class.per_window(), &client, now) {
            return true;
        }
        let Some(limiter) = &self.limiter else {
            return false;
        };
        match limiter.allow(class, &format!("{scope}:{client}")).await {
            Ok(allowed) => !allowed,
            Err(e) => {
                static SAID: std::sync::atomic::AtomicBool =
                    std::sync::atomic::AtomicBool::new(false);
                if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    log_err(&format!(
                        "the rate limit across isolates did not answer: {e}"
                    ));
                }
                false
            }
        }
    }

    /// The router (§10.1).
    pub async fn handle(&self, req: Request, now: i64) -> Response {
        let link = req.path.starts_with("/l/");
        let mut answer = self.routed(req, UnixSecs::new(now)).await;
        if link {
            links::let_read(&mut answer);
        }
        answer
    }

    /// The answer of the route of `req`.
    async fn routed(&self, req: Request, now: UnixSecs<WorkerClock>) -> Response {
        let now = now.get();
        // bounded before anything else (RCONTROL17 RC8)
        if req.body.len() > MAX_BODY_BYTES.to_usize() {
            let why = format!(
                "a request body is at most {MAX_BODY_BYTES} bytes",
                MAX_BODY_BYTES = MAX_BODY_BYTES.get()
            );
            return Response::error(413, "body_too_large", why);
        }
        if let Some(note) = hello_note(&req) {
            log_err(&note);
        }
        // An app below the minimum is told to update before anything is read or written.
        if let Some(old) = azlin_contract::client_too_old(req.header(azlin_contract::CLIENT_HEADER))
        {
            return client_too_old(&old);
        }
        let segs: Vec<&str> = req.path.trim_matches('/').split('/').collect();
        // every route that spends or grants, per client (M03)
        if let Some((scope, class)) = limits::of(&req.method, &segs) {
            if self
                .limited(scope, class, req.client_ip.as_deref(), now)
                .await
            {
                let r = limits::refused(scope);
                return if scope.starts_with("credits") {
                    credits::worded(r)
                } else {
                    r
                };
            }
        }
        let r: ApiResult = match (req.method.as_str(), segs.as_slice()) {
            ("GET", ["v1", "tiers"]) => tiers::answer(self, &req, now).await,
            ("GET", ["v1", "operator"]) => {
                tiers::operator_card(self, azlin_proto::units::UnixSecs::new(now)).await
            }
            ("GET", ["health"]) | ("GET", ["v1", "health"]) => {
                Ok(Response::text(200, "ok\n", "text/plain"))
            }
            ("POST", ["v1", "drives"]) => drives::create_dev(self, &req, now).await,
            ("POST", ["v1", "recovery", "challenge"]) => recovery::challenge(self, now),
            ("POST", ["v1", "recovery", "lookup"]) => recovery::lookup(self, &req, now).await,
            (_, ["v1", "credits", ..]) => {
                Ok(credits::handle(self, &req, azlin_proto::units::UnixSecs::new(now)).await)
            }
            ("POST", ["v1", "checkout"]) => payments::create_checkout(self, &req, now).await,
            // before `checkout/{id}`: the offers of the provider adapters
            ("GET", ["v1", "checkout", "options"]) => {
                providers::routes::options(self, &req, now).await
            }
            ("GET", ["v1", "checkout", id]) => payments::get_checkout(self, id, now).await,
            ("POST", ["v1", "checkout", id, "pay"]) => payments::pay(self, id, &req, now).await,
            ("POST", ["v1", "checkout", id, "surface"]) => {
                providers::routes::surface(self, id, &req, now).await
            }
            ("POST", ["v1", "checkout", id, "abandon"]) => {
                providers::routes::abandon(self, id, &req, now).await
            }
            ("POST", ["v1", "checkout", id, "cancel"]) => {
                providers::routes::cancel(self, id, &req, now).await
            }
            ("POST", ["v1", "checkout", id, "action"]) => {
                providers::routes::action(self, id, &req, azlin_proto::units::UnixSecs::new(now))
                    .await
            }
            ("GET", ["v1", "pay", id]) => Ok(payments::pay_page(self.config().dev, id)),
            ("GET", ["return", page]) => Ok(providers::routes::return_page(page)),
            // the pay site's pages (pay.azlin.io, this server's second origin)
            ("GET", ["fields", "stripe", "v1"]) => {
                let stripe = self.providers.get("stripe");
                let account = stripe.and_then(|p| p.keys.public.as_deref());
                Ok(providers::routes::stripe_fields_page(account))
            }
            ("GET", ["fields", "stripe", "v1.js"]) => Ok(providers::routes::stripe_fields_script()),
            ("GET", ["_bridge", _]) => Ok(providers::routes::bridge_answer()),
            // the dev provider's route, then one per provider adapter
            ("POST", ["v1", "webhook", "provider"]) => payments::webhook(self, &req, now).await,
            ("POST", ["v1", "webhook", provider]) => {
                providers::routes::webhook(self, provider, &req, now).await
            }
            ("POST", ["v1", "tokens", "issue"]) => blind::issue(self, &req, now).await,
            ("GET", ["v1", "tokens", "keys"]) => blind::keys(self, now).await,
            ("POST", ["v1", "vouchers", "redeem"]) => {
                payments::redeem_voucher(self, &req, now).await
            }
            ("POST", ["v1", "drives", id, "credentials"]) => {
                drives::refresh(self, id, &req, now).await
            }
            ("GET", ["v1", "drives", id]) => drives::info(self, id, &req, now).await,
            ("POST", ["v1", "drives", id, "claim"]) => drives::claim(self, id, &req, now).await,
            ("POST", ["v1", "drives", id, "members"]) => {
                drives::add_member(self, id, &req, now).await
            }
            ("DELETE", ["v1", "drives", id, "members", member]) => {
                drives::remove_member(self, id, member, &req, now).await
            }
            ("POST", ["v1", "drives", id, "keys"]) => drives::create_key(self, id, &req, now).await,
            ("GET", ["v1", "drives", id, "keys"]) => {
                drives::list_keys(self, id, &req, azlin_proto::units::UnixSecs::new(now)).await
            }
            ("DELETE", ["v1", "drives", id, "keys", key]) => {
                drives::revoke_key(self, id, key, &req, now).await
            }
            ("POST", ["v1", "drives", id, "lockdown"]) => {
                drives::lockdown(self, id, &req, now).await
            }
            ("POST", ["v1", "drives", id, "close"]) => {
                close::close(self, id, &req, UnixSecs::new(now)).await
            }
            ("POST", ["v1", "drives", id, "close", "cancel"]) => {
                close::cancel(self, id, &req, UnixSecs::new(now)).await
            }
            ("GET", ["v1", "closings", receipt]) => {
                close::look(self, receipt, UnixSecs::new(now)).await
            }
            ("POST", ["v1", "drives", id, "lockdown", "cancel"]) => {
                drives::lockdown_cancel(self, id, &req, now).await
            }
            ("POST", ["v1", "drives", id, "links"]) => {
                links::create(self, id, &req, UnixSecs::new(now)).await
            }
            // whoever has a link, from the page of any host
            ("GET", ["l", ticket]) => links::open(self, ticket, UnixSecs::new(now)).await,
            ("POST", ["l", ticket, "objects"]) => {
                links::objects(self, ticket, &req, UnixSecs::new(now)).await
            }
            ("POST", ["v1", "drives", id, "shares"]) => shares::create(self, id, &req, now).await,
            ("GET", ["v1", "drives", id, "shares"]) => shares::list(self, id, &req, now).await,
            ("POST", ["v1", "drives", id, "shares", sid, "accept"]) => {
                shares::accept(self, id, sid, &req, now).await
            }
            ("POST", ["v1", "drives", id, "shares", sid, "credentials"]) => {
                shares::credentials(self, id, sid, &req, now).await
            }
            ("DELETE", ["v1", "drives", id, "shares", sid]) => {
                shares::end(self, id, sid, &req, now).await
            }
            ("POST", ["v1", "drives", id, "restore"]) => drives::restore(self, id, &req, now).await,
            ("GET", ["v1", "drives", id, "restore", rid]) => {
                drives::restore_status(self, id, rid, &req, now).await
            }
            ("POST", ["v1", "drives", id, "read_only"]) => {
                drives::set_read_only(self, id, &req, UnixSecs::new(now)).await
            }
            ("POST", ["v1", "drives", id, "ban"]) => ban::dev_ban(self, id, &req, now).await,
            ("POST", ["v1", "drives", id, "unban"]) => ban::dev_unban(self, id, &req, now).await,
            ("POST", ["v1", "drives", id, "redeem"]) => blind::redeem(self, id, &req, now).await,
            ("POST", ["v1", "drives", id, "archive", "challenge"]) => {
                archive::challenge(self, id, &req, now).await
            }
            ("POST", ["v1", "drives", id, "archive", "proof"]) => {
                archive::proof(self, id, &req, now).await
            }
            ("POST", ["v1", "drives", id, "device_keys"]) => {
                archive::register_device_key(self, id, &req, now).await
            }
            ("POST", ["v1", "drives", id, "recovery"]) => {
                recovery::set_only(self, id, &req, now).await
            }
            ("GET", ["v1", "drives", id, "recovery_keys"]) => {
                recovery::list(self, id, &req, now).await
            }
            ("POST", ["v1", "drives", id, "recovery_keys"]) => {
                recovery::add(self, id, &req, now).await
            }
            ("DELETE", ["v1", "drives", id, "recovery_keys", key]) => {
                recovery::remove(self, id, key, &req, now).await
            }
            ("POST", ["v1", "drives", id, "diagnostics"]) => {
                drives::diagnostics(self, id, &req, now).await
            }
            ("POST", ["v1", "dev", "fail-next-debit"]) if self.config().dev => {
                let on = req
                    .json()
                    .get("on")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                self.state
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .fail_next_debit = on;
                Ok(Response::json(200, json!({"fail_next_debit": on})))
            }
            // `{"event": "<provider event type>"}` arms the fault (the event's next delivery fails
            // before its effect); `{}` reads it: what failed, and what its retry became
            ("POST", ["v1", "dev", "fail-next-webhook-apply"]) if self.config().dev => {
                let event = req
                    .json()
                    .get("event")
                    .and_then(|v| v.as_str())
                    .filter(|e| !e.is_empty() && e.len() <= 80)
                    .map(String::from);
                let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
                if event.is_some() {
                    st.webhook_fault = WebhookFault {
                        armed: event,
                        ..WebhookFault::default()
                    };
                }
                Ok(Response::json(200, st.webhook_fault.json()))
            }
            // the last provider events, each with its type, the checkout reference it named and
            // what became of it (applied, duplicate, ignored, failed)
            ("GET", ["v1", "dev", "webhooks"]) if self.config().dev => {
                let st = self.state.lock().unwrap_or_else(|p| p.into_inner());
                let journal: Vec<Value> = st.webhook_journal.iter().cloned().collect();
                Ok(Response::json(200, json!({ "journal": journal })))
            }
            // the hourly reconcile now, whenever it last ran: a payment whose webhooks were all
            // lost is found by reading its provider (the end-to-end check of the reconcile)
            ("POST", ["v1", "dev", "reconcile"]) if self.config().dev => {
                self.state
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .last_reconcile = 0;
                let problems = providers::routes::reconcile(self, now).await;
                Ok(Response::json(200, json!({ "problems": problems })))
            }
            // A development server's scheduler on demand (the local stack, the tests).
            ("POST", ["v1", "dev", "tick"]) if self.config().dev => {
                self.tick(now, &SchedulerToken::scheduler()).await;
                Ok(Response::json(200, json!({"ok": true})))
            }
            _ => Err(Response::error(
                404,
                "not_found",
                format!("no route for {} {}", req.method, req.path),
            )),
        };
        match r {
            Ok(r) => r,
            Err(e) => e,
        }
    }
}

/// `426 client_too_old`: the contract to speak and, when its app has one, the version to reach.
fn client_too_old(old: &azlin_contract::ClientTooOld) -> Response {
    let mut body = serde_json::to_value(old).unwrap_or_else(|_| json!({}));
    body["error"] = json!(azlin_contract::AzlinError::ClientTooOld.as_str());
    body["message"] = json!(format!(
        "this app is too old for this service: update it (contract {} at least)",
        old.min_contract
    ));
    Response::json(426, body)
}

/// What the log says about a request's hello: one of another contract, or one that does not
/// read. Nothing for a request without one (webhooks and pages are no apps) or with this
/// contract's. Only what the client said it is, cut short and without control characters;
/// never its address.
pub fn hello_note(req: &Request) -> Option<String> {
    let raw = req.header(azlin_contract::CLIENT_HEADER)?;
    let shown: String = raw.chars().filter(|c| !c.is_control()).take(80).collect();
    match azlin_contract::ClientHello::parse(raw) {
        Ok(hello) if hello.contract == azlin_contract::CONTRACT_VERSION => None,
        Ok(hello) => Some(format!(
            "client {shown:?} speaks contract {}, this server {}",
            hello.contract,
            azlin_contract::CONTRACT_VERSION
        )),
        Err(_) => Some(format!("client hello {shown:?} is unreadable")),
    }
}

pub fn log_err(msg: &str) {
    let msg = scrubbed(msg);
    if let Some(sink) = LOG_SINK.get() {
        sink(&msg);
        return;
    }
    #[cfg(not(target_family = "wasm"))]
    eprintln!("token: {msg}");
    #[cfg(target_family = "wasm")]
    let _ = msg;
}

/// `msg` through the log scrubber (ARCH27 RF10): the token server's log leaves the machine (the
/// Worker's console), so no secret, no object key, no e-mail address and no customer address
/// reaches it. A customer address becomes a tag keyed for this process (isolate), so one
/// client's lines still belong together.
fn scrubbed(msg: &str) -> String {
    static TAG_KEY: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
    let key = TAG_KEY.get_or_init(|| {
        let mut k = [0u8; 32];
        azlin_proto::random_bytes(&mut k);
        k
    });
    let tag = |bytes: &[u8]| {
        let h = blake3::keyed_hash(key, bytes);
        azlin_proto::hex(h.as_bytes().get(..3).unwrap_or_default())
    };
    azlin_proto::scrub::scrub(msg, &|_| false, &tag)
}

/// A row that does not read as the code needs it - a column missing, null where the schema says
/// not null, or of another kind: the schema and the code disagree, or a writer put something
/// there. 500, logged; never a default that a decision then takes for a fact (REVIEW28
/// X-AR3-N7, ARCH28 RF14 step 6).
pub fn row_err(e: azlin_proto::hrana::ColumnError) -> Response {
    log_err(&format!("db: a row does not read: {e}"));
    Response::error(
        500,
        "internal",
        "a record of the account database does not read",
    )
}

pub fn db_err(e: azlin_proto::hrana::HranaError) -> Response {
    // the client hears the same either way (it tries again with its idempotency key); the log
    // says which (K6): a write that may have landed is no refusal
    if azlin_proto::outcome::MayHaveApplied::may_have_applied(&e) {
        log_err(&format!(
            "db: {e} (the outcome is unknown: it may have been written)"
        ));
    } else {
        log_err(&format!("db: {e}"));
    }
    Response::error(
        503,
        "unavailable",
        "the account database is not reachable; try again",
    )
}

/// The answer for a best-effort read that failed (a `Read::Failed` of `optional_table`): 503,
/// logged. The client tries again; the log says why.
pub fn read_err(why: &str) -> Response {
    log_err(&format!("db: {why}"));
    Response::error(
        503,
        "unavailable",
        "the account database is not reachable; try again",
    )
}

/// The lease of the token server's tick ([`Service::tick`]).
const TICK_LEASE: &str = "token-tick";
/// How long a tick's lease lasts: longer than a tick, so a crashed isolate's ends by itself.
const TICK_LEASE_SECS: i64 = 10 * 60;

/// A transaction's error as an answer (RF5): a check that did not hold wrote nothing, and the
/// request may be sent again; the database's own error is [`db_err`]'s.
pub fn tx_err(e: azlin_proto::hrana::TxError) -> Response {
    match e {
        azlin_proto::hrana::TxError::Refused(why) => {
            log_err(&format!("db: refused: {why}"));
            Response::error(503, "try_again", "changed meanwhile; try the request again")
        }
        azlin_proto::hrana::TxError::Failed(e) => db_err(e),
    }
}

/// The drive token format: `dt_<family>.<generation>.<random>`; only `blake3(token)` is stored.
pub fn token_hash(token: &str) -> String {
    blake3::hash(token.as_bytes()).to_hex().to_string()
}

#[cfg(test)]
#[path = "tests/recovery_tests.rs"]
mod recovery_tests;

#[cfg(test)]
#[path = "tests/claim_tests.rs"]
mod claim_tests;

#[cfg(test)]
#[path = "tests/grant_tests.rs"]
mod grant_tests;

#[cfg(test)]
#[path = "tests/hello_tests.rs"]
mod hello_tests;
#[cfg(test)]
#[path = "tests/secret_tests.rs"]
mod secret_tests;

#[cfg(all(test, unix))]
#[path = "tests/state_file_tests.rs"]
mod state_file_tests;

#[cfg(test)]
#[path = "tests/body_cap_tests.rs"]
mod body_cap_tests;

#[cfg(test)]
#[path = "tests/scripted_faults_tests.rs"]
mod scripted_faults_tests;

#[cfg(test)]
#[path = "tests/control_tests.rs"]
mod control_tests;

#[cfg(test)]
#[path = "tests/member_tests.rs"]
mod member_tests;

#[cfg(test)]
#[path = "tests/renew_tests.rs"]
mod renew_tests;
#[cfg(test)]
#[path = "tests/schema_tests.rs"]
mod schema_tests;

#[cfg(test)]
#[path = "tests/price_tests.rs"]
pub(crate) mod price_tests;

#[cfg(test)]
#[path = "tests/provider_tests.rs"]
mod provider_tests;

#[cfg(test)]
#[path = "tests/policy_tests.rs"]
mod policy_tests;

#[cfg(test)]
#[path = "tests/sqlite_db.rs"]
pub(crate) mod sqlite_db;

#[cfg(test)]
#[path = "tests/guards_sqlite_tests.rs"]
pub(crate) mod guards_sqlite_tests;

#[cfg(test)]
#[path = "tests/races_sqlite_tests.rs"]
pub(crate) mod races_sqlite_tests;

#[cfg(test)]
#[path = "tests/key_rights_tests.rs"]
mod key_rights_tests;

#[cfg(test)]
#[path = "tests/repeats_sqlite_tests.rs"]
mod repeats_sqlite_tests;

#[cfg(test)]
#[path = "tests/claim_key_tests.rs"]
mod claim_key_tests;

#[cfg(test)]
#[path = "tests/money_seal_tests.rs"]
mod money_seal_tests;

#[cfg(test)]
#[path = "tests/app_purchase_tests.rs"]
mod app_purchase_tests;

#[cfg(test)]
#[path = "tests/credits_world.rs"]
pub(crate) mod credits_world;

#[cfg(test)]
#[path = "tests/credits_list_tests.rs"]
mod credits_list_tests;

#[cfg(test)]
#[path = "tests/credits_races_tests.rs"]
mod credits_races_tests;

#[cfg(test)]
#[path = "tests/credits_cuts_tests.rs"]
mod credits_cuts_tests;

#[cfg(test)]
#[path = "tests/credits_refund_tests.rs"]
mod credits_refund_tests;

#[cfg(test)]
#[path = "tests/credits_check_tests.rs"]
mod credits_check_tests;

#[cfg(test)]
#[path = "tests/credits_azci_tests.rs"]
mod credits_azci_tests;

// azci's own credits client, from the sibling azul checkout, compiled as it is there: it names four
// modules of its crate's root, which `credits_azci_tests` stands in for.
#[cfg(test)]
use credits_azci_tests::{agent, clock, follow, https};
#[cfg(test)]
#[allow(unexpected_cfgs, dead_code)]
#[rustfmt::skip] // azul's file, in azul's style
#[path = "../../../../libs/azci/src/credits.rs"]
mod azci_credits;

#[cfg(test)]
#[path = "tests/cuts.rs"]
pub(crate) mod cuts;

#[cfg(test)]
#[path = "tests/rf23_tests.rs"]
mod rf23_tests;

#[cfg(test)]
#[path = "tests/point_reads_tests.rs"]
mod point_reads_tests;
#[cfg(test)]
#[path = "tests/pool_gate_tests.rs"]
mod pool_gate_tests;
#[cfg(test)]
#[path = "tests/seam_tests.rs"]
mod seam_tests;
#[cfg(test)]
#[path = "tests/stores_tests.rs"]
mod stores_tests;
#[cfg(test)]
#[path = "tests/tables_of_differential_tests.rs"]
mod tables_of_differential_tests;

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::Pin;

    use super::*;

    fn m(gen: u32, fill: u8) -> MasterKey {
        MasterKey::new(gen, [fill; 32])
    }

    type Reply<'a> = Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>>;

    /// A database that answers nothing: a handler that reaches it answers 503.
    pub(crate) struct NoDb;

    impl HttpPost for NoDb {
        fn post_json<'a>(&'a self, _: &'a str, _: Option<&'a str>, _: Vec<u8>) -> Reply<'a> {
            Box::pin(async { Err("no database in this test".to_string()) })
        }
    }

    /// RSA for the tests (RustCrypto's, PKCS#1 v1.5), which must give the openssl-made vectors of
    /// iso/fixtures/rsa: the hosts' own (aws-lc, WebCrypto) are checked against the same.
    pub(crate) struct TestRsa;

    impl crate::providers::Rsa for TestRsa {
        fn sign_sha256<'a>(
            &'a self,
            pkcs8_der: &'a [u8],
            msg: &'a [u8],
        ) -> azlin_proto::acme::BoxFut<'a, Result<Vec<u8>, String>> {
            use rsa::pkcs8::DecodePrivateKey;
            use rsa::signature::{SignatureEncoding, Signer};
            Box::pin(async move {
                let key = rsa::PrivateKey::from_pkcs8_der(pkcs8_der).map_err(|e| e.to_string())?;
                let sig = rsa::pkcs1v15::SigningKey::<sha2::Sha256>::new(key)
                    .try_sign(msg)
                    .map_err(|e| e.to_string())?;
                Ok(sig.to_vec())
            })
        }

        fn verify_sha1<'a>(
            &'a self,
            spki_der: &'a [u8],
            msg: &'a [u8],
            sig: &'a [u8],
        ) -> azlin_proto::acme::BoxFut<'a, Result<bool, String>> {
            use rsa::pkcs8::DecodePublicKey;
            use rsa::signature::Verifier;
            Box::pin(async move {
                let key =
                    rsa::PublicKey::from_public_key_der(spki_der).map_err(|e| e.to_string())?;
                let Ok(sig) = rsa::pkcs1v15::Signature::try_from(sig) else {
                    return Ok(false);
                };
                Ok(rsa::pkcs1v15::VerifyingKey::<sha1::Sha1>::new(key)
                    .verify(msg, &sig)
                    .is_ok())
            })
        }
    }

    /// The fixtures of iso/fixtures/rsa.
    pub(crate) mod rsa_vectors {
        pub const NOTIFY_KEY: &[u8] = include_bytes!("../../../fixtures/rsa/notify-test-key.der");
        pub const NOTIFY_PUB: &[u8] = include_bytes!("../../../fixtures/rsa/notify-test-pub.der");
        pub const NOTIFY_MESSAGE: &str = include_str!("../../../fixtures/rsa/notify-message.txt");
        pub const NOTIFY_SIGNATURE: &str =
            include_str!("../../../fixtures/rsa/notify-signature-sha1.b64");
        pub const JWS_KEY: &[u8] = include_bytes!("../../../fixtures/rsa/jws-test-key.der");
        pub const JWS_INPUT: &str = include_str!("../../../fixtures/rsa/jws-signing-input.txt");
        pub const JWS_SIGNATURE: &str =
            include_str!("../../../fixtures/rsa/jws-signature-sha256.b64");
        /// The SHA-1 of the notify key's SPKI, as a provider names a key in its headers.
        pub const NOTIFY_FINGERPRINT: &str = "878B319E3647D8F706A4B992D71D3A054A411B58";

        /// `msg` signed with SHA-1 under the notify key: the notification a provider would send.
        pub fn sign_notification(msg: &[u8]) -> String {
            use rsa::pkcs8::DecodePrivateKey;
            use rsa::signature::{SignatureEncoding, Signer};
            let key = rsa::PrivateKey::from_pkcs8_der(NOTIFY_KEY).unwrap();
            azlin_proto::b64(
                &rsa::pkcs1v15::SigningKey::<sha1::Sha1>::new(key)
                    .sign(msg)
                    .to_vec(),
            )
        }
    }

    #[test]
    fn the_tests_rsa_gives_the_vectors_openssl_made() {
        use crate::providers::Rsa;
        let sig =
            ready(TestRsa.sign_sha256(rsa_vectors::JWS_KEY, rsa_vectors::JWS_INPUT.as_bytes()))
                .unwrap();
        assert_eq!(azlin_proto::b64(&sig), rsa_vectors::JWS_SIGNATURE.trim());
        let given = azlin_proto::b64_decode(rsa_vectors::NOTIFY_SIGNATURE.trim()).unwrap();
        assert_eq!(
            ready(TestRsa.verify_sha1(
                rsa_vectors::NOTIFY_PUB,
                rsa_vectors::NOTIFY_MESSAGE.as_bytes(),
                &given
            )),
            Ok(true)
        );
        assert_eq!(
            ready(TestRsa.verify_sha1(rsa_vectors::NOTIFY_PUB, b"another body", &given)),
            Ok(false)
        );
        assert_eq!(
            rsa_vectors::sign_notification(rsa_vectors::NOTIFY_MESSAGE.as_bytes()),
            rsa_vectors::NOTIFY_SIGNATURE.trim()
        );
    }

    /// Runs a future that never waits (every database answer is immediate here).
    pub(crate) fn ready<F: Future>(f: F) -> F::Output {
        let mut f = std::pin::pin!(f);
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        match f.as_mut().poll(&mut cx) {
            std::task::Poll::Ready(v) => v,
            std::task::Poll::Pending => panic!("the future waited"),
        }
    }

    /// Every line [`log_err`] writes from now on, for a test that checks what never reaches a log
    /// (the sink is the process's: other tests' lines land here too).
    pub(crate) fn captured_logs() -> &'static std::sync::Mutex<Vec<String>> {
        static LINES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
        fn keep(line: &str) {
            LINES
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .push(line.to_string());
        }
        set_log_sink(keep);
        &LINES
    }

    /// One row of a [`Scripted`] answer: `(column, value)`.
    pub(crate) type Row = Vec<(&'static str, Value)>;

    /// A database that answers from a script: a statement whose SQL contains a needle gets that
    /// needle's rows (the first that matches); every other statement succeeds, touching one row.
    /// Every statement it was sent is noted in `seen`, and with its arguments in `sent`; the
    /// ones that took effect (each one outside a transaction, a transaction's when it commits)
    /// in `applied`. [`Scripted::fail_at`] and [`Scripted::fail_with`] make a chosen statement
    /// fail.
    #[derive(Default)]
    pub(crate) struct Scripted {
        pub answers: Vec<(&'static str, Vec<Row>)>,
        pub seen: std::sync::Arc<Mutex<Vec<String>>>,
        /// Every statement as sent: `{"sql", "args": [{"type", "value"}]}`.
        pub sent: std::sync::Arc<Mutex<Vec<Value>>>,
        pub applied: std::sync::Arc<Mutex<Vec<String>>>,
        faults: Mutex<Vec<FailAt>>,
        /// The next statement containing the needle is refused with the message (a
        /// constraint's own words), once. The race tests that queued them run on the SQLite
        /// stand-in now (`tests/races_sqlite_tests.rs`), where the constraint itself refuses.
        refusals: Mutex<Vec<(&'static str, String)>>,
        /// The needle's statements get no rows the first `n` times, then the rows (another
        /// writer's row appears between two reads).
        later: Mutex<Vec<(&'static str, usize, Vec<Row>)>>,
    }

    /// How a scripted statement fails.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum Fail {
        /// The database refuses the statement: an error result, nothing of it written (in a
        /// transaction nothing of the transaction).
        Stmt,
        /// The request never reaches the database: a transport error, nothing of it written.
        Transport,
        /// The request is written whole, then its answer is lost: a transport error.
        LostAnswer,
    }

    /// The `nth` statement (from 1, 0 = every one) whose SQL matches `needle` fails as `how`.
    struct FailAt {
        needle: &'static str,
        anywhere: bool,
        nth: usize,
        how: Fail,
        matched: usize,
    }

    impl FailAt {
        /// Whether `sql` is one of the statements this fault counts: its start is the needle,
        /// or (`anywhere`) it contains it.
        fn counts(&self, sql: &str) -> bool {
            if self.anywhere {
                sql.contains(self.needle)
            } else {
                sql.trim_start().starts_with(self.needle)
            }
        }
    }

    /// What a test reads back from a [`Scripted`] database it handed to a server.
    #[derive(Clone)]
    pub(crate) struct Probe {
        seen: std::sync::Arc<Mutex<Vec<String>>>,
        sent: std::sync::Arc<Mutex<Vec<Value>>>,
        applied: std::sync::Arc<Mutex<Vec<String>>>,
    }

    impl Probe {
        pub(crate) fn seen(&self) -> Vec<String> {
            self.seen.lock().unwrap().clone()
        }
        pub(crate) fn sent(&self) -> Vec<Value> {
            self.sent.lock().unwrap().clone()
        }
        pub(crate) fn applied(&self) -> Vec<String> {
            self.applied.lock().unwrap().clone()
        }
    }

    fn typed(v: &Value) -> Value {
        match v {
            Value::Null => json!({"type": "null"}),
            Value::Number(n) => json!({"type": "integer", "value": n.to_string()}),
            Value::String(t) => json!({"type": "text", "value": t}),
            other => json!({"type": "text", "value": other.to_string()}),
        }
    }

    /// A transaction's own steps (transaction() wraps the statements in them).
    fn control_step(sql: &str) -> bool {
        sql == azlin_proto::hrana::BEGIN || matches!(sql, "COMMIT" | "ROLLBACK")
    }

    impl Scripted {
        pub(crate) fn new(answers: Vec<(&'static str, Vec<Row>)>) -> Scripted {
            Scripted {
                answers,
                ..Scripted::default()
            }
        }

        /// The `nth` statement (from 1) starting with `prefix` is refused ([`Fail::Stmt`]).
        pub(crate) fn fail_at(self, prefix: &'static str, nth: usize) -> Scripted {
            self.fail_with(prefix, nth, Fail::Stmt)
        }

        /// The `nth` statement (from 1) starting with `prefix` fails as `how`.
        pub(crate) fn fail_with(self, prefix: &'static str, nth: usize, how: Fail) -> Scripted {
            let fault = FailAt {
                needle: prefix,
                anywhere: false,
                nth,
                how,
                matched: 0,
            };
            self.faults.lock().unwrap().push(fault);
            self
        }

        /// Whether `sql` is refused (a refusal queued in `refusals`), without taking it.
        fn peek_refusal(&self, sql: &str) -> bool {
            self.refusals
                .lock()
                .unwrap()
                .iter()
                .any(|(n, _)| sql.contains(n))
        }

        /// The message `sql` is refused with (a refusal queued in `refusals`), taken once.
        fn refusal(&self, sql: &str) -> Option<String> {
            let mut list = self.refusals.lock().unwrap();
            let at = list.iter().position(|(n, _)| sql.contains(n))?;
            Some(list.remove(at).1)
        }

        /// Every statement containing `needle` is refused ([`Fail::Stmt`]).
        pub(crate) fn fail_containing(self, needle: &'static str) -> Scripted {
            let fault = FailAt {
                needle,
                anywhere: true,
                nth: 0,
                how: Fail::Stmt,
                matched: 0,
            };
            self.faults.lock().unwrap().push(fault);
            self
        }

        /// The handles to what it was sent and what it wrote.
        pub(crate) fn probe(&self) -> Probe {
            Probe {
                seen: self.seen.clone(),
                sent: self.sent.clone(),
                applied: self.applied.clone(),
            }
        }

        /// How `sql` fails, if a fault takes it (each fault counts the statements it matches).
        fn fault_of(&self, sql: &str) -> Option<Fail> {
            if control_step(sql) {
                return None;
            }
            let mut faults = self.faults.lock().unwrap();
            let mut hit = None;
            for f in faults.iter_mut().filter(|f| f.counts(sql)) {
                f.matched += 1;
                if (f.nth == 0 || f.matched == f.nth) && hit.is_none() {
                    hit = Some(f.how);
                }
            }
            hit
        }

        /// Notes a statement as sent, whether it then runs or is refused.
        fn record(&self, stmt: &Value) {
            let sql = stmt["sql"].as_str().unwrap_or("");
            self.seen.lock().unwrap().push(sql.to_string());
            self.sent.lock().unwrap().push(stmt.clone());
        }

        fn result(&self, stmt: &Value) -> Value {
            self.record(stmt);
            let sql = stmt["sql"].as_str().unwrap_or("");
            let later = {
                let mut later = self.later.lock().unwrap();
                match later.iter_mut().find(|(n, _, _)| sql.contains(n)) {
                    Some((_, after, _)) if *after > 0 => {
                        *after -= 1;
                        return json!({"cols": [], "rows": [], "affected_row_count": 1});
                    }
                    Some((_, _, rows)) => Some(rows.clone()),
                    None => None,
                }
            };
            let found = later.as_ref().or_else(|| {
                self.answers
                    .iter()
                    .find(|(needle, _)| sql.contains(needle))
                    .map(|(_, rows)| rows)
            });
            let Some(rows) = found else {
                return json!({"cols": [], "rows": [], "affected_row_count": 1});
            };
            let cols: Vec<Value> = match rows.first() {
                Some(r) => r.iter().map(|(c, _)| json!({ "name": c })).collect(),
                None => vec![],
            };
            let rows: Vec<Value> = rows
                .iter()
                .map(|r| Value::Array(r.iter().map(|(_, v)| typed(v)).collect()))
                .collect();
            json!({"cols": cols, "rows": rows, "affected_row_count": 0})
        }

        /// Whether a transaction's check (`hrana::Check`) holds against the script: a
        /// compare-and-set's against the rows the write before it changed (`changed`: 1 for a
        /// statement the script does not answer, 0 for one it answers); an existence check
        /// against the rows its query is answered with - a query the script does not answer finds
        /// what it looks for.
        fn check_holds(&self, stmt: &Value, changed: u64) -> bool {
            let sql = stmt["sql"].as_str().unwrap_or("");
            if sql.contains("changes() = ?") {
                let want = stmt["args"][0]["value"]
                    .as_str()
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(1);
                return changed == want;
            }
            if sql.contains("changes() > 0") {
                return changed > 0;
            }
            let found = self.answers.iter().find(|(needle, _)| sql.contains(needle));
            let Some((_, rows)) = found else {
                return true;
            };
            // `exists (...) then '0'`: the query must find a row; `then 'tx check failed'`: none
            if sql.contains("then '0'") {
                !rows.is_empty()
            } else {
                rows.is_empty()
            }
        }

        /// One batch (a transaction: BEGIN, the statements, COMMIT, ROLLBACK): its result, what
        /// it wrote, and a transport fault one of its statements met.
        fn batch(&self, steps: &[Value]) -> (Value, Vec<String>, Option<Fail>) {
            let n = steps.len();
            let mut out = vec![Value::Null; n];
            let mut errors = vec![Value::Null; n];
            let mut wrote = Vec::new();
            let mut transport = None;
            let mut refused = false;
            // the rows the last write changed: what a compare-and-set's check reads
            let mut changed = 0;
            for (i, step) in steps.iter().enumerate() {
                let sql = step["stmt"]["sql"].as_str().unwrap_or("");
                if refused && sql != "ROLLBACK" {
                    continue;
                }
                // a transaction's check (hrana::Check): it fails as Turso fails it, rolling the
                // transaction back
                if sql.contains(" as tx_check") {
                    out[i] = self.result(&step["stmt"]);
                    if !self.check_holds(&step["stmt"], changed) {
                        out[i] = Value::Null;
                        // the text sqld sends (its statement error, "SQLite error: " and the engine's
                        // own words), written here and not taken from `hrana`'s GUARD_FAILED: this
                        // turns red when that stops being a part of what the engine says (P1-3)
                        errors[i] = json!({"message": "SQLite error: malformed JSON"});
                        refused = true;
                    }
                    continue;
                }
                match self.fault_of(sql) {
                    Some(Fail::Stmt) => {
                        self.record(&step["stmt"]);
                        errors[i] = json!({"message": "scripted failure"});
                        refused = true;
                        continue;
                    }
                    _ if !control_step(sql) && self.peek_refusal(sql) => {
                        self.record(&step["stmt"]);
                        let message = self.refusal(sql).unwrap_or_default();
                        errors[i] = json!({ "message": message });
                        refused = true;
                        continue;
                    }
                    Some(other) => transport = transport.or(Some(other)),
                    None => {}
                }
                out[i] = self.result(&step["stmt"]);
                if !control_step(sql) {
                    wrote.push(sql.to_string());
                    changed = out[i]["affected_row_count"].as_u64().unwrap_or(0);
                }
            }
            if refused {
                wrote.clear();
            } else if n > 0 {
                // the ROLLBACK after a COMMIT that succeeded does not run
                out[n - 1] = Value::Null;
            }
            (
                json!({"step_results": out, "step_errors": errors}),
                wrote,
                transport,
            )
        }
    }

    impl HttpPost for Scripted {
        fn post_json<'a>(&'a self, _: &'a str, _: Option<&'a str>, body: Vec<u8>) -> Reply<'a> {
            let v: Value = serde_json::from_slice(&body).unwrap_or_default();
            let mut results = Vec::new();
            let mut wrote = Vec::new();
            let mut transport = None;
            for r in v["requests"].as_array().cloned().unwrap_or_default() {
                let response = match r["type"].as_str() {
                    Some("execute") => {
                        let sql = r["stmt"]["sql"].as_str().unwrap_or("").to_string();
                        match self.fault_of(&sql) {
                            Some(Fail::Stmt) => {
                                self.record(&r["stmt"]);
                                let error = json!({"message": "scripted failure"});
                                results.push(json!({"type": "error", "error": error}));
                                continue;
                            }
                            _ if self.peek_refusal(&sql) => {
                                self.record(&r["stmt"]);
                                let message = self.refusal(&sql).unwrap_or_default();
                                let error = json!({ "message": message });
                                results.push(json!({"type": "error", "error": error}));
                                continue;
                            }
                            Some(other) => transport = transport.or(Some(other)),
                            None => {}
                        }
                        let result = self.result(&r["stmt"]);
                        wrote.push(sql);
                        json!({"type": "execute", "result": result})
                    }
                    Some("batch") => {
                        let steps = r["batch"]["steps"].as_array().cloned().unwrap_or_default();
                        let (result, batch_wrote, batch_transport) = self.batch(&steps);
                        wrote.extend(batch_wrote);
                        transport = transport.or(batch_transport);
                        json!({"type": "batch", "result": result})
                    }
                    _ => json!({"type": "close"}),
                };
                results.push(json!({"type": "ok", "response": response}));
            }
            if transport == Some(Fail::Transport) {
                return Box::pin(async {
                    Err("scripted: the database was not reached".to_string())
                });
            }
            self.applied.lock().unwrap().extend(wrote);
            if transport == Some(Fail::LostAnswer) {
                return Box::pin(async { Err("scripted: the answer was lost".to_string()) });
            }
            let body = serde_json::to_vec(&json!({ "results": results })).unwrap();
            Box::pin(async move { Ok((200, body)) })
        }
    }

    /// A server on `db`: a database at the schema this build expects, unless the script says
    /// otherwise (`schema_meta`).
    pub(crate) fn service_on(mut db: Scripted) -> Service<Scripted> {
        let version: Row = vec![
            ("epoch", json!(azlin_proto::hrana::SCHEMA_EPOCH)),
            ("version", json!(azlin_proto::hrana::SCHEMA_VERSION)),
        ];
        db.answers.push(("from schema_meta", vec![version]));
        // the first generation of the server's token master; a script that names other generations
        // comes before this one
        let root: Row = vec![
            ("gen", json!(0)),
            ("pubkey", json!(MasterKey::new(0, [7; 32]).public_b64())),
            ("vouched_by", Value::Null),
            ("vouch", Value::Null),
            ("activated_at", json!(1)),
            ("created_at", json!(1)),
        ];
        db.answers.push(("from master_generations", vec![root]));
        let cfg = service(false).config();
        Service::new(Client::new(db, "http://127.0.0.1:1", None), cfg)
    }

    /// A server on a [`Scripted`] database, and what it was sent.
    pub(crate) fn scripted(
        answers: Vec<(&'static str, Vec<Row>)>,
    ) -> (Service<Scripted>, std::sync::Arc<Mutex<Vec<String>>>) {
        let (svc, seen, _) = scripted_sent(answers);
        (svc, seen)
    }

    /// [`scripted`], and every statement with its arguments ([`Scripted::sent`]).
    pub(crate) fn scripted_sent(
        answers: Vec<(&'static str, Vec<Row>)>,
    ) -> (
        Service<Scripted>,
        std::sync::Arc<Mutex<Vec<String>>>,
        std::sync::Arc<Mutex<Vec<Value>>>,
    ) {
        let db = Scripted::new(answers);
        let (seen, sent) = (db.seen.clone(), db.sent.clone());
        (service_on(db), seen, sent)
    }

    /// [`scripted_sent`] where every statement containing one of `fail` is refused, and what
    /// took effect ([`Scripted::applied`]).
    pub(crate) fn scripted_failing(
        answers: Vec<(&'static str, Vec<Row>)>,
        fail: Vec<&'static str>,
    ) -> (
        Service<Scripted>,
        std::sync::Arc<Mutex<Vec<String>>>,
        std::sync::Arc<Mutex<Vec<Value>>>,
        std::sync::Arc<Mutex<Vec<String>>>,
    ) {
        let db = fail
            .into_iter()
            .fold(Scripted::new(answers), Scripted::fail_containing);
        let (seen, sent, applied) = (db.seen.clone(), db.sent.clone(), db.applied.clone());
        (service_on(db), seen, sent, applied)
    }

    /// A server without a database, its dev switches as `dev` says (at a loopback address).
    pub(crate) fn service(dev: bool) -> Service<NoDb> {
        let cfg = Config {
            token_master: [7; 32].into(),
            token_masters: vec![],
            dev,
            long_lived: false,
            drive_mac_required: false,
            unsealed_rows_count: true,
            issuer_keys: BTreeMap::new(),
            base_url: "http://127.0.0.1:8081".into(),
            state_dir: None,
            year: 2026,
            webhook_secret: None,
            cash: None,
            credits: None,
            credits_ticket_key: None,
        };
        Service::new(Client::new(NoDb, "http://127.0.0.1:1", None), cfg)
    }

    pub(crate) fn post(path: &str, body: &str) -> Request {
        Request {
            method: "POST".into(),
            path: path.into(),
            query: None,
            headers: vec![],
            body: body.as_bytes().to_vec(),
            client_ip: None,
        }
    }

    #[test]
    fn the_mock_payment_page_exists_only_on_a_dev_server_and_shows_the_id_as_text() {
        let page = |dev: bool, id: &str| {
            let get = Request {
                method: "GET".into(),
                ..post(&format!("/v1/pay/{id}"), "")
            };
            ready(service(dev).handle(get, 1_791_255_600))
        };
        let off = page(false, "ck_1");
        assert_eq!(off.status, 404, "a real server has no mock page");
        let shown = page(true, "<i>x");
        let html = String::from_utf8_lossy(&shown.body);
        assert_eq!(shown.status, 200);
        assert!(!html.contains("<i>x"), "{html}");
    }

    #[test]
    fn a_database_answer_that_does_not_come_in_time_is_given_up() {
        let late = within(std::future::pending::<u8>(), std::future::ready(()));
        assert_eq!(ready(late), None, "the timer ended first");
        let answered = within(std::future::ready(7u8), std::future::pending::<()>());
        assert_eq!(ready(answered), Some(7));
        let both = within(std::future::ready(7u8), std::future::ready(()));
        assert_eq!(ready(both), Some(7), "an answer that is there counts");
    }

    #[test]
    fn the_token_server_s_own_events_go_after_30_days() {
        let (svc, seen) = scripted(vec![]);
        ready(svc.tick(1_791_255_600, &SchedulerToken::scheduler()));
        let seen = seen.lock().unwrap().clone();
        let purged = seen
            .iter()
            .any(|s| s.contains("delete from node_events where node_id = 0"));
        assert!(purged, "{seen:#?}");
    }

    #[test]
    fn the_read_only_switch_exists_only_on_a_dev_server() {
        let svc = service(false);
        let lift = post("/v1/drives/d_x/read_only", r#"{"on": false}"#);
        let r = ready(svc.handle(lift, 1_791_255_600));
        assert_eq!(r.status, 404, "{}", String::from_utf8_lossy(&r.body));
    }

    fn row(k: &MasterKey) -> (u32, String) {
        (k.gen, k.public_b64())
    }

    #[test]
    fn the_server_mints_with_the_newest_generation_turso_lists_and_it_holds() {
        let (g0, g1) = (m(0, 1), m(1, 2));
        let both = vec![g1.clone(), g0.clone()];
        let legacy = pick_master(std::slice::from_ref(&g0), &[]);
        assert_eq!(legacy, Some(g0.clone()), "before generations");
        let only_root = vec![row(&g0)];
        assert_eq!(
            pick_master(&both, &only_root),
            Some(g0.clone()),
            "given the next master, but it is not active yet"
        );
        let active = vec![row(&g0), row(&g1)];
        assert_eq!(pick_master(&both, &active), Some(g1.clone()), "activated");
        let other = vec![row(&g0), row(&m(1, 99))];
        assert_eq!(
            pick_master(&both, &other),
            Some(g0.clone()),
            "a generation row whose key is not ours"
        );
        assert_eq!(
            pick_master(std::slice::from_ref(&g0), &active),
            Some(g0),
            "never pushed the new master: the old one, until it retires"
        );
        assert_eq!(pick_master(&[], &active), None);
    }

    /// K10 (TESTREVIEW27): a token server with its dev switches on refuses to start unless its
    /// clients reach it on this machine or at a `.test` name; with the switch off any address
    /// starts.
    #[test]
    fn k10_dev_is_refused_on_a_public_base_url() {
        for public in [
            "https://token.azlin.io",
            "https://token-trial.azlin.io/",
            "http://10.255.255.1:8081",
            "http://localhost.evil.example/",
            "http://127.0.0.1@evil.example/",
        ] {
            let m = dev_refusal(true, public).unwrap_or_else(|| panic!("{public} refused"));
            assert!(m.contains("DEV is on"), "{m}");
            assert_eq!(
                dev_refusal(false, public),
                None,
                "{public}: no DEV, no refusal"
            );
        }
        for local in [
            "http://127.0.0.1:8081",
            "http://[::1]:8081/",
            "http://localhost:8081",
            "http://token.dev-stack.test:8081",
        ] {
            assert_eq!(dev_refusal(true, local), None, "{local}");
        }
    }

    #[test]
    fn the_dev_switches_work_only_on_a_server_reached_at_a_loopback_address() {
        let local = [
            "http://127.0.0.1:8081",
            "http://localhost:8081/",
            "http://[::1]:8081",
            "http://127.0.0.2",
        ];
        for url in local {
            assert!(dev_allowed(url), "{url}");
        }
        let public = [
            "https://token-trial.azlin.io",
            "https://token.azlin.io",
            "",
            "http://0.0.0.0:8081",
            "http://10.0.2.2:8081",
            "https://127.0.0.1.evil.example",
            "http://localhost.evil.example/",
            "http://user@127.0.0.1@evil.example",
        ];
        for url in public {
            assert!(!dev_allowed(url), "{url}");
        }
        let trial = Config {
            token_master: [7; 32].into(),
            token_masters: vec![],
            dev: true,
            long_lived: false,
            drive_mac_required: false,
            unsealed_rows_count: true,
            issuer_keys: BTreeMap::new(),
            base_url: "https://token-trial.azlin.io".into(),
            state_dir: None,
            year: 2026,
            webhook_secret: None,
            cash: None,
            credits: None,
            credits_ticket_key: None,
        };
        let scoped = trial.clone().dev_scoped();
        assert!(!scoped.dev, "DEV=1 on a public hostname");
        let local = Config {
            base_url: "http://127.0.0.1:8081".into(),
            ..trial
        };
        assert!(local.dev_scoped().dev);
    }

    #[test]
    fn the_issuer_year_follows_the_clock_and_a_worker_falls_back_to_the_newest_keys_it_holds() {
        let jan_2027 = azlin_proto::time::days_from_civil(2027, 1, 1) * 86_400;
        let mut worker = Config {
            token_master: [7; 32].into(),
            token_masters: vec![],
            dev: false,
            long_lived: false,
            drive_mac_required: false,
            unsealed_rows_count: true,
            issuer_keys: BTreeMap::from([("100GB/2026".to_string(), "pem".into())]),
            base_url: "https://token.azlin.io".into(),
            state_dir: None,
            year: 0,
            webhook_secret: None,
            cash: None,
            credits: None,
            credits_ticket_key: None,
        };
        let (before, after) = (jan_2027 - 10, jan_2027 + 10);
        assert_eq!(worker.issuer_year(before), 2026);
        assert_eq!(worker.issuer_year(after), 2026, "no 2027 keys pushed yet");
        worker.issuer_keys.insert("100GB/2027".into(), "pem".into());
        assert_eq!(worker.issuer_year(after), 2027, "2027's keys pushed");
        assert_eq!(worker.issuer_year(before), 2026, "not before 2027 starts");
        // the native server makes the keys of the clock's year itself
        let native = Config {
            state_dir: Some("/tmp/token".into()),
            issuer_keys: BTreeMap::new(),
            ..worker.clone()
        };
        assert_eq!(native.issuer_year(after), 2027);
        let pinned = Config {
            year: 2030,
            ..native
        };
        assert_eq!(pinned.issuer_year(after), 2030, "--issuer-year pins it");
    }

    #[test]
    fn the_config_holds_every_generation_and_reads_a_token_json_from_before() {
        let mut cfg = Config {
            token_master: [7; 32].into(),
            token_masters: vec![],
            dev: true,
            long_lived: false,
            drive_mac_required: false,
            unsealed_rows_count: true,
            issuer_keys: BTreeMap::new(),
            base_url: String::new(),
            state_dir: None,
            year: 2026,
            webhook_secret: Some("whsec_x".into()),
            cash: None,
            credits: None,
            credits_ticket_key: None,
        };
        let saved = serde_json::to_string(&cfg).expect("json");
        assert!(
            !saved.contains("whsec_x"),
            "token.json never keeps the webhook secret"
        );
        assert_eq!(cfg.masters(), vec![m(0, 7)], "a token.json from before");
        cfg.token_masters = vec![m(0, 7).entry().into(), m(1, 8).entry().into()];
        let gens: Vec<u32> = cfg.masters().iter().map(|k| k.gen).collect();
        assert_eq!(gens, vec![1, 0], "newest first");
    }
}
