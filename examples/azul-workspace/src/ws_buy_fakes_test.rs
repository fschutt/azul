//! The stand-ins of "Get a domain": the simulators answer only the calls of the two registrars and the
//! registry names a scene taught, the journals of a sample run are in memory, and no call leaves the
//! computer.

use std::time::Duration;

use azul_storage::transport::{CallLimits, ExpectedBody, RequestTimeout};
use azworkspace_core::registrar::Journal;

use super::*;

fn call(method: Method, url: &str) -> HttpCall {
    HttpCall {
        method,
        url: url.to_string(),
        headers: Vec::new(),
        body: Vec::new(),
        content_type: String::new(),
        limits: CallLimits { timeout: RequestTimeout::Overall(Duration::from_secs(10)), answer: ExpectedBody::Json { max: 65_536 } },
    }
}

#[test]
fn the_world_answers_no_call_that_is_not_its_own() {
    let world = BuyWorld::new();
    for url in ["https://example.com/", "https://api.github.com/repos/x/y/releases/latest", "https://rdap.org/domain/never-taught.com", "https://api.cloudflare.com/client/v4/zones"] {
        assert!(world.answer(&call(Method::Get, url)).is_none(), "{url}");
    }
}

#[test]
fn the_world_answers_the_registry_only_for_the_names_a_scene_taught_it() {
    let world = BuyWorld::new();
    let url = "https://rdap.org/domain/my-pages.net";
    assert!(world.answer(&call(Method::Get, url)).is_none());
    world.expire_in("my-pages.net", 10);
    let reply = world.answer(&call(Method::Get, url)).expect("taught").expect("an answer");
    assert_eq!(reply.status, 200);
    let text = String::from_utf8(reply.body).expect("text");
    assert!(text.contains("\"ldhName\":\"my-pages.net\""), "{text}");
    assert!(text.contains("expiration"), "{text}");
    // taught again: the new day replaces the old one
    world.expire_in("my-pages.net", -3);
    let reply = world.answer(&call(Method::Get, url)).expect("taught").expect("an answer");
    assert_eq!(reply.status, 200);
}

/// The call that registers `fresh-start.com`, with the key of the sample account.
fn register_call(world: &BuyWorld) -> HttpCall {
    let mut register = call(Method::Post, &format!("https://api.cloudflare.com/client/v4/accounts/{}/registrar/registrations", world.account().registrar.account_id()));
    register.headers.push(("Authorization".to_string(), format!("Bearer {SAMPLE_BUY_TOKEN}")));
    register.content_type = "application/json".to_string();
    register.body = br#"{"domain_name":"fresh-start.com","years":1}"#.to_vec();
    register
}

#[test]
fn the_cloudflare_account_of_the_world_knows_the_two_keys_of_the_scenes() {
    let world = BuyWorld::new();
    assert!(!world.account().registrar.account_id().is_empty());
    for token in [SAMPLE_BUY_TOKEN, SAMPLE_DNS_ONLY_TOKEN] {
        let mut asking = call(Method::Get, "https://api.cloudflare.com/client/v4/accounts");
        asking.headers.push(("Authorization".to_string(), format!("Bearer {token}")));
        let reply = world.answer(&asking).expect("a call of the world").expect("an answer");
        assert_eq!(reply.status, 200, "{token}");
    }
    let nobody = call(Method::Get, "https://api.cloudflare.com/client/v4/accounts");
    let reply = world.answer(&nobody).expect("a call of the world").expect("an answer");
    assert_eq!(reply.status, 401);
}

#[test]
fn the_next_purchase_call_is_lost_once_and_only_a_purchase_call() {
    let world = BuyWorld::new();
    world.lose_next_purchase(Lose::Before);
    let accounts = call(Method::Get, "https://api.cloudflare.com/client/v4/accounts");
    assert!(world.answer(&accounts).is_some_and(|reply| reply.is_ok()), "a read is not lost");
    let register = register_call(&world);
    assert!(matches!(world.answer(&register), Some(Err(ref why)) if why == "connection refused"));
    assert_eq!(world.account().registrar.register_calls().len(), 0, "the call never reached the simulator");
    // lost once: the next one is answered
    assert!(world.answer(&register).is_some_and(|reply| reply.is_ok()));
    assert_eq!(world.account().registrar.register_calls().len(), 1);
}

#[test]
fn an_answer_lost_after_the_call_leaves_the_registration_in_the_simulator() {
    let world = BuyWorld::new();
    world.lose_next_purchase(Lose::After);
    let register = register_call(&world);
    assert!(matches!(world.answer(&register), Some(Err(ref why)) if why == "connection reset by peer"));
    assert_eq!(world.account().registrar.register_calls(), vec!["fresh-start.com".to_string()]);
}

#[test]
fn a_run_for_users_has_files_for_the_journals_and_no_simulator() {
    let real = BuyServices::real();
    assert!(real.journals.is_none());
    assert!(real.world.is_none());
    assert!(matches!(real.epik_site(), Site::Production));
}

#[test]
fn a_sample_run_has_one_journal_in_memory_for_each_seller_and_a_clock_that_only_counts() {
    let services = BuyServices::sample(BuyWorld::new());
    assert!(services.world.is_some());
    let dir = std::path::Path::new("/azworkspace-test-nothing-is-written-here");
    let cloudflare = services.journal_in(dir, Seller::Cloudflare);
    let epik = services.journal_in(dir, Seller::Epik);
    let started = services.pace.now();
    services.pace.sleep(5);
    assert_eq!(services.pace.now(), started + 5);
    // each journal is its own: an intent written to one is not in the other
    let first = Journal::new(cloudflare.as_ref());
    let second = Journal::new(epik.as_ref());
    first.begin("fresh-start.com", azworkspace_core::registrar::Money::from_units(10), "USD", started).expect("an intent");
    assert_eq!(first.read().expect("the journal").intents.len(), 1);
    assert!(second.read().expect("the journal").intents.is_empty());
    assert!(matches!(services.epik_site(), Site::Local(_)));
}

#[test]
fn the_limits_of_a_sample_run_are_one_place_in_memory_and_those_of_a_run_for_users_are_a_file_in_the_folder() {
    let dir = std::path::Path::new("/azworkspace-test-nothing-is-written-here");
    let sample = BuyServices::sample(BuyWorld::new());
    sample.limits_in(dir).save(b"{}").expect("the place in memory takes it");
    assert_eq!(sample.limits_in(dir).load().expect("readable"), Some(b"{}".to_vec()), "every look is at the same place");
    assert!(sample.journal_in(dir, Seller::Cloudflare).load().expect("readable").is_none(), "the limits are not in a journal");
    let folder = crate::ws_e2e::scratch().join("fakes-limits");
    BuyServices::real().limits_in(&folder).save(b"{}").expect("the file is written");
    assert!(folder.join(LIMITS_FILE).is_file());
    assert_eq!(LIMITS_FILE, "registrar-limits.json");
}

#[test]
fn the_epik_account_of_the_world_has_twenty_dollars_and_one_name_for_sale() {
    let world = BuyWorld::new();
    assert_eq!(world.epik().epik_balance_cents(), 2000);
    assert!(world.epik().epik_create_calls().is_empty());
    assert!(world.epik().epik_ledger().is_empty());
}

#[test]
fn the_names_of_the_world_are_the_names_the_scenes_say() {
    for name in [NAME_FREE, NAME_PREMIUM, NAME_TAKEN, NAME_NOT_API, NAME_EPIK] {
        assert!(name.contains('.'), "{name}");
    }
    assert_eq!(SAMPLE_BUY_TOKEN, crate::ws_fakes::SAMPLE_CF_TOKEN);
    assert_ne!(SAMPLE_BUY_TOKEN, SAMPLE_DNS_ONLY_TOKEN);
}
