//! The connection: who hears what before the node has proved itself, and what a stop leaves.

mod common;

use std::{sync::Arc, time::Duration};

use azlin_client::{
    Client, ClientSettings, Limits, NoLink, NoStart, NodeAt, NodeId, NotDone, Trouble,
};
use azlin_contract::native::Verb;
use azlin_mesh::{
    proof::{self, NoProof},
    NetworkKind, SUITE,
};
use azul_crypto::{rng::OsRng, sig::sig_keygen};
use azul_testroom::Room;
use common::{
    device::settings,
    person::NEW_CREDENTIAL,
    storage::{Fate, Proving, Storage},
    LIMITS,
};
use tokio::runtime::{Builder, Handle, Runtime};

/// Three that answer at the address of a node and are not it: another server that is honest about
/// it, one that plays back what the right node once said on another connection, and one that says
/// anything. None of them hears a byte, and the keychain of the person is not even opened.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_sent_to_a_node_with_another_key() {
    let (public, keys) = sig_keygen(SUITE, &mut OsRng).unwrap();
    let wanted = NodeId::of(&public);
    let recorded = proof::make_for_client(&keys, &[5; 64], &mut OsRng).unwrap();
    let cases = [
        (Proving::Honestly, NoLink::OtherNode),
        (Proving::With(recorded), NoLink::NoProof(NoProof::NotSigned)),
        (
            Proving::With(vec![proof::FORM, 1, 2, 3]),
            NoLink::NoProof(NoProof::Malformed),
        ),
    ];
    for (proving, why) in cases {
        let mut storage = Storage::without_map();
        let address = storage.add_node(proving).address;
        let folder = Room::new("client");
        let nodes = vec![NodeAt {
            id: wanted,
            address,
        }];
        let settings = ClientSettings {
            nodes,
            ..settings(&storage, &folder)
        };
        let client = Client::start(settings).await.unwrap();
        client.sign_in(Arc::new(storage.person().clone()));

        assert_eq!(client.ping().await.unwrap_err(), NotDone::NoNode(why));
        client.stop().await;
        let state = storage.state();
        assert_eq!(
            (state.heard, state.asked.len()),
            (0, 0),
            "something was sent"
        );
        assert_eq!(
            storage.person().was_asked(),
            0,
            "the person was asked for a signature"
        );
    }
}

/// A server has the very keys that the client looks for, and proves them for this connection, but as a
/// server of a CI or a proxy network. Example: somebody uses the keys of his storage server for a CI
/// server too. It hears no byte, and the person hears that this is no storage server.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_of_a_ci_network_is_no_storage_server() {
    for kind in [NetworkKind::Ci, NetworkKind::Proxy] {
        let mut storage = Storage::without_map();
        storage.add_node(Proving::As(kind));
        let folder = Room::new("client");
        let client = Client::start(settings(&storage, &folder)).await.unwrap();
        client.sign_in(Arc::new(storage.person().clone()));

        let why = NoLink::NoProof(NoProof::OtherKind(kind));
        assert_eq!(
            why.to_string(),
            "the server at this address is no storage server"
        );
        assert_eq!(client.ping().await.unwrap_err(), NotDone::NoNode(why));
        client.stop().await;
        let state = storage.state();
        assert_eq!((state.heard, state.asked.len()), (0, 0));
        assert_eq!(storage.person().was_asked(), 0);
    }
}

/// Two honest nodes of one storage, and somebody has swapped their addresses. Each proves itself for
/// this very connection, and neither is the one that was looked for there. Only the node that was
/// looked for may hear who calls: one of the two could belong to somebody by now, and that must not
/// make it all the others.
#[tokio::test(flavor = "multi_thread")]
async fn a_proof_of_another_node_of_the_same_storage_is_refused() {
    let storage = Storage::start(2);
    let [first, second] = storage.nodes()[..] else {
        panic!("two nodes");
    };
    let folder = Room::new("client");
    let settings = ClientSettings {
        nodes: vec![
            NodeAt {
                address: second.address,
                ..first
            },
            NodeAt {
                address: first.address,
                ..second
            },
        ],
        ..settings(&storage, &folder)
    };
    let client = Client::start(settings).await.unwrap();
    client.sign_in(Arc::new(storage.person().clone()));
    let why = client.ping().await.unwrap_err();
    assert_eq!(why, NotDone::NoNode(NoLink::OtherNode));
    client.stop().await;
    let state = storage.state();
    assert_eq!((state.heard, state.asked.len()), (0, 0));
    assert_eq!(storage.person().was_asked(), 0);
}

/// The right node takes its time with the proof. Until it comes the client is silent: no question, no
/// other stream, no datagram, and the person is not asked for a signature. With the proof the `hello`
/// comes, and the question after it.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_leaves_before_the_proof_is_there() {
    let mut storage = Storage::without_map();
    storage.add_node(Proving::Late(Duration::from_millis(500)));
    storage.publish_map(1);
    let folder = Room::new("client");
    let client = Client::start(settings(&storage, &folder)).await.unwrap();
    client.sign_in(Arc::new(storage.person().clone()));
    let answer = client.ping().await;
    {
        let state = storage.state();
        assert!(state.early.is_empty(), "too early: {:?}", state.early);
        assert_eq!(state.count(Verb::Hello), 1);
    }
    answer.unwrap();
    client.stop().await;
}

/// A node that gives no proof at all holds nobody for longer than the limit.
#[tokio::test(flavor = "multi_thread")]
async fn a_node_that_is_not_there_ends_in_an_answer() {
    let storage = Storage::without_map();
    let folder = Room::new("client");
    let settings = ClientSettings {
        nodes: vec![NodeAt {
            id: NodeId::parse(&"07".repeat(48)).unwrap(),
            address: azul_testroom::closed_address(),
        }],
        limits: Limits {
            connect: Duration::from_millis(100),
            ..LIMITS
        },
        ..settings(&storage, &folder)
    };
    let client = Client::start(settings).await.unwrap();
    let why = client.ping().await.unwrap_err();
    assert!(
        matches!(why, NotDone::NoNode(NoLink::Silent | NoLink::Ended)),
        "{why:?}"
    );
    client.stop().await;
}

/// Waits until no task is alive in this runtime. A task that has ended is counted for a moment
/// longer, and one that was forgotten for ever.
async fn no_task_is_alive() {
    let gone = async {
        while Handle::current().metrics().num_alive_tasks() > 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(2), gone)
        .await
        .expect("a task is still alive");
}

fn runtime() -> Runtime {
    Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

/// The client runs in a runtime of its own here, so whatever is alive there after the stop belongs
/// to it. It is stopped while one question waits for a node that says nothing.
#[test]
fn a_stop_leaves_no_task() {
    let (theirs, ours) = (runtime(), runtime());
    let storage = theirs.block_on(async { Storage::start(1) });
    let folder = Room::new("client");
    ours.block_on(async {
        let client = Arc::new(Client::start(settings(&storage, &folder)).await.unwrap());
        client.sign_in(Arc::new(storage.person().clone()));
        client.ping().await.unwrap();
        storage.state().fate(Verb::Ping, Fate::Silence);
        let waiting = tokio::spawn({
            let client = Arc::clone(&client);
            async move { client.ping().await }
        });
        while storage.state().count(Verb::Ping) < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let second = Client::start(settings(&storage, &folder)).await;
        assert_eq!(second.err(), Some(NoStart::Folder(Trouble::InUse)));

        client.stop().await;
        assert_eq!(waiting.await.unwrap().unwrap_err(), NotDone::Stopped);
        no_task_is_alive().await;
        assert_eq!(client.ping().await.unwrap_err(), NotDone::Stopped);
        // The folder is free, although somebody still holds the stopped client.
        let next = Client::start(settings(&storage, &folder)).await.unwrap();
        next.stop().await;
    });
    theirs.block_on(async { storage.kill(0) });
}

/// A program that forgets the stop: the tasks end all the same.
#[test]
fn a_client_that_is_dropped_leaves_no_task_either() {
    let (theirs, ours) = (runtime(), runtime());
    let storage = theirs.block_on(async { Storage::start(1) });
    let folder = Room::new("client");
    ours.block_on(async {
        let client = Client::start(settings(&storage, &folder)).await.unwrap();
        client.ping().await.unwrap();
        drop(client);
        no_task_is_alive().await;
    });
}

#[tokio::test(flavor = "multi_thread")]
async fn a_connection_that_nobody_uses_is_closed_and_made_again() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let limits = Limits {
        idle: Duration::from_millis(150),
        ..LIMITS
    };
    let settings = ClientSettings {
        limits,
        ..settings(&storage, &folder)
    };
    let client = Client::start(settings).await.unwrap();
    for _ in 0..3 {
        client.ping().await.unwrap();
    }
    assert_eq!(
        storage.state().count(Verb::Hello),
        1,
        "one connection for all three"
    );
    tokio::time::sleep(Duration::from_millis(600)).await;
    client.ping().await.unwrap();
    assert_eq!(storage.state().count(Verb::Hello), 2);
    client.stop().await;
}

/// The credential of a device ran out. A node lets nobody in with it, so the question for the next
/// one goes over a connection without it, and the key signs what the node drew for that connection.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_credential_comes_over_a_connection_without_the_old_one() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let client = Client::start(settings(&storage, &folder)).await.unwrap();
    client.sign_in(Arc::new(storage.person().clone()));
    let answer = client.refresh().await.unwrap();
    assert_eq!(answer.credential.as_deref(), Some(NEW_CREDENTIAL));
    assert_eq!(
        storage.person().was_asked(),
        0,
        "a hello with the old credential"
    );
    client.stop().await;
}

/// The answer to a `session_refresh` got lost. A second question that overtakes the first one would make the
/// storage take this device for a thief, so the client does not ask again by itself.
#[tokio::test(flavor = "multi_thread")]
async fn a_lost_refresh_is_not_repeated() {
    let storage = Storage::start(2);
    let folder = Room::new("client");
    let client = Client::start(settings(&storage, &folder)).await.unwrap();
    client.sign_in(Arc::new(storage.person().clone()));
    storage.state().fate(Verb::SessionRefresh, Fate::AnswerLost);
    let why = client.refresh().await.unwrap_err();
    assert!(matches!(why, NotDone::Unknown(_)), "{why:?}");
    assert_eq!(storage.state().count(Verb::SessionRefresh), 1);
    client.stop().await;
}
