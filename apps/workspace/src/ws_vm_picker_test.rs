//! The rules of the money path, from the buttons of "Order server" to the ledger of a simulator.
//! Every test runs against the simulators of the testbeds; no test reaches a real provider.

use std::path::PathBuf;

use azul_storage::transport::Method;
use azworkspace_core::{
    admin_model::{ServerRole, Workspace},
    limits::Limits,
    runners_sample::sample_with_runners,
    vm::{
        lights::Role,
        order::{Cap, OrderSettings},
    },
};
use azworkspace_testbeds::vm_sim::{Dialect, VmSim};

use super::*;
use crate::{
    ws::Services,
    ws_actions::{self, Act},
    ws_e2e::press,
    ws_e2e_vm::{confirmation_of, first_offer, offers_of, order_only, sim_of, start},
    ws_jobs,
    ws_vm_fakes::Lose,
};

/// A window on "Order server" with a folder of its own (the scenes and these tests share the
/// process, so each test has its own name).
fn window(name: &str) -> Ws {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None);
    start(&mut ws, &format!("test-{name}"), Role::Mail);
    ws
}

fn hetzner(ws: &Ws) -> VmSim {
    sim_of(ws, ProviderId::Hetzner).expect("a simulator for Hetzner")
}

/// How many servers the simulator of Hetzner billed.
fn made(ws: &Ws) -> usize {
    hetzner(ws).servers_made()
}

/// How many calls that make a server reached the simulator of Hetzner.
fn creates(ws: &Ws) -> usize {
    hetzner(ws).calls().iter().filter(|(method, path)| *method == Method::Post && path.ends_with(Dialect::Hetzner.create_path())).count()
}

fn notice(ws: &Ws) -> Option<&str> {
    ws.notice.as_ref().map(|words| words.key.as_str())
}

fn shown(ws: &Ws) -> Shown {
    ws.vm.confirm.as_ref().expect("an order is on the confirmation").shown()
}

fn confirmation_is_open(ws: &Ws) -> bool {
    matches!(ws.sheet, Sheet::Vm(VmSheet::Confirm))
}

/// Runs jobs, and what their answers ask for, to the end.
fn settle(ws: &mut Ws, jobs: Vec<WsJob>) {
    let mut queue = jobs;
    while let Some(job) = queue.pop() {
        let answer = ws_jobs::run(job, &ws.limits);
        ws.running = ws.running.saturating_sub(1);
        let next = ws_jobs::apply(ws, answer);
        ws.running += next.jobs.len();
        queue.extend(next.jobs);
    }
    ws.busy = None;
}

// ---- one confirmation, one server ----

#[test]
fn one_confirmation_makes_one_server_and_a_second_press_makes_none() {
    let mut ws = window("one");
    confirmation_of(&mut ws, ProviderId::Hetzner);
    assert!(confirmation_is_open(&ws));
    assert_eq!(made(&ws), 0, "choosing an offer orders nothing");
    let words = shown(&ws);
    press(&mut ws, Act::Vm(VmAct::Order(words.clone())));
    assert_eq!(made(&ws), 1);
    assert_eq!(creates(&ws), 1);
    // the sheet is gone: the same press again is not a second order
    press(&mut ws, Act::Vm(VmAct::Order(words)));
    assert_eq!(made(&ws), 1);
    assert_eq!(creates(&ws), 1);
}

#[test]
fn the_server_is_billed_as_the_confirmation_said() {
    let mut ws = window("billed");
    confirmation_of(&mut ws, ProviderId::Hetzner);
    let words = shown(&ws);
    press(&mut ws, Act::Vm(VmAct::Order(words.clone())));
    let ledger = hetzner(&ws).ledger();
    assert_eq!(ledger.len(), 1);
    assert_eq!(ledger[0].monthly, words.price);
    assert_eq!(ledger[0].currency, words.currency);
}

#[test]
fn a_press_with_no_confirmation_sheet_open_sends_nothing() {
    let mut ws = window("no-sheet");
    confirmation_of(&mut ws, ProviderId::Hetzner);
    let words = shown(&ws);
    ws.sheet = Sheet::None;
    press(&mut ws, Act::Vm(VmAct::Order(words)));
    assert_eq!(made(&ws), 0);
    assert!(!ws.vm.sending);
    assert!(open_order(&ws).is_none());
}

#[test]
fn a_press_with_other_words_than_the_ones_on_the_order_sends_nothing() {
    let mut ws = window("mismatch");
    confirmation_of(&mut ws, ProviderId::Hetzner);
    let mut other = shown(&ws);
    other.price = "0.01".to_string();
    press(&mut ws, Act::Vm(VmAct::Order(other)));
    assert_eq!(made(&ws), 0);
    assert_eq!(notice(&ws), Some("azworkspace-vm-confirm-mismatch"));
    assert!(confirmation_is_open(&ws), "the user can look again");
    assert!(!ws.vm.sending);
}

#[test]
fn nothing_is_ordered_without_a_key_for_the_server() {
    let mut ws = window("no-key");
    confirmation_of(&mut ws, ProviderId::Hetzner);
    let words = shown(&ws);
    ws.vm.key = None;
    press(&mut ws, Act::Vm(VmAct::Order(words)));
    assert_eq!(made(&ws), 0);
    assert_eq!(notice(&ws), Some("azworkspace-vmp-no-key"));
}

#[test]
fn cancel_closes_the_confirmation_and_orders_nothing() {
    let mut ws = window("cancel");
    confirmation_of(&mut ws, ProviderId::Hetzner);
    press(&mut ws, Act::Vm(VmAct::Cancel));
    assert!(matches!(ws.sheet, Sheet::None));
    assert!(ws.vm.confirm.is_none() && ws.vm.choice.is_none());
    assert_eq!(made(&ws), 0);
}

#[test]
fn every_provider_with_an_interface_orders_once_through_its_own_simulator() {
    for provider in [ProviderId::Hetzner, ProviderId::Vultr, ProviderId::DigitalOcean, ProviderId::Linode] {
        let mut ws = window(&format!("each-{}", provider.as_str()));
        confirmation_of(&mut ws, provider);
        assert!(confirmation_is_open(&ws), "{provider:?}");
        let words = shown(&ws);
        assert_eq!(words.provider, provider.display());
        press(&mut ws, Act::Vm(VmAct::Order(words)));
        let sim = sim_of(&ws, provider).expect("a simulator");
        assert_eq!(sim.servers_made(), 1, "{provider:?}");
        for other in [ProviderId::Hetzner, ProviderId::Vultr, ProviderId::DigitalOcean, ProviderId::Linode].into_iter().filter(|p| *p != provider) {
            assert_eq!(sim_of(&ws, other).expect("a simulator").servers_made(), 0, "{other:?} was not asked");
        }
    }
}

// ---- one open order ----

#[test]
fn while_an_order_waits_no_other_order_can_be_chosen_or_placed() {
    let mut ws = window("open");
    confirmation_of(&mut ws, ProviderId::Hetzner);
    let left = order_only(&mut ws);
    assert_eq!(left.len(), 1, "the waiting for the server is the one job that is left");
    assert_eq!(made(&ws), 1);
    assert!(open_order(&ws).is_some());
    assert!(ws.vm.following.is_some());
    // another offer cannot be chosen
    let offer = first_offer(&ws, ProviderId::Hetzner).expect("an offer");
    press(&mut ws, Act::Vm(VmAct::Choose(offer.key())));
    assert_eq!(notice(&ws), Some("azworkspace-vm-order-open"));
    assert!(!confirmation_is_open(&ws));
    // and a confirmation that is put there by hand does not order either
    ws.vm.confirm = Some(Order::from_offer(&offer, ImageWish::Debian12, &ws.vm.settings).expect("an order"));
    ws.sheet = Sheet::Vm(VmSheet::Confirm);
    let words = shown(&ws);
    press(&mut ws, Act::Vm(VmAct::Order(words)));
    assert_eq!(made(&ws), 1);
    assert_eq!(creates(&ws), 1);
}

#[test]
fn the_waiting_ends_with_the_server_among_the_servers() {
    let mut ws = window("waiting");
    confirmation_of(&mut ws, ProviderId::Hetzner);
    let before = ws.workspace.servers.len();
    let left = order_only(&mut ws);
    settle(&mut ws, left);
    assert!(open_order(&ws).is_none());
    assert!(ws.vm.following.is_none());
    assert_eq!(ws.workspace.servers.len(), before + 1);
    assert_eq!(made(&ws), 1);
}

// ---- a lost answer ----

#[test]
fn an_answer_that_was_lost_after_the_call_is_looked_at_by_name_and_never_ordered_again() {
    let mut ws = window("lost-after");
    confirmation_of(&mut ws, ProviderId::Hetzner);
    ws.services.vm.world.as_ref().expect("a sample web").lose_next_create(Lose::After);
    let before = ws.workspace.servers.len();
    let left = order_only(&mut ws);
    assert_eq!(made(&ws), 1, "the provider handled the call");
    assert!(ws.vm.said.is_some(), "the page says that the answer is not known");
    assert!(open_order(&ws).is_some());
    assert!(!ws.vm.sending);
    assert_eq!(left.len(), 1, "one look by name, no second order");
    settle(&mut ws, left);
    assert_eq!(creates(&ws), 1, "the call was sent once");
    assert_eq!(made(&ws), 1);
    assert!(open_order(&ws).is_none(), "the server was found and the order is done");
    assert_eq!(ws.workspace.servers.len(), before + 1);
}

#[test]
fn a_call_that_never_arrived_is_not_repeated_and_the_user_closes_the_order() {
    let mut ws = window("lost-before");
    confirmation_of(&mut ws, ProviderId::Hetzner);
    ws.services.vm.world.as_ref().expect("a sample web").lose_next_create(Lose::Before);
    let left = order_only(&mut ws);
    assert_eq!(made(&ws), 0);
    settle(&mut ws, left);
    assert_eq!(creates(&ws), 0, "nothing was sent again");
    assert_eq!(made(&ws), 0);
    let seq = open_order(&ws).expect("the order is still open: the app does not know").seq;
    // the user looked at the account and there is no server: the order is closed
    press(&mut ws, Act::Vm(VmAct::Dismiss(seq)));
    assert!(open_order(&ws).is_none());
    assert_eq!(notice(&ws), Some("azworkspace-vmp-dismissed"));
    // now a new order is possible, and it is the only one that was made
    let offer = first_offer(&ws, ProviderId::Hetzner).expect("an offer");
    press(&mut ws, Act::Vm(VmAct::Choose(offer.key())));
    assert!(confirmation_is_open(&ws));
    let words = shown(&ws);
    press(&mut ws, Act::Vm(VmAct::Order(words)));
    assert_eq!(made(&ws), 1);
    assert_eq!(creates(&ws), 1);
}

#[test]
fn an_order_that_waits_cannot_be_dismissed_away_from_the_account() {
    let mut ws = window("dismiss-server");
    confirmation_of(&mut ws, ProviderId::Hetzner);
    let left = order_only(&mut ws);
    let seq = open_order(&ws).expect("an open order").seq;
    // the provider took the order, so there is a server: it is not dismissed
    press(&mut ws, Act::Vm(VmAct::Dismiss(seq)));
    assert!(open_order(&ws).is_some());
    assert_eq!(notice(&ws), Some("azworkspace-vmp-dismiss-none"));
    drop(left);
}

// ---- the price and the stock ----

#[test]
fn a_price_that_changed_reopens_the_confirmation_and_makes_nothing() {
    let mut ws = window("price");
    confirmation_of(&mut ws, ProviderId::Hetzner);
    let old = shown(&ws);
    let size = ws.vm.confirm.as_ref().expect("an order").offer().size.id.clone();
    hetzner(&ws).reprice(&size, "9.99");
    let left = order_only(&mut ws);
    assert!(left.is_empty(), "nothing more is done");
    assert_eq!(made(&ws), 0);
    assert!(confirmation_is_open(&ws));
    assert_eq!(notice(&ws), Some("azworkspace-vmp-price-changed"));
    let fresh = shown(&ws);
    assert_ne!(fresh, old);
    assert_eq!(fresh.price, "9.99");
    // the words the user saw before are no longer the order
    press(&mut ws, Act::Vm(VmAct::Order(old)));
    assert_eq!(made(&ws), 0);
    assert_eq!(notice(&ws), Some("azworkspace-vm-confirm-mismatch"));
    // a new press, on the new price, orders once
    press(&mut ws, Act::Vm(VmAct::Order(fresh)));
    assert_eq!(made(&ws), 1);
    assert_eq!(hetzner(&ws).ledger()[0].monthly, "9.99");
}

#[test]
fn an_offer_that_went_out_of_stock_makes_nothing_and_the_offers_are_read_again() {
    let mut ws = window("stock");
    confirmation_of(&mut ws, ProviderId::Hetzner);
    let order = ws.vm.confirm.clone().expect("an order");
    hetzner(&ws).set_stock(&order.offer().size.id, &order.offer().region.id, false);
    let left = order_only(&mut ws);
    assert_eq!(made(&ws), 0);
    assert!(notice(&ws).is_some());
    assert_eq!(left.len(), 1, "the offers are read again");
    settle(&mut ws, left);
    let gone = ws.vm.offers.iter().find(|offer| offer.key() == order.offer().key()).expect("the offer is still listed");
    assert_eq!(gone.stock, azworkspace_core::vm::model::Stock::OutOfStock);
}

// ---- the caps ----

fn caps(per_server: u64, total: u64) -> OrderSettings {
    OrderSettings { caps: vec![Cap { currency: "EUR".to_string(), per_server: azworkspace_core::registrar::Money::from_units(per_server), total: azworkspace_core::registrar::Money::from_units(total) }] }
}

#[test]
fn an_offer_over_the_cap_of_one_server_is_never_put_on_the_confirmation() {
    let mut ws = window("cap-one");
    ws.vm.settings = caps(2, 50);
    offers_of(&mut ws, ProviderId::Hetzner);
    let offer = first_offer(&ws, ProviderId::Hetzner).expect("an offer");
    press(&mut ws, Act::Vm(VmAct::Choose(offer.key())));
    assert_eq!(notice(&ws), Some("azworkspace-vm-over-cap"));
    assert!(!confirmation_is_open(&ws));
    assert!(ws.vm.confirm.is_none());
    assert_eq!(made(&ws), 0);
}

#[test]
fn a_currency_with_no_cap_is_refused() {
    let mut ws = window("cap-none");
    ws.vm.settings = OrderSettings { caps: Vec::new() };
    offers_of(&mut ws, ProviderId::Hetzner);
    let offer = first_offer(&ws, ProviderId::Hetzner).expect("an offer");
    press(&mut ws, Act::Vm(VmAct::Choose(offer.key())));
    assert_eq!(notice(&ws), Some("azworkspace-vm-cap-none"));
    assert_eq!(made(&ws), 0);
}

#[test]
fn the_total_of_all_servers_is_capped_too() {
    let mut ws = window("cap-total");
    // a total is never below the cap of one server, so the total of 7 stays: two servers of 3.79 or more make more
    ws.vm.settings = caps(6, 7);
    confirmation_of(&mut ws, ProviderId::Hetzner);
    let words = shown(&ws);
    press(&mut ws, Act::Vm(VmAct::Order(words)));
    assert_eq!(made(&ws), 1);
    // a second server of the same price is over the total of 7
    let offer = first_offer(&ws, ProviderId::Hetzner).expect("an offer");
    press(&mut ws, Act::Vm(VmAct::Choose(offer.key())));
    assert!(confirmation_is_open(&ws), "the cap of one server allows it");
    let words = shown(&ws);
    press(&mut ws, Act::Vm(VmAct::Order(words)));
    assert_eq!(notice(&ws), Some("azworkspace-vm-over-total"));
    assert_eq!(made(&ws), 1);
    assert_eq!(creates(&ws), 1);
}

// ---- who may order, and how many servers fit ----

#[test]
fn the_limit_of_servers_stops_the_order_before_money_is_asked_for() {
    let mut ws = window("limit");
    offers_of(&mut ws, ProviderId::Hetzner);
    ws.limits.servers = ws.workspace.servers.len();
    let offer = first_offer(&ws, ProviderId::Hetzner).expect("an offer");
    press(&mut ws, Act::Vm(VmAct::Choose(offer.key())));
    assert_eq!(notice(&ws), Some("azworkspace-limit-servers"));
    assert!(!confirmation_is_open(&ws));
    assert_eq!(made(&ws), 0);
}

#[test]
fn somebody_who_may_not_manage_servers_cannot_order() {
    let mut ws = window("allowed");
    offers_of(&mut ws, ProviderId::Hetzner);
    ws.workspace = sample_with_runners();
    ws.groups_ui.actor = ws.workspace.people.iter().find(|p| p.mail.as_ref().is_some_and(|mail| mail.local_part == "clara")).map(|p| p.id.clone());
    assert!(ws.actor_role().is_some_and(|role| !role.allows(azworkspace_core::admin_model::Action::ManageServers)));
    let offer = first_offer(&ws, ProviderId::Hetzner).expect("an offer");
    press(&mut ws, Act::Vm(VmAct::Choose(offer.key())));
    assert_eq!(notice(&ws), Some("azworkspace-vmp-not-allowed"));
    assert!(!confirmation_is_open(&ws));
    assert_eq!(made(&ws), 0);
}

// ---- the token ----

#[test]
fn the_token_leaves_the_field_at_once_and_is_kept_in_the_key_store_only() {
    let mut ws = window("token");
    press(&mut ws, Act::Vm(VmAct::Provider(ProviderId::Hetzner)));
    assert!(matches!(ws.vm.step, Step::Token(ProviderId::Hetzner)));
    ws.drafts.vm_token = crate::ws_vm_fakes::SAMPLE_VM_TOKEN.to_string();
    press(&mut ws, Act::Vm(VmAct::TokenSave));
    assert!(ws.drafts.vm_token.is_empty(), "the field is empty");
    assert!(matches!(ws.vm.step, Step::Offers(ProviderId::Hetzner)));
    assert!(!ws.vm.offers.is_empty());
    let kept = azworkspace_core::vm::token::TokenVault::new(ws.services.keyring.as_ref()).load(ProviderId::Hetzner).expect("the key store answers");
    assert_eq!(kept.map(|secret| secret.expose().to_string()).as_deref(), Some(crate::ws_vm_fakes::SAMPLE_VM_TOKEN));
    assert!(ws.vm.session.is_none(), "the key store took it, so nothing is held in the window");
    assert!(!format!("{:?}", ws.vm).contains(crate::ws_vm_fakes::SAMPLE_VM_TOKEN));
    // and it is in no file of the folder of the workspace
    for file in files_under(&ws.dir) {
        let bytes = std::fs::read(&file).unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains(crate::ws_vm_fakes::SAMPLE_VM_TOKEN), "{} holds the token", file.display());
    }
}

/// Every file under `dir`.
fn files_under(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else { return found };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(files_under(&path));
        } else {
            found.push(path);
        }
    }
    found
}

#[test]
fn a_provider_with_a_kept_token_opens_on_its_offers_and_forgetting_asks_again() {
    let mut ws = window("forget");
    offers_of(&mut ws, ProviderId::Hetzner);
    press(&mut ws, Act::Vm(VmAct::Back));
    assert!(matches!(ws.vm.step, Step::List));
    ws.vm.read.clear();
    press(&mut ws, Act::Vm(VmAct::Provider(ProviderId::Hetzner)));
    assert!(matches!(ws.vm.step, Step::Offers(ProviderId::Hetzner)), "the kept token is used");
    press(&mut ws, Act::Vm(VmAct::TokenForget(ProviderId::Hetzner)));
    assert!(matches!(ws.vm.step, Step::Token(ProviderId::Hetzner)));
    assert_eq!(notice(&ws), Some("azworkspace-vmp-token-forgotten"));
    assert!(azworkspace_core::vm::token::TokenVault::new(ws.services.keyring.as_ref()).load(ProviderId::Hetzner).expect("answers").is_none());
}

#[test]
fn a_token_that_only_reads_is_refused_and_not_kept() {
    let mut ws = window("read-only");
    hetzner(&ws).add_read_only_token("read-only-token-0123456789abcdef");
    press(&mut ws, Act::Vm(VmAct::Provider(ProviderId::Hetzner)));
    ws.drafts.vm_token = "read-only-token-0123456789abcdef".to_string();
    press(&mut ws, Act::Vm(VmAct::TokenSave));
    assert!(matches!(ws.vm.step, Step::Token(_)));
    assert_eq!(notice(&ws), Some("azworkspace-vmp-token-read-only"));
    assert!(ws.drafts.vm_token.is_empty());
    assert!(azworkspace_core::vm::token::TokenVault::new(ws.services.keyring.as_ref()).load(ProviderId::Hetzner).expect("answers").is_none());
}

#[test]
fn a_wrong_token_is_refused_and_not_kept() {
    let mut ws = window("wrong");
    press(&mut ws, Act::Vm(VmAct::Provider(ProviderId::Hetzner)));
    ws.drafts.vm_token = "not-the-token-0123456789abcdef".to_string();
    press(&mut ws, Act::Vm(VmAct::TokenSave));
    assert!(matches!(ws.vm.step, Step::Token(_)));
    assert!(ws.notice.is_some());
    assert!(ws.vm.offers.is_empty());
    assert!(azworkspace_core::vm::token::TokenVault::new(ws.services.keyring.as_ref()).load(ProviderId::Hetzner).expect("answers").is_none());
}

#[test]
fn a_text_that_cannot_be_a_token_is_refused_in_the_window() {
    let mut ws = window("shape");
    press(&mut ws, Act::Vm(VmAct::Provider(ProviderId::Hetzner)));
    ws.drafts.vm_token = "two words".to_string();
    press(&mut ws, Act::Vm(VmAct::TokenSave));
    assert_eq!(notice(&ws), Some("azworkspace-vm-token-shape"));
    assert!(matches!(ws.vm.step, Step::Token(_)));
    assert_eq!(hetzner(&ws).calls().len(), 0, "nothing was asked of the provider");
}

// ---- the step into the install ----

#[test]
fn the_server_that_was_made_is_added_with_the_apps_own_key_and_the_install_starts_as_for_a_hand_added_server() {
    let mut ws = window("install");
    confirmation_of(&mut ws, ProviderId::Hetzner);
    let words = shown(&ws);
    let before = ws.workspace.servers.len();
    press(&mut ws, Act::Vm(VmAct::Order(words)));
    assert_eq!(ws.workspace.servers.len(), before + 1);
    let intent = ws.vm.made.last().expect("an order in the journal").clone();
    let server = server_of(&ws, &intent).expect("the server of the order is among the servers").clone();
    assert_eq!(server.name, intent.name);
    assert_eq!(server.port, SSH_PORT);
    assert_eq!(server.user, "root");
    assert_eq!(server.roles, vec![ServerRole::Mail]);
    let key = server.key.expect("the key of the app");
    assert!(key.path.is_empty() && key.generated && key.store_name().is_some(), "the key is one of the app's own and lives in the key store, in no file: {}", key.path);
    assert_eq!(ws.server_open.as_deref(), Some(server.id.as_str()));
    // the host key came with the order: the first connection pins it without a question, and the
    // first session replaces it with one the server made, which is the only key pinned then
    assert!(matches!(ws.sheet, Sheet::None), "no sheet asks for the host key of an ordered server");
    let order_key = intent.host_key.clone().expect("the order carried a host key");
    let order_fingerprint = azworkspace_core::ssh_keys::fingerprint_of_line(&order_key).expect("a key");
    let now = ws.workspace.server(&server.id).expect("the server").clone();
    assert!(!now.host_key_from_order);
    let pinned = now.host_key.expect("a pinned host key");
    assert_ne!(pinned, order_fingerprint, "the key the provider saw is not the pinned one");
    assert_eq!(now.host_key_record.map(|r| r.sha256), Some(pinned.clone()));
    let known = azworkspace_core::ssh::pinned_fingerprints(&ws.known_hosts(), &server.host, server.port);
    assert_eq!(known, vec![pinned]);
    // the key made for the order is spent: a restart does not find it again
    assert!(ws.vm.key.is_none());
    assert!(!ws.dir.join(crate::ws_vm_jobs::PENDING_FILE).exists());
}

#[test]
fn the_reverse_name_of_a_mail_server_is_set_to_the_mail_host_of_the_domain() {
    let mut ws = window("rdns");
    confirmation_of(&mut ws, ProviderId::Hetzner);
    let words = shown(&ws);
    press(&mut ws, Act::Vm(VmAct::Order(words)));
    let servers = hetzner(&ws).servers();
    assert_eq!(servers.len(), 1);
    assert!(servers[0].rdns.as_deref().is_some_and(|name| name.starts_with("mail.")), "{:?}", servers[0].rdns);
}

#[test]
fn a_server_for_pages_is_added_with_its_role_and_gets_no_reverse_name() {
    let mut ws = window("pages");
    ws.vm.role = Role::Pages;
    confirmation_of(&mut ws, ProviderId::Hetzner);
    let words = shown(&ws);
    press(&mut ws, Act::Vm(VmAct::Order(words)));
    let intent = ws.vm.made.last().expect("an order").clone();
    let server = server_of(&ws, &intent).expect("the server");
    assert_eq!(server.roles, vec![ServerRole::Pages]);
    assert_eq!(hetzner(&ws).servers()[0].rdns, None);
}

#[test]
fn after_a_restart_the_key_is_found_again_and_the_set_up_button_adds_the_server() {
    let mut ws = window("set-up");
    confirmation_of(&mut ws, ProviderId::Hetzner);
    let left = order_only(&mut ws);
    let seq = open_order(&ws).expect("an open order").seq;
    // the window closes in the middle of the order: what it held in memory is gone, the files stay
    ws.vm.key = None;
    ws.vm.following = None;
    settle(&mut ws, left);
    assert_eq!(notice(&ws), Some("azworkspace-vmp-no-key"), "the server is ready and cannot be added without its key");
    let before = ws.workspace.servers.len();
    // the tab is opened again: the journal is read and the key made for the order is found
    press(&mut ws, Act::Vm(VmAct::Load));
    assert_eq!(ws.vm.key.as_ref().map(|pending| pending.role), Some(ServerRole::Mail));
    let intent = ws.vm.made.iter().find(|i| i.seq == seq).expect("the order").clone();
    assert!(!intent.state.open());
    assert!(server_of(&ws, &intent).is_none(), "not added yet");
    press(&mut ws, Act::Vm(VmAct::SetUp(seq)));
    assert_eq!(ws.workspace.servers.len(), before + 1);
    assert!(server_of(&ws, &intent).is_some());
    assert!(intent.host_key.is_some(), "the journal kept the order's host key over the restart");
    assert!(matches!(ws.sheet, Sheet::None));
    assert_eq!(made(&ws), 1);
}

// ---- BuyVM: the guided path ----

#[test]
fn buyvm_opens_the_guided_path_with_a_key_and_never_calls_a_programming_interface() {
    let mut ws = window("buyvm");
    press(&mut ws, Act::Vm(VmAct::Provider(ProviderId::BuyVm)));
    assert!(matches!(ws.vm.step, Step::Guided));
    let key = ws.vm.key.clone().expect("a key was made for the server");
    assert!(key.key.public_line.is_some());
    for provider in [ProviderId::Hetzner, ProviderId::Vultr, ProviderId::DigitalOcean, ProviderId::Linode] {
        assert_eq!(sim_of(&ws, provider).expect("a simulator").calls().len(), 0, "{provider:?}");
    }
}

#[test]
fn only_a_plan_of_the_table_opens_in_the_browser_and_nothing_is_added_to_a_cart() {
    let mut ws = window("shop");
    let plan = guided::BUYVM_PLANS[0].pid;
    let effects = ws_actions::reduce(&mut ws, Act::Vm(VmAct::OpenShop(plan)));
    let opened: Vec<&str> = effects.iter().filter_map(|e| if let Effect::OpenUrl(url) = e { Some(url.as_str()) } else { None }).collect();
    assert_eq!(opened, vec![guided::order_url(plan).as_str()]);
    let effects = ws_actions::reduce(&mut ws, Act::Vm(VmAct::OpenShop(7)));
    assert!(effects.iter().all(|e| !matches!(e, Effect::OpenUrl(_))));
    assert_eq!(notice(&ws), Some("azworkspace-vmp-plan-unknown"));
    assert_eq!(ws.services.vm.world.as_ref().expect("a sample web").shop().cart_adds(), 0);
}

#[test]
fn the_pasted_address_adds_the_server_with_the_key_made_for_it() {
    let mut ws = window("paste");
    press(&mut ws, Act::Vm(VmAct::Provider(ProviderId::BuyVm)));
    // an empty field, a name and a private address are refused with words
    press(&mut ws, Act::Vm(VmAct::Paste));
    assert_eq!(notice(&ws), Some("azworkspace-vmp-address-empty"));
    for text in ["my-server.example.org", "192.168.1.10"] {
        ws.drafts.vm_address = text.to_string();
        press(&mut ws, Act::Vm(VmAct::Paste));
        assert!(notice(&ws).is_some_and(|key| key.starts_with("azworkspace-vm-ip-")), "{text}");
    }
    let before = ws.workspace.servers.len();
    ws.drafts.vm_address = " 198.51.100.24 ".to_string();
    press(&mut ws, Act::Vm(VmAct::Paste));
    assert_eq!(ws.workspace.servers.len(), before + 1);
    let server = ws.workspace.servers.last().expect("the new server");
    assert_eq!(server.host, "198.51.100.24");
    assert!(server.name.starts_with("BuyVM"), "{}", server.name);
    assert!(server.key.is_some());
    assert!(ws.drafts.vm_address.is_empty());
    assert!(matches!(ws.sheet, Sheet::HostKey { .. }));
}

#[test]
fn the_watch_looks_at_the_order_page_once_in_five_minutes_and_never_buys() {
    let mut ws = window("watch");
    press(&mut ws, Act::Vm(VmAct::Provider(ProviderId::BuyVm)));
    press(&mut ws, Act::Vm(VmAct::Watch(true)));
    assert!(ws.vm.watching && ws.vm.watcher.is_some());
    let shop = ws.services.vm.world.as_ref().expect("a sample web").shop().clone();
    assert_eq!(shop.requests().len(), 0, "turning the watch on asks nothing");
    press(&mut ws, Act::Vm(VmAct::WatchTick));
    let first = shop.requests().len();
    assert!(first > 0);
    assert!(ws.vm.last_look > 0);
    // a second tick at once is too soon: the watcher asks nothing more
    press(&mut ws, Act::Vm(VmAct::WatchTick));
    assert_eq!(shop.requests().len(), first);
    assert_eq!(shop.cart_adds(), 0);
}

#[test]
fn a_plan_in_stock_is_said_in_the_notice() {
    let mut ws = window("in-stock");
    press(&mut ws, Act::Vm(VmAct::Provider(ProviderId::BuyVm)));
    let shop = ws.services.vm.world.as_ref().expect("a sample web").shop().clone();
    for plan in guided::BUYVM_PLANS.iter().filter(|p| p.region == ws.vm.region) {
        shop.set_available(plan.pid, 3);
    }
    press(&mut ws, Act::Vm(VmAct::Watch(true)));
    press(&mut ws, Act::Vm(VmAct::WatchTick));
    assert!(ws.notice.is_some(), "the page says what is in stock");
}

#[test]
fn the_places_of_buyvm_change_what_the_page_shows_and_an_unknown_place_is_ignored() {
    let mut ws = window("region");
    let other = guided::BUYVM_REGIONS.iter().find(|r| r.id != ws.vm.region).expect("a second place");
    press(&mut ws, Act::Vm(VmAct::Region(other.id.to_string())));
    assert_eq!(ws.vm.region, other.id);
    press(&mut ws, Act::Vm(VmAct::Region("nowhere".to_string())));
    assert_eq!(ws.vm.region, other.id);
}

// ---- the tab asks for work when it needs it ----

#[test]
fn the_tab_reads_the_journal_when_it_is_opened_and_a_sample_run_never_does_it_by_itself() {
    let mut ws = window("due");
    assert_eq!(due(&ws, 1_000), None, "a sample run asks for nothing");
    ws.services.sample_dns = None;
    assert_eq!(due(&ws, 1_000), None, "the journal was read when the scene started");
    opened(&mut ws);
    assert_eq!(due(&ws, 1_000), Some(VmAct::Load));
    ws.running = 1;
    assert_eq!(due(&ws, 1_000), None, "not while something runs");
    ws.running = 0;
    ws.open_section(Section::Overview);
    assert_eq!(due(&ws, 1_000), None, "not on another page");
}

#[test]
fn the_watch_is_due_only_while_it_is_on_the_guided_page_and_the_floor_has_passed() {
    let mut ws = window("due-watch");
    press(&mut ws, Act::Vm(VmAct::Provider(ProviderId::BuyVm)));
    press(&mut ws, Act::Vm(VmAct::Watch(true)));
    ws.services.sample_dns = None;
    ws.vm.last_look = 1_000;
    assert_eq!(due(&ws, 1_000 + MIN_INTERVAL_SECS - 1), None);
    assert_eq!(due(&ws, 1_000 + MIN_INTERVAL_SECS), Some(VmAct::WatchTick));
    ws.vm.watching = false;
    assert_eq!(due(&ws, 10_000_000), None);
}

// ---- the way to the money ----

#[test]
fn the_call_that_makes_a_server_is_built_in_one_place_only() {
    // the one press that can start a bill is the button of the confirmation: `Job::Place` is made
    // by `order` and by nothing else in this file or in the page, the sheets and the scenes
    let picker = include_str!("ws_vm_picker.rs");
    assert_eq!(picker.matches("Job::Place {").count(), 1);
    for other in [include_str!("ws_vm_page.rs"), include_str!("ws_vm_sheets.rs"), include_str!("ws_e2e_vm.rs")] {
        assert!(!other.contains("Job::Place"));
        assert!(!other.contains(".place(confirmed"));
        assert!(!other.contains("Confirmed::press("));
    }
    let jobs = include_str!("ws_vm_jobs.rs");
    assert_eq!(jobs.matches(".place(confirmed").count(), 1, "the worker places the order once");
    assert_eq!(jobs.matches("Confirmed::press(").count(), 1);
}

#[test]
fn the_page_lists_no_more_than_the_orders_of_the_journal() {
    let mut ws = window("journal");
    confirmation_of(&mut ws, ProviderId::Hetzner);
    let words = shown(&ws);
    press(&mut ws, Act::Vm(VmAct::Order(words)));
    assert_eq!(ws.vm.made.len(), 1);
    assert!(ws.vm.made[0].state.bills());
    assert_eq!(ws.vm.made[0].provider, ProviderId::Hetzner);
}
