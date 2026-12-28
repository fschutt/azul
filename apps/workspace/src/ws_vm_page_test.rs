//! What stands on the pages of "Add server", on a desktop and on a phone. The ids are the ones of the scenes.

use std::path::PathBuf;

use azul_appkit::azlin_config::AzlinConfig;
use azworkspace_core::{admin_model::Workspace, limits::Limits, vm::{model::ProviderId, vendors::{PageLanguage, VENDORS}}};

use super::*;
use crate::{
    has_id,
    ws::Services,
    ws_e2e::press as push,
    ws_e2e_vm::{earlier, server_at, start},
};

fn app() -> RefAny {
    RefAny::new(())
}

/// A window on "Add server" (the scene's own folder, named by the test).
fn manager(name: &str, role: Role) -> Manager {
    let (config, _) = AzlinConfig::parse("{}");
    let mut m = Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), config.updates);
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None);
    start(&mut ws, &format!("test-page-{name}"), role);
    m.ws = ws;
    m
}

/// The flow as it stands in the window, with its frame.
fn drawn(m: &Manager) -> Dom {
    ws_flow::on_show(m, &app()).expect("the flow is shown")
}

#[test]
fn every_vendor_has_a_price_two_lights_and_one_button_and_the_sort_order_is_on_the_page() {
    let _words = crate::l10n::in_english();
    for phone in [false, true] {
        for role in [Role::Mail, Role::Pages, Role::Runner] {
            let mut m = manager("list", role);
            m.ws.phone = phone;
            let dom = drawn(&m);
            assert_eq!(has_id(&dom, "workspace-vendor-role"), m.ws.vm.asks_role == AsksRole::Yes);
            for id in ["workspace-flow-server", "workspace-vendor-role", "workspace-vendor-sort", "workspace-vendor-you-pay", "workspace-vendor-read-on", "workspace-vendor-own", "workspace-flow-cancel", "workspace-flow-main"] {
                assert!(has_id(&dom, id), "{role:?}, phone {phone}: {id}");
            }
            assert!(!has_id(&dom, "workspace-flow-back"), "nothing is before the list");
            for vendor in &VENDORS {
                let is_shown = vendor.first != FirstWay::Windows || role == Role::Runner;
                assert_eq!(has_id(&dom, &format!("workspace-vendor-{}", vendor.id)), is_shown, "{role:?}: websites and mail need Linux");
                if !is_shown {
                    continue;
                }
                for id in [format!("workspace-vendor-{}", vendor.id), format!("workspace-vendor-open-{}", vendor.id), format!("workspace-vendor-help-{}-in", vendor.id), format!("workspace-vendor-help-{}-out", vendor.id)] {
                    assert!(has_id(&dom, &id), "{role:?}: {id}");
                }
            }
        }
    }
}

#[test]
fn the_list_stands_in_the_order_the_person_chose() {
    let _words = crate::l10n::in_english();
    let mut m = manager("sort", Role::Mail);
    let ids = |m: &Manager| list::lines(m.ws.vm.role, sort_of(&m.ws), &|id| crate::ws_vm_measured::probe_of(&m.ws, id)).iter().map(|line| line.vendor.id).collect::<Vec<_>>();
    let by_mail = ids(&m);
    assert_eq!(sort_of(&m.ws), Sort::Network, "for a mail server, who lets mail out first stands at the top");
    push(&mut m.ws, act(VmAct::SortBy(Sort::Price)));
    let by_price = ids(&m);
    assert_ne!(by_mail, by_price);
    push(&mut m.ws, act(VmAct::SortBy(Sort::Name)));
    let by_name = ids(&m);
    assert_ne!(by_price, by_name);
    let mut sorted = by_name.clone();
    sorted.sort_by_key(|id| azworkspace_core::vm::vendors::vendor(id).map(|vendor| vendor.name.to_lowercase()));
    assert_eq!(by_name, sorted);
}

#[test]
fn a_list_for_a_mail_server_says_at_the_name_when_the_vendor_lets_mail_out() {
    let _words = crate::l10n::in_english();
    for role in [Role::Mail, Role::Pages, Role::Runner] {
        let mut m = manager("mail-out", role);
        let dom = drawn(&m);
        for vendor in &VENDORS {
            // a Windows server cannot be the mail server: it is not in that list
            let says = role == Role::Mail && vendor.first != FirstWay::Windows;
            assert_eq!(has_id(&dom, &format!("workspace-vendor-mail-{}", vendor.id)), says, "{role:?}: {}", vendor.id);
        }
        push(&mut m.ws, act(VmAct::Open("hetzner")));
        assert_eq!(has_id(&drawn(&m), "workspace-vendor-mail-hetzner"), role == Role::Mail, "{role:?}: again on the page where the person goes to the vendor");
    }
}

#[test]
fn next_waits_until_a_vendor_was_opened_and_the_page_has_its_steps_and_the_key() {
    let _words = crate::l10n::in_english();
    for vendor in &VENDORS {
        let mut m = manager(&format!("make-{}", vendor.id), Role::Mail);
        assert!(matches!(flow_page(&m, &app()).main, Main::Held { .. }), "nothing was chosen");
        push(&mut m.ws, act(VmAct::Open(vendor.id)));
        let dom = drawn(&m);
        for id in ["workspace-vendor-steps", "workspace-flow-back", "workspace-flow-main"] {
            assert!(has_id(&dom, id), "{}: {id}", vendor.id);
        }
        assert_eq!(has_id(&dom, "workspace-key-copy"), vendor.first != FirstWay::Windows, "{}: a Windows server gets no key", vendor.id);
        let steps = steps_of(vendor);
        assert_eq!(steps.len(), vendor.steps.len());
        for step in &steps {
            assert!(!step.contains("azworkspace-") && !step.contains("{$"), "{}: {step}", vendor.id);
        }
        assert!(steps.iter().any(|step| step.contains(vendor.button(PageLanguage::English)) || vendor.first == FirstWay::NotSaid), "{}: the button that orders is named", vendor.id);
        push(&mut m.ws, act(VmAct::Next));
        let mails = matches!(vendor.first, FirstWay::Password { .. });
        assert_eq!(has_id(&drawn(&m), "workspace-server-host"), vendor.first != FirstWay::Windows);
        assert_eq!(has_id(&drawn(&m), "workspace-vendor-password"), mails, "{}", vendor.id);
        assert_eq!(has_id(&drawn(&m), "workspace-first-login-password"), mails, "{}", vendor.id);
    }
}

#[test]
fn every_text_of_a_vendor_has_words() {
    let _words = crate::l10n::in_english();
    for vendor in &VENDORS {
        for text in country_names(vendor).into_iter().chain([size_of(&vendor.plan), terms(&vendor.plan)]) {
            assert!(!text.contains("azworkspace-"), "{}: {text}", vendor.id);
        }
    }
    assert!(!read_on().contains("azworkspace-"));
}

#[test]
fn a_key_that_was_not_made_says_why_and_can_be_made_again() {
    let _words = crate::l10n::in_english();
    let mut m = manager("no-key", Role::Mail);
    push(&mut m.ws, act(VmAct::Own));
    m.ws.vm.key = KeyState::Failed(azworkspace_core::words::Words::new("azworkspace-vmp-no-key"));
    let dom = drawn(&m);
    assert!(has_id(&dom, "workspace-vendor-key-failed") && has_id(&dom, "workspace-vendor-key-again") && !has_id(&dom, "workspace-key-copy"));
    m.ws.vm.key = KeyState::Making;
    push(&mut m.ws, act(VmAct::SignIn(SignIn::Key)));
    assert!(has_id(&drawn(&m), "workspace-vendor-key-wait"));
}

#[test]
fn a_server_of_ones_own_may_take_a_key_of_ones_own() {
    let _words = crate::l10n::in_english();
    let mut m = manager("own", Role::Mail);
    push(&mut m.ws, act(VmAct::Own));
    assert!(has_id(&drawn(&m), "workspace-first-login-password") && !has_id(&drawn(&m), "workspace-key-paste"), "with a password nobody needs a key");
    push(&mut m.ws, act(VmAct::SignIn(SignIn::Key)));
    assert!(has_id(&drawn(&m), "workspace-key-paste") && !has_id(&drawn(&m), "workspace-first-login-password"));
    m.ws.vm.pasted = Some(KeyRef { generated: false, ..crate::ws_e2e::made_key() });
    let dom = drawn(&m);
    assert!(has_id(&dom, "workspace-key-make") && !has_id(&dom, "workspace-key-paste"));
}

#[test]
fn the_user_and_the_port_are_out_of_sight_until_somebody_wants_them() {
    let _words = crate::l10n::in_english();
    let mut m = manager("more", Role::Mail);
    push(&mut m.ws, act(VmAct::Own));
    let dom = drawn(&m);
    assert!(has_id(&dom, "workspace-server-advanced") && !has_id(&dom, "workspace-server-port"));
    push(&mut m.ws, act(VmAct::More));
    let dom = drawn(&m);
    assert!(has_id(&dom, "workspace-server-port") && has_id(&dom, "workspace-server-user"));
}

#[test]
fn the_code_of_the_server_stands_on_the_page_and_the_main_button_waits_for_the_answer() {
    let _words = crate::l10n::in_english();
    let mut m = manager("code", Role::Mail);
    server_at(&mut m.ws, "hetzner", "203.0.113.20");
    assert!(asks_code(&m.ws) && !crate::ws_sheet::is_open(&m.ws), "no sheet lies over the flow");
    let dom = drawn(&m);
    for id in ["workspace-hostkey", "workspace-hostkey-yes", "workspace-hostkey-no", "workspace-flow-back"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-flow-cancel"), "the server is in the list");
    assert!(matches!(flow_page(&m, &app()).main, Main::Held { .. }));
    push(&mut m.ws, Act::ConfirmHostKey);
    let page = flow_page(&m, &app());
    assert!(matches!(page.main, Main::Go { .. }) && page.back.is_none(), "it is the right server");
    assert!(!has_id(&drawn(&m), "workspace-hostkey"));
}

#[test]
fn a_server_that_refuses_is_asked_for_its_password_and_one_that_lets_the_app_in_for_its_tasks() {
    let _words = crate::l10n::in_english();
    let mut m = manager("tasks", Role::Pages);
    server_at(&mut m.ws, "netcup", "203.0.113.20");
    push(&mut m.ws, Act::ConfirmHostKey);
    let id = m.ws.vm.added.clone().expect("a server");
    let checks = std::mem::take(&mut m.ws.workspace.server_mut(&id).expect("the server").checks);
    let refused = azworkspace_core::words::Words::new("azworkspace-ssh-password-refused").arg("host", "203.0.113.20").arg("user", "root");
    m.ws.workspace.server_mut(&id).expect("the server").checks = vec![crate::ws_jobs::no_connection(refused)];
    let dom = drawn(&m);
    assert!(has_id(&dom, "workspace-first-login-password") && !has_id(&dom, "workspace-server-check-connect-fix"), "one way to do it on the page");
    assert!(matches!(flow_page(&m, &app()).main, Main::Go { press: Press::Act(on), .. } if *on == act(VmAct::LogIn)));
    m.ws.workspace.server_mut(&id).expect("the server").checks = checks;
    push(&mut m.ws, act(VmAct::Next));
    let dom = drawn(&m);
    for task in ["workspace-task-pages", "workspace-task-runner", "workspace-task-mail"] {
        assert!(has_id(&dom, task), "{task}");
    }
    let page = flow_page(&m, &app());
    assert_eq!((page.step, page.steps.len()), (4, 5));
    assert!(matches!(page.main, Main::Go { press: Press::Act(on), .. } if *on == act(VmAct::Install)));
    push(&mut m.ws, act(VmAct::Install));
    assert!(has_id(&drawn(&m), "workspace-program-done"));
    assert!(matches!(flow_page(&m, &app()).main, Main::Go { press: Press::Act(on), .. } if *on == act(VmAct::Done)));
}

#[test]
fn a_server_that_left_the_list_meanwhile_leaves_a_page_with_a_way_out() {
    let _words = crate::l10n::in_english();
    let mut m = manager("gone", Role::Mail);
    server_at(&mut m.ws, "hetzner", "203.0.113.20");
    let id = m.ws.vm.added.clone().expect("a server");
    push(&mut m.ws, Act::RemoveServer(id));
    m.ws.sheet = Sheet::None;
    assert!(has_id(&drawn(&m), "workspace-server-gone"));
    assert!(matches!(flow_page(&m, &app()).main, Main::Go { .. }));
}

#[test]
fn the_servers_of_an_earlier_version_can_be_ended_on_the_page_of_the_servers() {
    let _words = crate::l10n::in_english();
    let mut m = manager("earlier", Role::Pages);
    // one with a row, one whose answer was lost, and one that costs nothing any more
    let mine = earlier(&mut m.ws, ProviderId::Hetzner, 1, VmState::Ready).expect("a server");
    earlier(&mut m.ws, ProviderId::Linode, 2, VmState::Unknown).expect("a server");
    earlier(&mut m.ws, ProviderId::Vultr, 3, VmState::Deleted).expect("a server");
    assert!(server_of(&m.ws, &mine).is_some());
    let dom = crate::ws_servers::page(&m.ws, &app());
    assert!(azul_appkit::commands::offered(&dom).iter().any(|id| id == "workspace-order-end-1") && !has_id(&dom, "workspace-order-made-1"), "on its row");
    assert!(has_id(&dom, "workspace-order-made-2") && has_id(&dom, "workspace-order-end-2"));
    assert!(!has_id(&dom, "workspace-order-made-3") && !has_id(&dom, "workspace-order-end-3"));
}

/// A Windows server gets one line, once a server of the workspace is in the network that it can join.
#[test]
fn a_windows_server_gets_one_line_to_paste() {
    use azworkspace_core::{admin_model::ServerRole, installs::ProgramRecord, mesh::MeshBackend, mesh_fake::FakeMesh};
    let _words = crate::l10n::in_english();
    let mut m = manager("windows", Role::Runner);
    push(&mut m.ws, act(VmAct::Own));
    push(&mut m.ws, act(VmAct::SignIn(SignIn::Windows)));
    let dom = drawn(&m);
    assert!(crate::ws_vm_picker::shows_windows(&m.ws) && has_id(&dom, "workspace-windows-why-not"));
    assert!(!has_id(&dom, "workspace-windows-line") && !has_id(&dom, "workspace-server-host"));

    m.ws.mesh_ui.rules = FakeMesh::sample(0).rules().unwrap();
    let new = azworkspace_core::admin_model::NewServer { name: "Build".to_string(), host: "203.0.113.20".to_string(), port: 22, user: "root".to_string(), roles: vec![ServerRole::Runner] };
    let id = m.ws.workspace.add_server(new, &Limits::default()).unwrap().id;
    m.ws.workspace.server_mut(&id).unwrap().programs = vec![ProgramRecord { program: Program::Azci, name: "build-server".to_string(), version: "azci 0.2.0".to_string(), at: 1 }];
    assert!(has_id(&drawn(&m), "workspace-windows-line") && has_id(&drawn(&m), "workspace-windows-copy"));
    let line = crate::ws_vm_picker::windows_line(&m.ws).unwrap();
    assert!(line.contains("--join example.org --at 9c8a62b5") && line.ends_with("@203.0.113.20:7477 --name windows"), "{line}");
    m.ws.vm.typed.name = "a; calc".to_string();
    assert!(has_id(&drawn(&m), "workspace-windows-why-not"), "nothing but a name gets into the line");

    let servers = m.ws.workspace.servers.len();
    push(&mut m.ws, act(VmAct::Done));
    assert_eq!((m.ws.flows.begun(), m.ws.workspace.servers.len()), (vec![], servers), "it asks to join by itself");
}

/// A server that takes keys only is not asked for a password again: the key to put there is shown.
#[test]
fn a_server_that_takes_keys_only_shows_the_key() {
    use crate::ws_key_work::KeyAnswer;
    let _words = crate::l10n::in_english();
    let mut m = manager("keys-only", Role::Mail);
    server_at(&mut m.ws, "netcup", "203.0.113.20");
    push(&mut m.ws, Act::ConfirmHostKey);
    let server = m.ws.vm.added.clone().unwrap();
    for (key, asks) in [("azworkspace-ssh-password-refused", true), ("azworkspace-ssh-keys-only", false)] {
        let words = azworkspace_core::words::Words::new(key).arg("host", "h").arg("user", "root");
        let _next = crate::ws_key_work::apply(&mut m.ws, KeyAnswer::FirstLogin { server: server.clone(), result: Err(words) });
        let dom = drawn(&m);
        assert_eq!((has_id(&dom, "workspace-first-login-password"), has_id(&dom, "workspace-key-copy")), (asks, !asks), "{key}");
    }
}
