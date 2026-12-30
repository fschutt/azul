//! The program itself: with which of its folders it starts, and what comes back over a connection.

use std::path::Path;

use azlin_proto::placement::fixture::root;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, Mutex};

use super::super::bed::Bed;
use super::super::words::{AskPublic, First, PublicKeys, Raise, Says as _, TakeMap};
use super::super::Pins;
use super::*;
use crate::s3d::map::{Offered, MAP_FILE};
use crate::s3d::BuildKind;

const NOW: i64 = 1_760_000_000;

/// The settings of a server that has the seed of `bed`.
fn settings(bed: &Bed, folders: &[&Path]) -> KeysSettings {
    KeysSettings {
        node_id: 1,
        seed: bed.seed.clone(),
        map: MapToml {
            root: Some(root().id()),
            cluster: "eu1".into(),
        },
        folders: folders.iter().map(|folder| folder.to_path_buf()).collect(),
        proves: Proves::ToNoClient,
        clock_offset_secs: 0,
    }
}

/// Puts the map that `bed` uses now into `folder`, as the program does it.
fn put_map(bed: &Bed, folder: &Path) {
    let map = TakeMap {
        keys: bed.maps.key_rows(),
        row: bed.maps.current().unwrap().row.clone(),
    };
    let kept = Some(folder.to_path_buf());
    let maps = MapState::load("eu1", Some(root().id()), BuildKind::Release, kept);
    let offered = maps.offered(&map.keys, &map.row, NOW);
    assert!(matches!(offered, Offered::Took(_)), "{offered:?}");
}

/// One disk was away while the operator signed a new map.
#[tokio::test]
async fn it_starts_with_the_folder_that_has_the_newest_map() {
    let [old, new, none] = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let mut bed = Bed::new();
    put_map(&bed, old.path());
    bed.name_the_identity().await;
    put_map(&bed, new.path());
    for folders in [
        [old.path(), new.path(), none.path()],
        [none.path(), new.path(), old.path()],
    ] {
        let (home, maps) = settings(&bed, &folders).home().unwrap();
        assert_eq!(home, new.path());
        assert_eq!(maps.memory().unwrap().epoch, bed.map.epoch);
    }
}

#[test]
fn a_folder_that_does_not_read_is_passed_over() {
    let [bad, good] = [(); 2].map(|()| tempfile::tempdir().unwrap());
    let bed = Bed::new();
    std::fs::write(bad.path().join(MAP_FILE), "no map").unwrap();
    let both = settings(&bed, &[bad.path(), good.path()]);
    assert_eq!(both.home().unwrap().0, good.path());
    for none in [settings(&bed, &[bad.path()]), settings(&bed, &[])] {
        assert!(none.keeper().is_err());
    }
}

/// The numbers lie on one disk of two. RED when the program waits for the word of the store, which could call this server a new one.
#[test]
fn numbers_on_one_disk_are_enough_to_begin() {
    let [empty, kept] = [(); 2].map(|()| tempfile::tempdir().unwrap());
    let bed = Bed::new();
    let settings = settings(&bed, &[empty.path(), kept.path()]);
    let raise = || Raise { keys: Vec::new() };
    let first = settings.keeper().unwrap().says(raise());
    assert_eq!(first, Err(First::Begin));
    let folder = [kept.path().to_path_buf()];
    Pins::open(&folder, bed.seed.clone(), 1, Before::New);
    let then = settings.keeper().unwrap().says(raise());
    assert_eq!(then, Ok(Ok(())));
}

/// A question as it goes over the line.
fn written(text: &[u8]) -> Vec<u8> {
    let length = u32::try_from(text.len()).unwrap().to_be_bytes();
    [&length[..], text].concat()
}

/// A store that somebody took over sends what it likes. RED when the next question gets no answer any more.
#[tokio::test]
async fn each_question_gets_its_answer_and_nonsense_gets_none() {
    let bed = Bed::new();
    let (give, take) = mpsc::unbounded_channel::<Box<dyn Stream>>();
    let take = Arc::new(Mutex::new(take));
    let next = || {
        let take = Arc::clone(&take);
        async move { Ok(take.lock().await.recv().await) }
    };
    let asks = async {
        let ask = |bytes: Vec<u8>| {
            let (mut ours, theirs) = tokio::io::duplex(1 << 16);
            give.send(Box::new(theirs)).unwrap();
            async move {
                // the program can hang up before it has all of it
                let _sent = ours.write_all(&bytes).await;
                ours.shutdown().await.unwrap();
                let mut answer = Vec::new();
                ours.read_to_end(&mut answer).await.unwrap();
                answer
            }
        };
        let good = serde_json::to_vec(&Question::from(AskPublic {})).unwrap();
        let too_long = u32::try_from(QUESTION_MAX + 1).unwrap().to_be_bytes();
        for nonsense in [
            Vec::new(),
            too_long.to_vec(),
            written(b"{\"SignBytes\":{}}"),
            written(&good)[..6].to_vec(),
        ] {
            assert_eq!(ask(nonsense).await, Vec::<u8>::new());
            let answer = ask(written(&good)).await;
            let public: Result<PublicKeys, First> = serde_json::from_slice(&answer[4..]).unwrap();
            let sealed_to = bed.seed.box_key().public_b64();
            assert_eq!(public.unwrap().sealed_to, sealed_to);
        }
        drop(give);
    };
    let (served, ()) = tokio::join!(serve(Arc::new(bed.program()), next), asks);
    served.unwrap();
}
