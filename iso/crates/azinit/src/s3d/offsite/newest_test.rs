use super::*;
use crate::s3d::offsite::{key_hash, object_path, sidecar_path};

/// The directory of these tests, and another one with the same keys in it.
const DIR: DirNumber = 0;
const OTHER: DirNumber = 1;

fn offered(k: u64, generation: u64, version: u64, path: &str) -> Offered {
    Offered {
        k,
        generation,
        version,
        group: usize::try_from(generation).unwrap(),
        path: path.into(),
    }
}

/// All pages of a directory.
async fn all(index: &NewestIndex, dir: DirNumber, which: Which) -> Vec<NewestKey> {
    let (mut seen, mut after) = (Vec::new(), None);
    loop {
        let page = index.page(dir, which, after, 1_000).await.unwrap();
        let Some(last) = page.last() else { break };
        assert!(page.len() <= 1_000);
        after = Some(last.k);
        seen.extend(page);
    }
    seen
}

#[test]
fn the_name_of_a_sidecar_says_the_version_and_the_key() {
    let path = object_path("b", "k", 123_456);
    let name = sidecar_path(&path).rsplit('/').next().unwrap().to_string();
    let k = u64::from_str_radix(&key_hash("b", "k"), 16).unwrap();
    assert_eq!(sidecar_name(&name), Some((123_456, k)));
    assert_eq!(sidecar_name("9.json"), None);
    assert_eq!(sidecar_name("00000000000000000001-xyz.json"), None);
}

/// CHAOSSTORE28: the restore once held all sidecars of a bucket at the same time, and 50,000 small files took 390 MiB. Now it finds the newest version
/// of each key out of the names, and reads a page of keys at a time. RED when an older version wins, or when a key comes twice or never.
#[tokio::test]
async fn chaosstore28_a_restore_picks_the_newest_from_the_names_a_page_at_a_time() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("newest.db");
    let index = NewestIndex::create(file.clone()).unwrap();
    // key 1: generation 0 at a high version, generation 1 at a low one: the newer generation wins.
    // key 2: two versions of one generation, the newest one offered first.
    let first = vec![
        offered(1, 0, 900, "g0/900"),
        offered(2, 0, 7, "g0/7"),
        offered(2, 0, 5, "g0/5"),
    ];
    index.offer(DIR, first).await.unwrap();
    let second = vec![offered(1, 1, 3, "g1/3"), offered(u64::MAX, 0, 1, "g0/max")];
    index.offer(DIR, second).await.unwrap();
    let many = (10..2_510).map(|k| offered(k, 0, k, &format!("g0/{k}")));
    index.offer(DIR, many.collect()).await.unwrap();
    // the same key in another directory is another file
    index
        .offer(OTHER, vec![offered(1, 5, 1, "g5/other")])
        .await
        .unwrap();

    let seen = all(&index, DIR, Which::All).await;
    assert_eq!(seen.len(), 2 + 1 + 2_500, "every key once");
    let path_of = |k: u64| {
        let one = seen.iter().find(|one| one.k == number_of(k));
        one.map(|one| (one.group, one.path.as_str()))
    };
    assert_eq!(path_of(1), Some((1, "g1/3")), "the newer generation");
    assert_eq!(path_of(2), Some((0, "g0/7")), "the higher version");
    assert_eq!(path_of(u64::MAX), Some((0, "g0/max")));
    assert_eq!(index.version_of(DIR, 1), Ok(Some((1, 3))));
    assert_eq!(index.version_of(DIR, 3), Ok(None));

    let other = index.clone();
    drop(index);
    assert!(file.exists(), "somebody still reads it");
    drop(other);
    assert!(!file.exists(), "the scratch file stays behind");
}

/// RED when a file is written back in both rounds, or in none.
#[tokio::test]
async fn what_the_first_round_leaves_comes_in_the_second_one() {
    let folder = tempfile::tempdir().unwrap();
    let index = NewestIndex::create(folder.path().join("newest.db")).unwrap();
    for dir in [DIR, OTHER] {
        let rows = (0..10).map(|k| offered(k, 0, 1, &format!("{dir}/{k}")));
        index.offer(dir, rows.collect()).await.unwrap();
    }
    assert!(all(&index, DIR, Which::Later).await.is_empty());
    index
        .put_off(DIR, vec![number_of(3), number_of(7)])
        .await
        .unwrap();
    let later = all(&index, DIR, Which::Later).await;
    let later: Vec<&str> = later.iter().map(|one| one.path.as_str()).collect();
    assert_eq!(later, ["0/3", "0/7"]);
    assert_eq!(all(&index, DIR, Which::All).await.len(), 10);

    index.put_off_after(OTHER, number_of(4)).await.unwrap();
    let later = all(&index, OTHER, Which::Later).await;
    let later: Vec<i64> = later.iter().map(|one| one.k).collect();
    let behind: Vec<i64> = all(&index, OTHER, Which::All)
        .await
        .iter()
        .map(|one| one.k)
        .collect();
    let behind: Vec<i64> = behind.into_iter().filter(|k| *k > number_of(4)).collect();
    assert_eq!(later, behind);
    assert!(!later.is_empty() && later.len() < 10);
    index.forget(DIR).await.unwrap();
    assert!(all(&index, DIR, Which::All).await.is_empty());
    assert_eq!(all(&index, OTHER, Which::All).await.len(), 10);
}
