use std::collections::BTreeMap;

use super::{is_sealed_by, join_states, put_back, Joined};
use crate::meta::{
    keys,
    merge::keep_both,
    tree::walk,
    wal::{reseal, MAINTENANCE},
    Bucket, Change, MemoryBucket, MetaError, MetaRepo, Mode, TestSealer,
};

type Repo = MetaRepo<MemoryBucket, TestSealer>;

fn key(n: u8) -> TestSealer {
    TestSealer::new([n; 32])
}

fn put(repo: &mut Repo, path: &str, text: &str) -> Change {
    Change::Put { path: path.to_string(), id: repo.write_blob(text.as_bytes()) }
}

fn delete(path: &str) -> Change {
    Change::Delete { path: path.to_string() }
}

fn commit(repo: &mut Repo, changes: &[Change]) {
    repo.commit(changes, "a change", &mut keep_both).unwrap();
}

/// The files of the index in `bucket` with their texts, as a device reads them that has never seen it.
fn files(bucket: &MemoryBucket, sealer: TestSealer) -> BTreeMap<String, String> {
    let repo = Repo::open(bucket.clone(), sealer, "new", "New").unwrap();
    let root = repo.root().unwrap().unwrap();
    let all = walk(repo.objects(), &root).unwrap();
    let files = all.into_iter().filter(|(_, (mode, _))| *mode == Mode::File);
    files.map(|(path, (_, id))| (path, String::from_utf8(repo.objects().blob(&id).unwrap().to_vec()).unwrap())).collect()
}

fn manifest(bucket: &MemoryBucket) -> Vec<u8> {
    bucket.read(keys::MANIFEST).unwrap().unwrap().0
}

/// A folder with the same files.
fn copy(bucket: &MemoryBucket) -> MemoryBucket {
    let out = MemoryBucket::new();
    come_together(bucket, &out, true);
    out
}

/// The files of `from` come to lie in `to`. Where both have one, that of `from` counts, or the one that is there.
fn come_together(from: &MemoryBucket, to: &MemoryBucket, is_from_first: bool) {
    for (at, bytes) in from.objects() {
        if is_from_first || to.read(&at).unwrap().is_none() {
            to.overwrite(&at, &bytes);
        }
    }
}

/// Anna and Ben began with the same index, and each has written in a folder of their own since.
struct Apart {
    /// The index as Anna's program has it open.
    anna: Repo,
    hers: MemoryBucket,
    his: MemoryBucket,
}

/// Each of the two adds a file, renames one, deletes one, changes one that the other deletes, and both change "both.txt" and add "new.txt".
fn apart() -> Apart {
    let hers = MemoryBucket::new();
    let mut anna = Repo::create(hers.clone(), key(1), "a", "Anna").unwrap();
    let begin: Vec<Change> = ["same", "anna renames", "ben renames", "anna deletes", "ben deletes", "anna changes", "ben changes", "both"]
        .map(|name| put(&mut anna, &format!("docs/{name}.txt"), name))
        .into();
    commit(&mut anna, &begin);
    let his = copy(&hers);
    let mut ben = Repo::open(his.clone(), key(1), "b", "Ben").unwrap();
    for (repo, me, other) in [(&mut anna, "anna", "ben"), (&mut ben, "ben", "anna")] {
        let changes = [
            put(repo, &format!("docs/{me} adds.txt"), me),
            put(repo, &format!("docs/{me} renamed.txt"), &format!("{me} renames")),
            delete(&format!("docs/{me} renames.txt")),
            delete(&format!("docs/{me} deletes.txt")),
            put(repo, &format!("docs/{me} changes.txt"), "changed"),
            delete(&format!("docs/{other} changes.txt")),
            put(repo, "docs/both.txt", me),
            put(repo, "new.txt", me),
        ];
        for change in changes {
            commit(repo, &[change]);
        }
    }
    Apart { anna, hers, his }
}

/// What both have to see, when the state of `second` was brought into the index of `first`.
fn of_both(first: &str, second: &str, name: &str) -> BTreeMap<String, String> {
    let files = [
        ("docs/same.txt".to_string(), "same"),
        ("docs/anna adds.txt".to_string(), "anna"),
        ("docs/ben adds.txt".to_string(), "ben"),
        ("docs/anna renamed.txt".to_string(), "anna renames"),
        ("docs/ben renamed.txt".to_string(), "ben renames"),
        ("docs/anna changes.txt".to_string(), "changed"),
        ("docs/ben changes.txt".to_string(), "changed"),
        ("docs/both.txt".to_string(), first),
        (format!("docs/both (conflict, {name}).txt"), second),
        ("new.txt".to_string(), first),
        (format!("new (conflict, {name}).txt"), second),
    ];
    files.map(|(path, text)| (path, text.to_string())).into()
}

/// Ben's folder comes to lie in Anna's. Whichever of the two manifests is there afterwards, the index has what both did, and both devices read on.
#[test]
fn the_index_has_what_both_did_whichever_manifest_lies_there() {
    for is_ben_first in [false, true] {
        let Apart { mut anna, hers, his } = apart();
        let (own_of_anna, own_of_ben) = (manifest(&hers), manifest(&his));
        come_together(&his, &hers, is_ben_first);
        let (own, name, want) = if is_ben_first {
            (&own_of_anna, "Anna", of_both("ben", "anna", "Anna"))
        } else {
            (&own_of_ben, "Ben", of_both("anna", "ben", "Ben"))
        };
        assert_eq!(join_states(&hers, (own, &key(1)), &key(1), name, 0).unwrap(), Joined::Both, "Ben first: {is_ben_first}");
        assert_eq!(files(&hers, key(1)), want, "Ben first: {is_ben_first}");

        // The second call, and one of the other computer, find that it is done.
        let there = manifest(&hers);
        for own in [&own_of_anna, &own_of_ben, &there] {
            assert_eq!(join_states(&hers, (own, &key(1)), &key(1), name, 0).unwrap(), Joined::Follows, "Ben first: {is_ben_first}");
        }
        assert_eq!(manifest(&hers), there);

        // Anna's program was open all the time.
        anna.pull().unwrap();
        let more = put(&mut anna, "more.txt", "more");
        commit(&mut anna, &[more]);
        assert_eq!(files(&hers, key(1)).len(), want.len() + 1, "Ben first: {is_ben_first}");
    }
}

/// Anna's device gave the drive a new key and deleted what lay under the old one. Ben did not know that, and added a file under the old key.
#[test]
fn a_file_that_was_added_under_the_old_key_comes_into_the_index_under_the_new_one() {
    let Apart { hers, his, .. } = apart();
    let before: Vec<String> = hers.objects().into_iter().map(|(at, _)| at).filter(|at| his.read(at).unwrap().is_some()).collect();
    reseal(&hers, &key(1), &key(2), "a", 1_800_000_000).unwrap();
    // The sync program carries the deletes, too.
    for at in before.iter().filter(|at| hers.read(at).unwrap().is_none()) {
        his.remove(at).unwrap();
    }
    let own = manifest(&his);
    come_together(&his, &hers, false);
    assert!(is_sealed_by(&own, &key(1)) && !is_sealed_by(&own, &key(2)));
    assert_eq!(join_states(&hers, (&own, &key(1)), &key(2), "Ben", 0).unwrap(), Joined::Both);
    assert_eq!(files(&hers, key(2)), of_both("anna", "ben", "Ben"));
}

/// The index in the bucket is an older one of the same history: what came after it is written again. Below the revision that the index had at least,
/// both states are old ones, and the index stays as it is.
#[test]
fn an_older_state_of_the_same_history_goes_on_to_the_newest_one() {
    let bucket = MemoryBucket::new();
    let mut anna = Repo::create(bucket.clone(), key(1), "a", "Anna").unwrap();
    let one = put(&mut anna, "one.txt", "1");
    commit(&mut anna, &[one]);
    let old = manifest(&bucket);
    let two = put(&mut anna, "two.txt", "2");
    commit(&mut anna, &[two]);
    let own = manifest(&bucket);
    let revision = anna.store().state().revision;
    bucket.overwrite(keys::MANIFEST, &old);
    assert_eq!(join_states(&bucket, (&own, &key(1)), &key(1), "Anna", revision + 1).unwrap(), Joined::Older);
    assert_eq!(manifest(&bucket), old);
    assert_eq!(join_states(&bucket, (&own, &key(1)), &key(1), "Anna", revision).unwrap(), Joined::Both);
    assert_eq!(files(&bucket, key(1)).len(), 2);
    anna.pull().unwrap();
}

/// Anna's device gave the drive a new key, and the sync program put the index of Ben there, which lies under the old one. Anna's comes back, and then Ben's
/// files come into it. An index of which something is missing is not put back, and one that is too old is not either.
#[test]
fn the_index_under_the_new_key_comes_back() {
    let Apart { hers, his, .. } = apart();
    reseal(&hers, &key(1), &key(2), "a", 1_800_000_000).unwrap();
    let (own, old) = (manifest(&hers), manifest(&his));
    come_together(&his, &hers, true);
    let (there, version) = hers.read(keys::MANIFEST).unwrap().unwrap();
    assert!(there == old && !is_sealed_by(&there, &key(2)));

    let part = MemoryBucket::new();
    part.overwrite(keys::MANIFEST, &old);
    let of_part = part.read(keys::MANIFEST).unwrap().unwrap().1;
    assert!(!put_back(&part, &own, &key(2), 0, &of_part).unwrap());
    assert!(!put_back(&hers, &own, &key(2), 1_000, &version).unwrap());
    assert_eq!(manifest(&hers), old);

    assert!(put_back(&hers, &own, &key(2), 0, &version).unwrap());
    assert_eq!(manifest(&hers), own);
    assert!(matches!(put_back(&hers, &own, &key(2), 0, &version), Err(MetaError::Conflict { .. })));
    assert_eq!(join_states(&hers, (&old, &key(1)), &key(2), "Ben", 0).unwrap(), Joined::Both);
    assert_eq!(files(&hers, key(2)), of_both("anna", "ben", "Ben"));
}

/// Another device wrote the checkpoint of a state that this one had written, and the log entries are gone. The commits say that it goes on from there.
#[test]
fn a_state_that_was_folded_into_a_checkpoint_is_known() {
    let Apart { mut anna, hers, .. } = apart();
    let own = manifest(&hers);
    let more = put(&mut anna, "more.txt", "more");
    commit(&mut anna, &[more]);
    anna.store_mut().checkpoint().unwrap();
    let there = manifest(&hers);
    assert_eq!(join_states(&hers, (&own, &key(1)), &key(1), "Anna", 0).unwrap(), Joined::Follows);
    assert_eq!(manifest(&hers), there);
    // After the garbage collection the entry that names the newest commit of `own` is gone, too.
    let guard = anna.store_mut().acquire_lease(MAINTENANCE, 600).unwrap();
    anna.store_mut().collect_garbage(&guard, 0).unwrap();
    assert_eq!(join_states(&hers, (&own, &key(1)), &key(1), "Anna", 0).unwrap(), Joined::Gone);
    assert_eq!(join_states(&hers, (&own, &key(3)), &key(1), "Anna", 0).unwrap(), Joined::Gone);
}

/// Another device writes while the two states are being joined: its change is in the index, too.
#[test]
fn a_change_that_comes_in_between_is_kept() {
    let Apart { hers, his, .. } = apart();
    let own = manifest(&his);
    come_together(&his, &hers, false);
    let other = hers.clone();
    hers.before_next_replace(keys::MANIFEST, move || {
        let mut repo = Repo::open(other, key(1), "c", "Cleo").unwrap();
        let change = put(&mut repo, "cleo.txt", "cleo");
        commit(&mut repo, &[change]);
    });
    assert_eq!(join_states(&hers, (&own, &key(1)), &key(1), "Ben", 0).unwrap(), Joined::Both);
    let mut want = of_both("anna", "ben", "Ben");
    want.insert(String::from("cleo.txt"), String::from("cleo"));
    assert_eq!(files(&hers, key(1)), want);
}

/// A drive that does not answer is an error, and no answer about the states.
#[test]
fn a_write_that_fails_is_said() {
    let Apart { hers, his, .. } = apart();
    let own = manifest(&his);
    come_together(&his, &hers, false);
    let before = manifest(&hers);
    hers.fail_next_create_under(keys::CHECKPOINT_DIR, MetaError::Unsupported(String::from("not now")));
    assert!(join_states(&hers, (&own, &key(1)), &key(1), "Ben", 0).is_err());
    assert_eq!(manifest(&hers), before);
    assert_eq!(join_states(&hers, (&own, &key(1)), &key(1), "Ben", 0).unwrap(), Joined::Both);
}
