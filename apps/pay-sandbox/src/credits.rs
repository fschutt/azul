//! The token server's credits routes as a test stand-in, on the real ledger, the real checks of a
//! request and the real answers (`azlin-credits`, its feature `server`): `azci credits --url
//! http://127.0.0.1:<port>/credits` runs end to end against it. The token server runs the same
//! list of cases ([`azlin_credits::testlist`]), so this one answers as it does.
//!
//! Under `/credits`: the routes of [`azlin_contract::credits`]; the payer's TEST page
//! `GET /pay/{id}` and its button `POST /pay/{id}`; dev switches `POST /_dev/owner`
//! (`{"device"}`: that device signs as an owner), `POST /_dev/charge` (`{"account","project",
//! "job","cost_micros"}`: a hold and its settle, as a cloud run) and `POST /_dev/charges`
//! (`{"succeed"}`: what becomes of the automatic top-ups); `GET /_dev/ticket-key` is what a node
//! checks the hold tickets with.
//!
//! The sandbox's own instance is [`Trust::Header`]: it takes the device header as given and only
//! checks that a signature is there, and an account exists once somebody asks for it. The list
//! runs with [`Trust::Signature`], which checks as the token server does.

use std::collections::{BTreeMap, BTreeSet};

use azlin_contract::{
    credits::{
        AutoRequest, CreditsStatus, DevicesAnswer, DevicesRequest, ExportPage, HoldAnswer, HoldRequest, JournalWire,
        LimitChange, RedeemRequest, RefundAnswer, RefundRequest, ReleaseRequest, RunCostWire, SettleAnswer, SettleRequest,
        StartAnswer, StartRequest, StorageAnswer, StorageReport, TopupAnswer, TopupOrder, DEVICE_HEADER, SIGNATURE_HEADER,
    },
    Currency,
};
use azlin_credits::{
    server::{
        answer::{storage_word, MOST_RUNS},
        config::{Role, RECEIPT_S},
        orders::{self, refused, Order, Refused},
        refusal_answer,
        status_answer,
        ticket::{Ticket, TicketKey},
        Caller, Claim, Config, Denied, Roster, Viewer,
    },
    testlist::Payment,
    ChargeEnd, ClassPrice, Day, Event, HoldId, Ledger, Micros, Outcome, Prices, Row, RowKind, Source, HOLD_FACTOR_KNOWN, STORAGE_RULE,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::json;

use crate::{engine::Request, engine::Response, kit};

/// The most accounts, top-ups, holds and owner devices the stand-in keeps.
const MOST: usize = 1000;
/// The wrong codes an account may try in a minute.
const WRONG_CODES: u32 = 20;
/// The rows of an export page.
const PAGE: usize = 50;
const SHAPE: &str = "Azlin credits (TEST)";

/// How the stand-in knows who asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Trust {
    /// The device header as given; an account exists once it is asked for.
    #[default]
    Header,
    /// The signature against the member list, as the token server.
    Signature,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Open,
    Paid,
    Expired,
    TakenBack,
}

struct Topup {
    account: String,
    /// The machine that ordered it, which alone is told its code; none for an automatic one.
    device: Option<String>,
    code: String,
    order: Order,
    /// The order's key, and what it said.
    key: String,
    said: String,
    state: State,
    /// What the operator gave back at the provider.
    back: u64,
    /// What this top-up came to in the ledger so far, and how many movements that took.
    credited: u64,
    moves: u32,
    /// The latest refund the owner asked for, whether the provider said it did not arrive, and how
    /// many there were.
    refund: Option<(Source, RefundAnswer)>,
    refund_failed: bool,
    refunds: u32,
}

impl Topup {
    fn new(account: String, device: Option<String>, code: String, order: Order, key: String, said: String, state: State) -> Topup {
        Topup { account, device, code, order, key, said, state, back: 0, credited: 0, moves: 0, refund: None, refund_failed: false, refunds: 0 }
    }
}

struct Account {
    ledger: Ledger,
    rows: Vec<Row>,
    roster: Option<Roster>,
    /// The largest count of a namespace's day, by project, namespace and day.
    stored: BTreeMap<(String, String, Day), u64>,
    keeps_method: bool,
}

struct Held {
    account: String,
    id: HoldId,
    class: String,
    answer: HoldAnswer,
    /// The node that runs the job.
    node: Option<String>,
    /// The receipt that closed it (none for a release), and what it came to.
    closed: Option<(Option<(u64, u64)>, SettleAnswer)>,
}

pub struct FakeCredits {
    trust: Trust,
    config: Config,
    /// None when the system gave no randomness: then no hold gets a ticket.
    ticket: Option<TicketKey>,
    accounts: BTreeMap<String, Account>,
    topups: BTreeMap<String, Topup>,
    holds: BTreeMap<String, Held>,
    owners: BTreeSet<String>,
    charges_fail: bool,
    refunds_fail: bool,
    /// The codes that fitted nothing, by minute and account.
    wrong_codes: BTreeMap<(u64, String), u32>,
    next: u64,
}

impl Default for FakeCredits {
    /// The sandbox's own: a dollar account with GitHub's list price for a CPU second.
    fn default() -> FakeCredits {
        let prices = Prices {
            classes: vec![ClassPrice { class: "linux-x86-64".into(), nanos_per_cpu_s: 50_000 }],
            egress_micros_per_gib: 10_000,
            storage_micros_per_gib_month: 20_000,
            min_hold_cpu_s: 60,
        };
        let config = Config {
            prices: [("EUR".to_string(), prices.clone()), ("USD".to_string(), prices)].into(),
            currency: "USD".into(),
            ..Config::default()
        };
        FakeCredits::new(config, Trust::Header)
    }
}

type Answer = Result<Response, Refused>;

fn ok(v: &impl Serialize) -> Answer {
    Ok(Response::json(200, json!(v)))
}

fn body<T: DeserializeOwned>(req: &Request<'_>) -> Result<T, Refused> {
    // the position only: a body may hold a list or a code
    serde_json::from_slice(req.body).map_err(|e| refused(400, "bad_request", format!("The body does not read (column {}).", e.column())))
}

/// The bytes of each project and day.
fn per_project(stored: &BTreeMap<(String, String, Day), u64>) -> BTreeMap<(String, Day), u64> {
    let mut out = BTreeMap::new();
    for ((project, _, day), bytes) in stored {
        let sum: &mut u64 = out.entry((project.clone(), *day)).or_default();
        *sum = sum.saturating_add(*bytes);
    }
    out
}

impl FakeCredits {
    #[must_use]
    pub fn new(config: Config, trust: Trust) -> FakeCredits {
        FakeCredits {
            trust,
            config,
            ticket: TicketKey::generate().ok(),
            accounts: BTreeMap::new(),
            topups: BTreeMap::new(),
            holds: BTreeMap::new(),
            owners: BTreeSet::new(),
            charges_fail: false,
            refunds_fail: false,
            wrong_codes: BTreeMap::new(),
            next: 0,
        }
    }

    /// One request under `/credits`; `path` is the rest after the prefix.
    pub fn handle(&mut self, req: &Request<'_>, path: &str, base: &str, now: i64) -> Response {
        let now = u64::try_from(now).unwrap_or(0);
        self.route(req, path, base, now).unwrap_or_else(|(status, r)| Response::json(status, json!(r)))
    }

    fn route(&mut self, req: &Request<'_>, path: &str, base: &str, now: u64) -> Answer {
        let today = Day::from_unix_ms(now.saturating_mul(1000));
        let method = req.method.to_ascii_uppercase();
        match (method.as_str(), path) {
            ("POST", "/v1/credits/devices") => self.devices(req, path, now),
            ("GET", "/v1/credits/status") => {
                let account = self.account_param(req)?;
                let caller = self.caller(req, path, &account, now)?;
                ok(&self.status(&account, &caller, today)?)
            }
            ("POST", "/v1/credits/limit") => {
                let b: LimitChange = body(req)?;
                let caller = self.caller(req, path, &b.account, now)?;
                let (device, owner) = orders::machine(&caller)?;
                let source = self.request_source(req, path, b.key.as_deref(), &b.account, now);
                let event = orders::limit(&b, device, owner, source)?;
                if self.apply(&b.account, event.clone(), today)?.is_empty() {
                    let row = self.accounts.get(&b.account).and_then(|a| a.rows.iter().find(|r| r.source == *event.source()));
                    if let Some(r) = row {
                        orders::same_limit(&event, r.kind.name(), &r.kind.subject(), r.amount)?;
                    }
                }
                ok(&self.status(&b.account, &caller, today)?)
            }
            ("POST", "/v1/credits/topup") => self.topup(req, path, base, now),
            ("POST", "/v1/credits/redeem") => {
                let b: RedeemRequest = body(req)?;
                let caller = self.caller(req, path, &b.account, now)?;
                orders::machine(&caller)?;
                self.wrong_codes.retain(|(minute, _), _| *minute == now / 60);
                let wrong = self.wrong_codes.entry((now / 60, b.account.clone())).or_default();
                if *wrong >= WRONG_CODES {
                    return Err(refused(429, "rate_limited", "Too many codes; try again in a minute."));
                }
                let over = |t: &Topup| t.state != State::Open && t.state != State::Expired;
                // every code of the account is compared, whichever fits
                let own = self.topups.iter().filter(|(_, t)| t.account == b.account && over(t));
                let found = own.fold(None, |found, (id, t)| if orders::same_code(&t.code, &b.code) { Some(id.clone()) } else { found });
                let Some(id) = found else {
                    *wrong += 1;
                    return Err(refused(400, "bad_code", "This code is unknown."));
                };
                self.book(&id, today)?;
                ok(&self.status(&b.account, &caller, today)?)
            }
            ("POST", "/v1/credits/hold") => self.hold(req, path, now, today),
            ("POST", "/v1/credits/start") => {
                let node = self.of_service(req, path, Role::Node, now)?;
                let b: StartRequest = body(req)?;
                self.start(&b.hold, &node, now)
            }
            ("POST", "/v1/credits/settle") => {
                let node = self.of_service(req, path, Role::Node, now)?;
                let b: SettleRequest = body(req)?;
                self.close(&b.hold, Some((b.cpu_s, b.egress_bytes)), Some(&node), today)
            }
            ("POST", "/v1/credits/release") => {
                let node = self.of_service(req, path, Role::Node, now)?;
                let b: ReleaseRequest = body(req)?;
                self.close(&b.hold, None, Some(&node), today)
            }
            ("POST", "/v1/credits/storage") => self.storage(req, path, now, today),
            ("POST", "/v1/credits/refund") => self.refund(req, path, now, today),
            ("POST", "/v1/credits/auto") => {
                let b: AutoRequest = body(req)?;
                let caller = self.caller(req, path, &b.account, now)?;
                let (_, owner) = orders::machine(&caller)?;
                if b.on && !owner {
                    orders::owner(&caller)?;
                }
                let auto = orders::auto(&b)?;
                if b.on && !self.accounts.get(&b.account).is_some_and(|a| a.keeps_method) {
                    return Err(refused(409, "no_method", "No way to pay is kept yet: a top-up with keep_method keeps one."));
                }
                let source = self.request_source(req, path, None, &b.account, now);
                let by = if owner { azlin_credits::Actor::Owner } else { azlin_credits::Actor::Grant };
                self.apply(&b.account, Event::SetAuto { source, auto, by }, today)?;
                ok(&self.status(&b.account, &caller, today)?)
            }
            ("GET", "/v1/credits/export") => self.export(req, path, now),
            ("POST", "/_dev/owner") if self.trust == Trust::Header => match req.json().get("device").and_then(|d| d.as_str()) {
                Some(d) if self.owners.len() < MOST => {
                    self.owners.insert(d.to_string());
                    ok(&json!({"owners": self.owners.len()}))
                }
                _ => Err(refused(400, "bad_request", "The device is missing.")),
            },
            ("POST", "/_dev/charge") if self.trust == Trust::Header => self.charge(req, today),
            ("POST", "/_dev/charges") => {
                let yes = req.json().get("succeed").and_then(serde_json::Value::as_bool).unwrap_or(true);
                self.charges_succeed(yes);
                ok(&json!({"succeed": yes}))
            }
            ("GET", "/_dev/ticket-key") => {
                let (suite, keys) = self.ticket_public();
                ok(&json!({"suite": suite, "keys": keys}))
            }
            ("GET", p) if p.starts_with("/v1/credits/topup/") => {
                let id = p["/v1/credits/topup/".len()..].to_string();
                let unknown = || refused(404, "no_such_topup", "This top-up is unknown.");
                let account = self.topups.get(&id).map(|t| t.account.clone()).ok_or_else(unknown)?;
                // a stranger learns nothing about a top-up, not even that it is there
                let caller = self.caller(req, path, &account, now).map_err(|e| if e.1.code == "unknown_device" { unknown() } else { e })?;
                let (device, _) = orders::machine(&caller)?;
                self.book(&id, today)?;
                ok(&self.topup_answer(&id, base, device))
            }
            ("GET", p) if p.starts_with("/pay/") => self.pay_page(&p["/pay/".len()..]),
            ("POST", p) if p.starts_with("/pay/") => {
                let id = p["/pay/".len()..].to_string();
                if !self.topups.contains_key(&id) {
                    return Ok(Response::not_found());
                }
                self.provider_says(&id, Payment::Paid);
                Ok(Response::html(200, kit::single("Paid", SHAPE, "<p>Paid (TEST). The app shows the credits.</p>", "")))
            }
            _ => Ok(Response::not_found()),
        }
    }

    /// What the payment provider says about the top-up `id`. Only a whole payment in its currency
    /// makes it paid.
    pub fn provider_says(&mut self, id: &str, what: Payment) {
        let Some(t) = self.topups.get_mut(id) else { return };
        t.state = match (what, t.state) {
            (Payment::Paid, State::Open | State::Expired) => State::Paid,
            (Payment::Expired, State::Open) => State::Expired,
            (Payment::TakenBack, State::Paid) => State::TakenBack,
            (_, state) => state,
        };
        match what {
            Payment::QuarterBack => t.back += t.order.amount.0 / 4,
            Payment::RefundFailed => t.refund_failed = true,
            _ => {}
        }
    }

    /// Whether the next automatic charges go through.
    pub fn charges_succeed(&mut self, yes: bool) {
        self.charges_fail = !yes;
    }

    /// Whether the next refunds go out.
    #[cfg(test)]
    pub fn refunds_go(&mut self, yes: bool) {
        self.refunds_fail = !yes;
    }

    /// The public half of the ticket key: suite and hex.
    #[must_use]
    pub fn ticket_public(&self) -> (u16, String) {
        self.ticket.as_ref().map(TicketKey::public).unwrap_or_default()
    }

    /// The periodic work: paid top-ups nobody asked about, holds without a receipt, the storage
    /// of the days that are over, the automatic top-ups.
    pub fn tick(&mut self, now: u64) {
        let today = Day::from_unix_ms(now.saturating_mul(1000));
        for id in self.topups.keys().cloned().collect::<Vec<_>>() {
            // a refusal here stays with the top-up: the next look tries again
            let _ = self.book(&id, today);
        }
        let over = |h: &Held| h.closed.is_none() && now > h.answer.expires_at.saturating_add(RECEIPT_S);
        for id in self.holds.iter().filter(|(_, h)| over(h)).map(|(id, _)| id.clone()).collect::<Vec<_>>() {
            let _ = self.close(&id, None, None, today);
        }
        for name in self.accounts.keys().cloned().collect::<Vec<_>>() {
            self.storage_days(&name, today);
            self.auto(&name, today);
        }
    }

    fn account_param(&self, req: &Request<'_>) -> Result<String, Refused> {
        req.query_param("account").ok_or_else(|| refused(400, "bad_request", "The account is missing."))
    }

    fn caller(&mut self, req: &Request<'_>, path: &str, account: &str, now: u64) -> Result<Caller, Refused> {
        if self.trust == Trust::Header {
            self.open_account(account)?;
            let device = req.header(DEVICE_HEADER).unwrap_or("").to_string();
            let signed = !device.is_empty() && req.header(SIGNATURE_HEADER).is_some_and(|s| !s.is_empty());
            if !signed && !req.method.eq_ignore_ascii_case("GET") {
                return Err(refused(401, "unsigned", "The request carries no device signature."));
            }
            let owner = self.owners.contains(&device);
            return Ok(Caller::Machine { device, owner });
        }
        let denied = |d: Denied| refused(401, d.code(), d.message());
        let claim = Claim::read(&|n| req.header(n).map(str::to_string), now).map_err(denied)?;
        let full = full_path(req, path);
        if let Some(s) = self.config.service(&claim.device) {
            claim.verify(s.suite, &s.keys, req.method, &full, req.body, now).map_err(denied)?;
            return Ok(Caller::Service { id: s.id.clone(), role: s.role });
        }
        let machine = self.accounts.get(account).and_then(|a| a.roster.as_ref()).and_then(|r| r.find(&claim.device));
        let m = machine.ok_or(Denied::UnknownDevice).map_err(denied)?;
        claim.verify(m.suite, &m.keys, req.method, &full, req.body, now).map_err(denied)?;
        Ok(Caller::Machine { device: claim.device, owner: m.owner })
    }

    /// A request only a service of Azlin with `role` may make.
    fn of_service(&mut self, req: &Request<'_>, path: &str, role: Role, now: u64) -> Result<String, Refused> {
        if self.trust == Trust::Header {
            return Ok(req.header(DEVICE_HEADER).unwrap_or("").to_string());
        }
        let denied = |d: Denied| refused(401, d.code(), d.message());
        let claim = Claim::read(&|n| req.header(n).map(str::to_string), now).map_err(denied)?;
        let s = self.config.service(&claim.device).ok_or_else(orders::not_a_service)?;
        claim.verify(s.suite, &s.keys, req.method, &full_path(req, path), req.body, now).map_err(denied)?;
        orders::service(&Caller::Service { id: s.id.clone(), role: s.role }, role).map(str::to_string)
    }

    /// The account of a loose sandbox, made on the first question.
    fn open_account(&mut self, account: &str) -> Result<(), Refused> {
        if account.is_empty() || account.len() > 128 || !account.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(refused(400, "bad_request", "An account is 1 to 128 printable ASCII characters."));
        }
        self.make_account(account, None)
    }

    fn make_account(&mut self, account: &str, roster: Option<Roster>) -> Result<(), Refused> {
        if let Some(a) = self.accounts.get_mut(account) {
            if roster.is_some() {
                a.roster = roster;
            }
            return Ok(());
        }
        if self.accounts.len() >= MOST {
            return Err(refused(429, "full", "The sandbox holds the most accounts it keeps."));
        }
        let currency = self.config.first_currency().ok_or_else(|| refused(500, "internal", "no currency"))?;
        let a = Account { ledger: Ledger::new(currency), rows: Vec::new(), roster, stored: BTreeMap::new(), keeps_method: false };
        self.accounts.insert(account.to_string(), a);
        Ok(())
    }

    fn devices(&mut self, req: &Request<'_>, path: &str, now: u64) -> Answer {
        let b: DevicesRequest = body(req)?;
        let denied = |d: Denied| refused(401, d.code(), d.message());
        let claim = Claim::read(&|n| req.header(n).map(str::to_string), now).map_err(denied)?;
        let roster = Roster::open(&b, now).map_err(|why| refused(400, "bad_list", why))?;
        let m = roster.find(&claim.device).ok_or(Denied::UnknownDevice).map_err(denied)?;
        claim.verify(m.suite, &m.keys, req.method, &full_path(req, path), req.body, now).map_err(denied)?;
        let answer = DevicesAnswer { account: b.account.clone(), epoch: roster.epoch, machines: roster.machines.len() };
        if let Some(old) = self.accounts.get(&b.account).and_then(|a| a.roster.as_ref()) {
            if old.owner_id != roster.owner_id {
                return Err(refused(409, "account_taken", "Another network has this account."));
            }
            if *old == roster {
                return ok(&answer);
            }
            if roster.epoch <= old.epoch {
                return Err(refused(409, "old_list", "A newer member list is here already."));
            }
        }
        self.make_account(&b.account, Some(roster))?;
        ok(&answer)
    }

    fn apply(&mut self, account: &str, event: Event, today: Day) -> Result<Vec<Row>, Refused> {
        let a = self.accounts.get_mut(account).ok_or_else(|| refused(404, "no_account", "This account is unknown."))?;
        match a.ledger.apply(event, today) {
            Outcome::Applied(rows) => {
                a.rows.extend(rows.iter().cloned());
                Ok(rows)
            }
            Outcome::Repeat => Ok(Vec::new()),
            Outcome::Refused(r) => Err(refusal_answer(&r, a.ledger.currency())),
        }
    }

    /// The source of a request: its own key, else what was signed; a loose sandbox has no
    /// signature to tell two requests apart, so each one counts.
    fn request_source(&mut self, req: &Request<'_>, path: &str, key: Option<&str>, account: &str, now: u64) -> Source {
        if let Some(k) = key {
            return Source(format!("key:{account}:{k}"));
        }
        match Claim::read(&|n| req.header(n).map(str::to_string), now) {
            Ok(c) if self.trust == Trust::Signature => Source(format!("req:{}", c.request_id(req.method, &full_path(req, path), req.body))),
            _ => {
                self.next += 1;
                Source(format!("req-{}", self.next))
            }
        }
    }

    fn topup(&mut self, req: &Request<'_>, path: &str, base: &str, now: u64) -> Answer {
        let b: TopupOrder = body(req)?;
        let caller = self.caller(req, path, &b.account, now)?;
        let (device, owner) = orders::machine(&caller)?;
        let key = self.request_source(req, path, b.key.as_deref(), &b.account, now).0;
        let a = self.accounts.get(&b.account).ok_or_else(|| refused(404, "no_account", "This account is unknown."))?;
        let order = orders::topup(&b, &a.ledger, &self.config, owner)?;
        let said = format!("{:?}", (&order.amount, &order.currency, &order.method, order.keep_method));
        if let Some((id, t)) = self.topups.iter().find(|(_, t)| t.key == key) {
            if t.said != said {
                return Err(refused(422, "key_reused", "This key named another top-up."));
            }
            let id = id.clone();
            return ok(&self.topup_answer(&id, base, device));
        }
        let methods = azul_pay_methods::Registry::builtin().map_err(|e| refused(500, "internal", e.to_string()))?;
        let method = orders::method_id(order.method.as_deref());
        if method != "cash" && methods.method(method).is_none() {
            return Err(refused(400, "bad_method", "No such way to pay here."));
        }
        let other = |t: &&Topup| t.account == b.account && t.state != State::Expired && t.order.currency != order.currency;
        if self.topups.values().find(other).is_some() {
            return Err(refused(409, "other_currency", "Another top-up of this account is in another currency."));
        }
        if self.topups.len() >= MOST {
            return Err(refused(429, "full", "The sandbox holds the most top-ups it keeps."));
        }
        self.next += 1;
        let id = format!("tu_{}", self.next);
        let t = Topup::new(b.account, Some(device.to_string()), orders::redeem_code()?, order, key, said, State::Open);
        self.topups.insert(id.clone(), t);
        ok(&self.topup_answer(&id, base, device))
    }

    /// Where a top-up stands, for the machine `device`.
    fn topup_answer(&self, id: &str, base: &str, device: &str) -> Option<TopupAnswer> {
        let t = self.topups.get(id)?;
        let state = match t.state {
            State::Open => "open",
            State::Paid => "paid",
            State::Expired => "expired",
            State::TakenBack => "failed",
        };
        Some(TopupAnswer {
            id: id.to_string(),
            url: format!("{base}/credits/pay/{id}"),
            state: state.to_string(),
            code: (t.state == State::Paid && t.device.as_deref() == Some(device)).then(|| t.code.clone()),
        })
    }

    /// Brings the ledger to what the top-up `id` came to: credits what was paid, takes back what
    /// the provider took back. Asked again it changes nothing.
    fn book(&mut self, id: &str, today: Day) -> Result<(), Refused> {
        self.refund_that_failed(id, today)?;
        let Some(t) = self.topups.get_mut(id) else { return Ok(()) };
        let want = if t.state == State::Paid { t.order.amount.0.saturating_sub(t.back) } else { 0 };
        if want == t.credited {
            return Ok(());
        }
        let source = Source(format!("topup:{id}:{}", t.moves + 1));
        let (event, account) = if want > t.credited {
            (Event::Deposit { source, amount: Micros(want - t.credited) }, t.account.clone())
        } else {
            (Event::Reversal { source, amount: Micros(t.credited - want) }, t.account.clone())
        };
        let (currency, keeps) = (t.order.currency.clone(), t.order.keep_method);
        if let Some(a) = self.accounts.get_mut(&account) {
            a.ledger.take_currency(&currency).map_err(|r| refusal_answer(&r, &currency))?;
            a.keeps_method |= keeps;
        }
        self.apply(&account, event, today)?;
        if let Some(t) = self.topups.get_mut(id) {
            t.credited = want;
            t.moves += 1;
        }
        Ok(())
    }

    fn hold(&mut self, req: &Request<'_>, path: &str, now: u64, today: Day) -> Answer {
        let b: HoldRequest = body(req)?;
        let caller = self.caller(req, path, &b.account, now)?;
        let (device, owner) = orders::machine(&caller)?;
        let source = Source(format!("hold:{}", b.job));
        if let Some(h) = self.holds.values().find(|h| h.account == b.account && self.job_of(h) == b.job) {
            return if h.closed.is_none() { ok(&h.answer) } else { Err(refused(409, "hold_closed", "This job had its hold.")) };
        }
        let currency = self.currency(&b.account)?;
        let prices = self.config.prices_in(&currency).cloned().ok_or_else(|| refused(409, "no_prices", "No prices in this currency."))?;
        if self.holds.len() >= MOST {
            return Err(refused(429, "full", "The sandbox holds the most holds it keeps."));
        }
        let rows = self.apply(&b.account, orders::hold(&b, &prices, device, owner, source)?, today)?;
        let Some(Row { kind: RowKind::Hold { hold, .. }, amount, .. }) = rows.first() else {
            return Err(refused(409, "hold_closed", "This job had its hold."));
        };
        self.next += 1;
        let ticket = Ticket {
            hold: format!("h_{}", self.next),
            cap_micros: amount.0,
            currency: currency.as_str().to_string(),
            class: b.class.clone(),
            cpu_s: prices.cpu_s_for(&b.class, *amount).unwrap_or(0),
            cpu_nanos: prices.class(&b.class).map_or(0, |c| c.nanos_per_cpu_s),
            egress_micros: prices.egress_micros_per_gib,
            expires_at: now + b.lease_s,
        };
        let key = self.ticket.as_ref().ok_or_else(|| refused(500, "internal", "no ticket key"))?;
        let (text, signature) = ticket.sign(key, now).map_err(|e| refused(500, "internal", e))?;
        let answer = HoldAnswer { hold: ticket.hold, cap_micros: ticket.cap_micros, cpu_s: ticket.cpu_s, expires_at: ticket.expires_at, ticket: text, signature };
        self.holds.insert(answer.hold.clone(), Held { account: b.account, id: *hold, class: b.class, answer: answer.clone(), node: None, closed: None });
        ok(&answer)
    }

    /// The job of a hold, from its row.
    fn job_of(&self, h: &Held) -> String {
        let rows = self.accounts.get(&h.account).map(|a| a.rows.as_slice()).unwrap_or_default();
        rows.iter()
            .find_map(|r| match &r.kind {
                RowKind::Hold { hold, job, .. } if *hold == h.id => Some(job.clone()),
                _ => None,
            })
            .unwrap_or_default()
    }

    fn currency(&self, account: &str) -> Result<Currency, Refused> {
        self.accounts.get(account).map(|a| a.ledger.currency().clone()).ok_or_else(|| refused(404, "no_account", "This account is unknown."))
    }

    /// The first node that asks has the job.
    fn start(&mut self, id: &str, node: &str, now: u64) -> Answer {
        let h = self.holds.get_mut(id).ok_or_else(|| refused(404, "no_such_hold", "This hold is unknown."))?;
        if h.closed.is_some() {
            return Err(refused(409, "hold_closed", "This hold is closed."));
        }
        match &h.node {
            Some(_) => orders::closes(h.node.as_deref(), node, true)?,
            None if now > h.answer.expires_at => return Err(refused(409, "lease_over", "The lease of this hold is over.")),
            None => h.node = Some(node.to_string()),
        }
        ok(&StartAnswer { hold: id.to_string(), stop_at: h.answer.expires_at })
    }

    /// Settles with a receipt, or releases with none; `node` is who asks, none for the server
    /// itself when no receipt came.
    fn close(&mut self, id: &str, receipt: Option<(u64, u64)>, node: Option<&str>, today: Day) -> Answer {
        let h = self.holds.get(id).ok_or_else(|| refused(404, "no_such_hold", "This hold is unknown."))?;
        if let Some(by) = node {
            // a closed hold answers its own node about its receipt, and says to others that it is closed
            if h.closed.is_none() || h.node.as_deref().is_some_and(|n| n != by) {
                orders::closes(h.node.as_deref(), by, receipt.is_some())?;
            }
        }
        if let Some((by, answer)) = &h.closed {
            return if *by == receipt { ok(answer) } else { Err(refused(409, "hold_closed", "This hold is closed.")) };
        }
        let (account, hold, class) = (h.account.clone(), h.id, h.class.clone());
        let currency = self.currency(&account)?;
        let event = match receipt {
            Some((cpu_s, egress)) => {
                let cost = orders::run_cost(self.config.prices_in(&currency), &class, cpu_s, egress);
                Event::Settle { source: Source(format!("settle:{id}")), hold, cost }
            }
            None => Event::Release { source: Source(format!("release:{id}")), hold },
        };
        let rows = self.apply(&account, event, today)?;
        let (cost, released) = match rows.first() {
            Some(Row { kind: RowKind::Settle { released, .. }, amount, .. }) => (amount.0, released.0),
            Some(Row { amount, .. }) => (0, amount.0),
            None => (0, 0),
        };
        let answer = SettleAnswer { hold: id.to_string(), currency: currency.as_str().to_string(), cost_micros: cost, released_micros: released };
        if let Some(h) = self.holds.get_mut(id) {
            h.closed = Some((receipt, answer.clone()));
        }
        ok(&answer)
    }

    fn storage(&mut self, req: &Request<'_>, path: &str, now: u64, today: Day) -> Answer {
        self.of_service(req, path, Role::Storage, now)?;
        let b: StorageReport = body(req)?;
        orders::storage(&b)?;
        let a = self.accounts.get_mut(&b.account).ok_or_else(|| refused(404, "no_account", "This account is unknown."))?;
        let key = (b.project.clone(), b.namespace, today);
        if !a.stored.contains_key(&key) && a.stored.keys().filter(|(_, _, d)| *d == today).count() >= orders::MAX_NAMES {
            return Err(orders::too_many_names());
        }
        let most = a.stored.entry(key).or_default();
        *most = (*most).max(b.bytes);
        let prices = orders::prices(&self.config, a.ledger.currency())?;
        let days = per_project(&a.stored);
        let due = orders::storage_due(prices, &b.project, days.iter().map(|((p, d), bytes)| (p.as_str(), *d, *bytes)));
        let mode = a.ledger.storage(&b.project, today, &STORAGE_RULE, due);
        ok(&StorageAnswer { storage: storage_word(mode).to_string() })
    }

    /// Charges the days that are over and counts one more day without credit.
    fn storage_days(&mut self, account: &str, today: Day) {
        let Some(a) = self.accounts.get_mut(account) else { return };
        // without prices the days stay, and are charged once there are some
        if let Ok(prices) = orders::prices(&self.config, a.ledger.currency()).cloned() {
            let over: Vec<_> = per_project(&a.stored).into_iter().filter(|((_, d), _)| *d < today).collect();
            a.stored.retain(|(_, _, d), _| *d >= today);
            for ((project, of), bytes) in over {
                let cost = prices.storage_day(bytes, of.month().days());
                if cost > Micros::ZERO {
                    let source = orders::storage_source(&project, of.0, 0);
                    let _ = self.apply(account, Event::StorageDay { source, of, project, cost }, today);
                }
            }
        }
        if let Some(a) = self.accounts.get_mut(account) {
            a.ledger.count_unpaid_day(today);
        }
    }

    fn refund(&mut self, req: &Request<'_>, path: &str, now: u64, today: Day) -> Answer {
        let b: RefundRequest = body(req)?;
        let caller = self.caller(req, path, &b.account, now)?;
        orders::owner(&caller)?;
        let unknown = || refused(404, "no_such_topup", "This top-up is unknown.");
        let t = self.topups.get(&b.topup).filter(|t| t.account == b.account).ok_or_else(unknown)?;
        let (worth, before) = (Micros(t.credited), t.refund.clone());
        let source = self.request_source(req, path, None, &b.account, now);
        if let Some((by, answer)) = before {
            if by == source {
                return ok(&answer);
            }
            if answer.state != "returned" {
                return Err(orders::refunded(Micros(answer.paid_micros), self.currency(&b.account)?.as_str()));
            }
        }
        let t = self.topups.get(&b.topup).ok_or_else(unknown)?;
        let a = self.accounts.get(&b.account).ok_or_else(unknown)?;
        let split = orders::refund(&b, worth, &a.ledger, &self.config)?;
        let n = t.refunds + 1;
        self.apply(&b.account, Event::Refund { source: Source(format!("refund:{}:{n}", b.topup)), amount: split.amount }, today)?;
        if self.refunds_fail {
            self.apply(&b.account, Event::Returned { source: Source(format!("refund:{}:{n}:back", b.topup)), amount: split.amount }, today)?;
        }
        let answer = RefundAnswer {
            topup: b.topup.clone(),
            amount_micros: split.amount.0,
            paid_micros: split.paid.0,
            fee_micros: split.fee.0,
            state: if self.refunds_fail { "returned" } else { "sent" }.to_string(),
        };
        if let Some(t) = self.topups.get_mut(&b.topup) {
            (t.refund, t.refund_failed, t.refunds) = (Some((source, answer.clone())), false, n);
        }
        ok(&answer)
    }

    /// A refund the provider said did not arrive: its amount is credit again.
    fn refund_that_failed(&mut self, id: &str, today: Day) -> Result<(), Refused> {
        let Some(t) = self.topups.get_mut(id).filter(|t| t.refund_failed) else { return Ok(()) };
        let (n, account) = (t.refunds, t.account.clone());
        let Some((_, answer)) = t.refund.as_mut().filter(|(_, a)| a.state == "sent") else { return Ok(()) };
        answer.state = "returned".to_string();
        let amount = Micros(answer.amount_micros);
        self.apply(&account, Event::Returned { source: Source(format!("refund:{id}:{n}:back")), amount }, today).map(|_| ())
    }

    /// One automatic top-up, when it is due.
    fn auto(&mut self, account: &str, today: Day) {
        let due = self.accounts.get(account).and_then(|a| Some((a.ledger.auto_due(today)?, a.ledger.currency().clone())));
        let Some((amount, currency)) = due else { return };
        self.next += 1;
        let charge = Source(format!("auto:{account}:{}", self.next));
        if self.apply(account, Event::AutoStart { source: charge.clone() }, today).is_err() {
            return;
        }
        let paid = !self.charges_fail;
        if paid {
            let id = format!("tu_{}", self.next);
            let order = Order { amount, currency, method: None, country: None, keep_method: false };
            // nobody ordered it, so nobody is told a code; the credit comes by itself
            let t = Topup::new(account.into(), None, String::new(), order, charge.0.clone(), String::new(), State::Paid);
            self.topups.insert(id.clone(), t);
            let _ = self.book(&id, today);
        }
        let source = Source(format!("{}:end", charge.0));
        let end = if paid { ChargeEnd::Paid } else { ChargeEnd::Failed };
        let _ = self.apply(account, Event::AutoEnd { source, charge, end }, today);
    }

    fn export(&mut self, req: &Request<'_>, path: &str, now: u64) -> Answer {
        let account = self.account_param(req)?;
        let caller = self.caller(req, path, &account, now)?;
        orders::machine(&caller)?;
        let after = match req.query_param("after") {
            Some(a) => a.parse::<u64>().map_err(|_| refused(400, "bad_request", "after is a row number."))?,
            None => 0,
        };
        let a = self.accounts.get(&account).ok_or_else(|| refused(404, "no_account", "This account is unknown."))?;
        let rows: Vec<JournalWire> = a.rows.iter().filter(|r| r.seq > after).take(PAGE).map(journal).collect();
        let last = a.rows.last().map_or(0, |r| r.seq);
        let next = rows.last().map(|r| r.seq).filter(|s| *s < last);
        ok(&ExportPage { account, currency: a.ledger.currency().as_str().to_string(), rows, next })
    }

    fn pay_page(&self, id: &str) -> Answer {
        let Some(t) = self.topups.get(id) else { return Ok(Response::not_found()) };
        let body = format!(
            "<p>Top-up {} of {} {} (TEST)</p><form method=\"post\" action=\"/credits/pay/{}\"><button>Pay (TEST)</button></form>",
            kit::esc(id),
            kit::esc(&t.order.amount.short(azlin_credits::Round::Down)),
            kit::esc(t.order.currency.as_str()),
            kit::esc(id)
        );
        Ok(Response::html(200, kit::single("Credits top-up", SHAPE, &body, "")))
    }

    fn charge(&mut self, req: &Request<'_>, today: Day) -> Answer {
        let v = req.json();
        let text = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let (account, project, job) = (text("account"), text("project"), text("job"));
        let cost = Micros(v.get("cost_micros").and_then(serde_json::Value::as_u64).unwrap_or(0));
        self.open_account(&account)?;
        self.next += 1;
        let source = Source(format!("charge-{}", self.next));
        let hold = Event::Hold { source, job, project, member: None, estimate: cost, factor: HOLD_FACTOR_KNOWN, min: Micros(1) };
        let rows = self.apply(&account, hold, today)?;
        let Some(RowKind::Hold { hold, .. }) = rows.first().map(|r| r.kind.clone()) else {
            return Err(refused(409, "hold_closed", "The hold was a repeat."));
        };
        let source = Source(format!("charge-{}-end", self.next));
        self.apply(&account, Event::Settle { source, hold, cost }, today)?;
        let caller = Caller::Machine { device: String::new(), owner: true };
        ok(&self.status(&account, &caller, today)?)
    }

    fn status(&self, account: &str, caller: &Caller, today: Day) -> Result<CreditsStatus, Refused> {
        let (device, owner) = orders::machine(caller)?;
        let a = self.accounts.get(account).ok_or_else(|| refused(404, "no_account", "This account is unknown."))?;
        let runs = a.rows.iter().rev().filter_map(run).take(MOST_RUNS).collect();
        Ok(status_answer(&a.ledger, today, runs, Viewer { device, owner }, &STORAGE_RULE))
    }
}

/// The path a device signs: with its query.
fn full_path(req: &Request<'_>, path: &str) -> String {
    match req.query {
        Some(q) => format!("{path}?{q}"),
        None => path.to_string(),
    }
}

/// A settled run that cost something.
fn run(r: &Row) -> Option<RunCostWire> {
    match &r.kind {
        RowKind::Settle { job, project, .. } if r.amount > Micros::ZERO => {
            Some(RunCostWire { job: job.clone(), project: project.clone(), cost_micros: r.amount.0, day: r.day.to_string() })
        }
        _ => None,
    }
}

fn journal(r: &Row) -> JournalWire {
    JournalWire {
        seq: r.seq,
        day: r.day.to_string(),
        kind: r.kind.name().to_string(),
        subject: r.kind.subject(),
        amount_micros: r.amount.0,
        balance_micros: r.balance.0,
        held_micros: r.held.0,
        owed_micros: r.owed.0,
    }
}

#[cfg(test)]
#[path = "credits_test.rs"]
mod tests;
