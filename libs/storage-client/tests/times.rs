//! How a device comes to know what time it is, and what it does when it cannot.

mod common;

use std::{sync::Arc, time::Duration};

use azlin_client::{Client, HeadStep, NoTime, NoWord, Unsure};
use azlin_contract::native::Verb;
use azlin_seams::Span;
use azul_testroom::Room;
use common::{
    device::{settings, Device, Shared},
    group::{earlier, later, NOW},
    storage::{Fate, Storage},
};

const ANNA: u8 = 1;

struct Bench {
    storage: Storage,
    client: Client,
    _folder: Room,
}

async fn bench(nodes: usize) -> Bench {
    let storage = Storage::start(nodes);
    let folder = Room::new("client");
    let client = Client::start(settings(&storage, &folder)).await.unwrap();
    client.sign_in(Arc::new(storage.person().clone()));
    Bench {
        storage,
        client,
        _folder: folder,
    }
}

/// A server has the time signed at once and keeps the answer for a while. The device counts from its question. With three hours instead of
/// three seconds, a head of three hours ago would look new otherwise.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_was_held_up_does_not_set_the_device_back() {
    let bench = bench(1).await;
    let held = Fate::Held(Duration::from_secs(3));
    bench.storage.state().fate(Verb::Ping, held);
    let time = bench.client.time().await.unwrap().unwrap().time();
    assert!(time >= later(Span::secs(3)), "{time:?}");
    assert!(time < later(Span::minutes(1)), "{time:?}");
}

/// The clock of one server went back by a day. A second one is asked, and when it says the same, the device says that it does not know.
#[tokio::test(flavor = "multi_thread")]
async fn an_earlier_time_asks_a_second_server() {
    let bench = bench(3).await;
    assert_eq!(bench.storage.state().count(Verb::Ping), 0);
    let first = bench.client.time().await.unwrap().unwrap();
    assert!(first.time() >= NOW);
    // Somebody signs in again, and the time is asked for anew.
    bench
        .client
        .sign_in(Arc::new(bench.storage.person().clone()));
    assert_eq!(bench.client.known_time(), None);
    let yesterday = earlier(Span::days(1));
    bench.storage.state().clocks = (0..3).map(|node| (node, yesterday)).collect();
    let said = bench.client.time().await.unwrap();
    assert_eq!(said, Err(NoTime::ClocksDiffer));
    assert_eq!(bench.client.known_time(), None);
    let state = bench.storage.state();
    let pings = state.asked.iter().filter(|(_, verb)| *verb == Verb::Ping);
    let [_, second, third] = pings.map(|(node, _)| *node).collect::<Vec<_>>()[..] else {
        panic!("three times: {:?}", state.asked);
    };
    assert_ne!(second, third, "not the same server again");
}

/// The clock of the computer stood still for an hour, and the head was signed just now. So it seems to come from the future, and the device
/// asks what time it is before it says anything bad of a server.
#[tokio::test(flavor = "multi_thread")]
async fn a_head_from_the_future_asks_for_the_time_again() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let anna = Device::new(&storage, &shared, ANNA).await;
    assert!(anna.client.time().await.unwrap().is_ok());
    let before = storage.state().count(Verb::Ping);
    storage.state().clocks.insert(0, later(Span::hours(1)));
    let step = anna.look(None).await;
    assert!(matches!(step, HeadStep::NoneYet(_)), "{step:?}");
    assert_eq!(storage.state().count(Verb::Ping), before + 1);
}

/// The metadata group cannot sign now. "This space has no head" is only the word of a server then, and an app that believed it would show an
/// empty folder.
#[tokio::test(flavor = "multi_thread")]
async fn without_a_signature_an_empty_space_is_not_known() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let anna = Device::new(&storage, &shared, ANNA).await;
    storage.state().signs_nothing = true;
    let step = anna.look(None).await;
    let unsigned = HeadStep::NotKnown(Unsure::NothingYet(NoWord::NotSigned));
    assert_eq!(step, unsigned);
}
