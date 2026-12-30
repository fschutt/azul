//! The orders of the operator to one server, over a real connection to servers in this process.

mod common;

use azlin_client::{Client, DeskSalt, Lost, NotDone, OrderDesk};
use azlin_contract::native::Verb;
use azlin_wire::{
    refuse::{RetryAfter, WhyWait},
    values::Wait,
    verbs::{DeskSays, NodeOrderAnswer},
};
use azul_testroom::Room;
use common::{
    device::settings,
    storage::{Fate, Storage},
};

const SALT: DeskSalt = DeskSalt::from_bytes([7; 32]);

fn says(says: DeskSays, body: &[u8]) -> Fate {
    Fate::says_with(NodeOrderAnswer { salt: SALT, says }, body)
}

/// Which server was asked for something about its orders each time.
fn asked(storage: &Storage) -> Vec<usize> {
    let state = storage.state();
    let orders = state
        .asked
        .iter()
        .filter(|(_, verb)| *verb == Verb::NodeOrder);
    orders.map(|(node, _)| *node).collect()
}

/// The program of the operator, which signs in nowhere, beside three servers.
async fn beside_three() -> (Storage, Client, Room) {
    let storage = Storage::start(3);
    let folder = Room::new("orders");
    let client = Client::start(settings(&storage, &folder)).await.unwrap();
    (storage, client, folder)
}

/// Every other write is sent again when its answer gets lost, because the storage knows it by its name. An order would be carried out a second time.
#[tokio::test(flavor = "multi_thread")]
async fn an_order_whose_answer_gets_lost_is_not_sent_again() {
    let (storage, client, _folder) = beside_three().await;
    let server = storage.nodes()[1].id;
    // the client sees the same, whether the question got lost or the answer
    storage.state().fate(Verb::NodeOrder, Fate::QuestionLost);
    let order = client.node_order(server, OrderDesk::Store, vec![1, 2, 3], &[]);
    assert!(matches!(order.await, Err(NotDone::Unknown(_))));
    assert_eq!(asked(&storage), [1]);
    client.stop().await;
}

/// The second server is asked and no other, also when it sends us away.
#[tokio::test(flavor = "multi_thread")]
async fn an_order_goes_to_its_server_alone() {
    let (storage, client, _folder) = beside_three().await;
    let server = storage.nodes()[1].id;
    let hears = |fate| storage.state().fate(Verb::NodeOrder, fate);

    hears(says(DeskSays::Salt, &[]));
    let salt = client.desk_salt(server, OrderDesk::Machine).await;
    assert_eq!(salt.map(|salt| *salt.to_show()), Ok(SALT));

    hears(says(DeskSays::Answer, b"AZANSWER1 the answer"));
    let order = client.node_order(server, OrderDesk::Store, vec![1, 2, 3], &[4]);
    assert_eq!(order.await, Ok(b"AZANSWER1 the answer".to_vec()));
    assert_eq!(asked(&storage), [1, 1]);

    // "I may be cut off, ask another one" makes no other server the right one
    let (wait, why) = (Wait::new(5).unwrap(), WhyWait::TooFew);
    hears(Fate::Refused(RetryAfter { wait, why }.into()));
    hears(says(DeskSays::Answer, b"AZANSWER1 later"));
    let order = client.node_order(server, OrderDesk::Store, vec![1, 2, 3], &[]);
    assert_eq!(order.await, Ok(b"AZANSWER1 later".to_vec()));
    assert_eq!(asked(&storage), [1; 4]);
    client.stop().await;
}

/// A server that answers something else has perhaps carried the order out, so nobody says that it did not.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_to_another_question_is_none() {
    let (storage, client, _folder) = beside_three().await;
    let server = storage.nodes()[0].id;
    let hears = |fate| storage.state().fate(Verb::NodeOrder, fate);

    hears(says(DeskSays::Salt, &[]));
    let order = client.node_order(server, OrderDesk::Store, vec![1, 2, 3], &[]);
    assert_eq!(order.await, Err(NotDone::Unknown(Lost::Odd)));

    hears(says(DeskSays::Answer, b"not asked for"));
    let salt = client.desk_salt(server, OrderDesk::Store).await;
    assert_eq!(salt.map(|_| ()), Err(NotDone::NoAnswer(Lost::Odd)));
    client.stop().await;
}
