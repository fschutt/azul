//! Orders as they come over a connection: whom the server hears, how much of a body it takes, and what it does when init is silent.

use std::sync::Mutex;
use std::time::Duration;

use azlin_mesh::Id;
use azlin_orders::{
    answer_line, read_answer, seal, Act, Digest, Ended, HexBytes, Number, OrderSet, OsRng, Refusal,
    ServerId, Unsure, Zeroizing,
};
use azlin_proto::placement::fixture;
use azlin_proto::placement::sign::{key_trust, MapKey};
use azlin_regbase::AccountId;
use azlin_wire::limits::NODE_ORDER_FILE_MOST;
use azlin_wire::values::{OrderFileLength, OrderLength};
use futures::future::BoxFuture;
use futures::FutureExt as _;

use super::super::between::Broke;
use super::store_desk::Works;
use super::*;
use crate::contract::orders::passed_on::{answer_file, id_of, salt_text, PassedOn, SALT_FILE};
use crate::contract::orders::{
    desk_number, ItsPaper, MachineDone, MachineNo, MachineOrder, StoreDone, StoreNo, StoreOrder,
    Ticket,
};

/// What the node was asked to do.
#[derive(Default)]
struct Heard(Mutex<Vec<(StoreOrder, Vec<u8>)>>);

impl Heard {
    fn all(&self) -> Vec<(StoreOrder, Vec<u8>)> {
        self.0.lock().unwrap().clone()
    }
}

impl Works for Heard {
    fn carry_out(
        &self,
        order: StoreOrder,
        file: Zeroizing<Vec<u8>>,
    ) -> BoxFuture<'_, Result<StoreDone, StoreNo>> {
        let takes_long = order == StoreOrder::Snapshot;
        self.0.lock().unwrap().push((order, file.to_vec()));
        async move {
            if takes_long {
                tokio::time::sleep(3 * WAITS).await;
                return Ok(StoreDone::SnapshotMade);
            }
            Ok(StoreDone::Account(ItsPaper::NoAccount))
        }
        .boxed()
    }
}

/// A body that says how much of it was taken.
struct Taken {
    rest: Bytes,
    bytes: usize,
}

impl Body for Taken {
    async fn next(&mut self, most: usize) -> Result<Option<Bytes>, Broke> {
        if self.rest.is_empty() {
            return Ok(None);
        }
        let piece = self.rest.split_to(most.min(self.rest.len()));
        self.bytes += piece.len();
        Ok(Some(piece))
    }
}

struct Server {
    folder: tempfile::TempDir,
    desks: Desks,
    heard: Arc<Heard>,
}

const PATIENCE: Duration = Duration::from_millis(600);

/// After this time the desk of the storage lets an order go on.
const WAITS: Duration = Duration::from_millis(200);

fn me() -> Id {
    Id::parse(&"0a".repeat(48)).unwrap()
}

impl Server {
    fn new() -> Server {
        let folder = tempfile::tempdir().unwrap();
        let heard = Arc::new(Heard::default());
        let asked = folder.path().join("asked");
        std::fs::create_dir(&asked).unwrap();
        let salt = salt_text(&DeskSalt::from_bytes([5; 32]));
        std::fs::write(folder.path().join(SALT_FILE), salt).unwrap();
        let works = Arc::<Heard>::clone(&heard);
        Server {
            desks: Desks {
                store: StoreDesk::new(folder.path().join("desk"), me(), works, WAITS),
                machine: MachineDesk::with(&asked, folder.path(), PATIENCE),
            },
            folder,
            heard,
        }
    }

    async fn number(&self, desk: OrderDesk) -> ServerId {
        desk_number(&me(), desk, &self.desks.salt(desk).await.unwrap())
    }

    /// Brings `order` with `file` behind it. It says what came of it, and how many bytes the server took.
    async fn bring(
        &self,
        desk: OrderDesk,
        order: &[u8],
        file: &[u8],
        says: usize,
    ) -> (Result<String, Refused>, usize) {
        let what = OrderAsk::CarryOut {
            order: OrderLength::new(order.len() as u64).unwrap(),
            file: OrderFileLength::new(says as u64).unwrap(),
        };
        let mut body = Taken {
            rest: Bytes::from([order, file].concat()),
            bytes: 0,
        };
        let ask = NodeOrder { desk, what };
        let answer = self.desks.answer(asks(), ask, &mut body).await;
        let line = answer.map(|(_, line)| String::from_utf8(line.unwrap().to_vec()).unwrap());
        (line, body.bytes)
    }
}

/// The operator's map key, and the same key as everybody knows it.
fn operator() -> MapKey {
    fixture::map_key(1)
}

fn asks() -> Asks {
    let rows = [fixture::vouched(&operator(), 0)];
    Asks {
        trust: key_trust(Some(&fixture::issuer()), &[], &rows),
        now: 1,
        began: Read::NotThere,
    }
}

fn sealed<S: OrderSet>(by: &MapKey, server: ServerId, number: u64, order: S) -> Vec<u8> {
    let number = Number::new(number);
    seal(
        by.order_keys(),
        server,
        number,
        &Act::Own(order),
        &mut OsRng,
    )
    .unwrap()
    .to_vec()
}

fn papers(file: &[u8]) -> StoreOrder {
    StoreOrder::TakePapers {
        sha384: Digest::of(file),
        bytes: file.len() as u64,
    }
}

type Said = Ended<StoreDone, StoreNo>;

fn said(line: &str) -> Said {
    read_answer(line.as_bytes()).unwrap()
}

/// He says that 3 MiB follow. With forty connections at a time that would be more memory than a small server has.
#[tokio::test(flavor = "multi_thread")]
async fn a_stranger_makes_no_server_hold_a_file() {
    let server = Server::new();
    let file = vec![7; NODE_ORDER_FILE_MOST as usize];
    let number = server.number(OrderDesk::Store).await;

    let made_up = vec![1; 900];
    let (answer, taken) = server
        .bring(OrderDesk::Store, &made_up, &file, file.len())
        .await;
    assert_eq!(answer, Err(no_order()));
    assert_eq!(taken, made_up.len());

    // a real order, with a key that nobody knows here
    let foreign = sealed(&fixture::map_key(9), number, 1, papers(&file));
    let (answer, taken) = server
        .bring(OrderDesk::Store, &foreign, &file, file.len())
        .await;
    assert_eq!(answer, Err(Refused::NotProven));
    assert_eq!(taken, foreign.len());

    // an order that the operator signed for another server, and that somebody brings here
    let elsewhere = sealed(&operator(), ServerId([1; 32]), 1, papers(&file));
    let (answer, taken) = server
        .bring(OrderDesk::Store, &elsewhere, &file, file.len())
        .await;
    assert_eq!(said(&answer.unwrap()), Ended::Refused(Refusal::OtherServer));
    assert_eq!(taken, elsewhere.len());
    assert!(server.heard.all().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_comes_whole_or_not_at_all() {
    let server = Server::new();
    let number = server.number(OrderDesk::Store).await;
    let file: Vec<u8> = (0..200_000_u32).map(|n| n.to_le_bytes()[0]).collect();

    let cut = sealed(&operator(), number, 1, papers(&file));
    let half = &file[..file.len() / 2];
    let (answer, _) = server.bring(OrderDesk::Store, &cut, half, file.len()).await;
    assert!(matches!(said(&answer.unwrap()), Ended::Refused(_)));
    assert!(server.heard.all().is_empty());

    let whole = sealed(&operator(), number, 2, papers(&file));
    let (answer, _) = server
        .bring(OrderDesk::Store, &whole, &file, file.len())
        .await;
    assert!(matches!(said(&answer.unwrap()), Ended::Done(_)));
    assert!(server.heard.all() == [(papers(&file), file)]);
}

/// The one who carries a signed order can write behind it what he likes. Nobody signed that.
#[tokio::test(flavor = "multi_thread")]
async fn bytes_behind_the_signature_are_no_part_of_an_order() {
    let server = Server::new();
    let number = server.number(OrderDesk::Store).await;
    let account = AccountId::from_bytes([3; 16]);
    let mut order = sealed(&operator(), number, 1, StoreOrder::ShowAccount { account });
    order.push(b'x');
    let (answer, _) = server.bring(OrderDesk::Store, &order, &[], 0).await;
    assert_eq!(answer, Err(no_order()));
    assert!(server.heard.all().is_empty());
}

/// The server is busy with something long. The operator hears that at once, can look at the server meanwhile, and gets the end when he asks for it.
#[tokio::test(flavor = "multi_thread")]
async fn a_long_order_goes_on_and_keeps_nobody_else_away() {
    let server = Server::new();
    let to = server.number(OrderDesk::Store).await;
    let give = |number, order| {
        let order = sealed(&operator(), to, number, order);
        let server = &server;
        async move {
            let (line, _) = server.bring(OrderDesk::Store, &order, &[], 0).await;
            said(&line.unwrap())
        }
    };
    let Ended::Done(StoreDone::GoesOn(ticket)) = give(1, StoreOrder::Snapshot).await else {
        panic!("it takes three times as long as the desk waits");
    };
    let account = AccountId::from_bytes([1; 16]);
    let look = give(2, StoreOrder::ShowAccount { account }).await;
    assert_eq!(look, Ended::Done(StoreDone::Account(ItsPaper::NoAccount)));
    let mut number = 3;
    let end = loop {
        match give(number, StoreOrder::HowItEnded(ticket)).await {
            Ended::Done(StoreDone::GoesOn(same)) => assert_eq!(same, ticket),
            end => break end,
        }
        number += 1;
        assert!(number < 100, "it goes on for ever");
        tokio::time::sleep(WAITS / 10).await;
    };
    assert_eq!(end, Ended::Done(StoreDone::SnapshotMade));
    // the order itself was carried out once
    let mut heard = server.heard.all();
    heard.retain(|(order, _)| *order == StoreOrder::Snapshot);
    assert_eq!(heard.len(), 1);
    let unknown = give(number + 1, StoreOrder::HowItEnded(Ticket::new(7))).await;
    assert!(matches!(unknown, Ended::No(StoreNo::NotThere { .. })));
}

#[test]
fn a_long_log_is_cut_to_its_newest_lines() {
    let log = "one\ntwo\nthree\n";
    assert_eq!(store_desk::newest(log, 1000), log);
    // `"three\n"` has 9 bytes in an answer, `"two\n"` 7
    assert_eq!(store_desk::newest(log, 16), "two\nthree\n");
    assert_eq!(store_desk::newest(log, 15), "three\n");
    assert_eq!(store_desk::newest(log, 3), "");
}

// ---- init -----------------------------------------------------------------------------------------------------------------------

/// An order in the folder that init reads, when there is one.
fn waits(server: &Server) -> Option<(String, PassedOn)> {
    let folder = std::fs::read_dir(server.folder.path().join("asked")).unwrap();
    folder.flatten().find_map(|entry| {
        let id = id_of(&entry.path())?.to_string();
        let passed = serde_json::from_slice(&std::fs::read(entry.path()).unwrap()).unwrap();
        Some((id, passed))
    })
}

async fn look_at_net(server: &Server) -> Vec<u8> {
    let number = server.number(OrderDesk::Machine).await;
    sealed(&operator(), number, 1, MachineOrder::LookAtNet)
}

#[tokio::test(flavor = "multi_thread")]
async fn an_order_to_the_machine_goes_to_init_as_it_came() {
    let server = Server::new();
    let order = look_at_net(&server).await;
    let done: Ended<MachineDone, MachineNo> = Ended::Done(MachineDone::Net(None));
    let line = answer_line(&done).unwrap();
    let init = async {
        loop {
            if let Some((id, passed)) = waits(&server) {
                let folder = server.folder.path().join("asked");
                std::fs::remove_file(folder.join(format!("{id}.order"))).unwrap();
                std::fs::write(answer_file(&folder, &id), &line).unwrap();
                return passed;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let ((answer, _), passed) =
        tokio::join!(server.bring(OrderDesk::Machine, &order, &[], 0), init);
    assert_eq!(answer, Ok(line.clone()));
    assert_eq!(passed.order, HexBytes(order));
    assert_eq!(passed.keys, asks().trust.rows());
    assert!(server.heard.all().is_empty());
}

/// Somebody who only carries bytes around makes init start no program.
#[tokio::test(flavor = "multi_thread")]
async fn init_hears_of_no_order_that_the_operator_has_not_signed() {
    let server = Server::new();
    let number = server.number(OrderDesk::Machine).await;
    let foreign = sealed(&fixture::map_key(9), number, 1, MachineOrder::LookAtNet);
    let (answer, _) = server.bring(OrderDesk::Machine, &foreign, &[], 0).await;
    assert_eq!(answer, Err(Refused::NotProven));
    assert_eq!(waits(&server), None);
}

/// Otherwise init would carry it out an hour later, when the operator has done something else long ago.
#[tokio::test(flavor = "multi_thread")]
async fn an_order_that_init_did_not_take_is_taken_back() {
    let server = Server::new();
    let order = look_at_net(&server).await;
    let (answer, _) = server.bring(OrderDesk::Machine, &order, &[], 0).await;
    assert_eq!(said(&answer.unwrap()), Ended::Refused(Refusal::Busy));
    assert_eq!(waits(&server), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_order_that_init_took_without_an_answer_is_not_known() {
    let server = Server::new();
    let order = look_at_net(&server).await;
    let init = async {
        while waits(&server).is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let (id, _) = waits(&server).unwrap();
        let file = server.folder.path().join(format!("asked/{id}.order"));
        std::fs::remove_file(file).unwrap();
    };
    let ((answer, _), ()) = tokio::join!(server.bring(OrderDesk::Machine, &order, &[], 0), init);
    let not_known = Ended::NotKnown(Unsure::NoAnswer);
    assert_eq!(said(&answer.unwrap()), not_known);
}
