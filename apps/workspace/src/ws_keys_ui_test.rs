//! The page of the keys on the sample: what stands at which key, and what does not stand there at all.

use std::path::PathBuf;

use azworkspace_core::{admin_model, key_store::MemoryKeyStore, limits::Limits, ssh_audit::AuditReport, ssh_keys::generate_in_store};

use super::*;
use crate::{has_id, ws::Services};

fn window() -> Ws {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), admin_model::sample(), Limits::default(), Services::sample(), None);
    ws.workspace.servers[0].name = "web".to_string();
    ws.workspace.servers[0].key = Some(generate_in_store(&MemoryKeyStore::new(), "web-key").unwrap());
    ws
}

/// Every text of a page, in its order.
fn texts(dom: &Dom, out: &mut Vec<String>) {
    if let Some(text) = dom.root.node_type.get_text().into_option() {
        out.push(text.as_str().to_string());
    }
    dom.children.as_slice().iter().for_each(|child| texts(child, out));
}

fn said(dom: &Dom) -> Vec<String> {
    let mut out = Vec::new();
    texts(dom, &mut out);
    out
}

#[test]
fn every_key_stands_once_and_what_is_wrong_stands_at_it() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(());
    let mut ws = window();
    ws.ssh_ui.audit = Some(crate::ws_sshkeys::sample_audit());
    let dom = page(&ws, &app);
    assert!(has_id(&dom, "workspace-page-keys"));
    for i in 0..4 {
        assert!(has_id(&dom, &format!("workspace-keys-row-{i}")), "{i}");
    }
    assert!(!has_id(&dom, "workspace-keys-row-4") && !has_id(&dom, "workspace-keys-none"));
    let words = said(&dom);
    // the name is the name of the file, never its path
    for name in ["id_ed25519", "old_dsa", "web-key", "work_rsa"] {
        assert_eq!(words.iter().filter(|word| *word == name).count(), 1, "{name}");
    }
    assert!(words.iter().all(|word| !word.contains("~/")), "{words:?}");
    assert_eq!(words.iter().filter(|word| *word == "On the disk without a password").count(), 1);
    // a key that is fine says nothing, and nothing says that it is fine
    assert!(!words.iter().any(|word| word.to_lowercase().contains("agent") || word.contains("OpenSSH 10")), "{words:?}");
}

#[test]
fn the_notes_about_the_config_are_one_line_until_they_are_asked_for() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(());
    let mut ws = window();
    ws.ssh_ui.audit = Some(crate::ws_sshkeys::sample_audit());
    let folded = page(&ws, &app);
    assert!(has_id(&folded, "workspace-keys-config") && !has_id(&folded, "workspace-keys-config-0"));
    ws.ssh_ui.config_open = true;
    let open = page(&ws, &app);
    assert!(has_id(&open, "workspace-keys-config-0") && has_id(&open, "workspace-keys-config-1"));
    // nothing to say, nothing there
    ws.ssh_ui.audit = Some(AuditReport::default());
    assert!(!has_id(&page(&ws, &app), "workspace-keys-config"));
}

#[test]
fn the_list_is_there_while_the_computer_is_looked_at_and_an_empty_one_says_so_afterwards() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(());
    let mut ws = window();
    ws.ssh_ui.looking = true;
    let looking = page(&ws, &app);
    assert!(has_id(&looking, "workspace-keys-row-0") && has_id(&looking, "workspace-keys-looking"));
    ws.workspace.servers[0].key = None;
    assert!(!has_id(&page(&ws, &app), "workspace-keys-none"), "nobody knows yet that there is none");
    ws.ssh_ui.looking = false;
    assert!(has_id(&page(&ws, &app), "workspace-keys-none"));
}

#[test]
fn a_key_opens_to_its_details_and_goes_back_to_where_it_was_opened() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(());
    let mut ws = window();
    ws.ssh_ui.audit = Some(crate::ws_sshkeys::sample_audit());
    let rsa = listed(&ws).into_iter().find(|key| key.name == "work_rsa").unwrap();
    ws.ssh_ui.open = Some(OpenKey { id: rsa.id, from: OpenedFrom::List });
    let dom = page(&ws, &app);
    assert_eq!(open_name(&ws).as_deref(), Some("work_rsa"));
    for id in ["workspace-page-key", "workspace-key-back", "workspace-key-todo-0", "workspace-key-todo-1", "workspace-key-used-0", "workspace-key-public", "workspace-key-replace"] {
        assert!(has_id(&dom, id), "{id}");
    }
    // the key of a server has no button that would replace it on other hosts only
    let kept = listed(&ws).into_iter().find(|key| key.name == "web-key").unwrap();
    ws.ssh_ui.open = Some(OpenKey { id: kept.id, from: OpenedFrom::List });
    let dom = page(&ws, &app);
    assert!(!has_id(&dom, "workspace-key-replace") && !has_id(&dom, "workspace-key-todo"));
    // a key that is gone leaves the list
    ws.ssh_ui.open = Some(OpenKey { id: "SHA256:gone".to_string(), from: OpenedFrom::List });
    assert!(has_id(&page(&ws, &app), "workspace-page-keys") && open_name(&ws).is_none());
}

#[test]
fn a_server_shows_its_own_keys_only() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(());
    let mut ws = window();
    ws.ssh_ui.audit = Some(crate::ws_sshkeys::sample_audit());
    let server = ws.workspace.servers[0].clone();
    let dom = server_keys(&ws, &app, &server);
    assert!(has_id(&dom, "workspace-server-key-0") && !has_id(&dom, "workspace-server-key-1"));
    assert!(has_id(&dom, &format!("workspace-first-login-{}", server.id)) && has_id(&dom, &format!("workspace-password-off-{}", server.id)));
    ws.workspace.servers[0].key = None;
    let server = ws.workspace.servers[0].clone();
    let without = server_keys(&ws, &app, &server);
    assert!(!has_id(&without, "workspace-server-key-0") && !has_id(&without, &format!("workspace-first-login-{}", server.id)));
}

#[test]
fn the_question_before_a_key_is_replaced_names_the_hosts_and_what_is_lost() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(());
    let mut ws = window();
    ws.ssh_ui.audit = Some(crate::ws_sshkeys::sample_audit());
    let rsa = listed(&ws).into_iter().find(|key| key.name == "work_rsa").unwrap();
    let (title, body) = sheet(&ws, &app, &KeySheet::Replace { key: rsa.id });
    assert_eq!(title, "azworkspace-rotate-title");
    let words = said(&body).join(" ");
    assert!(words.contains("work_rsa") && words.contains("build, vps") && words.contains("deleted"), "{words}");
}
