//! The presses that change a key or a sign-in, on the sample services: no server, no file of `~/.ssh`, no keychain.

use std::path::PathBuf;

use azworkspace_core::{
    admin_model,
    key_store::MemoryKeyStore,
    ssh_audit::{AuditReport, AuditedKey},
    ssh_keys::generate_in_store,
    ssh_move::Progress,
    ssh_rotate::SpotResult,
    ssh_vault::MovedKey,
};

use super::*;

fn window(services: Services) -> Ws {
    Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), admin_model::sample(), Limits::default(), services, None)
}

/// A window on a workspace that is no sample, for the presses that a sample leaves alone.
fn real_window() -> Ws {
    window(Services { sample_dns: None, ..Services::sample() })
}

fn made() -> KeyRef {
    generate_in_store(&MemoryKeyStore::new(), "k").unwrap()
}

/// A computer with one key file that the config names for `hosts`.
fn found(key: &KeyRef, hosts: &[&str]) -> AuditReport {
    let seen = AuditedKey {
        path: "/nowhere/.ssh/k".to_string(),
        algorithm: key.algorithm.clone(),
        fingerprint: key.fingerprint.clone(),
        public_line: key.public_line.clone(),
        hosts: hosts.iter().map(|h| (*h).to_string()).collect(),
        ..AuditedKey::default()
    };
    AuditReport { keys: vec![seen], ..AuditReport::default() }
}

fn job(out: &mut Vec<Effect>) -> Option<KeyJob> {
    out.drain(..).find_map(|effect| match effect {
        Effect::Job(job) => match *job {
            WsJob::Ssh(job) => match *job {
                SshJob::Key(job) => Some(*job),
                SshJob::Audit { .. } | SshJob::Upgrade { .. } | SshJob::RemoveClassical { .. } => None,
            },
            _ => None,
        },
        _ => None,
    })
}

#[test]
fn a_key_is_replaced_after_the_question_and_once_at_a_time() {
    let mut ws = real_window();
    let key = made();
    let id = key.fingerprint.clone().unwrap();
    ws.ssh_ui.audit = Some(found(&key, &["build", "*.lan", "vps"]));
    let mut out = Vec::new();
    reduce(&mut ws, KeyAct::ReplaceAsk(id.clone()), &mut out);
    assert_eq!(ws.sheet, Sheet::Ssh(SshSheet::Key(KeySheet::Replace { key: id.clone() })));
    assert!(job(&mut out).is_none(), "the question comes first");

    reduce(&mut ws, KeyAct::Replace(id.clone()), &mut out);
    let Some(KeyJob::Replace { key: about, old, spots, .. }) = job(&mut out) else { panic!("no work") };
    assert_eq!((about.as_str(), spots), (id.as_str(), vec![Spot::Host("build".to_string()), Spot::Host("vps".to_string())]));
    assert!(matches!(*old, Old::File { path, public_line } if path == "/nowhere/.ssh/k" && Some(&public_line) == key.public_line.as_ref()));
    assert_eq!(ws.sheet, Sheet::None);
    reduce(&mut ws, KeyAct::Replace(id.clone()), &mut out);
    assert!(job(&mut out).is_none(), "it is being replaced already");

    // one host refused: the key stays, and the page looks again
    let done = Replaced { spots: vec![SpotResult { spot: Spot::Host("vps".to_string()), state: SpotState::Refused("exit 255".to_string()) }], end: End::AsBefore };
    let next = apply(&mut ws, KeyAnswer::Replaced { key: id, name: "k".to_string(), result: Ok(done), records: Ok(()) });
    assert!(ws.ssh_ui.replacing.is_empty());
    assert_eq!(ws.notice.as_ref().map(|w| (w.key.as_str(), w.get("hosts"))), Some(("azworkspace-rotate-kept", Some("vps"))));
    assert_eq!(next.jobs.len(), 1);
}

#[test]
fn a_file_that_a_server_of_the_workspace_uses_too_is_replaced_there_as_well() {
    let mut ws = real_window();
    let key = made();
    let id = key.fingerprint.clone().unwrap();
    ws.workspace.servers[0].key = Some(KeyRef { path: "/nowhere/.ssh/k".to_string(), generated: false, ..key.clone() });
    ws.ssh_ui.audit = Some(found(&key, &["build"]));
    let mut out = Vec::new();
    reduce(&mut ws, KeyAct::Replace(id.clone()), &mut out);
    let Some(KeyJob::Replace { spots, .. }) = job(&mut out) else { panic!("no work") };
    let server = Spot::Server { id: ws.workspace.servers[0].id.clone(), name: ws.workspace.servers[0].name.clone() };
    assert!(spots.len() == 2 && spots.contains(&server) && spots.contains(&Spot::Host("build".to_string())), "{spots:?}");

    // the file has the new key now, and the server did not let the old line go
    let new_line = made().public_line.unwrap();
    let results = vec![SpotResult { spot: server, state: SpotState::OldLineKept("exit 1".to_string()) }, SpotResult { spot: Spot::Host("build".to_string()), state: SpotState::Done }];
    let done = Replaced { spots: results, end: End::File { public_line: new_line.clone(), old: PathBuf::from("/nowhere/.ssh/k.old") } };
    let next = apply(&mut ws, KeyAnswer::Replaced { key: id, name: "k".to_string(), result: Ok(done), records: Ok(()) });
    assert!(next.save);
    let server = &ws.workspace.servers[0];
    let (now, before) = (server.key.as_ref().unwrap(), server.classical_key.as_ref().unwrap());
    assert_eq!((now.path.as_str(), now.fingerprint.clone()), ("/nowhere/.ssh/k", ssh_keys::fingerprint_of_line(&new_line).ok()));
    assert_eq!((before.path.as_str(), &before.fingerprint), ("/nowhere/.ssh/k.old", &key.fingerprint));
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-rotate-done-except"));
}

#[test]
fn a_sample_replaces_nothing() {
    let mut ws = window(Services::sample());
    ws.ssh_ui.audit = Some(crate::ws_sshkeys::sample_audit());
    let id = crate::ws_sshkeys::listed(&ws).into_iter().find(|key| key.name == "work_rsa").map(|key| key.id).unwrap();
    let mut out = Vec::new();
    reduce(&mut ws, KeyAct::Replace(id), &mut out);
    assert!(out.is_empty());
}

#[test]
fn a_key_of_the_keychain_goes_back_to_its_file() {
    let mut ws = real_window();
    let key = made();
    let fingerprint = key.fingerprint.clone().unwrap();
    let progress = Progress { kept: true, deleted: true, ..Progress::default() };
    assert!(ws.workspace.ssh.put_moved(MovedKey { key: key.clone(), file: "/nowhere/.ssh/k".to_string(), hosts: Vec::new(), moved_at: 1, progress }));
    let mut out = Vec::new();
    reduce(&mut ws, KeyAct::WriteBack("SHA256:another".to_string()), &mut out);
    assert!(job(&mut out).is_none());
    reduce(&mut ws, KeyAct::WriteBack(fingerprint.clone()), &mut out);
    assert!(matches!(job(&mut out), Some(KeyJob::WriteBack { key: written, path, .. }) if written == key && path == "/nowhere/.ssh/k"));

    // it failed: nothing is noted
    let failed = apply(&mut ws, KeyAnswer::WrittenBack { fingerprint: fingerprint.clone(), result: Err(Words::new("azworkspace-keymove-write-back-failed")) });
    assert!(!failed.save && ws.workspace.ssh.moved[0].progress.deleted);
    let next = apply(&mut ws, KeyAnswer::WrittenBack { fingerprint, result: Ok(()) });
    assert!(next.save && !ws.workspace.ssh.moved[0].progress.deleted);
    assert_eq!(next.jobs.len(), 1, "the page looks again");
}

#[test]
fn the_password_of_a_server_is_gone_as_soon_as_the_work_has_it() {
    let mut ws = window(Services::sample());
    let server = ws.workspace.servers[0].id.clone();
    ws.workspace.servers[0].key = Some(made());
    let mut out = Vec::new();
    reduce(&mut ws, KeyAct::FirstLoginAsk(server.clone()), &mut out);
    assert_eq!(ws.sheet, Sheet::Ssh(SshSheet::Key(KeySheet::FirstLogin { server: server.clone() })));
    ws.ssh_ui.drafts.set(SshField::Password, "hunter2");
    assert!(!format!("{:?}", ws.ssh_ui.drafts).contains("hunter2"));
    reduce(&mut ws, KeyAct::FirstLogin(server.clone()), &mut out);
    assert_eq!(ws.ssh_ui.drafts.get(SshField::Password), "");
    assert!(matches!(job(&mut out), Some(KeyJob::FirstLogin { server: at, .. }) if at == server));
    // a sign-out takes what was typed
    ws.ssh_ui.drafts.set(SshField::Password, "hunter2");
    ws.ssh_ui.signed_out();
    assert_eq!(ws.ssh_ui.drafts.get(SshField::Password), "");
}

#[test]
fn passwords_are_turned_off_and_on() {
    let mut ws = window(Services::sample());
    let server = ws.workspace.servers[0].id.clone();
    let mut out = Vec::new();
    for (act, to, said) in [(KeyAct::PasswordOff(server.clone()), Passwords::Off, "azworkspace-password-off-done"), (KeyAct::PasswordOn(server.clone()), Passwords::On, "azworkspace-password-on-done")] {
        reduce(&mut ws, act, &mut out);
        assert!(matches!(job(&mut out), Some(KeyJob::Passwords { to: wanted, .. }) if wanted == to));
        let _next = apply(&mut ws, KeyAnswer::Passwords { server: server.clone(), to, result: Ok(()) });
        assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some(said));
    }
}

/// Every key that the app makes is in the list, whichever page asked for it, and it is there after the window closed.
#[test]
fn a_key_is_in_the_list_from_whichever_page_it_was_made() {
    let mut ws = real_window();
    ws.workspace.ssh.kept.clear();
    let in_the_list = |ws: &Ws, key: &KeyRef| crate::ws_sshkeys::listed(ws).iter().any(|line| line.id == id_of(key));

    // "New key"
    let new = made();
    let next = apply(&mut ws, KeyAnswer::Made { name: "Laptop".to_string(), result: Ok(new.clone()) });
    assert!(next.save && in_the_list(&ws, &new));
    assert_eq!(ws.ssh_ui.open.as_ref().map(|open| open.id.clone()), Some(id_of(&new)), "its page opens");
    assert_eq!(listed_key(&ws, &id_of(&new)).unwrap().name, "Laptop");

    // the first setup, which is left before there is a server
    let setup = made();
    let next = crate::ws_jobs::apply(&mut ws, crate::ws_jobs::WsResult::KeyReady(Ok(setup.clone())));
    ws.pending_key = None;
    assert!(next.save && in_the_list(&ws, &setup));

    // a key that somebody pasted
    let own = KeyRef { label: "own".to_string(), generated: false, ..made() };
    let next = crate::ws_jobs::apply(&mut ws, crate::ws_jobs::WsResult::KeyReady(Ok(own.clone())));
    assert!(next.save && in_the_list(&ws, &own));

    // "Add server"
    let flow = made();
    let pending = crate::ws_vm_jobs::Pending { key: flow.clone(), role: azworkspace_core::admin_model::ServerRole::Mail, at: crate::ws_vm_jobs::MadeAt::Own };
    let next = crate::ws_vm_picker::apply(&mut ws, crate::ws_vm_jobs::Answer::Key(Ok(pending)));
    assert!(next.save && in_the_list(&ws, &flow));

    // what is written down has all four
    let read: azworkspace_core::admin_model::Workspace = serde_json::from_str(&serde_json::to_string(&ws.workspace).unwrap()).unwrap();
    assert_eq!(read.ssh.kept.len(), 4);
}

#[test]
fn a_deleted_key_is_offered_to_no_new_server() {
    let mut ws = real_window();
    let key = made();
    let id = id_of(&key);
    apply(&mut ws, KeyAnswer::Made { name: "Laptop".to_string(), result: Ok(key.clone()) });
    let mut out = Vec::new();
    ws.onboarding_open = true;
    reduce(&mut ws, KeyAct::UseForServer(id.clone()), &mut out);
    assert_eq!(ws.pending_key, Some(key.clone()));
    ws.onboarding_open = false;
    reduce(&mut ws, KeyAct::UseForServer(id.clone()), &mut out);
    assert!(ws.vm.pasted == Some(key.clone()) && waits(&ws, &id));

    reduce(&mut ws, KeyAct::DeleteAsk(id.clone()), &mut out);
    assert!(job(&mut out).is_none(), "the question comes first");
    reduce(&mut ws, KeyAct::Delete(id.clone()), &mut out);
    assert!(matches!(job(&mut out), Some(KeyJob::Delete { kept: Some(gone), files, .. }) if gone == key && files.is_empty()));
    let next = apply(&mut ws, KeyAnswer::Deleted { key: id.clone(), result: Ok(()) });
    assert!(next.save && ws.pending_key.is_none() && ws.vm.pasted.is_none() && !waits(&ws, &id));
    assert!(listed_key(&ws, &id).is_none() && ws.ssh_ui.open.is_none());
}

#[test]
fn a_key_that_the_app_signs_in_with_is_not_deleted() {
    let mut ws = real_window();
    let key = made();
    ws.workspace.servers[0].key = Some(key.clone());
    let mut out = Vec::new();
    reduce(&mut ws, KeyAct::Delete(id_of(&key)), &mut out);
    assert!(job(&mut out).is_none(), "also when the press comes from somewhere else than the page");
}

#[test]
fn a_new_key_needs_a_name() {
    let mut ws = real_window();
    let mut out = Vec::new();
    reduce(&mut ws, KeyAct::NewAsk, &mut out);
    ws.ssh_ui.drafts.set(SshField::Name, "  ");
    reduce(&mut ws, KeyAct::New, &mut out);
    assert_eq!((job(&mut out).is_none(), &ws.sheet), (true, &Sheet::Ssh(SshSheet::Key(KeySheet::New))));
    ws.ssh_ui.drafts.set(SshField::Name, " Laptop ");
    reduce(&mut ws, KeyAct::New, &mut out);
    assert!(matches!(job(&mut out), Some(KeyJob::Make { name, .. }) if name == "Laptop") && ws.sheet == Sheet::None);
}
