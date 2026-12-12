//! The app's registrar code against the Registrar simulator: the 201 and the 202 paths, the
//! polling, every way a purchase can fail, the lost answer that must never be sent again, and the
//! ledger that proves a name was charged once. Nothing here talks to a real registrar: the only
//! thing that "spends" is the simulator's ledger.

use azul_storage::{testing::TempDir, transport::Method};
use azworkspace_core::{
    cloudflare::{Cloudflare, Endpoints},
    limits::Limits,
    registrar::{
        accounts, Buy, BuySettings, Capability, Confirmed, FileJournal, Followed, IntentState, Journal, Looked, MemoryJournal, Money, Order, RegState, Registrar, Verdict,
    },
    stalwart_plan::Secret,
    timing::CountingPace,
};

use crate::{
    cloudflare_account::{CloudflareAccount, Rights},
    faults::{FlakyNet, Lose},
    net::VirtualNet,
    registrar_sim::{Offer, Plan, Terminal},
};

const TOKEN: &str = "cf-test-token-not-real-0123456789abcdef";
const NAME: &str = "example-test.invalid";
const NOW: i64 = 1_796_000_000;

fn world() -> (VirtualNet, CloudflareAccount) {
    let net = VirtualNet::new();
    let account = CloudflareAccount::new();
    account.add_token(TOKEN, Rights::ALL);
    account.registrar.sell(NAME, "10.46");
    account.install(&net);
    (net, account)
}

fn client(net: &dyn azul_storage::transport::Transport) -> Cloudflare<'_> {
    Cloudflare::new(net, Secret::new(TOKEN), Endpoints::production(), Limits::default())
}

fn registrar_for<'a>(cf: &'a Cloudflare<'a>, settings: BuySettings) -> Registrar<'a> {
    let account = accounts(cf).unwrap();
    Registrar::new(cf, &account[0].id, settings).unwrap()
}

fn confirm(registrar: &Registrar<'_>, name: &str) -> Confirmed {
    let quote = registrar.check(&[name.to_string()]).unwrap().remove(0);
    let order = Order::from_quote(&quote, registrar.settings()).unwrap();
    Confirmed::press(&order, &order.shown()).unwrap()
}

fn plan(polls: u32, terminal: Terminal) -> Plan {
    Plan { polls_until_done: polls, terminal, ..Plan::default() }
}

#[test]
fn the_service_may_answer_201_with_the_result_and_the_name_is_charged_once() {
    let (net, account) = world();
    account.registrar.plan(Plan { polls_until_done: 0, ignore_prefer: true, ..Plan::default() });
    let cf = client(&net);
    let registrar = registrar_for(&cf, BuySettings::default());
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    let confirmed = confirm(&registrar, NAME);
    let Buy::Registered(receipt) = registrar.buy(&confirmed, &journal, NOW) else { panic!("expected a receipt") };
    assert_eq!((receipt.name.as_str(), receipt.price.to_string().as_str()), (NAME, "10.46"));
    assert_eq!(receipt.expires_at.as_deref(), Some("2027-12-09T10:00:00Z"));
    assert_eq!(account.registrar.ledger().len(), 1);
    assert_eq!(account.registrar.ledger()[0].amount, "10.46");
    assert_eq!(account.registrar.register_calls(), vec![NAME.to_string()]);
}

#[test]
fn a_202_is_followed_to_the_end_and_charged_when_it_succeeds() {
    let (net, account) = world();
    account.registrar.plan(plan(2, Terminal::Succeeded));
    let cf = client(&net);
    let registrar = registrar_for(&cf, BuySettings::default());
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    let confirmed = confirm(&registrar, NAME);
    assert_eq!(registrar.buy(&confirmed, &journal, NOW), Buy::Waiting(RegState::InProgress));
    assert!(account.registrar.ledger().is_empty(), "nothing is charged before it succeeds");
    let pace = CountingPace::at(NOW);
    let Followed::Registered(receipt) = registrar.follow(NAME, &journal, &pace) else { panic!("expected a receipt") };
    assert_eq!(receipt.name, NAME);
    assert_eq!(pace.slept(), 10, "two polls said in progress, five seconds each");
    assert_eq!(account.registrar.ledger().len(), 1);
    assert_eq!(account.registrar.register_calls().len(), 1);
    assert_eq!(journal.read().unwrap().intents[0].state, IntentState::Done);
}

#[test]
fn a_failed_registration_charges_nothing() {
    let (net, account) = world();
    account.registrar.plan(plan(1, Terminal::Failed { code: "registry_refused".to_string(), message: "The registry said no".to_string() }));
    let cf = client(&net);
    let registrar = registrar_for(&cf, BuySettings::default());
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    let confirmed = confirm(&registrar, NAME);
    assert!(matches!(registrar.buy(&confirmed, &journal, NOW), Buy::Waiting(_)));
    let Followed::Failed(words) = registrar.follow(NAME, &journal, &CountingPace::at(NOW)) else { panic!("expected a failure") };
    assert_eq!((words.key.as_str(), words.get("code"), words.get("message")), ("azworkspace-reg-state-failed", Some("registry_refused"), Some("The registry said no")));
    assert!(account.registrar.ledger().is_empty());
    assert_eq!(journal.read().unwrap().intents[0].state, IntentState::Failed);
}

#[test]
fn action_required_and_blocked_stop_the_polling() {
    for terminal in [Terminal::ActionRequired, Terminal::Blocked] {
        let (net, account) = world();
        account.registrar.plan(plan(1, terminal.clone()));
        let cf = client(&net);
        let registrar = registrar_for(&cf, BuySettings::default());
        let store = MemoryJournal::new();
        let journal = Journal::new(&store);
        let confirmed = confirm(&registrar, NAME);
        assert!(matches!(registrar.buy(&confirmed, &journal, NOW), Buy::Waiting(_)));
        let pace = CountingPace::at(NOW);
        let followed = registrar.follow(NAME, &journal, &pace);
        let expected = if terminal == Terminal::Blocked { RegState::Blocked } else { RegState::ActionRequired };
        assert_eq!(followed, Followed::NeedsYou(expected));
        let polls = net.seen().iter().filter(|s| s.path.ends_with("/registration-status")).count();
        assert_eq!(polls, 2, "one that said in progress, one that said stop");
        assert!(account.registrar.ledger().is_empty());
        // the intent stays open: the user acts at Cloudflare, and a look finds the end
        assert_eq!(journal.read().unwrap().intents[0].state, IntentState::Pending);
    }
}

#[test]
fn an_account_that_cannot_buy_is_told_what_to_mend_and_is_charged_nothing() {
    type Setup = fn(&CloudflareAccount);
    let cases: [(&str, Setup); 4] = [
        ("azworkspace-reg-no-payment", |a| a.registrar.no_payment_method()),
        ("azworkspace-reg-no-contact", |a| a.registrar.no_default_contact()),
        ("azworkspace-reg-no-funds", |a| a.registrar.limit_balance(5)),
        ("azworkspace-reg-no-agreement", |a| a.registrar.agreement_not_accepted()),
    ];
    for (key, setup) in cases {
        let (net, account) = world();
        setup(&account);
        let cf = client(&net);
        let registrar = registrar_for(&cf, BuySettings::default());
        let store = MemoryJournal::new();
        let journal = Journal::new(&store);
        let confirmed = confirm(&registrar, NAME);
        let Buy::Failed(words) = registrar.buy(&confirmed, &journal, NOW) else { panic!("{key}: expected a failure") };
        assert_eq!(words.key, key);
        assert!(account.registrar.ledger().is_empty(), "{key}");
        assert_eq!(account.registrar.register_calls().len(), 1, "{key}: the call is not repeated");
        assert!(journal.read().unwrap().intents.iter().all(|i| !i.state.open()), "{key}: nothing is left open");
    }
}

#[test]
fn a_domain_limit_and_a_rate_limit_are_refusals_that_are_not_repeated() {
    let (net, account) = world();
    account.registrar.limit_domains(0);
    let cf = client(&net);
    let registrar = registrar_for(&cf, BuySettings::default());
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    let Buy::Failed(words) = registrar.buy(&confirm(&registrar, NAME), &journal, NOW) else { panic!("expected a failure") };
    assert_eq!((words.key.as_str(), words.get("code")), ("azworkspace-cf-error", Some("10000")));

    let (net, account) = world();
    account.registrar.reject_next(429, 971, "Too many requests.");
    account.registrar.plan(plan(0, Terminal::Succeeded));
    let cf = client(&net);
    let registrar = registrar_for(&cf, BuySettings::default());
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    let confirmed = confirm(&registrar, NAME);
    let Buy::Failed(words) = registrar.buy(&confirmed, &journal, NOW) else { panic!("expected a failure") };
    assert_eq!(words.key, "azworkspace-cf-rate-limited");
    assert_eq!(account.registrar.register_calls().len(), 1, "no automatic second try");
    // a second press is a new decision of the user, and it works
    assert!(matches!(registrar.buy(&confirmed, &journal, NOW + 60), Buy::Waiting(_) | Buy::Registered(_)));
    assert_eq!(account.registrar.register_calls().len(), 2);
}

#[test]
fn a_price_that_moved_since_the_order_buys_nothing_at_all() {
    let (net, account) = world();
    let cf = client(&net);
    let registrar = registrar_for(&cf, BuySettings::default());
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    let confirmed = confirm(&registrar, NAME);
    account.registrar.reprice(NAME, "12.00");
    let Buy::PriceChanged(quote) = registrar.buy(&confirmed, &journal, NOW) else { panic!("expected a new price") };
    assert_eq!(quote.price.unwrap().registration.to_string(), "12.00");
    assert!(account.registrar.register_calls().is_empty(), "no register call reached the service");
    assert!(account.registrar.ledger().is_empty());
    assert!(journal.read().unwrap().intents.is_empty());
}

#[test]
fn a_name_taken_meanwhile_buys_nothing() {
    let (net, account) = world();
    let cf = client(&net);
    let registrar = registrar_for(&cf, BuySettings::default());
    let store = MemoryJournal::new();
    let confirmed = confirm(&registrar, NAME);
    account.registrar.offer(NAME, Offer::Taken);
    assert_eq!(registrar.buy(&confirmed, &Journal::new(&store), NOW), Buy::NotAvailable(Verdict::Taken));
    assert!(account.registrar.register_calls().is_empty());
}

#[test]
fn an_answer_lost_after_the_service_handled_the_call_is_never_sent_again() {
    let (net, account) = world();
    account.registrar.plan(plan(2, Terminal::Succeeded));
    let flaky = FlakyNet::new(&net);
    flaky.lose(Method::Post, "/registrations", Lose::After, 1);
    let cf = client(&flaky);
    let registrar = registrar_for(&cf, BuySettings::default());
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    let confirmed = confirm(&registrar, NAME);
    let Buy::Unknown(words) = registrar.buy(&confirmed, &journal, NOW) else { panic!("expected unknown") };
    assert_eq!(words.key, "azworkspace-reg-unknown");
    assert_eq!(account.registrar.register_calls().len(), 1, "the service handled it once");
    // the user presses again: refused, nothing is sent
    let Buy::Refused(words) = registrar.buy(&confirmed, &journal, NOW + 30) else { panic!("expected a refusal") };
    assert_eq!(words.key, "azworkspace-reg-pending");
    assert_eq!(account.registrar.register_calls().len(), 1);
    // the app is started again: it looks, and sees the registration under way
    let looked = registrar.recover(&journal, NOW + 60);
    assert_eq!(looked.len(), 1);
    assert_eq!(looked[0].1, Looked::Waiting(RegState::InProgress));
    let Followed::Registered(receipt) = registrar.follow(NAME, &journal, &CountingPace::at(NOW + 60)) else { panic!("expected a receipt") };
    assert_eq!(receipt.name, NAME);
    assert_eq!(account.registrar.register_calls().len(), 1, "one register call in all");
    assert_eq!(account.registrar.ledger().len(), 1, "charged once");
}

#[test]
fn a_server_error_after_the_registration_was_made_is_not_retried_and_a_look_finds_it() {
    let (net, account) = world();
    account.registrar.plan(Plan { polls_until_done: 0, server_error_after_processing: true, ..Plan::default() });
    let cf = client(&net);
    let registrar = registrar_for(&cf, BuySettings::default());
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    let confirmed = confirm(&registrar, NAME);
    assert!(matches!(registrar.buy(&confirmed, &journal, NOW), Buy::Unknown(_)));
    assert_eq!(account.registrar.register_calls().len(), 1);
    let looked = registrar.recover(&journal, NOW + 10);
    let Looked::Registered(receipt) = &looked[0].1 else { panic!("{:?}", looked[0].1) };
    assert_eq!(receipt.name, NAME);
    assert_eq!(account.registrar.ledger().len(), 1);
    assert_eq!(account.registrar.register_calls().len(), 1);
}

#[test]
fn a_call_that_never_arrived_is_unknown_too_and_only_the_user_can_try_again() {
    let (net, account) = world();
    account.registrar.plan(plan(0, Terminal::Succeeded));
    let flaky = FlakyNet::new(&net);
    flaky.lose(Method::Post, "/registrations", Lose::Before, 1);
    let cf = client(&flaky);
    let registrar = registrar_for(&cf, BuySettings::default());
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    let confirmed = confirm(&registrar, NAME);
    assert!(matches!(registrar.buy(&confirmed, &journal, NOW), Buy::Unknown(_)));
    assert!(account.registrar.register_calls().is_empty(), "it never arrived");
    // looking finds nothing and cannot say it never happened
    let looked = registrar.recover(&journal, NOW + 10);
    assert!(matches!(looked[0].1, Looked::DoNotKnow(_)));
    assert_eq!(registrar.buy(&confirmed, &journal, NOW + 20), Buy::Refused(azworkspace_core::words::Words::new("azworkspace-reg-pending").arg("name", NAME)));
    // the user looks at the Cloudflare account, finds nothing, and closes it
    assert_eq!(journal.dismiss(NAME).unwrap(), 1);
    let Buy::Waiting(_) = registrar.buy(&confirmed, &journal, NOW + 30) else { panic!("expected a new purchase") };
    assert_eq!(account.registrar.register_calls().len(), 1);
}

#[test]
fn a_restart_reads_the_journal_from_the_file_and_finishes_the_purchase() {
    let (net, account) = world();
    account.registrar.plan(plan(1, Terminal::Succeeded));
    let dir = TempDir::new("registrar-restart");
    let path = dir.path().join("buy-journal.json");
    {
        let flaky = FlakyNet::new(&net);
        flaky.lose(Method::Post, "/registrations", Lose::After, 1);
        let cf = client(&flaky);
        let registrar = registrar_for(&cf, BuySettings::default());
        let store = FileJournal::new(&path);
        let confirmed = confirm(&registrar, NAME);
        assert!(matches!(registrar.buy(&confirmed, &Journal::new(&store), NOW), Buy::Unknown(_)));
    }
    // the app is gone; a new one starts, with the same file
    let cf = client(&net);
    let registrar = registrar_for(&cf, BuySettings::default());
    let store = FileJournal::new(&path);
    let journal = Journal::new(&store);
    assert_eq!(journal.read().unwrap().intents[0].state, IntentState::Unknown);
    let pace = CountingPace::at(NOW + 100);
    let mut looked = registrar.recover(&journal, NOW + 100);
    assert!(matches!(looked.remove(0).1, Looked::Waiting(_)));
    let Followed::Registered(_) = registrar.follow(NAME, &journal, &pace) else { panic!("expected a receipt") };
    let file = Journal::new(&FileJournal::new(&path)).read().unwrap();
    assert_eq!(file.receipts.len(), 1);
    assert_eq!(account.registrar.register_calls().len(), 1);
    assert_eq!(account.registrar.ledger().len(), 1);
}

#[test]
fn a_premium_name_is_not_sold_until_the_switch_is_on_and_then_only_with_the_acknowledgement() {
    let (net, account) = world();
    account.registrar.sell_premium("rare-test.invalid", "2500.00");
    account.registrar.plan(plan(0, Terminal::Succeeded));
    let cf = client(&net);
    let off = registrar_for(&cf, BuySettings::default());
    let quote = off.check(&["rare-test.invalid".to_string()]).unwrap().remove(0);
    assert_eq!(quote.verdict, Verdict::Premium);
    assert_eq!(Order::from_quote(&quote, off.settings()).unwrap_err().key, "azworkspace-reg-premium-off");
    // the switch on, and a cap that allows it
    let on = BuySettings { premium: true, per_purchase: Money::from_units(3000), per_day: Money::from_units(3000), ..BuySettings::default() };
    let registrar = registrar_for(&cf, on);
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    let confirmed = confirm(&registrar, "rare-test.invalid");
    assert!(confirmed.order().is_premium());
    // the service wants another key than the app sends: refused, nothing charged
    account.registrar.set_premium_key("some_other_key");
    assert!(matches!(registrar.buy(&confirmed, &journal, NOW), Buy::Failed(_)));
    assert!(account.registrar.ledger().is_empty());
    // the service wants the key the app sends
    account.registrar.set_premium_key("premium_fee");
    let Buy::Waiting(_) = registrar.buy(&confirmed, &journal, NOW + 10) else { panic!("expected a purchase") };
    let Followed::Registered(_) = registrar.follow("rare-test.invalid", &journal, &CountingPace::at(NOW)) else { panic!("expected a receipt") };
    assert_eq!(account.registrar.ledger().len(), 1);
}

#[test]
fn a_key_that_may_change_dns_only_has_no_buy_button_and_cannot_buy() {
    let (net, account) = world();
    account.add_token("dns-only-token-not-real-0123456789", Rights::DNS_ONLY);
    let cf = Cloudflare::new(&net, Secret::new("dns-only-token-not-real-0123456789"), Endpoints::production(), Limits::default());
    let found = accounts(&cf).unwrap();
    let registrar = Registrar::new(&cf, &found[0].id, BuySettings::default()).unwrap();
    assert_eq!(registrar.capability().unwrap(), Capability::DnsOnly);
    assert_eq!(registrar.check(&[NAME.to_string()]).unwrap_err().key, "azworkspace-reg-token-denied");
    assert!(account.registrar.register_calls().is_empty());
}

#[test]
fn a_cap_stops_the_purchase_and_nothing_reaches_the_service() {
    let (net, account) = world();
    account.registrar.sell("big-test.invalid", "60.00");
    let cf = client(&net);
    let registrar = registrar_for(&cf, BuySettings::default());
    let store = MemoryJournal::new();
    let confirmed = confirm(&registrar, "big-test.invalid");
    let checks_before = account.registrar.check_calls().len();
    let Buy::Refused(words) = registrar.buy(&confirmed, &Journal::new(&store), NOW) else { panic!("expected a refusal") };
    assert_eq!(words.key, "azworkspace-reg-over-cap");
    assert_eq!(account.registrar.check_calls().len(), checks_before);
    assert!(account.registrar.register_calls().is_empty());
}

#[test]
fn twenty_names_are_one_call_and_every_state_comes_back() {
    let (net, account) = world();
    account.registrar.offer("taken-test.invalid", Offer::Taken);
    account.registrar.offer("uk-test.invalid", Offer::NotViaApi);
    account.registrar.offer("no-test.invalid", Offer::NotAllowed);
    account.registrar.sell_premium("rare-test.invalid", "999.00");
    let cf = client(&net);
    let registrar = registrar_for(&cf, BuySettings::default());
    let mut names: Vec<String> = vec![NAME.into(), "taken-test.invalid".into(), "uk-test.invalid".into(), "no-test.invalid".into(), "rare-test.invalid".into()];
    for n in 0..15 {
        names.push(format!("filler{n}-test.invalid"));
    }
    assert_eq!(names.len(), 20);
    let quotes = registrar.check(&names).unwrap();
    assert_eq!(quotes.len(), 20);
    let verdicts: Vec<&Verdict> = quotes.iter().take(5).map(|q| &q.verdict).collect();
    assert_eq!(verdicts, vec![&Verdict::CanBuy, &Verdict::Taken, &Verdict::NotViaApi, &Verdict::NotAllowed, &Verdict::Premium]);
    assert_eq!(account.registrar.check_calls().len(), 1, "one call for twenty names");
    assert!(registrar.check(&(0..21).map(|n| format!("n{n}-test.invalid")).collect::<Vec<_>>()).is_err());
    assert_eq!(account.registrar.check_calls().len(), 1, "twenty-one names are refused before they are sent");
}

#[test]
fn the_token_is_in_no_address_and_in_no_words_of_a_failed_purchase() {
    let (net, account) = world();
    account.registrar.no_payment_method();
    let cf = client(&net);
    let registrar = registrar_for(&cf, BuySettings::default());
    let store = MemoryJournal::new();
    let journal = Journal::new(&store);
    let Buy::Failed(words) = registrar.buy(&confirm(&registrar, NAME), &journal, NOW) else { panic!("expected a failure") };
    assert!(!words.to_string().contains(TOKEN));
    assert!(net.seen().iter().all(|s| !s.path.contains(TOKEN)));
    let bytes = serde_json::to_string(&journal.read().unwrap()).unwrap();
    assert!(!bytes.contains(TOKEN), "the journal holds no secret");
}
