use std::sync::Arc;

use azul_storage::keyring::{KeyringError, KeyringStore};
use azworkspace_core::{
    admin_model::Workspace,
    limits::Limits,
    registrar::{RegState, Verdict},
};

use super::*;
use crate::{
    ws::{Services, Ws},
    ws_buy_fakes::{BuyWorld, NAME_EPIK, NAME_FREE, NAME_TAKEN, SAMPLE_BUY_TOKEN, SAMPLE_DNS_ONLY_TOKEN, SAMPLE_EPIK_KEY},
    ws_e2e_buy::{confirmation, shown_of, start, world_of},
    ws_vm_fakes::Lose,
};

fn window(name: &str) -> Ws {
    let mut ws = Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None);
    start(&mut ws, name);
    ws
}

fn env_of(ws: &Ws) -> Env {
    Env { http: ws.services.http.clone(), buy: ws.services.buy.clone(), keyring: ws.services.keyring.clone(), dir: ws.dir.clone(), settings: BuySettings::default(), session: None }
}

fn limits() -> Limits {
    Limits::default()
}

fn world(ws: &Ws) -> BuyWorld {
    world_of(ws).expect("a sample run has its simulators")
}

/// A key store that takes nothing.
struct Refusing;

impl KeyringStore for Refusing {
    fn get(&self, _key: &str) -> Result<Option<String>, KeyringError> {
        Ok(None)
    }

    fn set(&self, _key: &str, _secret: &str) -> Result<(), KeyringError> {
        Err(KeyringError::Denied)
    }

    fn delete(&self, _key: &str) -> Result<(), KeyringError> {
        Ok(())
    }
}

/// The order and what the screen shows for `name` at the Cloudflare simulator, and the job that buys.
fn place_job(ws: &Ws) -> Job {
    let (seller, order) = ws.buy.confirm.clone().expect("a confirmation");
    let shown = shown_of(ws).expect("what the sheet shows");
    Job::Place { env: env_of(ws), seller, order: Box::new(order), shown }
}

fn placed(answer: Answer) -> Buy {
    match answer {
        Answer::Placed { buy, .. } => *buy,
        other => panic!("not a purchase: {other:?}"),
    }
}

#[test]
fn a_key_that_may_buy_is_proven_first_and_then_kept_in_the_key_store() {
    let ws = window("jobs-key");
    let Answer::Key { seller, result, keep } = run(Job::Key { env: env_of(&ws), seller: Seller::Cloudflare, key: Secret::new(SAMPLE_BUY_TOKEN) }, &limits()) else {
        panic!("an answer about the key")
    };
    assert_eq!(seller, Seller::Cloudflare);
    assert_eq!(result, Ok(KeyState::Kept));
    assert_eq!(keep, Keep::Kept);
    assert_eq!(ws.services.keyring.get(CLOUDFLARE_ENTRY), Ok(Some(SAMPLE_BUY_TOKEN.to_string())));
}

#[test]
fn a_key_that_can_only_change_dns_is_told_so_and_is_not_kept() {
    let ws = window("jobs-dns-only");
    let Answer::Key { result, keep, .. } = run(Job::Key { env: env_of(&ws), seller: Seller::Cloudflare, key: Secret::new(SAMPLE_DNS_ONLY_TOKEN) }, &limits()) else {
        panic!("an answer about the key")
    };
    assert_eq!(result, Ok(KeyState::DnsOnly));
    assert_eq!(keep, Keep::Nothing);
    assert_eq!(ws.services.keyring.get(CLOUDFLARE_ENTRY), Ok(None));
}

#[test]
fn a_key_the_seller_does_not_know_is_refused_and_not_kept() {
    let ws = window("jobs-bad-key");
    for seller in SELLERS {
        let Answer::Key { result, keep, .. } = run(Job::Key { env: env_of(&ws), seller, key: Secret::new("not-a-key-0000") }, &limits()) else {
            panic!("an answer about the key")
        };
        assert!(result.is_err(), "{seller:?}");
        assert_eq!(keep, Keep::Nothing, "{seller:?}");
    }
    assert_eq!(ws.services.keyring.get(CLOUDFLARE_ENTRY), Ok(None));
}

#[test]
fn the_key_of_epik_is_kept_in_the_entry_the_dns_writer_of_epik_uses() {
    let ws = window("jobs-epik-key");
    let Answer::Key { result, keep, .. } = run(Job::Key { env: env_of(&ws), seller: Seller::Epik, key: Secret::new(SAMPLE_EPIK_KEY) }, &limits()) else {
        panic!("an answer about the key")
    };
    assert_eq!(result, Ok(KeyState::Kept));
    assert_eq!(keep, Keep::Kept);
    assert!(SavedKey::load(ProviderId::Epik, ws.services.keyring.as_ref()).ok().flatten().is_some());
}

#[test]
fn a_key_store_that_refuses_leaves_the_key_in_memory_for_this_run_and_says_so() {
    let ws = window("jobs-refusing");
    let mut env = env_of(&ws);
    env.keyring = Arc::new(Refusing);
    let Answer::Key { result, keep, .. } = run(Job::Key { env, seller: Seller::Cloudflare, key: Secret::new(SAMPLE_BUY_TOKEN) }, &limits()) else {
        panic!("an answer about the key")
    };
    assert_eq!(result, Ok(KeyState::Kept));
    match keep {
        Keep::NotKept(words, held) => {
            assert_eq!(words.key, "azworkspace-buy-keyring");
            assert_eq!(held.expose(), SAMPLE_BUY_TOKEN);
        }
        other => panic!("the key store refused: {other:?}"),
    }
}

#[test]
fn the_keys_job_only_looks_in_the_key_store() {
    let ws = window("jobs-keys");
    let Answer::Keys { found } = run(Job::Keys { env: env_of(&ws) }, &limits()) else { panic!("an answer about the keys") };
    assert_eq!(found[0], Ok(false));
    assert_eq!(found[1], Ok(false));
    assert_eq!(ws.services.keyring.get(CLOUDFLARE_ENTRY), Ok(None));
    let mut held = env_of(&ws);
    held.session = Some((Seller::Epik, Secret::new(SAMPLE_EPIK_KEY)));
    let Answer::Keys { found } = run(Job::Keys { env: held }, &limits()) else { panic!("an answer about the keys") };
    assert_eq!(found[0], Ok(false));
    assert_eq!(found[1], Ok(true));
}

#[test]
fn forgetting_a_key_takes_it_out_of_the_key_store() {
    let ws = window("jobs-forget");
    ws.services.keyring.set(CLOUDFLARE_ENTRY, SAMPLE_BUY_TOKEN).expect("the key store takes it");
    let Answer::Forgotten { seller, result } = run(Job::Forget { env: env_of(&ws), seller: Seller::Cloudflare }, &limits()) else { panic!("an answer about the key") };
    assert_eq!((seller, result), (Seller::Cloudflare, Ok(())));
    assert_eq!(ws.services.keyring.get(CLOUDFLARE_ENTRY), Ok(None));
}

#[test]
fn a_price_cannot_be_asked_without_a_key() {
    let ws = window("jobs-no-key");
    for seller in SELLERS {
        let Answer::Checked { result, .. } = run(Job::Check { env: env_of(&ws), seller, name: NAME_FREE.to_string() }, &limits()) else { panic!("an answer about the price") };
        assert_eq!(result.expect_err("no key").key, "azworkspace-buy-no-key", "{seller:?}");
    }
    assert_eq!(world(&ws).account().registrar.check_calls().len(), 0, "nothing was asked at the seller without a key");
}

#[test]
fn the_price_job_asks_the_seller_and_buys_nothing() {
    let ws = window("jobs-check");
    ws.services.keyring.set(CLOUDFLARE_ENTRY, SAMPLE_BUY_TOKEN).expect("the key store takes it");
    let Answer::Checked { seller, name, result } = run(Job::Check { env: env_of(&ws), seller: Seller::Cloudflare, name: NAME_FREE.to_string() }, &limits()) else {
        panic!("an answer about the price")
    };
    assert_eq!((seller, name.as_str()), (Seller::Cloudflare, NAME_FREE));
    let quote = result.expect("a quote");
    assert_eq!(quote.verdict, Verdict::CanBuy);
    assert_eq!(quote.price.map(|price| price.registration.to_string()), Some("10.46".to_string()));
    let taken = run(Job::Check { env: env_of(&ws), seller: Seller::Cloudflare, name: NAME_TAKEN.to_string() }, &limits());
    assert!(matches!(taken, Answer::Checked { result: Ok(Quote { verdict: Verdict::Taken, .. }), .. }), "{taken:?}");
    assert_eq!(world(&ws).account().registrar.register_calls().len(), 0);
}

#[test]
fn the_purchase_job_buys_once_writes_the_intent_and_answers_with_the_books() {
    let mut ws = window("jobs-place");
    confirmation(&mut ws, Seller::Cloudflare, NAME_FREE);
    let answer = run(place_job(&ws), &limits());
    let Answer::Placed { seller, name, books, .. } = &answer else { panic!("a purchase answer: {answer:?}") };
    assert_eq!((*seller, name.as_str()), (Seller::Cloudflare, NAME_FREE));
    let books = books.as_ref().expect("the journal was read after the call");
    assert_eq!(books.intents.len(), 1);
    assert_eq!(books.intents[0].name, NAME_FREE);
    assert_eq!(world(&ws).account().registrar.register_calls(), vec![NAME_FREE.to_string()]);
    // the same order again is refused by the journal, and nothing is sent
    let again = placed(run(place_job(&ws), &limits()));
    assert!(matches!(&again, Buy::Refused(words) if words.key == "azworkspace-reg-pending"), "{again:?}");
    assert_eq!(world(&ws).account().registrar.register_calls().len(), 1);
}

#[test]
fn what_the_sheet_showed_is_checked_again_in_the_worker_before_anything_is_sent() {
    let mut ws = window("jobs-shown");
    confirmation(&mut ws, Seller::Cloudflare, NAME_FREE);
    let (seller, order) = ws.buy.confirm.clone().expect("a confirmation");
    let mut shown = shown_of(&ws).expect("what the sheet shows");
    shown.years += 1;
    let bought = placed(run(Job::Place { env: env_of(&ws), seller, order: Box::new(order), shown }, &limits()));
    assert!(matches!(&bought, Buy::Refused(words) if words.key == "azworkspace-reg-confirm-mismatch"), "{bought:?}");
    assert_eq!(world(&ws).account().registrar.register_calls().len(), 0);
    let file = Journal::new(ws.services.buy.journal_in(&ws.dir, Seller::Cloudflare).as_ref()).read().expect("the journal");
    assert!(file.intents.is_empty(), "no intent for a purchase that was refused before the call");
}

#[test]
fn a_price_that_changed_stops_the_job_before_the_register_call_and_keeps_no_intent() {
    let mut ws = window("jobs-reprice");
    confirmation(&mut ws, Seller::Cloudflare, NAME_FREE);
    world(&ws).account().registrar.reprice(NAME_FREE, "12.99");
    let bought = placed(run(place_job(&ws), &limits()));
    match &bought {
        Buy::PriceChanged(fresh) => assert_eq!(fresh.price.as_ref().map(|price| price.registration.to_string()), Some("12.99".to_string())),
        other => panic!("the price changed: {other:?}"),
    }
    assert_eq!(world(&ws).account().registrar.register_calls().len(), 0);
    assert_eq!(world(&ws).account().registrar.ledger().len(), 0);
}

#[test]
fn a_call_that_never_left_is_written_down_before_and_stays_unknown_and_is_not_sent_again() {
    let mut ws = window("jobs-lost-before");
    confirmation(&mut ws, Seller::Cloudflare, NAME_FREE);
    world(&ws).lose_next_purchase(Lose::Before);
    let bought = placed(run(place_job(&ws), &limits()));
    assert!(matches!(&bought, Buy::Unknown(_)), "{bought:?}");
    let file = Journal::new(ws.services.buy.journal_in(&ws.dir, Seller::Cloudflare).as_ref()).read().expect("the journal");
    assert_eq!(file.intents.len(), 1);
    assert_eq!(file.intents[0].state, IntentState::Unknown);
    // the look is by name and sends a GET
    let Answer::Loaded { looked, .. } = run(Job::Look { env: env_of(&ws) }, &limits()) else { panic!("the books") };
    assert_eq!(looked.len(), 1);
    assert!(matches!(looked[0].2, Looked::DoNotKnow(_)), "{:?}", looked[0].2);
    assert_eq!(world(&ws).account().registrar.register_calls().len(), 0);
}

#[test]
fn an_answer_that_was_lost_after_the_call_is_found_by_the_look_and_not_bought_again() {
    let mut ws = window("jobs-lost-after");
    confirmation(&mut ws, Seller::Cloudflare, NAME_FREE);
    world(&ws).lose_next_purchase(Lose::After);
    let bought = placed(run(place_job(&ws), &limits()));
    assert!(matches!(&bought, Buy::Unknown(_)), "{bought:?}");
    assert_eq!(world(&ws).account().registrar.register_calls().len(), 1);
    let Answer::Loaded { looked, .. } = run(Job::Look { env: env_of(&ws) }, &limits()) else { panic!("the books") };
    assert_eq!(looked.len(), 1);
    assert!(matches!(looked[0].2, Looked::Waiting(RegState::InProgress)), "{:?}", looked[0].2);
    assert_eq!(world(&ws).account().registrar.register_calls().len(), 1, "looking sends no second purchase");
}

#[test]
fn one_look_at_a_purchase_that_waits_sends_a_get_and_never_a_purchase() {
    let mut ws = window("jobs-poll");
    confirmation(&mut ws, Seller::Cloudflare, NAME_FREE);
    assert!(matches!(placed(run(place_job(&ws), &limits())), Buy::Waiting(_)));
    let mut ended = None;
    for _ in 0..5 {
        let Answer::Polled { result, .. } = run(Job::Poll { env: env_of(&ws), seller: Seller::Cloudflare, name: NAME_FREE.to_string() }, &limits()) else { panic!("a look") };
        match result {
            Ok(Some(Followed::Registered(receipt))) => {
                ended = Some(receipt);
                break;
            }
            Ok(None) => {}
            other => panic!("the registration goes on or ends: {other:?}"),
        }
    }
    assert_eq!(ended.map(|receipt| receipt.name), Some(NAME_FREE.to_string()));
    assert_eq!(world(&ws).account().registrar.register_calls().len(), 1);
    assert_eq!(world(&ws).account().registrar.ledger().len(), 1);
}

#[test]
fn a_purchase_at_epik_is_sent_once_and_the_balance_is_read_first() {
    let mut ws = window("jobs-epik");
    confirmation(&mut ws, Seller::Epik, NAME_EPIK);
    let bought = placed(run(place_job(&ws), &limits()));
    assert!(matches!(&bought, Buy::Waiting(_) | Buy::Registered(_)), "{bought:?}");
    assert_eq!(world(&ws).epik().epik_create_calls().len(), 1);
    let again = placed(run(place_job(&ws), &limits()));
    assert!(matches!(&again, Buy::Refused(_)), "{again:?}");
    assert_eq!(world(&ws).epik().epik_create_calls().len(), 1);
}

#[test]
fn only_a_purchase_the_seller_does_not_know_is_closed() {
    let mut ws = window("jobs-dismiss");
    confirmation(&mut ws, Seller::Cloudflare, NAME_FREE);
    assert!(matches!(placed(run(place_job(&ws), &limits())), Buy::Waiting(_)));
    let Answer::Dismissed { result, .. } = run(Job::Dismiss { env: env_of(&ws), seller: Seller::Cloudflare, name: NAME_FREE.to_string() }, &limits()) else { panic!("an answer") };
    assert_eq!(result, Ok(0), "the seller works on it: it stays open");
    let file = Journal::new(ws.services.buy.journal_in(&ws.dir, Seller::Cloudflare).as_ref()).read().expect("the journal");
    assert!(file.intents.iter().all(|intent| intent.state.open()));
}

#[test]
fn the_expiry_job_reads_only_what_the_registry_says_and_skips_what_it_does_not_know() {
    let ws = window("jobs-expiry");
    world(&ws).expire_in("my-pages.net", 30);
    let names = vec!["my-pages.net".to_string(), "unknown-name.org".to_string()];
    let Answer::Expiry { found } = run(Job::Expiry { env: env_of(&ws), names }, &limits()) else { panic!("an answer about the expiry") };
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "my-pages.net");
    assert!(found[0].expires.starts_with("20"), "{}", found[0].expires);
    assert_eq!(found[0].seller.as_deref(), Some("NameCheap, Inc."));
}

#[test]
fn the_look_with_no_journal_entry_has_nothing_to_look_at_and_calls_nobody() {
    let ws = window("jobs-load-empty");
    let Answer::Loaded { books, looked, .. } = run(Job::Load { env: env_of(&ws) }, &limits()) else { panic!("the books") };
    assert!(looked.is_empty());
    assert!(books.iter().all(|read| read.as_ref().is_ok_and(|books| books.intents.is_empty() && books.receipts.is_empty())));
    assert_eq!(world(&ws).account().registrar.check_calls().len(), 0);
}

#[test]
fn the_limits_are_written_to_the_place_of_the_run_and_read_again_by_the_next_load() {
    let ws = window("jobs-limits");
    let Answer::Loaded { limits: first, .. } = run(Job::Load { env: env_of(&ws) }, &limits()) else { panic!("the books") };
    assert_eq!(first, Ok(None), "nothing was saved yet");
    let wanted = BuySettings { per_purchase: azworkspace_core::registrar::Money::from_units(80), per_day: azworkspace_core::registrar::Money::from_units(150), ..BuySettings::default() };
    let Answer::Limits { result, .. } = run(Job::Limits { env: env_of(&ws), settings: wanted.clone(), said: None }, &limits()) else { panic!("an answer about the limits") };
    assert_eq!(result, Ok(()));
    let Answer::Loaded { limits: again, .. } = run(Job::Load { env: env_of(&ws) }, &limits()) else { panic!("the books") };
    assert_eq!(again, Ok(Some(wanted)));
}

#[test]
fn limits_that_were_saved_with_the_premium_switch_on_come_back_with_it_off_and_cut_into_range() {
    let ws = window("jobs-limits-hand");
    let by_hand = BuySettings { premium: true, per_purchase: azworkspace_core::registrar::Money::from_units(9000), ..BuySettings::default() };
    ws.services.buy.limits_in(&ws.dir).save(&serde_json::to_vec(&by_hand).expect("json")).expect("the place takes it");
    let Answer::Loaded { limits: read, .. } = run(Job::Load { env: env_of(&ws) }, &limits()) else { panic!("the books") };
    let read = read.expect("readable").expect("saved");
    assert!(!read.premium);
    assert_eq!(read.per_purchase.to_string(), "5000.00");
}

#[test]
fn a_limits_file_that_is_no_json_is_told_so_and_the_standard_limits_stay() {
    let ws = window("jobs-limits-garbage");
    ws.services.buy.limits_in(&ws.dir).save(b"not json at all").expect("the place takes it");
    let Answer::Loaded { limits: read, .. } = run(Job::Load { env: env_of(&ws) }, &limits()) else { panic!("the books") };
    assert_eq!(read.expect_err("unreadable").key, "azworkspace-buy-limits-unreadable");
}
