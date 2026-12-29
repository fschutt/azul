//! The signed map of the storage: whom the client believes, and what it does when nodes come and go.

mod common;

use std::{sync::Arc, time::Duration};

use azlin_client::{Anchors, Client, ClientSettings, Found, Limits, NoMap, NotDone};
use azlin_cluster_map::fixture;
use azlin_contract::native::Verb;
use azlin_wire::ids::MapEpoch;
use azul_testroom::Room;
use common::{
    bytes_of_folder,
    device::settings,
    seal::sealed,
    storage::{Proving, Storage},
    LIMITS, SPACE,
};

async fn start(storage: &Storage, settings: ClientSettings) -> Client {
    let client = Client::start(settings).await.unwrap();
    client.sign_in(Arc::new(storage.person().clone()));
    client
}

/// A node with a good key of its own sends a map that the operator of this storage has not signed.
/// The nodes in it would get every pack from then on.
#[tokio::test(flavor = "multi_thread")]
async fn a_map_with_the_signature_of_somebody_else_is_not_taken() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let anchors = Anchors {
        root: fixture::root_of(9).id(),
        ..Storage::anchors()
    };
    let client = start(
        &storage,
        ClientSettings {
            anchors,
            ..settings(&storage, &folder)
        },
    )
    .await;
    let before = bytes_of_folder(folder.path());
    let why = client.ping().await.unwrap_err();
    assert_eq!(why, NotDone::Map(NoMap::NotSigned));
    assert_eq!(bytes_of_folder(folder.path()), before);
    assert_eq!(storage.state().count(Verb::Ping), 0);
    client.stop().await;
}

/// The program was given one address, long ago. That server is gone, and the storage has others.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_goes_on_without_any_node_of_its_settings() {
    let storage = Storage::start(3);
    let folder = Room::new("client");
    let only_one = || ClientSettings {
        nodes: storage.nodes()[..1].to_vec(),
        limits: Limits {
            // For the server that is gone.
            connect: Duration::from_secs(2),
            ..LIMITS
        },
        ..settings(&storage, &folder)
    };
    let client = start(&storage, only_one()).await;
    client.ping().await.unwrap();
    client.stop().await;
    storage.kill(0);

    let client = start(&storage, only_one()).await;
    let pack = sealed(SPACE, b"a file");
    let (id, bytes) = (pack.id(), pack.bytes().to_vec());
    client.store(SPACE, pack).await.unwrap();
    assert_eq!(client.pack(SPACE, id).await.unwrap(), Found::Here(bytes));
    client.stop().await;
}

/// The storage has got a new map while the client was busy. The node refuses the upload under the
/// old one, and the client fetches the new one and sends the pack again.
#[tokio::test(flavor = "multi_thread")]
async fn an_upload_under_an_old_map_is_sent_again_under_the_new_one() {
    let mut storage = Storage::start(1);
    let folder = Room::new("client");
    let client = start(&storage, settings(&storage, &folder)).await;
    client.ping().await.unwrap();
    storage.add_node(Proving::Honestly);
    storage.publish_map(2);
    client.store(SPACE, sealed(SPACE, b"a file")).await.unwrap();
    let state = storage.state();
    assert_eq!((state.count(Verb::MapGet), state.commits.len()), (2, 1));
    drop(state);
    client.stop().await;
}

/// A server that was taken out of the storage shows a map from the time when it was still in, and
/// calls it a newer one. The number stands in what is signed.
#[tokio::test(flavor = "multi_thread")]
async fn an_older_map_is_refused_also_after_a_restart() {
    let storage = Storage::start(2);
    storage.publish_map(2);
    let folder = Room::new("client");
    let client = start(&storage, settings(&storage, &folder)).await;
    client.ping().await.unwrap();
    client.stop().await;

    let old = storage.signed_map(&fixture::map_key(0), MapEpoch::new(1).unwrap());
    storage.state().map = Some((MapEpoch::new(3).unwrap(), old));
    let client = start(&storage, settings(&storage, &folder)).await;
    let before = bytes_of_folder(folder.path());
    let why = client
        .store(SPACE, sealed(SPACE, b"a file"))
        .await
        .unwrap_err();
    assert_eq!(
        why,
        NotDone::Map(NoMap::Older {
            seen: 2,
            offered: 1
        })
    );
    assert_eq!(bytes_of_folder(folder.path())["map"], before["map"]);
    client.stop().await;
}
