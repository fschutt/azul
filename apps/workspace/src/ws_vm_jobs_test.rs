//! The jobs of "Order server" against the simulators: what each one sends, what it keeps, and that
//! the call that makes a server is sent once. No test reaches a real provider.

use std::path::PathBuf;

use azul_storage::transport::Method;
use azworkspace_core::{
    admin_model::ServerRole,
    limits::Limits,
    vm::{
        model::ImageWish,
        order::{Looked, OrderSettings},
        token::TokenVault,
    },
};
use azworkspace_testbeds::vm_sim::{Dialect, VmSim};

use super::*;
use crate::{
    ws::Services,
    ws_vm_fakes::{Lose, SAMPLE_VM_TOKEN},
};

/// A folder of the test's own under the temporary folder.
fn folder(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("azworkspace-vm-jobs-{}-{name}", std::process::id()))
}

fn env_in(services: &Services, name: &str) -> Env {
    Env {
        http: services.http.clone(),
        reach: services.reach.clone(),
        vm: services.vm.clone(),
        keyring: services.keyring.clone(),
        dir: folder(name),
        settings: OrderSettings::default(),
        session: None,
    }
}

fn limits() -> Limits {
    Limits::default()
}

fn token() -> Secret {
    typed_token(SAMPLE_VM_TOKEN).expect("the made-up token of the simulators is the shape of a token")
}

fn hetzner(services: &Services) -> VmSim {
    services.vm.world.as_ref().and_then(|world| world.sim(ProviderId::Hetzner)).cloned().expect("a simulator")
}

fn creates(sim: &VmSim) -> usize {
    sim.calls().iter().filter(|(method, path)| *method == Method::Post && path.ends_with(Dialect::Hetzner.create_path())).count()
}

/// The token is checked and kept, and the offers of Hetzner are read: what an order starts from.
fn offers(env: &Env) -> Vec<azworkspace_core::vm::model::Offer> {
    match run(Job::Token { env: env.clone(), provider: ProviderId::Hetzner, token: token() }, &limits()) {
        Answer::Token { result: Ok(list), .. } => list,
        other => panic!("the token was not taken: {other:?}"),
    }
}

/// The offer a user would choose for a mail server, as an order, with a key made for it.
fn order_of(env: &Env, offers: &[azworkspace_core::vm::model::Offer]) -> (Order, Shown, String) {
    let offer = offers.iter().find(|o| o.stock != azworkspace_core::vm::model::Stock::OutOfStock && o.size.memory_mb >= 2048).expect("an offer with stock");
    let order = Order::from_offer(offer, ImageWish::Debian12, &env.settings).expect("an order");
    let shown = order.shown();
    let Answer::Key(Ok(pending)) = run(Job::Key { env: env.clone(), role: ServerRole::Mail, label: "test".to_string() }, &limits()) else { panic!("no key") };
    (order, shown, pending.key.public_line.expect("a public half"))
}

// ---- the token ----

#[test]
fn a_provider_with_no_token_asks_for_one_and_sends_nothing() {
    let services = Services::sample();
    let env = env_in(&services, "no-token");
    let answer = run(Job::Open { env, provider: ProviderId::Hetzner }, &limits());
    assert!(matches!(answer, Answer::Opened { result: Ok(Opened::NeedToken), .. }));
    assert_eq!(hetzner(&services).calls().len(), 0);
}

#[test]
fn a_good_token_is_kept_in_the_key_store_and_never_printed() {
    let services = Services::sample();
    let env = env_in(&services, "keep");
    let answer = run(Job::Token { env: env.clone(), provider: ProviderId::Hetzner, token: token() }, &limits());
    let Answer::Token { result, keep, .. } = &answer else { panic!("{answer:?}") };
    assert!(result.as_ref().is_ok_and(|list| !list.is_empty()));
    assert_eq!(*keep, Keep::Kept);
    assert!(!format!("{answer:?}").contains(SAMPLE_VM_TOKEN), "a secret prints as stars");
    let kept = TokenVault::new(services.keyring.as_ref()).load(ProviderId::Hetzner).expect("answers");
    assert_eq!(kept.as_ref().map(Secret::expose), Some(SAMPLE_VM_TOKEN));
    // the next open uses it, without asking
    let answer = run(Job::Open { env, provider: ProviderId::Hetzner }, &limits());
    assert!(matches!(answer, Answer::Opened { result: Ok(Opened::Offers(ref list)), .. } if !list.is_empty()));
}

#[test]
fn a_token_that_only_reads_is_refused_and_nothing_is_kept() {
    let services = Services::sample();
    hetzner(&services).add_read_only_token("read-only-token-0123456789abcdef");
    let env = env_in(&services, "read-only");
    let pasted = typed_token("read-only-token-0123456789abcdef").expect("a token");
    let answer = run(Job::Token { env, provider: ProviderId::Hetzner, token: pasted }, &limits());
    let Answer::Token { result, keep, .. } = answer else { panic!("not a token answer") };
    assert_eq!(result.expect_err("refused").key, "azworkspace-vmp-token-read-only");
    assert_eq!(keep, Keep::Nothing);
    assert!(TokenVault::new(services.keyring.as_ref()).load(ProviderId::Hetzner).expect("answers").is_none());
}

#[test]
fn a_provider_with_no_interface_is_no_client() {
    let services = Services::sample();
    assert!(provider_for(ProviderId::BuyVm, services.http.as_ref(), token(), &limits()).is_none());
    for id in [ProviderId::Hetzner, ProviderId::Vultr, ProviderId::DigitalOcean, ProviderId::Linode] {
        assert!(provider_for(id, services.http.as_ref(), token(), &limits()).is_some(), "{id:?}");
    }
}

#[test]
fn forgetting_removes_the_token_from_the_key_store() {
    let services = Services::sample();
    let env = env_in(&services, "forget");
    offers(&env);
    let answer = run(Job::Forget { env, provider: ProviderId::Hetzner }, &limits());
    assert!(matches!(answer, Answer::Forgotten { result: Ok(()), .. }));
    assert!(TokenVault::new(services.keyring.as_ref()).load(ProviderId::Hetzner).expect("answers").is_none());
}

#[test]
fn a_token_the_key_store_would_not_keep_is_held_for_the_run_and_the_words_say_so() {
    // a key store that refuses to write
    struct Refusing;
    impl azul_storage::keyring::KeyringStore for Refusing {
        fn get(&self, _key: &str) -> Result<Option<String>, azul_storage::keyring::KeyringError> {
            Ok(None)
        }
        fn set(&self, _key: &str, _secret: &str) -> Result<(), azul_storage::keyring::KeyringError> {
            Err(azul_storage::keyring::KeyringError::Failed("locked".to_string()))
        }
        fn delete(&self, _key: &str) -> Result<(), azul_storage::keyring::KeyringError> {
            Ok(())
        }
    }
    let services = Services::sample();
    let mut env = env_in(&services, "refusing");
    env.keyring = Arc::new(Refusing);
    let answer = run(Job::Token { env: env.clone(), provider: ProviderId::Hetzner, token: token() }, &limits());
    let Answer::Token { result, keep, .. } = answer else { panic!("not a token answer") };
    assert!(result.is_ok(), "the offers are read with it");
    let Keep::NotKept(words, secret) = keep else { panic!("the token was kept") };
    assert!(!words.key.is_empty());
    // the window holds it for this run: the next open finds it there
    env.session = Some((ProviderId::Hetzner, secret));
    assert!(matches!(run(Job::Open { env, provider: ProviderId::Hetzner }, &limits()), Answer::Opened { result: Ok(Opened::Offers(_)), .. }));
}

// ---- the key ----

#[test]
fn the_key_of_an_order_that_did_not_finish_is_found_again_and_holds_no_private_half() {
    let services = Services::sample();
    let env = env_in(&services, "pending");
    let Answer::Key(Ok(first)) = run(Job::Key { env: env.clone(), role: ServerRole::Mail, label: "first".to_string() }, &limits()) else { panic!("no key") };
    let Answer::Key(Ok(again)) = run(Job::Key { env: env.clone(), role: ServerRole::Mail, label: "second".to_string() }, &limits()) else { panic!("no key") };
    assert_eq!(first.key, again.key, "the same key, not a second one");
    assert_eq!(read_pending(&env.dir), Some(first.clone()));
    let text = std::fs::read_to_string(env.dir.join(PENDING_FILE)).expect("the sidecar");
    assert!(!text.contains("PRIVATE KEY"));
    assert!(text.contains("ssh-ed25519") || text.contains("ssh-"), "the public half is in it");
    // the server is set up: the key is no longer pending
    run(Job::ForgetKey { dir: env.dir.clone() }, &limits());
    assert_eq!(read_pending(&env.dir), None);
}

// ---- the order ----

#[test]
fn the_order_is_sent_once_and_the_token_is_in_no_file() {
    let services = Services::sample();
    let env = env_in(&services, "place");
    let list = offers(&env);
    let (order, shown, public_key) = order_of(&env, &list);
    let answer = run(Job::Place { env: env.clone(), order: Box::new(order), shown, public_key }, &limits());
    let Answer::Placed { placed, file, .. } = answer else { panic!("not a placed answer") };
    assert!(matches!(placed, Placed::Accepted(_)), "{placed:?}");
    assert_eq!(hetzner(&services).servers_made(), 1);
    assert_eq!(creates(&hetzner(&services)), 1);
    let file = file.expect("the journal was read after");
    assert_eq!(file.intents.len(), 1);
    assert!(file.intents[0].state.open());
    // the journal is the one of the sample run, in memory; the folder of the test holds only the key
    for entry in std::fs::read_dir(&env.dir).expect("the folder").flatten() {
        if entry.path().is_file() {
            let text = std::fs::read_to_string(entry.path()).unwrap_or_default();
            assert!(!text.contains(SAMPLE_VM_TOKEN), "{}", entry.path().display());
        }
    }
}

#[test]
fn an_order_with_other_words_than_the_ones_shown_sends_nothing() {
    let services = Services::sample();
    let env = env_in(&services, "mismatch");
    let list = offers(&env);
    let (order, mut shown, public_key) = order_of(&env, &list);
    shown.price = "0.01".to_string();
    let calls_before = hetzner(&services).calls().len();
    let answer = run(Job::Place { env, order: Box::new(order), shown, public_key }, &limits());
    let Answer::Placed { placed, .. } = answer else { panic!("not a placed answer") };
    assert!(matches!(&placed, Placed::Refused(words) if words.key == "azworkspace-vm-confirm-mismatch"), "{placed:?}");
    assert_eq!(hetzner(&services).calls().len(), calls_before, "not a single call");
    assert_eq!(hetzner(&services).servers_made(), 0);
}

#[test]
fn a_second_order_while_the_first_is_open_is_refused_and_sends_nothing() {
    let services = Services::sample();
    let env = env_in(&services, "second");
    let list = offers(&env);
    let (order, shown, public_key) = order_of(&env, &list);
    let first = run(Job::Place { env: env.clone(), order: Box::new(order.clone()), shown: shown.clone(), public_key: public_key.clone() }, &limits());
    assert!(matches!(first, Answer::Placed { placed: Placed::Accepted(_), .. }));
    let second = run(Job::Place { env, order: Box::new(order), shown, public_key }, &limits());
    let Answer::Placed { placed, .. } = second else { panic!("not a placed answer") };
    assert!(matches!(&placed, Placed::Refused(words) if words.key == "azworkspace-vm-order-open"), "{placed:?}");
    assert_eq!(creates(&hetzner(&services)), 1);
}

#[test]
fn without_a_token_nothing_is_ordered() {
    let services = Services::sample();
    let env = env_in(&services, "no-token-order");
    let list = {
        let with_token = env_in(&services, "no-token-order-read");
        offers(&with_token)
    };
    let (order, shown, public_key) = order_of(&env, &list);
    TokenVault::new(services.keyring.as_ref()).forget(ProviderId::Hetzner).expect("forgotten");
    let answer = run(Job::Place { env, order: Box::new(order), shown, public_key }, &limits());
    let Answer::Placed { placed, .. } = answer else { panic!("not a placed answer") };
    assert!(matches!(&placed, Placed::Refused(words) if words.key == "azworkspace-vmp-no-token"), "{placed:?}");
    assert_eq!(creates(&hetzner(&services)), 0);
}

// ---- a lost answer ----

#[test]
fn a_lost_answer_is_unknown_and_the_look_finds_the_server_by_its_name() {
    let services = Services::sample();
    let env = env_in(&services, "lost");
    let list = offers(&env);
    let (order, shown, public_key) = order_of(&env, &list);
    services.vm.world.as_ref().expect("a sample web").lose_next_create(Lose::After);
    let answer = run(Job::Place { env: env.clone(), order: Box::new(order), shown, public_key }, &limits());
    let Answer::Placed { placed, .. } = answer else { panic!("not a placed answer") };
    assert!(matches!(placed, Placed::Unknown(_)), "{placed:?}");
    assert_eq!(creates(&hetzner(&services)), 1, "the call was sent once");
    let Answer::Looked { looked, file, .. } = run(Job::Look { env: env.clone() }, &limits()) else { panic!("not a look") };
    assert_eq!(looked.len(), 1);
    assert!(matches!(looked[0].1, Looked::Found(_)), "the server is found by its name");
    assert_eq!(file.expect("the journal").intents.len(), 1);
    assert_eq!(creates(&hetzner(&services)), 1, "the look sends no second order");
}

#[test]
fn when_the_call_never_arrived_the_look_does_not_know_and_orders_nothing() {
    let services = Services::sample();
    let env = env_in(&services, "never");
    let list = offers(&env);
    let (order, shown, public_key) = order_of(&env, &list);
    services.vm.world.as_ref().expect("a sample web").lose_next_create(Lose::Before);
    let answer = run(Job::Place { env: env.clone(), order: Box::new(order), shown, public_key }, &limits());
    assert!(matches!(answer, Answer::Placed { placed: Placed::Unknown(_), .. }));
    let Answer::Looked { looked, .. } = run(Job::Look { env }, &limits()) else { panic!("not a look") };
    assert!(matches!(looked.as_slice(), [(_, Looked::DoNotKnow(_))]), "{looked:?}");
    assert_eq!(creates(&hetzner(&services)), 0);
    assert_eq!(hetzner(&services).servers_made(), 0);
}

#[test]
fn a_look_with_no_token_says_it_cannot_ask_and_does_not_guess() {
    let services = Services::sample();
    let env = env_in(&services, "look-no-token");
    let list = offers(&env);
    let (order, shown, public_key) = order_of(&env, &list);
    services.vm.world.as_ref().expect("a sample web").lose_next_create(Lose::After);
    run(Job::Place { env: env.clone(), order: Box::new(order), shown, public_key }, &limits());
    TokenVault::new(services.keyring.as_ref()).forget(ProviderId::Hetzner).expect("forgotten");
    let Answer::Looked { looked, .. } = run(Job::Look { env }, &limits()) else { panic!("not a look") };
    assert!(matches!(looked.as_slice(), [(_, Looked::Unreachable(words))] if words.key == "azworkspace-vmp-no-token"), "{looked:?}");
}

// ---- the waiting ----

#[test]
fn the_waiting_ends_with_the_address_and_asks_with_reading_calls_only() {
    let services = Services::sample();
    // a server needs three polls before it says it is up (set before it is made)
    hetzner(&services).slow_provisioning(3);
    let env = env_in(&services, "follow");
    let list = offers(&env);
    let (order, shown, public_key) = order_of(&env, &list);
    let Answer::Placed { placed: Placed::Accepted(seq), .. } = run(Job::Place { env: env.clone(), order: Box::new(order), shown, public_key }, &limits()) else { panic!("not accepted") };
    let sim = hetzner(&services);
    let posts_before = sim.calls().iter().filter(|(method, _)| *method == Method::Post).count();
    let Answer::Followed { followed, file, .. } = run(Job::Follow { env, seq, mail_host: None }, &limits()) else { panic!("not a follow") };
    let Followed::Ready { receipt, .. } = followed else { panic!("not ready: {followed:?}") };
    assert!(!receipt.ipv4.is_empty());
    assert!(file.expect("the journal").intents[0].ipv4.is_some());
    let posts_after = sim.calls().iter().filter(|(method, _)| *method == Method::Post).count();
    assert_eq!(posts_after, posts_before, "waiting sends no writing call");
}

#[test]
fn a_server_that_is_slow_makes_the_waiting_end_in_a_time_out_and_not_in_a_second_order() {
    let services = Services::sample();
    hetzner(&services).slow_provisioning(100_000);
    let env = env_in(&services, "slow");
    let list = offers(&env);
    let (order, shown, public_key) = order_of(&env, &list);
    let Answer::Placed { placed: Placed::Accepted(seq), .. } = run(Job::Place { env: env.clone(), order: Box::new(order), shown, public_key }, &limits()) else { panic!("not accepted") };
    let Answer::Followed { followed, .. } = run(Job::Follow { env, seq, mail_host: None }, &limits()) else { panic!("not a follow") };
    assert!(matches!(followed, Followed::TimedOut(_)), "{followed:?}");
    assert_eq!(creates(&hetzner(&services)), 1);
}

#[test]
fn the_user_closes_an_order_for_which_the_provider_has_no_server() {
    let services = Services::sample();
    let env = env_in(&services, "dismiss");
    let list = offers(&env);
    let (order, shown, public_key) = order_of(&env, &list);
    services.vm.world.as_ref().expect("a sample web").lose_next_create(Lose::Before);
    let Answer::Placed { file: Some(file), .. } = run(Job::Place { env: env.clone(), order: Box::new(order), shown, public_key }, &limits()) else { panic!("no journal") };
    let seq = file.intents[0].seq;
    let Answer::Dismissed { result, file } = run(Job::Dismiss { env, seq }, &limits()) else { panic!("not a dismissal") };
    assert_eq!(result, Ok(true));
    assert!(file.expect("the journal").intents.iter().all(|i| !i.state.open()));
}

// ---- the watch of BuyVM ----

#[test]
fn a_watch_tick_asks_the_order_page_and_nothing_else() {
    let services = Services::sample();
    let env = env_in(&services, "watch");
    let watcher = azworkspace_core::vm::stock::Watcher::new(&["new-york"], azworkspace_core::vm::stock::Wants::default(), azworkspace_core::vm::stock::MIN_INTERVAL_SECS, limits());
    let Answer::Watched { events, .. } = run(Job::Watch { env, watcher: Box::new(watcher) }, &limits()) else { panic!("not a watch") };
    assert!(!events.is_empty());
    let shop = services.vm.world.as_ref().expect("a sample web").shop().clone();
    assert_eq!(shop.cart_adds(), 0);
    assert!(shop.requests().iter().all(|r| r.path == "/cart.php"));
}

#[cfg(unix)]
#[test]
fn the_pending_key_file_is_0600_in_a_folder_of_0700_under_umask_002() {
    use azul_storage::testing::{mode_bits, under_umask_002};

    under_umask_002(
        module_path!(),
        "the_pending_key_file_is_0600_in_a_folder_of_0700_under_umask_002",
        |base| {
            let services = Services::sample();
            let mut env = env_in(&services, "umask");
            env.dir = base.join("workspace");
            let Answer::Key(Ok(_)) = run(Job::Key { env: env.clone(), role: ServerRole::Mail, label: "test".to_string() }, &limits()) else { panic!("the job answers with a key") };
            assert_eq!(mode_bits(&env.dir.join(PENDING_FILE)), 0o600, "the pending key file");
            assert_eq!(mode_bits(&env.dir), 0o700, "the workspace folder");
        },
    );
}
