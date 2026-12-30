//! Whether the servers are there: with real connections, and the time of the rounds cut short.

mod common;

use std::{
    sync::{
        mpsc::{channel, Receiver},
        Arc, Mutex,
    },
    time::Duration,
};

use azlin_client::{
    Account, Client, ClientSettings, HelloNeeds, Introduction, Limits, Listener, Looked,
    NoCredential, NodeAt, NotDone, Share,
};
use azlin_contract::{
    native::Verb,
    silent::{Heard, Miss, Network, News, Pace, Verdict},
};
use azlin_creds::refresh::RefreshRequest;
use azlin_regbase::{Challenge, Exporter};
use azlin_wire::refuse::{Refusal, Revoked, WhatRevoked};
use azul_testroom::Room;
use common::{
    device::settings,
    person::Person,
    storage::{Fate, Proving, Storage},
    LIMITS,
};

/// A server that is off is waited for this long. A debug build needs a second for a handshake on a busy machine.
const CONNECT: Duration = Duration::from_secs(4);

/// The longest round. Each of its three steps is longer than [`CONNECT`].
const LONGEST: Duration = Duration::from_secs(30);

fn short(storage: &Storage, folder: &Room) -> ClientSettings {
    ClientSettings {
        limits: Limits {
            connect: CONNECT,
            ..LIMITS
        },
        ..settings(storage, folder)
    }
}

async fn signed_in(storage: &Storage, settings: ClientSettings) -> Arc<Client> {
    let client = Client::start(settings).await.unwrap();
    client.sign_in(Arc::new(storage.person().clone()));
    Arc::new(client)
}

async fn heard(client: &Client, nodes: &[NodeAt]) -> Vec<Option<Heard>> {
    let signs = client.signs(Share::draw(), LONGEST).await.unwrap();
    let heard = |node: &NodeAt| signs.get(&node.id).map(|sign| sign.heard);
    nodes.iter().map(heard).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn each_server_is_asked_and_the_one_that_is_off_is_seen() {
    let storage = Storage::start(3);
    let folder = Room::new("client");
    let client = signed_in(&storage, short(&storage, &folder)).await;
    let nodes = storage.nodes();
    let answer = Some(Heard::Answer);
    assert_eq!(heard(&client, &nodes).await, [answer; 3]);
    assert_eq!(storage.state().count(Verb::Ping), 3);

    storage.kill(1);
    let nothing = Some(Heard::Nothing);
    assert_eq!(heard(&client, &nodes).await, [answer, nothing, answer]);
    client.stop().await;
    let after = client.signs(Share::draw(), LONGEST).await;
    assert_eq!(after.unwrap_err(), NotDone::Stopped);
}

/// Another server stands at the address now, an honest one, and it answers. It is not the one that was meant.
#[tokio::test(flavor = "multi_thread")]
async fn whoever_has_the_address_and_not_the_key_is_no_sign_of_life() {
    let mut storage = Storage::without_map();
    let gone = storage.add_node(Proving::Honestly);
    let other = storage.add_node(Proving::Honestly);
    let folder = Room::new("client");
    let settings = ClientSettings {
        nodes: vec![NodeAt {
            address: other.address,
            ..gone
        }],
        ..short(&storage, &folder)
    };
    let client = signed_in(&storage, settings).await;
    assert_eq!(heard(&client, &[gone]).await, [Some(Heard::NoProof)]);
    client.stop().await;
    assert_eq!(storage.state().heard, 0, "something was sent");
}

/// The device was taken out of the account. The storage says so to every question, and it is there.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_refuses_this_device_is_there() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let client = signed_in(&storage, short(&storage, &folder)).await;
    let refusal = Refusal::Revoked(Revoked {
        what: WhatRevoked::Device,
    });
    storage.state().fate(Verb::Hello, Fate::Refused(refusal));
    let nodes = storage.nodes();
    assert_eq!(heard(&client, &nodes).await, [Some(Heard::Answer)]);
    client.stop().await;
}

/// The server takes the connection, proves its key, reads the question, and then says nothing. The round goes on without it,
/// long before the client has given up the connection.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_hangs_does_not_hold_up_the_round() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let settings = ClientSettings {
        limits: Limits {
            connect: Duration::from_secs(60),
            answer: Duration::from_secs(60),
            ..LIMITS
        },
        ..settings(&storage, &folder)
    };
    let client = signed_in(&storage, settings).await;
    storage.state().fate(Verb::Ping, Fate::Silence);
    let began = std::time::Instant::now();
    assert_eq!(
        heard(&client, &storage.nodes()).await,
        [Some(Heard::Nothing)]
    );
    assert!(began.elapsed() < LONGEST, "{:?}", began.elapsed());
    client.stop().await;
}

/// An account whose keychain closes in front of the first question. The person is away, so whoever asks waits.
struct Keychain {
    person: Person,
    needs: Mutex<HelloNeeds>,
    /// Closed when the test drops its end.
    person_is_back: Mutex<Receiver<()>>,
}

impl Account for Keychain {
    fn hello_needs(&self) -> HelloNeeds {
        *self.needs.lock().unwrap()
    }

    fn hello(&self, exporter: &Exporter) -> Result<Introduction, NoCredential> {
        *self.needs.lock().unwrap() = HelloNeeds::APerson;
        // drop: whatever ends the wait, the person is back
        let _ = self.person_is_back.lock().unwrap().recv();
        self.person.hello(exporter)
    }

    fn renewal(&self, challenge: &Challenge) -> Result<RefreshRequest, NoCredential> {
        self.person.renewal(challenge)
    }
}

/// Four servers, and a keychain that is open or closes at the worst moment. The person is asked at most once, whatever the
/// number of servers and rounds, and still it is seen which servers are there.
#[tokio::test(flavor = "multi_thread")]
async fn a_closed_keychain_is_not_asked_for_again_and_again() {
    for (needs, asked) in [(HelloNeeds::APerson, 0), (HelloNeeds::Nothing, 1)] {
        let storage = Storage::start(4);
        let folder = Room::new("client");
        let (back, person_is_back) = channel();
        let keychain = Arc::new(Keychain {
            person: storage.person().clone(),
            needs: Mutex::new(needs),
            person_is_back: Mutex::new(person_is_back),
        });
        let client = Client::start(short(&storage, &folder)).await.unwrap();
        client.sign_in(Arc::clone(&keychain) as Arc<dyn Account>);
        for round in 0..3 {
            let heard = heard(&client, &storage.nodes()).await;
            let count = |what| heard.iter().filter(|one| **one == Some(what)).count();
            // Three are asked by a stranger. The first round with the open keychain has lost its first server to the wait.
            let is_first = round == 0 && asked == 1;
            assert_eq!(count(Heard::Answer), 3, "round {round}: {heard:?}");
            assert_eq!(count(Heard::Nothing), usize::from(is_first), "{heard:?}");
            assert_eq!(count(Heard::NotAsked), usize::from(!is_first), "{heard:?}");
        }
        drop(back);
        client.stop().await;
        assert_eq!(keychain.person.was_asked(), asked);
    }
}

/// The keychain has closed, and the connections of before are still there. All four servers are asked over them. Without them
/// only three would be asked.
#[tokio::test(flavor = "multi_thread")]
async fn the_connections_that_are_there_need_no_keychain() {
    let storage = Storage::start(4);
    let folder = Room::new("client");
    let (back, person_is_back) = channel();
    // The person is there the whole time.
    drop(back);
    let keychain = Arc::new(Keychain {
        person: storage.person().clone(),
        needs: Mutex::new(HelloNeeds::Nothing),
        person_is_back: Mutex::new(person_is_back),
    });
    let client = Client::start(short(&storage, &folder)).await.unwrap();
    client.sign_in(Arc::clone(&keychain) as Arc<dyn Account>);
    // The first round makes one connection and the second one the other three.
    for connections in [1, 4] {
        *keychain.needs.lock().unwrap() = HelloNeeds::Nothing;
        heard(&client, &storage.nodes()).await;
        assert_eq!(keychain.person.was_asked(), connections);
    }
    *keychain.needs.lock().unwrap() = HelloNeeds::APerson;
    let answer = Some(Heard::Answer);
    assert_eq!(heard(&client, &storage.nodes()).await, [answer; 4]);
    assert_eq!(keychain.person.was_asked(), 4);
    client.stop().await;
}

/// The operator takes a server out of the storage and switches it off. The device still has the old map.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_was_taken_out_is_not_missed() {
    let storage = Storage::start(3);
    let folder = Room::new("client");
    let client = signed_in(&storage, short(&storage, &folder)).await;
    let nodes = storage.nodes();
    let answer = Some(Heard::Answer);
    assert_eq!(heard(&client, &nodes).await, [answer; 3]);

    storage.state().taken_out.insert(2);
    storage.publish_map(2);
    storage.kill(2);
    assert_eq!(heard(&client, &nodes).await, [answer, answer, None]);
    client.stop().await;
}

/// The program on top: it keeps what it was told.
#[derive(Default)]
struct Told(Mutex<Vec<Looked>>);

impl Listener for Told {
    fn network(&self) -> Network {
        Network::NotKnown
    }

    fn looked(&self, round: Looked) {
        self.0.lock().unwrap().push(round);
    }
}

impl Told {
    /// Waits until a round has said this, and gives all the news up to then.
    async fn until(&self, is_it: impl Fn(&Looked) -> bool) -> Vec<News<azlin_client::NodeId>> {
        let look = || {
            let mut rounds = self.0.lock().unwrap();
            let at = rounds.iter().position(&is_it)?;
            let news = rounds.drain(..=at).flat_map(|round| round.news);
            Some(news.collect())
        };
        let wait = async {
            loop {
                if let Some(news) = look() {
                    return news;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(120), wait)
            .await
            .expect("no round has said it")
    }
}

/// The whole of it: three servers answer, one falls silent and is named once, and the client ends the rounds when it is
/// stopped.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_hears_once_which_server_is_silent() {
    let storage = Storage::start(3);
    let folder = Room::new("client");
    let client = signed_in(&storage, short(&storage, &folder)).await;
    let told = Arc::new(Told::default());
    let pace = Pace {
        every: Duration::from_millis(200),
        round: LONGEST,
        pause: LONGEST * 2,
        limit: Duration::from_millis(300),
    };
    client.watch(pace, Arc::clone(&told) as Arc<dyn Listener>);
    let news = told
        .until(|round| round.verdict == Verdict::AllAnswer)
        .await;
    assert_eq!(news, []);

    let silent = storage.nodes()[1].id;
    storage.kill(1);
    let is_named = |round: &Looked| matches!(round.verdict, Verdict::Silent(_));
    let named = [News::Silent(silent, Miss::NoAnswer)];
    assert_eq!(told.until(is_named).await, named);
    assert_eq!(told.until(is_named).await, [], "it was said already");

    client.stop().await;
    told.0.lock().unwrap().clear();
    tokio::time::sleep(pace.every * 3).await;
    assert_eq!(told.0.lock().unwrap().len(), 0, "it asks after the stop");
}
