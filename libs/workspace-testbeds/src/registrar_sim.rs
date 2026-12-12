//! The Cloudflare Registrar API as a simulator, written from the public documentation
//! (`developers.cloudflare.com/registrar/registrar-api` and the API reference of Create Registration):
//! `domain-check`, `registrations` with `Prefer: respond-async`, the status poll and the
//! registration by name. It keeps a catalog of names, an account (payment method, default contact,
//! the agreement, a balance) and a LEDGER of what it charged. **Only this simulator ever
//! "spends"**: no test of the app talks to a real registrar, and the ledger is how a test proves
//! that one purchase was charged once.
//!
//! Simulated from the public documentation of Cloudflare, 2026-12-09. Not checked against the live
//! service. Where it differs from the real one (the README repeats this list):
//!
//! - The documentation names no error code for "no payment method", "no default contact", "the
//!   agreement was not accepted" and "not enough funds". The simulator answers `400` with codes
//!   and texts it invented, so the app must not depend on a code for them (it matches words, and
//!   falls back to Cloudflare's own text).
//! - The key of the premium fee acknowledgement is not documented. The simulator wants the key it
//!   is told ([`RegistrarSim::set_premium_key`], default `premium_fee`) inside `acknowledgements`.
//! - A registration is charged when its status becomes `succeeded` (the documentation says
//!   "billed to the default payment profile" on success).
//! - How long a registration takes is a number of status polls ([`Plan::polls_until_done`]); there
//!   is no wall clock. The `10 second` wait window of the real service is [`Plan::ignore_prefer`].
//! - A name is registered for a year from the simulator's clock; the real service uses the
//!   extension's minimum term.
//! - There is no rate limit unless a test asks for one ([`RegistrarSim::reject_next`]).

use std::sync::{Arc, Mutex};

use azul_storage::transport::{HttpCall, HttpReply, Method};
use serde_json::{json, Value};

use crate::net::json_reply;

/// What a name is in the catalog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Offer {
    /// A standard name: the price of the first period and of a renewal, as strings.
    Standard { currency: String, registration: String, renewal: String },
    /// A premium name.
    Premium { currency: String, registration: String, renewal: String },
    /// `reason: domain_unavailable`.
    Taken,
    /// `reason: extension_not_supported_via_api`.
    NotViaApi,
    /// `reason: extension_not_supported`.
    NotSupported,
    /// `reason: extension_disallows_registration`.
    NotAllowed,
}

/// How a registration ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Terminal {
    Succeeded,
    Failed { code: String, message: String },
    ActionRequired,
    Blocked,
}

/// What the next register call does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The registration finishes after this many status polls that still say `in_progress`.
    pub polls_until_done: u32,
    /// How it ends.
    pub terminal: Terminal,
    /// The service ignores `Prefer: respond-async` and, when the registration is done at once
    /// (`polls_until_done` is 0), answers `201` with the result. RFC 7240 allows a server to
    /// ignore a preference.
    pub ignore_prefer: bool,
    /// The registration is made and charged on the way, and the answer is `500`: the app must
    /// not call again.
    pub server_error_after_processing: bool,
}

impl Default for Plan {
    fn default() -> Plan {
        Plan { polls_until_done: 2, terminal: Terminal::Succeeded, ignore_prefer: false, server_error_after_processing: false }
    }
}

/// One thing the simulator charged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Charge {
    pub name: String,
    pub currency: String,
    pub amount: String,
}

#[derive(Clone, Debug)]
struct Reg {
    name: String,
    created_at: String,
    expires_at: String,
    polls_left: u32,
    terminal: Terminal,
    price: Option<(String, String)>,
    finished: bool,
}

#[derive(Clone, Debug)]
struct Rejection {
    status: u16,
    code: u64,
    message: String,
}

struct State {
    account_id: String,
    account_name: String,
    catalog: Vec<(String, Offer)>,
    payment_method: bool,
    contact: bool,
    agreement: bool,
    /// Millionths of a unit the account may still spend; `None`: no limit.
    balance: Option<u64>,
    domain_limit: Option<usize>,
    plan: Plan,
    registrations: Vec<Reg>,
    charges: Vec<Charge>,
    register_calls: Vec<String>,
    check_calls: Vec<Vec<String>>,
    now: String,
    premium_key: String,
    reject: Vec<Rejection>,
}

/// The Registrar of one account. Clones share the same state.
#[derive(Clone)]
pub struct RegistrarSim {
    state: Arc<Mutex<State>>,
}

impl Default for RegistrarSim {
    fn default() -> RegistrarSim {
        RegistrarSim::new()
    }
}

/// An account number the simulator uses unless told another.
pub const ACCOUNT_ID: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

impl RegistrarSim {
    /// An account that can pay, with a default contact and the agreement accepted, and an empty
    /// catalog.
    #[must_use]
    pub fn new() -> RegistrarSim {
        RegistrarSim {
            state: Arc::new(Mutex::new(State {
                account_id: ACCOUNT_ID.to_string(),
                account_name: "Acme".to_string(),
                catalog: Vec::new(),
                payment_method: true,
                contact: true,
                agreement: true,
                balance: None,
                domain_limit: None,
                plan: Plan::default(),
                registrations: Vec::new(),
                charges: Vec::new(),
                register_calls: Vec::new(),
                check_calls: Vec::new(),
                now: "2026-12-09T10:00:00Z".to_string(),
                premium_key: "premium_fee".to_string(),
                reject: Vec::new(),
            })),
        }
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        let mut guard = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&mut guard)
    }

    /// The account number the routes answer for.
    #[must_use]
    pub fn account_id(&self) -> String {
        self.with(|s| s.account_id.clone())
    }

    /// `name` is for sale at `price` (USD, the same for a renewal).
    pub fn sell(&self, name: &str, price: &str) {
        self.offer(name, Offer::Standard { currency: "USD".to_string(), registration: price.to_string(), renewal: price.to_string() });
    }

    /// `name` has this offer.
    pub fn offer(&self, name: &str, offer: Offer) {
        let name = name.to_ascii_lowercase();
        self.with(|s| {
            s.catalog.retain(|(n, _)| *n != name);
            s.catalog.push((name, offer));
        });
    }

    /// A premium name at `price` (USD).
    pub fn sell_premium(&self, name: &str, price: &str) {
        self.offer(name, Offer::Premium { currency: "USD".to_string(), registration: price.to_string(), renewal: price.to_string() });
    }

    /// The price of a name for sale changes.
    pub fn reprice(&self, name: &str, price: &str) {
        let name = name.to_ascii_lowercase();
        self.with(|s| {
            for (n, offer) in &mut s.catalog {
                if *n == name {
                    if let Offer::Standard { registration, renewal, .. } | Offer::Premium { registration, renewal, .. } = offer {
                        *registration = price.to_string();
                        *renewal = price.to_string();
                    }
                }
            }
        });
    }

    /// The account has no payment method.
    pub fn no_payment_method(&self) {
        self.with(|s| s.payment_method = false);
    }

    /// The account has no default contact.
    pub fn no_default_contact(&self) {
        self.with(|s| s.contact = false);
    }

    /// The Domain Registration Agreement was not accepted.
    pub fn agreement_not_accepted(&self) {
        self.with(|s| s.agreement = false);
    }

    /// The account may spend only `units` (whole units of any currency) in all.
    pub fn limit_balance(&self, units: u64) {
        self.with(|s| s.balance = Some(units * 1_000_000));
    }

    /// The account may hold at most `n` registrations (`Domain limit reached`).
    pub fn limit_domains(&self, n: usize) {
        self.with(|s| s.domain_limit = Some(n));
    }

    /// What the next register calls do.
    pub fn plan(&self, plan: Plan) {
        self.with(|s| s.plan = plan);
    }

    /// The key the simulator wants in `acknowledgements` for a premium name.
    pub fn set_premium_key(&self, key: &str) {
        self.with(|s| s.premium_key = key.to_string());
    }

    /// The date the simulator stamps registrations with (`2026-12-09T10:00:00Z`).
    pub fn set_now(&self, iso: &str) {
        self.with(|s| s.now = iso.to_string());
    }

    /// The next register call is refused with `status`, `code` and `message`, before anything is
    /// registered or charged.
    pub fn reject_next(&self, status: u16, code: u64, message: &str) {
        self.with(|s| s.reject.push(Rejection { status, code, message: message.to_string() }));
    }

    /// Everything the simulator charged. A test that says "bought once" reads this.
    #[must_use]
    pub fn ledger(&self) -> Vec<Charge> {
        self.with(|s| s.charges.clone())
    }

    /// The names of every register call that reached the simulator, in order.
    #[must_use]
    pub fn register_calls(&self) -> Vec<String> {
        self.with(|s| s.register_calls.clone())
    }

    /// The names of every domain-check, one list per call.
    #[must_use]
    pub fn check_calls(&self) -> Vec<Vec<String>> {
        self.with(|s| s.check_calls.clone())
    }

    /// The names that are registered or being registered.
    #[must_use]
    pub fn registered(&self) -> Vec<String> {
        self.with(|s| s.registrations.iter().map(|r| r.name.clone()).collect())
    }

    /// The accounts of `GET /accounts`.
    #[must_use]
    pub fn accounts_body(&self) -> Value {
        self.with(|s| json!([{ "id": s.account_id, "name": s.account_name }]))
    }

    /// Answers a call under `/accounts/{id}/registrar/...`; `rest` is what follows `registrar/`.
    pub fn handle(&self, call: &HttpCall, rest: &[&str]) -> HttpReply {
        self.with(|s| route(s, call, rest))
    }
}

fn failure(status: u16, code: u64, message: &str) -> HttpReply {
    json_reply(status, &json!({ "success": false, "errors": [{ "code": code, "message": message }], "messages": [], "result": null }))
}

fn success(status: u16, result: &Value) -> HttpReply {
    json_reply(status, &json!({ "success": true, "errors": [], "messages": [], "result": result }))
}

/// The same date one year later (`2026-12-09T10:00:00Z` to `2027-12-09T10:00:00Z`).
fn a_year_later(iso: &str) -> String {
    let year: u32 = iso.get(..4).and_then(|y| y.parse().ok()).unwrap_or(2026);
    format!("{}{}", year + 1, iso.get(4..).unwrap_or_default())
}

fn offer_json(name: &str, offer: &Offer) -> Value {
    match offer {
        Offer::Standard { currency, registration, renewal } => json!({
            "name": name, "registrable": true, "tier": "standard",
            "pricing": { "currency": currency, "registration_cost": registration, "renewal_cost": renewal }
        }),
        Offer::Premium { currency, registration, renewal } => json!({
            "name": name, "registrable": true, "tier": "premium",
            "pricing": { "currency": currency, "registration_cost": registration, "renewal_cost": renewal }
        }),
        Offer::Taken => json!({ "name": name, "registrable": false, "reason": "domain_unavailable" }),
        Offer::NotViaApi => json!({ "name": name, "registrable": false, "reason": "extension_not_supported_via_api" }),
        Offer::NotSupported => json!({ "name": name, "registrable": false, "reason": "extension_not_supported" }),
        Offer::NotAllowed => json!({ "name": name, "registrable": false, "reason": "extension_disallows_registration" }),
    }
}

fn status_body(reg: &Reg, account: &str, state: &str) -> Value {
    let base = format!("/accounts/{account}/registrar/registrations/{}", reg.name);
    let mut body = json!({
        "domain_name": reg.name, "state": state, "completed": matches!(state, "succeeded" | "failed"),
        "created_at": reg.created_at, "updated_at": reg.created_at,
        "links": { "self": format!("{base}/registration-status"), "resource": base }
    });
    if state == "succeeded" {
        body["context"] = json!({ "registration": {
            "domain_name": reg.name, "status": "active", "created_at": reg.created_at, "expires_at": reg.expires_at,
            "auto_renew": false, "privacy_mode": "redaction", "locked": true
        }});
    }
    if state == "failed" {
        if let Terminal::Failed { code, message } = &reg.terminal {
            body["error"] = json!({ "code": code, "message": message });
        }
    }
    body
}

fn route(s: &mut State, call: &HttpCall, rest: &[&str]) -> HttpReply {
    match (call.method, rest) {
        (Method::Post, ["domain-check"]) => domain_check(s, &call.body),
        (Method::Post, ["registrations"]) => register(s, call),
        (Method::Get, ["registrations", name, "registration-status"]) => status(s, name),
        (Method::Get, ["registrations", name]) => registration(s, name),
        _ => failure(404, 7000, "No route for that URI."),
    }
}

fn domain_check(s: &mut State, body: &[u8]) -> HttpReply {
    let Ok(body) = serde_json::from_slice::<Value>(body) else { return failure(400, 9207, "Request body is invalid.") };
    let names: Vec<String> = body.get("domains").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_ascii_lowercase).collect()).unwrap_or_default();
    if names.is_empty() || names.len() > 20 {
        return failure(400, 10_000, "Between 1 and 20 domains are allowed.");
    }
    s.check_calls.push(names.clone());
    let answers: Vec<Value> = names
        .iter()
        .map(|name| match s.catalog.iter().find(|(n, _)| n == name) {
            Some((_, offer)) => offer_json(name, offer),
            None => offer_json(name, &Offer::Taken),
        })
        .collect();
    success(200, &json!({ "domains": answers }))
}

fn register(s: &mut State, call: &HttpCall) -> HttpReply {
    let Ok(body) = serde_json::from_slice::<Value>(&call.body) else { return failure(400, 9207, "Request body is invalid.") };
    let name = body.get("domain_name").and_then(Value::as_str).unwrap_or_default().to_ascii_lowercase();
    s.register_calls.push(name.clone());
    if !s.reject.is_empty() {
        let rejection = s.reject.remove(0);
        let mut reply = failure(rejection.status, rejection.code, &rejection.message);
        if rejection.status == 429 {
            reply.headers.push(("Retry-After".to_string(), "5".to_string()));
        }
        return reply;
    }
    if name.is_empty() {
        return failure(400, 10_001, "domain_name is required.");
    }
    if !s.agreement {
        return failure(400, 10_101, "The Domain Registration Agreement has not been accepted.");
    }
    if !s.payment_method {
        return failure(400, 10_102, "There is no payment method on this account.");
    }
    if body.get("contacts").and_then(|c| c.get("registrant")).is_none() && !s.contact {
        return failure(400, 10_103, "A registrant contact is required.");
    }
    let Some(offer) = s.catalog.iter().find(|(n, _)| *n == name).map(|(_, o)| o.clone()) else {
        return failure(400, 10_104, "The domain is not available.");
    };
    let price = match &offer {
        Offer::Standard { currency, registration, .. } => (currency.clone(), registration.clone()),
        Offer::Premium { currency, registration, .. } => {
            let acknowledged = body.get("acknowledgements").and_then(|a| a.get(&s.premium_key)).and_then(Value::as_bool) == Some(true);
            if !acknowledged {
                return failure(400, 10_105, "This premium domain needs a fee acknowledgement.");
            }
            (currency.clone(), registration.clone())
        }
        _ => return failure(400, 10_104, "The domain is not available."),
    };
    if body.get("years").and_then(Value::as_u64).is_some_and(|y| !(1..=10).contains(&y)) {
        return failure(400, 10_106, "years must be between 1 and 10.");
    }
    if s.registrations.iter().any(|r| r.name == name) {
        return failure(409, 10_107, "A registration for this domain already exists.");
    }
    if s.domain_limit.is_some_and(|limit| s.registrations.len() >= limit) {
        return failure(400, 10_000, "Domain limit reached");
    }
    let amount = price.1.parse::<f64>().map_or(0, |v| (v * 1_000_000.0).round() as u64);
    if s.balance.is_some_and(|balance| balance < amount) {
        return failure(400, 10_108, "Insufficient funds.");
    }
    let prefer_async = call.headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("prefer") && v.to_ascii_lowercase().contains("respond-async"));
    let plan = s.plan.clone();
    let mut reg = Reg {
        name: name.clone(),
        created_at: s.now.clone(),
        expires_at: a_year_later(&s.now),
        polls_left: plan.polls_until_done,
        terminal: plan.terminal.clone(),
        price: Some(price),
        finished: false,
    };
    let account = s.account_id.clone();
    // the service answers at once with the result when it is done and the preference is ignored
    let at_once = plan.polls_until_done == 0 && (plan.ignore_prefer || !prefer_async);
    let state = if at_once { finish(s, &mut reg) } else { "in_progress".to_string() };
    let body = status_body(&reg, &account, &state);
    s.registrations.push(reg);
    if plan.server_error_after_processing {
        // the registration is made, and the answer is an error
        return failure(500, 7003, "Internal error.");
    }
    if at_once && state == "succeeded" {
        return success(201, &body);
    }
    let mut reply = success(202, &body);
    if prefer_async {
        reply.headers.push(("Preference-Applied".to_string(), "respond-async".to_string()));
    }
    reply
}

/// The state a registration ends in, and the charge when it succeeded.
fn finish(s: &mut State, reg: &mut Reg) -> String {
    if reg.finished {
        return state_name(&reg.terminal).to_string();
    }
    reg.finished = true;
    if reg.terminal == Terminal::Succeeded {
        if let Some((currency, amount)) = reg.price.clone() {
            let micros = amount.parse::<f64>().map_or(0, |v| (v * 1_000_000.0).round() as u64);
            if let Some(balance) = s.balance.as_mut() {
                *balance = balance.saturating_sub(micros);
            }
            s.charges.push(Charge { name: reg.name.clone(), currency, amount });
        }
    }
    state_name(&reg.terminal).to_string()
}

fn state_name(terminal: &Terminal) -> &'static str {
    match terminal {
        Terminal::Succeeded => "succeeded",
        Terminal::Failed { .. } => "failed",
        Terminal::ActionRequired => "action_required",
        Terminal::Blocked => "blocked",
    }
}

fn status(s: &mut State, name: &str) -> HttpReply {
    let name = name.to_ascii_lowercase();
    let Some(at) = s.registrations.iter().position(|r| r.name == name) else {
        return failure(404, 10_109, "No registration for this domain.");
    };
    let account = s.account_id.clone();
    let mut reg = s.registrations[at].clone();
    let state = if reg.polls_left > 0 {
        reg.polls_left -= 1;
        "in_progress".to_string()
    } else {
        finish(s, &mut reg)
    };
    let body = status_body(&reg, &account, &state);
    s.registrations[at] = reg;
    success(200, &body)
}

fn registration(s: &mut State, name: &str) -> HttpReply {
    let name = name.to_ascii_lowercase();
    match s.registrations.iter().find(|r| r.name == name && r.finished && r.terminal == Terminal::Succeeded) {
        Some(reg) => success(
            200,
            &json!({ "domain_name": reg.name, "status": "active", "created_at": reg.created_at, "expires_at": reg.expires_at, "auto_renew": false, "privacy_mode": "redaction", "locked": true }),
        ),
        None => failure(404, 10_109, "No registration for this domain."),
    }
}

#[cfg(test)]
#[path = "registrar_sim_test.rs"]
mod registrar_sim_test;

#[cfg(test)]
#[path = "registrar_poll_test.rs"]
mod registrar_poll_test;
