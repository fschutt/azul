//! What a disk does with its shards while two maps are in dispute.

use super::tests::{cfg, chunk, key, open, payload, put, put_req, skey, specs};
use super::*;
use crate::s3d::store::faults::DiskFault;

fn asking(root: &Path, id: u32) -> (Switch, ShardStore) {
    let switch = Switch::default();
    let faults = Arc::new(Faults::default());
    let store = ShardStore::open_asking(specs(root, &[id]), key(), faults, cfg(), switch.ask());
    (switch, store.unwrap())
}

fn at(path: &Path, from: u64, len: u32) -> Vec<u8> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).unwrap();
    file.seek(SeekFrom::Start(from)).unwrap();
    let mut bytes = vec![0; len as usize];
    file.read_exact(&mut bytes).unwrap();
    bytes
}

/// RED when the writer does not ask before a tombstone: the shard is gone although nobody knows yet by which map.
#[tokio::test]
async fn a_deleted_objects_shard_stays_until_the_dispute_is_settled() {
    let dir = tempfile::tempdir().unwrap();
    let (switch, store) = asking(dir.path(), 1);
    let c = chunk(1);
    put(&store, 1, c, 0, 1000).await;
    switch.begin();
    let refused = store.delete(1, &skey(c, 0)).await.unwrap_err();
    assert!(
        refused.to_string().contains("nothing is deleted now"),
        "{refused}"
    );
    let (_, bytes) = store.get(Some(1), &skey(c, 0), None).await.unwrap();
    assert_eq!(&bytes[..], &payload(&c, 0, 1000)[..]);
    // one that is not here is no refusal, else a sweep never ends clean
    assert!(!store.delete(1, &skey(chunk(2), 0)).await.unwrap());
    switch.settle();
    assert!(store.delete(1, &skey(c, 0)).await.unwrap());
    let gone = store.get(Some(1), &skey(c, 0), None).await;
    assert!(matches!(gone, Err(GetError::Missing)), "{gone:?}");
}

/// RED when the writer does not ask before it drops the old copy of a move.
#[tokio::test]
async fn an_old_copy_stays_until_the_dispute_is_settled() {
    let dir = tempfile::tempdir().unwrap();
    let (switch, store) = asking(dir.path(), 1);
    let c = chunk(3);
    let hash = put(&store, 1, c, 0, 1000).await.blake3;
    switch.begin();
    assert!(store.drop_moved(1, &skey(c, 0), hash).await.is_err());
    assert!(store.get(Some(1), &skey(c, 0), None).await.is_ok());
    switch.settle();
    assert!(store.drop_moved(1, &skey(c, 0), hash).await.unwrap());
}

/// A shard whose bytes went bad makes room for the good one, and its bytes and its header stay as they are. RED when it
/// is marked void as on other days, and RED when it keeps its row: the good one is then answered with the old receipt
/// and never written.
#[tokio::test]
async fn a_rotten_shard_loses_its_row_and_keeps_its_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let (switch, store) = asking(dir.path(), 1);
    let c = chunk(4);
    put(&store, 1, c, 0, 1000).await;
    let row = store
        .disk(1)
        .unwrap()
        .lookup(&skey(c, 0))
        .await
        .unwrap()
        .unwrap();
    let (path, offset, len) = store.locate(1, &skey(c, 0)).await.unwrap();
    let from = offset + shard_payload_at(len);
    {
        use std::os::unix::fs::FileExt;
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.write_all_at(b"rotten", from).unwrap();
    }
    let rotten = at(&path, from, len);
    switch.begin();
    let place = (row.volume, row.offset);
    let out = store
        .forget_at(1, &skey(c, 0), Some(row.blake3), place)
        .await;
    assert!(out.unwrap());
    let read = store.get(Some(1), &skey(c, 0), None).await;
    assert!(matches!(read, Err(GetError::Missing)), "{read:?}");
    let header = volume::header_at(&path, offset).unwrap().unwrap();
    assert!(!header.is_void());
    assert_eq!(at(&path, from, len), rotten);

    // repair writes the good one, and a start that reads the disk again still has it
    put(&store, 1, c, 0, 1000).await;
    drop(store);
    let store = open(dir.path(), &[1], cfg());
    let (_, bytes) = store.get(Some(1), &skey(c, 0), None).await.unwrap();
    assert_eq!(&bytes[..], &payload(&c, 0, 1000)[..]);
    assert_eq!(at(&path, from, len), rotten);
}

/// A shard that does not fit its chunk is marked, for by then four others have given the chunk. RED when the mark takes
/// the bytes too, or when the shard stays and the good one hears `Conflict`.
#[tokio::test]
async fn a_shard_that_does_not_fit_its_chunk_is_marked_and_keeps_its_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let (switch, store) = asking(dir.path(), 1);
    let c = chunk(5);
    let wrong = vec![7; 1000];
    let ask = put_req(1, c, 0, &wrong);
    store.put(&ask, Bytes::from(wrong.clone())).await.unwrap();
    let (path, offset, len) = store.locate(1, &skey(c, 0)).await.unwrap();
    switch.begin();
    assert!(store.forget(1, &skey(c, 0), None).await.unwrap());
    let header = volume::header_at(&path, offset).unwrap().unwrap();
    assert!(header.is_void());
    assert_eq!(at(&path, offset + shard_payload_at(len), len), wrong);
    put(&store, 1, c, 0, 1000).await;
}

/// Nothing gives room back during a dispute, so a disk can fill up. RED when the write takes the room of something else.
#[tokio::test]
async fn a_full_disk_says_full_and_deletes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (switch, store) = asking(dir.path(), 94);
    let (old, new) = (chunk(6), chunk(7));
    put(&store, 94, old, 0, 1000).await;
    switch.begin();
    assert!(store.delete(94, &skey(old, 0)).await.is_err());
    let full = DiskFault {
        enospc: true,
        ..Default::default()
    };
    store.faults().set("azlin-data94", full);
    let bytes = payload(&new, 0, 1000);
    let said = store
        .put(&put_req(94, new, 0, &bytes), Bytes::from(bytes))
        .await;
    assert_eq!(said.unwrap_err(), PutError::Full);
    assert!(store.get(Some(94), &skey(old, 0), None).await.is_ok());
}
