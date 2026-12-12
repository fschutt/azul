//! The one-step look of the polling (`poll_once`) of both registrars, for a window that has its own
//! timer: it asks the status once, writes what it means into the journal, never sleeps and never
//! registers. Nothing here talks to a real registrar: the only thing that "spends" is the
//! simulators' ledgers.

use azworkspace_core::{
    cloudflare::{Cloudflare, Endpoints},
    limits::Limits,
    providers::{ProviderId, SavedKey},
    registrar::{accounts, Buy, BuySettings, Confirmed, Followed, IntentState, Journal, MemoryJournal, Order, RegState, Registrar},
    registrar_epik::registrar as epik_registrar,
    stalwart_plan::Secret,
    timing::CountingPace,
};

use crate::{
    cloudflare_account::{CloudflareAccount, Rights},
    net::VirtualNet,
    provider_sims::{EpikOffer, ProviderSim},
    registrar_sim::{Plan, Terminal},
};

const TOKEN: &str = "cf-poll-token-not-real-0123456789abcdef";
const KEY: &str = "e1p2-poll-key-not-real";
const NAME: &str = "poll-test.invalid";
const NOW: i64 = 1_796_000_000;

fn cloudflare_world(plan: Plan) -> (VirtualNet, CloudflareAccount) {
    let net = VirtualNet::new();
    let account = CloudflareAccount::new();
    account.add_token(TOKEN, Rights::ALL);
    account.registrar.sell(NAME, "10.46");
    account.registrar.plan(plan);
    account.install(&net);
    (net, account)
}

fn waiting_plan(polls: u32, terminal: Terminal) -> Plan {
    Plan { polls_until_done: polls, terminal, ..Plan::default() }
}

fn bought_and_waiting(registrar: &Registrar<'_>, journal: &Journal<'_>) {
    let quote = registrar.check(&[NAME.to_string()]).unwrap().remove(0);
    let order = Order::from_quote(&quote, registrar.settings()).unwrap();
    let confirmed = Confirmed::press(&order, &order.shown()).unwrap();
    assert_eq!(registrar.buy(&confirmed, journal, NOW), Buy::Waiting(RegState::InProgress));
}

#[test]
fn cloudflare_poll_once_says_nothing_while_it_works_and_the_receipt_when_it_is_done() {
    let (net, account) = cloudflare_world(waiting_plan(2, Terminal::Succeeded));
    let cf = Cloudflare::new(&net, Secret::new(TOKEN), Endpoints::production(), Limits::default());
    let id = accounts(&cf).unwrap().remove(0).id;
    let registrar = Registrar::new(&cf, &id, BuySettings::default()).unwrap();
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    bought_and_waiting(&registrar, &journal);
    assert_eq!(registrar.poll_once(NAME, &journal, NOW + 5), Ok(None));
    assert_eq!(registrar.poll_once(NAME, &journal, NOW + 10), Ok(None));
    assert_eq!(journal.read().unwrap().intents[0].state, IntentState::Pending);
    assert!(account.registrar.ledger().is_empty(), "nothing is charged before it succeeds");
    let Ok(Some(Followed::Registered(receipt))) = registrar.poll_once(NAME, &journal, NOW + 15) else { panic!("expected a receipt") };
    assert_eq!(receipt.name, NAME);
    assert_eq!(journal.read().unwrap().intents[0].state, IntentState::Done);
    assert_eq!(account.registrar.ledger().len(), 1);
    assert_eq!(account.registrar.register_calls().len(), 1, "the polling never registers");
}

#[test]
fn cloudflare_poll_once_stops_at_a_failure_and_at_a_state_that_needs_the_user() {
    let failed = Terminal::Failed { code: "registry_refused".to_string(), message: "The registry said no".to_string() };
    for (terminal, check) in [
        (failed, "failed"),
        (Terminal::ActionRequired, "action"),
        (Terminal::Blocked, "blocked"),
    ] {
        let (net, account) = cloudflare_world(waiting_plan(1, terminal));
        let cf = Cloudflare::new(&net, Secret::new(TOKEN), Endpoints::production(), Limits::default());
        let id = accounts(&cf).unwrap().remove(0).id;
        let registrar = Registrar::new(&cf, &id, BuySettings::default()).unwrap();
        let store = MemoryJournal::new();
        let journal = Journal::new(&store);
        bought_and_waiting(&registrar, &journal);
        assert_eq!(registrar.poll_once(NAME, &journal, NOW + 5), Ok(None), "{check}");
        let found = registrar.poll_once(NAME, &journal, NOW + 10).unwrap();
        match (check, found) {
            ("failed", Some(Followed::Failed(words))) => {
                assert_eq!(words.key, "azworkspace-reg-state-failed");
                assert_eq!(journal.read().unwrap().intents[0].state, IntentState::Failed);
            }
            ("action", Some(Followed::NeedsYou(RegState::ActionRequired))) | ("blocked", Some(Followed::NeedsYou(RegState::Blocked))) => {
                assert_eq!(journal.read().unwrap().intents[0].state, IntentState::Pending, "{check}: the intent stays open");
            }
            (check, other) => panic!("{check}: {other:?}"),
        }
        assert!(account.registrar.ledger().is_empty(), "{check}: nothing was charged");
        assert_eq!(account.registrar.register_calls().len(), 1, "{check}");
    }
}

#[test]
fn cloudflare_poll_once_that_cannot_ask_is_an_error_and_leaves_the_journal_as_it_was() {
    let (net, _account) = cloudflare_world(waiting_plan(2, Terminal::Succeeded));
    let cf = Cloudflare::new(&net, Secret::new(TOKEN), Endpoints::production(), Limits::default());
    let id = accounts(&cf).unwrap().remove(0).id;
    let registrar = Registrar::new(&cf, &id, BuySettings::default()).unwrap();
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    bought_and_waiting(&registrar, &journal);
    let saves = store.saves();
    net.break_host("api.cloudflare.com", "down");
    assert!(registrar.poll_once(NAME, &journal, NOW + 5).is_err());
    assert_eq!(store.saves(), saves, "nothing was written");
    assert_eq!(journal.read().unwrap().intents[0].state, IntentState::Pending);
}

#[test]
fn epik_poll_once_follows_the_queue_to_the_receipt_and_never_buys_again() {
    let sim = ProviderSim::new(ProviderId::Epik, &[("api_key", KEY)]);
    let net = VirtualNet::new();
    sim.mount(&net);
    sim.epik_balance("20.00");
    sim.epik_offer(EpikOffer { domain: NAME.to_string(), available: true, reason: String::new(), premium: false, price_cents: 1299, renewal_cents: 1599 });
    sim.epik_queue_polls(2);
    let saved = SavedKey::new(ProviderId::Epik, &[("api_key", KEY)]).unwrap();
    let pace = CountingPace::at(NOW);
    let registrar = epik_registrar(&saved, &sim.site(), &net, &pace, Limits::default(), BuySettings::default()).unwrap();
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    let quote = registrar.check(&[NAME.to_string()]).unwrap().remove(0);
    let order = Order::from_quote(&quote, registrar.settings()).unwrap();
    let confirmed = Confirmed::press(&order, &order.shown()).unwrap();
    assert_eq!(registrar.buy(&confirmed, &journal, NOW), Buy::Waiting(RegState::InProgress));
    let mut rounds = 0;
    let receipt = loop {
        rounds += 1;
        assert!(rounds < 10, "the queue ends");
        match registrar.poll_once(NAME, &journal, NOW + 5 * rounds) {
            Ok(Some(Followed::Registered(receipt))) => break receipt,
            Ok(None) => {}
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(receipt.name, NAME);
    assert_eq!(journal.read().unwrap().intents[0].state, IntentState::Done);
    assert_eq!(sim.epik_create_calls().len(), 1, "the polling never buys");
    assert_eq!(sim.epik_ledger().len(), 1, "charged once");
    assert_eq!(pace.slept(), 0, "it never slept");
}
