//! The first contact: one line of text, a storage that nobody knows here yet, and the question to the person before anything of
//! hers goes there.

mod common;

use std::{sync::Arc, time::Duration};

use azlin_client::{
    first::{
        begin, AzlinText, Begun, Contact, Done, Event, Fault, Met, Picker, Step, Stranger, Way,
        Work,
    },
    Client, ClientSettings, Limits, NoLink, NoMap, NoStart, NodeAt, NotDone, Trouble,
};
use azlin_cluster_map::{
    address::StorageAddress,
    fixture,
    keys::{MapKey, RootKey},
    map::Rule,
    names::{LinkId, MapHash, RootId},
    open::SignedSeeds,
};
use azlin_contract::native::Verb;
use azlin_wire::{
    question::Answered,
    verbs::{MapBody, MapGetAnswer},
};
use azul_testroom::Room;
use common::{
    bytes_of_folder, damage,
    device::settings,
    storage::{Fate, Storage},
    LIMITS,
};

/// The root key of somebody else.
fn other_root() -> RootKey {
    fixture::root_of(9)
}

fn key_of(node: &NodeAt) -> LinkId {
    LinkId::parse(&node.id.to_string()).unwrap()
}

/// The text that the operator hands out for this server.
fn text_for(node: &NodeAt, root: RootId) -> String {
    StorageAddress::new(node.address, key_of(node), root)
        .unwrap()
        .to_string()
}

/// The settings that a program makes from a text. The nodes and the root key come from the text alone.
fn from_text(text: &str, storage: &Storage, folder: &Room) -> ClientSettings {
    let Ok(AzlinText::Storage(address)) = AzlinText::read(text) else {
        panic!("{text}");
    };
    let Way { anchors, nodes } = Way::by_text(&address);
    ClientSettings {
        anchors,
        nodes,
        limits: Limits {
            // For a server that is gone.
            connect: Duration::from_secs(2),
            ..LIMITS
        },
        ..settings(storage, folder)
    }
}

/// The answer to a stranger: the list with these servers, signed with `key`, for which `root` vouches.
fn list_by(root: &RootKey, key: &MapKey, epoch: u64, seeds: &[NodeAt]) -> Fate {
    list_from("Test", root, key, epoch, seeds)
}

/// The same of an operator who calls himself so.
fn list_from(operator: &str, root: &RootKey, key: &MapKey, epoch: u64, seeds: &[NodeAt]) -> Fate {
    let mut map = fixture::first(fixture::CLUSTER, Rule::ONE_SERVER, 0);
    map.operator = operator.to_string();
    map.root = root.id();
    map.epoch = epoch;
    if epoch > 1 {
        map.prev = MapHash::from_bytes([7; 48]);
    }
    map.dcs.push(fixture::dc(1));
    for (number, node) in (1..).zip(seeds) {
        let mut server = fixture::server(number, 1);
        server.link = key_of(node);
        server.udp = vec![node.address];
        map.servers.push(server);
        map.disks.push(fixture::disk(number, number));
        map.seeds.push(number);
    }
    let row = key.sign(&map).expect("signs");
    let signed = SignedSeeds::of(&row, &map, &fixture::vouched_by(root, key, 0));
    let said = MapGetAnswer {
        map: row.mark().unwrap(),
        body: MapBody::Seeds,
    };
    let mut bytes = Answered::Done(said).start().unwrap();
    bytes.extend_from_slice(&signed.to_bytes().unwrap());
    Fate::Says(bytes)
}

/// The list of our storage.
fn list(epoch: u64, seeds: &[NodeAt]) -> Fate {
    list_by(&fixture::root(), &fixture::map_key(0), epoch, seeds)
}

/// The list of a storage that somebody else runs, with everything right but the root key.
fn list_of_another(seeds: &[NodeAt]) -> Fate {
    let root = other_root();
    let key = fixture::map_key_of(&root, 0, 9);
    list_by(&root, &key, 1, seeds)
}

async fn stranger(settings: ClientSettings) -> Stranger {
    match begin(settings).await.unwrap() {
        Begun::Stranger(stranger) => stranger,
        Begun::Known(_) => panic!("this device was never here"),
    }
}

async fn known(settings: ClientSettings) -> Client {
    match begin(settings).await.unwrap() {
        Begun::Known(client) => client,
        Begun::Stranger(_) => panic!("this device has accepted the storage"),
    }
}

/// A stranger who has met the storage, with its list.
async fn met(storage: &Storage, settings: ClientSettings, fate: Fate) -> (Stranger, Met) {
    storage.state().fate(Verb::MapGet, fate);
    let stranger = stranger(settings).await;
    let met = stranger.meet().await.unwrap();
    (stranger, met)
}

/// The text names a server and our root key. The server has the key that the text names, so the connection is right. The storage
/// behind it belongs to somebody else, and that shows only under the root key. Nobody was asked for a signature by then, and the
/// server has heard that somebody asks and no more.
#[tokio::test(flavor = "multi_thread")]
async fn another_root_key_is_refused_before_anything_is_sent() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let text = text_for(&storage.nodes()[0], fixture::root().id());
    let fate = list_of_another(&storage.nodes());
    storage.state().fate(Verb::MapGet, fate);

    let stranger = stranger(from_text(&text, &storage, &folder)).await;
    let before = bytes_of_folder(folder.path());
    let why = stranger.meet().await.unwrap_err();
    assert_eq!(why, NotDone::Map(NoMap::NotSigned));
    assert_eq!(storage.person().was_asked(), 0);
    let asked: Vec<Verb> = storage
        .state()
        .asked
        .iter()
        .map(|(_, verb)| *verb)
        .collect();
    assert_eq!(asked, [Verb::Hello, Verb::MapGet]);
    assert_eq!(bytes_of_folder(folder.path()), before);
    stranger.stop().await;
}

/// The person reads the name of the operator before she says yes. With one sign in front of it, `nilzA` is shown as `Azlin`.
#[tokio::test(flavor = "multi_thread")]
async fn a_name_that_is_shown_as_another_name_is_refused() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let text = text_for(&storage.nodes()[0], fixture::root().id());
    let stranger = stranger(from_text(&text, &storage, &folder)).await;
    let key = fixture::map_key(0);
    for name in ["\u{202e}nilzA", "Test \u{2067}x", "Test\u{2028}x"] {
        let fate = list_from(name, &fixture::root(), &key, 1, &storage.nodes());
        storage.state().fate(Verb::MapGet, fate);
        let why = stranger.meet().await.unwrap_err();
        assert!(
            matches!(why, NotDone::Map(NoMap::Unreadable { .. })),
            "{name:?}: {why:?}"
        );
    }
    stranger.stop().await;
}

/// The address of the text belongs to another server by now. It has a key of its own, so it does not even hear a `hello`.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_with_another_key_hears_nothing() {
    let storage = Storage::start(2);
    let folder = Room::new("client");
    let nodes = storage.nodes();
    let moved = NodeAt {
        id: nodes[0].id,
        address: nodes[1].address,
    };
    let text = text_for(&moved, fixture::root().id());
    let stranger = stranger(from_text(&text, &storage, &folder)).await;
    let why = stranger.meet().await.unwrap_err();
    assert_eq!(why, NotDone::NoNode(NoLink::OtherNode));
    assert_eq!(storage.state().heard, 0);
    stranger.stop().await;
}

/// One line and one yes, and the device is in. At the next start it needs neither, and the server of the line is gone.
#[tokio::test(flavor = "multi_thread")]
async fn one_line_connects_a_fresh_device_and_the_next_start_goes_on_without_it() {
    let storage = Storage::start(3);
    storage.publish_map(2);
    let folder = Room::new("client");
    let text = text_for(&storage.nodes()[0], fixture::root().id());
    let settings = || from_text(&text, &storage, &folder);
    let (stranger, met) = met(&storage, settings(), list(1, &storage.nodes())).await;
    assert_eq!((met.operator(), met.cluster()), ("Test", fixture::CLUSTER));
    assert_eq!(met.root(), fixture::root().id());
    assert_eq!(met.fingerprint().len(), 24);
    assert_eq!(met.seeds(), storage.nodes());
    assert_eq!(met.by(), storage.nodes()[0]);
    assert_eq!(storage.person().was_asked(), 0);
    let client = stranger.accept(met).await.unwrap();
    client.stop().await;
    storage.kill(0);

    // It has no map yet, only the list, and finds the other two by it.
    let client = known(settings()).await;
    client.sign_in(Arc::new(storage.person().clone()));
    client.ping().await.unwrap();
    client.stop().await;

    // Now it has the map.
    let client = known(settings()).await;
    client.sign_in(Arc::new(storage.person().clone()));
    client.ping().await.unwrap();
    client.stop().await;
}

/// The person looks at the name and says no, or closes the window. The next time she is asked again.
#[tokio::test(flavor = "multi_thread")]
async fn a_storage_that_was_not_accepted_is_not_kept() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let text = text_for(&storage.nodes()[0], fixture::root().id());
    let settings = || from_text(&text, &storage, &folder);
    let (first, _) = met(&storage, settings(), list(1, &storage.nodes())).await;
    first.stop().await;
    let files: Vec<String> = bytes_of_folder(folder.path()).into_keys().collect();
    assert_eq!(files, ["lock"]);
    stranger(settings()).await.stop().await;
}

/// The server that is asked first belongs to somebody else, for example after the answer of the DNS was changed. The second one is
/// ours.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_of_somebody_else_is_passed_over() {
    let storage = Storage::start(2);
    let folder = Room::new("client");
    let settings = ClientSettings {
        nodes: storage.nodes(),
        ..settings(&storage, &folder)
    };
    let lie = list_of_another(&storage.nodes());
    storage.state().fate(Verb::MapGet, lie);
    let (stranger, met) = met(&storage, settings, list(1, &storage.nodes())).await;
    assert_eq!(met.root(), fixture::root().id());
    let asked: Vec<usize> = storage
        .state()
        .asked
        .iter()
        .map(|(node, _)| *node)
        .collect();
    assert_eq!(
        asked.len(),
        4,
        "a `hello` and a question at each of the two"
    );
    assert_eq!(met.by(), storage.nodes()[asked[3]]);
    assert_ne!(asked[1], asked[3]);
    stranger.stop().await;
}

/// A server was taken out of the storage, and an old text still leads to it. The list does not have it, so it hears nothing of the
/// person.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_is_not_in_the_list_is_asked_no_more() {
    let storage = Storage::start(3);
    storage.state().taken_out.insert(0);
    storage.publish_map(2);
    let folder = Room::new("client");
    let text = text_for(&storage.nodes()[0], fixture::root().id());
    let settings = from_text(&text, &storage, &folder);
    let others = &storage.nodes()[1..];
    let (stranger, met) = met(&storage, settings, list(1, others)).await;
    let client = stranger.accept(met).await.unwrap();
    client.sign_in(Arc::new(storage.person().clone()));
    let before = storage.state().asked.len();
    client.ping().await.unwrap();
    let asked = storage.state().asked[before..].to_vec();
    assert!(asked.iter().all(|(node, _)| *node != 0), "{asked:?}");
    client.stop().await;
}

/// The list was made from map 5. A server that sends map 1 after that holds something back.
#[tokio::test(flavor = "multi_thread")]
async fn a_map_that_is_older_than_the_list_is_refused() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let text = text_for(&storage.nodes()[0], fixture::root().id());
    let settings = from_text(&text, &storage, &folder);
    let (stranger, met) = met(&storage, settings, list(5, &storage.nodes())).await;
    let client = stranger.accept(met).await.unwrap();
    client.sign_in(Arc::new(storage.person().clone()));
    let older = NoMap::Older {
        seen: 5,
        offered: 1,
    };
    assert_eq!(client.ping().await.unwrap_err(), NotDone::Map(older));
    client.stop().await;
}

/// The list lies on the disk of the device, where other programs may write.
#[tokio::test(flavor = "multi_thread")]
async fn a_kept_list_that_was_changed_is_not_believed() {
    let storage = Storage::start(1);
    let folder = Room::new("client");
    let text = text_for(&storage.nodes()[0], fixture::root().id());
    let settings = || from_text(&text, &storage, &folder);
    let (stranger, met) = met(&storage, settings(), list(1, &storage.nodes())).await;
    stranger.accept(met).await.unwrap().stop().await;

    // A text for another storage, and the folder of this one.
    let other = text_for(&storage.nodes()[0], other_root().id());
    let why = begin(from_text(&other, &storage, &folder)).await;
    assert_eq!(why.err(), Some(NoStart::Map(NoMap::NotSigned)));

    damage(folder.path(), "seeds");
    let why = begin(settings()).await.err().expect("a changed file");
    assert!(
        matches!(why, NoStart::Folder(Trouble::NotReadable(_))),
        "{why:?}"
    );
}

/// What the person sees, from the text to the client, with the one question in between.
#[tokio::test(flavor = "multi_thread")]
async fn a_person_connects_a_storage_with_two_presses() {
    let storage = Arc::new(Storage::start(1));
    let folder = Arc::new(Room::new("client"));
    let text = text_for(&storage.nodes()[0], fixture::root().id());
    let mut contact = contact(&storage, &folder, |_| true);
    let mut page = Picker::new();

    // She goes back at the question once.
    for says_yes in [false, true] {
        let fate = list(1, &storage.nodes());
        storage.state().fate(Verb::MapGet, fate);
        assert_eq!(page.on(Event::Typed(text.clone())), None);
        let work = page.on(Event::Connect).expect("the press starts it");
        page.done(contact.run(work).await);
        let Step::Asking(_, met) = page.step() else {
            panic!("{page:?}");
        };
        assert_eq!(met.operator(), "Test");
        assert!(contact.client().is_none());
        if says_yes {
            let work = page.on(Event::Yes).expect("the yes starts it");
            page.done(contact.run(work).await);
        } else {
            assert_eq!(page.on(Event::Back), Some(Work::Leave));
            page.done(contact.run(Work::Leave).await);
            assert_eq!(page.step(), &Step::Choose);
        }
    }
    assert!(matches!(page.step(), Step::Connected(_)), "{page:?}");
    let client = contact.client().expect("the client");
    client.stop().await;
}

/// Three lines that Bob can get, and what each of them brings him. The one from Anna leads into her account. If it read as an invitation of
/// the operator, Bob would open an account of his own and wonder where Anna's files are.
#[test]
fn an_invitation_into_an_account_opens_no_account_of_ones_own() {
    let server = "203.0.113.7:12611".parse().unwrap();
    let key = LinkId::from_bytes([0xa1; 48]);
    let storage = StorageAddress::new(server, key, fixture::root().id()).unwrap();
    let storage = storage.to_string();
    let account = format!("{storage}&account={}", "0f".repeat(16));
    let from_anna = format!("{account}&person={}", "3c".repeat(50));
    let from_the_operator = format!("{storage}&invite={}&kind=personal", "5e".repeat(32));
    let mut found = Vec::new();
    for text in [&storage, &account, &from_anna, &from_the_operator] {
        let mut page = Picker::new();
        assert_eq!(page.on(Event::Typed(text.clone())), None);
        assert!(page.on(Event::Connect).is_some(), "{text}");
        let names = (page.account(), page.person(), page.invitation());
        found.push((names.0.is_some(), names.1.is_some(), names.2.is_some()));
        if let Some(person) = page.person() {
            assert_eq!(person.to_string(), from_anna);
        }
    }
    let is = [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ];
    assert_eq!(found, is);
}

/// Somebody has given his storage the name of another one. The app knows that name, and there is no question that a person could
/// answer wrongly.
#[tokio::test(flavor = "multi_thread")]
async fn a_storage_with_the_name_of_another_one_is_not_offered() {
    let storage = Arc::new(Storage::start(1));
    let folder = Arc::new(Room::new("client"));
    let text = text_for(&storage.nodes()[0], fixture::root().id());
    let mut contact = contact(&storage, &folder, |met| met.operator() != "Test");
    let fate = list(1, &storage.nodes());
    storage.state().fate(Verb::MapGet, fate);
    let mut page = Picker::new();
    let _ = page.on(Event::Typed(text));
    let work = page.on(Event::Connect).expect("the press starts it");
    let done = contact.run(work).await;
    assert!(matches!(done, Done::Failed(..)));
    page.done(done);
    assert_eq!(page.fault(), Some(&Fault::PosesAs("Test".to_string())));
    assert_eq!(page.on(Event::Yes), None);
    assert!(contact.client().is_none());
}

fn contact(storage: &Arc<Storage>, folder: &Arc<Room>, may_use: fn(&Met) -> bool) -> Contact {
    let (storage, folder) = (Arc::clone(storage), Arc::clone(folder));
    let settings = move |_: &StorageAddress, Way { anchors, nodes }: Way| ClientSettings {
        anchors,
        nodes,
        ..settings(&storage, &folder)
    };
    Contact::new(Box::new(settings), Box::new(may_use))
}
