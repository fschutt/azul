//! A device hears what changes in its spaces, and misses nothing when the line to a server breaks.

mod common;

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use azlin_client::{Changes, Client, Differing, NotDone, Places, Reads, Told};
use azlin_contract::native::Verb;
use azlin_seams::SpaceId;
use azlin_sync_node::HeadValue;
use azlin_wire::{
    ids::HeadNumber,
    refuse::{Forbidden, WhyForbidden},
    verbs::{Level, News},
};
use azul_testroom::Room;
use common::{
    device::settings,
    storage::{news, Fate, Storage, Tell},
    OTHER_SPACE, SPACE,
};

struct Bench {
    storage: Storage,
    client: Arc<Client>,
    _folder: Room,
}

async fn bench(nodes: usize) -> Bench {
    let storage = Storage::start(nodes);
    let folder = Room::new("client");
    let client = Client::start(settings(&storage, &folder)).await.unwrap();
    client.sign_in(Arc::new(storage.person().clone()));
    Bench {
        storage,
        client: Arc::new(client),
        _folder: folder,
    }
}

fn changed(space: SpaceId, number: u64) -> News {
    News::HeadChanged {
        space,
        number: head(number),
    }
}

fn head(number: u64) -> HeadNumber {
    HeadNumber::new(number).unwrap()
}

fn both() -> [(SpaceId, Level); 2] {
    [(SPACE, Level::Sync), (OTHER_SPACE, Level::Live)]
}

async fn hears(changes: &mut Changes) -> Told {
    let next = tokio::time::timeout(Duration::from_secs(60), changes.next());
    next.await.expect("in time").expect("news")
}

/// The first line of a device has no place, so nobody can say what was before it. The line after it begins where the program has worked
/// everything off: what it had heard and not worked off comes again.
#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_loses_its_line_misses_no_change() {
    let bench = bench(3).await;
    let first = [
        Tell::News(news(1, changed(SPACE, 4))),
        Tell::News(news(2, News::Alive)),
        Tell::News(news(3, changed(OTHER_SPACE, 9))),
        Tell::Break,
    ];
    let second = [
        Tell::News(news(3, changed(OTHER_SPACE, 9))),
        Tell::News(news(4, changed(SPACE, 5))),
    ];
    bench
        .storage
        .state()
        .scripts
        .extend([first.to_vec(), second.to_vec()]);

    let mut changes = bench.client.changes(Places::default(), both());
    assert_eq!(hears(&mut changes).await, Told::FromNow);
    changes.done();
    assert_eq!(hears(&mut changes).await, Told::News(changed(SPACE, 4)));
    changes.done();
    let other = Told::News(changed(OTHER_SPACE, 9));
    assert_eq!(hears(&mut changes).await, other);
    // Not worked off: the program was busy when the line broke.
    assert_eq!(hears(&mut changes).await, other);
    assert_eq!(hears(&mut changes).await, Told::News(changed(SPACE, 5)));

    let state = bench.storage.state();
    let [one, two] = &state.lines[..] else {
        panic!("two lines: {:?}", state.lines);
    };
    assert!(one.asked.cursor.as_slice().is_empty());
    let [place] = two.asked.cursor.as_slice() else {
        panic!("one place: {two:?}");
    };
    assert_eq!(place.index.get(), 1);
    assert_ne!(one.node, two.node, "the line to this one had broken");
    assert_eq!((one.asked.first.get(), two.asked.first.get()), (2, 2));
}

/// The place in a file is as far as the program came. A program that starts again with it hears nothing about "from now".
#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_starts_again_goes_on_at_its_place() {
    let bench = bench(1).await;
    let script = |index, number| vec![Tell::News(news(index, changed(SPACE, number)))];
    let scripts = [script(6, 1), script(7, 2)];
    bench.storage.state().scripts.extend(scripts);

    let mut changes = bench.client.changes(Places::default(), both());
    assert_eq!(hears(&mut changes).await, Told::FromNow);
    assert_eq!(hears(&mut changes).await, Told::News(changed(SPACE, 1)));
    changes.done();
    let bytes = changes.places().to_bytes().unwrap();
    drop(changes);

    let places = Places::from_bytes(&bytes).unwrap();
    let mut changes = bench.client.changes(places, both());
    assert_eq!(hears(&mut changes).await, Told::News(changed(SPACE, 2)));
    let state = bench.storage.state();
    let named: Vec<_> = state.lines.iter().map(|line| line.named.clone()).collect();
    assert_eq!(named, [both().into(), both().into()]);
}

/// After "I do not know what happened" the place counts only when the program has compared its spaces. When it stops before that, the next line
/// names the old place, and the server says the same again.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_does_not_know_is_not_taken_for_no_change() {
    let bench = bench(1).await;
    let first = [
        Tell::News(news(1, changed(SPACE, 4))),
        Tell::News(news(80, News::Resync)),
        Tell::End,
    ];
    let again = [Tell::News(news(80, News::Resync))];
    let scripts = [first.to_vec(), again.to_vec()];
    bench.storage.state().scripts.extend(scripts);

    let mut changes = bench.client.changes(Places::default(), both());
    assert_eq!(hears(&mut changes).await, Told::FromNow);
    assert_eq!(hears(&mut changes).await, Told::News(changed(SPACE, 4)));
    changes.done();
    assert_eq!(hears(&mut changes).await, Told::FromNow);
    // The program stops here in the first line, and the second one says it again.
    assert_eq!(hears(&mut changes).await, Told::FromNow);
    let place = bench.storage.state().lines[1].asked.cursor.as_slice()[0].index;
    assert_eq!(place.get(), 1);
}

/// A device with 300 spaces compares its list with the storage in a few messages.
#[tokio::test(flavor = "multi_thread")]
async fn the_spaces_that_differ_are_found_without_reading_every_head() {
    let bench = bench(1).await;
    let space = |place: u8, part: u8| {
        let mut id = [7; 16];
        (id[0], id[1]) = (part * 80, place);
        SpaceId::from_bytes(id)
    };
    let all = (0..3).flat_map(|part| (0..100).map(move |place| (place, part)));
    let spaces: Vec<SpaceId> = all.map(|(place, part)| space(place, part)).collect();
    let mut heads: BTreeMap<SpaceId, Option<HeadNumber>> = BTreeMap::new();
    {
        let mut state = bench.storage.state();
        for space in &spaces {
            state.show(*space, 3, HeadValue::new(vec![1]), 0);
            heads.insert(*space, Some(head(3)));
        }
    }
    let mut changes = bench.client.changes(Places::default(), []);
    assert_eq!(hears(&mut changes).await, Told::FromNow);
    let same = changes.differing(&heads).await.unwrap();
    assert_eq!(same, Differing::default());
    assert_eq!(bench.storage.state().lines[0].compared, 1);

    // One space has another head, one is not there for this device any more, and one is new.
    heads.insert(spaces[17], Some(head(2)));
    heads.insert(space(250, 1), Some(head(1)));
    heads.remove(&spaces[299]);
    let differ = changes.differing(&heads).await.unwrap();
    assert_eq!(differ.spaces, [spaces[17], space(250, 1)]);
    assert!(differ.others, "the storage has one more");
    let compared = bench.storage.state().lines[0].compared;
    assert!(compared < 200, "{compared} parts");
}

/// A new wish goes out over the line that is open, and says whether the program has to read the head once.
#[tokio::test(flavor = "multi_thread")]
async fn a_space_that_somebody_opens_is_told_at_once() {
    let bench = bench(1).await;
    let mut changes = bench
        .client
        .changes(Places::default(), [(SPACE, Level::Notify)]);
    assert_eq!(hears(&mut changes).await, Told::FromNow);
    assert_eq!(changes.wants(SPACE, Level::Sync), Reads::ItsHead);
    assert_eq!(changes.wants(SPACE, Level::Live), Reads::Nothing);
    assert_eq!(changes.wants(OTHER_SPACE, Level::Live), Reads::ItsHead);
    assert_eq!(changes.wants(OTHER_SPACE, Level::Off), Reads::Nothing);

    // A program that waits for news and for something else gives up the one for the other. Nothing gets lost by that.
    let wanted = BTreeMap::from([(SPACE, Level::Live), (OTHER_SPACE, Level::Off)]);
    for _ in 0..200 {
        let waited = tokio::time::timeout(Duration::from_millis(50), changes.next()).await;
        assert!(waited.is_err(), "nothing has changed: {waited:?}");
        if bench.storage.state().lines[0].named == wanted {
            return;
        }
    }
    panic!(
        "the wishes did not arrive: {:?}",
        bench.storage.state().lines
    );
}

/// A server that goes without a word says neither that it is alive nor that it ends the line.
#[tokio::test(flavor = "multi_thread")]
async fn a_line_on_which_nobody_speaks_is_dead() {
    let bench = bench(2).await;
    let second = vec![Tell::News(news(1, changed(SPACE, 1)))];
    bench.storage.state().scripts.extend([Vec::new(), second]);
    let mut changes = bench.client.changes(Places::default(), both());
    assert_eq!(hears(&mut changes).await, Told::FromNow);
    // Ten seconds: twice what the server had promised.
    assert_eq!(hears(&mut changes).await, Told::FromNow);
    assert_eq!(hears(&mut changes).await, Told::News(changed(SPACE, 1)));
    let state = bench.storage.state();
    assert_ne!(state.lines[0].node, state.lines[1].node);
}

/// A refusal is no line that broke: the program hears it, and nothing is asked again and again.
#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_may_not_listen_hears_why() {
    let bench = bench(1).await;
    let why = WhyForbidden::NotProven;
    let refused = Fate::Refused(Forbidden { why }.into());
    bench.storage.state().fate(Verb::Watch, refused);
    let mut changes = bench.client.changes(Places::default(), both());
    let heard = changes.next().await.unwrap_err();
    assert!(matches!(heard, NotDone::Refused(_)), "{heard:?}");
    assert_eq!(bench.storage.state().count(Verb::Watch), 1);
}
