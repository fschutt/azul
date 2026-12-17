//! The registrar against a stand-in transport that records every call: the shape of the calls, the
//! rules of a purchase (one call, never repeated, an intent first, a price asked again), the
//! journal, the polling and the expiry lines. The simulator of the Registrar, with the whole account
//! behind it, is in `azlin-workspace-testbeds` (`registrar_sim_test.rs`).

use std::sync::Mutex;

use azul_storage::{
    testing::TempDir,
    transport::{HttpCall, HttpReply, Method, Transport},
};
use serde_json::{json, Value};

use super::*;
use crate::{cloudflare::Endpoints, stalwart_plan::Secret, timing::CountingPace};

const TOKEN: &str = "cf-token-that-must-never-be-shown-0123456789";
const ACCOUNT: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f90";
const NOW: i64 = 1_793_095_200;

type Answer = Box<dyn Fn(&HttpCall) -> Result<HttpReply, String> + Send + Sync>;

struct Stub {
    calls: Mutex<Vec<HttpCall>>,
    answer: Answer,
}

impl Stub {
    fn new(answer: impl Fn(&HttpCall) -> Result<HttpReply, String> + Send + Sync + 'static) -> Stub {
        Stub { calls: Mutex::new(Vec::new()), answer: Box::new(answer) }
    }

    fn calls(&self) -> Vec<HttpCall> {
        self.calls.lock().unwrap().clone()
    }

    /// The calls whose address ends with `tail`.
    fn to(&self, tail: &str) -> Vec<HttpCall> {
        self.calls().into_iter().filter(|c| c.url.ends_with(tail)).collect()
    }
}

impl Transport for Stub {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.calls.lock().unwrap().push(call.clone());
        (self.answer)(call)
    }
}

fn reply(status: u16, body: &Value) -> Result<HttpReply, String> {
    Ok(HttpReply { status, headers: Vec::new(), body: body.to_string().into_bytes() })
}

fn ok(status: u16, result: &Value) -> Result<HttpReply, String> {
    reply(status, &json!({ "success": true, "errors": [], "messages": [], "result": result }))
}

fn refused(status: u16, message: &str) -> Result<HttpReply, String> {
    reply(status, &json!({ "success": false, "errors": [{ "code": 10000, "message": message }], "messages": [], "result": null }))
}

fn client(stub: &Stub) -> Cloudflare<'_> {
    Cloudflare::new(stub, Secret::new(TOKEN), Endpoints::production(), Limits::default())
}

fn domains(items: &[Value]) -> Result<HttpReply, String> {
    ok(200, &json!({ "domains": items }))
}

fn standard(name: &str, price: &str) -> Value {
    json!({ "name": name, "registrable": true, "tier": "standard", "pricing": { "currency": "USD", "registration_cost": price, "renewal_cost": price } })
}

fn done(name: &str) -> Value {
    json!({
        "domain_name": name, "state": "succeeded", "completed": true,
        "created_at": "2026-10-27T10:00:00Z", "updated_at": "2026-10-27T10:00:03Z",
        "context": { "registration": { "domain_name": name, "status": "active", "created_at": "2026-10-27T10:00:00Z", "expires_at": "2027-10-27T10:00:00Z", "auto_renew": false, "privacy_mode": "redaction", "locked": true } },
        "links": { "self": format!("/accounts/{ACCOUNT}/registrar/registrations/{name}/registration-status") }
    })
}

fn working(name: &str) -> Value {
    json!({ "domain_name": name, "state": "in_progress", "completed": false, "created_at": "2026-10-27T10:00:00Z", "links": {} })
}

fn registrar<'a>(cf: &'a Cloudflare<'a>) -> Registrar<'a> {
    Registrar::new(cf, ACCOUNT, BuySettings::default()).unwrap()
}

fn order_for(registrar: &Registrar<'_>, name: &str) -> Confirmed {
    let quotes = registrar.check(&[name.to_string()]).unwrap();
    let order = Order::from_quote(&quotes[0], registrar.settings()).unwrap();
    let shown = order.shown();
    Confirmed::press(&order, &shown).unwrap()
}

/// An account that sells `example.org` at 10.46 USD and registers it in the wait window.
fn selling_stub() -> Stub {
    Stub::new(|call| {
        if call.url.ends_with("/domain-check") {
            domains(&[standard("example.org", "10.46")])
        } else if call.url.ends_with("/registrations") {
            ok(201, &done("example.org"))
        } else {
            refused(404, "no route")
        }
    })
}

#[test]
fn an_amount_is_read_from_the_text_the_api_sends_and_never_from_a_float() {
    assert_eq!(Money::parse("10.46").map(Money::micros), Some(10_460_000));
    assert_eq!(Money::parse("10").map(|m| m.to_string()), Some("10.00".to_string()));
    assert_eq!(Money::parse("0.5").map(|m| m.to_string()), Some("0.50".to_string()));
    assert_eq!(Money::parse("1.234567").map(|m| m.to_string()), Some("1.234567".to_string()));
    for bad in ["", "-1", "1e3", "1,5", "abc", "10.4600001", "1000000.01", "99999999", ".5", " "] {
        assert_eq!(Money::parse(bad), None, "{bad:?}");
    }
    let text = serde_json::to_string(&Money::parse("10.46").unwrap()).unwrap();
    assert_eq!(text, "\"10.46\"");
    assert_eq!(serde_json::from_str::<Money>("\"10.46\"").unwrap(), Money::parse("10.46").unwrap());
    assert!(serde_json::from_str::<Money>("\"ten\"").is_err());
}

#[test]
fn a_name_must_be_a_registrable_domain_name() {
    let limits = Limits::default();
    assert_eq!(registrable_name(" Example.ORG. ", &limits).unwrap(), "example.org");
    for bad in ["localhost", "a_b.com", "-a.com", "a-.com", "a.c", "", "a b.com", "exa/mple.org"] {
        assert!(registrable_name(bad, &limits).is_err(), "{bad:?}");
    }
}

#[test]
fn a_check_asks_one_call_and_reads_every_state_the_page_shows() {
    let stub = Stub::new(|_| {
        domains(&[
            standard("buyme.dev", "10.11"),
            json!({ "name": "pricey.dev", "registrable": true, "tier": "premium", "pricing": { "currency": "USD", "registration_cost": "2500.00", "renewal_cost": "2500.00" } }),
            json!({ "name": "taken.dev", "registrable": false, "reason": "domain_unavailable" }),
            json!({ "name": "mybrand.uk", "registrable": false, "reason": "extension_not_supported_via_api" }),
            json!({ "name": "odd.xx", "registrable": false, "reason": "extension_not_supported" }),
            json!({ "name": "nope.xx", "registrable": false, "reason": "extension_disallows_registration" }),
            json!({ "name": "strange.dev", "registrable": false, "reason": "something_new" }),
            json!({ "name": "noprice.dev", "registrable": true, "tier": "standard" }),
        ])
    });
    let cf = client(&stub);
    let registrar = registrar(&cf);
    let names: Vec<String> = ["buyme.dev", "pricey.dev", "taken.dev", "mybrand.uk", "odd.xx", "nope.xx", "strange.dev", "noprice.dev", "silent.dev"].iter().map(|s| (*s).to_string()).collect();
    let quotes = registrar.check(&names).unwrap();
    let verdicts: Vec<Verdict> = quotes.iter().map(|q| q.verdict.clone()).collect();
    assert_eq!(
        verdicts,
        vec![
            Verdict::CanBuy,
            Verdict::Premium,
            Verdict::Taken,
            Verdict::NotViaApi,
            Verdict::NotSupported,
            Verdict::NotAllowed,
            Verdict::Other("something_new".to_string()),
            Verdict::Other("no price".to_string()),
            Verdict::Other("no answer".to_string()),
        ]
    );
    assert_eq!(quotes[0].price.as_ref().unwrap().registration, Money::parse("10.11").unwrap());
    let calls = stub.calls();
    assert_eq!(calls.len(), 1, "one call for all names");
    assert_eq!(calls[0].method, Method::Post);
    assert_eq!(calls[0].url, format!("https://api.cloudflare.com/client/v4/accounts/{ACCOUNT}/registrar/domain-check"));
    let sent: Value = serde_json::from_slice(&calls[0].body).unwrap();
    assert_eq!(sent["domains"].as_array().unwrap().len(), 9);
    assert!(calls[0].headers.iter().any(|(k, v)| k == "Authorization" && v == &format!("Bearer {TOKEN}")));
    assert!(!calls[0].url.contains(TOKEN), "the token is in the header only");
}

#[test]
fn more_than_twenty_names_are_refused_before_any_call_and_a_bad_name_too() {
    let stub = selling_stub();
    let cf = client(&stub);
    let registrar = registrar(&cf);
    let many: Vec<String> = (0..21).map(|n| format!("name{n}.org")).collect();
    assert_eq!(registrar.check(&many).unwrap_err().key, "azworkspace-reg-too-many");
    assert_eq!(registrar.check(&["no dots".to_string()]).unwrap_err().key, "azworkspace-reg-name-invalid");
    assert!(registrar.check(&[]).unwrap().is_empty());
    assert!(stub.calls().is_empty());
}

#[test]
fn a_token_that_may_not_use_the_registrar_is_dns_only() {
    let stub = Stub::new(|_| refused(403, "Authentication error"));
    let cf = client(&stub);
    assert_eq!(registrar(&cf).capability().unwrap(), Capability::DnsOnly);
    let stub = selling_stub();
    let cf = client(&stub);
    assert_eq!(registrar(&cf).capability().unwrap(), Capability::CanBuy);
}

#[test]
fn only_a_name_for_sale_becomes_an_order() {
    let stub = Stub::new(|_| {
        domains(&[
            standard("buyme.dev", "10.11"),
            json!({ "name": "pricey.dev", "registrable": true, "tier": "premium", "pricing": { "currency": "USD", "registration_cost": "2500.00" } }),
            json!({ "name": "taken.dev", "registrable": false, "reason": "domain_unavailable" }),
        ])
    });
    let cf = client(&stub);
    let registrar = registrar(&cf);
    let quotes = registrar.check(&["buyme.dev".to_string(), "pricey.dev".to_string(), "taken.dev".to_string()]).unwrap();
    assert!(Order::from_quote(&quotes[0], registrar.settings()).is_ok());
    assert_eq!(Order::from_quote(&quotes[1], registrar.settings()).unwrap_err().key, "azworkspace-reg-premium-off");
    assert_eq!(Order::from_quote(&quotes[2], registrar.settings()).unwrap_err().key, "azworkspace-reg-verdict-taken");
    let with_premium = BuySettings { premium: true, ..BuySettings::default() };
    let order = Order::from_quote(&quotes[1], &with_premium).unwrap();
    assert!(order.is_premium());
    assert_eq!(order.confirm_words().key, "azworkspace-reg-confirm-premium");
}

#[test]
fn the_confirmation_must_show_the_exact_name_price_currency_and_period() {
    let stub = selling_stub();
    let cf = client(&stub);
    let registrar = registrar(&cf);
    let quote = registrar.check(&["example.org".to_string()]).unwrap().remove(0);
    let order = Order::from_quote(&quote, registrar.settings()).unwrap();
    let shown = order.shown();
    assert_eq!((shown.name.as_str(), shown.price.as_str(), shown.currency.as_str(), shown.years), ("example.org", "10.46", "USD", 1));
    assert!(Confirmed::press(&order, &shown).is_ok());
    for wrong in [
        Shown { name: "example.com".to_string(), ..shown.clone() },
        Shown { price: "10.45".to_string(), ..shown.clone() },
        Shown { currency: "EUR".to_string(), ..shown.clone() },
        Shown { years: 2, ..shown.clone() },
    ] {
        assert_eq!(Confirmed::press(&order, &wrong).unwrap_err().key, "azworkspace-reg-confirm-mismatch");
    }
    let words = order.confirm_words();
    assert_eq!((words.get("name"), words.get("price"), words.get("currency"), words.get("years")), (Some("example.org"), Some("10.46"), Some("USD"), Some("1")));
    assert_eq!(order.button_words().get("price"), Some("10.46"));
}

#[test]
fn a_purchase_sends_the_register_call_once_with_the_async_header_and_saves_the_receipt() {
    let stub = selling_stub();
    let cf = client(&stub);
    let registrar = registrar(&cf);
    let confirmed = order_for(&registrar, "example.org");
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    let receipt = match registrar.buy(&confirmed, &journal, NOW) {
        Buy::Registered(receipt) => receipt,
        other => panic!("{other:?}"),
    };
    assert_eq!((receipt.name.as_str(), receipt.price.to_string().as_str(), receipt.currency.as_str(), receipt.years), ("example.org", "10.46", "USD", 1));
    assert_eq!(receipt.expires_at.as_deref(), Some("2027-10-27T10:00:00Z"));
    let posts = stub.to("/registrations");
    assert_eq!(posts.len(), 1, "the register call is sent once");
    assert_eq!(posts[0].method, Method::Post);
    assert!(posts[0].headers.iter().any(|(k, v)| k == "Prefer" && v == "respond-async"));
    let sent: Value = serde_json::from_slice(&posts[0].body).unwrap();
    assert_eq!(sent, json!({ "domain_name": "example.org", "years": 1, "auto_renew": false }));
    let checks = stub.to("/domain-check");
    assert_eq!(checks.len(), 2, "the order's check and the one just before the call");
    // the journal: the intent is done and the receipt is there
    let file = journal.read().unwrap();
    assert_eq!(file.intents.len(), 1);
    assert_eq!(file.intents[0].state, IntentState::Done);
    assert_eq!(file.receipts, vec![receipt]);
    // the same name cannot be bought again
    let again = registrar.buy(&confirmed, &journal, NOW + 5);
    assert_eq!(again, Buy::Refused(Words::new("azworkspace-reg-already").arg("name", "example.org")));
    assert_eq!(stub.to("/registrations").len(), 1);
}

#[test]
fn a_price_that_changed_since_the_order_buys_nothing() {
    let asked = Mutex::new(0);
    let stub = Stub::new(move |call| {
        if call.url.ends_with("/domain-check") {
            let mut n = asked.lock().unwrap();
            *n += 1;
            // the second check (just before the call) sees a higher price
            domains(&[standard("example.org", if *n == 1 { "10.46" } else { "12.00" })])
        } else {
            ok(201, &done("example.org"))
        }
    });
    let cf = client(&stub);
    let registrar = registrar(&cf);
    let confirmed = order_for(&registrar, "example.org");
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    let Buy::PriceChanged(quote) = registrar.buy(&confirmed, &journal, NOW) else { panic!("expected a new price") };
    assert_eq!(quote.price.unwrap().registration.to_string(), "12.00");
    assert!(stub.to("/registrations").is_empty(), "nothing is bought");
    assert!(journal.read().unwrap().intents.is_empty(), "and nothing is written");
}

#[test]
fn a_name_that_is_taken_meanwhile_buys_nothing() {
    let asked = Mutex::new(0);
    let stub = Stub::new(move |_| {
        let mut n = asked.lock().unwrap();
        *n += 1;
        if *n == 1 {
            domains(&[standard("example.org", "10.46")])
        } else {
            domains(&[json!({ "name": "example.org", "registrable": false, "reason": "domain_unavailable" })])
        }
    });
    let cf = client(&stub);
    let registrar = registrar(&cf);
    let confirmed = order_for(&registrar, "example.org");
    let store = MemoryJournal::new();
    assert_eq!(registrar.buy(&confirmed, &Journal::new(&store), NOW), Buy::NotAvailable(Verdict::Taken));
    assert!(stub.to("/registrations").is_empty());
}

#[test]
fn a_cap_stops_the_purchase_before_any_call() {
    let stub = selling_stub();
    let cf = client(&stub);
    let settings = BuySettings { per_purchase: Money::from_units(10), ..BuySettings::default() };
    let registrar = Registrar::new(&cf, ACCOUNT, settings).unwrap();
    let quote = registrar.check(&["example.org".to_string()]).unwrap().remove(0);
    let order = Order::from_quote(&quote, registrar.settings()).unwrap();
    let confirmed = Confirmed::press(&order, &order.shown()).unwrap();
    let before = stub.calls().len();
    let store = MemoryJournal::new();
    let Buy::Refused(words) = registrar.buy(&confirmed, &Journal::new(&store), NOW) else { panic!("expected a refusal") };
    assert_eq!((words.key.as_str(), words.get("price"), words.get("cap")), ("azworkspace-reg-over-cap", Some("10.46"), Some("10.00")));
    assert_eq!(stub.calls().len(), before, "not even a check is sent");
}

#[test]
fn the_cap_of_a_day_counts_what_was_bought_and_what_is_open() {
    let stub = selling_stub();
    let cf = client(&stub);
    let settings = BuySettings { per_purchase: Money::from_units(20), per_day: Money::from_units(20), ..BuySettings::default() };
    let registrar = Registrar::new(&cf, ACCOUNT, settings).unwrap();
    let confirmed = order_for(&registrar, "example.org");
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    // an open purchase of 10.00 an hour ago
    journal.begin("other.org", Money::from_units(10), "USD", NOW - 3600).unwrap();
    let Buy::Refused(words) = registrar.buy(&confirmed, &journal, NOW) else { panic!("expected a refusal") };
    assert_eq!(words.key, "azworkspace-reg-over-day");
    assert_eq!(words.get("spent"), Some("10.00"));
    // a day later the old one no longer counts
    assert!(matches!(registrar.buy(&confirmed, &journal, NOW + 90_000), Buy::Registered(_)));
}

#[test]
fn a_price_in_another_currency_than_the_cap_is_refused() {
    let stub = Stub::new(|_| domains(&[json!({ "name": "example.org", "registrable": true, "tier": "standard", "pricing": { "currency": "EUR", "registration_cost": "9.00", "renewal_cost": "9.00" } })]));
    let cf = client(&stub);
    let registrar = registrar(&cf);
    let quote = registrar.check(&["example.org".to_string()]).unwrap().remove(0);
    let order = Order::from_quote(&quote, registrar.settings()).unwrap();
    let confirmed = Confirmed::press(&order, &order.shown()).unwrap();
    let store = MemoryJournal::new();
    let Buy::Refused(words) = registrar.buy(&confirmed, &Journal::new(&store), NOW) else { panic!("expected a refusal") };
    assert_eq!(words.key, "azworkspace-reg-currency");
    assert!(stub.to("/registrations").is_empty());
}

#[test]
fn when_the_intent_cannot_be_saved_nothing_is_sent() {
    let stub = selling_stub();
    let cf = client(&stub);
    let registrar = registrar(&cf);
    let confirmed = order_for(&registrar, "example.org");
    let store = MemoryJournal::new();
    store.refuse_next_saves(1);
    let Buy::Refused(words) = registrar.buy(&confirmed, &Journal::new(&store), NOW) else { panic!("expected a refusal") };
    assert_eq!(words.key, "azworkspace-reg-journal-write");
    assert!(stub.to("/registrations").is_empty());
}

#[test]
fn a_journal_that_cannot_be_read_blocks_every_purchase() {
    let stub = selling_stub();
    let cf = client(&stub);
    let registrar = registrar(&cf);
    let confirmed = order_for(&registrar, "example.org");
    let store = MemoryJournal::new();
    store.put(b"this is not a journal");
    let Buy::Refused(words) = registrar.buy(&confirmed, &Journal::new(&store), NOW) else { panic!("expected a refusal") };
    assert_eq!(words.key, "azworkspace-reg-journal-unreadable");
    assert!(stub.to("/registrations").is_empty());
    // a journal of a newer layout is not read either
    let mut newer = JournalFile::new();
    newer.header.fmt_ver = JOURNAL_VERSION + 1;
    store.put(&serde_json::to_vec(&newer).unwrap());
    assert!(Journal::new(&store).read().is_err());
}

#[test]
fn a_lost_answer_is_never_sent_again() {
    let stub = Stub::new(|call| {
        if call.url.ends_with("/domain-check") {
            domains(&[standard("example.org", "10.46")])
        } else if call.url.ends_with("/registrations") {
            Err("connection reset".to_string())
        } else {
            refused(404, "not found")
        }
    });
    let cf = client(&stub);
    let registrar = registrar(&cf);
    let confirmed = order_for(&registrar, "example.org");
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    let Buy::Unknown(words) = registrar.buy(&confirmed, &journal, NOW) else { panic!("expected unknown") };
    assert_eq!(words.key, "azworkspace-reg-unknown");
    assert_eq!(journal.read().unwrap().intents[0].state, IntentState::Unknown);
    // a second press is refused, and nothing is sent
    let Buy::Refused(words) = registrar.buy(&confirmed, &journal, NOW + 60) else { panic!("expected a refusal") };
    assert_eq!(words.key, "azworkspace-reg-pending");
    assert_eq!(stub.to("/registrations").len(), 1, "one register call in all");
    // looking asks the status and the registration, and says it does not know; it registers nothing
    let looked = registrar.recover(&journal, NOW + 120);
    assert_eq!(looked.len(), 1);
    assert!(matches!(looked[0].1, Looked::DoNotKnow(_)), "{:?}", looked[0].1);
    assert_eq!(stub.to("/registrations/example.org").len(), 1, "the look read the registration by name, a GET");
    assert_eq!(stub.calls().iter().filter(|c| c.method == Method::Post && c.url.ends_with("/registrations")).count(), 1);
    // only the user can close it: after that a new purchase is possible, with a new confirmation
    assert_eq!(journal.dismiss("example.org").unwrap(), 1);
    assert_eq!(journal.read().unwrap().intents[0].state, IntentState::Dismissed);
}

#[test]
fn a_server_error_is_not_retried_either() {
    let stub = Stub::new(|call| {
        if call.url.ends_with("/domain-check") {
            domains(&[standard("example.org", "10.46")])
        } else {
            refused(503, "try later")
        }
    });
    let cf = client(&stub);
    let registrar = registrar(&cf);
    let confirmed = order_for(&registrar, "example.org");
    let store = MemoryJournal::new();
    assert!(matches!(registrar.buy(&confirmed, &Journal::new(&store), NOW), Buy::Unknown(_)));
    assert_eq!(stub.to("/registrations").len(), 1);
}

#[test]
fn a_refusal_of_cloudflare_buys_nothing_and_says_what_the_user_can_mend() {
    for (message, key) in [
        ("There is no payment method on this account", "azworkspace-reg-no-payment"),
        ("A registrant contact is required", "azworkspace-reg-no-contact"),
        ("Insufficient funds", "azworkspace-reg-no-funds"),
        ("You must accept the Domain Registration Agreement", "azworkspace-reg-no-agreement"),
        ("Something else", "azworkspace-cf-error"),
    ] {
        let message = message.to_string();
        let stub = Stub::new(move |call| if call.url.ends_with("/domain-check") { domains(&[standard("example.org", "10.46")]) } else { refused(400, &message) });
        let cf = client(&stub);
        let registrar = registrar(&cf);
        let confirmed = order_for(&registrar, "example.org");
        let store = MemoryJournal::new();
        let journal = Journal::new(&store);
        let Buy::Failed(words) = registrar.buy(&confirmed, &journal, NOW) else { panic!("{key}: expected a failure") };
        assert_eq!(words.key, key);
        assert_eq!(journal.read().unwrap().intents[0].state, IntentState::Failed);
        assert!(journal.read().unwrap().receipts.is_empty());
        // a refused call leaves nothing open: a new confirmation may try again
        assert!(journal.read().unwrap().intents.iter().all(|i| !i.state.open()));
    }
}

#[test]
fn a_token_the_registrar_refuses_is_said_and_never_shown() {
    let stub = Stub::new(|call| if call.url.ends_with("/domain-check") { domains(&[standard("example.org", "10.46")]) } else { refused(403, &format!("bad token {TOKEN}")) });
    let cf = client(&stub);
    let registrar = registrar(&cf);
    let confirmed = order_for(&registrar, "example.org");
    let store = MemoryJournal::new();
    let Buy::Failed(words) = registrar.buy(&confirmed, &Journal::new(&store), NOW) else { panic!("expected a failure") };
    assert_eq!(words.key, "azworkspace-reg-token-denied");
    assert!(!words.to_string().contains(TOKEN));
}

#[test]
fn an_accepted_purchase_is_followed_every_five_seconds_until_it_is_done() {
    let polls = Mutex::new(0);
    let stub = Stub::new(move |call| {
        if call.url.ends_with("/domain-check") {
            domains(&[standard("example.org", "10.46")])
        } else if call.url.ends_with("/registrations") {
            ok(202, &working("example.org"))
        } else {
            let mut n = polls.lock().unwrap();
            *n += 1;
            ok(200, &if *n < 4 { working("example.org") } else { done("example.org") })
        }
    });
    let cf = client(&stub);
    let registrar = registrar(&cf);
    let confirmed = order_for(&registrar, "example.org");
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    assert_eq!(registrar.buy(&confirmed, &journal, NOW), Buy::Waiting(RegState::InProgress));
    assert_eq!(journal.read().unwrap().intents[0].state, IntentState::Pending);
    let pace = CountingPace::at(NOW);
    let Followed::Registered(receipt) = registrar.follow("example.org", &journal, &pace) else { panic!("expected done") };
    assert_eq!(receipt.name, "example.org");
    assert_eq!(pace.slept(), 15, "three waits of five seconds");
    assert_eq!(stub.to("/registration-status").len(), 4);
    assert_eq!(stub.to("/registrations").len(), 1, "polling sends no second register call");
    assert_eq!(journal.read().unwrap().intents[0].state, IntentState::Done);
}

#[test]
fn polling_stops_when_the_user_is_needed_or_cloudflare_blocks_or_it_fails() {
    for (state, expect) in [("action_required", "needs"), ("blocked", "needs"), ("failed", "failed")] {
        let stub = Stub::new(move |call| {
            if call.url.ends_with("/domain-check") {
                domains(&[standard("example.org", "10.46")])
            } else if call.url.ends_with("/registrations") {
                ok(202, &working("example.org"))
            } else {
                ok(200, &json!({ "domain_name": "example.org", "state": state, "completed": state == "failed", "error": { "code": "registry_refused", "message": "The registry said no" } }))
            }
        });
        let cf = client(&stub);
        let registrar = registrar(&cf);
        let confirmed = order_for(&registrar, "example.org");
        let store = MemoryJournal::new();
        let journal = Journal::new(&store);
        let Buy::Waiting(_) = registrar.buy(&confirmed, &journal, NOW) else { panic!("expected waiting") };
        let pace = CountingPace::at(NOW);
        let followed = registrar.follow("example.org", &journal, &pace);
        match (expect, followed) {
            ("needs", Followed::NeedsYou(_)) | ("failed", Followed::Failed(_)) => {}
            (_, other) => panic!("{state}: {other:?}"),
        }
        assert_eq!(pace.slept(), 0, "it stops at the first answer");
    }
}

#[test]
fn polling_gives_up_after_ten_minutes_and_after_three_failed_asks() {
    let stub = Stub::new(|call| if call.url.ends_with("/registration-status") { ok(200, &working("example.org")) } else { refused(404, "no route") });
    let cf = client(&stub);
    let registrar = registrar(&cf);
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    journal.begin("example.org", Money::from_units(10), "USD", NOW).unwrap();
    let pace = CountingPace::at(NOW);
    assert!(matches!(registrar.follow("example.org", &journal, &pace), Followed::TimedOut(_)));
    assert_eq!(pace.slept(), 600);
    assert_eq!(stub.to("/registration-status").len(), 121);
    // the intent is not closed by giving up
    assert!(journal.read().unwrap().intents[0].state.open());

    let down = Stub::new(|_| Err("no route".to_string()));
    let cf = client(&down);
    let registrar = self::registrar(&cf);
    let pace = CountingPace::at(NOW);
    assert!(matches!(registrar.follow("example.org", &journal, &pace), Followed::Unreachable(_)));
    assert_eq!(down.calls().len(), 3);
}

#[test]
fn a_restart_finds_a_purchase_that_went_through_and_saves_the_receipt() {
    let stub = Stub::new(|call| if call.url.ends_with("/registration-status") { ok(200, &done("example.org")) } else { refused(404, "no") });
    let cf = client(&stub);
    let registrar = registrar(&cf);
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    journal.begin("example.org", Money::parse("10.46").unwrap(), "USD", NOW - 100).unwrap();
    let looked = registrar.recover(&journal, NOW);
    let Looked::Registered(receipt) = &looked[0].1 else { panic!("{:?}", looked[0].1) };
    assert_eq!((receipt.name.as_str(), receipt.price.to_string().as_str()), ("example.org", "10.46"));
    assert_eq!(journal.read().unwrap().receipts.len(), 1);
    // a second look has nothing open to look at
    assert!(registrar.recover(&journal, NOW + 1).is_empty());
    assert!(stub.calls().iter().all(|c| c.method == Method::Get), "looking sends only GET calls");
}

#[test]
fn the_registration_list_is_asked_when_the_status_does_not_know_the_name() {
    let stub = Stub::new(|call| {
        if call.url.ends_with("/registration-status") {
            refused(404, "not found")
        } else {
            ok(200, &json!({ "domain_name": "example.org", "status": "active", "created_at": "2026-10-27T10:00:00Z", "expires_at": "2027-10-27T10:00:00Z" }))
        }
    });
    let cf = client(&stub);
    let registrar = registrar(&cf);
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    journal.begin("example.org", Money::parse("10.46").unwrap(), "USD", NOW - 100).unwrap();
    let looked = registrar.recover(&journal, NOW);
    assert!(matches!(looked[0].1, Looked::Registered(_)), "{:?}", looked[0].1);
    assert_eq!(journal.read().unwrap().receipts[0].expires_at.as_deref(), Some("2027-10-27T10:00:00Z"));
}

#[test]
fn a_look_that_cannot_ask_leaves_the_intent_as_it_was() {
    let stub = Stub::new(|_| Err("offline".to_string()));
    let cf = client(&stub);
    let registrar = registrar(&cf);
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    journal.begin("example.org", Money::from_units(10), "USD", NOW).unwrap();
    let looked = registrar.recover(&journal, NOW);
    assert!(matches!(looked[0].1, Looked::Unreachable(_)));
    assert_eq!(journal.read().unwrap().intents[0].state, IntentState::Sent);
}

#[test]
fn the_expiry_line_is_yellow_at_sixty_days_red_at_fourteen_and_red_after() {
    let receipt = |expires: &str| Receipt {
        name: "example.org".to_string(),
        price: Money::from_units(10),
        currency: "USD".to_string(),
        years: 1,
        bought_at: NOW,
        created_at: None,
        expires_at: Some(expires.to_string()),
        intent: 1,
    };
    let day = 86_400;
    let expires = "2027-10-27T10:00:00Z";
    let at = unix_from_iso(expires).unwrap();
    assert_eq!(expiry_line(&receipt(expires), at - 61 * day), None);
    assert_eq!(expiry_line(&receipt(expires), at - 60 * day).unwrap().0, Level::Warn);
    assert_eq!(expiry_line(&receipt(expires), at - 15 * day).unwrap().0, Level::Warn);
    assert_eq!(expiry_line(&receipt(expires), at - 14 * day).unwrap().0, Level::Fail);
    let (level, words) = expiry_line(&receipt(expires), at + 3 * day).unwrap();
    assert_eq!((level, words.key.as_str()), (Level::Fail, "azworkspace-reg-expired"));
    assert_eq!(words.get("date"), Some("2027-10-27"));
    let mut unknown = receipt(expires);
    unknown.expires_at = None;
    assert_eq!(expiry_line(&unknown, at), None);
}

#[test]
fn the_caps_of_the_settings_stay_inside_their_range() {
    let (settings, said) = BuySettings { currency: "usd".to_string(), per_purchase: Money::parse("0.10").unwrap(), per_day: Money::from_units(1), premium: false }.clamped();
    assert_eq!(settings.currency, "USD");
    assert_eq!(settings.per_purchase, Money::parse("1.00").unwrap());
    assert!(settings.per_day >= settings.per_purchase);
    assert!(!said.is_empty());
    let (settings, said) = BuySettings { currency: "dollars".to_string(), per_purchase: Money::from_units(999_999), per_day: Money::from_units(1), premium: true }.clamped();
    assert_eq!(settings.currency, "USD");
    assert_eq!(settings.per_purchase, Money::from_units(MAX_CAP_UNITS));
    assert!(said.iter().any(|w| w.key == "azworkspace-reg-cap-currency"));
    let (same, none) = BuySettings::default().clamped();
    assert_eq!(same, BuySettings::default());
    assert!(none.is_empty());
}

#[test]
fn the_journal_file_is_replaced_whole_and_only_the_owner_reads_it() {
    let dir = TempDir::new("registrar-journal");
    let path = dir.path().join("sub").join("buy-journal.json");
    let store = FileJournal::new(&path);
    let journal = Journal::new(&store);
    assert!(journal.read().unwrap().intents.is_empty(), "no file is an empty journal");
    journal.begin("example.org", Money::from_units(10), "USD", NOW).unwrap();
    let again = FileJournal::new(&path);
    assert_eq!(Journal::new(&again).read().unwrap().intents.len(), 1);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("AZX3"), "the header of every record is first");
    assert!(!text.contains(TOKEN));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert!(!path.with_extension("json.new").exists(), "no half-written file is left");
    std::fs::write(&path, b"{").unwrap();
    assert!(Journal::new(&FileJournal::new(&path)).read().is_err(), "a torn file is an error, never an empty journal");
}

#[test]
fn a_registrar_needs_an_account_id_cloudflare_made() {
    let stub = selling_stub();
    let cf = client(&stub);
    for bad in ["", "../x", "a b", &"a".repeat(65)] {
        assert!(Registrar::new(&cf, bad, BuySettings::default()).is_err(), "{bad:?}");
    }
}

#[test]
fn the_accounts_of_the_token_are_listed() {
    let stub = Stub::new(|_| ok(200, &json!([{ "id": ACCOUNT, "name": "Acme" }, { "id": "../bad", "name": "Evil" }])));
    let cf = client(&stub);
    let found = accounts(&cf).unwrap();
    assert_eq!(found, vec![Account { id: ACCOUNT.to_string(), name: "Acme".to_string() }]);
}

/// A side file of an older build (0664) is replaced by one that is made with mode 0600, and the journal comes out 0600.
#[cfg(unix)]
#[test]
fn the_journal_is_0600_when_an_earlier_run_left_a_side_file_of_0664_under_umask_002() {
    use azul_storage::testing::{mode_bits, under_umask_002};

    under_umask_002(
        module_path!(),
        "the_journal_is_0600_when_an_earlier_run_left_a_side_file_of_0664_under_umask_002",
        |base| {
            let path = base.join("registrar").join("journal.json");
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let side = base.join("registrar").join("journal.json.new");
            std::fs::write(&side, b"old").unwrap();
            std::fs::set_permissions(&side, std::os::unix::fs::PermissionsExt::from_mode(0o664)).unwrap();
            FileJournal::new(&path).save(b"[]").unwrap();
            assert_eq!(mode_bits(&path), 0o600, "the journal");
        },
    );
}

/// S653: the journal of a purchase names the account and the price.
#[cfg(unix)]
#[test]
fn the_registrar_journal_is_0600_in_a_folder_of_0700_under_umask_002() {
    use azul_storage::testing::{mode_bits, under_umask_002};

    under_umask_002(
        module_path!(),
        "the_registrar_journal_is_0600_in_a_folder_of_0700_under_umask_002",
        |base| {
            let path = base.join("state").join("registrar").join("journal.json");
            FileJournal::new(&path).save(b"[]").unwrap();
            assert_eq!(mode_bits(&path), 0o600, "the journal");
            assert_eq!(mode_bits(path.parent().unwrap()), 0o700, "its folder");
            assert_eq!(mode_bits(path.parent().unwrap().parent().unwrap()), 0o700, "the folder above it");
        },
    );
}
