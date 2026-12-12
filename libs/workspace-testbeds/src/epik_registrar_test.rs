//! The app's Epik registrar against the Epik simulator: what the check says, what a purchase
//! asks first, the one call, the queue, every way it can fail, and the ledger that proves a name
//! was charged once. Nothing here talks to a real registrar: the only thing that "spends" is the
//! simulator's ledger.

use super::*;

use azul_storage::transport::Transport;
use azworkspace_core::{
    limits::Limits,
    providers::SavedKey,
    registrar::{Buy, BuySettings, Confirmed, Followed, IntentState, Journal, Looked, MemoryJournal, Money, Order, RegState, Verdict},
    registrar_epik::{registrar as epik_registrar, EpikRegistrar, EPIK_CURRENCY},
    timing::CountingPace,
};

use crate::faults::{FlakyNet, Lose};

const KEY: &str = "e1p2-k3a4-b5c6-d7e8";
const NAME: &str = "mailhost-test.invalid";
const NOW: i64 = 1_796_000_000;

struct World {
    net: VirtualNet,
    sim: Arc<ProviderSim>,
    pace: CountingPace,
    key: SavedKey,
}

fn offer(domain: &str, cents: i64) -> EpikOffer {
    EpikOffer { domain: domain.to_string(), available: true, reason: String::new(), premium: false, price_cents: cents, renewal_cents: cents + 300 }
}

fn world() -> World {
    let sim = ProviderSim::new(ProviderId::Epik, &[("api_key", KEY)]);
    let net = VirtualNet::new();
    sim.mount(&net);
    sim.epik_balance("20.00");
    sim.epik_offer(offer(NAME, 1299));
    World { net, sim, pace: CountingPace::at(NOW), key: SavedKey::new(ProviderId::Epik, &[("api_key", KEY)]).unwrap() }
}

fn registrar_on<'a>(w: &'a World, transport: &'a dyn Transport, settings: BuySettings) -> EpikRegistrar<'a> {
    epik_registrar(&w.key, &w.sim.site(), transport, &w.pace, Limits::default(), settings).unwrap()
}

fn confirm(registrar: &EpikRegistrar<'_>, name: &str) -> Confirmed {
    let quote = registrar.check(&[name.to_string()]).unwrap().remove(0);
    let order = Order::from_quote(&quote, registrar.settings()).unwrap();
    Confirmed::press(&order, &order.shown()).unwrap()
}

#[test]
fn a_check_says_what_each_name_is_and_what_it_costs() {
    let w = world();
    w.sim.epik_offer(EpikOffer { available: false, reason: "in use".to_string(), ..offer("taken-name.invalid", 1299) });
    w.sim.epik_offer(EpikOffer { premium: true, ..offer("premium-name.invalid", 250_000) });
    let registrar = registrar_on(&w, &w.net, BuySettings::default());
    let names: Vec<String> = [NAME, "taken-name.invalid", "premium-name.invalid", "nobody-sells.invalid"].iter().map(|n| (*n).to_string()).collect();
    let quotes = registrar.check(&names).unwrap();
    assert_eq!(quotes.iter().map(|q| q.verdict.clone()).collect::<Vec<_>>(), vec![Verdict::CanBuy, Verdict::Taken, Verdict::Premium, Verdict::NotSupported]);
    let price = quotes[0].price.as_ref().unwrap();
    assert_eq!((price.registration.to_string().as_str(), price.currency.as_str(), price.renewal.map(|r| r.to_string())), ("12.99", EPIK_CURRENCY, Some("15.99".to_string())));
    assert!(w.sim.epik_create_calls().is_empty() && w.sim.epik_ledger().is_empty(), "looking buys nothing");
}

#[test]
fn a_purchase_is_charged_once_and_the_name_is_then_the_users() {
    let w = world();
    let registrar = registrar_on(&w, &w.net, BuySettings::default());
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    let confirmed = confirm(&registrar, NAME);
    let Buy::Registered(receipt) = registrar.buy(&confirmed, &journal, NOW) else { panic!("expected a receipt") };
    assert_eq!((receipt.name.as_str(), receipt.price.to_string().as_str(), receipt.currency.as_str()), (NAME, "12.99", "USD"));
    assert_eq!(receipt.expires_at.as_deref(), Some("2027-12-09T10:00:00Z"));
    assert_eq!(w.sim.epik_ledger(), vec![(NAME.to_string(), 1299)]);
    assert_eq!(w.sim.epik_balance_cents(), 701);
    assert_eq!(w.sim.epik_create_calls(), vec![NAME.to_string()]);
    assert!(w.sim.owns(NAME));
    let file = journal.read().unwrap();
    assert_eq!((file.intents.len(), file.intents[0].state, file.receipts.len()), (1, IntentState::Done, 1));
    // the same name cannot be bought again
    let Buy::Refused(words) = registrar.buy(&confirmed, &journal, NOW + 5) else { panic!("expected a refusal") };
    assert_eq!(words.key, "azworkspace-reg-already");
    assert_eq!(w.sim.epik_create_calls().len(), 1);
    // the key was in the header only
    assert!(!w.sim.leaked(KEY));
    assert!(w.sim.requests().iter().all(|r| !r.query.to_ascii_uppercase().contains("SIGNATURE")));
}

#[test]
fn a_registration_in_the_queue_is_followed_and_never_bought_twice() {
    let w = world();
    w.sim.epik_queue_polls(3);
    let registrar = registrar_on(&w, &w.net, BuySettings::default());
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    let confirmed = confirm(&registrar, NAME);
    assert_eq!(registrar.buy(&confirmed, &journal, NOW), Buy::Waiting(RegState::InProgress));
    assert_eq!(journal.read().unwrap().intents[0].state, IntentState::Pending);
    let Followed::Registered(receipt) = registrar.follow(NAME, &journal, &w.pace) else { panic!("expected a receipt") };
    assert_eq!(receipt.name, NAME);
    assert!(w.pace.slept() > 0, "it waited between the polls");
    assert_eq!(w.sim.epik_create_calls().len(), 1);
    assert_eq!(w.sim.epik_ledger().len(), 1);
}

#[test]
fn a_balance_that_is_too_low_buys_nothing_and_says_so() {
    let w = world();
    w.sim.epik_balance("5.00");
    let registrar = registrar_on(&w, &w.net, BuySettings::default());
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    let confirmed = confirm(&registrar, NAME);
    let Buy::Refused(words) = registrar.buy(&confirmed, &journal, NOW) else { panic!("expected a refusal") };
    assert_eq!(words.key, "azworkspace-epik-balance-low");
    assert_eq!((words.get("balance"), words.get("price")), (Some("5.00"), Some("12.99")));
    assert!(w.sim.epik_create_calls().is_empty(), "no call was made");
    assert!(journal.read().unwrap().intents.is_empty(), "no intent: nothing was tried");
}

#[test]
fn a_price_that_changed_or_a_name_that_was_taken_since_the_order_buys_nothing() {
    let w = world();
    let registrar = registrar_on(&w, &w.net, BuySettings::default());
    let store = MemoryJournal::new();
    let confirmed = confirm(&registrar, NAME);
    w.sim.epik_offer(offer(NAME, 1599));
    let Buy::PriceChanged(quote) = registrar.buy(&confirmed, &Journal::new(&store), NOW) else { panic!("expected a new price") };
    assert_eq!(quote.price.unwrap().registration.to_string(), "15.99");
    w.sim.epik_offer(EpikOffer { available: false, reason: "in use".to_string(), ..offer(NAME, 1299) });
    assert_eq!(registrar.buy(&confirmed, &Journal::new(&store), NOW), Buy::NotAvailable(Verdict::Taken));
    assert!(w.sim.epik_create_calls().is_empty());
}

#[test]
fn the_caps_stop_an_order_before_any_call() {
    let w = world();
    w.sim.epik_offer(offer("pricey-name.invalid", 6000));
    let settings = BuySettings { per_purchase: Money::from_units(10), ..BuySettings::default() };
    let registrar = registrar_on(&w, &w.net, settings);
    let store = MemoryJournal::new();
    let confirmed = confirm(&registrar, NAME);
    let Buy::Refused(words) = registrar.buy(&confirmed, &Journal::new(&store), NOW) else { panic!("expected a refusal") };
    assert_eq!(words.key, "azworkspace-reg-over-cap");
    assert!(w.sim.epik_create_calls().is_empty());
}

#[test]
fn a_premium_name_is_not_bought_even_when_the_user_allowed_premium_names() {
    let w = world();
    w.sim.epik_offer(EpikOffer { premium: true, ..offer("premium-name.invalid", 2500) });
    let settings = BuySettings { premium: true, ..BuySettings::default() };
    let registrar = registrar_on(&w, &w.net, settings);
    let store = MemoryJournal::new();
    let confirmed = confirm(&registrar, "premium-name.invalid");
    let Buy::Refused(words) = registrar.buy(&confirmed, &Journal::new(&store), NOW) else { panic!("expected a refusal") };
    assert_eq!(words.key, "azworkspace-epik-premium-api");
    assert!(w.sim.epik_create_calls().is_empty());
}

#[test]
fn an_answer_lost_after_epik_handled_the_call_is_never_sent_again() {
    let w = world();
    w.sim.epik_queue_polls(2);
    let flaky = FlakyNet::new(&w.net);
    flaky.lose(Method::Post, "/create", Lose::After, 1);
    let registrar = registrar_on(&w, &flaky, BuySettings::default());
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    let confirmed = confirm(&registrar, NAME);
    let Buy::Unknown(words) = registrar.buy(&confirmed, &journal, NOW) else { panic!("expected unknown") };
    assert_eq!(words.key, "azworkspace-epik-unknown");
    assert_eq!(w.sim.epik_create_calls().len(), 1, "Epik handled it once");
    // the user presses again: refused, nothing is sent
    let Buy::Refused(words) = registrar.buy(&confirmed, &journal, NOW + 30) else { panic!("expected a refusal") };
    assert_eq!(words.key, "azworkspace-epik-pending");
    assert_eq!(w.sim.epik_create_calls().len(), 1);
    // the app is started again: it only looks, and sees the registration under way, then done
    let looked = registrar.recover(&journal, NOW + 60);
    assert_eq!(looked.len(), 1);
    // Epik has no word for "queued": the name is not yet the account's, so the look says "we do not know"
    assert!(matches!(&looked[0].1, Looked::DoNotKnow(words) if words.key == "azworkspace-epik-unknown"), "{:?}", looked[0].1);
    let Followed::Registered(receipt) = registrar.follow(NAME, &journal, &CountingPace::at(NOW + 60)) else { panic!("expected a receipt") };
    assert_eq!(receipt.name, NAME);
    assert_eq!(w.sim.epik_create_calls().len(), 1, "one create call in all");
    assert_eq!(w.sim.epik_ledger().len(), 1, "charged once");
}

#[test]
fn a_server_error_is_not_retried_and_a_look_that_finds_nothing_says_it_does_not_know() {
    let w = world();
    w.sim.fail_writes_after(0);
    let registrar = registrar_on(&w, &w.net, BuySettings::default());
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    let confirmed = confirm(&registrar, NAME);
    assert!(matches!(registrar.buy(&confirmed, &journal, NOW), Buy::Failed(_) | Buy::Unknown(_)));
    assert_eq!(w.sim.epik_create_calls().len(), 1, "not tried again");
    let looked = registrar.recover(&journal, NOW + 10);
    // a 5xx is "we do not know": the intent stays open and only the user can close it
    if let Some((_, found)) = looked.first() {
        assert!(matches!(found, Looked::DoNotKnow(_)), "{found:?}");
    }
    assert!(w.sim.epik_ledger().is_empty());
    assert_eq!(w.sim.epik_create_calls().len(), 1);
}

#[test]
fn a_rate_limit_on_the_create_call_is_not_waited_for_and_not_repeated() {
    let w = world();
    w.sim.epik_limit_next_create(3);
    let registrar = registrar_on(&w, &w.net, BuySettings::default());
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    let confirmed = confirm(&registrar, NAME);
    let Buy::Failed(words) = registrar.buy(&confirmed, &journal, NOW) else { panic!("expected a failure") };
    assert_eq!(words.key, "azworkspace-prov-rate-limited");
    assert_eq!(w.sim.epik_create_calls().len(), 1, "the call was not repeated");
    assert_eq!(w.pace.slept(), 0, "it did not wait and try again");
    assert!(w.sim.epik_ledger().is_empty());
    assert_eq!(journal.read().unwrap().intents[0].state, IntentState::Failed);
}

#[test]
fn a_key_that_is_refused_buys_nothing() {
    let w = world();
    w.sim.deny_key(true);
    let registrar = registrar_on(&w, &w.net, BuySettings::default());
    assert_eq!(registrar.check(&[NAME.to_string()]).unwrap_err().key, "azworkspace-prov-key-denied");
    assert!(w.sim.epik_create_calls().is_empty());
}

#[test]
fn a_bought_name_can_be_written_to_at_once() {
    use azworkspace_core::{dns_writer::{DnsWriter, Wanted}, providers::{connect, ProviderWriter}};
    let w = world();
    let registrar = registrar_on(&w, &w.net, BuySettings::default());
    let store = MemoryJournal::new();
    let confirmed = confirm(&registrar, NAME);
    assert!(matches!(registrar.buy(&confirmed, &Journal::new(&store), NOW), Buy::Registered(_)));
    let api = connect(ProviderId::Epik, &w.key, &w.sim.site(), &w.net, &w.pace, Limits::default()).unwrap();
    let wanted = Wanted::page(NAME, "docs", &["203.0.113.9".to_string()]);
    let report = ProviderWriter { api: &*api, replace_conflicts: false }.write(&wanted).unwrap();
    assert_eq!(report.written.created.len(), wanted.records.len());
}
