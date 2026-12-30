//! The flow "Add server" from its buttons: what opens in the browser, what goes into the list and when, what stays when a person goes
//! back, leaves or signs in again. No test reaches a real provider or opens a browser.

use std::{path::PathBuf, sync::Arc};

use azworkspace_core::{
    admin_model::Workspace,
    checks::Level,
    dns::{Kind, StaticDns},
    limits::Limits,
    runners_sample::sample_with_runners,
    vm::{model::ProviderId, ordered::VmState, vendors::VENDORS},
};

use super::*;
use crate::{
    ws::{Field, Services},
    ws_actions,
    ws_e2e::press,
    ws_e2e_vm::{earlier, server_at, sim_of, start},
    ws_flow::FlowAct,
    ws_key_work::{KeyAnswer, SshField},
    ws_nav::Section,
    ws_vm_jobs::read_pending,
};

/// A window on the flow with a folder of its own (the scenes and these tests share the process, so each test has its own name).
fn window(name: &str) -> Ws {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None);
    start(&mut ws, &format!("test-{name}"), Role::Mail);
    ws
}

fn go(ws: &mut Ws, act: VmAct) {
    press(ws, Act::Vm(act));
}

fn type_in(ws: &mut Ws, field: VmField, text: &str) {
    ws.keep_draft(&Field::Vm(field), text);
}

fn type_password(ws: &mut Ws, text: &str) {
    ws.keep_draft(&Field::Ssh(SshField::Password), text);
}

/// From the check to the end of the flow, over the page of the tasks where the flow has one.
fn finish(ws: &mut Ws) {
    go(ws, VmAct::Next);
    go(ws, VmAct::Done);
}

fn notice(ws: &Ws) -> Option<&str> {
    ws.notice.as_ref().map(|words| words.key.as_str())
}

/// What a press opens in the browser. The work it starts is not run.
fn opens(ws: &mut Ws, act: VmAct) -> Vec<String> {
    let effects = ws_actions::reduce(ws, Act::Vm(act));
    ws.running = 0;
    effects.into_iter().filter_map(|effect| if let Effect::OpenUrl(url) = effect { Some(url) } else { None }).collect()
}

fn ready_key(ws: &Ws) -> KeyRef {
    match &ws.vm.key {
        KeyState::Ready(pending) => pending.key.clone(),
        other => panic!("no key: {other:?}"),
    }
}

// ---- the vendor ----

#[test]
fn the_button_of_a_vendor_opens_its_own_page_and_nothing_else() {
    for vendor in &VENDORS {
        let mut ws = window(&format!("open-{}", vendor.id));
        let before = ws.workspace.servers.len();
        assert_eq!(opens(&mut ws, VmAct::Open(vendor.id)), [vendor.page(page_language())], "{}", vendor.id);
        assert_eq!((ws.vm.step, ws.workspace.servers.len()), (Step::Make(vendor), before), "nobody has a server yet");
        for provider in [ProviderId::Hetzner, ProviderId::Vultr, ProviderId::DigitalOcean, ProviderId::Linode] {
            assert!(sim_of(&ws, provider).expect("a simulator").calls().is_empty(), "{}: no company is asked by the app", vendor.id);
        }
    }
    assert!(opens(&mut window("open-none"), VmAct::Open("no-such-vendor")).is_empty());
}

/// Nobody pays for a server that has no place here.
#[test]
fn whoever_cannot_add_a_server_is_told_before_the_page_of_the_vendor_opens() {
    let mut ws = window("limit");
    ws.limits.servers = ws.workspace.servers.len();
    assert!(opens(&mut ws, VmAct::Open("hetzner")).is_empty());
    assert_eq!((notice(&ws), ws.vm.step), (Some("azworkspace-limit-servers"), Step::List(None)));
    let mut ws = window("member");
    ws.workspace = sample_with_runners();
    ws.groups_ui.actor = ws.workspace.people.iter().find(|p| p.mail.as_ref().is_some_and(|mail| mail.local_part == "clara")).map(|p| p.id.clone());
    assert!(opens(&mut ws, VmAct::Open("hetzner")).is_empty());
    assert_eq!((notice(&ws), ws.vm.step), (Some("azworkspace-vmp-not-allowed"), Step::List(None)));
}

#[test]
fn the_key_is_made_on_the_way_and_is_the_same_for_the_next_vendor() {
    let mut ws = window("key");
    go(&mut ws, VmAct::Open("hetzner"));
    let first = ready_key(&ws);
    assert!(first.path.is_empty() && first.generated && first.public_line.is_some(), "{first:?}");
    go(&mut ws, VmAct::Back);
    go(&mut ws, VmAct::Open("vultr"));
    assert_eq!(ready_key(&ws), first);
    assert_eq!(read_pending(&ws.dir).map(|pending| pending.at), Some(MadeAt::Vendor("vultr".to_string())));
}

// ---- the address, and the way back ----

#[test]
fn the_server_goes_into_the_list_with_its_key_and_its_code_is_asked_for() {
    let mut ws = window("add");
    let before = ws.workspace.servers.len();
    go(&mut ws, VmAct::Open("hetzner"));
    let key = ready_key(&ws);
    go(&mut ws, VmAct::Next);
    go(&mut ws, VmAct::Add);
    assert_eq!((notice(&ws), ws.workspace.servers.len()), (Some("azworkspace-vmp-address-empty"), before));
    type_in(&mut ws, VmField::Address, "not an address");
    go(&mut ws, VmAct::Add);
    assert_eq!(ws.workspace.servers.len(), before, "{:?}", ws.notice);
    type_in(&mut ws, VmField::Address, " 203.0.113.20 ");
    go(&mut ws, VmAct::Add);
    let server = added(&ws).expect("the server").clone();
    assert_eq!((server.name.as_str(), server.host.as_str(), server.port, server.user.as_str()), ("Hetzner", "203.0.113.20", 22, "root"));
    assert_eq!((server.key.as_ref(), server.host_key.as_ref(), &server.roles), (Some(&key), None, &vec![ServerRole::Mail]));
    assert!(matches!(ws.sheet, Sheet::HostKey { changed: false, .. }));
    assert_eq!((read_pending(&ws.dir), &ws.vm.key), (None, &KeyState::NotMade), "the next server gets a key of its own");
    press(&mut ws, Act::ConfirmHostKey);
    assert!(added(&ws).is_some_and(|server| server.host_key.is_some()));
    finish(&mut ws);
    assert_eq!((ws.flows.begun(), ws.section, ws.server_open.as_ref()), (vec![], Section::Servers, Some(&server.id)));
}

#[test]
fn a_second_server_at_the_same_vendor_gets_another_name() {
    let mut ws = window("name");
    server_at(&mut ws, "hetzner", "203.0.113.20");
    press(&mut ws, Act::ConfirmHostKey);
    finish(&mut ws);
    go(&mut ws, VmAct::Start);
    assert_eq!(ws.vm.step, Step::List(None), "another server, from the beginning");
    server_at(&mut ws, "hetzner", "203.0.113.21");
    assert_eq!(added(&ws).map(|server| server.name.as_str()), Some("Hetzner 2"));
}

#[test]
fn back_loses_nothing_that_was_typed() {
    let mut ws = window("back");
    go(&mut ws, VmAct::Open("hetzner"));
    go(&mut ws, VmAct::Next);
    type_in(&mut ws, VmField::Address, "203.0.113.20");
    for _ in 0..3 {
        go(&mut ws, VmAct::Back);
    }
    assert!(matches!(ws.vm.step, Step::List(Some(Place::At(vendor))) if vendor.id == "hetzner"), "{:?}", ws.vm.step);
    go(&mut ws, VmAct::Next);
    go(&mut ws, VmAct::Next);
    assert_eq!((ws.vm.typed.get(VmField::Address), matches!(ws.vm.step, Step::Address(_))), ("203.0.113.20", true));
}

#[test]
fn a_server_that_is_not_mine_leaves_the_list_and_its_key_waits_for_the_right_address() {
    for refuse in [true, false] {
        let mut ws = window(&format!("not-mine-{refuse}"));
        let before = ws.workspace.servers.len();
        server_at(&mut ws, "hetzner", "203.0.113.20");
        let key = added(&ws).and_then(|server| server.key.clone()).expect("a key");
        // "This is not my server", or Back
        press(&mut ws, if refuse { Act::RefuseHostKey } else { Act::Vm(VmAct::Back) });
        assert_eq!((ws.workspace.servers.len(), &ws.sheet, ws.vm.typed.address.as_str()), (before, &Sheet::None, "203.0.113.20"));
        assert!(matches!(ws.vm.step, Step::Address(_)));
        assert_eq!((ready_key(&ws), read_pending(&ws.dir).map(|pending| pending.key)), (key.clone(), Some(key.clone())));
        type_in(&mut ws, VmField::Address, "203.0.113.21");
        go(&mut ws, VmAct::Add);
        assert_eq!(added(&ws).map(|server| (server.host.as_str(), server.key.as_ref())), Some(("203.0.113.21", Some(&key))));
        press(&mut ws, Act::ConfirmHostKey);
        go(&mut ws, VmAct::Back);
        assert_eq!(ws.workspace.servers.len(), before + 1, "a server that was confirmed stays");
    }
}

#[test]
fn a_server_of_ones_own_goes_with_a_key_that_was_pasted_or_with_the_one_of_the_app() {
    let mut ws = window("own");
    go(&mut ws, VmAct::Own);
    let of_app = ready_key(&ws);
    let own = KeyRef { generated: false, label: "mine".to_string(), ..crate::ws_e2e::made_key() };
    ws.vm.pasted = Some(own.clone());
    assert_eq!(key_of(&ws, Place::Own), Some(&of_app), "a password puts the key of the app there");
    go(&mut ws, VmAct::SignIn(SignIn::Key));
    assert_eq!(key_of(&ws, Place::Own), Some(&own));
    assert_eq!(key_of(&ws, Place::At(&VENDORS[0])), Some(&of_app), "a vendor gets the public half of the app's key");
    type_in(&mut ws, VmField::Address, "box.example.org");
    type_in(&mut ws, VmField::Name, "Office");
    type_in(&mut ws, VmField::Port, "99999");
    go(&mut ws, VmAct::Add);
    assert_eq!(notice(&ws), Some("azworkspace-ssh-port-invalid"));
    type_in(&mut ws, VmField::Port, "2222");
    go(&mut ws, VmAct::Add);
    let server = added(&ws).expect("the server");
    assert_eq!((server.name.as_str(), server.host.as_str(), server.port, server.key.as_ref()), ("Office", "box.example.org", 2222, Some(&own)));
    assert_eq!(ready_key(&ws), of_app, "the key of the app was used nowhere and waits");
}

// ---- leaving, and coming back ----

#[test]
fn cancel_asks_only_when_something_was_typed_and_keeps_the_key() {
    let mut ws = window("cancel");
    go(&mut ws, VmAct::Open("hetzner"));
    let key = ready_key(&ws);
    assert!(!loses(&ws));
    go(&mut ws, VmAct::Next);
    type_in(&mut ws, VmField::Address, "203.0.113.20");
    assert!(loses(&ws));
    press(&mut ws, Act::Flow(FlowAct::Discard(Flow::Server)));
    assert_eq!((ws.flows.begun(), ws.vm.step, loses(&ws)), (vec![], Step::List(None), false));
    assert_eq!(read_pending(&ws.dir).map(|pending| (pending.key, pending.at)), Some((key.clone(), MadeAt::Nowhere)));
    go(&mut ws, VmAct::Start);
    go(&mut ws, VmAct::Open("linode"));
    assert_eq!(ready_key(&ws), key, "it may be at a vendor already");
}

/// Five seconds in the background sign the person out. After the sign-in the person stands where they were.
#[test]
fn a_sign_out_keeps_the_step_the_texts_and_the_key_and_the_question_comes_back() {
    let mut ws = window("sign-out");
    go(&mut ws, VmAct::Open("hetzner"));
    go(&mut ws, VmAct::Next);
    type_in(&mut ws, VmField::Address, "203.0.113.20");
    let key = ready_key(&ws);
    ws.lock();
    go(&mut ws, VmAct::Load);
    assert_eq!((ws.flows.shown(), ws.vm.typed.address.as_str(), ready_key(&ws)), (Some(Flow::Server), "203.0.113.20", key));
    go(&mut ws, VmAct::Add);
    ws.lock();
    assert_eq!(ws.sheet, Sheet::None);
    go(&mut ws, VmAct::Load);
    assert!(crate::ws_vm_page::asks_code(&ws), "the question is there again: {:?}", ws.sheet);
}

#[test]
fn the_question_comes_back_when_the_flow_is_opened_again() {
    let mut ws = window("continue");
    server_at(&mut ws, "hetzner", "203.0.113.20");
    press(&mut ws, Act::Open(Section::Domains));
    assert_eq!((ws.flows.shown(), &ws.sheet), (None, &Sheet::None));
    press(&mut ws, Act::Flow(FlowAct::Continue(Flow::Server)));
    assert!(crate::ws_vm_page::asks_code(&ws));
}

#[test]
fn after_a_restart_the_flow_is_begun_at_its_vendor_with_its_key() {
    let mut before = window("restart");
    go(&mut before, VmAct::Open("vultr"));
    go(&mut before, VmAct::Role(Role::Pages));
    go(&mut before, VmAct::Back);
    go(&mut before, VmAct::Next);
    let key = ready_key(&before);
    // the next start: the same folder and the same key store
    let mut ws = Ws::with(before.dir.clone(), before.workspace.clone(), Limits::default(), before.services.clone(), None);
    go(&mut ws, VmAct::Load);
    assert_eq!((ws.flows.begun(), ws.flows.shown(), ws.vm.role), (vec![Flow::Server], None, Role::Pages));
    assert!(matches!(ws.vm.step, Step::Make(vendor) if vendor.id == "vultr"));
    assert_eq!(ready_key(&ws), key);
    // one that was cancelled does not come back
    press(&mut ws, Act::Flow(FlowAct::Discard(Flow::Server)));
    let mut ws = Ws::with(before.dir.clone(), before.workspace.clone(), Limits::default(), before.services.clone(), None);
    go(&mut ws, VmAct::Load);
    assert!(ws.flows.begun().is_empty());
}

#[test]
fn a_flow_that_another_page_opens_says_what_the_server_is_for() {
    let mut ws = window("role");
    press(&mut ws, Act::Flow(FlowAct::Discard(Flow::Server)));
    let mut out = Vec::new();
    open(&mut ws, Some(ServerRole::Runner), &mut out);
    assert_eq!((ws.vm.role, ws.vm.asks_role, ws.flows.shown(), out.is_empty()), (Role::Runner, AsksRole::No, Some(Flow::Server), true));
    // the button of the servers asks
    press(&mut ws, Act::Flow(FlowAct::Discard(Flow::Server)));
    press(&mut ws, Act::AddServerSheet);
    assert_eq!(ws.vm.asks_role, AsksRole::Yes);
    for role in [Role::Mail, Role::Pages, Role::Runner] {
        assert_eq!(role_of(server_role(role)), role);
    }
}

/// The setup of the mail has the whole window. Its button leads here, and the end leads back to it, with the server.
#[test]
fn the_setup_goes_on_with_the_server_and_stands_where_it_was_after_cancel() {
    let mut ws = window("setup");
    press(&mut ws, Act::Flow(FlowAct::Discard(Flow::Server)));
    let at_server = |ws: &mut Ws| {
        ws.onboarding_open = true;
        ws.workspace.onboarding = azworkspace_core::admin_model::Onboarding { page: Page::Server, furthest: Page::Server, ..Default::default() };
        press(ws, Act::AddServerSheet);
        assert_eq!((ws.onboarding_open, ws.flows.shown(), ws.vm.role, ws.vm.asks_role), (false, Some(Flow::Server), Role::Mail, AsksRole::No));
    };
    at_server(&mut ws);
    press(&mut ws, Act::Flow(FlowAct::Discard(Flow::Server)));
    assert_eq!((ws.onboarding_open, ws.workspace.onboarding.page, &ws.workspace.onboarding.server), (true, Page::Server, &None));
    at_server(&mut ws);
    server_at(&mut ws, "hetzner", "203.0.113.20");
    let id = ws.vm.added.clone();
    press(&mut ws, Act::ConfirmHostKey);
    finish(&mut ws);
    assert_eq!((ws.onboarding_open, ws.workspace.onboarding.page, &ws.workspace.onboarding.server), (true, Page::HostCheck, &id));
    // the next one is opened from the app
    ws.onboarding_open = false;
    go(&mut ws, VmAct::Start);
    go(&mut ws, VmAct::Own);
    press(&mut ws, Act::Flow(FlowAct::Discard(Flow::Server)));
    assert!(!ws.onboarding_open);
}

/// The setup that waits for a server takes one for mail, also when another page of the app opened the flow. A build machine is none.
#[test]
fn a_setup_that_waits_for_a_server_takes_the_one_for_mail() {
    for (role, takes) in [(Role::Mail, true), (Role::Runner, false)] {
        let mut ws = window(&format!("setup-waits-{takes}"));
        ws.workspace.onboarding = azworkspace_core::admin_model::Onboarding { page: Page::Server, furthest: Page::Server, ..Default::default() };
        go(&mut ws, VmAct::Role(role));
        server_at(&mut ws, "hetzner", "203.0.113.21");
        let id = ws.vm.added.clone();
        press(&mut ws, Act::ConfirmHostKey);
        finish(&mut ws);
        assert_eq!((ws.onboarding_open, ws.workspace.onboarding.page), (false, Page::Server));
        assert_eq!(ws.workspace.onboarding.server, id.filter(|_| takes), "{role:?}");
    }
}

// ---- a server that was made without the key ----

/// A server that one has already: the password is asked for with the address, and signs in once when the code is confirmed.
#[test]
fn a_server_with_a_password_is_added_without_a_look_at_a_key() {
    let mut ws = window("password");
    go(&mut ws, VmAct::Own);
    assert_eq!((ws.vm.step, sign_in_of(&ws, Place::Own)), (Step::Address(Place::Own), SignIn::Password));
    let before = ws.workspace.servers.len();
    type_in(&mut ws, VmField::Address, "203.0.113.47");
    go(&mut ws, VmAct::Add);
    assert_eq!((notice(&ws), ws.workspace.servers.len()), (Some("azworkspace-vmp-password-empty"), before));
    type_password(&mut ws, "kestrel-7");
    assert!(loses(&ws));
    go(&mut ws, VmAct::Add);
    assert_eq!(ws.ssh_ui.drafts.password, "kestrel-7", "nobody gets it before the code is confirmed");
    assert!(matches!(ws.sheet, Sheet::HostKey { changed: false, .. }), "{:?} {:?} {:?}", ws.sheet, ws.notice, added(&ws).map(|server| &server.host_key));
    press(&mut ws, Act::ConfirmHostKey);
    assert_eq!((notice(&ws), ws.ssh_ui.drafts.password.as_str()), (Some("azworkspace-first-login-done"), ""));
    assert_eq!(added(&ws).map(lets_in), Some(LetsIn::Yes), "it was looked at with the key");
    let id = ws.vm.added.clone();
    finish(&mut ws);
    assert_eq!((ws.flows.begun(), &ws.server_open), (vec![], &id));
}

#[test]
fn a_password_that_was_refused_can_be_typed_again_on_the_same_page() {
    let mut ws = window("refused");
    server_at(&mut ws, "netcup", "203.0.113.20");
    assert_eq!(added(&ws).map(lets_in), Some(LetsIn::NotAsked));
    press(&mut ws, Act::ConfirmHostKey);
    let id = ws.vm.added.clone().expect("a server");
    let answer = |key: &str| KeyAnswer::FirstLogin { server: id.clone(), result: Err(Words::new(key).arg("host", "203.0.113.20").arg("user", "root")) };
    for key in ["azworkspace-ssh-password-refused", "azworkspace-ssh-password-expired"] {
        let _next = crate::ws_key_work::apply(&mut ws, answer(key));
        assert_eq!(added(&ws).map(lets_in), Some(LetsIn::Refused), "{key}");
        go(&mut ws, VmAct::Next);
        assert!(matches!(ws.vm.step, Step::Look(_)), "nothing goes on before the server lets the app in");
    }
    let _next = crate::ws_key_work::apply(&mut ws, answer("azworkspace-ssh-unreachable"));
    assert_eq!(added(&ws).map(lets_in), Some(LetsIn::NotReached));
    go(&mut ws, VmAct::LogIn);
    assert_eq!(notice(&ws), Some("azworkspace-vmp-password-empty"));
    type_password(&mut ws, "kestrel-7");
    go(&mut ws, VmAct::LogIn);
    assert_eq!((added(&ws).map(lets_in), ws.ssh_ui.drafts.password.as_str()), (Some(LetsIn::Yes), ""));
}

#[test]
fn a_password_is_gone_after_a_sign_out_and_after_cancel() {
    let mut ws = window("password-goes");
    go(&mut ws, VmAct::Own);
    type_password(&mut ws, "kestrel-7");
    ws.lock();
    assert_eq!(ws.ssh_ui.drafts.password, "");
    type_password(&mut ws, "kestrel-7");
    press(&mut ws, Act::Flow(FlowAct::Discard(Flow::Server)));
    assert_eq!(ws.ssh_ui.drafts.password, "");
}

// ---- what the server is for ----

#[test]
fn the_programs_of_the_ticked_tasks_are_put_on_the_server_on_the_page() {
    let mut ws = window("tasks");
    go(&mut ws, VmAct::Role(Role::Pages));
    server_at(&mut ws, "hetzner", "203.0.113.20");
    press(&mut ws, Act::ConfirmHostKey);
    go(&mut ws, VmAct::Next);
    let id = ws.vm.added.clone().expect("a server");
    assert_eq!((&ws.vm.tasks, missing(&ws)), (&vec![ServerRole::Pages], vec![Program::Azproxy]));
    go(&mut ws, VmAct::Task(ServerRole::Runner));
    go(&mut ws, VmAct::Task(ServerRole::Mail));
    go(&mut ws, VmAct::Install);
    assert!(!ws.workspace.has_program(&id, Program::Azproxy) && crate::ws_sheet::is_open(&ws), "the new server is locked down first");
    crate::ws_orders::ws_orders_test::locked(&mut ws, &id);
    assert!(ws.workspace.has_program(&id, Program::Azproxy) && ws.workspace.has_program(&id, Program::Azci));
    assert_eq!((&ws.sheet, missing(&ws)), (&Sheet::None, vec![]), "the steps stand on the page");
    go(&mut ws, VmAct::Task(ServerRole::Mail));
    go(&mut ws, VmAct::Done);
    let server = ws.workspace.server(&id).expect("the server");
    assert_eq!(server.roles, [ServerRole::Pages, ServerRole::Runner], "what is not ticked and not there is no task of it");
    assert_eq!((ws.flows.begun(), ws.server_open.as_ref()), (vec![], Some(&id)));
}

#[test]
fn a_server_is_for_what_the_person_wants_to_do_until_somebody_says_it() {
    use azworkspace_core::wants::Wants;

    for (wants, role) in [(Wants::of(&[Want::Website]), Role::Pages), (Wants::of(&[Want::Software]), Role::Pages), (Wants::of(&[Want::Office]), Role::Mail), (Wants::default(), Role::Mail)] {
        let mut ws = window(&format!("usual-{role:?}-{}", wants.is_open()));
        press(&mut ws, Act::Flow(FlowAct::Discard(Flow::Server)));
        ws.workspace.wants = wants;
        go(&mut ws, VmAct::Start);
        assert_eq!(ws.vm.role, role);
    }
}

// ---- the servers and the tokens of an earlier version ----

#[test]
fn a_token_that_was_kept_only_to_order_is_taken_out_and_the_person_is_told_once() {
    use azworkspace_core::vm::token::entry_name;

    let mut ws = window("sweep");
    ws.services.keyring.set(&entry_name(ProviderId::Vultr), "a-token-of-an-earlier-version").expect("kept");
    go(&mut ws, VmAct::Load);
    assert_eq!((notice(&ws), ws.services.keyring.get(&entry_name(ProviderId::Vultr))), (Some("azworkspace-vmp-token-removed"), Ok(None)));
    assert_eq!(ws.activity.iter().filter(|line| line.words.key == "azworkspace-vmp-token-removed").count(), 1);
    assert!(!format!("{:?} {:?}", ws.notice, ws.activity).contains("a-token-of-an-earlier-version"));
    ws.notice = None;
    go(&mut ws, VmAct::Load);
    assert_eq!(notice(&ws), None);
    // one that can still end a server stays
    earlier(&mut ws, ProviderId::Hetzner, 1, VmState::Ready).expect("a server");
    assert_eq!((notice(&ws), ws.services.keyring.get(&entry_name(ProviderId::Hetzner)).expect("answers").is_some()), (None, true));
}

#[test]
fn the_timer_reads_once_after_a_sign_in_and_a_sample_run_never_does_it_by_itself() {
    let mut ws = window("due");
    ws.vm.loaded = false;
    assert_eq!(due(&ws), None, "a sample run asks for nothing");
    ws.services.sample_dns = None;
    assert_eq!(due(&ws), ws.services.keys_ready().then_some(VmAct::Load));
    ws.running = 1;
    assert_eq!(due(&ws), None, "not while something runs");
    ws.running = 0;
    ws.vm.loaded = true;
    assert_eq!(due(&ws), None);
}

#[test]
fn the_name_of_a_deleted_server_is_a_line_until_dns_has_it_no_more() {
    let _words = crate::l10n::in_english();
    let mut ws = window("leftover");
    ws.workspace = azworkspace_core::admin_model::sample();
    let id = ws.workspace.domains.iter().find_map(|domain| domain.mail_server.clone()).expect("the sample has a mail server");
    ws.workspace.server_mut(&id).expect("the server").ipv4 = Some("203.0.113.7".to_string());
    press(&mut ws, Act::RemoveServer(id));
    let left = ws.workspace.leftovers.first().expect("its name is written down").clone();
    assert!(lines(&ws).is_empty(), "nobody looked yet");
    let is_due = |ws: &mut Ws, now: u64| {
        let sample = ws.services.sample_dns.take();
        let due = names_due(ws, now);
        ws.services.sample_dns = sample;
        due
    };
    assert!(is_due(&mut ws, 1_800_000_000), "at once, and not in four hours");
    ws.services.connect_dns = Arc::new(StaticDns::new().with(&left.name, Kind::A, &["203.0.113.7"]));
    go(&mut ws, VmAct::LookNames);
    let found = lines(&ws);
    let line = found.iter().find(|line| line.words.get("name") == Some(left.name.as_str())).expect("a line");
    assert_eq!((line.level, &line.place), (Level::Fail, &ws_lines::Place::Domain(left.zone.clone().expect("its domain"))));
    assert!(!is_due(&mut ws, azul_appkit::update::unix_now()));
    ws.services.connect_dns = Arc::new(StaticDns::new());
    go(&mut ws, VmAct::LookNames);
    assert!(lines(&ws).is_empty() && ws.workspace.leftovers.is_empty());
}

/// Nothing in the app may start a bill: the sources of the pages and of the work know one call to a provider, the delete.
#[test]
fn no_source_of_the_flow_can_order() {
    for source in [include_str!("ws_vm_picker.rs"), include_str!("ws_vm_page.rs"), include_str!("ws_vm_sheets.rs"), include_str!("ws_vm_jobs.rs"), include_str!("ws_vm_delete.rs")] {
        for word in ["Method::Post", "HttpCall", "::create(&api", "api.place("] {
            assert!(!source.contains(word), "{word}");
        }
    }
    assert_eq!(include_str!("ws_vm_jobs.rs").matches("ServerApi::production(").count(), 1, "the delete");
}

#[test]
fn the_check_of_a_server_that_was_added_stands_on_the_page() {
    let mut ws = window("checks");
    server_at(&mut ws, "hetzner", "203.0.113.20");
    press(&mut ws, Act::ConfirmHostKey);
    let server = added(&ws).expect("the server");
    assert!(!server.checks.is_empty() && server.checks.iter().all(|check| check.level != Level::Fail), "{:?}", server.checks);
    assert_eq!(lets_in(server), LetsIn::Yes);
}
