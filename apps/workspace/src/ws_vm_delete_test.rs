//! Ending a server, from the button to the account of a simulator. No test reaches a real provider.

use std::path::PathBuf;

use azul_storage::transport::Method;
use azworkspace_core::{
    admin_model::Workspace,
    limits::Limits,
    vm::{lights::Role, model::ProviderId, order::VmState},
};

use super::*;
use crate::{
    ws::Services,
    ws_e2e::press,
    ws_e2e_vm::{confirmation_of, sim_of, start},
};

/// A window whose order at `provider` is through: the server is made and among the servers.
fn with_server(name: &str, provider: ProviderId) -> (Ws, VmIntent) {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None);
    start(&mut ws, &format!("end-{name}"), Role::Pages);
    confirmation_of(&mut ws, provider);
    let words = ws.vm.confirm.as_ref().expect("an order").shown();
    press(&mut ws, act(VmAct::Order(words)));
    let intent = ws.vm.made.last().expect("an order in the journal").clone();
    assert_eq!(intent.state, VmState::Ready);
    assert!(server_of(&ws, &intent).is_some());
    (ws, intent)
}

fn shown_of(intent: &VmIntent) -> ShownDelete {
    DeleteOrder::from_intent(intent).unwrap().shown()
}

fn state(ws: &Ws, seq: u64) -> VmState {
    super::intent(ws, seq).unwrap().state
}

fn deletes(ws: &Ws, provider: ProviderId) -> usize {
    sim_of(ws, provider).unwrap().calls().iter().filter(|(method, path)| *method == Method::Delete && !path.contains("key")).count()
}

fn notice(ws: &Ws) -> &str {
    ws.notice.as_ref().map_or("", |words| words.key.as_str())
}

#[test]
fn a_server_is_ended_at_every_provider_after_its_name_was_typed() {
    for provider in [ProviderId::Hetzner, ProviderId::Vultr, ProviderId::DigitalOcean, ProviderId::Linode] {
        let (mut ws, intent) = with_server(&format!("all-{}", provider.display()), provider);
        let servers = ws.workspace.servers.len();
        assert_eq!(sim_of(&ws, provider).unwrap().servers().len(), 1);
        press(&mut ws, act(VmAct::AskEnd(intent.seq)));
        assert_eq!(ws.sheet, Sheet::Vm(VmSheet::End { seq: intent.seq }));
        // the button alone does nothing: the name is typed first
        press(&mut ws, act(VmAct::End(shown_of(&intent))));
        assert_eq!((notice(&ws), deletes(&ws, provider)), ("azworkspace-vmp-end-type", 0));
        ws.drafts.vm_end_name = format!(" {} ", intent.name);
        press(&mut ws, act(VmAct::End(shown_of(&intent))));
        assert_eq!((deletes(&ws, provider), state(&ws, intent.seq)), (1, VmState::Deleted), "{provider:?}: {:?}", ws.notice);
        assert!(sim_of(&ws, provider).unwrap().servers().is_empty(), "{provider:?} bills nothing any more");
        assert_eq!(ws.workspace.servers.len(), servers - 1, "it is no server of the workspace any more");
        assert_eq!((notice(&ws), &ws.sheet, ws.vm.ending, ws.running), ("azworkspace-vmp-ended", &Sheet::None, None, 0));
        // nothing is left to press, and a press of the old sheet sends nothing
        assert!(!endable(super::intent(&ws, intent.seq).unwrap()));
        press(&mut ws, act(VmAct::End(shown_of(&intent))));
        assert_eq!(deletes(&ws, provider), 1);
    }
}

#[test]
fn an_answer_that_was_lost_keeps_the_order_and_the_second_try_ends_it() {
    let _words = crate::l10n::in_english();
    let provider = ProviderId::Hetzner;
    let (mut ws, intent) = with_server("lost", provider);
    let id = intent.server_id.clone().unwrap();
    // the provider deletes the server, and its answer never arrives
    sim_of(&ws, provider).unwrap().fail_after_work(Method::Delete, &id, 1, 500);
    press(&mut ws, act(VmAct::AskEnd(intent.seq)));
    ws.drafts.vm_end_name = intent.name.clone();
    press(&mut ws, act(VmAct::End(shown_of(&intent))));
    assert_eq!((notice(&ws), state(&ws, intent.seq)), ("azworkspace-vmp-end-failed", VmState::Deleting));
    assert!(server_of(&ws, &intent).is_some(), "the server stays in the workspace until the provider says it is gone");
    assert!(endable(super::intent(&ws, intent.seq).unwrap()));
    assert_eq!(ws.drafts.vm_end_name, intent.name, "nobody types it twice");
    press(&mut ws, act(VmAct::End(shown_of(&intent))));
    assert_eq!((notice(&ws), state(&ws, intent.seq)), ("azworkspace-vmp-ended", VmState::Deleted));
    assert!(server_of(&ws, &intent).is_none());
}

#[test]
fn a_sheet_that_shows_another_server_and_a_member_who_may_not_send_nothing() {
    let provider = ProviderId::Hetzner;
    let (mut ws, intent) = with_server("other", provider);
    press(&mut ws, act(VmAct::AskEnd(intent.seq)));
    ws.drafts.vm_end_name = intent.name.clone();
    press(&mut ws, act(VmAct::End(ShownDelete { address: "192.0.2.9".to_string(), ..shown_of(&intent) })));
    assert_eq!((notice(&ws), deletes(&ws, provider)), ("azworkspace-vm-end-mismatch", 0));
    // the sheet of another order: what was typed is gone with it
    press(&mut ws, act(VmAct::AskEnd(99)));
    press(&mut ws, act(VmAct::End(shown_of(&intent))));
    assert_eq!((notice(&ws), deletes(&ws, provider)), ("azworkspace-vmp-end-none", 0));
    ws.workspace = azworkspace_core::runners_sample::sample_with_runners();
    ws.groups_ui.actor = ws.workspace.people.iter().find(|p| p.mail.as_ref().is_some_and(|mail| mail.local_part == "clara")).map(|p| p.id.clone());
    press(&mut ws, act(VmAct::AskEnd(intent.seq)));
    assert_eq!((notice(&ws), deletes(&ws, provider)), ("azworkspace-vmp-end-not-allowed", 0));
    // also not past the sheet that she is not shown
    ws.drafts.vm_end_name = intent.name.clone();
    press(&mut ws, act(VmAct::End(shown_of(&intent))));
    assert_eq!(deletes(&ws, provider), 0, "a member who may not deletes no server: {:?}", ws.notice);
}

#[test]
fn a_server_that_was_not_ordered_here_has_no_such_button() {
    let (ws, intent) = with_server("foreign", ProviderId::Hetzner);
    let mine = server_of(&ws, &intent).unwrap().clone();
    assert_eq!(order_of(&ws, &mine).map(|found| found.seq), Some(intent.seq));
    let foreign = Server { id: "srv-foreign".to_string(), host: "192.0.2.200".to_string(), order: None, ..mine };
    assert!(order_of(&ws, &foreign).is_none());
}

#[test]
fn a_token_of_another_project_ends_nothing_and_the_person_can_close_the_order() {
    let provider = ProviderId::Hetzner;
    let (mut ws, intent) = with_server("project", provider);
    let id = intent.server_id.clone().unwrap();
    let not_found = serde_json::json!({ "error": { "code": "not_found", "message": "server not found" } });
    sim_of(&ws, provider).unwrap().reject_next(Method::Delete, &id, 1, 404, &not_found);
    press(&mut ws, act(VmAct::AskEnd(intent.seq)));
    press(&mut ws, act(VmAct::Gone(intent.seq)));
    assert_eq!(state(&ws, intent.seq), VmState::Ready, "nobody asked the provider yet");
    ws.drafts.vm_end_name = intent.name.clone();
    press(&mut ws, act(VmAct::End(shown_of(&intent))));
    assert_eq!((notice(&ws), state(&ws, intent.seq)), ("azworkspace-vm-end-not-known", VmState::Ready));
    assert!(server_of(&ws, &intent).is_some(), "it may go on and cost money");
    assert_eq!(ws.sheet, Sheet::Vm(VmSheet::End { seq: intent.seq }));
    press(&mut ws, act(VmAct::Gone(intent.seq)));
    assert_eq!((notice(&ws), state(&ws, intent.seq)), ("azworkspace-vmp-ended", VmState::Deleted));
    assert!(server_of(&ws, &intent).is_none());
}

#[test]
fn an_address_that_belongs_to_another_server_now_finds_the_right_one() {
    let (mut ws, first) = with_server("address", ProviderId::Hetzner);
    let mine = server_of(&ws, &first).unwrap().id.clone();
    // the first server went away at the provider, and the address came back with another order
    ws.workspace.remove_server(&mine);
    let second = VmIntent { seq: first.seq + 1, name: "azlin-other".to_string(), ..first.clone() };
    ws.vm.made.push(second.clone());
    let new = azworkspace_core::admin_model::NewServer { name: "By hand".to_string(), host: first.ipv4.clone().unwrap(), port: 22, user: "root".to_string(), roles: vec![azworkspace_core::admin_model::ServerRole::Pages] };
    let by_hand = ws.workspace.add_server(new, &ws.limits.clone()).unwrap().id;
    assert!(server_of(&ws, &first).is_none() && server_of(&ws, &second).is_none(), "a server that was added by hand came from no order");
    ws.workspace.server_mut(&by_hand).unwrap().order = Some(second.seq);
    assert!(server_of(&ws, &first).is_none());
    assert_eq!(server_of(&ws, &second).map(|s| s.id.clone()), Some(by_hand));
}

#[test]
fn every_server_that_may_cost_money_stays_on_the_page() {
    let (mut ws, first) = with_server("many", ProviderId::Hetzner);
    for n in 1..=7 {
        ws.vm.made.push(VmIntent { seq: first.seq + n, state: VmState::Deleted, ..first.clone() });
    }
    assert!(crate::ws_vm_page::shown_orders(&ws).iter().any(|i| i.seq == first.seq));
    assert_eq!(crate::ws_vm_page::shown_orders(&ws).len(), 6);
}
