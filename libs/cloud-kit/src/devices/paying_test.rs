//! Somebody pays for an account, against a site, a bank and a storage in memory. No money is moved: to pay is a mark on an order here.
//!
//! [`World`] answers as `azlin-pay-service` does, and it signs the months with a real key, so what the program sends has to be right to the
//! last byte. It can also stop the program at any call ([`Cut`]), as a power failure does.

use std::{
    collections::BTreeMap,
    panic::{catch_unwind, resume_unwind, AssertUnwindSafe},
    sync::Mutex,
};

use azlin_client::{
    enroll::{NewAccount, OwnDevice},
    first::{AzlinText, StorageAddress},
    new_keys::names::{EntryNames, Name},
};
use azlin_cluster_map::fixture;
use azlin_contract::{IssueSchedule, ShownPrice};
use azlin_seams::{MemberId, OsEntropy, Stamp};
use azlin_wire::ids::EntitlementNumber;
use azul_storage::{
    keyring::{KeyringStore, MemoryKeyring},
    meta::MemoryBucket,
    testing::TempDir,
    HttpCall, HttpReply, Method,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::json;

use super::*;
use crate::{
    claim,
    period::Issuer,
    state::StateDir,
    tests::{
        json as reply,
        period::{blind_sign, pem, D1, ISSUE_KEY, N1},
    },
};

const PLAN: &str = "1TB";
/// It costs twice as much.
const BIGGER: &str = "2TB";

/// Some time on 9 October 2026.
const NOW: u64 = 1_791_450_000;
const DAY: u64 = 86_400;
const MONTH: u64 = 30 * DAY;

/// Until when the first month of an account goes that is paid at [`NOW`]: the rest of that day, and thirty days. An account always ends at midnight.
const FIRST_END: u64 = (NOW / DAY + 1) * DAY + MONTH;

/// The calls of one purchase, from the order to the paper at the storage.
const CALLS: usize = 8;

const ONLINE: With<'static> = With::Online(CheckoutVia {
    provider: "stripe",
    method: "card",
    surface: "browser",
    vat_country: "DE",
    business_vat_id: None,
    withdrawal_consent: true,
    payer: &[],
});

/// What a month of a plan costs, in cents.
fn costs(plan: &str) -> u64 {
    match plan {
        PLAN => 500,
        BIGGER => 1000,
        other => panic!("{other}"),
    }
}

fn on_sale() -> OnSale {
    let plan = |name: &str, size: u64| {
        let month = costs(name);
        json!({
            "id": name, "quota_bytes": size,
            "prices": {"EUR": {"month_cents": month, "year_cents": 10 * month}},
        })
    };
    let ladder = json!({
        "version": 7, "name": "default", "currency": "EUR",
        "tiers": [plan(PLAN, 1_000_000_000_000), plan(BIGGER, 2_000_000_000_000)],
        "sell_limit_permille": 1000, "growth_alert_permille": 700, "fill_alert_permille": 800,
    });
    OnSale {
        ladder: serde_json::from_value(ladder).unwrap(),
    }
}

/// What stands on the button for `months` months of `plan`.
fn price(plan: &str, months: u32) -> Quote {
    let euro = Currency::parse("EUR").unwrap();
    let months = Months::try_from(months).unwrap();
    on_sale().price(plan, months, &euro).unwrap()
}

/// At which call the power goes out. The first call is 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cut {
    Never,
    /// Nobody hears of the call, and the program has ended.
    Before(usize),
    /// The call has done its work, and the program has ended before the answer came.
    After(usize),
    /// The call has done its work, and only the answer is lost. The program goes on.
    Lost(usize),
}

struct PowerIsOut;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bank {
    Waits,
    Paid { at: u64 },
    Over,
    /// It was paid, and the site has given the money back, because no computer has fetched the month for 25 days.
    GivenBack,
}

struct Order {
    id: String,
    once: String,
    claim_kem: String,
    said: Value,
    bank: Bank,
    /// The months that were signed, by the words of the question: the same question gets the same signatures.
    signed: BTreeMap<String, Value>,
}

struct Has {
    until: u64,
    plan: String,
    /// The number of its newest entitlement.
    number: u64,
}

struct Books {
    now: u64,
    /// The site charges so many cents more than the button said.
    more: u64,
    orders: Vec<Order>,
    accounts: BTreeMap<String, Has>,
    /// Which account got a month, by the number of the month.
    given: BTreeMap<String, String>,
    /// By account: the number of the newest entitlement that the storage has.
    storage: BTreeMap<String, u64>,
}

/// The site, the bank and the storage.
struct World {
    books: Mutex<Books>,
    power: Mutex<(usize, Cut)>,
    /// Which functions were asked, and what.
    heard: Mutex<Vec<(String, Value)>>,
}

impl World {
    fn new() -> Arc<World> {
        Arc::new(World {
            books: Mutex::new(Books {
                now: NOW,
                more: 0,
                orders: Vec::new(),
                accounts: BTreeMap::new(),
                given: BTreeMap::new(),
                storage: BTreeMap::new(),
            }),
            power: Mutex::new((0, Cut::Never)),
            heard: Mutex::new(Vec::new()),
        })
    }

    fn now(&self) -> u64 {
        self.books.lock().unwrap().now
    }

    fn is(&self, now: u64) {
        self.books.lock().unwrap().now = now;
    }

    fn cuts(&self, cut: Cut) {
        *self.power.lock().unwrap() = (0, cut);
    }

    /// One call. `None`: it did its work, and its answer is lost.
    fn call<T>(&self, work: impl FnOnce(&mut Books) -> T) -> Option<T> {
        let (number, cut) = {
            let mut power = self.power.lock().unwrap();
            power.0 += 1;
            *power
        };
        if cut == Cut::Before(number) {
            resume_unwind(Box::new(PowerIsOut));
        }
        let done = work(&mut self.books.lock().unwrap());
        if cut == Cut::After(number) {
            resume_unwind(Box::new(PowerIsOut));
        }
        (cut != Cut::Lost(number)).then_some(done)
    }

    /// Anna pays an order on the page of the bank.
    fn pays(&self, id: &str) {
        let mut books = self.books.lock().unwrap();
        let at = books.now;
        let order = books.order(id).unwrap();
        assert!(order.bank == Bank::Waits, "{id} is paid twice");
        order.bank = Bank::Paid { at };
    }

    /// No computer has fetched the month of an order for 25 days.
    fn gives_back(&self, id: &str) {
        self.books.lock().unwrap().order(id).unwrap().bank = Bank::GivenBack;
    }

    /// The orders that were paid.
    fn paid(&self) -> Vec<String> {
        let books = self.books.lock().unwrap();
        let paid = books.orders.iter();
        let paid = paid.filter(|order| matches!(order.bank, Bank::Paid { .. }));
        paid.map(|order| order.id.clone()).collect()
    }

    /// Which functions were asked since the last look.
    fn asked(&self) -> Vec<(String, Value)> {
        std::mem::take(&mut *self.heard.lock().unwrap())
    }
}

/// The way to the site.
struct ToSite(Arc<World>);

impl Transport for ToSite {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let site = "https://pay.azlin.example";
        let function = call.url.strip_prefix(&format!("{site}/_azl/fn/"));
        let function = function.expect("only functions of the site in the signed map are asked");
        assert_eq!(call.method, Method::Post);
        let origin = (String::from("origin"), String::from(site));
        assert!(call.headers.contains(&origin));
        let input: Value = serde_json::from_slice(&call.body).unwrap();
        let mut heard = self.0.heard.lock().unwrap();
        heard.push((function.to_string(), input.clone()));
        drop(heard);
        let answer = self.0.call(|books| books.answers(function, &input));
        answer.ok_or_else(|| String::from("connection reset"))
    }
}

impl TakesPaper for World {
    fn takes(&self, paper: Vec<u8>) -> Result<EntitlementTaken, Fault> {
        let paper: Value = serde_json::from_slice(&paper).unwrap();
        let account = text(&paper["account"]);
        let number = paper["number"].as_u64().unwrap();
        let taken = self.call(|books| {
            if books.storage.insert(account, number) == Some(number) {
                EntitlementTaken::Already
            } else {
                EntitlementTaken::Now {
                    number: EntitlementNumber::new(number).unwrap(),
                }
            }
        });
        taken.ok_or(Fault::NotConfirmed)
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap().to_string()
}

/// The answer of a function.
fn said(status: u16, answer: &Value, paper: Option<&Value>) -> HttpReply {
    let mut whole = json!({ "status": status, "answer": answer.to_string() });
    if let Some(paper) = paper {
        whole["paper"] = json!(paper.to_string());
    }
    reply(200, &whole.to_string())
}

fn refused(status: u16, word: &str) -> HttpReply {
    said(status, &json!({ "error": word }), None)
}

impl Books {
    fn order(&mut self, id: &str) -> Option<&mut Order> {
        self.orders.iter_mut().find(|order| order.id == id)
    }

    fn answers(&mut self, function: &str, input: &Value) -> HttpReply {
        let say = input["say"].as_str();
        let say: Option<Value> = say.map(|say| serde_json::from_str(say).unwrap());
        match (function, say) {
            ("pay.begin", Some(say)) => self.begins(&text(&input["once"]), &say),
            ("pay.order", None) => self.stands(&text(&input["order"])),
            ("pay.change", Some(_)) => {
                assert_eq!(input["act"], "abandon");
                self.abandons(&text(&input["order"]))
            }
            ("pay.tokens", None) => {
                let key = |plan: &str| {
                    json!({"tier": plan, "year": 2026, "key_id": format!("{plan}/2026"),
                        "public_key_pem": pem(N1)})
                };
                said(200, &json!({ "keys": [key(PLAN), key(BIGGER)] }), None)
            }
            ("pay.tokens", Some(say)) => self.signs(&say),
            ("pay.redeem", Some(say)) if input["gives"] == "token" => self.gives(&say),
            ("pay.redeem", Some(say)) => {
                assert_eq!(
                    (&input["gives"], &say["code"]),
                    (&json!("voucher"), &json!("GIFT"))
                );
                self.adds(&text(&say["account"]), PLAN, false)
            }
            ("pay.account", None) => self.tells(&text(&input["account"]), None),
            ("pay.sign", None) => {
                let ask: Value = serde_json::from_str(&text(&input["ask"])).unwrap();
                assert_eq!(ask["sign"], "owed");
                let papers = ask["papers"].as_array().unwrap().iter();
                let papers: Vec<String> = papers
                    .map(|paper| STANDARD.encode(paper.to_string()))
                    .collect();
                let answer = json!({ "papers": papers }).to_string();
                reply(200, &json!({ "answer": answer }).to_string())
            }
            (other, say) => panic!("{other} with {say:?}"),
        }
    }

    fn begins(&mut self, once: &str, say: &Value) -> HttpReply {
        let shown: ShownPrice = serde_json::from_value(say["shown"].clone()).unwrap();
        let earlier = say["renews"]["checkout_id"].as_str();
        let earlier = earlier.and_then(|id| self.order(id));
        if earlier.is_some_and(|earlier| earlier.bank == Bank::GivenBack) {
            // The money for that order went back, so its price does not count any more.
            return refused(409, "not_paid");
        }
        if self.orders.iter().all(|order| order.once != once) {
            let id = format!("ck_{}", self.orders.len() + 1);
            let said = json!({
                "checkout_id": id, "tier": say["tier"], "months": say["months"],
                "amount_cents": shown.price().amount + self.more, "currency": "EUR",
                "ladder_version": 7, "surface": {"kind": "browser"},
            });
            self.orders.push(Order {
                id,
                once: once.to_string(),
                claim_kem: text(&say["claim_kem"]),
                said,
                bank: Bank::Waits,
                signed: BTreeMap::new(),
            });
        }
        let mut orders = self.orders.iter();
        let order = orders.find(|order| order.once == once).unwrap();
        said(201, &order.said, None)
    }

    fn stands(&mut self, id: &str) -> HttpReply {
        let now = self.now;
        let Some(order) = self.order(id) else {
            return refused(404, "no_such_checkout");
        };
        let mut stands = order.said.clone();
        match order.bank {
            Bank::Waits => stands["status"] = json!("pending"),
            Bank::Over => stands["status"] = json!("expired"),
            Bank::GivenBack => stands["status"] = json!("reversed"),
            Bank::Paid { at } => {
                stands["status"] = json!("approved");
                // The site keeps what a payment brings for thirty days.
                if now <= at + 30 * DAY {
                    let brings = json!({
                        "renewal_of": null, "grant": "period_tokens", "tier": order.said["tier"],
                        "period_tokens": {"checkout_id": id, "months": order.said["months"],
                            "issue_key": ISSUE_KEY},
                    });
                    let brings = brings.to_string();
                    stands["sealed_signup"] =
                        json!(claim::seal(&order.claim_kem, id, brings.as_bytes()));
                }
            }
        }
        said(200, &stands, None)
    }

    fn abandons(&mut self, id: &str) -> HttpReply {
        let Some(order) = self.order(id) else {
            return refused(404, "no_such_checkout");
        };
        if matches!(order.bank, Bank::Paid { .. }) {
            return refused(409, "checkout_paid");
        }
        order.bank = Bank::Over;
        said(
            200,
            &json!({ "checkout_id": id, "status": "expired" }),
            None,
        )
    }

    /// Signs the months of an order without seeing them.
    fn signs(&mut self, say: &Value) -> HttpReply {
        let now = i64::try_from(self.now).unwrap();
        let order = self.order(&text(&say["checkout_id"])).unwrap();
        let at = match order.bank {
            Bank::Paid { at } => at,
            Bank::Waits | Bank::Over => return refused(409, "not_paid"),
            Bank::GivenBack => return refused(409, "nobody_fetched"),
        };
        assert_eq!(say["issue_key"], ISSUE_KEY);
        if let Some(answer) = order.signed.get(&say.to_string()) {
            return said(200, answer, None);
        }
        let at = i64::try_from(at).unwrap();
        let months = u32::try_from(order.said["months"].as_u64().unwrap()).unwrap();
        let issued = u32::try_from(order.signed.len()).unwrap();
        if issued == months {
            return refused(409, "already_issued");
        }
        if issued >= IssueSchedule::due_by(months, at, now) {
            let schedule = IssueSchedule::at(months, issued, at);
            let not_due = json!({ "error": "not_due", "schedule": schedule });
            return said(409, &not_due, None);
        }
        let [blinded] = say["blinded"].as_array().unwrap().as_slice() else {
            panic!("one month at a time");
        };
        let answer = json!({
            "tier": order.said["tier"], "key_id": say["key_id"], "public_key_pem": pem(N1),
            "blind_signatures": [blind_sign(N1, D1, &text(blinded))],
            "schedule": IssueSchedule::at(months, issued + 1, at),
        });
        order.signed.insert(say.to_string(), answer.clone());
        said(200, &answer, None)
    }

    /// Gives a month to an account.
    fn gives(&mut self, say: &Value) -> HttpReply {
        let month: PeriodToken = serde_json::from_value(say.clone()).unwrap();
        let issuer = Issuer::new(&month.tier, month.year, &pem(N1)).unwrap();
        issuer.verify(&month).unwrap();
        let account = text(&say["account"]);
        match self.given.get(&month.nonce) {
            Some(owner) if *owner == account => return self.tells(&account, None),
            Some(_) => return refused(409, "token_used"),
            None => {}
        }
        let answer = self.adds(&account, &month.tier, say["change_tier"] == json!(true));
        self.given.insert(month.nonce, account);
        answer
    }

    /// A month of `plan` for an account. With `moves` that becomes its plan, and the days that are left are counted in it, today included.
    /// Without, the month is worth less or more days of the plan that the account has.
    fn adds(&mut self, account: &str, plan: &str, moves: bool) -> HttpReply {
        let today = self.now / DAY;
        let has = self.accounts.entry(account.to_string());
        let has = has.or_insert_with(|| Has {
            until: (today + 1) * DAY,
            plan: plan.to_string(),
            number: 0,
        });
        let left = (has.until / DAY).saturating_sub(today);
        let worth = |days: u64, from: &str, to: &str| days * costs(from) / costs(to);
        let mut credited = None;
        if moves && has.plan != plan {
            let days = worth(left, &has.plan, plan);
            has.until = (today + days) * DAY;
            has.plan = plan.to_string();
            credited = Some(days);
        }
        let days = worth(30, plan, &has.plan).max(1);
        has.until = has.until.max((today + 1) * DAY) + days * DAY;
        has.number += 1;
        self.tells(account, credited)
    }

    /// What an account has. The paper comes with it until the storage has it.
    fn tells(&self, account: &str, credited: Option<u64>) -> HttpReply {
        let Some(has) = self.accounts.get(account) else {
            return refused(404, "no_such_account");
        };
        let until = azul_storage::time::iso8601(has.until);
        let mut answer = json!({ "period_until": until, "tier": has.plan });
        if let Some(days) = credited {
            answer["credited_days"] = json!(days);
        }
        let paper = json!({ "account": account, "until": has.until, "number": has.number });
        let is_owed = self.storage.get(account) != Some(&has.number);
        said(200, &answer, is_owed.then_some(&paper))
    }
}

/// A computer of Anna: its disk and its keychain.
struct Computer {
    disk: TempDir,
    keys: Arc<MemoryKeyring>,
}

impl Computer {
    /// Anna has begun an account here, and the storage does not have it yet.
    fn new() -> Computer {
        let computer = Computer::empty();
        let names = EntryNames::Person {
            name: Name::new("Anna").unwrap(),
            mail: None,
            device: None,
        };
        let now = Stamp::from_secs(NOW);
        let draw = || {
            Ok(NewAccount::draw(
                AccountKind::Personal,
                &names,
                now,
                &mut OsEntropy,
            )?)
        };
        computer.folder().begin(&storage(), draw).unwrap();
        computer
    }

    fn empty() -> Computer {
        Computer {
            disk: TempDir::new("azlin-paying"),
            keys: Arc::new(MemoryKeyring::new()),
        }
    }

    /// The storage has the account `address`, and this computer is one of its devices.
    fn comes_in(&self, address: AccountAddress) {
        let own = OwnDevice::draw(&mut OsEntropy).unwrap();
        let anna = MemberId::from_bytes([7; 16]);
        self.folder()
            .is_in(address, (&own, anna), Vec::new())
            .unwrap();
    }

    fn folder(&self) -> AccountFolder {
        let state = StateDir::open(self.disk.path()).unwrap();
        let keys = Arc::clone(&self.keys) as Arc<dyn KeyringStore>;
        AccountFolder::of(&state).with_keys(keys)
    }

    /// The program starts. What it knew before stands on the disk.
    fn paying(&self, world: &Arc<World>, files: Option<&Arc<MemoryBucket>>) -> Paying {
        let PayAt::Site { host } = fixture::pay_at() else {
            panic!("the storage of the tests sells something");
        };
        let folder = self.folder();
        let mut paying = Paying::new(PayingParts {
            folder: &folder,
            sold_by: SoldBy {
                issuer: fixture::issuer(),
                site: host,
            },
            http: Arc::new(ToSite(Arc::clone(world))),
            files: files.map(|files| Arc::clone(files) as Arc<dyn Drive>),
            language: String::from("en"),
        })
        .unwrap();
        paying.pause = Some(Duration::ZERO);
        paying
    }
}

fn storage() -> StorageAddress {
    let (key, root) = ("a1".repeat(48), "5c".repeat(48));
    let line = format!("azlin://203.0.113.7:12611/{key}?map={root}");
    match AzlinText::read(&line).unwrap() {
        AzlinText::Storage(storage) => storage,
        other => panic!("{other:?}"),
    }
}

/// What Anna and the program do after each start: they go on with what is there, and order something only when there is neither a month nor an
/// order.
fn buys(world: &Arc<World>, computer: &Computer) -> Stand {
    let paying = computer.paying(world, None);
    let stand = paying.go_on(world.as_ref(), world.now()).unwrap();
    if stand.paid.is_some() || !stand.troubles.is_empty() {
        return stand;
    }
    let order = match stand.orders.into_iter().next() {
        Some(OrderStands { order, is }) => match is {
            OrderIs::Unpaid => order.checkout_id,
            // Its answer was lost, or it is paid: the next start sees it.
            OrderIs::Paid | OrderIs::NotKnown(_) => return Stand::default(),
            OrderIs::Over(_) | OrderIs::TakenBack(_) | OrderIs::NeedsHelp(_) => panic!("{is:?}"),
        },
        None => {
            let price = price(PLAN, 12);
            let to_pay = paying.order(&price, MonthsFor::NewAccount, ONLINE, world.now());
            to_pay.unwrap().order
        }
    };
    world.pays(&order);
    paying.go_on(world.as_ref(), world.now()).unwrap()
}

/// The power goes out at each call of a purchase, before and after it does its work, and each answer gets lost once. RED when Anna pays a
/// second time, when a month is signed or given twice, when the storage does not hear of it, or when its number is not written down.
#[test]
fn an_account_is_paid_and_opened_and_an_interruption_costs_nothing_twice() {
    let at_each_call = |n| [Cut::Before(n), Cut::After(n), Cut::Lost(n)];
    let cuts = (1..=CALLS).flat_map(at_each_call);
    for cut in cuts.chain([Cut::Never]) {
        let (world, computer) = (World::new(), Computer::new());
        world.cuts(cut);
        let first = catch_unwind(AssertUnwindSafe(|| buys(&world, &computer)));
        let goes_out = matches!(cut, Cut::Before(_) | Cut::After(_));
        assert_eq!(first.is_err(), goes_out, "{cut:?}");
        let calls = world.power.lock().unwrap().0;
        assert!(cut != Cut::Never || calls == CALLS, "{calls}");
        world.cuts(Cut::Never);
        for _ in 0..3 {
            buys(&world, &computer);
        }

        assert_eq!(world.paid().len(), 1, "{cut:?}");
        let paying = computer.paying(&world, None);
        assert_eq!(paying.open().unwrap(), Vec::new(), "{cut:?}");
        let account = paying.address.account.to_string();
        let books = world.books.lock().unwrap();
        let signed: usize = books.orders.iter().map(|order| order.signed.len()).sum();
        assert_eq!((signed, books.given.len()), (1, 1), "{cut:?}");
        assert_eq!(books.accounts[&account].until, FIRST_END, "{cut:?}");
        assert_eq!(books.storage[&account], 1, "{cut:?}");
        let months = paying.months().unwrap();
        let numbers: Vec<&String> = months.iter().map(|month| &month.nonce).collect();
        assert_eq!(numbers, books.given.keys().collect::<Vec<_>>(), "{cut:?}");
        assert_eq!(months[0].until, FIRST_END, "{cut:?}");
    }
}

/// The site learns who pays, and it learns which account gets a month. RED when one question tells it both.
#[test]
fn no_question_names_an_order_and_an_account() {
    let (world, computer) = (World::new(), Computer::new());
    buys(&world, &computer);
    let account = computer.paying(&world, None).address.account.to_string();
    let (order, once) = {
        let books = world.books.lock().unwrap();
        (books.orders[0].id.clone(), books.orders[0].once.clone())
    };
    let heard = world.asked();
    let words: Vec<&str> = heard
        .iter()
        .map(|(function, _)| function.as_str())
        .collect();
    assert_eq!(
        words,
        [
            "pay.begin",
            "pay.order",
            "pay.account",
            "pay.tokens",
            "pay.tokens",
            "pay.redeem",
            "pay.sign"
        ]
    );
    for (function, input) in &heard {
        let input = input.to_string();
        match function.as_str() {
            "pay.begin" | "pay.order" | "pay.tokens" => {
                assert!(!input.contains(&account), "{function}: {input}");
            }
            "pay.account" | "pay.redeem" | "pay.sign" => {
                for of_the_order in [&order, &once, ISSUE_KEY, "client"] {
                    assert!(!input.contains(of_the_order), "{function}: {input}");
                }
            }
            other => panic!("{other}"),
        }
    }
}

/// Anna presses the button twice, and the next day she wants another plan. RED when two orders can be paid at the same time.
#[test]
fn there_is_one_order_at_a_time_and_giving_it_up_makes_room() {
    let (world, computer) = (World::new(), Computer::new());
    let paying = computer.paying(&world, None);
    let to_pay = paying.order(&price(PLAN, 12), MonthsFor::NewAccount, ONLINE, NOW);
    let first = to_pay.unwrap();
    assert_eq!(first.costs.amount, 5000);
    match paying.order(&price(BIGGER, 1), MonthsFor::NewAccount, ONLINE, NOW) {
        Err(NotPaid::StillOpen(open)) => assert_eq!(open.checkout_id, first.order),
        other => panic!("{other:?}"),
    }
    assert_eq!(paying.give_up("ck_9"), Err(NotPaid::NoSuchOrder));
    assert_eq!(paying.give_up(&first.order), Ok(GivenUp::Over));

    let to_pay = paying.order(&price(BIGGER, 1), MonthsFor::NewAccount, ONLINE, NOW);
    let second = to_pay.unwrap();
    world.pays(&second.order);
    assert_eq!(paying.give_up(&second.order), Ok(GivenUp::IsPaid));
    let stand = paying.go_on(world.as_ref(), NOW).unwrap();
    assert_eq!(stand.orders[0].is, OrderIs::Paid);
    assert_eq!(stand.paid.unwrap().plan.as_deref(), Some(BIGGER));
}

/// Anna pays, and opens her laptop again after forty days. The site keeps what a payment brings for thirty. RED when she cannot buy anything until
/// the operator has answered her, and when the number of the lost order is gone.
#[test]
fn an_order_that_only_the_operator_can_help_with_is_kept_and_blocks_no_other() {
    let (world, computer) = (World::new(), Computer::new());
    let paying = computer.paying(&world, None);
    let to_pay = paying.order(&price(PLAN, 1), MonthsFor::NewAccount, ONLINE, NOW);
    let lost = to_pay.unwrap().order;
    world.pays(&lost);
    let later = NOW + 40 * DAY;
    world.is(later);
    let stand = paying.go_on(world.as_ref(), later).unwrap();
    assert!(matches!(stand.orders[0].is, OrderIs::NeedsHelp(_)));

    let paying = computer.paying(&world, None);
    let open = paying.open().unwrap();
    assert_eq!(
        (open.len(), open[0].checkout_id.as_str()),
        (1, lost.as_str())
    );
    let to_pay = paying.order(&price(PLAN, 1), MonthsFor::NewAccount, ONLINE, later);
    let order = to_pay.unwrap().order;
    world.pays(&order);
    let stand = paying.go_on(world.as_ref(), later).unwrap();
    assert!(stand.paid.is_some());
    assert_eq!(paying.open().unwrap().len(), 1);
}

/// RED when Anna gets the page of an order that costs more than her button said, or when that order can still be paid.
#[test]
fn another_price_than_the_one_on_the_button_is_never_paid() {
    let (world, computer) = (World::new(), Computer::new());
    world.books.lock().unwrap().more = 1;
    let paying = computer.paying(&world, None);
    match paying.order(&price(PLAN, 1), MonthsFor::NewAccount, ONLINE, NOW) {
        Err(NotPaid::OtherPrice(why)) => {
            assert_eq!((why.shown.amount, why.charged.amount), (500, 501));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(paying.open().unwrap(), Vec::new());
    assert!(world.books.lock().unwrap().orders[0].bank == Bank::Over);
}

/// Anna has a year of 1 TB and takes 2 TB. RED when the days that are left are lost, or when the site counts them in another way than the app
/// has told her. The answer to the change gets lost once: then the site does not say the number of the days again, and everything else is the same.
#[test]
fn a_bigger_plan_counts_the_days_that_are_left() {
    for is_lost in [false, true] {
        let (world, computer) = (World::new(), Computer::new());
        let paid = buys(&world, &computer).paid.unwrap();
        assert_eq!(paid.days_left(NOW), 31);
        let shown = on_sale().days_in(paid.days_left(NOW), PLAN, BIGGER);
        assert_eq!(shown, 15);

        let paying = computer.paying(&world, None);
        let to_pay = paying.order(&price(BIGGER, 1), MonthsFor::BiggerPlan, ONLINE, NOW);
        world.pays(&to_pay.unwrap().order);
        if is_lost {
            // the order, the account, the keys, the signature, the month
            world.cuts(Cut::Lost(5));
        }
        let first = paying.go_on(world.as_ref(), NOW).unwrap();
        assert_eq!(first.troubles.is_empty(), !is_lost);
        world.cuts(Cut::Never);
        let stand = if is_lost {
            computer
                .paying(&world, None)
                .go_on(world.as_ref(), NOW)
                .unwrap()
        } else {
            first
        };
        assert_eq!(stand.credited_days, (!is_lost).then_some(shown));
        let paid = stand.paid.unwrap();
        assert_eq!(paid.plan.as_deref(), Some(BIGGER));
        assert_eq!(paid.until, (NOW / DAY + u64::from(shown)) * DAY + MONTH);
        assert_eq!(stand.storage, Some(StorageHas::It));
        assert_eq!(world.books.lock().unwrap().given.len(), 2);

        let heard = world.asked();
        let begun = heard.iter().filter(|(function, _)| function == "pay.begin");
        for (_, input) in begun {
            let say: Value = serde_json::from_str(&text(&input["say"])).unwrap();
            assert_eq!(
                (&say["grant"], &say["upgrade"]),
                (&json!("period_tokens"), &json!(true))
            );
        }
    }
}

/// Anna's laptop has fetched the last month of an order, and her phone has not heard of it. RED when the phone calls that a trouble, or asks again
/// and again.
#[test]
fn an_order_whose_months_are_all_fetched_is_no_trouble() {
    let (world, laptop, phone) = (World::new(), Computer::new(), Computer::empty());
    let paying = laptop.paying(&world, None);
    let to_pay = paying.order(&price(PLAN, 1), MonthsFor::NewAccount, ONLINE, NOW);
    let order = to_pay.unwrap().order;
    world.pays(&order);
    paying.go_on(world.as_ref(), NOW).unwrap();

    phone.comes_in(paying.address);
    let on_the_phone = phone.paying(&world, None);
    let grant = VaultGrant::new(&order, PLAN, 1, ISSUE_KEY);
    on_the_phone.keep(&VaultState::with_grant(grant)).unwrap();
    let now = FIRST_END - DAY;
    world.is(now);
    world.asked();
    for asks in [1, 0] {
        let stand = on_the_phone.go_on(world.as_ref(), now).unwrap();
        assert_eq!(stand.troubles, Vec::new());
        assert_eq!(stand.look_again, None);
        let heard = world.asked();
        let signed = heard.iter().filter(|(_, input)| input.get("say").is_some());
        assert_eq!(signed.count(), asks);
    }
}

/// Anna buys the next month of the same plan five days before the end. She keeps her old price, and her account gets the month some hours later.
/// RED when the site sees an order and an account right after each other, and when the month never comes.
#[test]
fn the_next_month_keeps_the_price_and_waits_some_hours() {
    let (world, computer) = (World::new(), Computer::new());
    let paying = computer.paying(&world, None);
    let to_pay = paying.order(&price(PLAN, 1), MonthsFor::NewAccount, ONLINE, NOW);
    world.pays(&to_pay.unwrap().order);
    paying.go_on(world.as_ref(), NOW).unwrap();
    computer.comes_in(paying.address);

    let now = FIRST_END - 5 * DAY;
    world.is(now);
    world.asked();
    let paying = computer.paying(&world, None);
    let to_pay = paying.order(&price(PLAN, 1), MonthsFor::SamePlan, ONLINE, now);
    world.pays(&to_pay.unwrap().order);
    let stand = paying.go_on(world.as_ref(), now).unwrap();
    assert_eq!(stand.paid.unwrap().until, FIRST_END);
    let heard = world.asked();
    let words: Vec<&str> = heard
        .iter()
        .map(|(function, _)| function.as_str())
        .collect();
    assert_eq!(words, ["pay.begin", "pay.order"]);
    let say: Value = serde_json::from_str(&text(&heard[0].1["say"])).unwrap();
    assert_eq!(say["renews"]["checkout_id"], "ck_1");
    assert_eq!(say["shown"]["of"], "at_most");

    let later = stand.look_again.unwrap();
    assert!(later > now && later <= now + FIRST_LOOK_MAX_SECS);
    world.is(later);
    let stand = paying.go_on(world.as_ref(), later).unwrap();
    assert_eq!(stand.paid.unwrap().until, FIRST_END + MONTH);
    assert_eq!(paying.months().unwrap().len(), 2);
}

/// Anna's laptop lies in a drawer, and the site ends her payments. RED when the app does not know why, when it says so again after she has paid
/// again, and when an order stays that keeps her from paying.
#[test]
fn an_order_whose_month_nobody_fetched_says_so_until_somebody_pays_again() {
    let (world, computer) = (World::new(), Computer::new());
    let paying = computer.paying(&world, None);
    let to_pay = paying.order(&price(PLAN, 12), MonthsFor::NewAccount, ONLINE, NOW);
    let order = to_pay.unwrap().order;
    world.pays(&order);
    let stand = paying.go_on(world.as_ref(), NOW).unwrap();
    assert_eq!(stand.ended, None);
    computer.comes_in(paying.address);

    world.gives_back(&order);
    let now = FIRST_END + 26 * DAY;
    world.is(now);
    let ended = EndedOrder {
        order,
        plan: PLAN.to_string(),
        why: WhyEnded::NobodyFetched,
    };
    // The second time the program has just started, and it asks nobody about this order.
    for _ in 0..2 {
        let paying = computer.paying(&world, None);
        let stand = paying.go_on(world.as_ref(), now).unwrap();
        assert_eq!(stand.ended.as_ref(), Some(&ended));
        assert_eq!((stand.months_to_come, stand.orders.len()), (false, 0));
    }

    let later = now + 60;
    world.is(later);
    let paying = computer.paying(&world, None);
    world.asked();
    let to_pay = paying.order(&price(PLAN, 1), MonthsFor::SamePlan, ONLINE, later);
    // First she wants the price of her earlier order. The site refuses that, and she gets the one of today without a word.
    let asked = world.asked();
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert_eq!(paying.open().unwrap()[0].renews, None);
    world.pays(&to_pay.unwrap().order);
    let stand = paying.go_on(world.as_ref(), later).unwrap();
    assert_eq!(stand.ended, None);
    assert!(stand.paid.unwrap().until > later);
}

/// Anna pays for a year on her laptop and does not open it for a month. RED when her phone does not fetch the second month, when both fetch it, or
/// when the laptop does not know its number afterwards.
#[test]
fn another_computer_of_the_person_goes_on_with_the_months() {
    let (world, laptop, phone) = (World::new(), Computer::new(), Computer::empty());
    let space = Arc::new(MemoryBucket::new());
    buys(&world, &laptop);
    let address = laptop.paying(&world, None).address;
    laptop.comes_in(address);
    phone.comes_in(address);
    let paying = laptop.paying(&world, Some(&space));
    let stand = paying.go_on(world.as_ref(), NOW).unwrap();
    assert_eq!(stand.look_again, Some(FIRST_END - REDEEM_AHEAD_SECS));
    let files = Arc::clone(&space) as Arc<dyn Drive>;
    let here = months_of(&laptop.folder(), &address, Some(files));
    assert!(here.local_is_redundant().unwrap());

    let now = NOW + MONTH;
    world.is(now);
    let on_the_phone = phone.paying(&world, Some(&space));
    let stand = on_the_phone.go_on(world.as_ref(), now).unwrap();
    assert_eq!(stand.troubles, Vec::new());
    assert_eq!(stand.paid.unwrap().until, FIRST_END + MONTH);
    let stand = paying.go_on(world.as_ref(), now).unwrap();
    assert_eq!(stand.paid.unwrap().until, FIRST_END + MONTH);
    assert_eq!(world.books.lock().unwrap().given.len(), 2);
    assert_eq!(paying.months().unwrap(), on_the_phone.months().unwrap());
}

/// RED when a voucher does not reach the storage.
#[test]
fn a_voucher_pays_for_a_new_account() {
    let (world, computer) = (World::new(), Computer::new());
    let paying = computer.paying(&world, None);
    let stand = paying.voucher(world.as_ref(), " GIFT ").unwrap();
    assert_eq!(stand.paid.unwrap().until, FIRST_END);
    assert_eq!(stand.storage, Some(StorageHas::It));
}

/// RED when somebody loses the days of a plan that is not sold any more.
#[test]
fn the_days_of_another_plan_are_counted_by_price_and_else_by_size() {
    let on_sale = on_sale();
    assert_eq!(on_sale.days_in(41, PLAN, BIGGER), 20);
    assert_eq!(on_sale.days_in(10, BIGGER, PLAN), 20);
    assert_eq!(on_sale.days_in(40, "500GB", PLAN), 20);
    assert_eq!(on_sale.days_in(40, "a plan", PLAN), 0);
    assert_eq!(on_sale.days_in(0, PLAN, BIGGER), 0);
}
