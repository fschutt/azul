//! Credits: prepaid credit of a network of machines, for CI minutes and metered storage. The
//! routes of `azlin_contract::credits` under `/v1/credits`, behind the ledger, the checks and the
//! answers of azul's `azlin-credits`, which the payment sandbox's stand-in uses too; both run its
//! list of cases (`tests/credits_list_tests.rs`).
//!
//! - **Who asks** ([`member`], [`service`]): every request is signed by a machine's device key. An
//!   account is a network of azci; its machines come from the member list its owner signed
//!   (`POST /v1/credits/devices`). Holds are settled and storage is counted by machines of Azlin
//!   only, named in the settings.
//! - **The ledger** ([`crate::credits_book`]): one compare-and-set transaction for each movement,
//!   an append-only journal, and a source that counts once.
//! - **The payer** ([`crate::credits_topup`]): a top-up is a checkout as the others are, approved by
//!   the provider's verified webhook. [`crate::credits_money`] brings what was paid, and what the
//!   provider took back, into the ledger; [`crate::credits_refund`] sends money back;
//!   [`crate::credits_auto`] charges the kept way to pay.
//! - **The periodic work** ([`crate::credits_tick`]).
//!
//! D37: the payer side (`biz`) holds the account of a top-up sealed under a key only this server
//! has, and the account side names no checkout, so neither database links a payer to an account,
//! nor do both together without the token master.

use azlin_contract::credits::{
    AutoRequest, CreditsRefusal, DevicesAnswer, DevicesRequest, ExportPage, HoldAnswer,
    HoldRequest, JournalWire, LimitChange, ReleaseRequest, SettleAnswer, SettleRequest,
    StartAnswer, StartRequest, StorageAnswer, StorageReport,
};
use azlin_credits::server::{
    answer::storage_word,
    config::Role,
    orders::{self, Refused},
    refusal_answer,
    roster::is_account,
    status_answer,
    ticket::{Ticket, TicketKey},
    Caller, Claim, Config, Denied, Roster, Viewer,
};
use azlin_credits::{Actor, ClassPrice, Day, Event, HoldId, Micros, Prices, Source, STORAGE_RULE};
use azlin_proto::args;
use azlin_proto::hrana::{Check, HttpPost, Row, Stmt, Tx, TxError};
use azlin_proto::master::MasterKey;
use azlin_proto::units::{Secs, UnixSecs, WorkerClock};
use serde::de::DeserializeOwned;

use crate::credits_book::{self as book, int, Moved};
use crate::{db_err, log_err, ApiResult, Request, Response, Service};

/// The rows of one export page.
const EXPORT_PAGE: i64 = 200;

/// The settings of the credits, read once from [`crate::Config`].
pub struct Settings {
    pub config: Config,
    pub ticket: TicketKey,
}

impl Settings {
    /// None when this server has no credits; a setting that does not read turns them off and says
    /// so, never the server.
    pub(crate) fn of(cfg: &crate::Config) -> Option<Settings> {
        let (text, key) = (cfg.credits.as_deref()?, cfg.credits_ticket_key.as_ref()?);
        let read = Config::parse(text).and_then(|config| {
            Ok(Settings {
                config,
                ticket: TicketKey::parse(key.expose())?,
            })
        });
        match read {
            Ok(s) => Some(s),
            Err(why) => {
                log_err(&format!("{why}; the credits are off"));
                None
            }
        }
    }
}

/// A refusal as an answer.
pub(crate) fn no((status, r): Refused) -> Response {
    Response::answer(status, &r)
}

pub(crate) fn refuse(status: u16, code: &str, message: &str) -> Response {
    no(orders::refused(status, code, message))
}

fn denied(d: Denied) -> Response {
    refuse(401, d.code(), d.message())
}

/// The moment of a request or of a tick.
pub(crate) type Now = UnixSecs<WorkerClock>;

/// The number of the day of `now` (UTC) since 1970, as the tables keep it.
pub(crate) fn today(now: Now) -> i64 {
    now.get().div_euclid(86_400)
}

/// The day a table's number names.
pub(crate) fn day_of(number: i64) -> Day {
    Day(u32::try_from(number).unwrap_or(0))
}

/// The day of `now` (UTC).
pub(crate) fn day(now: Now) -> Day {
    day_of(today(now))
}

fn unix(at: Now) -> u64 {
    unsigned(at.get())
}

/// A stored number that is never below zero.
fn unsigned(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}

pub(crate) fn body<T: DeserializeOwned>(req: &Request) -> Result<T, Response> {
    // the position only: a body may hold a list or a code
    serde_json::from_slice(&req.body).map_err(|e| {
        refuse(
            400,
            "bad_request",
            &format!("The body does not read (column {}).", e.column()),
        )
    })
}

/// The path a machine signs: with its query.
fn full_path(req: &Request) -> String {
    match req.query.as_deref() {
        Some(q) => format!("{}?{q}", req.path),
        None => req.path.clone(),
    }
}

pub(crate) fn claim(req: &Request, now: Now) -> Result<Claim, Response> {
    Claim::read(&|n| req.header(n).map(str::to_string), unix(now)).map_err(denied)
}

/// The settings, or 404: this server sells no credits.
pub(crate) fn settings<H: HttpPost>(svc: &Service<H>) -> Result<&Settings, Response> {
    svc.credits
        .get_or_init(|| Settings::of(&svc.config()))
        .as_ref()
        .ok_or_else(|| refuse(404, "no_credits", "This server has no credits."))
}

/// `/v1/credits/...`: every answer that is no success carries a code and the line for a person.
pub async fn handle<H: HttpPost>(svc: &Service<H>, req: &Request, now: Now) -> Response {
    match route(svc, req, now).await {
        Ok(r) => worded(r),
        Err(r) => worded(r),
    }
}

/// An answer of the rest of the server (`error`, `message`) in the words of the credits.
pub(crate) fn worded(r: Response) -> Response {
    if r.status < 400 {
        return r;
    }
    let v: serde_json::Value = serde_json::from_slice(&r.body).unwrap_or_default();
    if v.get("code").is_some() {
        return r;
    }
    let text = |k: &str| v.get(k).and_then(|t| t.as_str()).map(str::to_string);
    let code = text("error").unwrap_or_else(|| "internal".into());
    let message = text("message").unwrap_or_else(|| "The server could not answer this.".into());
    Response {
        headers: r.headers,
        ..Response::answer(r.status, &CreditsRefusal { code, message })
    }
}

async fn route<H: HttpPost>(svc: &Service<H>, req: &Request, now: Now) -> ApiResult {
    let set = settings(svc)?;
    let path = req.path.trim_end_matches('/');
    match (
        req.method.as_str(),
        path.strip_prefix("/v1/credits/").unwrap_or(""),
    ) {
        ("POST", "devices") => devices(svc, req, now).await,
        ("GET", "status") => {
            let account = account_param(req)?;
            let caller = member(svc, set, req, &account, now).await?;
            status(svc, &account, &caller, now).await
        }
        ("POST", "limit") => limit(svc, set, req, now).await,
        ("POST", "topup") => crate::credits_topup::create(svc, set, req, now).await,
        ("POST", "redeem") => crate::credits_topup::redeem(svc, set, req, now).await,
        ("POST", "hold") => hold(svc, set, req, now).await,
        ("POST", "start") => {
            let node = service(set, req, Role::Node, now)?;
            let b: StartRequest = body(req)?;
            start(svc, &b.hold, &node, now).await
        }
        ("POST", "settle") => {
            let node = service(set, req, Role::Node, now)?;
            let b: SettleRequest = body(req)?;
            close(
                svc,
                &b.hold,
                Receipt::Run {
                    cpu_s: b.cpu_s,
                    egress_bytes: b.egress_bytes,
                },
                Some(&node),
                now,
            )
            .await
        }
        ("POST", "release") => {
            let node = service(set, req, Role::Node, now)?;
            let b: ReleaseRequest = body(req)?;
            close(svc, &b.hold, Receipt::None, Some(&node), now).await
        }
        ("POST", "storage") => storage(svc, set, req, now).await,
        ("POST", "refund") => crate::credits_refund::ask(svc, set, req, now).await,
        ("POST", "auto") => auto(svc, set, req, now).await,
        ("GET", "export") => export(svc, set, req, now).await,
        ("GET", rest) => match (rest.strip_prefix("topup/"), rest.strip_prefix("cash/")) {
            (Some(id), _) => crate::credits_topup::get(svc, set, req, id, now).await,
            (_, Some(id)) => crate::credits_topup::cash_page(svc, req, id, now).await,
            _ => Err(refuse(404, "not_found", "No such page.")),
        },
        _ => Err(refuse(404, "not_found", "No such page.")),
    }
}

fn account_param(req: &Request) -> Result<String, Response> {
    req.query_param("account")
        .ok_or_else(|| refuse(400, "bad_request", "The account is missing."))
}

/// What a machine's row is MAC'd over: a row somebody else wrote opens nothing.
fn device_msg(
    account: &str,
    device: &str,
    owner: bool,
    suite: i64,
    keys: &str,
    epoch: i64,
) -> Vec<u8> {
    azlin_proto::rowsig::Msg::new("credit_devices")
        .text(account)
        .text(device)
        .int(i64::from(owner))
        .int(suite)
        .text(keys)
        .int(epoch)
        .bytes()
}

/// Who signed `req`, a request of `account`: one of its machines, or a machine of Azlin.
pub(crate) async fn member<H: HttpPost>(
    svc: &Service<H>,
    set: &Settings,
    req: &Request,
    account: &str,
    now: Now,
) -> Result<Caller, Response> {
    let claim = claim(req, now)?;
    let path = full_path(req);
    if let Some(s) = set.config.service(&claim.device) {
        claim
            .verify(s.suite, &s.keys, &req.method, &path, &req.body, unix(now))
            .map_err(denied)?;
        return Ok(Caller::Service {
            id: s.id.clone(),
            role: s.role,
        });
    }
    if !is_account(account) {
        return Err(denied(Denied::UnknownDevice));
    }
    // a machine of an older list than the account's counts for nothing
    let sql = "select d.owner, d.suite, d.keys, d.epoch, d.mac from credit_devices d join credit_accounts a on a.account = d.account where d.account = ? and d.device = ? and d.epoch = a.epoch";
    let rows = svc
        .dbs
        .accounts
        .query(sql, args![account, claim.device.as_str()])
        .await
        .map_err(db_err)?;
    let r = rows.first().ok_or_else(|| denied(Denied::UnknownDevice))?;
    let (owner, suite, keys, epoch) = (
        r.i64("owner") == 1,
        r.i64("suite"),
        r.str("keys"),
        r.i64("epoch"),
    );
    let msg = device_msg(account, &claim.device, owner, suite, &keys, epoch);
    if !azlin_proto::rowsig::mac_ok(
        &svc.verifying_masters(now.get()).await?,
        &msg,
        r.opt_str("mac").as_deref(),
    ) {
        log_err("credits: a machine's row that no master MAC'd");
        return Err(denied(Denied::UnknownDevice));
    }
    let suite = u16::try_from(suite).map_err(|_| denied(Denied::BadSignature))?;
    claim
        .verify(suite, &keys, &req.method, &path, &req.body, unix(now))
        .map_err(denied)?;
    Ok(Caller::Machine {
        device: claim.device,
        owner,
    })
}

/// The machine of Azlin that signed `req`, when it has the `role`.
fn service(set: &Settings, req: &Request, role: Role, now: Now) -> Result<String, Response> {
    let claim = claim(req, now)?;
    let s = set
        .config
        .service(&claim.device)
        .ok_or_else(|| no(orders::not_a_service()))?;
    claim
        .verify(
            s.suite,
            &s.keys,
            &req.method,
            &full_path(req),
            &req.body,
            unix(now),
        )
        .map_err(denied)?;
    let caller = Caller::Service {
        id: s.id.clone(),
        role: s.role,
    };
    orders::service(&caller, role)
        .map(str::to_string)
        .map_err(no)
}

/// The source of a request that moves the ledger: its own key, else what was signed. The same
/// request sent again, by whomever, counts once.
pub(crate) fn source_of(req: &Request, claim: &Claim, key: Option<&str>) -> Source {
    match key {
        Some(k) => Source(format!("key:{k}")),
        None => Source(format!(
            "req:{}",
            claim.request_id(&req.method, &full_path(req), &req.body)
        )),
    }
}

pub(crate) async fn status<H: HttpPost>(
    svc: &Service<H>,
    account: &str,
    caller: &Caller,
    now: Now,
) -> ApiResult {
    let (device, owner) = orders::machine(caller).map_err(no)?;
    let b = book::load(svc, account, now)
        .await?
        .ok_or_else(book::no_account)?;
    let runs = book::runs(svc, account).await?;
    let s = status_answer(
        &b.ledger,
        day(now),
        runs,
        Viewer { device, owner },
        &STORAGE_RULE,
    );
    Ok(Response::answer(200, &s))
}

/// `POST /v1/credits/devices`: the member list of a network. The first one makes the account.
async fn devices<H: HttpPost>(svc: &Service<H>, req: &Request, now: Now) -> ApiResult {
    let b: DevicesRequest = body(req)?;
    let claim = claim(req, now)?;
    let roster = Roster::open(&b, unix(now)).map_err(|why| refuse(400, "bad_list", &why))?;
    let m = roster
        .find(&claim.device)
        .ok_or_else(|| denied(Denied::UnknownDevice))?;
    claim
        .verify(
            m.suite,
            &m.keys,
            &req.method,
            &full_path(req),
            &req.body,
            unix(now),
        )
        .map_err(denied)?;
    let answer = DevicesAnswer {
        account: b.account.clone(),
        epoch: roster.epoch,
        machines: roster.machines.len(),
    };
    let epoch = int(roster.epoch)?;
    let master = svc.current_master().await?;
    for _ in 0..book::TRIES {
        let mut tx = Tx::new();
        let known = book::load(svc, &b.account, now).await?;
        let here = match &known {
            Some(old) if old.epoch == epoch => {
                Some(machines_here(svc, &b.account, &roster, now).await?)
            }
            _ => None,
        };
        match (known, here) {
            (Some(old), _) if old.owner != roster.owner_id => {
                return Err(refuse(
                    409,
                    "account_taken",
                    "Another network has this account.",
                ));
            }
            (Some(old), _) if old.epoch > epoch => return Err(old_list()),
            (_, Some(Here::Same)) => return Ok(Response::answer(200, &answer)),
            (_, Some(Here::Others)) => return Err(old_list()),
            // a newer list, or the same one whose rows no master of this server vouches for
            (Some(mut old), _) => {
                old.epoch = epoch;
                old.save(&master, day(now), &mut tx)?;
                tx.push(Stmt::new(
                    "delete from credit_devices where account = ?",
                    args![b.account.as_str()],
                ));
            }
            (None, _) => {
                let config = &settings(svc)?.config;
                let currency = config
                    .first_currency()
                    .ok_or_else(|| refuse(500, "internal", "no currency"))?;
                book::Book::first(&b.account, &roster.owner_id, epoch, currency).insert(
                    &master,
                    day(now),
                    &mut tx,
                )?;
            }
        }
        for m in &roster.machines {
            let msg = device_msg(
                &b.account,
                &m.id,
                m.owner,
                i64::from(m.suite),
                &m.keys,
                epoch,
            );
            tx.push(Stmt::new(
                "insert into credit_devices(account, device, owner, suite, keys, epoch, mac) values(?,?,?,?,?,?,?)",
                args![b.account.as_str(), m.id.as_str(), i64::from(m.owner), i64::from(m.suite), m.keys.as_str(), epoch, azlin_proto::rowsig::row_mac(&master, &msg)],
            ));
        }
        match book::commit(svc, &tx).await? {
            book::Done::Yes => return Ok(Response::answer(200, &answer)),
            book::Done::Stale => {}
        }
    }
    Err(book::busy())
}

/// The machines of an account that another master MAC'd, MAC'd again by `master`, for the
/// transaction that does it to the account's row. One whose MAC does not hold now is left as it is
/// and opens nothing.
pub(crate) async fn remac_devices<H: HttpPost>(
    svc: &Service<H>,
    account: &str,
    master: &MasterKey,
    tx: &mut Tx,
) -> Result<(), Response> {
    let sql = "select device, owner, suite, keys, epoch, mac from credit_devices where account = ? limit 100";
    let rows = svc
        .dbs
        .accounts
        .query(sql, args![account])
        .await
        .map_err(db_err)?;
    let held = svc.config().masters();
    for r in rows.iter() {
        let (device, old) = (r.str("device"), r.opt_str("mac"));
        let msg = device_msg(
            account,
            &device,
            r.i64("owner") == 1,
            r.i64("suite"),
            &r.str("keys"),
            r.i64("epoch"),
        );
        let by = |masters: &[MasterKey]| azlin_proto::rowsig::mac_ok(masters, &msg, old.as_deref());
        if by(&held) && !by(std::slice::from_ref(master)) {
            tx.push(Stmt::new(
                "update credit_devices set mac = ? where account = ? and device = ? and epoch = ?",
                args![
                    azlin_proto::rowsig::row_mac(master, &msg),
                    account,
                    device,
                    r.i64("epoch")
                ],
            ));
        }
    }
    Ok(())
}

fn old_list() -> Response {
    refuse(409, "old_list", "A newer member list is here already.")
}

/// The machines of an account beside the ones of a list with the same number.
enum Here {
    /// The same, and each of them opens the account.
    Same,
    /// The same, but not every row holds under a master of this server.
    Unproven,
    Others,
}

async fn machines_here<H: HttpPost>(
    svc: &Service<H>,
    account: &str,
    roster: &Roster,
    now: Now,
) -> Result<Here, Response> {
    let sql = "select device, owner, suite, keys, epoch, mac from credit_devices where account = ? limit 100";
    let rows = svc
        .dbs
        .accounts
        .query(sql, args![account])
        .await
        .map_err(db_err)?;
    let same = |r: Row<'_>| {
        roster
            .find(&r.str("device"))
            .is_some_and(|m| m.keys == r.str("keys") && m.owner == (r.i64("owner") == 1))
    };
    if rows.len() != roster.machines.len() || !rows.iter().all(same) {
        return Ok(Here::Others);
    }
    let masters = svc.verifying_masters(now.get()).await?;
    let holds = |r: Row<'_>| {
        let msg = device_msg(
            account,
            &r.str("device"),
            r.i64("owner") == 1,
            r.i64("suite"),
            &r.str("keys"),
            r.i64("epoch"),
        );
        azlin_proto::rowsig::mac_ok(&masters, &msg, r.opt_str("mac").as_deref())
    };
    Ok(if rows.iter().all(holds) {
        Here::Same
    } else {
        Here::Unproven
    })
}

async fn limit<H: HttpPost>(
    svc: &Service<H>,
    set: &Settings,
    req: &Request,
    now: Now,
) -> ApiResult {
    let b: LimitChange = body(req)?;
    let caller = member(svc, set, req, &b.account, now).await?;
    let (device, owner) = orders::machine(&caller).map_err(no)?;
    let source = source_of(req, &claim(req, now)?, b.key.as_deref());
    let event = orders::limit(&b, device, owner, source).map_err(no)?;
    if let Moved::Again(row) = book::movement(
        svc,
        &b.account,
        event.clone(),
        None,
        &|_| Ok(Tx::new()),
        now,
    )
    .await?
    {
        // a key names one change; the same signed request is the same change
        orders::same_limit(&event, &row.kind, &row.subject, row.amount).map_err(no)?;
    }
    status(svc, &b.account, &caller, now).await
}

async fn auto<H: HttpPost>(svc: &Service<H>, set: &Settings, req: &Request, now: Now) -> ApiResult {
    let b: AutoRequest = body(req)?;
    let caller = member(svc, set, req, &b.account, now).await?;
    let (_, owner) = orders::machine(&caller).map_err(no)?;
    if b.on {
        orders::owner(&caller).map_err(no)?;
    }
    let rule = orders::auto(&b).map_err(no)?;
    if b.on && !crate::credits_auto::has_method(svc, &b.account).await? {
        let why = "No way to pay is kept yet: a top-up with keep_method keeps one.";
        return Err(refuse(409, "no_method", why));
    }
    let by = if owner { Actor::Owner } else { Actor::Grant };
    let event = Event::SetAuto {
        source: source_of(req, &claim(req, now)?, None),
        auto: rule,
        by,
    };
    book::movement(svc, &b.account, event, None, &|_| Ok(Tx::new()), now).await?;
    status(svc, &b.account, &caller, now).await
}

// ---- holds ---------------------------------------------------------------------------------

/// A hold as it is stored.
struct Held {
    account: String,
    n: i64,
    class: String,
    currency: String,
    cap_micros: i64,
    cpu_s: i64,
    cpu_nanos: i64,
    egress_micros: i64,
    expires_at: Now,
    node: Option<String>,
    state: String,
    receipt: Option<String>,
    cost: i64,
    released: i64,
}

impl Held {
    fn of(r: &Row<'_>) -> Held {
        Held {
            account: r.str("account"),
            n: r.i64("n"),
            class: r.str("class"),
            currency: r.str("currency"),
            cap_micros: r.i64("cap_micros"),
            cpu_s: r.i64("cpu_s"),
            cpu_nanos: r.i64("cpu_nanos"),
            egress_micros: r.i64("egress_micros"),
            expires_at: Now::new(r.i64("expires_at")),
            node: r.opt_str("node"),
            state: r.str("state"),
            receipt: r.opt_str("receipt"),
            cost: r.i64("cost_micros"),
            released: r.i64("released_micros"),
        }
    }

    /// The prices the hold was made at.
    fn prices(&self) -> Prices {
        Prices {
            classes: vec![ClassPrice {
                class: self.class.clone(),
                nanos_per_cpu_s: unsigned(self.cpu_nanos),
            }],
            egress_micros_per_gib: unsigned(self.egress_micros),
            storage_micros_per_gib_month: 0,
            min_hold_cpu_s: 0,
        }
    }

    fn ticket(&self, hold: &str, set: &Settings, now: Now) -> ApiResult {
        let t = Ticket {
            hold: hold.to_string(),
            cap_micros: unsigned(self.cap_micros),
            currency: self.currency.clone(),
            class: self.class.clone(),
            cpu_s: unsigned(self.cpu_s),
            cpu_nanos: unsigned(self.cpu_nanos),
            egress_micros: unsigned(self.egress_micros),
            expires_at: unix(self.expires_at),
        };
        let (ticket, signature) = t.sign(&set.ticket, unix(now)).map_err(|e| {
            log_err(&format!("credits: a ticket was not signed: {e}"));
            refuse(500, "internal", "The ticket was not signed.")
        })?;
        let a = HoldAnswer {
            hold: t.hold,
            cap_micros: t.cap_micros,
            cpu_s: t.cpu_s,
            expires_at: t.expires_at,
            ticket,
            signature,
        };
        Ok(Response::answer(200, &a))
    }
}

/// The hold of a job, if it has one: its name and its row.
async fn hold_of_job<H: HttpPost>(
    svc: &Service<H>,
    account: &str,
    job: &str,
) -> Result<Option<(String, Held)>, Response> {
    let sql = "select * from credit_holds where account = ? and job = ?";
    let rows = svc
        .dbs
        .accounts
        .query(sql, args![account, job])
        .await
        .map_err(db_err)?;
    Ok(rows.first().map(|r| (r.str("hold"), Held::of(&r))))
}

fn hold_closed() -> Response {
    refuse(409, "hold_closed", "This hold is closed.")
}

/// `POST /v1/credits/hold`: a job has one hold, by its id. The movement and the row that names it
/// go in together.
async fn hold<H: HttpPost>(svc: &Service<H>, set: &Settings, req: &Request, now: Now) -> ApiResult {
    let b: HoldRequest = body(req)?;
    let caller = member(svc, set, req, &b.account, now).await?;
    let (device, owner) = orders::machine(&caller).map_err(no)?;
    let have = |found: Option<(String, Held)>| match found {
        Some((id, h)) if h.state == "open" => Some(h.ticket(&id, set, now)),
        Some(_) => Some(Err(hold_closed())),
        None => None,
    };
    if let Some(answer) = have(hold_of_job(svc, &b.account, &b.job).await?) {
        return answer;
    }
    let known = book::load(svc, &b.account, now)
        .await?
        .ok_or_else(book::no_account)?;
    let currency = known.ledger.currency().clone();
    let prices = orders::prices(&set.config, &currency).map_err(no)?;
    let source = Source(format!("hold:{}", b.job));
    let event = orders::hold(&b, prices, device, owner, source).map_err(no)?;
    let id = azlin_proto::random_id("h_");
    let expires_at = now.plus(Secs::new(b.lease_s)).get();
    let cpu_nanos = int(prices.class(&b.class).map_or(0, |c| c.nanos_per_cpu_s))?;
    let egress = int(prices.egress_micros_per_gib)?;
    let row = |r: &azlin_credits::Row| {
        let azlin_credits::RowKind::Hold { hold, .. } = &r.kind else {
            return Err(refuse(500, "internal", "a hold made no hold"));
        };
        let cpu_s = int(prices
            .cpu_s_for(&b.class, r.amount)
            .unwrap_or(0)
            .min(i64::MAX.unsigned_abs()))?;
        Ok(Tx::from([Stmt::new(
            "insert into credit_holds(hold, account, job, n, class, cap_micros, cpu_s, currency, cpu_nanos, egress_micros, expires_at) values(?,?,?,?,?,?,?,?,?,?,?)",
            args![id.as_str(), b.account.as_str(), b.job.as_str(), int(hold.0)?, b.class.as_str(), int(r.amount.0)?, cpu_s, currency.as_str(), cpu_nanos, egress, expires_at],
        )]))
    };
    // an account that took another currency meanwhile holds nothing at these prices
    book::movement(svc, &b.account, event, Some(&currency), &row, now).await?;
    // read back: this request's, or the one that came first for the same job
    match have(hold_of_job(svc, &b.account, &b.job).await?) {
        Some(answer) => answer,
        None => Err(refuse(500, "internal", "a hold has no name")),
    }
}

async fn read_hold<H: HttpPost>(svc: &Service<H>, id: &str) -> Result<Held, Response> {
    let rows = svc
        .dbs
        .accounts
        .query("select * from credit_holds where hold = ?", args![id])
        .await
        .map_err(db_err)?;
    rows.first()
        .map(|r| Held::of(&r))
        .ok_or_else(|| refuse(404, "no_such_hold", "This hold is unknown."))
}

/// `POST /v1/credits/start`: the first node that asks runs the job, whoever else holds the ticket.
async fn start<H: HttpPost>(svc: &Service<H>, id: &str, node: &str, now: Now) -> ApiResult {
    let h = read_hold(svc, id).await?;
    if h.state == "open" && h.node.is_none() && now <= h.expires_at {
        let sql =
            "update credit_holds set node = ? where hold = ? and state = 'open' and node is null";
        svc.dbs
            .accounts
            .execute(sql, args![node, id])
            .await
            .map_err(db_err)?;
    }
    // read back: this node's, or the one that came first
    let h = read_hold(svc, id).await?;
    if h.state != "open" {
        return Err(hold_closed());
    }
    if h.node.is_none() {
        return Err(refuse(409, "lease_over", "The lease of this hold is over."));
    }
    orders::closes(h.node.as_deref(), node, true).map_err(no)?;
    Ok(Response::answer(
        200,
        &StartAnswer {
            hold: id.to_string(),
            stop_at: unix(h.expires_at),
        },
    ))
}

/// What closes a hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Receipt {
    Run {
        cpu_s: u64,
        egress_bytes: u64,
    },
    /// The job did not start, or no receipt came.
    None,
}

impl Receipt {
    fn text(self) -> String {
        match self {
            Receipt::Run {
                cpu_s,
                egress_bytes,
            } => format!("{cpu_s}:{egress_bytes}"),
            Receipt::None => "none".into(),
        }
    }
}

/// Settles or releases the hold `id`, once: the same receipt again gets the same answer, another
/// one is refused. `by` is the node, which has to be the one that runs the job; none when the
/// server itself ends a hold without a receipt.
pub(crate) async fn close<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    receipt: Receipt,
    by: Option<&str>,
    now: Now,
) -> ApiResult {
    let answered = |h: &Held| {
        if h.receipt.as_deref() != Some(receipt.text().as_str()) {
            return Err(hold_closed());
        }
        let a = SettleAnswer {
            hold: id.to_string(),
            currency: h.currency.clone(),
            cost_micros: unsigned(h.cost),
            released_micros: unsigned(h.released),
        };
        Ok(Response::answer(200, &a))
    };
    let mut h = read_hold(svc, id).await?;
    // twice at most: a node may start the job between the read and the movement, once
    loop {
        if let Some(by) =
            by.filter(|by| h.state == "open" || h.node.as_deref().is_some_and(|n| n != *by))
        {
            orders::closes(h.node.as_deref(), by, receipt != Receipt::None).map_err(no)?;
        }
        if h.state != "open" {
            return answered(&h);
        }
        let done = end(svc, id, &h, receipt, by, now).await;
        let read = read_hold(svc, id).await?;
        match done {
            Ok(()) if read.state == "open" => return Err(book::busy()),
            Err(e) if read.state == "open" && read.node == h.node => return Err(e),
            _ => h = read,
        }
    }
}

/// The movement that closes the hold `h` as it was read, and its row with it.
async fn end<H: HttpPost>(
    svc: &Service<H>,
    id: &str,
    h: &Held,
    receipt: Receipt,
    by: Option<&str>,
    now: Now,
) -> Result<(), Response> {
    let hold = HoldId(unsigned(h.n));
    // one name for both ways to close it: a receipt and an end without one never both count
    let source = Source(format!("close:{id}"));
    let (state, event) = match receipt {
        Receipt::Run {
            cpu_s,
            egress_bytes,
        } => {
            let cost = orders::run_cost(Some(&h.prices()), &h.class, cpu_s, egress_bytes);
            ("settled", Event::Settle { source, hold, cost })
        }
        Receipt::None => ("released", Event::Release { source, hold }),
    };
    let row = |r: &azlin_credits::Row| {
        let (cost, back) = match &r.kind {
            azlin_credits::RowKind::Settle { released, .. } => (r.amount, *released),
            _ => (Micros::ZERO, r.amount),
        };
        let mut tx = Tx::new();
        // while the job is the node's it was: one that starts it now is not left without a hold
        tx.cas(
            Stmt::new(
                "update credit_holds set state = ?, receipt = ?, cost_micros = ?, released_micros = ?, closed_by = ? where hold = ? and state = 'open' and node is ?",
                args![state, receipt.text(), int(cost.0)?, int(back.0)?, by.unwrap_or("expired"), id, h.node.clone()],
            ),
            book::STALE,
        );
        Ok(tx)
    };
    match book::movement(svc, &h.account, event, None, &row, now).await {
        // 409: closed by somebody else between the read and the movement; the row says how
        Ok(_) => Ok(()),
        Err(r) if r.status == 409 => Ok(()),
        Err(r) => Err(r),
    }
}

// ---- storage -------------------------------------------------------------------------------

async fn storage<H: HttpPost>(
    svc: &Service<H>,
    set: &Settings,
    req: &Request,
    now: Now,
) -> ApiResult {
    service(set, req, Role::Storage, now)?;
    let b: StorageReport = body(req)?;
    orders::storage(&b).map_err(no)?;
    let known = book::load(svc, &b.account, now)
        .await?
        .ok_or_else(book::no_account)?;
    let (name, day) = ((b.project.as_str(), b.namespace.as_str()), today(now));
    let mut tx = Tx::new();
    let most = i64::try_from(orders::MAX_NAMES).unwrap_or(i64::MAX);
    tx.check(
        Check::Exists(
            "select 1 where exists (select 1 from credit_storage where account = ? and project = ? and namespace = ? and day = ?) \
             or (select count(*) from credit_storage where account = ? and day = ?) < ?"
                .into(),
            args![b.account.as_str(), name.0, name.1, day, b.account.as_str(), day, most],
        ),
        "too many names",
    );
    tx.push(Stmt::new(
        "insert into credit_storage(account, project, namespace, day, bytes) values(?,?,?,?,?) \
         on conflict(account, project, namespace, day) do update set bytes = max(bytes, excluded.bytes) where booked = 0",
        args![b.account.as_str(), name.0, name.1, day, int(b.bytes)?],
    ));
    match svc.dbs.accounts.commit(&tx).await {
        Ok(_) => {}
        Err(TxError::Refused(_)) => return Err(no(orders::too_many_names())),
        Err(TxError::Failed(e)) => return Err(db_err(e)),
    }
    // what is stored and not charged yet counts against the credit and the limits already: all of
    // it, a project and a day in one row
    let prices = orders::prices(&set.config, known.ledger.currency()).map_err(no)?;
    let sql = "select project, day, sum(bytes) as bytes from credit_storage where account = ? and booked = 0 group by project, day";
    let rows = svc
        .dbs
        .accounts
        .query(sql, args![b.account.as_str()])
        .await
        .map_err(db_err)?;
    let days: Vec<(String, Day, u64)> = rows
        .iter()
        .map(|r| {
            (
                r.str("project"),
                day_of(r.i64("day")),
                unsigned(r.i64("bytes")),
            )
        })
        .collect();
    let days = days.iter().map(|(p, d, n)| (p.as_str(), *d, *n));
    let due = orders::storage_due(prices, &b.project, days);
    let mode = known
        .ledger
        .storage(&b.project, day_of(day), &STORAGE_RULE, due);
    let storage = storage_word(mode).to_string();
    Ok(Response::answer(200, &StorageAnswer { storage }))
}

// ---- the journal for its owner ---------------------------------------------------------------

async fn export<H: HttpPost>(
    svc: &Service<H>,
    set: &Settings,
    req: &Request,
    now: Now,
) -> ApiResult {
    let account = account_param(req)?;
    let caller = member(svc, set, req, &account, now).await?;
    orders::machine(&caller).map_err(no)?;
    let after = match req.query_param("after") {
        Some(a) => a
            .parse::<u64>()
            .ok()
            .and_then(|a| i64::try_from(a).ok())
            .ok_or_else(|| refuse(400, "bad_request", "after is a row number."))?,
        None => 0,
    };
    let b = book::load(svc, &account, now)
        .await?
        .ok_or_else(book::no_account)?;
    let sql = "select seq, day, kind, subject, amount_micros, balance_micros, held_micros, owed_micros from credit_journal where account = ? and seq > ? order by seq limit ?";
    let found = svc
        .dbs
        .accounts
        .query(sql, args![account.as_str(), after, EXPORT_PAGE])
        .await
        .map_err(db_err)?;
    let rows: Vec<JournalWire> = found
        .iter()
        .map(|r| JournalWire {
            seq: unsigned(r.i64("seq")),
            day: day_of(r.i64("day")).to_string(),
            kind: r.str("kind"),
            subject: r.str("subject"),
            amount_micros: unsigned(r.i64("amount_micros")),
            balance_micros: unsigned(r.i64("balance_micros")),
            held_micros: unsigned(r.i64("held_micros")),
            owed_micros: unsigned(r.i64("owed_micros")),
        })
        .collect();
    let next = rows.last().map(|r| r.seq).filter(|s| *s < unsigned(b.seq));
    Ok(Response::answer(
        200,
        &ExportPage {
            account,
            currency: b.ledger.currency().as_str().to_string(),
            rows,
            next,
        },
    ))
}

// ---- what ties a payer's row to an account, and only here ------------------------------------

/// The keyed hash of `text` for `what`, under `master`: the same text gives the same tag, and
/// nobody without the master can try texts against it.
pub(crate) fn tag(master: &MasterKey, what: &str, text: &str) -> String {
    let key = blake3::derive_key("azlin credits tag v1", master.key.expose());
    let mut h = blake3::Hasher::new_keyed(&key);
    h.update(&(what.len() as u64).to_le_bytes());
    h.update(what.as_bytes());
    h.update(text.as_bytes());
    h.finalize().to_hex().to_string()
}

/// The tags of `text` under every master this server holds, for a lookup across generations.
pub(crate) fn tags<H: HttpPost>(svc: &Service<H>, what: &str, text: &str) -> Vec<String> {
    svc.config()
        .masters()
        .iter()
        .map(|m| tag(m, what, text))
        .collect()
}

/// `?, ?` for `n` values.
pub(crate) fn marks(n: usize) -> String {
    vec!["?"; n.max(1)].join(", ")
}

fn seal_key(master: &MasterKey) -> [u8; 32] {
    blake3::derive_key("azlin credits link v1", master.key.expose())
}

pub(crate) fn seal(master: &MasterKey, row: &str, plain: &str) -> String {
    azlin_proto::claim::seal_secret(&seal_key(master), row.as_bytes(), plain.as_bytes())
}

/// [`seal`] under the generation `gen` of a row whose other texts stay.
pub(crate) fn seal_as<H: HttpPost>(
    svc: &Service<H>,
    gen: i64,
    row: &str,
    plain: &str,
) -> Result<String, Response> {
    let masters = svc.config().masters();
    let master = masters.iter().find(|m| i64::from(m.gen) == gen);
    let why = "A record of the credits does not close.";
    master
        .map(|m| seal(m, row, plain))
        .ok_or_else(|| refuse(500, "internal", why))
}

/// Opens what [`seal`] sealed for `row` under the generation `gen`, held by this server whether it
/// still mints with it or not: a chargeback comes a year after its payment.
pub(crate) fn unseal<H: HttpPost>(
    svc: &Service<H>,
    gen: i64,
    row: &str,
    sealed: &str,
) -> Result<String, Response> {
    let open =
        |m: &MasterKey| azlin_proto::claim::open_secret(&seal_key(m), row.as_bytes(), sealed).ok();
    let plain = svc
        .config()
        .masters()
        .iter()
        .filter(|m| i64::from(m.gen) == gen)
        .find_map(open);
    plain
        .and_then(|p| String::from_utf8(p).ok())
        .ok_or_else(|| {
            log_err(&format!(
                "credits: a row sealed under generation {gen} does not open"
            ));
            refuse(500, "internal", "A record of the credits does not open.")
        })
}

/// What a ledger's refusal says to a person.
pub(crate) fn refused_by(b: &book::Book, r: &azlin_credits::Refusal) -> Response {
    no(refusal_answer(r, b.ledger.currency()))
}
