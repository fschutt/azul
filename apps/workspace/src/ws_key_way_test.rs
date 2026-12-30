use std::sync::Arc;

use azworkspace_core::{
    key_store::MemoryKeyStore,
    server_orders::{Known, ServerId},
    ssh_keys::generate_in_store,
    ssh_rotate::{put_new_kept, take_old_off, End, Spot, SpotState},
};

use super::*;
use crate::{
    ws_fakes::{SampleDoor, UnreachableSsh},
    ws_key_work::Ways,
};

/// A window whose first server signs in with a key of the key store, and the door for its orders.
fn window(ssh: Arc<dyn SshTransport>) -> (Ws, Arc<SampleDoor>, MemoryKeyStore) {
    let door = Arc::new(SampleDoor::default());
    let services = Services { ssh, door: door.clone(), ..Services::sample() };
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), azworkspace_core::admin_model::sample(), Limits::default(), services, None);
    let store = MemoryKeyStore::new();
    ws.workspace.servers[0].key = Some(generate_in_store(&store, "web").expect("a key"));
    (ws, door, store)
}

fn takes_orders(ws: &mut Ws) {
    let known = Known { server: ServerId([7; 32]), last: azworkspace_core::server_orders::Number::new(3), changed: azworkspace_core::server_orders::Number::NONE };
    ws.workspace.servers[0].orders = TakesOrders::Yes { known, lock: azworkspace_core::admin_model::Lock::Open, opens: azworkspace_core::server_orders::accounts::Opens::Shell };
}

/// No command goes to the shell of such a server: here nobody can sign in to one.
#[test]
fn a_server_that_takes_orders_gets_the_new_key_by_orders() {
    let (mut ws, door, store) = window(Arc::new(UnreachableSsh));
    takes_orders(&mut ws);
    let (id, old) = (ws.workspace.servers[0].id.clone(), ws.workspace.servers[0].key.clone().expect("a key"));
    let spots = [Spot::Server { id: id.clone(), name: "web".to_string() }];
    let ways = Ways::to(&ws, &spots);
    let done = put_new_kept(&ways, &store, &old, &spots).expect("two keys");
    let End::Kept(new) = done.end else { panic!("{:?}", done.spots) };
    let off = take_old_off(&ways, &old, &new, &spots).expect("two keys");
    assert_eq!(off[0].state, SpotState::Done);
    let line = |key: &KeyRef| key.public_line.clone().expect("a line");
    // the new key is let in with the old one, and proves itself before the old one goes
    let wanted = [("let in", line(&new), old.path.clone()), ("opened by", line(&new), new.path.clone()), ("take out", line(&old), new.path.clone())];
    assert_eq!(door.ssh_keys(), wanted);
    // the numbers of the orders are kept
    let mut heard = Vec::new();
    ways.tell(&mut |result| heard.push(result));
    assert!(matches!(&heard[..], [WsResult::Heard(told)] if told.len() == 3));
}

#[test]
fn a_server_without_the_program_is_asked_in_its_shell() {
    let (ws, door, _store) = window(Services::sample().ssh);
    let way = ToServer::to(&ws, &ws.workspace.servers[0].id).expect("a key");
    let key = ws.workspace.servers[0].key.clone().expect("a key");
    let other = generate_in_store(&MemoryKeyStore::new(), "other").expect("a key").public_line.expect("a line");
    let with = way.with_key(&ws.services, &key);
    assert_eq!((with.let_in(&other), with.signs_in(), with.take_out(&other)), (Ok(()), Ok(()), Ok(())));
    assert!(door.ssh_keys().is_empty());
}
