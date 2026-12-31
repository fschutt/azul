//! The connection: who hears what before the node has proved itself, and what a stop leaves.

mod common;

use std::{
    net::{Ipv4Addr, UdpSocket},
    sync::Arc,
    time::{Duration, Instant},
};

use azlin_chain::{SpaceHead, TeamHead};
use azlin_client::{
    proof::{Disk, Me, NoProof as NotProven, NotShown, OrderedBy, What},
    signed_in::TeamLog,
    Client, ClientSettings, EndOf, Found, Limits, Lost, NoLink, NoStart, NodeAt, NodeId, NotDone,
    Trouble,
};
use azlin_contract::native::Verb;
use azlin_creds::RefreshAnswerWire;
use azlin_guest_proof::{
    show_request,
    testkit::{device, member, seal_key, Company, Servers, Space},
};
use azlin_mesh::{
    proof::{self, NoProof},
    NetworkKind, SUITE,
};
use azlin_regbase::document_verifier;
use azlin_seams::{hash48, Stamp};
use azlin_spaces::{Authority, FileRequest, SpaceOp};
use azlin_teamlog::{Op, Role, TrustedKeys, Which, Wipe};
use azlin_wire::{
    head::Header,
    ids::RequestId,
    refuse::{ProofSent, Refusal, Revoked, WhatRevoked},
    values::{List, Setting, Signatures, TeamEntryBytes},
    verbs::{Rest, RightProof, SessionRefreshAnswer, SpaceKeyGetAnswer, TeamEntry},
};
use azul_crypto::{rng::OsRng, sig::sig_keygen};
use azul_testroom::Room;
use common::{
    device::settings,
    group::{first_entry, Group, NOW},
    person::{Renews, ACCOUNT},
    seal::sealed,
    storage::{Fate, Proving, Storage},
    LIMITS, SPACE,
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

/// The credential of a device ran out, or it is a new device. A node lets nobody in with it, so the question for the next one goes over a
/// connection without it, and the key signs what the node drew for that connection. The device has no map either, and a stranger gets none. So
/// it fetches the map with the credential that has just come, and then sees whether that one counts.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_credential_comes_over_a_connection_without_the_old_one() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let client = Client::start(settings(&storage, &folder)).await.unwrap();
    let person = storage.person();
    client.sign_in(Arc::new(person.clone()));
    let answer = client.refresh(Renews::of(person)).await.unwrap();
    assert_eq!(new_one(&answer), person.next_credential());
    assert_eq!(person.was_asked(), 0, "a hello with the old credential");
    assert_eq!(storage.state().count(Verb::MapGet), 1);
    client.stop().await;
}

/// The device was off for a month. The storage signs its credentials with another key by now, and only the newest map says so. The device
/// has the map from before.
#[tokio::test(flavor = "multi_thread")]
async fn a_credential_by_a_new_key_counts_after_the_new_map_is_here() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let client = Client::start(settings(&storage, &folder)).await.unwrap();
    let person = storage.person();
    client.sign_in(Arc::new(person.clone()));
    client.ping().await.unwrap();
    client.stop().await;
    let (before, group) = (person.was_asked(), Group::default());
    person.gets_next(group.credential(person.key_id()));
    storage.state().group = Arc::new(group);
    storage.publish_map(2);

    let client = Client::start(settings(&storage, &folder)).await.unwrap();
    client.sign_in(Arc::new(person.clone()));
    let answer = client.refresh(Renews::of(person)).await.unwrap();
    assert_eq!(new_one(&answer), person.next_credential());
    assert_eq!(
        person.was_asked(),
        before,
        "a hello with the old credential"
    );
    client.stop().await;
}

/// The credential in this answer.
fn new_one(answer: &RefreshAnswerWire) -> &[u8] {
    match answer {
        RefreshAnswerWire::Granted { credential, .. } => credential,
        RefreshAnswerWire::Refused { .. } | RefreshAnswerWire::NotTheNewest { .. } => {
            panic!("no credential: {answer:?}")
        }
    }
}

/// The servers that heard this question, one for each time.
fn nodes_that_heard(storage: &Storage, question: Verb) -> Vec<usize> {
    let state = storage.state();
    let asked = state.asked.iter();
    let asked = asked.filter(|(_, verb)| *verb == question);
    asked.map(|(node, _)| *node).collect()
}

/// The servers that were asked for a new credential.
fn asked_for_a_credential(storage: &Storage) -> Vec<usize> {
    nodes_that_heard(storage, Verb::SessionRefresh)
}

/// The answer to a `session_refresh` got lost. The key is still there, so the next server is asked at once, with a question that has a
/// number of its own.
#[tokio::test(flavor = "multi_thread")]
async fn a_lost_refresh_is_asked_at_the_next_server() {
    let storage = Storage::start(2);
    let folder = Room::new("client");
    let client = Client::start(settings(&storage, &folder)).await.unwrap();
    client.sign_in(Arc::new(storage.person().clone()));
    storage.state().fate(Verb::SessionRefresh, Fate::AnswerLost);
    let person = storage.person();
    let answer = client.refresh(Renews::of(person)).await.unwrap();
    assert_eq!(new_one(&answer), person.next_credential());
    let mut asked = asked_for_a_credential(&storage);
    asked.sort_unstable();
    assert_eq!(asked, [0, 1]);
    client.stop().await;
}

/// The program was started again, and begins to count its questions from 1. The storage has heard five already, and says so. The next question
/// goes to another server, and gets its answer. With one server alone that one is asked again.
#[tokio::test(flavor = "multi_thread")]
async fn a_renewal_that_does_not_count_goes_to_another_server() {
    for servers in [1, 2] {
        let storage = Storage::start(servers);
        let folder = Room::new("client");
        let client = Client::start(settings(&storage, &folder)).await.unwrap();
        let person = storage.person();
        client.sign_in(Arc::new(person.clone()));
        person.has_renewed(5);
        let answer = client.refresh(Renews::of(person)).await.unwrap();
        assert_eq!(new_one(&answer), person.next_credential());
        let mut asked = asked_for_a_credential(&storage);
        asked.sort_unstable();
        let expected: &[usize] = if servers == 1 { &[0, 0] } else { &[0, 1] };
        assert_eq!(asked, expected);
        client.stop().await;
    }
}

/// A server that somebody has taken over sends a credential that it made up. No key of the storage has signed it, so the device does not keep
/// it, and another server is asked.
#[tokio::test(flavor = "multi_thread")]
async fn a_credential_that_a_server_made_up_is_not_kept() {
    let storage = Storage::start(2);
    let folder = Room::new("client");
    let client = Client::start(settings(&storage, &folder)).await.unwrap();
    let person = storage.person();
    client.sign_in(Arc::new(person.clone()));
    let made_up = Group::default().credential(person.key_id());
    let answer = RefreshAnswerWire::granted(made_up, None, Vec::new());
    let says = Fate::says_with(SessionRefreshAnswer {}, &answer.encode().unwrap());
    storage.state().fate(Verb::SessionRefresh, says);
    let answer = client.refresh(Renews::of(person)).await.unwrap();
    assert_eq!(new_one(&answer), person.next_credential());
    let mut asked = asked_for_a_credential(&storage);
    asked.sort_unstable();
    assert_eq!(asked, [0, 1]);
    assert_eq!(person.was_asked(), 0, "a hello with the old credential");
    client.stop().await;
}

/// Each server says that it has heard a later question. The client does not go round among them for ever, and says that it has no answer.
#[tokio::test(flavor = "multi_thread")]
async fn servers_that_never_give_an_answer_that_counts_do_not_keep_a_device_busy() {
    let storage = Storage::start(2);
    let folder = Room::new("client");
    let client = Client::start(settings(&storage, &folder)).await.unwrap();
    client.sign_in(Arc::new(storage.person().clone()));
    let answer = RefreshAnswerWire::NotTheNewest { attempt: 1 }.encode();
    let says = Fate::says_with(SessionRefreshAnswer {}, &answer.unwrap());
    for _ in 0..20 {
        storage.state().fate(Verb::SessionRefresh, says.clone());
    }
    let refresh = client.refresh(Renews::of(storage.person()));
    let why = refresh.await.unwrap_err();
    assert_eq!(why, NotDone::Unknown(Lost::Odd));
    assert_eq!(storage.state().count(Verb::SessionRefresh), 3);
    client.stop().await;
}

/// A client with the limits of an app.
async fn as_in_an_app(storage: &Storage, folder: &Room, nodes: Vec<NodeAt>) -> Client {
    let settings = ClientSettings {
        nodes,
        limits: Limits::STANDARD,
        ..settings(storage, folder)
    };
    let client = Client::start(settings).await.unwrap();
    client.sign_in(Arc::new(storage.person().clone()));
    client
}

/// Waits until so many connections are open at the servers.
async fn until_open(storage: &Storage, wanted: &[usize]) {
    let as_wanted = async {
        while storage.state().open != wanted {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let ended = tokio::time::timeout(Duration::from_secs(5), as_wanted).await;
    let open = storage.state().open.clone();
    assert!(ended.is_ok(), "open: {open:?}, wanted: {wanted:?}");
}

/// What reached a server before its proof. Not the note about a signature: the person signs for the
/// server that has won, and a slower one may see that before it sees the end of its connection.
fn too_early(storage: &Storage) -> Vec<&'static str> {
    let mut early = storage.state().early.clone();
    early.retain(|what| *what != "a signature");
    early
}

/// One of two servers is off, or it takes the connection and never says a word. The other one needs a
/// second for its proof. Whoever opens an app then gets its answer soon, and does not wait out the 10 s
/// that a server may take. The same for a new credential. The connection to the silent one is closed
/// when the other has won, while the client still runs.
#[tokio::test(flavor = "multi_thread")]
async fn a_silent_server_holds_nobody_up() {
    for takes_connections in [false, true] {
        let mut storage = Storage::without_map();
        let there = storage.add_node(Proving::Late(Duration::from_secs(1)));
        let mut silent = storage.add_node(Proving::Never);
        // Packets arrive here, and nobody reads them.
        let off = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        if !takes_connections {
            silent.address = off.local_addr().unwrap();
            // Its true address is in no map, so the client knows only this one.
            storage.state().taken_out.insert(1);
        }
        storage.publish_map(1);
        // Which one a client tries first is chance. That it is never the silent one: once in 64.
        for round in 0..6 {
            let folder = Room::new("client");
            let client = as_in_an_app(&storage, &folder, vec![there, silent]).await;
            let begin = Instant::now();
            // After a refresh its connection is closed as well.
            let open: &[usize] = if round % 2 == 0 {
                client.ping().await.unwrap();
                &[0]
            } else {
                client.refresh(Renews::of(storage.person())).await.unwrap();
                &[]
            };
            let took = begin.elapsed();
            assert!(
                took < Duration::from_secs(5),
                "{takes_connections}: {took:?}"
            );
            until_open(&storage, open).await;
            client.stop().await;
            until_open(&storage, &[]).await;
        }
        let silent_one_was_tried = storage.state().made.contains(&1);
        assert_eq!(silent_one_was_tried, takes_connections);
    }
}

/// One server answers at once and cannot prove that it is the one of the map. The right one takes longer.
/// The fast one does not win, it does not end the wait for the other, and it hears nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_fast_server_without_a_proof_does_not_win() {
    let mut storage = Storage::without_map();
    let right = storage.add_node(Proving::Late(Duration::from_millis(700)));
    let wrong = storage.add_node(Proving::With(vec![proof::FORM, 1, 2, 3]));
    storage.publish_map(1);
    for _ in 0..4 {
        let folder = Room::new("client");
        let client = as_in_an_app(&storage, &folder, vec![wrong, right]).await;
        client.ping().await.unwrap();
        client.stop().await;
    }
    assert!(too_early(&storage).is_empty(), "{:?}", too_early(&storage));
    let asked = storage.state().asked.clone();
    assert!(asked.iter().all(|(node, _)| *node == 0), "{asked:?}");
}

/// Both servers are slow, so the client has connections to both. Only one of them hears who is there, and
/// each question goes out once, also those that write.
#[tokio::test(flavor = "multi_thread")]
async fn two_connections_are_not_two_questions() {
    let mut storage = Storage::without_map();
    for _ in 0..2 {
        storage.add_node(Proving::Late(Duration::from_millis(1500)));
    }
    storage.publish_map(1);
    let folder = Room::new("client");
    let client = as_in_an_app(&storage, &folder, storage.nodes()).await;
    client.store(SPACE, sealed(SPACE, b"a file")).await.unwrap();
    let won = {
        let state = storage.state();
        let mut made = state.made.clone();
        made.sort_unstable();
        assert_eq!(made, [0, 1], "both were tried");
        for verb in [Verb::Hello, Verb::MapGet, Verb::PackPut, Verb::PackCommit] {
            assert_eq!(state.count(verb), 1, "{verb:?}");
        }
        assert_eq!(state.commits.len(), 1);
        state.asked[0].0
    };
    assert!(too_early(&storage).is_empty(), "{:?}", too_early(&storage));
    assert_eq!(storage.person().was_asked(), 1, "signatures of the person");
    until_open(&storage, &[won]).await;
    client.stop().await;
}

/// All servers answer. The client stays with one of them and makes one connection.
#[tokio::test(flavor = "multi_thread")]
async fn a_healthy_storage_gets_one_connection_of_a_client() {
    let storage = Storage::start(3);
    let folder = Room::new("client");
    let client = Client::start(settings(&storage, &folder)).await.unwrap();
    client.sign_in(Arc::new(storage.person().clone()));
    for plain in [b"one", b"two"] {
        client.ping().await.unwrap();
        client.store(SPACE, sealed(SPACE, plain)).await.unwrap();
    }
    assert_eq!(storage.state().made.len(), 1);
    client.stop().await;
}

/// A server has an old address, where nobody is any more, and a new one. With one server alone there is
/// no other to go to, and still nobody waits for the old address.
#[tokio::test(flavor = "multi_thread")]
async fn the_dead_address_of_a_server_does_not_hide_its_other_one() {
    let storage = Storage::start(1);
    let there = storage.nodes()[0];
    let off = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let old = NodeAt {
        address: off.local_addr().unwrap(),
        ..there
    };
    let folder = Room::new("client");
    let client = as_in_an_app(&storage, &folder, vec![old, there]).await;
    let begin = Instant::now();
    client.ping().await.unwrap();
    let took = begin.elapsed();
    assert!(took < Duration::from_secs(5), "{took:?}");
    client.stop().await;
}

/// Three questions at the same time, on a new connection. All of them begin with the same server, and
/// there are two others. Says how each one ended.
async fn three_questions(storage: &Storage, person_needs: u64) -> Vec<Result<(), NotDone>> {
    let folder = Room::new("client");
    let client = Client::start(settings(storage, &folder)).await.unwrap();
    let client = Arc::new(client);
    client.sign_in(Arc::new(storage.person().clone()));
    let ping = || {
        let client = Arc::clone(&client);
        tokio::spawn(async move { client.ping().await.map(|_| ()) })
    };
    ping().await.unwrap().unwrap();
    client.network_changed();
    storage.person().takes_time(person_needs);
    let mut ends = Vec::new();
    for question in [ping(), ping(), ping()] {
        ends.push(question.await.unwrap());
    }
    client.stop().await;
    ends
}

/// The person has to open the keychain, and that takes longer than a client waits for a server. The
/// questions wait for it. None of them goes to another server, where the person would be asked again.
#[tokio::test(flavor = "multi_thread")]
async fn a_person_who_takes_time_is_asked_once() {
    let storage = Storage::start(3);
    let ends = three_questions(&storage, 5000).await;
    assert_eq!(ends, [Ok(()), Ok(()), Ok(())]);
    // Once for the first question of all, and once for these three.
    assert_eq!(storage.person().was_asked(), 2);
}

/// The person does not open the keychain. That is the end of all three questions, and nobody asks again
/// at the next server.
#[tokio::test(flavor = "multi_thread")]
async fn a_person_who_says_no_is_asked_once() {
    let storage = Storage::start(3);
    let person = storage.person().clone();
    let refuses = tokio::spawn(async move {
        while person.was_asked() < 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        // While the keychain waits for the person.
        person.refuses();
    });
    let ends = three_questions(&storage, 1000).await;
    refuses.await.unwrap();
    let no = Err(NotDone::NoNode(NoLink::NoCredential));
    assert_eq!(ends, [no.clone(), no.clone(), no]);
    assert_eq!(storage.person().was_asked(), 2);
}

/// The device was taken out of the account. The server that says so is believed by all three questions.
#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_was_taken_out_says_hello_once() {
    let storage = Storage::start(3);
    let what = WhatRevoked::Device;
    let revoked = Refusal::from(Revoked {
        what,
        proof: ProofSent::NotHere,
    });
    {
        let mut state = storage.state();
        state.fate(Verb::Hello, Fate::AsAlways);
        state.fate(Verb::Hello, Fate::Refused(revoked.clone()));
    }
    let ends = three_questions(&storage, 1000).await;
    for end in ends {
        let Err(NotDone::NoNode(NoLink::Refused(why))) = end else {
            panic!("{end:?}");
        };
        assert_eq!(why.to_show(), &revoked);
    }
    assert_eq!(storage.state().count(Verb::Hello), 2);
}

/// The signed entries that say who took this laptop out come behind the refusal, here at the beginning of a connection. The client keeps them for
/// whoever checks them, and says nothing about them itself.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_server_shows_beside_revoked_is_kept() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let client = as_in_an_app(&storage, &folder, storage.nodes()).await;
    let entry = TeamEntry {
        entry: TeamEntryBytes::new(vec![1, 2]).unwrap(),
        signatures: Signatures::new(vec![3]).unwrap(),
        cosigners: List::new(Vec::new()).unwrap(),
        passkeys: List::new(Vec::new()).unwrap(),
        names: Setting::Unset,
    };
    let head = TeamHead {
        account: ACCOUNT,
        place: first_entry(),
        state: hash48("azlin-test-v1", &[b"the team"]),
        times: hash48("azlin-test-v1", &[b"the times"]),
        signed: NOW,
    };
    let group = Arc::clone(&storage.state().group);
    let shown = RightProof {
        team: List::new(vec![entry]).unwrap(),
        space: List::new(Vec::new()).unwrap(),
        team_head: group.sign(head),
        space_head: Setting::Unset,
        certificate: group.certificate(),
    };
    let revoked = Refusal::from(Revoked {
        what: WhatRevoked::Device,
        proof: ProofSent::Follows,
    });
    let fate = Fate::RefusedWith(revoked, shown.encode().unwrap());
    storage.state().fate(Verb::Hello, fate);
    assert_eq!(client.shown_end(EndOf::Account), None);
    let why = client.ping().await.unwrap_err();
    assert!(
        matches!(why, NotDone::NoNode(NoLink::Refused(_))),
        "{why:?}"
    );
    let kept = client.shown_end(EndOf::Account).expect("a proof");
    assert_eq!(kept.to_show(), &shown);
    // Another person signs in.
    client.sign_in(Arc::new(storage.person().clone()));
    assert_eq!(client.shown_end(EndOf::Account), None);
}

/// The laptop of member 4 was taken out, and any question brings the proof. The client checks it with the key of the group that signs for this storage,
/// and says who it was. Before that answer there is nothing to check.
#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_is_out_says_who_took_it_out() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let client = as_in_an_app(&storage, &folder, storage.nodes()).await;
    let mut company = Company::new(1);
    company.waits(NOW.as_secs() - company.now().as_secs() - 3_600);
    company.lets_in(1, 4, Role::Member, &[]);
    let order = Op::DeviceRemove {
        which: Which::One { device: device(4) },
        wipe: Wipe::Keep,
    };
    company.adds(1, &[], order);
    let me = Me {
        device: device(4),
        member: member(4),
    };
    let log = TeamLog::new(company.account(), TrustedKeys::none());

    client.ping().await.unwrap();
    let nobody_says_so = client.was_taken_out(me, &log).await;
    assert_eq!(nobody_says_so, Err(NotShown::OnlyAWord));

    let root = company.settled().rows().unwrap().root();
    let group = Arc::clone(&storage.state().group);
    let shown = RightProof {
        team: List::new(company.entries().cloned().collect()).unwrap(),
        space: List::new(Vec::new()).unwrap(),
        team_head: group.sign(company.head_with(root)),
        space_head: Setting::Unset,
        certificate: group.certificate(),
    };
    let revoked = Refusal::from(Revoked {
        what: WhatRevoked::Device,
        proof: ProofSent::Follows,
    });
    let fate = Fate::RefusedWith(revoked, shown.encode().unwrap());
    storage.state().fate(Verb::Ping, fate);
    client.ping().await.unwrap_err();
    let out = client.was_taken_out(me, &log).await.unwrap();
    assert_eq!(out.entry, company.place());
    assert_eq!(out.by, OrderedBy::Member(member(1)));
    assert_eq!(out.what, What::Device { disk: Disk::Keep });

    // The same entries, and this one is another device.
    let other = Me {
        device: device(5),
        ..me
    };
    let why = client.was_taken_out(other, &log).await;
    assert_eq!(why, Err(NotShown::Entries(NotProven::NotAsked)));
    client.stop().await;
}

/// Bob wants to send his invoice to a request of another department. One server leaves an entry out, and the heads of the next one are from yesterday.
/// The third one shows it as it is, so the invoice goes to the right key. When all three leave the entry out, he hears that, and nothing is sent.
#[tokio::test(flavor = "multi_thread")]
async fn the_key_of_a_request_is_asked_at_another_server() {
    let storage = Storage::start(3);
    let folder = Room::new("client");
    let client = as_in_an_app(&storage, &folder, storage.nodes()).await;
    let request = RequestId::from_bytes([0x71; 16]);
    let mut company = Company::new(1);
    company.waits(NOW.as_secs() - company.now().as_secs());
    let mut space = Space::new(&company, 1, 7);
    let invoices = SpaceOp::RequestSet(FileRequest {
        request,
        key: seal_key(1),
        writer: None,
        expires: None,
        most_files: FileRequest::START_FILES,
        most_bytes: FileRequest::START_SIZE,
    });
    space.adds(&company, 1, Authority::Manager, invoices);
    let entries = show_request(
        &company.settled(),
        space.state(),
        &request,
        (&document_verifier(), company.now()),
        &mut |place| company.entry_at(place),
        &mut |place| space.entry_at(place),
    );
    let entries = entries.unwrap();

    let group = Arc::clone(&storage.state().group);
    let root = company.settled().rows().unwrap().root();
    // Any servers: their signature is not used.
    let list = *space.head(&company, &Servers::default()).told();
    let shown = |signed: Stamp| {
        let team = TeamHead {
            signed,
            ..company.head_with(root)
        };
        let list = Some(group.sign(SpaceHead { signed, ..list }));
        let proof = entries.clone();
        let proof = proof.with_heads(group.sign(team), list, group.certificate());
        proof.unwrap()
    };
    let right = shown(NOW);
    let of_yesterday = shown(Stamp::from_secs(NOW.as_secs() - 24 * 3_600));
    let without_the_entry = RightProof {
        space: List::new(Vec::new()).unwrap(),
        ..right.clone()
    };
    let says = |proof: &RightProof| {
        let rest = Rest::End;
        let fate = Fate::says_with(SpaceKeyGetAnswer { rest }, &proof.encode().unwrap());
        storage.state().fate(Verb::SpaceKeyGet, fate);
    };
    let asks = || client.checked_request(company.account(), (space.id(), request), None);

    for proof in [&without_the_entry, &of_yesterday, &right] {
        says(proof);
    }
    let made = asks().await.unwrap();
    assert_eq!(made.request.key, seal_key(1));
    assert_eq!(made.by, member(1));
    let mut asked = nodes_that_heard(&storage, Verb::SpaceKeyGet);
    asked.sort_unstable();
    assert_eq!(asked, [0, 1, 2]);

    for _ in 0..3 {
        says(&without_the_entry);
    }
    let why = asks().await.unwrap_err();
    assert_eq!(why, NotShown::Entries(NotProven::NotAsked));
    assert_eq!(nodes_that_heard(&storage, Verb::SpaceKeyGet).len(), 6);
    client.stop().await;
}

/// Five servers are near, and the one that leads is far away. Each of the five would win against it, name
/// the leader again, and use up one attempt.
#[tokio::test(flavor = "multi_thread")]
async fn a_leader_that_is_far_away_is_reached() {
    let mut storage = Storage::without_map();
    storage.add_node(Proving::Late(Duration::from_secs(1)));
    for near in 1..6 {
        storage.add_node(Proving::Honestly);
        storage.state().late.insert(near);
    }
    storage.publish_map(1);
    let folder = Room::new("client");
    let client = as_in_an_app(&storage, &folder, storage.nodes()).await;
    let unknown = sealed(SPACE, b"a file").id();
    assert_eq!(client.pack(SPACE, unknown).await.unwrap(), Found::NotThere);
    assert_eq!(storage.state().asked.last().unwrap().0, 0);
    client.stop().await;
}

/// The near server is cut off from the others and says so to the `hello`. The two that are far away are
/// good. The near one is not tried again in place of them, or it would use up every attempt.
#[tokio::test(flavor = "multi_thread")]
async fn a_near_server_that_is_cut_off_does_not_hide_the_others() {
    let mut storage = Storage::without_map();
    storage.add_node(Proving::Honestly);
    for _ in 0..2 {
        storage.add_node(Proving::Late(Duration::from_secs(1)));
    }
    storage.state().cut_off.insert(0);
    storage.publish_map(1);
    let folder = Room::new("client");
    let client = as_in_an_app(&storage, &folder, storage.nodes()).await;
    client.ping().await.unwrap();
    assert_ne!(storage.state().asked.last().unwrap().0, 0);
    client.stop().await;
}

/// Both servers are slow, and the one that loses the race leads. The write goes to it right afterwards:
/// that it was slower a moment ago does not count against it.
#[tokio::test(flavor = "multi_thread")]
async fn the_server_that_was_slower_can_lead() {
    // Which one wins is chance, so each of them leads three times.
    for leader in [0, 1, 0, 1, 0, 1] {
        let mut storage = Storage::without_map();
        for _ in 0..2 {
            storage.add_node(Proving::Late(Duration::from_millis(700)));
        }
        storage.publish_map(1);
        {
            let mut state = storage.state();
            state.leader = leader;
            state.late.insert(1 - leader);
        }
        let folder = Room::new("client");
        let client = as_in_an_app(&storage, &folder, storage.nodes()).await;
        let unknown = sealed(SPACE, b"a file").id();
        assert_eq!(client.pack(SPACE, unknown).await.unwrap(), Found::NotThere);
        assert_eq!(storage.state().asked.last().unwrap().0, leader);
        client.stop().await;
    }
}
