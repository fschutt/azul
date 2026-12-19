//! The SSH keys in the window, on the sample services: nothing reads a file of this computer or a
//! keyring.

use std::path::PathBuf;

use azul::prelude::RefAny;
use azworkspace_core::{
    admin_model,
    checks::Level,
    limits::Limits,
    ssh_keys::{generate_in_store, KeyRef},
    key_store::MemoryKeyStore,
    vm::paste_places::PASTE_PLACES,
    words::Words,
};

use super::*;
use crate::{has_id, ws::Services, ws_jobs::WsJob};

fn window() -> Ws {
    Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), admin_model::sample(), Limits::default(), Services::sample(), None)
}

/// A key the app made, kept in a store of the test only.
fn kept_key() -> KeyRef {
    generate_in_store(&MemoryKeyStore::new(), "mail-server").unwrap()
}

fn first(ws: &Ws) -> String {
    ws.workspace.servers[0].id.clone()
}

#[test]
fn a_server_with_openssh_10_6_moves_to_the_hybrid_key_once() {
    let mut ws = window();
    let id = first(&ws);
    ws.workspace.servers[0].key = Some(kept_key());
    let job = after_look(&mut ws, &id, "OpenSSH_10.6p1");
    assert!(matches!(job, Some(WsJob::Ssh(ref job)) if matches!(**job, SshJob::Upgrade { .. })));
    assert_eq!(ws.ssh_ui.upgrading, vec![id.clone()]);
    assert!(after_look(&mut ws, &id, "OpenSSH_10.6p1").is_none(), "one move at a time");
    let line = ws.workspace.servers[0].checks.iter().find(|c| c.id.starts_with("auth-key")).unwrap();
    assert_eq!(line.words.key, "azworkspace-check-auth-can-upgrade");
    assert_eq!(ws.workspace.servers[0].checks.iter().filter(|c| c.id.starts_with("auth-key")).count(), 1);
}

#[test]
fn an_older_server_or_a_key_the_person_brought_stays_and_says_why() {
    let mut ws = window();
    let id = first(&ws);
    ws.workspace.servers[0].key = Some(kept_key());
    assert!(after_look(&mut ws, &id, "OpenSSH_9.6p1 Ubuntu-3ubuntu13.5").is_none());
    let line = ws.workspace.servers[0].checks.iter().find(|c| c.id == "auth-key-classical").unwrap();
    assert_eq!((line.level, line.words.get("version")), (Level::Ok, Some("9.6")));
    assert_eq!(ws.workspace.servers[0].openssh, "OpenSSH_9.6p1 Ubuntu-3ubuntu13.5");
    // a key file of the person's own is never replaced
    ws.workspace.servers[0].key = Some(KeyRef { path: "/home/a/.ssh/id_ed25519".to_string(), generated: false, ..kept_key() });
    assert!(after_look(&mut ws, &id, "OpenSSH_10.6p1").is_none());
}

#[test]
fn a_moved_key_keeps_the_old_one_until_it_is_removed() {
    let mut ws = window();
    let id = first(&ws);
    let old = kept_key();
    ws.workspace.servers[0].key = Some(old.clone());
    ws.workspace.servers[0].openssh = "OpenSSH_10.6p1".to_string();
    ws.ssh_ui.upgrading.push(id.clone());
    let hybrid = KeyRef { algorithm: "ssh-mldsa44-ed25519".to_string(), label: "mail-server-pq".to_string(), ..old.clone() };
    let next = apply(&mut ws, SshAnswer::Upgraded { server: id.clone(), result: Ok(hybrid.clone()) });
    assert!(next.save && ws.ssh_ui.upgrading.is_empty());
    assert_eq!(ws.workspace.servers[0].key.as_ref(), Some(&hybrid));
    assert_eq!(ws.workspace.servers[0].classical_key.as_ref(), Some(&old));
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-ssh-upgraded"));

    let mut out = Vec::new();
    reduce(&mut ws, SshAct::AskRemoveClassical(id.clone()), &mut out);
    assert_eq!(ws.sheet, Sheet::Ssh(SshSheet::RemoveClassical { server: id.clone() }));
    assert!(out.is_empty(), "the question comes first");
    reduce(&mut ws, SshAct::RemoveClassical(id.clone()), &mut out);
    assert_eq!(ws.sheet, Sheet::None);
    assert_eq!(out.len(), 1, "one job after the confirmation");
    apply(&mut ws, SshAnswer::Removed { server: id.clone(), result: Ok(()) });
    assert!(ws.workspace.servers[0].classical_key.is_none());
}

#[test]
fn a_failed_move_leaves_the_key_and_warns() {
    let mut ws = window();
    let id = first(&ws);
    let old = kept_key();
    ws.workspace.servers[0].key = Some(old.clone());
    apply(&mut ws, SshAnswer::Upgraded { server: id, result: Err(Words::new("azworkspace-ssh-hybrid-not-taken").arg("host", "x").arg("reason", "y")) });
    assert_eq!(ws.workspace.servers[0].key.as_ref(), Some(&old));
    assert!(ws.workspace.servers[0].checks.iter().any(|c| c.level == Level::Warn && c.words.key == "azworkspace-ssh-hybrid-not-taken"));
}

#[test]
fn the_sample_audit_reads_no_file() {
    let mut ws = window();
    let mut out = Vec::new();
    reduce(&mut ws, SshAct::Audit, &mut out);
    let Some(crate::ws_actions::Effect::Job(job)) = out.pop() else { panic!("no job") };
    let WsJob::Ssh(job) = *job else { panic!("another job") };
    assert!(matches!(*job, SshJob::Audit { sample: true }));
    let SshAnswer::Audited(report) = run(*job, &Limits::default(), &mut |_| {}) else { panic!("another answer") };
    assert_eq!(report, sample_audit());
}

#[test]
fn the_form_shows_the_qr_code_and_the_steps_with_their_day() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(());
    let mut ws = window();
    let line = kept_key().public_line.unwrap();
    let none = crate::ws_sshkeys_ui::paste_help(&ws, &app, &line);
    assert!(has_id(&none, "workspace-key-qr") && has_id(&none, "workspace-paste-worldstream"));
    assert!(!has_id(&none, "workspace-paste-steps"));
    for place in &PASTE_PLACES {
        ws.ssh_ui.provider = Some(place.id.to_string());
        let dom = crate::ws_sshkeys_ui::paste_help(&ws, &app, &line);
        assert!(has_id(&dom, "workspace-paste-steps") && has_id(&dom, "workspace-paste-checked") && has_id(&dom, "workspace-paste-open"), "{}", place.id);
        for step in place.steps {
            let said = azul_appkit::l10n::t(step);
            assert!(!said.is_empty() && !said.starts_with("azworkspace-"), "{step}");
        }
    }
    ws.ssh_ui.provider = Some("other".to_string());
    let other = crate::ws_sshkeys_ui::paste_help(&ws, &app, &line);
    assert!(has_id(&other, "workspace-paste-steps") && !has_id(&other, "workspace-paste-checked"));
}

#[test]
fn the_audit_card_shows_each_key_and_each_finding() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(());
    let mut ws = window();
    assert!(has_id(&crate::ws_sshkeys_ui::audit_card(&ws, &app), "workspace-audit-run"));
    ws.ssh_ui.audit = Some(sample_audit());
    let dom = crate::ws_sshkeys_ui::audit_card(&ws, &app);
    let report = sample_audit();
    for i in 0..report.keys.len() {
        assert!(has_id(&dom, &format!("workspace-audit-key-{i}")));
    }
    for i in 0..report.findings.len() {
        assert!(has_id(&dom, &format!("workspace-audit-finding-{i}")));
    }
}

#[test]
fn a_long_key_is_shown_short_until_asked_and_copied_whole() {
    let short = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGk2Qm7Xv0cD9fT1pL3sH8nW4eRzY6uJ5aB2xKq7NtVo azlin-workspace";
    assert_eq!(shown_key(short, false), short);
    let body: String = std::iter::repeat("AbCd").take(450).collect();
    let long = format!("ssh-mldsa44-ed25519 {body}End1234567890xyz workspace-key");
    let shown = shown_key(&long, false);
    assert!(shown.starts_with("ssh-mldsa44-ed25519 AbCdAbCd") && shown.ends_with("\u{2026}End1234567890xyz workspace-key") && shown.chars().count() < SHORT_KEY_CHARS, "{shown}");
    assert_eq!(shown_key(&long, true), long);
    // the toggle shows it whole and back; the list of whole keys is capped
    let mut ws = window();
    let mut out = Vec::new();
    reduce(&mut ws, SshAct::WholeKey(long.clone()), &mut out);
    assert_eq!(ws.ssh_ui.whole_keys, vec![long.clone()]);
    reduce(&mut ws, SshAct::WholeKey(long.clone()), &mut out);
    assert!(ws.ssh_ui.whole_keys.is_empty());
    for i in 0..20 {
        reduce(&mut ws, SshAct::WholeKey(format!("{long}{i}")), &mut out);
    }
    assert_eq!(ws.ssh_ui.whole_keys.len(), 8);
    assert!(out.is_empty(), "the toggle starts no work");
}

