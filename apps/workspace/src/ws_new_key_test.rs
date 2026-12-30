use std::path::Path;

use azul_storage::testing::TempDir;
use azworkspace_core::{
    admin_model::{self, Lock},
    key_store::MemoryKeyStore,
    limits::Limits,
    server_orders::{signers::Role as May, Known, NewKey, Number, ServerId},
    ssh_keys::generate_in_store,
    ssh_rotate::{End, Replaced, SpotResult, SpotState},
};

use super::*;
use crate::{
    has_id,
    ws::Services,
    ws_fakes::SampleDoor,
    ws_key_work::{after_save, KeyAnswer},
    ws_orders::{
        keep_looked,
        ws_orders_test::{says, signers},
        Has, Learned, Met, Told,
    },
};

/// A window with one server that takes orders.
fn window(dir: &Path, door: SampleDoor) -> (Ws, Id) {
    let mut ws = Ws::with(dir.to_path_buf(), admin_model::sample(), Limits::default(), Services { door: Arc::new(door), ..Services::sample() }, None);
    ws.workspace.servers.truncate(1);
    ws.workspace.servers[0].key = Some(generate_in_store(&MemoryKeyStore::new(), "k").unwrap());
    ws.workspace.servers[0].orders = TakesOrders::Yes { known: Known { server: ServerId([7; 32]), last: Number::new(3), changed: Number::NONE }, lock: Lock::Open, opens: azworkspace_core::server_orders::accounts::Opens::Shell };
    ws.sheet = Sheet::None;
    let id = ws.workspace.servers[0].id.clone();
    (ws, id)
}

fn job(job: WsJob) -> NewKeyJob {
    let WsJob::Ssh(job) = job else { panic!("other work") };
    let SshJob::Key(job) = *job else { panic!("other work on a key") };
    match *job {
        KeyJob::NewKey(job) => *job,
        _ => panic!("other work on a key"),
    }
}

/// Runs one piece of work and answers what follows. A server lets the new SSH key in and the old one go.
fn finish(ws: &mut Ws, job: WsJob) -> Vec<WsJob> {
    let WsJob::Ssh(job) = job else { panic!("other work") };
    let SshJob::Key(job) = *job else { return Vec::new() };
    let done = |spots: Vec<_>| spots.into_iter().map(|spot| SpotResult { spot, state: SpotState::Done }).collect::<Vec<_>>();
    match *job {
        KeyJob::NewKey(job) => apply(ws, run(*job)).jobs,
        KeyJob::Replace { key, name, spots, .. } => {
            let new = generate_in_store(&MemoryKeyStore::new(), "k").unwrap();
            let mut jobs = crate::ws_key_work::apply(ws, KeyAnswer::Replaced { key, name, result: Ok(Replaced { spots: done(spots), end: End::Kept(new) }) }).jobs;
            jobs.extend(after_save(ws));
            jobs
        }
        KeyJob::TakeOldOff { lines, .. } => {
            let spots = done(lines.spots.clone());
            crate::ws_key_work::apply(ws, KeyAnswer::OldOff { lines: *lines, result: Ok(spots) }).jobs
        }
        _ => panic!("other work on a key"),
    }
}

/// A press, and the work that it starts, to its end with everything that follows.
fn press(ws: &mut Ws, act: NewKeyAct) {
    let mut out = Vec::new();
    reduce(ws, act, &mut out);
    let mut jobs: Vec<WsJob> = out.into_iter().filter_map(|effect| if let Effect::Job(job) = effect { Some(*job) } else { None }).collect();
    assert!(!jobs.is_empty(), "work starts");
    while let Some(next) = jobs.pop() {
        jobs.extend(finish(ws, next));
    }
}

#[test]
fn the_window_asks_after_the_code_and_every_server_gets_the_new_key() {
    let dir = TempDir::new("new-key-asks");
    let (mut ws, id) = window(dir.path(), SampleDoor::default());
    assert!(!after_sign_in(&mut ws).save && lines(&ws).is_empty() && ws.sheet == Sheet::None, "no code was used");

    signing_change::note(dir.path()).unwrap();
    let next = after_sign_in(&mut ws);
    assert!(next.save && next.jobs.is_empty() && is_open(&ws));
    assert_eq!(ws.workspace.signing.still, [id.clone()]);
    let login = azworkspace_core::ssh_vault::id_of(ws.workspace.servers[0].key.as_ref().unwrap());
    assert_eq!(ws.workspace.signing.logins, [login.clone()], "the lost computer signs in with this key");
    assert_eq!(place_of(&ws, &id).unwrap().1.new_key, NewKey::NotAlone, "no server learns the key that the lost computer has too");
    assert!(has_id(&sheet(&ws, &RefAny::new(())).1, "workspace-new-key-make"));

    // later: the line stays, and the next sign-in asks again
    ws.sheet = Sheet::None;
    assert_eq!((lines(&ws).len(), lines(&ws)[0].words.key.as_str()), (1, "azworkspace-new-key-line"));
    assert!(after_sign_in(&mut ws).save && is_open(&ws));

    press(&mut ws, NewKeyAct::Make);
    assert!(ws.workspace.signing.is_over() && ws.sheet == Sheet::None && lines(&ws).is_empty());
    let server = &ws.workspace.servers[0];
    assert!(server.key.as_ref().is_some_and(|key| azworkspace_core::ssh_vault::id_of(key) != login) && server.classical_key.is_none(), "the app signs in with a new key");
    assert_eq!(ws.notice.take(), Some(Words::new("azworkspace-new-key-done")));
    assert_eq!(signing_change::noted(dir.path()), Noted::No);
}

#[test]
fn a_workspace_without_such_a_server_gets_the_key_without_a_question() {
    let dir = TempDir::new("new-key-alone");
    let (mut ws, _) = window(dir.path(), SampleDoor::default());
    ws.workspace.servers.clear();
    signing_change::note(dir.path()).unwrap();
    let mut next = after_sign_in(&mut ws);
    assert!(ws.sheet == Sheet::None && lines(&ws).is_empty());
    let _next = apply(&mut ws, run(job(next.jobs.remove(0))));
    assert!(ws.workspace.signing.is_settled() && signing_change::noted(dir.path()) == Noted::No && ws.notice.is_none());
}

/// The server takes no orders, so there is only the SSH key to replace.
#[test]
fn an_ssh_key_that_a_server_did_not_change_stays_with_the_reason() {
    let dir = TempDir::new("new-key-login");
    let (mut ws, _) = window(dir.path(), SampleDoor::default());
    ws.workspace.servers[0].orders = TakesOrders::NotYet;
    signing_change::note(dir.path()).unwrap();
    let next = after_sign_in(&mut ws);
    assert!(next.jobs.is_empty() && is_open(&ws) && ws.workspace.signing.still.is_empty());

    let mut jobs = apply(&mut ws, NewKeyAnswer::Made(Ok(()))).jobs;
    assert!(jobs.len() == 1 && replaces(&mut ws).is_empty(), "each key is replaced once at a time");
    let WsJob::Ssh(job) = jobs.remove(0) else { panic!("other work") };
    let SshJob::Key(job) = *job else { panic!("other work") };
    let KeyJob::Replace { key, name, spots, .. } = *job else { panic!("other work on a key") };
    let refused = spots.into_iter().map(|spot| SpotResult { spot, state: SpotState::Refused("exit 255".to_string()) }).collect();
    let _next = crate::ws_key_work::apply(&mut ws, KeyAnswer::Replaced { key: key.clone(), name, result: Ok(Replaced { spots: refused, end: End::AsBefore }) });

    assert!(ws.workspace.signing.is_settled() && !ws.workspace.signing.is_over() && is_open(&ws));
    assert_eq!(ws.ssh_ui.new_key.login_why[&key].key, "azworkspace-rotate-kept");
    assert_eq!(lines(&ws)[0].words, Words::new("azworkspace-new-key-logins-still").arg("servers", &ws.workspace.servers[0].name));
    let shown = sheet(&ws, &RefAny::new(())).1;
    assert!(has_id(&shown, "workspace-new-key-login-0") && has_id(&shown, "workspace-new-key-again"));

    press(&mut ws, NewKeyAct::Again);
    assert!(ws.workspace.signing.is_over() && ws.sheet == Sheet::None && lines(&ws).is_empty());
}

#[test]
fn a_key_that_could_not_be_made_changes_nothing() {
    let dir = TempDir::new("new-key-not-made");
    let (mut ws, _) = window(dir.path(), SampleDoor::refusing(Words::new("azworkspace-new-key-full")));
    signing_change::note(dir.path()).unwrap();
    let _next = after_sign_in(&mut ws);
    press(&mut ws, NewKeyAct::Make);
    assert_eq!((ws.workspace.signing.step, signing_change::noted(dir.path())), (Step::Waits, Noted::CameBack));
    let sheet = sheet(&ws, &RefAny::new(())).1;
    assert!(has_id(&sheet, "workspace-new-key-not") && has_id(&sheet, "workspace-new-key-make"));
}

#[test]
fn a_server_that_was_not_reached_stays_until_any_later_look_changes_it() {
    let dir = TempDir::new("new-key-still");
    let (mut ws, id) = window(dir.path(), SampleDoor::refusing(Words::new("azworkspace-orders-no-answer")));
    ws.workspace.signing.came_back(vec![id.clone()], Vec::new());
    let next = apply(&mut ws, NewKeyAnswer::Made(Ok(())));
    // it is asked at once, and not twice
    assert!(next.jobs.len() == 1 && asks(&mut ws).is_empty());
    for asked in next.jobs {
        let _next = apply(&mut ws, run(job(asked)));
    }
    open(&mut ws);
    assert_eq!(lines(&ws)[0].words, Words::new("azworkspace-new-key-still").arg("servers", &ws.workspace.servers[0].name));
    assert_eq!(ws.ssh_ui.new_key.why[&id].key, "azworkspace-orders-no-answer");
    assert!(has_id(&sheet(&ws, &RefAny::new(())).1, "workspace-new-key-again"));

    let (of, at) = place_of(&ws, &id).unwrap();
    assert_eq!(at.new_key, NewKey::TakesOver);
    let told = |met| vec![Told { of: of.clone(), orders: at.orders, met }];
    // this computer is no owner there, so an owner has to do it
    let stay = Stay::Refused(Words::new("azworkspace-orders-only-owner"));
    let old = Met::Old { says: says(signers(May::Admin, May::Owner), Has::Newest), stay };
    // whose the key of before is, is new only once
    assert_eq!(keep_looked(&mut ws, told(old.clone())), Learned::More);
    assert_eq!(keep_looked(&mut ws, told(old)), Learned::Numbers);
    assert_eq!(ws.ssh_ui.new_key.why[&id].key, "azworkspace-orders-only-owner");
    // the look of the minute reached it
    assert_eq!(keep_looked(&mut ws, told(Met::Said(says(signers(May::Owner, May::Admin), Has::Newest)))), Learned::More);
    assert!(ws.workspace.signing.is_settled() && ws.sheet == Sheet::None);
}
