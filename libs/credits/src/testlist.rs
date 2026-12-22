//! The cases the token server and its stand-in in the payment sandbox both run (feature
//! `testlist`). A case talks to a [`World`] by the wire only, as azci and a node do, and says what
//! the payment provider does; so the stand-in answers like the server, or its tests fail.
//!
//! Each case gets a world of its own. [`run`] runs them all and panics with the case's name.

use azlin_contract::credits::{
    signed_message, AutoRequest, CreditsRefusal, CreditsStatus, DevicesRequest, ExportPage, HoldAnswer, HoldRequest,
    LimitChange, RedeemRequest, RefundAnswer, RefundRequest, ReleaseRequest, SettleAnswer, SettleRequest, StartAnswer,
    StartRequest, StorageAnswer, StorageReport, TopupAnswer, TopupOrder, DEVICES_DOMAIN, DEVICE_HEADER, SIGNATURE_HEADER, SIGN_DOMAIN, TIME_HEADER,
};
use azul_crypto::{
    policy::Policy,
    registry::SUITE_STRONG_1024,
    rng::OsRng,
    sig::{self, SigningKeys},
};
use serde::{de::DeserializeOwned, Serialize};

use crate::{
    audit::{Line, Sum},
    server::{
        config::{Config, RefundFee, Role, Service, RECEIPT_S},
        hex,
        roster::network_id,
        ticket::Ticket,
    },
    ClassPrice, Prices,
};

/// Noon of 19 December 2026, UTC.
pub const NOON: u64 = 1_797_681_600;
const DAY_S: u64 = 86_400;
const CLASS: &str = "linux-x86-64";
/// What a CPU second costs in the list's prices, in micro-units.
const CPU_S: u64 = 1000;

/// What the payment provider does with a top-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Payment {
    /// The whole amount arrived.
    Paid,
    /// The provider sends the event of the payment once more, as it was.
    PaidAgain,
    /// One cent less than the top-up arrived.
    Short,
    /// The number is right and the currency is another one.
    OtherCurrency,
    /// An event of a full payment that the provider did not sign.
    Forged,
    /// The attempt failed.
    Failed,
    /// The page ran out.
    Expired,
    /// The payer's bank took the whole payment back.
    TakenBack,
    /// The operator gave a quarter of the payment back at the provider.
    QuarterBack,
    /// The refund the owner asked for did not arrive after all, and the money is Azlin's again.
    RefundFailed,
}

/// A server with credits, its payment provider, and nothing else.
pub trait World {
    /// One request: status and body.
    fn call(&mut self, method: &str, path: &str, headers: &[(String, String)], body: &[u8], now_s: u64) -> (u16, Vec<u8>);
    /// The provider's side of the top-up whose page is `url`.
    fn payment(&mut self, topup: &TopupAnswer, what: Payment, now_s: u64);
    /// What the provider answers the next automatic charges.
    fn charges_succeed(&mut self, yes: bool);
    /// Whether the provider takes the next refunds or refuses them for good.
    fn refunds_go(&mut self, yes: bool);
    /// The server's periodic work.
    fn tick(&mut self, now_s: u64);
    /// The public half of the ticket key: suite and hex.
    fn ticket_key(&self) -> (u16, String);
}

/// Makes the world of one case with these settings.
pub type Make<'a> = &'a dyn Fn(&Config) -> Box<dyn World>;

struct Machine {
    id: String,
    keys: SigningKeys,
}

impl Machine {
    fn new(digit: char) -> Machine {
        let (_, keys) = sig::sig_keygen(SUITE_STRONG_1024, &mut OsRng).expect("a key");
        Machine { id: digit.to_string().repeat(64), keys }
    }
    fn public(&self) -> String {
        hex(&self.keys.verify_keys().to_bytes())
    }
    fn sign(&self, domain: &str, message: &[u8], now_s: u64) -> String {
        let policy = Policy::strongest().at(now_s);
        hex(&sig::sign(&policy, &self.keys, domain, message, &mut OsRng).expect("signed").to_bytes())
    }
}

/// A network with its account: the owner key, the owner's machine and a member's, and the
/// machines of Azlin. A server's own tests drive it too. A letter names who signs: `o` the owner's
/// machine, `m` the member's, `n` a node of Azlin, `x` another one, `s` its storage service.
pub struct Net {
    pub world: Box<dyn World>,
    owner_key: Machine,
    owner: Machine,
    member: Machine,
    node: Machine,
    other_node: Machine,
    store: Machine,
    pub account: String,
    /// The clock of everybody, in unix seconds.
    pub now: u64,
}

/// An answer: the value of a good one, else status and refusal.
pub type Answer<T> = Result<T, (u16, CreditsRefusal)>;

fn prices() -> Prices {
    Prices {
        classes: vec![ClassPrice { class: CLASS.into(), nanos_per_cpu_s: CPU_S * 1000 }],
        egress_micros_per_gib: 10_000,
        // one GiB for a day of December is 0.10
        storage_micros_per_gib_month: 3_100_000,
        min_hold_cpu_s: 60,
    }
}

impl Net {
    fn bare(make: Make<'_>) -> Net {
        let (node, other_node, store) = (Machine::new('e'), Machine::new('d'), Machine::new('f'));
        let service = |m: &Machine, role| Service { id: m.id.clone(), role, suite: 3, keys: m.public() };
        let config = Config {
            prices: [("EUR".to_string(), prices()), ("USD".to_string(), prices())].into(),
            currency: "EUR".into(),
            services: vec![service(&node, Role::Node), service(&other_node, Role::Node), service(&store, Role::Storage)],
            refund_fee: RefundFee { permille: 20, fixed_micros: 250_000 },
        };
        let owner_key = Machine::new('0');
        let account = network_id(&owner_key.public()).expect("an id")[..12].to_string();
        Net { world: make(&config), owner_key, owner: Machine::new('a'), member: Machine::new('b'), node, other_node, store, account, now: NOON }
    }

    /// With the member list registered.
    #[must_use]
    pub fn new(make: Make<'_>) -> Net {
        let mut net = Net::bare(make);
        let list = net.list(1, &[("founder", 'o'), ("member", 'm')]);
        assert_eq!(net.register(&list), Ok(200));
        net
    }

    /// With `units` of credit in EUR.
    #[must_use]
    pub fn funded(make: Make<'_>, units: u64) -> Net {
        let mut net = Net::new(make);
        net.top_up(units);
        net
    }

    fn list(&self, epoch: u64, who: &[(&str, char)]) -> DevicesRequest {
        let devices: Vec<serde_json::Value> = who
            .iter()
            .map(|(role, m)| {
                let m = if *m == 'o' { &self.owner } else { &self.member };
                serde_json::json!({"id": m.id, "name": "pc", "role": role, "suite": 3, "keys": m.public()})
            })
            .collect();
        let list = serde_json::json!({
            "v": 1, "name": "home", "epoch": epoch, "issued": self.now,
            "owner": {"suite": 3, "keys": self.owner_key.public()}, "devices": devices,
        })
        .to_string();
        let signature = self.owner_key.sign(DEVICES_DOMAIN, list.as_bytes(), self.now);
        DevicesRequest { account: self.account.clone(), list, signature }
    }

    pub fn send(&mut self, by: char, method: &str, path: &str, body: &[u8]) -> (u16, Vec<u8>) {
        let headers = self.headers(by, method, path, body);
        self.world.call(method, path, &headers, body, self.now)
    }

    pub fn headers(&self, by: char, method: &str, path: &str, body: &[u8]) -> Vec<(String, String)> {
        let m = self.machine(by);
        let signature = m.sign(SIGN_DOMAIN, &signed_message(method, path, self.now, body), self.now);
        vec![
            (DEVICE_HEADER.into(), m.id.clone()),
            (TIME_HEADER.into(), self.now.to_string()),
            (SIGNATURE_HEADER.into(), signature),
        ]
    }

    /// The device id of `by` and its signature set over `message` as a request.
    ///
    /// # Panics
    /// When the system gives no randomness.
    #[must_use]
    pub fn sign(&self, by: char, message: &[u8]) -> (String, Vec<u8>) {
        let m = self.machine(by);
        let set = m.sign(SIGN_DOMAIN, message, self.now);
        (m.id.clone(), crate::server::unhex(&set, 1 << 16).expect("hex"))
    }

    fn machine(&self, by: char) -> &Machine {
        match by {
            'o' => &self.owner,
            'm' => &self.member,
            'n' => &self.node,
            'x' => &self.other_node,
            _ => &self.store,
        }
    }

    pub fn post<T: DeserializeOwned>(&mut self, by: char, path: &str, body: &impl Serialize) -> Answer<T> {
        let body = serde_json::to_vec(body).expect("a body");
        read(self.send(by, "POST", path, &body))
    }

    pub fn get<T: DeserializeOwned>(&mut self, by: char, path: &str) -> Answer<T> {
        read(self.send(by, "GET", path, b""))
    }

    /// Sends the member list of the start once more.
    ///
    /// # Errors
    /// The server's refusal: status and code.
    pub fn register_again(&mut self) -> Result<u16, (u16, String)> {
        let list = self.list(1, &[("founder", 'o'), ("member", 'm')]);
        self.register(&list)
    }

    fn register(&mut self, list: &DevicesRequest) -> Result<u16, (u16, String)> {
        match self.post::<serde_json::Value>('o', "/v1/credits/devices", list) {
            Ok(_) => Ok(200),
            Err((status, r)) => Err((status, r.code)),
        }
    }

    pub fn status(&mut self) -> CreditsStatus {
        let path = format!("/v1/credits/status?account={}", self.account);
        self.get('o', &path).expect("a status")
    }

    pub fn balance(&mut self) -> (u64, u64, u64) {
        let s = self.status();
        (s.balance_micros, s.held_micros, s.owed_micros)
    }

    pub fn order(&self, units: u64) -> TopupOrder {
        TopupOrder {
            account: self.account.clone(),
            amount_micros: units * 1_000_000,
            method: Some("card".into()),
            currency: Some("EUR".into()),
            country: Some("DE".into()),
            key: None,
            keep_method: false,
        }
    }

    pub fn open_topup(&mut self, units: u64) -> TopupAnswer {
        let order = self.order(units);
        let t: TopupAnswer = self.post('o', "/v1/credits/topup", &order).expect("a top-up");
        assert_eq!((t.state.as_str(), t.code.as_deref()), ("open", None));
        self.now += 1; // the next order is another request
        t
    }

    pub fn topup_state(&mut self, id: &str) -> TopupAnswer {
        self.get('o', &format!("/v1/credits/topup/{id}")).expect("a top-up")
    }

    pub fn redeem(&mut self, code: &str) -> Answer<CreditsStatus> {
        let body = RedeemRequest { account: self.account.clone(), code: code.into() };
        self.post('o', "/v1/credits/redeem", &body)
    }

    pub fn top_up(&mut self, units: u64) -> TopupAnswer {
        let t = self.open_topup(units);
        self.world.payment(&t, Payment::Paid, self.now);
        let paid = self.topup_state(&t.id);
        assert_eq!(paid.state, "paid");
        self.redeem(paid.code.as_deref().expect("a code")).expect("redeemed");
        paid
    }

    pub fn hold_request(&self, job: &str, cpu_s: u64) -> HoldRequest {
        HoldRequest {
            account: self.account.clone(),
            project: "azul".into(),
            job: job.into(),
            class: CLASS.into(),
            cpu_s,
            egress_bytes: 0,
            known: true,
            lease_s: 600,
        }
    }

    pub fn hold(&mut self, by: char, job: &str, cpu_s: u64) -> Answer<HoldAnswer> {
        let r = self.hold_request(job, cpu_s);
        self.post(by, "/v1/credits/hold", &r)
    }

    /// The node `by` takes the job of a hold.
    ///
    /// # Errors
    /// The server's refusal.
    pub fn start(&mut self, by: char, hold: &str) -> Answer<StartAnswer> {
        self.post(by, "/v1/credits/start", &StartRequest { hold: hold.into() })
    }

    /// A job from its start to its receipt.
    ///
    /// # Panics
    /// When the server refuses one of them.
    pub fn run(&mut self, hold: &str, cpu_s: u64) -> SettleAnswer {
        self.start('n', hold).expect("started");
        self.settle('n', hold, cpu_s).expect("settled")
    }

    pub fn settle(&mut self, by: char, hold: &str, cpu_s: u64) -> Answer<SettleAnswer> {
        self.post(by, "/v1/credits/settle", &SettleRequest { hold: hold.into(), cpu_s, egress_bytes: 0 })
    }

    pub fn limit(&mut self, by: char, project: Option<&str>, member: Option<String>, units: u64) -> Answer<CreditsStatus> {
        let c = LimitChange { account: self.account.clone(), project: project.map(Into::into), member, monthly_micros: units * 1_000_000, on: true, key: None };
        let r = self.post(by, "/v1/credits/limit", &c);
        self.now += 1;
        r
    }

    pub fn raise_all(&mut self, units: u64) {
        self.limit('o', None, None, units).expect("raised");
        self.limit('o', Some("azul"), None, units).expect("raised");
    }

    pub fn report(&mut self, by: char, bytes: u64) -> Answer<StorageAnswer> {
        self.report_of(by, "azul", "cache", bytes)
    }

    pub fn report_of(&mut self, by: char, project: &str, namespace: &str, bytes: u64) -> Answer<StorageAnswer> {
        let r = StorageReport { account: self.account.clone(), project: project.into(), namespace: namespace.into(), bytes };
        self.post(by, "/v1/credits/storage", &r)
    }
}

/// An answer read as `T`, or as a refusal with its code and message.
///
/// # Panics
/// When it is neither.
pub fn read<T: DeserializeOwned>((status, body): (u16, Vec<u8>)) -> Answer<T> {
    if (200..300).contains(&status) {
        return Ok(serde_json::from_slice(&body).unwrap_or_else(|e| panic!("{status}: {e}: {}", String::from_utf8_lossy(&body))));
    }
    let r = serde_json::from_slice(&body).unwrap_or_else(|e| panic!("a refusal without code and message ({status}, {e}): {}", String::from_utf8_lossy(&body)));
    Err((status, r))
}

fn code<T: std::fmt::Debug>(a: Answer<T>) -> (u16, String) {
    let (status, r) = a.expect_err("refused");
    assert!(!r.message.is_empty());
    (status, r.code)
}

fn is(status: u16, code: &str) -> (u16, String) {
    (status, code.to_string())
}

/// The cases, by name.
pub static CASES: &[(&str, fn(Make<'_>))] = &[
    ("a request that is unsigned, old, changed or of a stranger is refused", signatures),
    ("the member list makes the account, and only its owner's newer list changes it", member_list),
    ("a new account has nothing and the default limits", new_account),
    ("a paid top-up credits once, however often it is asked, redeemed or announced", topup_once),
    ("the code of a top-up is told to the machine that ordered it", codes),
    ("a payment that is short, in another currency, forged or failed credits nothing", bad_payments),
    ("the same order is the same top-up, and its key names one order", same_order),
    ("a top-up is a pack, in the currency of the account", packs_and_currency),
    ("a hold takes the estimate and a half, and its ticket names no account", hold_ticket),
    ("a hold is settled once, and never above its cap", settle_once),
    ("only a node of Azlin settles and releases", settle_is_the_nodes),
    ("a hold starts on one node, and only that one settles it", one_node),
    ("a hold without a receipt comes back in full an hour after its lease", expiry),
    ("holds side by side never pass the balance or the limit", holds_are_covered),
    ("an owner raises a limit, a member lowers it, and an old request raises nothing again", limits),
    ("a member has a limit of its own", member_limit),
    ("a clock that jumps into another month and back forgets no spending", clock),
    ("money the bank took back leaves the balance, and what was spent of it is owed", taken_back),
    ("storage is charged by the day from the service's own count", storage_days),
    ("storage is charged under each project and namespace, whatever their names", storage_names),
    ("storage without credit is read-only, then archived, and a top-up opens it", storage_rule),
    ("a refund goes back once, less the fee, and only by the owner", refunds),
    ("a refund that did not go out or did not arrive is credit again", refunds_that_fail),
    ("a refund beside one the operator made counts each once", refunds_beside),
    ("the automatic top-up is off until the owner sets it, and stops at its month", auto_topup),
    ("one failed automatic charge switches it off and says so", auto_fails),
    ("money that goes back stops the automatic top-up", auto_and_money_back),
    ("the export adds up to the balance", export),
];

/// Runs every case, each in a world of its own.
///
/// # Panics
/// When a case fails: its name is printed first.
pub fn run(make: Make<'_>) {
    for (name, case) in CASES {
        println!("case: {name}");
        case(make);
    }
}

fn signatures(make: Make<'_>) {
    let mut net = Net::funded(make, 5);
    let path = format!("/v1/credits/status?account={}", net.account);
    let good = net.headers('o', "GET", &path, b"");
    let mut ask = |headers: &[(String, String)], path: &str, now: u64| code(read::<CreditsStatus>(net.world.call("GET", path, headers, b"", now)));
    let now = NOON + 1;
    assert_eq!(ask(&[], &path, now), is(401, "unsigned"));
    assert_eq!(ask(&good[..2], &path, now), is(401, "unsigned"));
    assert_eq!(ask(&good, &path, now + 400), is(401, "stale"));
    assert_eq!(ask(&good, &path, now - 400), is(401, "stale"));
    assert_eq!(ask(&good, &format!("{path}&x=1"), now), is(401, "bad_signature"));
    let mut other = good.clone();
    other[0].1 = "b".repeat(64);
    assert_eq!(ask(&other, &path, now), is(401, "bad_signature"), "a member's name under the owner's signature");
    other[0].1 = "c".repeat(64);
    assert_eq!(ask(&other, &path, now), is(401, "unknown_device"));
    assert_eq!(ask(&good, "/v1/credits/status?account=000000000000", now), is(401, "unknown_device"), "an account nobody made");
    // a body changed on the way
    let body = serde_json::to_vec(&LimitChange { account: net.account.clone(), project: None, member: None, monthly_micros: 1, on: true, key: None }).expect("json");
    let headers = net.headers('o', "POST", "/v1/credits/limit", &body);
    let changed = String::from_utf8(body).expect("text").replace(":1,", ":900000000,");
    let r = net.world.call("POST", "/v1/credits/limit", &headers, changed.as_bytes(), net.now);
    assert_eq!(code(read::<CreditsStatus>(r)), is(401, "bad_signature"));
    assert_eq!(net.status().account.monthly_micros, 5_000_000);
}

fn member_list(make: Make<'_>) {
    let mut net = Net::bare(make);
    let path = format!("/v1/credits/status?account={}", net.account);
    assert_eq!(code(net.get::<CreditsStatus>('o', &path)), is(401, "unknown_device"));
    let first = net.list(5, &[("founder", 'o'), ("member", 'm')]);
    // a stranger's signature over the list
    let forged = DevicesRequest { signature: net.member.sign(DEVICES_DOMAIN, first.list.as_bytes(), net.now), ..first.clone() };
    assert_eq!(net.register(&forged), Err(is(400, "bad_list")));
    assert_eq!(net.register(&first), Ok(200));
    assert_eq!(net.register(&first), Ok(200), "the same list again");
    assert!(net.get::<CreditsStatus>('m', &path).is_ok());
    let old = net.list(4, &[("founder", 'o')]);
    assert_eq!(net.register(&old), Err(is(409, "old_list")));
    let other = net.list(5, &[("founder", 'o')]);
    assert_eq!(net.register(&other), Err(is(409, "old_list")), "another list of the same epoch");
    let next = net.list(6, &[("founder", 'o')]);
    assert_eq!(net.register(&next), Ok(200));
    assert_eq!(code(net.get::<CreditsStatus>('m', &path)), is(401, "unknown_device"), "the machine that was taken out");
}

fn new_account(make: Make<'_>) {
    let mut net = Net::new(make);
    let s = net.status();
    assert_eq!((s.balance_micros, s.held_micros, s.available_micros), (0, 0, 0));
    assert_eq!((s.account.monthly_micros, s.account.on, s.currency.as_str(), s.month.as_str()), (5_000_000, true, "EUR", "2026-12"));
    assert!(!s.storage_writable && s.auto.is_none() && s.notices.is_empty());
    assert_eq!(code(net.hold('o', "j1", 100)), is(402, "spend_limit"));
}

/// The code of a top-up is its own secret: its id does not tell it, and only the machine that ordered
/// is told.
fn codes(make: Make<'_>) {
    let mut net = Net::new(make);
    let mut codes = Vec::new();
    for _ in 0..2 {
        let t = net.open_topup(5);
        net.world.payment(&t, Payment::Paid, net.now);
        let paid = net.topup_state(&t.id).code.expect("a code");
        let secret = paid.strip_prefix("AZKT-").expect("the prefix").to_string();
        let own = t.id.trim_start_matches("tu_");
        assert!(secret.len() >= 26 && !paid.contains(&t.id) && secret != own, "{paid} of {}", t.id);
        for guess in [format!("AZKT-{}", t.id), format!("AZKT-{own}"), secret.clone()] {
            assert_eq!(code(net.redeem(&guess)), is(400, "bad_code"), "{guess}");
        }
        let path = format!("/v1/credits/topup/{}", t.id);
        let other: TopupAnswer = net.get('m', &path).expect("a member sees where it stands");
        assert_eq!((other.state.as_str(), other.code), ("paid", None));
        let (_, unsigned) = net.world.call("GET", &path, &[], b"", net.now);
        assert!(!String::from_utf8_lossy(&unsigned).contains("AZKT"));
        assert!(net.redeem(&paid).is_ok());
        codes.push(secret);
    }
    assert_ne!(codes[0][..8], codes[1][..8]);
    assert_eq!(net.balance().0, 10_000_000);
}

fn topup_once(make: Make<'_>) {
    let mut net = Net::new(make);
    let t = net.open_topup(20);
    assert_eq!(net.balance().0, 0, "an open top-up credits nothing");
    net.world.payment(&t, Payment::Paid, net.now);
    net.world.payment(&t, Payment::PaidAgain, net.now);
    let paid = net.topup_state(&t.id);
    let redeem = paid.code.clone().expect("a code");
    assert_eq!(net.redeem(&redeem).expect("redeemed").balance_micros, 20_000_000);
    net.now += 10;
    assert_eq!(net.redeem(&redeem).expect("the same").balance_micros, 20_000_000);
    net.world.payment(&t, Payment::PaidAgain, net.now);
    net.world.tick(net.now + 400);
    net.topup_state(&t.id);
    assert_eq!(net.balance(), (20_000_000, 0, 0));
    assert_eq!(code(net.redeem("AZKT-nothing")), is(400, "bad_code"));
    assert_eq!(code(net.redeem(&format!("{redeem}x"))), is(400, "bad_code"));
    // paid while nobody asks: the server credits it by itself
    let t = net.open_topup(5);
    net.world.payment(&t, Payment::Paid, net.now);
    net.now += 600;
    net.world.tick(net.now);
    assert_eq!(net.balance().0, 25_000_000);
    // another network cannot take the code, and learns nothing about the top-up
    let member_code = net.topup_state(&t.id).code.expect("a code");
    let (other_key, other_machine) = (Machine::new('7'), Machine::new('9'));
    let account = std::mem::replace(&mut net.account, network_id(&other_key.public()).expect("id")[..12].to_string());
    let own_key = std::mem::replace(&mut net.owner_key, other_key);
    let own = std::mem::replace(&mut net.owner, other_machine);
    let list = net.list(1, &[("founder", 'o')]);
    assert_eq!(net.register(&list), Ok(200));
    assert_eq!(code(net.redeem(&member_code)), is(400, "bad_code"));
    assert_eq!(code(net.get::<TopupAnswer>('o', &format!("/v1/credits/topup/{}", t.id))), is(404, "no_such_topup"));
    assert_eq!(net.balance().0, 0);
    (net.account, net.owner_key, net.owner) = (account, own_key, own);
    assert_eq!(net.balance().0, 25_000_000);
}

fn bad_payments(make: Make<'_>) {
    let mut net = Net::new(make);
    for what in [Payment::Forged, Payment::Short, Payment::OtherCurrency, Payment::Failed, Payment::Expired] {
        let t = net.open_topup(20);
        net.world.payment(&t, what, net.now);
        let after = net.topup_state(&t.id);
        assert!(after.code.is_none() && after.state != "paid", "{what:?}: {after:?}");
        net.now += 600;
        net.world.tick(net.now);
        assert_eq!(net.balance().0, 0, "{what:?}");
    }
    // a failed attempt leaves the page open, and the next one pays
    let t = net.open_topup(20);
    net.world.payment(&t, Payment::Failed, net.now);
    net.world.payment(&t, Payment::Paid, net.now);
    assert_eq!(net.topup_state(&t.id).state, "paid");
    assert_eq!(net.balance().0, 20_000_000);
    // money that comes after the page ran out is credited: the payer paid
    let t = net.open_topup(5);
    net.world.payment(&t, Payment::Expired, net.now);
    assert_eq!(net.topup_state(&t.id).state, "expired");
    net.world.payment(&t, Payment::Paid, net.now + 60);
    assert_eq!(net.topup_state(&t.id).state, "paid");
    assert_eq!(net.balance().0, 25_000_000);
}

fn same_order(make: Make<'_>) {
    let mut net = Net::new(make);
    let order = net.order(20);
    let first: TopupAnswer = net.post('o', "/v1/credits/topup", &order).expect("a top-up");
    let same: TopupAnswer = net.post('o', "/v1/credits/topup", &order).expect("the same");
    assert_eq!(first, same, "the same signed request");
    net.now += 1;
    let named = TopupOrder { key: Some("k1".into()), ..order };
    let a: TopupAnswer = net.post('o', "/v1/credits/topup", &named).expect("a top-up");
    assert_ne!(a.id, first.id);
    net.now += 1;
    let b: TopupAnswer = net.post('m', "/v1/credits/topup", &named).expect("the same by its key");
    assert_eq!(a, b);
    let other = TopupOrder { amount_micros: 50_000_000, ..named };
    assert_eq!(code(net.post::<TopupAnswer>('o', "/v1/credits/topup", &other)), is(422, "key_reused"));
}

fn packs_and_currency(make: Make<'_>) {
    let mut net = Net::new(make);
    let good = net.order(20);
    for (order, want) in [
        (TopupOrder { amount_micros: 20_000_001, ..good.clone() }, is(400, "bad_amount")),
        (TopupOrder { amount_micros: 0, ..good.clone() }, is(400, "bad_amount")),
        (TopupOrder { amount_micros: 7_000_000, ..good.clone() }, is(400, "bad_amount")),
        (TopupOrder { currency: Some("GBP".into()), ..good.clone() }, is(400, "bad_currency")),
        (TopupOrder { country: Some("Germany".into()), ..good.clone() }, is(400, "bad_request")),
        (TopupOrder { method: Some("seashells".into()), ..good.clone() }, is(400, "bad_method")),
    ] {
        net.now += 1;
        assert_eq!(code(net.post::<TopupAnswer>('o', "/v1/credits/topup", &order)), want, "{order:?}");
    }
    // the first top-up fixes the currency, also while it is not paid yet
    let usd = TopupOrder { currency: Some("USD".into()), ..good.clone() };
    let t: TopupAnswer = net.post('o', "/v1/credits/topup", &usd).expect("in dollars");
    net.now += 1;
    assert_eq!(code(net.post::<TopupAnswer>('o', "/v1/credits/topup", &good)), is(409, "other_currency"));
    net.world.payment(&t, Payment::Paid, net.now);
    assert_eq!(net.topup_state(&t.id).state, "paid");
    let s = net.status();
    assert_eq!((s.currency.as_str(), s.balance_micros), ("USD", 20_000_000));
    net.now += 1;
    assert_eq!(code(net.post::<TopupAnswer>('o', "/v1/credits/topup", &good)), is(409, "other_currency"));
    let same = TopupOrder { currency: None, ..good };
    assert!(net.post::<TopupAnswer>('o', "/v1/credits/topup", &same).is_ok(), "the account's own currency");
}

fn hold_ticket(make: Make<'_>) {
    let mut net = Net::funded(make, 20);
    let h = net.hold('o', "job-1", 100).expect("a hold");
    assert_eq!((h.cap_micros, h.cpu_s, h.expires_at), (150 * CPU_S, 150, net.now + 600));
    let (suite, keys) = net.world.ticket_key();
    let ticket = Ticket::open(&h.ticket, &h.signature, suite, &keys, net.now).expect("a ticket that verifies");
    assert_eq!((ticket.hold.as_str(), ticket.cap_micros, ticket.class.as_str()), (h.hold.as_str(), h.cap_micros, CLASS));
    assert!(!h.ticket.contains(&net.account) && !h.ticket.contains(&net.owner.id));
    net.now += 5;
    let again = net.hold('o', "job-1", 100).expect("the same hold");
    assert_eq!((again.hold.as_str(), again.ticket.as_str()), (h.hold.as_str(), h.ticket.as_str()));
    assert_eq!(net.balance(), (20_000_000, 150 * CPU_S, 0));
    let unknown = HoldRequest { known: false, job: "job-2".into(), ..net.hold_request("", 100) };
    assert_eq!(net.post::<HoldAnswer>('o', "/v1/credits/hold", &unknown).expect("a hold").cap_micros, 200 * CPU_S);
    for (r, want) in [
        (HoldRequest { class: "abacus".into(), ..net.hold_request("job-3", 1) }, "unknown_class"),
        (HoldRequest { lease_s: 0, ..net.hold_request("job-3", 1) }, "bad_request"),
        (HoldRequest { lease_s: 9_000_000, ..net.hold_request("job-3", 1) }, "bad_request"),
        (HoldRequest { cpu_s: u64::MAX, ..net.hold_request("job-3", 1) }, "bad_request"),
        (HoldRequest { project: "a b".into(), ..net.hold_request("job-3", 1) }, "refused"),
    ] {
        assert_eq!(code(net.post::<HoldAnswer>('o', "/v1/credits/hold", &r)), is(400, want));
    }
    // a small job holds the smallest hold: a minute of the cheapest node
    assert_eq!(net.hold('o', "job-4", 1).expect("a hold").cap_micros, 60 * CPU_S);
}

fn settle_once(make: Make<'_>) {
    let mut net = Net::funded(make, 20);
    let h = net.hold('o', "job-1", 100).expect("a hold");
    assert_eq!(code(net.settle('n', &h.hold, 40)), is(409, "not_started"));
    let s = net.run(&h.hold, 40);
    assert_eq!((s.cost_micros, s.released_micros, s.currency.as_str()), (40 * CPU_S, 110 * CPU_S, "EUR"));
    let after = (20_000_000 - 40 * CPU_S, 0, 0);
    assert_eq!(net.balance(), after);
    net.now += 3;
    assert_eq!(net.settle('n', &h.hold, 40).expect("the same receipt"), s);
    assert_eq!(code(net.settle('n', &h.hold, 90)), is(409, "hold_closed"), "another receipt for it");
    assert_eq!(code(net.post::<SettleAnswer>('n', "/v1/credits/release", &ReleaseRequest { hold: h.hold.clone() })), is(409, "hold_closed"));
    assert_eq!(net.balance(), after);
    assert_eq!(code(net.hold('o', "job-1", 100)), is(409, "hold_closed"), "a job has one hold");
    let h = net.hold('o', "job-2", 100).expect("a hold");
    assert_eq!(net.run(&h.hold, u64::MAX).cost_micros, 150 * CPU_S, "at most the hold");
    assert_eq!(code(net.settle('n', "h_nothing", 1)), is(404, "no_such_hold"));
    let s = net.status();
    assert_eq!(s.account.used_micros, 190 * CPU_S);
    assert_eq!(s.last_runs.iter().map(|r| (r.job.as_str(), r.cost_micros)).collect::<Vec<_>>(), [("job-2", 150 * CPU_S), ("job-1", 40 * CPU_S)]);
}

fn settle_is_the_nodes(make: Make<'_>) {
    let mut net = Net::funded(make, 20);
    let h = net.hold('m', "job-1", 100).expect("a hold");
    for by in ['o', 'm', 's'] {
        assert_eq!(code(net.start(by, &h.hold)), is(403, "service_only"), "{by}");
        assert_eq!(code(net.settle(by, &h.hold, 0)), is(403, "service_only"), "{by}");
        assert_eq!(code(net.post::<SettleAnswer>(by, "/v1/credits/release", &ReleaseRequest { hold: h.hold.clone() })), is(403, "service_only"));
    }
    assert_eq!(code(net.hold('n', "job-2", 1)), is(403, "members_only"));
    assert_eq!(code(net.report('m', 0)), is(403, "service_only"));
    assert_eq!(code(net.report('n', 0)), is(403, "service_only"));
    let r: SettleAnswer = net.post('n', "/v1/credits/release", &ReleaseRequest { hold: h.hold.clone() }).expect("released");
    assert_eq!((r.cost_micros, r.released_micros), (0, 150 * CPU_S));
    net.now += 1;
    let again: SettleAnswer = net.post('n', "/v1/credits/release", &ReleaseRequest { hold: h.hold.clone() }).expect("the same");
    assert_eq!(again, r);
    assert_eq!(net.balance(), (20_000_000, 0, 0));
}

/// A ticket handed to two nodes runs on one.
fn one_node(make: Make<'_>) {
    let mut net = Net::funded(make, 20);
    let h = net.hold('o', "job-1", 100).expect("a hold");
    assert_eq!(net.start('n', &h.hold).expect("started").stop_at, h.expires_at);
    net.now += 1;
    assert!(net.start('n', &h.hold).is_ok(), "the same node again");
    assert_eq!(code(net.start('x', &h.hold)), is(409, "hold_taken"));
    assert_eq!(code(net.settle('x', &h.hold, 1)), is(409, "hold_taken"));
    assert_eq!(code(net.post::<SettleAnswer>('x', "/v1/credits/release", &ReleaseRequest { hold: h.hold.clone() })), is(409, "hold_taken"));
    assert_eq!(net.settle('n', &h.hold, 40).expect("settled").cost_micros, 40 * CPU_S);
    assert_eq!(code(net.start('n', &h.hold)), is(409, "hold_closed"));
    assert_eq!(code(net.start('n', "h_nothing")), is(404, "no_such_hold"));
    let late = net.hold('o', "job-2", 100).expect("a hold");
    net.now = late.expires_at + 1;
    assert_eq!(code(net.start('n', &late.hold)), is(409, "lease_over"));
}

fn expiry(make: Make<'_>) {
    let mut net = Net::funded(make, 20);
    let h = net.hold('o', "job-1", 100).expect("a hold");
    net.start('n', &h.hold).expect("started");
    let end = h.expires_at + RECEIPT_S;
    net.world.tick(end - 1);
    net.now = end - 1;
    assert_eq!(net.balance().1, 150 * CPU_S, "a receipt still counts");
    net.now = end + 400;
    net.world.tick(net.now);
    assert_eq!(net.balance(), (20_000_000, 0, 0));
    assert_eq!(code(net.settle('n', &h.hold, 40)), is(409, "hold_closed"), "too late");
    assert_eq!(net.balance(), (20_000_000, 0, 0));
}

fn holds_are_covered(make: Make<'_>) {
    let mut net = Net::funded(make, 5);
    net.raise_all(50);
    let mut held = 0;
    let mut refused = 0;
    for i in 0..12 {
        match net.hold('o', &format!("job-{i}"), 400) {
            Ok(h) => held += h.cap_micros,
            Err((status, r)) => {
                assert_eq!((status, r.code.as_str()), (402, "spend_limit"));
                refused += 1;
            }
        }
    }
    assert_eq!((held, refused), (5_000_000, 3), "eight whole holds, a smaller one, then no more");
    assert_eq!(net.balance(), (5_000_000, 5_000_000, 0));
}

fn limits(make: Make<'_>) {
    let mut net = Net::funded(make, 50);
    assert_eq!(code(net.limit('m', None, None, 20)), is(403, "owner_only"));
    assert_eq!(code(net.limit('m', Some("azul"), None, 20)), is(403, "owner_only"));
    // the owner's raise, kept by somebody who saw it
    let raise = LimitChange { account: net.account.clone(), project: None, member: None, monthly_micros: 20_000_000, on: true, key: None };
    let body = serde_json::to_vec(&raise).expect("json");
    let headers = net.headers('o', "POST", "/v1/credits/limit", &body);
    let replay = |net: &mut Net| read::<CreditsStatus>(net.world.call("POST", "/v1/credits/limit", &headers, &body, net.now));
    assert_eq!(replay(&mut net).expect("raised").account.monthly_micros, 20_000_000);
    net.now += 1;
    assert_eq!(net.limit('m', None, None, 2).expect("lowered").account.monthly_micros, 2_000_000);
    assert_eq!(replay(&mut net).expect("an answer").account.monthly_micros, 2_000_000, "the old raise counts once");
    assert_eq!(code(net.limit('o', None, None, 2_000_000)), is(400, "refused"));
    let both = LimitChange { project: Some("azul".into()), member: Some(net.member.id.clone()), ..raise };
    assert_eq!(code(net.post::<CreditsStatus>('o', "/v1/credits/limit", &both)), is(400, "bad_request"));
    // a key names one change
    let account = net.account.clone();
    let named = |units: u64| LimitChange { account: account.clone(), project: None, member: None, monthly_micros: units * 1_000_000, on: true, key: Some("k".into()) };
    assert_eq!(net.post::<CreditsStatus>('o', "/v1/credits/limit", &named(3)).expect("set").account.monthly_micros, 3_000_000);
    net.now += 1;
    assert_eq!(net.post::<CreditsStatus>('o', "/v1/credits/limit", &named(3)).expect("the same").account.monthly_micros, 3_000_000);
    assert_eq!(code(net.post::<CreditsStatus>('o', "/v1/credits/limit", &named(1))), is(422, "key_reused"));
    // the plain request azci sends today reads too
    let plain = azlin_contract::credits::LimitRequest { account: net.account.clone(), project: Some("site".into()), monthly_micros: 1_000_000, on: true };
    let s: CreditsStatus = net.post('m', "/v1/credits/limit", &plain).expect("lowered");
    assert!(s.projects.iter().any(|p| p.name == "site" && p.limit.monthly_micros == 1_000_000));
}

fn member_limit(make: Make<'_>) {
    let mut net = Net::funded(make, 50);
    net.raise_all(40);
    assert_eq!(net.hold('m', "job-1", 9000).expect("a hold").cap_micros, 5_000_000, "the member's own limit");
    let (status, r) = net.hold('m', "job-2", 100).expect_err("used up");
    assert_eq!((status, r.code.as_str()), (402, "spend_limit"));
    assert!(r.message.contains("member bbbbbbbbbbbb"), "{}", r.message);
    assert_eq!(net.hold('o', "job-3", 9000).expect("a hold").cap_micros, 13_500_000, "an owner machine has none");
    let member = net.member.id.clone();
    assert_eq!(code(net.limit('m', None, Some(member.clone()), 9)), is(403, "owner_only"));
    let owner = net.owner.id.clone();
    assert_eq!(code(net.limit('m', None, Some(owner), 0)), is(403, "owner_only"), "somebody else's");
    net.limit('o', None, Some(member.clone()), 6).expect("raised");
    assert_eq!(net.hold('m', "job-4", 9000).expect("a hold").cap_micros, 1_000_000);
    let path = format!("/v1/credits/status?account={}", net.account);
    let own: CreditsStatus = net.get('m', &path).expect("a status");
    assert_eq!(own.members.iter().map(|m| (m.name.as_str(), m.limit.used_micros)).collect::<Vec<_>>(), [(member.as_str(), 6_000_000)]);
}

fn clock(make: Make<'_>) {
    let mut net = Net::funded(make, 50);
    let h = net.hold('o', "job-1", 9000).expect("a hold");
    net.run(&h.hold, 9000);
    let december = net.now;
    for (i, jump) in [40 * DAY_S, 4000 * DAY_S].into_iter().enumerate() {
        net.now = december + jump;
        let h = net.hold('o', &format!("jump-{i}"), 60).expect("another month has its own limit");
        net.run(&h.hold, 60);
        net.world.tick(net.now);
        net.now = december + 1 + i as u64;
        assert_eq!(code(net.hold('o', &format!("back-{i}"), 60)), is(402, "spend_limit"), "December's limit is used up");
    }
    assert_eq!(net.status().account.used_micros, 5_000_000);
}

fn taken_back(make: Make<'_>) {
    let mut net = Net::new(make);
    let t = net.top_up(20);
    net.raise_all(20);
    let h = net.hold('o', "job-1", 9000).expect("a hold");
    net.run(&h.hold, 8000);
    net.world.payment(&t, Payment::TakenBack, net.now);
    net.now += 600;
    net.world.tick(net.now);
    assert_eq!(net.balance(), (0, 0, 8_000_000), "eight were spent, and are owed");
    assert_eq!(net.topup_state(&t.id).state, "failed");
    assert_eq!(code(net.hold('o', "job-2", 100)), is(402, "spend_limit"));
    // the old code brings nothing back
    if let Some(code) = &t.code {
        let _ = net.redeem(code);
    }
    net.now += 600;
    net.world.tick(net.now);
    assert_eq!(net.balance(), (0, 0, 8_000_000));
    net.top_up(10);
    assert_eq!(net.balance(), (2_000_000, 0, 0), "the next top-up pays the debt first");
}

fn storage_days(make: Make<'_>) {
    const GIB: u64 = 1 << 30;
    let mut net = Net::funded(make, 20);
    assert_eq!(net.report('s', GIB).expect("taken").storage, "writable");
    net.now += 600;
    net.report('s', 3 * GIB).expect("taken");
    net.now += 600;
    net.report('s', 0).expect("taken");
    net.world.tick(net.now);
    assert_eq!(net.balance().0, 20_000_000, "the day is not over");
    net.now += DAY_S;
    net.world.tick(net.now);
    let after = 20_000_000 - 300_000;
    assert_eq!(net.balance().0, after, "the day's largest count: three GiB at 0.10");
    net.world.tick(net.now + 400);
    assert_eq!(net.balance().0, after, "a day is charged once");
    net.now += 5 * DAY_S;
    net.world.tick(net.now);
    assert_eq!(net.balance().0, after, "a day without a report costs nothing");
}

/// The names of a project and its namespace are the customer's: no pair of them is another's day,
/// and no number of them hides one or holds up the others.
fn storage_names(make: Make<'_>) {
    const GIB: u64 = 1 << 30;
    let mut net = Net::funded(make, 20);
    for (project, namespace, gib) in [("a", "b:c", 1), ("a:b", "c", 2), ("a", "b", 3)] {
        assert_eq!(net.report_of('s', project, namespace, gib * GIB).expect("taken").storage, "writable");
    }
    // more than one tick takes
    for i in 0..60 {
        net.report_of('s', "many", &format!("n{i}"), GIB / 100).expect("taken");
    }
    net.now += DAY_S;
    for _ in 0..4 {
        net.world.tick(net.now);
        net.now += 300;
    }
    let small = prices().storage_day(60 * (GIB / 100), 31).0;
    let left = 20_000_000 - 600_000 - small;
    assert_eq!(net.balance().0, left);
    // a thousand names of a byte, and behind them one that costs more than there is
    for i in 0..999 {
        net.report_of('s', "a", &format!("n{i:03}"), 1).expect("taken");
    }
    assert_eq!(net.report_of('s', "z", "zz", 1 << 40).expect("taken").storage, "read_only");
    assert_eq!(code(net.report_of('s', "a", "one-more", 1)), is(409, "too_many_names"));
    assert_eq!(net.report_of('s', "z", "zz", 2 << 40).expect("a name that is there").storage, "read_only");
    net.now += DAY_S;
    net.world.tick(net.now);
    let day = prices().storage_day(2 << 40, 31).0 + prices().storage_day(999, 31).0;
    assert_eq!(net.balance(), (0, 0, day - left), "one look charges the day of all of them");
    assert_eq!(code(net.report_of('s', "a b", "c", 1)), is(400, "bad_request"));
}

fn storage_rule(make: Make<'_>) {
    const GIB: u64 = 1 << 30;
    let mut net = Net::funded(make, 5);
    net.raise_all(50);
    let day = |net: &mut Net, bytes: u64| -> String {
        let word = net.report('s', bytes).expect("taken").storage;
        net.now += DAY_S;
        net.world.tick(net.now);
        word
    };
    assert_eq!(day(&mut net, 40 * GIB), "writable");
    assert_eq!(net.balance(), (1_000_000, 0, 0));
    // what the day costs so far is counted before it is charged
    assert_eq!(net.report('s', 9 * GIB).expect("taken").storage, "writable");
    assert_eq!(day(&mut net, 20 * GIB), "read_only");
    assert_eq!(net.balance(), (0, 0, 1_000_000), "two were due");
    let mut words = Vec::new();
    for _ in 0..110 {
        words.push(day(&mut net, 0));
    }
    let first_archived = words.iter().position(|w| w == "archived").expect("archived in the end");
    assert!(words[..first_archived].iter().all(|w| w == "read_only"));
    assert_eq!(first_archived, 103, "104 days without credit, the first counted with the last charge");
    let s = net.status();
    assert_eq!(s.notices.iter().map(|n| (n.kind.as_str(), n.days_left)).collect::<Vec<_>>(), [("storage_archived", Some(0))]);
    net.top_up(5);
    assert_eq!(net.report('s', 0).expect("taken").storage, "writable");
    assert!(net.status().notices.is_empty());
}

fn refunds(make: Make<'_>) {
    let mut net = Net::new(make);
    let t = net.top_up(20);
    let request = |net: &Net, amount: u64| RefundRequest { account: net.account.clone(), topup: t.id.clone(), amount_micros: amount };
    let (r, small, most) = (request(&net, 10_000_000), request(&net, 100_000), request(&net, 20_010_000));
    assert_eq!(code(net.post::<RefundAnswer>('m', "/v1/credits/refund", &r)), is(403, "owner_only"));
    assert_eq!(code(net.post::<RefundAnswer>('o', "/v1/credits/refund", &small)), is(409, "below_fee"));
    assert_eq!(code(net.post::<RefundAnswer>('o', "/v1/credits/refund", &most)), is(409, "above_available"));
    let part = request(&net, 10_000_001);
    assert_eq!(code(net.post::<RefundAnswer>('o', "/v1/credits/refund", &part)), is(400, "bad_amount"));
    let strange = RefundRequest { topup: "tu_nothing".into(), ..r.clone() };
    assert_eq!(code(net.post::<RefundAnswer>('o', "/v1/credits/refund", &strange)), is(404, "no_such_topup"));
    let a: RefundAnswer = net.post('o', "/v1/credits/refund", &r).expect("refunded");
    // 2 % and 0.25
    assert_eq!((a.amount_micros, a.paid_micros, a.fee_micros, a.state.as_str()), (10_000_000, 9_550_000, 450_000, "sent"));
    assert_eq!(net.post::<RefundAnswer>('o', "/v1/credits/refund", &r).expect("the same request"), a);
    net.now += 1;
    let (status, again) = net.post::<RefundAnswer>('o', "/v1/credits/refund", &r).expect_err("another wish");
    assert_eq!((status, again.code.as_str()), (409, "refunded"));
    assert!(again.message.contains("9.55 EUR"), "it says what went back: {}", again.message);
    assert_eq!(code(net.post::<RefundAnswer>('o', "/v1/credits/refund", &request(&net, 5_000_000))), is(409, "refunded"), "once for a top-up");
    net.now += 600;
    net.world.tick(net.now);
    net.topup_state(&t.id);
    assert_eq!(net.balance(), (10_000_000, 0, 0), "the provider's own word about the refund takes nothing more");
    // a held or spent part is not there to go back
    let second = net.top_up(5);
    net.raise_all(50);
    net.hold('o', "job-1", 9000).expect("a hold");
    let r = RefundRequest { topup: second.id, amount_micros: 5_000_000, account: net.account.clone() };
    assert_eq!(code(net.post::<RefundAnswer>('o', "/v1/credits/refund", &r)), is(409, "above_available"));
}

fn refund_of(net: &Net, topup: &TopupAnswer, amount: u64) -> RefundRequest {
    RefundRequest { account: net.account.clone(), topup: topup.id.clone(), amount_micros: amount }
}

fn refunds_that_fail(make: Make<'_>) {
    let mut net = Net::new(make);
    let t = net.top_up(20);
    net.world.refunds_go(false);
    let r = refund_of(&net, &t, 10_000_000);
    let a: RefundAnswer = net.post('o', "/v1/credits/refund", &r).expect("an answer");
    assert_eq!((a.state.as_str(), a.amount_micros), ("returned", 10_000_000));
    assert_eq!(net.balance(), (20_000_000, 0, 0));
    // another try goes out, and does not arrive
    net.world.refunds_go(true);
    net.now += 600;
    let a: RefundAnswer = net.post('o', "/v1/credits/refund", &r).expect("refunded");
    assert_eq!(a.state, "sent");
    net.now += 600;
    net.world.tick(net.now);
    assert_eq!(net.balance(), (10_000_000, 0, 0));
    net.world.payment(&t, Payment::RefundFailed, net.now);
    for _ in 0..2 {
        net.now += 600;
        net.world.tick(net.now);
        net.topup_state(&t.id);
        assert_eq!(net.balance(), (20_000_000, 0, 0), "the money did not leave, so the credit is there, once");
    }
}

fn refunds_beside(make: Make<'_>) {
    let mut net = Net::new(make);
    let t = net.top_up(20);
    net.world.payment(&t, Payment::QuarterBack, net.now);
    net.now += 600;
    net.world.tick(net.now);
    assert_eq!(net.balance(), (15_000_000, 0, 0), "what the operator gave back is no credit");
    let r = refund_of(&net, &t, 15_000_000);
    assert_eq!(net.post::<RefundAnswer>('o', "/v1/credits/refund", &r).expect("refunded").state, "sent");
    for _ in 0..3 {
        net.topup_state(&t.id);
        assert_eq!(net.balance(), (0, 0, 0), "neither refund hides the other");
        net.now += 600;
        net.world.tick(net.now);
    }
}

/// Sets the automatic top-up: ten once less than five are there, at most `month` in a month.
///
/// # Errors
/// The server's refusal.
pub fn set_auto(net: &mut Net, by: char, on: bool, month: u64) -> Answer<CreditsStatus> {
    let r = AutoRequest { account: net.account.clone(), on, below_micros: 5_000_000, amount_micros: 10_000_000, month_max_micros: month * 1_000_000 };
    let a = net.post(by, "/v1/credits/auto", &r);
    net.now += 1;
    a
}

/// A paid top-up of five whose way to pay is kept.
///
/// # Panics
/// When the server does not take it.
pub fn keep_method(net: &mut Net) {
    let order = TopupOrder { keep_method: true, ..net.order(5) };
    assert_eq!(code(net.post::<TopupAnswer>('m', "/v1/credits/topup", &order)), is(403, "owner_only"));
    let t: TopupAnswer = net.post('o', "/v1/credits/topup", &order).expect("a top-up");
    net.now += 1;
    net.world.payment(&t, Payment::Paid, net.now);
    net.topup_state(&t.id);
}

fn spend(net: &mut Net, job: &str, cpu_s: u64) {
    let h = net.hold('o', job, cpu_s).expect("a hold");
    net.run(&h.hold, cpu_s);
}

fn auto_topup(make: Make<'_>) {
    let mut net = Net::new(make);
    net.raise_all(100);
    net.world.charges_succeed(true);
    net.world.tick(net.now);
    assert_eq!(net.balance().0, 0, "off by default");
    assert_eq!(code(set_auto(&mut net, 'o', true, 20)), is(409, "no_method"), "no way to pay was kept");
    keep_method(&mut net);
    assert_eq!(code(set_auto(&mut net, 'm', true, 20)), is(403, "owner_only"));
    assert_eq!(code(set_auto(&mut net, 'o', true, 9)), is(400, "refused"), "a month without room for one charge");
    set_auto(&mut net, 'o', true, 20).expect("on");
    net.now += 600;
    net.world.tick(net.now);
    assert_eq!(net.balance().0, 5_000_000, "five are left, no less");
    spend(&mut net, "job-1", 1000);
    for (i, want) in [14_000_000, 14_000_000].into_iter().enumerate() {
        net.now += 600;
        net.world.tick(net.now);
        assert_eq!(net.balance().0, want, "tick {i}: one charge");
    }
    spend(&mut net, "job-2", 12_000);
    net.now += 600;
    net.world.tick(net.now);
    assert_eq!(net.balance().0, 12_000_000);
    let auto = net.status().auto.expect("set");
    assert_eq!((auto.on, auto.month_micros, auto.month_max_micros), (true, 20_000_000, 20_000_000));
    spend(&mut net, "job-3", 11_000);
    for _ in 0..3 {
        net.now += 600;
        net.world.tick(net.now);
    }
    assert_eq!(net.balance().0, 1_000_000, "the month's maximum is reached");
    set_auto(&mut net, 'm', false, 0).expect("a member may switch it off");
    net.now += 40 * DAY_S;
    net.world.tick(net.now);
    assert_eq!(net.balance().0, 1_000_000, "off");
}

/// Money that goes back is not fetched again from the card it went to.
fn auto_and_money_back(make: Make<'_>) {
    for by_the_bank in [false, true] {
        let mut net = Net::new(make);
        net.raise_all(100);
        keep_method(&mut net);
        let t = net.top_up(20);
        set_auto(&mut net, 'o', true, 50).expect("on");
        if by_the_bank {
            net.world.payment(&t, Payment::TakenBack, net.now);
        } else {
            let r = refund_of(&net, &t, 20_000_000);
            net.post::<RefundAnswer>('o', "/v1/credits/refund", &r).expect("refunded");
        }
        spend(&mut net, "job-1", 1000);
        for _ in 0..3 {
            net.now += 600;
            net.world.tick(net.now);
        }
        let s = net.status();
        assert_eq!((s.balance_micros, s.auto.map(|a| (a.on, a.month_micros))), (4_000_000, Some((false, 0))), "{by_the_bank}");
        assert_eq!(s.notices.iter().map(|n| n.kind.as_str()).collect::<Vec<_>>(), ["auto_off"]);
        set_auto(&mut net, 'o', true, 50).expect("on again");
        net.now += 600;
        net.world.tick(net.now);
        assert_eq!(net.balance().0, 14_000_000);
    }
}

fn auto_fails(make: Make<'_>) {
    let mut net = Net::new(make);
    net.raise_all(100);
    keep_method(&mut net);
    spend(&mut net, "job-1", 1000);
    set_auto(&mut net, 'o', true, 50).expect("on");
    net.world.charges_succeed(false);
    net.now += 600;
    net.world.tick(net.now);
    let s = net.status();
    assert_eq!((s.balance_micros, s.auto.as_ref().map(|a| (a.on, a.month_micros))), (4_000_000, Some((false, 0))));
    assert_eq!(s.notices.iter().map(|n| n.kind.as_str()).collect::<Vec<_>>(), ["auto_off"]);
    net.world.charges_succeed(true);
    net.now += 600;
    net.world.tick(net.now);
    assert_eq!(net.balance().0, 4_000_000, "one failure is enough: nothing is tried again");
    set_auto(&mut net, 'o', true, 50).expect("on again");
    assert!(net.status().notices.is_empty());
    net.now += 600;
    net.world.tick(net.now);
    assert_eq!(net.balance().0, 14_000_000);
}

fn export(make: Make<'_>) {
    let mut net = Net::funded(make, 20);
    for i in 0..70 {
        let h = net.hold('o', &format!("job-{i}"), 10).expect("a hold");
        net.run(&h.hold, 10 + i);
    }
    let mut after = 0;
    let mut sum = Sum::default();
    let mut rows = 0;
    loop {
        let path = format!("/v1/credits/export?account={}&after={after}", net.account);
        let page: ExportPage = net.get('m', &path).expect("a page");
        for r in &page.rows {
            // the export leaves out the second amount of a row: it is the step of the holds
            let extra = match r.kind.as_str() {
                "settle" => u64::try_from(sum.held).expect("held") - r.held_micros - r.amount_micros,
                _ => 0,
            };
            let line = Line { seq: r.seq, kind: &r.kind, amount: r.amount_micros, extra, balance: r.balance_micros, held: r.held_micros, owed: r.owed_micros };
            sum = sum.add(&line).unwrap_or_else(|w| panic!("{w}"));
            rows += 1;
        }
        match page.next {
            Some(n) => {
                assert!(n > after);
                after = n;
            }
            None => break,
        }
    }
    assert_eq!(rows, 141);
    assert_eq!(sum.balance, i128::from(net.balance().0));
    let path = format!("/v1/credits/export?account={}&after=x", net.account);
    assert_eq!(code(net.get::<ExportPage>('m', &path)), is(400, "bad_request"));
}
