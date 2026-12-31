//! How much stack a call of the client needs.
//!
//! A program calls the client from a thread that it has already. On macOS and iOS a second thread has
//! 512 KiB, and when a call needs more than there is, the whole program ends, without an error that it
//! could show. So every call stays below half of that, and the other half is for the program.
//!
//! A debug build needs several times as much as a release build. The limit holds for both.

mod common;

use std::{
    collections::BTreeSet,
    future::Future,
    sync::{Arc, Mutex},
    thread::{self, Builder},
};

use azlin_chain::{LogEnd, RestoreRow};
use azlin_client::{Client, Found, HeadStep, History, Instead, Moved, Named, Ours, Unneeded};
use azlin_cluster_map::fixture::map_key;
use azlin_known::Read;
use azlin_seams::{AccountId, RestoreEpoch};
use azlin_space_log::{EntryRef, Members, ReadSoFar};
use azlin_wire::ids::{MapEpoch, MapMark, ObjectName};
use azul_testroom::Room;
use common::{
    device::{settings, Device, Log, Shared},
    seal::sealed,
    storage::Storage,
    SPACE,
};
use tokio::runtime::Handle;

const STACK: usize = 256 * 1024;

const ANNA: u8 = 1;
const BOB: u8 = 2;

/// Waits for `call` on a thread with so little stack. When it is too little, the program of this test
/// ends there.
fn on_a_small_stack<T: Send>(call: impl Future<Output = T> + Send) -> T {
    let runtime = Handle::current();
    thread::scope(|scope| {
        let thread = Builder::new().stack_size(STACK);
        let thread = thread.spawn_scoped(scope, move || runtime.block_on(call));
        thread.unwrap().join().unwrap()
    })
}

/// Before each entry that the client asks for, the device gets another network and the storage a newer
/// map. So one call waits for the next as deep as it can go: the look for an entry, that one for the
/// map, and that one for a new connection.
struct Restless<'a> {
    log: Log<'a>,
    client: &'a Client,
    storage: &'a Storage,
    /// They are signed before the test begins, on a thread with more stack.
    maps: Mutex<Vec<(MapMark, Vec<u8>)>>,
}

impl Restless<'_> {
    fn left(&self) -> usize {
        self.maps.lock().unwrap().len()
    }
}

impl History for Restless<'_> {
    fn account(&self) -> AccountId {
        self.log.account()
    }

    async fn ours(&self) -> Read<Ours> {
        self.log.ours().await
    }

    async fn opened(&self, entry: &EntryRef) -> Read<Vec<u8>> {
        if let Some(newer) = self.maps.lock().unwrap().pop() {
            self.storage.state().map = Some(newer);
        }
        self.client.network_changed();
        self.log.opened(entry).await
    }

    fn members(&self) -> &dyn Members {
        self.log.members()
    }

    fn lists(&self) -> &dyn ReadSoFar {
        self.log.lists()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_work_on_a_head_fits_on_a_small_stack() {
    let (storage, shared) = (Storage::start(1), Shared::default());
    let anna = Device::new(&storage, &shared, ANNA).await;
    let bob = Device::new(&storage, &shared, BOB).await;
    for file in ["1.txt", "2.txt", "3.txt", "4.txt"] {
        anna.add(file);
        anna.sync(None).await.unwrap();
        if file == "1.txt" {
            bob.sync(None).await.unwrap();
        }
    }
    bob.add("bob.txt");
    let signed = |epoch| storage.signed_map(&map_key(0), MapEpoch::new(epoch).unwrap());
    let restless = Restless {
        log: bob.log(),
        client: &bob.client,
        storage: &storage,
        maps: Mutex::new((2..16).rev().map(signed).collect()),
    };

    let left = restless.left();
    let step = on_a_small_stack(bob.client.look(SPACE, None, &restless)).unwrap();
    let HeadStep::Merge { theirs, .. } = step else {
        panic!("{step:?}");
    };
    assert!(left - restless.left() >= 3, "it has read three entries");

    // Anna is faster, so Bob's entry is not the head, and hers is measured inside the same call.
    let entry = bob.make_entry(theirs.base()).await.unwrap();
    anna.add("5.txt");
    anna.sync(None).await.unwrap();
    let new = bob.head_of(&entry);
    let moving = bob.client.move_head(theirs.base(), &new, None, &restless);
    let moved = on_a_small_stack(moving).unwrap();
    let Moved::No(HeadStep::Merge { .. }) = moved else {
        panic!("{moved:?}");
    };

    let restore = RestoreEpoch::new(1);
    storage.announce(&[map_key(0)], 1, SPACE, LogEnd::Empty);
    let notice = on_a_small_stack(bob.client.restore_record(SPACE, restore)).unwrap();
    let Found::Here(notice) = notice else {
        panic!("it was announced");
    };
    {
        let mut state = storage.state();
        state.heads.clear();
        state.restores.insert(SPACE, restore);
    }
    let step = on_a_small_stack(bob.client.look(SPACE, Some(&notice), &restless)).unwrap();
    assert!(matches!(step, HeadStep::Restored { .. }), "{step:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_an_upload_and_a_deletion_fit_on_a_small_stack() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    // The second one begins with the map that the first one has kept.
    for file in [b"a file", b"a pack"] {
        let client = on_a_small_stack(Client::start(settings(&storage, &folder))).unwrap();
        client.sign_in(Arc::new(storage.person().clone()));
        let pack = sealed(SPACE, file);
        let (id, bytes) = (pack.id(), pack.bytes().to_vec());
        on_a_small_stack(client.store(SPACE, pack)).unwrap();
        let read = on_a_small_stack(client.pack(SPACE, id)).unwrap();
        assert_eq!(read, Found::Here(bytes));
        on_a_small_stack(client.stop());
    }

    let anna = Device::new(&storage, &Shared::default(), ANNA).await;
    anna.add("1.txt");
    anna.sync(None).await.unwrap();
    let (pack, base) = (sealed(SPACE, b"a file"), anna.stands().await);
    let id = pack.id();
    let object = Named {
        name: ObjectName::Pack { id },
        hash: pack.name(),
    };
    on_a_small_stack(anna.client.store(SPACE, pack)).unwrap();
    let named = BTreeSet::from([id]);
    on_a_small_stack(anna.client.not_listed(SPACE, &named)).unwrap();
    let gone = Unneeded::after(&base, vec![object], Instead::NothingWasNeeded).unwrap();
    let order = anna.orders(gone.order());
    let gone = gone.ordered(order).unwrap();
    on_a_small_stack(anna.client.delete(&gone)).unwrap();
}

/// Whoever opens an account has no map. The record of the restore comes first, and then the list of the first servers for its signature.
#[tokio::test(flavor = "multi_thread")]
async fn the_record_of_a_restore_fits_on_a_small_stack() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let row = RestoreRow::Log {
        space: SPACE,
        end: LogEnd::Empty,
        before: RestoreEpoch::ZERO,
    };
    storage.announce_rows(&[map_key(0)], 1, vec![row]);
    let client = Client::start(settings(&storage, &folder)).await.unwrap();
    let newest = on_a_small_stack(client.newest_restore()).unwrap();
    assert!(matches!(newest, Found::Here(_)), "{newest:?}");
    client.sign_in(Arc::new(storage.person().clone()));
    let first = on_a_small_stack(client.restore_of_team(RestoreEpoch::new(1))).unwrap();
    assert!(matches!(first, Found::Here(_)), "{first:?}");
}
