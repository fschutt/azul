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
    assert!(ws.workspace.ssh.kept_key(&id_of(&hybrid)).is_some_and(|kept| kept.made.is_some()), "it is in the list, with its day");

    let mut out = Vec::new();
    reduce(&mut ws, SshAct::AskRemoveClassical(id.clone()), &mut out);
    assert_eq!(ws.sheet, Sheet::Ssh(SshSheet::RemoveClassical { server: id.clone() }));
    assert!(out.is_empty(), "the question comes first");
    reduce(&mut ws, SshAct::RemoveClassical(id.clone()), &mut out);
    assert_eq!(ws.sheet, Sheet::None);
    assert_eq!(out.len(), 1, "one job after the confirmation");
    apply(&mut ws, SshAnswer::Removed { server: id.clone(), result: Ok(OldKey::Deleted) });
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
fn the_computer_is_looked_at_when_the_page_opens_and_once_at_a_time() {
    let mut ws = window();
    assert!(!ws.ssh_ui.looking && ws.ssh_ui.audit.is_none(), "nothing is looked at when the window starts");
    let out = crate::ws_actions::reduce(&mut ws, open_page());
    assert_eq!((ws.section, ws.view()), (Section::Settings, View::Keys));
    let mut jobs: Vec<SshJob> = out
        .into_iter()
        .filter_map(|effect| match effect {
            Effect::Job(job) => match *job {
                WsJob::Ssh(job) => Some(*job),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(jobs.len(), 1);
    assert!(ws.ssh_ui.looking && ws.busy.is_none(), "it goes on beside the window");
    // opened again while it runs: no second look
    let again = crate::ws_actions::reduce(&mut ws, open_page());
    assert!(!again.iter().any(|effect| matches!(effect, Effect::Job(_))));
    // the sample reads no file of this computer
    let job = jobs.remove(0);
    assert!(matches!(job, SshJob::Audit { sample: true }));
    let answer = run(job, &Limits::default(), &mut |_| panic!("no server was asked"));
    let _next = apply(&mut ws, answer);
    assert!(!ws.ssh_ui.looking);
    assert_eq!(ws.ssh_ui.audit, Some(sample_audit()));
}

#[test]
fn back_goes_to_where_the_key_was_opened() {
    let mut ws = window();
    let server = first(&ws);
    let mut out = Vec::new();
    let of_server = OpenKey { id: "SHA256:a".to_string(), from: OpenedFrom::Server(server.clone()) };
    reduce(&mut ws, SshAct::OpenKey(of_server.clone()), &mut out);
    assert_eq!((ws.view(), ws.ssh_ui.open.as_ref()), (View::Keys, Some(&of_server)));
    reduce(&mut ws, SshAct::CloseKey, &mut out);
    assert_eq!((ws.view(), ws.server_open.as_deref(), ws.ssh_ui.open.is_none()), (View::Servers, Some(server.as_str()), true));
    // from the list: back to the list, and on a phone from there to the settings
    let _out = crate::ws_actions::reduce(&mut ws, open_page());
    reduce(&mut ws, SshAct::OpenKey(OpenKey { id: "SHA256:a".to_string(), from: OpenedFrom::List }), &mut out);
    assert!(ws.step_back());
    assert_eq!((ws.view(), ws.ssh_ui.open.is_none()), (View::Keys, true));
    assert!(ws.step_back());
    assert_eq!((ws.section, ws.view()), (Section::Settings, View::Advanced));
    // a server that is gone in the meantime
    reduce(&mut ws, SshAct::OpenKey(OpenKey { id: "SHA256:a".to_string(), from: OpenedFrom::Server("gone".to_string()) }), &mut out);
    reduce(&mut ws, SshAct::CloseKey, &mut out);
    assert_eq!((ws.view(), ws.server_open.is_none()), (View::Servers, true));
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

/// The old key of a server is on the form of the next one, and its public half may be at a company already: "Remove old key" takes it off
/// this server only.
#[test]
fn an_old_key_that_waits_for_a_new_server_stays_in_the_keychain() {
    let mut ws = window();
    let id = first(&ws);
    let old = kept_key();
    ws.workspace.servers[0].key = Some(kept_key());
    ws.workspace.servers[0].classical_key = Some(old.clone());
    let then = |ws: &mut Ws| {
        let mut out = Vec::new();
        reduce(ws, SshAct::RemoveClassical(id.clone()), &mut out);
        out.into_iter().find_map(|effect| match effect {
            Effect::Job(job) => match *job {
                WsJob::Ssh(job) => match *job {
                    SshJob::RemoveClassical { then, .. } => Some(then),
                    SshJob::Audit { .. } | SshJob::Upgrade { .. } | SshJob::Key(_) => None,
                },
                _ => None,
            },
            _ => None,
        })
    };
    assert_eq!(then(&mut ws), Some(OldKey::Deleted));
    ws.pending_key = Some(old.clone());
    assert_eq!(then(&mut ws), Some(OldKey::Stays));
    let _next = apply(&mut ws, SshAnswer::Removed { server: id.clone(), result: Ok(OldKey::Stays) });
    assert!(ws.workspace.servers[0].classical_key.is_none());
}

/// A server has a place for one old key. The move to the hybrid key waits until the one that is still on it is gone.
#[test]
fn a_server_with_an_old_key_on_it_gets_no_third_one() {
    let mut ws = window();
    let id = first(&ws);
    ws.workspace.servers[0].key = Some(kept_key());
    ws.workspace.servers[0].classical_key = Some(kept_key());
    assert!(after_look(&mut ws, &id, "OpenSSH_10.6p1").is_none());
    ws.workspace.servers[0].classical_key = None;
    assert!(after_look(&mut ws, &id, "OpenSSH_10.6p1").is_some());
}
