//! A token server with credits on a real SQLite, and a Stripe that answers in its own shapes
//! (sessions, PaymentIntents, refunds) and signs its events, for the credits' tests.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use azlin_contract::credits::TopupAnswer;
use azlin_credits::server::{ticket::TicketKey, Config};
use azlin_credits::testlist::{Payment, World};
use azlin_proto::acme::{AcmeHttp, BoxFut, HttpRequest, Reply};
use serde_json::{json, Value};

use crate::providers::{form_decode, stripe, Mode, Providers, Secrets};
use crate::sqlite_db::{sqlite_service, Sqlite};
use crate::tests::ready;
use crate::{Request, Response, SchedulerToken, Service};

pub(crate) const HOOK: &str = "whsec_credits";

/// What Stripe knows. Amounts are in cents.
#[derive(Default)]
pub(crate) struct State {
    next: u32,
    /// Every session by its id: `(our reference, amount, currency, PaymentIntent)`.
    sessions: BTreeMap<String, (String, i64, String, String)>,
    /// A PaymentIntent's customer and card, when it kept them, and its state.
    intents: BTreeMap<String, (Option<(String, String)>, String)>,
    /// The first answer to each idempotency key.
    answered: BTreeMap<String, (u16, Value)>,
    /// What the first request under each idempotency key said: another one is refused.
    asked: BTreeMap<String, BTreeMap<String, String>>,
    /// Every charge without a payer: `(customer, object)`.
    pub charged: Vec<(String, Value)>,
    /// Events that wait to be sent: type and object.
    pub queue: VecDeque<(String, Value)>,
    /// The bodies of the events that were sent, by session.
    sent: BTreeMap<String, Vec<Vec<u8>>>,
    pub charges: Charges,
    pub refunds: Refunds,
    /// Every refund: `(id, PaymentIntent, cents, metadata, status)`.
    made: Vec<(String, String, i64, Value, &'static str)>,
    /// The customers of the cards payers let us keep, in order.
    pub kept: Vec<String>,
    /// Every dispute by its id.
    pub disputes: BTreeMap<String, Value>,
    /// The idempotency keys of the requests that are being answered.
    in_use: std::collections::BTreeSet<String>,
    /// Every call: method, path and form.
    pub calls: Vec<(String, String, BTreeMap<String, String>)>,
}

/// What becomes of a charge without its payer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Charges {
    #[default]
    Go,
    /// The card says no.
    Declined,
    /// Stripe is down and charges nothing.
    Down,
    /// It is charged, and the answer is lost.
    Lost,
    /// Our key is refused.
    Unauthorized,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Refunds {
    #[default]
    Go,
    /// Refused for good.
    Refused,
    /// The refund is made and its answer is lost.
    Lost,
    /// The request does not arrive.
    Unreachable,
}

#[derive(Clone, Default)]
pub(crate) struct Stripe(pub Arc<Mutex<State>>);

impl State {
    fn id(&mut self, what: &str) -> String {
        self.next += 1;
        format!("{what}_test_{:04}", self.next)
    }

    fn answer(
        &mut self,
        method: &str,
        path: &str,
        form: &BTreeMap<String, String>,
    ) -> (u16, Value) {
        let get = |k: &str| form.get(k).cloned().unwrap_or_default();
        if method == "POST" && path == "/v1/checkout/sessions" {
            let (id, pi) = (self.id("cs"), self.id("pi"));
            let amount: i64 = get("line_items[0][price_data][unit_amount]")
                .parse()
                .expect("an amount");
            let kept = (get("payment_intent_data[setup_future_usage]") == "off_session")
                .then(|| (self.id("cus"), self.id("pm")));
            self.kept.extend(kept.iter().map(|(c, _)| c.clone()));
            self.intents
                .insert(pi.clone(), (kept, "requires_payment_method".into()));
            let reference = get("metadata[provider_ref]");
            self.sessions.insert(
                id.clone(),
                (
                    reference,
                    amount,
                    get("line_items[0][price_data][currency]"),
                    pi,
                ),
            );
            let url = format!("https://checkout.stripe.com/c/pay/{id}");
            return (
                200,
                json!({"id": id, "object": "checkout.session", "url": url, "expires_at": 9_999_999_999i64, "status": "open"}),
            );
        }
        let expired = path
            .strip_prefix("/v1/checkout/sessions/")
            .and_then(|p| p.strip_suffix("/expire"));
        if let Some(id) = expired.filter(|id| method == "POST" && self.sessions.contains_key(*id)) {
            return (
                200,
                json!({"id": id, "object": "checkout.session", "status": "expired"}),
            );
        }
        if method == "POST" && path == "/v1/payment_intents" {
            if self.charges == Charges::Declined {
                return (
                    402,
                    json!({"error": {"type": "card_error", "code": "card_declined", "decline_code": "insufficient_funds"}}),
                );
            }
            let id = self.id("pi");
            self.intents.insert(id.clone(), (None, "succeeded".into()));
            let amount: i64 = get("amount").parse().expect("an amount");
            let o = json!({"id": id, "object": "payment_intent", "amount": amount, "amount_received": amount, "currency": get("currency"),
                "metadata": {"provider_ref": get("metadata[provider_ref]")}, "status": "succeeded"});
            self.queue
                .push_back(("payment_intent.succeeded".into(), o.clone()));
            self.charged.push((get("customer"), o.clone()));
            return (200, o);
        }
        if method == "POST" && path == "/v1/refunds" {
            if self.refunds == Refunds::Refused {
                return (
                    400,
                    json!({"error": {"type": "invalid_request_error", "code": "charge_not_refundable"}}),
                );
            }
            let amount: i64 = get("amount").parse().expect("an amount");
            let meta = json!({"provider_ref": get("metadata[provider_ref]"), "credits_refund": get("metadata[credits_refund]")});
            return (200, self.refund(&get("payment_intent"), amount, meta));
        }
        if let Some(query) = path.strip_prefix("/v1/payment_intents?") {
            let of = query
                .split('&')
                .find_map(|q| q.strip_prefix("customer="))
                .expect("a customer");
            let data: Vec<&Value> = self
                .charged
                .iter()
                .filter(|c| c.0 == of)
                .map(|c| &c.1)
                .collect();
            return (
                200,
                json!({"object": "list", "has_more": false, "data": data}),
            );
        }
        if let Some(query) = path.strip_prefix("/v1/refunds?") {
            let pi = query
                .split('&')
                .find_map(|q| q.strip_prefix("payment_intent="))
                .expect("a PaymentIntent");
            let data: Vec<Value> = self
                .made
                .iter()
                .filter(|m| m.1 == pi)
                .map(refund_object)
                .collect();
            return (
                200,
                json!({"object": "list", "has_more": false, "data": data}),
            );
        }
        if let Some(o) = path
            .strip_prefix("/v1/disputes/")
            .and_then(|id| self.disputes.get(id))
        {
            return (200, o.clone());
        }
        if let Some(id) = path.strip_prefix("/v1/payment_intents/") {
            let id = id.split('?').next().unwrap_or(id);
            if let Some((kept, status)) = self.intents.get(id) {
                let (c, m) = kept
                    .clone()
                    .map_or((Value::Null, Value::Null), |(c, m)| (json!(c), json!(m)));
                return (
                    200,
                    json!({"id": id, "object": "payment_intent", "status": status, "customer": c, "payment_method": m}),
                );
            }
        }
        if let Some(id) = path.strip_prefix("/v1/checkout/sessions/") {
            if let Some((r, amount, currency, _)) = self.sessions.get(id) {
                return (
                    200,
                    json!({"id": id, "object": "checkout.session", "status": "open", "payment_status": "unpaid", "amount_total": amount, "currency": currency, "metadata": {"provider_ref": r}}),
                );
            }
        }
        (
            404,
            json!({"error": {"type": "invalid_request_error", "code": "resource_missing"}}),
        )
    }
}

impl Stripe {
    /// The refund the owner asked for does not arrive; Stripe's object of it.
    pub fn fail_refund(&self) -> Value {
        let mut st = self.0.lock().unwrap();
        let own = st.made.iter_mut().rev();
        let own = own
            .into_iter()
            .find(|m| m.3.get("credits_refund").is_some())
            .expect("a refund the owner asked for");
        own.4 = "failed";
        refund_object(own)
    }

    /// The operator gives `cents` of the one payment back in the dashboard.
    pub fn refund_by_hand(&self, cents: i64) {
        let mut st = self.0.lock().unwrap();
        let pi = st.intents.keys().next().expect("a payment").clone();
        st.refund(&pi, cents, json!({}));
    }

    /// Stripe keeps an idempotency key for a day.
    pub fn forget_keys(&self) {
        let mut st = self.0.lock().unwrap();
        st.answered.clear();
        st.asked.clear();
    }
}

fn refund_object(
    (id, pi, amount, meta, status): &(String, String, i64, Value, &'static str),
) -> Value {
    json!({"id": id, "object": "refund", "payment_intent": pi, "amount": amount, "currency": "eur", "status": status, "metadata": meta})
}

impl State {
    /// Makes a refund and leaves its event waiting.
    fn refund(&mut self, pi: &str, amount: i64, meta: Value) -> Value {
        let id = self.id("re");
        self.made
            .push((id, pi.to_string(), amount, meta, "succeeded"));
        let o = refund_object(self.made.last().expect("made"));
        self.queue.push_back(("refund.created".into(), o.clone()));
        o
    }
}

impl AcmeHttp for Stripe {
    fn send<'a>(&'a self, req: HttpRequest<'a>) -> BoxFut<'a, Result<Reply, String>> {
        let path = req
            .url
            .strip_prefix("https://api.stripe.com")
            .expect("Stripe's API")
            .to_string();
        let body = String::from_utf8(req.body.unwrap_or_default()).expect("a form");
        let form: BTreeMap<String, String> = form_decode(&body).into_iter().collect();
        let key = req
            .headers
            .iter()
            .find(|(k, _)| *k == "Idempotency-Key")
            .map(|(_, v)| v.clone());
        let reply = |status: u16, v: &Value| {
            Ok(Reply {
                status,
                headers: vec![],
                body: serde_json::to_vec(v).unwrap(),
            })
        };
        let refunds = {
            let mut st = self.0.lock().unwrap();
            st.calls
                .push((req.method.to_string(), path.clone(), form.clone()));
            // two requests with one key at once: the second is refused, whatever becomes of the first
            if key.as_ref().is_some_and(|k| !st.in_use.insert(k.clone())) {
                let busy = json!({"error": {"type": "idempotency_error", "code": "idempotency_key_in_use"}});
                return Box::pin(async move { reply(409, &busy) });
            }
            st.refunds
        };
        // long enough for another thread to come in between
        if key.is_some() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let mut st = self.0.lock().unwrap();
        if let Some(k) = &key {
            st.in_use.remove(k);
        }
        let refund = req.method == "POST" && path == "/v1/refunds";
        if refund && refunds == Refunds::Unreachable {
            return Box::pin(async { Err("connection refused".to_string()) });
        }
        let charge = req.method == "POST" && path == "/v1/payment_intents";
        match st.charges {
            Charges::Down if charge || path.starts_with("/v1/payment_intents?") => {
                return Box::pin(
                    async move { reply(503, &json!({"error": {"type": "api_error"}})) },
                );
            }
            Charges::Unauthorized if charge || path.starts_with("/v1/payment_intents?") => {
                let no =
                    json!({"error": {"type": "invalid_request_error", "code": "api_key_expired"}});
                return Box::pin(async move { reply(401, &no) });
            }
            _ => {}
        }
        // a key names one request: with other parameters it is refused
        if let Some(k) = &key {
            if *st.asked.entry(k.clone()).or_insert_with(|| form.clone()) != form {
                let no =
                    json!({"error": {"type": "idempotency_error", "code": "idempotency_error"}});
                return Box::pin(async move { reply(400, &no) });
            }
        }
        let known = key.as_ref().and_then(|k| st.answered.get(k).cloned());
        let (status, answer) = known.unwrap_or_else(|| st.answer(req.method, &path, &form));
        if let Some(k) = key {
            st.answered.insert(k, (status, answer.clone()));
        }
        let lost = refund && refunds == Refunds::Lost || charge && st.charges == Charges::Lost;
        Box::pin(async move {
            if lost {
                Err("the connection was closed".to_string())
            } else {
                reply(status, &answer)
            }
        })
    }
}

/// Stripe's own signature over an event at `now`.
pub(crate) fn hook(body: Vec<u8>, secret: &str, now: i64) -> Request {
    Request {
        method: "POST".into(),
        path: "/v1/webhook/stripe".into(),
        query: None,
        headers: vec![("Stripe-Signature".into(), stripe::sign(secret, now, &body))],
        body,
        client_ip: None,
    }
}

pub(crate) fn secrets() -> Secrets {
    Secrets {
        id: "stripe".into(),
        mode: Mode::Test,
        secret_key: "sk_test_secret".into(),
        webhook_secrets: vec![HOOK.into()],
        public: Some("pk_test_public".into()),
        api_base: None,
        fields_page: None,
        test_clocks: false,
        login: None,
        trans_key: None,
        timeout_secs: None,
        page_hosts: Vec::new(),
        jws_key: None,
        jws_kid: None,
        notify_key: None,
        notify_fingerprint: None,
        methods: vec![],
    }
}

/// The server, its database and its Stripe.
#[derive(Clone)]
pub(crate) struct Server {
    pub svc: Arc<Service<Sqlite>>,
    pub db: Sqlite,
    pub stripe: Stripe,
    ticket: (u16, String),
    events: Arc<Mutex<u32>>,
    clients: Arc<std::sync::atomic::AtomicU32>,
}

impl Server {
    pub fn new(config: &Config) -> Server {
        let (svc, db) = sqlite_service();
        let key = TicketKey::generate().expect("a key");
        {
            let mut cfg = svc.cfg.lock().unwrap();
            cfg.credits = Some(serde_json::to_string(config).expect("settings"));
            cfg.credits_ticket_key = Some(key.to_text().into());
        }
        Server::over(svc, db, key.public())
    }

    /// `svc` on `db` with this Stripe as its provider.
    pub fn over(svc: Service<Sqlite>, db: Sqlite, ticket: (u16, String)) -> Server {
        let stripe = Stripe::default();
        let list = Providers::build(vec![secrets()], false, "http://127.0.0.1:8081")
            .expect("the providers");
        let svc = svc.with_providers(list, Some(Box::new(stripe.clone())));
        Server {
            svc: Arc::new(svc),
            db,
            stripe,
            ticket,
            events: Arc::default(),
            clients: Arc::default(),
        }
    }

    pub fn handle(
        &self,
        method: &str,
        path: &str,
        headers: &[(String, String)],
        body: &[u8],
        now: u64,
    ) -> Response {
        let (path, query) = path
            .split_once('?')
            .map_or((path, None), |(p, q)| (p, Some(q.to_string())));
        // each from an address of its own: the limit for one address has its own tests
        let n = self
            .clients
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let client_ip = Some(std::net::Ipv4Addr::from(0x0a00_0000 + n).to_string());
        let req = Request {
            method: method.into(),
            path: path.into(),
            query,
            headers: headers.to_vec(),
            body: body.to_vec(),
            client_ip,
        };
        ready(self.svc.handle(req, now as i64))
    }

    /// Stripe's event of type `kind` about `object`.
    pub fn event(&self, kind: &str, object: &Value, now: u64) -> Vec<u8> {
        let mut n = self.events.lock().unwrap();
        *n += 1;
        serde_json::to_vec(&json!({"id": format!("evt_{:05}", *n), "created": now, "type": kind, "data": {"object": object}})).unwrap()
    }

    pub fn deliver(&self, body: &[u8], now: u64) -> u16 {
        ready(
            self.svc
                .handle(hook(body.to_vec(), HOOK, now as i64), now as i64),
        )
        .status
    }

    /// The events Stripe's own calls left waiting.
    pub fn deliver_queue(&self, now: u64) {
        loop {
            let Some((kind, object)) = self.stripe.0.lock().unwrap().queue.pop_front() else {
                return;
            };
            let body = self.event(&kind, &object, now);
            assert_eq!(self.deliver(&body, now), 200, "{kind}");
        }
    }

    /// The session behind a top-up's page.
    pub fn session(&self, topup: &TopupAnswer) -> (String, String, i64, String, String) {
        let id = topup.url.rsplit('/').next().expect("a session").to_string();
        let st = self.stripe.0.lock().unwrap();
        let (r, amount, currency, pi) = st
            .sessions
            .get(&id)
            .unwrap_or_else(|| panic!("no session {id:?}"))
            .clone();
        (id, r, amount, currency, pi)
    }

    /// The two events of a paid session.
    pub fn paid_events(
        &self,
        topup: &TopupAnswer,
        cents: i64,
        currency: &str,
        now: u64,
    ) -> Vec<Vec<u8>> {
        let (id, r, _, _, pi) = self.session(topup);
        let meta = json!({"provider_ref": r});
        let session = json!({"id": id, "object": "checkout.session", "payment_intent": pi, "amount_total": cents, "currency": currency, "payment_status": "paid", "status": "complete", "metadata": meta});
        let intent = json!({"id": pi, "object": "payment_intent", "amount": cents, "amount_received": cents, "currency": currency, "metadata": meta});
        vec![
            self.event("checkout.session.completed", &session, now),
            self.event("payment_intent.succeeded", &intent, now),
        ]
    }

    pub fn tick(&self, now: u64) {
        let turn = || ready(self.svc.tick(now as i64, &SchedulerToken::scheduler()));
        turn();
        self.deliver_queue(now);
        turn();
    }
}

impl Server {
    /// One turn of the whole tick, as the cron runs it.
    pub fn svc_tick(&self, now: u64) {
        ready(self.svc.tick(now as i64, &SchedulerToken::scheduler()));
    }

    /// The credits' part of the tick alone, without its lease; what it wants said.
    pub fn credits_tick(&self, now: u64) -> Vec<String> {
        ready(crate::credits_tick::run(
            &self.svc,
            azlin_proto::units::UnixSecs::new(now as i64),
        ))
    }

    /// The pages Stripe made.
    pub fn sessions(&self) -> usize {
        self.stripe.0.lock().unwrap().sessions.len()
    }

    /// The refunds Stripe made that stand: `(cents, whether the owner asked for it)`.
    pub fn refunds(&self) -> Vec<(i64, bool)> {
        let st = self.stripe.0.lock().unwrap();
        st.made
            .iter()
            .filter(|m| m.4 != "failed")
            .map(|m| (m.2, m.3.get("credits_refund").is_some()))
            .collect()
    }

    /// The charges Stripe made without a payer.
    pub fn charges(&self) -> usize {
        self.stripe.0.lock().unwrap().charged.len()
    }

    /// How Stripe answers from now on.
    pub fn charges_are(&self, how: Charges) {
        self.stripe.0.lock().unwrap().charges = how;
    }

    pub fn refunds_are(&self, how: Refunds) {
        self.stripe.0.lock().unwrap().refunds = how;
    }

    /// The event of a dispute about the whole of a top-up.
    pub fn dispute(&self, topup: &str, now: u64) -> Vec<u8> {
        self.dispute_event(topup, "charge.dispute.created", "needs_response", now)
    }

    /// The event `kind` of a top-up's one dispute, which stands at `status`.
    pub fn dispute_event(&self, topup: &str, kind: &str, status: &str, now: u64) -> Vec<u8> {
        let id = self.dispute_stands(topup, status);
        let o = self.stripe.0.lock().unwrap().disputes[&id].clone();
        self.event(kind, &o, now)
    }

    /// Puts the dispute of a top-up at `status`; its id.
    pub fn dispute_stands(&self, topup: &str, status: &str) -> String {
        let (_, _, cents, currency, pi) = self.session(&self.page_of(topup));
        let id = format!("du_{pi}");
        let o = json!({"id": id, "object": "dispute", "payment_intent": pi, "amount": cents, "currency": currency, "reason": "fraudulent", "status": status});
        self.stripe.0.lock().unwrap().disputes.insert(id.clone(), o);
        id
    }

    /// The checkout of a top-up.
    pub fn checkout(&self, topup: &str) -> String {
        let sql = format!("select checkout_id from credit_topups where topup = '{topup}'");
        self.db
            .column(&sql)
            .first()
            .cloned()
            .flatten()
            .expect("a checkout")
    }

    /// The token master is replaced at `at`, as `azctl secrets rotate` does it: generation 1 vouched for
    /// by generation 0 in the database, and the server holds both. Thirteen hours later the first one
    /// counts for nothing.
    pub fn rotate(&self, at: u64) {
        use azlin_proto::master::{GenerationRow, MasterKey};
        let (old, new) = (MasterKey::new(0, [7; 32]), MasterKey::new(1, [9; 32]));
        let at = at as i64;
        for g in [
            GenerationRow::root(&old, at - 365 * 86_400),
            GenerationRow::vouched(&old, &new, at),
        ] {
            let vouch = g
                .vouch
                .as_deref()
                .map_or("null".into(), |v| format!("'{v}'"));
            let by = g.vouched_by.map_or("null".into(), |v| v.to_string());
            self.db.exec(&format!(
                "insert or ignore into master_generations(gen, pubkey, vouched_by, vouch, activated_at, created_at) values({}, '{}', {by}, {vouch}, {}, {})",
                g.gen, g.pubkey, g.activated_at, g.activated_at
            ));
        }
        self.masters(&[(1, 9), (0, 7)]);
    }

    /// The token masters the server holds from now on: generation and fill byte, newest first.
    pub fn masters(&self, held: &[(u32, u8)]) {
        let mut cfg = self.svc.cfg.lock().unwrap();
        cfg.token_masters = held
            .iter()
            .map(|(gen, fill)| {
                azlin_proto::master::MasterKey::new(*gen, [*fill; 32])
                    .entry()
                    .into()
            })
            .collect();
    }
}

impl World for Server {
    fn call(
        &mut self,
        method: &str,
        path: &str,
        headers: &[(String, String)],
        body: &[u8],
        now_s: u64,
    ) -> (u16, Vec<u8>) {
        let r = self.handle(method, path, headers, body, now_s);
        (r.status, r.body)
    }

    fn payment(&mut self, topup: &TopupAnswer, what: Payment, now_s: u64) {
        let page = if topup.url.is_empty() {
            self.page_of(&topup.id)
        } else {
            topup.clone()
        };
        let (id, r, cents, currency, pi) = self.session(&page);
        let meta = json!({"provider_ref": r});
        let send = |bodies: Vec<Vec<u8>>| {
            for b in &bodies {
                assert_eq!(
                    self.deliver(b, now_s),
                    200,
                    "{what:?}: {}",
                    String::from_utf8_lossy(b)
                );
            }
            bodies
        };
        match what {
            Payment::Paid => {
                let sent = send(self.paid_events(&page, cents, &currency, now_s));
                self.stripe.0.lock().unwrap().sent.insert(id, sent);
            }
            Payment::PaidAgain => {
                let again = self
                    .stripe
                    .0
                    .lock()
                    .unwrap()
                    .sent
                    .get(&id)
                    .cloned()
                    .expect("events that were sent");
                send(again);
            }
            Payment::Short => {
                send(self.paid_events(&page, cents - 1, &currency, now_s));
            }
            Payment::OtherCurrency => {
                let other = if currency == "eur" { "usd" } else { "eur" };
                send(self.paid_events(&page, cents, other, now_s));
            }
            Payment::Forged => {
                for b in self.paid_events(&page, cents, &currency, now_s) {
                    let r = ready(
                        self.svc
                            .handle(hook(b, "whsec_guess", now_s as i64), now_s as i64),
                    );
                    assert!((400..500).contains(&r.status), "{}", r.status);
                }
            }
            Payment::Failed => {
                let o = json!({"id": pi, "object": "payment_intent", "amount": cents, "currency": currency, "metadata": meta, "last_payment_error": {"code": "card_declined", "decline_code": "insufficient_funds"}});
                send(vec![self.event("payment_intent.payment_failed", &o, now_s)]);
            }
            Payment::Expired => {
                let o = json!({"id": id, "object": "checkout.session", "status": "expired", "payment_status": "unpaid", "amount_total": cents, "currency": currency, "metadata": meta});
                send(vec![self.event("checkout.session.expired", &o, now_s)]);
            }
            Payment::TakenBack => {
                let o = json!({"id": format!("du_{pi}"), "object": "dispute", "payment_intent": pi, "amount": cents, "currency": currency, "reason": "fraudulent", "status": "needs_response"});
                send(vec![self.event("charge.dispute.created", &o, now_s)]);
            }
            Payment::QuarterBack => {
                // in the dashboard: it names no reference of ours
                self.stripe
                    .0
                    .lock()
                    .unwrap()
                    .refund(&pi, cents / 4, json!({}));
                self.deliver_queue(now_s);
            }
            Payment::RefundFailed => {
                let o = self.stripe.fail_refund();
                send(vec![self.event("refund.failed", &o, now_s)]);
            }
        }
    }

    fn charges_succeed(&mut self, yes: bool) {
        self.stripe.0.lock().unwrap().charges = if yes { Charges::Go } else { Charges::Declined };
    }

    fn refunds_go(&mut self, yes: bool) {
        self.stripe.0.lock().unwrap().refunds = if yes { Refunds::Go } else { Refunds::Refused };
    }

    fn tick(&mut self, now_s: u64) {
        Server::tick(self, now_s);
    }

    fn ticket_key(&self) -> (u16, String) {
        self.ticket.clone()
    }
}

impl Server {
    /// The page of a top-up whose answer does not carry it any more.
    fn page_of(&self, id: &str) -> TopupAnswer {
        let sql = format!("select c.provider_session from credit_topups t join checkouts c on c.id = t.checkout_id where t.topup = '{id}'");
        let session = self
            .db
            .column(&sql)
            .first()
            .cloned()
            .flatten()
            .expect("a session");
        TopupAnswer {
            id: id.into(),
            url: format!("x/{session}"),
            state: String::new(),
            code: None,
        }
    }
}
