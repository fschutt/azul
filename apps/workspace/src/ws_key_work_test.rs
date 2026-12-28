//! The presses that change a key or a sign-in, on the sample services: no server, no file of `~/.ssh`, no keychain.

use std::path::PathBuf;

use azworkspace_core::{
    admin_model,
    checks::Fix,
    key_store::MemoryKeyStore,
    ssh_audit::{AuditReport, AuditedKey},
    ssh_keys::generate_in_store,
    ssh_move::Progress,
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
    assert!(matches!(*old, Old::File { path, public_line, .. } if path == "/nowhere/.ssh/k" && Some(&public_line) == key.public_line.as_ref()));
    assert_eq!(ws.sheet, Sheet::None);
    reduce(&mut ws, KeyAct::Replace(id.clone()), &mut out);
    assert!(job(&mut out).is_none(), "it is being replaced already");

    // one host refused: the key stays, and the page looks again
    let done = Replaced { spots: vec![SpotResult { spot: Spot::Host("vps".to_string()), state: SpotState::Refused("exit 255".to_string()) }], end: End::AsBefore };
    let next = apply(&mut ws, KeyAnswer::Replaced { key: id, name: "k".to_string(), result: Ok(done) });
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
    let done = Replaced { spots: results, end: End::File { public_line: new_line.clone(), file: PathBuf::from("/nowhere/.ssh/k"), old: PathBuf::from("/nowhere/.ssh/k.old") } };
    let next = apply(&mut ws, KeyAnswer::Replaced { key: id, name: "k".to_string(), result: Ok(done) });
    assert!(next.save && ws.ssh_ui.old_lines.is_empty() && ws.ssh_ui.replacing.is_empty());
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
    // passwords can only be turned off if the app has an SSH key for the server
    ws.workspace.servers[0].key = Some(made());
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

/// A key of the keychain that signs in to the first server and was put on the second.
fn with_two_servers(ws: &mut Ws) -> (KeyRef, Vec<Spot>) {
    let key = made();
    ws.workspace.servers.truncate(1);
    let mut second = ws.workspace.servers[0].clone();
    (second.id, second.name, second.host) = ("srv-second".to_string(), "second".to_string(), "198.51.100.9".to_string());
    second.key = Some(made());
    ws.workspace.servers.push(second);
    ws.workspace.servers[0].key = Some(key.clone());
    ws.workspace.servers[0].classical_key = None;
    assert_ne!(ws.workspace.ssh.keep(&key, Name::Fixed("k".to_string()), Some(1)), Listed::NoRoom);
    ws.workspace.ssh.note_put(&id_of(&key), "srv-second");
    let spots = ws.workspace.servers.iter().map(|server| Spot::Server { id: server.id.clone(), name: server.name.clone() }).collect();
    (key, spots)
}

fn all(spots: &[Spot], state: &SpotState) -> Vec<SpotResult> {
    spots.iter().map(|spot| SpotResult { spot: spot.clone(), state: state.clone() }).collect()
}

/// The new key is in the list, and that is written down, before the old one goes off a server: whatever ends the work in between, the app
/// knows a key that opens every server.
#[test]
fn the_old_key_goes_off_the_servers_when_the_new_one_is_written_down() {
    let mut ws = real_window();
    let (old, spots) = with_two_servers(&mut ws);
    let (id, new) = (id_of(&old), made());
    let mut out = Vec::new();
    reduce(&mut ws, KeyAct::Replace(id.clone()), &mut out);
    assert!(matches!(job(&mut out), Some(KeyJob::Replace { spots: at, .. }) if at.len() == 2));

    let done = Replaced { spots: all(&spots, &SpotState::Done), end: End::Kept(new.clone()) };
    let next = apply(&mut ws, KeyAnswer::Replaced { key: id.clone(), name: "k".to_string(), result: Ok(done) });
    let takes_off = |jobs: &[WsJob]| jobs.iter().any(|job| matches!(job, WsJob::Ssh(job) if matches!(&**job, SshJob::Key(job) if matches!(**job, KeyJob::TakeOldOff { .. }))));
    assert!(next.save && !takes_off(&next.jobs), "nothing goes before it is written down");
    assert_eq!((ws.workspace.servers[0].key.as_ref(), ws.workspace.servers[0].classical_key.as_ref()), (Some(&new), Some(&old)), "if it ended here");
    assert!(listed_key(&ws, &id_of(&new)).is_some_and(|line| line.opens("srv-second")) && listed_key(&ws, &id).is_some_and(|line| line.opens("srv-second")));

    // not written down: it waits
    let next = crate::ws_jobs::apply(&mut ws, crate::ws_jobs::WsResult::Saved(Err(Words::new("azworkspace-save-failed"))));
    assert!(!takes_off(&next.jobs) && ws.ssh_ui.old_lines.len() == 1);
    let next = crate::ws_jobs::apply(&mut ws, crate::ws_jobs::WsResult::Saved(Ok(())));
    assert!(takes_off(&next.jobs) && ws.ssh_ui.old_lines.is_empty());

    // the second server did not give it up
    let mut off = all(&spots, &SpotState::Done);
    off[1].state = SpotState::OldLineKept("exit 1".to_string());
    let lines = OldLines { id: id.clone(), name: "k".to_string(), old, new: new.clone(), spots };
    let next = apply(&mut ws, KeyAnswer::OldOff { lines, result: Ok(off) });
    assert!(next.save && ws.workspace.servers[0].classical_key.is_none() && ws.ssh_ui.replacing.is_empty());
    assert_eq!(ws.notice.as_ref().map(|w| (w.key.as_str(), w.get("hosts"))), Some(("azworkspace-rotate-done-except", Some("second"))));
    assert!(listed_key(&ws, &id).is_some_and(|line| line.opens("srv-second") && !line.opens(&ws.workspace.servers[0].id)));
}

/// Somebody signed out while the old key was to go: every server says that it is still there, with the button that takes it off.
#[test]
fn a_sign_out_before_the_old_key_is_off_leaves_it_as_the_old_key() {
    let mut ws = real_window();
    let (old, spots) = with_two_servers(&mut ws);
    ws.ssh_ui.replacing.push(id_of(&old));
    let done = Replaced { spots: all(&spots, &SpotState::Done), end: End::Kept(made()) };
    let _next = apply(&mut ws, KeyAnswer::Replaced { key: id_of(&old), name: "k".to_string(), result: Ok(done) });
    ws.ssh_ui.signed_out();
    let mut next = crate::ws_jobs::apply(&mut ws, crate::ws_jobs::WsResult::Saved(Ok(())));
    crate::ws_sign_out::hold_back(&mut ws, &mut next);
    assert!(next.jobs.is_empty() && ws.ssh_ui.replacing.is_empty());
    assert_eq!(ws.left_off, [crate::ws_sign_out::Left::Keys]);
    assert_eq!(ws.workspace.servers[0].classical_key.as_ref(), Some(&old));
}

#[test]
fn a_new_key_that_could_not_be_taken_back_is_in_the_list() {
    let mut ws = real_window();
    let (old, spots) = with_two_servers(&mut ws);
    let new = made();
    let done = Replaced { spots: all(&spots, &SpotState::Refused("exit 255".to_string())), end: End::Left { new: new.clone(), on: vec![spots[1].clone()] } };
    let next = apply(&mut ws, KeyAnswer::Replaced { key: id_of(&old), name: "k".to_string(), result: Ok(done) });
    assert!(next.save && ws.ssh_ui.old_lines.is_empty());
    assert!(listed_key(&ws, &id_of(&new)).is_some_and(|line| line.opens("srv-second")));
    assert_eq!(ws.workspace.servers[0].key.as_ref(), Some(&old), "the app signs in as before");
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-rotate-kept"));
}

#[test]
fn a_key_is_not_replaced_while_an_older_one_is_still_on_its_server() {
    let mut ws = real_window();
    let (key, _) = with_two_servers(&mut ws);
    ws.workspace.servers[0].classical_key = Some(made());
    let mut out = Vec::new();
    reduce(&mut ws, KeyAct::Replace(id_of(&key)), &mut out);
    assert!(job(&mut out).is_none());
    assert_eq!(ws.notice.as_ref().map(|w| (w.key.as_str(), w.get("server"))), Some(("azworkspace-rotate-older-first", Some(ws.workspace.servers[0].name.as_str()))));
}

/// One key opens two servers, and one of them moves on: the record of the other one names the key that it knows.
#[test]
fn the_records_of_azproxy_follow_the_server_and_not_the_key() {
    let dir = azul_storage::testing::TempDir::new("workspace-key-records");
    let (old, new) = (made(), made());
    let proxies = dir.path().join("proxies");
    std::fs::create_dir_all(&proxies).unwrap();
    let store = |key: &KeyRef| format!("store:{}", key.store_name().unwrap());
    let write = |name: &str, login: &str, key: &str| {
        let text = format!("azproxy-record 1\nlogin {login}\nssh-port 22\nkey {key}\nbind 127.0.0.1\nport 8080\nbridge-public {}\nversion azproxy_0.2.0\nlink {}\n", "04".repeat(32), "04".repeat(48));
        std::fs::write(proxies.join(name), text).unwrap();
    };
    // read first, and it can not be: the others follow all the same
    std::fs::write(proxies.join("a-damaged"), "azproxy-record 1\nlogin\n").unwrap();
    write("first", "root@203.0.113.7", &store(&old));
    write("second", "root@198.51.100.9", &store(&old));
    write("third", "root@192.0.2.5", "/home/me/.ssh/key");
    let stays = [Login { who: "root@198.51.100.9".to_string(), port: 22 }];
    let words = records_follow(Some(dir.path()), &old, &new, &stays).unwrap_err();
    assert_eq!(words.key, "azworkspace-key-records-failed");
    assert!(words.get("reason").is_some_and(|why| why.starts_with("a-damaged: ")), "{words:?}");
    let home = azproxy::home::Home::new(dir.path());
    let key_of = |name: &str| home.record(name).unwrap().key.display().to_string();
    assert_eq!((key_of("first"), key_of("second"), key_of("third")), (store(&new), store(&old), "/home/me/.ssh/key".to_string()));
    // the second one moves later
    let _damaged = records_follow(Some(dir.path()), &old, &new, &[]);
    assert_eq!(key_of("second"), store(&new));
}

#[test]
fn a_server_with_the_same_login_as_one_that_moves_moves_too() {
    let mut ws = real_window();
    let _key = with_two_servers(&mut ws);
    let first = ws.workspace.servers[0].id.clone();
    let there = Login { who: format!("{}@198.51.100.9", ws.workspace.servers[1].user), port: ws.workspace.servers[1].port };
    assert_eq!(logins_without(&ws, &[first.as_str()]), [there]);
    ws.workspace.servers[1].host = ws.workspace.servers[0].host.clone();
    assert!(logins_without(&ws, &[first.as_str()]).is_empty(), "it is one machine");
}

/// A server names its key by a path that the list does not know for the same file. It is found out before the file is touched.
#[cfg(unix)]
#[test]
fn a_file_that_a_server_needs_is_not_deleted_under_another_name() {
    let dir = azul_storage::testing::TempDir::new("workspace-key-needed");
    let (real, link) = (dir.path().join("k"), dir.path().join("link"));
    std::fs::write(&real, "a key").unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let needed = [KeyFile { server: "web".to_string(), path: link.display().to_string() }];
    let words = delete(None, None, &[real.display().to_string()], &needed, None).unwrap_err();
    assert_eq!((words.key.as_str(), words.get("servers")), ("azworkspace-key-delete-signs-in", Some("web")));
    assert!(real.exists());
}

/// The lines about the way into a server, by their ids, with what can be done about them.
fn door(ws: &Ws) -> Vec<(String, Option<Fix>)> {
    let checks = &ws.workspace.servers[0].checks;
    checks.iter().filter(|check| matches!(check.id.as_str(), "passwords" | "login-password")).map(|check| (check.id.clone(), check.fix)).collect()
}

/// After the first sign-in the page of the server says what is still open, and each press asks before it changes something.
#[test]
fn a_mailed_password_is_named_until_it_is_replaced() {
    let mut ws = window(Services::sample());
    ws.workspace.servers[0].key = Some(made());
    let server = ws.workspace.servers[0].id.clone();
    let next = apply(&mut ws, KeyAnswer::FirstLogin { server: server.clone(), result: Ok(FirstIn::KeyAdded) });
    assert!(next.save);
    assert_eq!(door(&ws), [("login-password".to_string(), Some(Fix::NewPassword))]);
    let _next = apply(&mut ws, KeyAnswer::Passwords { server: server.clone(), to: Passwords::On, result: Ok(()) });
    assert_eq!(door(&ws), [("passwords".to_string(), Some(Fix::PasswordsOff)), ("login-password".to_string(), Some(Fix::NewPassword))]);
    for (fix, sheet) in [(Fix::PasswordsOff, KeySheet::PasswordOff { server: server.clone() }), (Fix::NewPassword, KeySheet::NewPassword { server: server.clone() })] {
        crate::ws_e2e::press(&mut ws, crate::ws_actions::Act::ServerFix(server.clone(), fix));
        assert_eq!(ws.sheet, Sheet::Ssh(SshSheet::Key(sheet)), "a question comes first");
    }
    let mut out = Vec::new();
    reduce(&mut ws, KeyAct::NewPassword(server.clone()), &mut out);
    assert!(matches!(job(&mut out), Some(KeyJob::NewPassword { .. })) && ws.sheet == Sheet::None);
    // a refusal leaves the line
    let _next = apply(&mut ws, KeyAnswer::NewPassword { server: server.clone(), result: Err(Words::new("azworkspace-login-password-refused").arg("host", "h")) });
    assert_eq!(ws.workspace.servers[0].login_password, LoginPassword::Typed);
    let _next = apply(&mut ws, KeyAnswer::NewPassword { server: server.clone(), result: Ok(()) });
    let _next = apply(&mut ws, KeyAnswer::Passwords { server, to: Passwords::Off, result: Ok(()) });
    assert_eq!(door(&ws), [("passwords".to_string(), None), ("login-password".to_string(), None)], "nothing is left to press");
}

/// The password that the app made is shown on a press, and it is nowhere once the sheet is closed.
#[test]
fn the_kept_password_is_shown_and_goes_with_the_sheet() {
    let mut ws = window(Services::sample());
    let server = ws.workspace.servers[0].id.clone();
    let _next = apply(&mut ws, KeyAnswer::ShowPassword { server: server.clone(), result: Ok(Secret::new("abc.def")) });
    assert!(matches!(&ws.sheet, Sheet::Password { password, shown: PasswordShown::Kept, .. } if password == "abc.def"));
    ws.lock();
    assert_eq!(ws.sheet, Sheet::None);
    let _next = apply(&mut ws, KeyAnswer::ShowPassword { server, result: Err(Words::new("azworkspace-login-password-none").arg("host", "h")) });
    assert_eq!((ws.sheet.clone(), ws.notice.as_ref().map(|words| words.key.as_str())), (Sheet::None, Some("azworkspace-login-password-none")));
}
