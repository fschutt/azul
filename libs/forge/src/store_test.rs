use super::*;

use crate::algs::SHA384;
use crate::fold::fold;
use crate::ops::{seal, Op, Pack};
use crate::testkit::{FakeHasher, MemRepo, MemServer};

fn hasher() -> FakeHasher {
    FakeHasher::new()
}

fn pack(kind: EntityKind, entity: Option<&HashId>, lamport: u64, text: &str) -> Pack {
    let ops = if entity.is_none() {
        vec![Op::Create {
            title: text.to_string(),
            body: String::new(),
            number: None,
            nonce: text.as_bytes().to_vec(),
            pull: None,
        }]
    } else {
        vec![Op::Comment {
            body: text.to_string(),
            reply_to: None,
        }]
    };
    Pack {
        kind,
        entity: entity.cloned(),
        author: String::from("alice"),
        lamport,
        parents: Vec::new(),
        ops,
        source: None,
    }
}

fn born(kind: EntityKind, text: &str) -> Sealed {
    seal(pack(kind, None, 1000, text), &hasher(), None).unwrap()
}

fn reply(entity: &HashId, kind: EntityKind, lamport: u64, text: &str) -> Sealed {
    seal(pack(kind, Some(entity), lamport, text), &hasher(), None).unwrap()
}

fn shard_ref(s: &Sealed) -> String {
    ShardKind::of(s.pack.kind).ref_name(shard_of(&entity_of(s)))
}

/// Two issues whose ids start with the same byte.
fn two_in_one_shard() -> (Sealed, Sealed) {
    let mut by_shard: BTreeMap<u8, Sealed> = BTreeMap::new();
    for i in 0..5000 {
        let s = born(EntityKind::Issue, &format!("issue {i}"));
        let shard = shard_of(&s.id);
        if let Some(other) = by_shard.remove(&shard) {
            return (other, s);
        }
        by_shard.insert(shard, s);
    }
    panic!("no two ids share a first byte in 5000 tries");
}

fn store() -> ShardStore<MemRepo> {
    ShardStore::new(MemRepo::new())
}

#[test]
fn shard_refs_are_named_by_kind_and_first_byte() {
    assert_eq!(
        ShardKind::Issues.ref_name(0xa3),
        "refs/azlin/meta/issues/a3"
    );
    assert_eq!(ShardKind::Pulls.ref_name(5), "refs/azlin/meta/pulls/05");
    assert_eq!(ShardKind::of(EntityKind::Issue), ShardKind::Issues);
    assert_eq!(ShardKind::of(EntityKind::Pull), ShardKind::Pulls);
    assert!(ShardKind::Issues.ref_name(0).starts_with(PREFIX));
}

#[test]
fn a_pack_path_reads_back_and_odd_paths_do_not() {
    let a = born(EntityKind::Issue, "a");
    let b = reply(&a.id, EntityKind::Issue, 2000, "b");
    let path = pack_path(&a.id, &b.id);
    assert_eq!(parse_pack_path(&path), Some((a.id.clone(), b.id.clone())));
    for odd in [
        "",
        "README",
        "a/b",
        "33.zz/33.ab.cbor",
        "no-slash.cbor",
        "33.ab/33.ab.txt",
    ] {
        assert_eq!(parse_pack_path(odd), None, "{odd:?}");
    }
    assert_eq!(entity_of(&a), a.id);
    assert_eq!(entity_of(&b), a.id);
}

#[test]
fn a_pack_is_written_into_the_shard_of_its_entity() {
    let mut st = store();
    let a = born(EntityKind::Issue, "a");
    let report = st.append(std::slice::from_ref(&a)).unwrap();
    assert_eq!(
        report,
        AppendReport {
            written: 1,
            existing: 0,
            commits: 1
        }
    );
    assert_eq!(st.repo.paths(&shard_ref(&a)), vec![pack_path(&a.id, &a.id)]);
}

#[test]
fn a_follower_goes_into_the_folder_of_its_entity_and_the_same_shard() {
    let mut st = store();
    let a = born(EntityKind::Issue, "a");
    let b = reply(&a.id, EntityKind::Issue, 2000, "b");
    assert_eq!(shard_ref(&a), shard_ref(&b));
    st.append(&[a.clone(), b.clone()]).unwrap();
    let paths = st.repo.paths(&shard_ref(&a));
    assert_eq!(paths.len(), 2);
    assert!(paths.contains(&pack_path(&a.id, &b.id)));
    assert!(paths
        .iter()
        .all(|p| p.starts_with(&format!("{}/", id_text(&a.id)))));
}

#[test]
fn the_same_pack_again_writes_nothing() {
    let mut st = store();
    let a = born(EntityKind::Issue, "a");
    st.append(std::slice::from_ref(&a)).unwrap();
    let made = st.repo.commits_made;
    let report = st.append(std::slice::from_ref(&a)).unwrap();
    assert_eq!(
        report,
        AppendReport {
            written: 0,
            existing: 1,
            commits: 0
        }
    );
    assert_eq!(st.repo.commits_made, made);
}

#[test]
fn a_pack_twice_in_one_call_is_written_once() {
    let mut st = store();
    let a = born(EntityKind::Issue, "a");
    let report = st.append(&[a.clone(), a.clone()]).unwrap();
    assert_eq!(report.written, 1);
}

#[test]
fn the_packs_of_one_shard_are_one_commit() {
    let mut st = store();
    let a = born(EntityKind::Issue, "a");
    let packs: Vec<Sealed> = std::iter::once(a.clone())
        .chain((0..5).map(|i| reply(&a.id, EntityKind::Issue, 2000 + i, &format!("r{i}"))))
        .collect();
    let report = st.append(&packs).unwrap();
    assert_eq!(report.written, 6);
    assert_eq!(report.commits, 1);
}

#[test]
fn issues_and_pull_requests_have_their_own_shards() {
    let mut st = store();
    let i = born(EntityKind::Issue, "an issue");
    let p = born(EntityKind::Pull, "a pull request");
    st.append(&[i.clone(), p.clone()]).unwrap();
    assert!(shard_ref(&i).contains("/issues/"));
    assert!(shard_ref(&p).contains("/pulls/"));
    assert_eq!(st.repo.list_refs(PREFIX).unwrap().len(), 2);
}

#[test]
fn entities_are_spread_over_shards_one_commit_each() {
    let mut st = store();
    let packs: Vec<Sealed> = (0..40)
        .map(|i| born(EntityKind::Issue, &format!("issue {i}")))
        .collect();
    let shards: BTreeSet<String> = packs.iter().map(shard_ref).collect();
    assert!(shards.len() > 5);
    let report = st.append(&packs).unwrap();
    assert_eq!(report.commits, shards.len());
    assert_eq!(report.written, 40);
}

#[test]
fn load_reads_back_what_was_written() {
    let mut st = store();
    let a = born(EntityKind::Issue, "a");
    let b = reply(&a.id, EntityKind::Issue, 2000, "b");
    let p = born(EntityKind::Pull, "p");
    st.append(&[a.clone(), b.clone(), p.clone()]).unwrap();
    let loaded = st
        .load(&hasher(), &[ShardKind::Issues, ShardKind::Pulls])
        .unwrap();
    assert_eq!(loaded.set.len(), 3);
    assert_eq!(loaded.shards, 2);
    assert_eq!(loaded.unverified, 0);
    assert!(loaded.skipped.is_empty());
    assert!(loaded.notes.is_empty());
    let e = fold(&loaded.set, &a.id).unwrap();
    assert_eq!(e.comments.len(), 1);
    assert_eq!(e.title, "a");
    assert!(fold(&loaded.set, &p.id).unwrap().complete);
    // Only the kinds asked for.
    let issues = st.load(&hasher(), &[ShardKind::Issues]).unwrap();
    assert_eq!(issues.set.len(), 2);
}

#[test]
fn load_entity_reads_only_its_folder() {
    let (a, c) = two_in_one_shard();
    let b = reply(&a.id, EntityKind::Issue, 2000, "b");
    let mut st = store();
    st.append(&[a.clone(), b.clone(), c.clone()]).unwrap();
    assert_eq!(shard_ref(&a), shard_ref(&c));
    let one = st.load_entity(&hasher(), ShardKind::Issues, &a.id).unwrap();
    assert_eq!(one.set.len(), 2);
    assert!(one.set.get(&a.id).is_some() && one.set.get(&b.id).is_some());
    assert!(one.set.get(&c.id).is_none());
    let other = st.load_entity(&hasher(), ShardKind::Issues, &c.id).unwrap();
    assert_eq!(other.set.len(), 1);
}

#[test]
fn a_file_that_is_not_a_pack_is_skipped_with_a_reason() {
    let mut st = store();
    let a = born(EntityKind::Issue, "a");
    st.append(std::slice::from_ref(&a)).unwrap();
    let name = shard_ref(&a);
    let tip = st.repo.ref_tip(&name).unwrap();
    st.repo
        .commit_add(
            &name,
            tip.as_ref(),
            &[],
            &[
                (String::from("README.txt"), b"hello".to_vec()),
                (format!("{}/garbage.cbor", id_text(&a.id)), b"x".to_vec()),
            ],
            "other things",
        )
        .unwrap();
    let loaded = st.load(&hasher(), &[ShardKind::Issues]).unwrap();
    assert_eq!(loaded.set.len(), 1);
    let mut codes: Vec<&str> = loaded.skipped.iter().map(|s| s.code).collect();
    codes.sort_unstable();
    assert_eq!(codes, vec!["store-not-a-pack", "store-not-a-pack"]);
}

#[test]
fn a_pack_in_the_wrong_folder_is_skipped() {
    let mut st = store();
    let a = born(EntityKind::Issue, "a");
    let b = born(EntityKind::Issue, "b");
    // `b` filed under the folder of `a`, in the shard of `a`.
    let name = shard_ref(&a);
    st.repo
        .commit_add(
            &name,
            None,
            &[],
            &[(pack_path(&a.id, &b.id), b.bytes.clone())],
            "misfiled",
        )
        .unwrap();
    let loaded = st.load(&hasher(), &[ShardKind::Issues]).unwrap();
    assert!(loaded.set.is_empty());
    assert_eq!(
        loaded.skipped,
        vec![Skipped {
            path: pack_path(&a.id, &b.id),
            code: "store-wrong-folder"
        }]
    );
}

#[test]
fn bytes_that_do_not_match_their_name_are_skipped() {
    let mut st = store();
    let a = born(EntityKind::Issue, "a");
    let b = born(EntityKind::Issue, "b");
    // The file is named for `a` and holds the bytes of `b`.
    let name = shard_ref(&a);
    st.repo
        .commit_add(
            &name,
            None,
            &[],
            &[(pack_path(&a.id, &a.id), b.bytes.clone())],
            "forged",
        )
        .unwrap();
    let loaded = st.load(&hasher(), &[ShardKind::Issues]).unwrap();
    assert!(loaded.set.is_empty());
    assert_eq!(
        loaded.skipped.first().map(|s| s.code),
        Some("ops-id-mismatch")
    );
}

#[test]
fn a_pack_that_is_not_cbor_is_skipped() {
    let mut st = store();
    let a = born(EntityKind::Issue, "a");
    st.repo
        .commit_add(
            &shard_ref(&a),
            None,
            &[],
            &[(pack_path(&a.id, &a.id), b"{\"json\": true}".to_vec())],
            "junk",
        )
        .unwrap();
    let loaded = st.load(&hasher(), &[ShardKind::Issues]).unwrap();
    assert!(loaded.set.is_empty());
    assert_eq!(loaded.skipped.first().map(|s| s.code), Some("ops-decode"));
}

#[test]
fn a_hash_this_build_cannot_compute_is_kept_and_counted_unverified() {
    let mut st = store();
    let a = born(EntityKind::Issue, "a");
    st.append(std::slice::from_ref(&a)).unwrap();
    let nothing = FakeHasher::only(&[]);
    let loaded = st.load(&nothing, &[ShardKind::Issues]).unwrap();
    assert_eq!(loaded.set.len(), 1);
    assert_eq!(loaded.unverified, 1);
    assert!(loaded.skipped.is_empty());
    assert_eq!(a.id.alg, SHA384);
}

#[test]
fn a_lost_race_is_read_again_and_retried() {
    let mut st = store();
    let a = born(EntityKind::Issue, "a");
    let name = shard_ref(&a);
    st.repo.interfere_once(
        &name,
        vec![(String::from("other/thing.cbor"), b"other".to_vec())],
    );
    let report = st.append(std::slice::from_ref(&a)).unwrap();
    assert_eq!(report.written, 1);
    assert_eq!(report.commits, 1);
    let paths = st.repo.paths(&name);
    assert_eq!(paths.len(), 2, "the other writer's file and ours");
    assert!(paths.contains(&pack_path(&a.id, &a.id)));
}

#[test]
fn a_shard_that_never_stops_moving_is_busy_and_nothing_is_lost() {
    let mut st = store();
    let a = born(EntityKind::Issue, "a");
    let name = shard_ref(&a);
    for i in 0..=MAX_ATTEMPTS {
        st.repo
            .interfere_once(&name, vec![(format!("other/{i}.cbor"), vec![i as u8])]);
    }
    let err = st.append(std::slice::from_ref(&a)).unwrap_err();
    assert_eq!(err, StoreError::Busy(name.clone()));
    assert_eq!(err.code(), "store-busy");
    // The other writer's files are all there; ours is not, and a later append works.
    assert_eq!(st.repo.paths(&name).len(), MAX_ATTEMPTS);
    st.append(std::slice::from_ref(&a)).unwrap();
    assert!(st.repo.paths(&name).contains(&pack_path(&a.id, &a.id)));
}

fn client(server: &MemServer) -> ShardStore<MemRepo> {
    ShardStore::new(MemRepo::with_remote(server))
}

#[test]
fn a_second_client_gets_what_the_first_pushed() {
    let server = MemServer::new();
    let mut one = client(&server);
    let mut two = client(&server);
    let a = born(EntityKind::Issue, "a");
    let b = reply(&a.id, EntityKind::Issue, 2000, "b");
    one.append(&[a.clone(), b.clone()]).unwrap();
    let up = one.sync("origin").unwrap();
    assert_eq!(up.pushed, 1);
    assert_eq!(server.paths(&shard_ref(&a)).len(), 2);

    let down = two.sync("origin").unwrap();
    assert_eq!(down.fast_forwarded, 1);
    assert_eq!(down.files_in, 2);
    assert_eq!(down.pushed, 0);
    let got = two.load(&hasher(), &[ShardKind::Issues]).unwrap();
    assert_eq!(got.set.len(), 2);
}

#[test]
fn two_clients_that_wrote_to_one_shard_end_with_the_union() {
    let (a, c) = two_in_one_shard();
    let server = MemServer::new();
    let mut one = client(&server);
    let mut two = client(&server);
    one.append(std::slice::from_ref(&a)).unwrap();
    two.append(std::slice::from_ref(&c)).unwrap();
    assert_eq!(shard_ref(&a), shard_ref(&c));
    let name = shard_ref(&a);

    one.sync("origin").unwrap();
    let report = two.sync("origin").unwrap();
    assert_eq!(report.merged, 1);
    assert_eq!(report.files_in, 1);
    assert_eq!(report.pushed, 1);
    assert_eq!(
        two.repo.parents_of_tip(&name),
        2,
        "a merge commit with both tips"
    );
    assert_eq!(server.paths(&name).len(), 2);

    let back = one.sync("origin").unwrap();
    assert_eq!(back.fast_forwarded, 1);
    let x = one.load(&hasher(), &[ShardKind::Issues]).unwrap();
    let y = two.load(&hasher(), &[ShardKind::Issues]).unwrap();
    assert_eq!(x.set, y.set);
    assert_eq!(x.set.len(), 2);
}

#[test]
fn syncing_again_with_nothing_new_does_nothing() {
    let server = MemServer::new();
    let mut one = client(&server);
    one.append(&[born(EntityKind::Issue, "a")]).unwrap();
    one.sync("origin").unwrap();
    let made = one.repo.commits_made;
    let again = one.sync("origin").unwrap();
    assert_eq!(
        again,
        SyncReport {
            rounds: 1,
            ..SyncReport::default()
        }
    );
    assert_eq!(one.repo.commits_made, made);
}

#[test]
fn a_push_that_is_refused_is_fetched_merged_and_pushed_again() {
    let server = MemServer::new();
    let mut one = client(&server);
    let a = born(EntityKind::Issue, "a");
    let name = shard_ref(&a);
    one.append(std::slice::from_ref(&a)).unwrap();
    one.sync("origin").unwrap();
    // A reply is written here; before it is pushed, another client pushes to the same shard.
    let b = reply(&a.id, EntityKind::Issue, 2000, "b");
    one.append(std::slice::from_ref(&b)).unwrap();
    one.repo.race_on_push(
        &name,
        vec![(String::from("other/thing.cbor"), b"other".to_vec())],
    );
    let report = one.sync("origin").unwrap();
    assert_eq!(report.rounds, 2);
    assert_eq!(report.merged, 1);
    let paths = server.paths(&name);
    assert_eq!(paths.len(), 3);
    assert!(paths.contains(&pack_path(&a.id, &b.id)));
    assert!(paths.contains(&String::from("other/thing.cbor")));
}

#[test]
fn a_remote_that_keeps_refusing_is_busy_after_a_few_rounds() {
    let server = MemServer::new();
    let mut one = client(&server);
    let a = born(EntityKind::Issue, "a");
    let name = shard_ref(&a);
    one.append(std::slice::from_ref(&a)).unwrap();
    for i in 0..=MAX_SYNC_ROUNDS {
        one.repo
            .race_on_push(&name, vec![(format!("other/{i}.cbor"), vec![i as u8])]);
    }
    // The first push finds the shard new on the server and is a fast-forward; give the server
    // something first so that every push races.
    server
        .advance(&name, &[(String::from("seed.cbor"), b"seed".to_vec())])
        .unwrap();
    let err = one.sync("origin").unwrap_err();
    assert_eq!(err, StoreError::Busy(String::from("origin")));
}

#[test]
fn a_path_with_two_contents_is_a_conflict_not_a_silent_choice() {
    let server = MemServer::new();
    let mut one = client(&server);
    let name = ShardKind::Issues.ref_name(7);
    one.repo
        .commit_add(
            &name,
            None,
            &[],
            &[(String::from("x/y.cbor"), b"mine".to_vec())],
            "local",
        )
        .unwrap();
    server
        .advance(&name, &[(String::from("x/y.cbor"), b"theirs".to_vec())])
        .unwrap();
    let err = one.sync("origin").unwrap_err();
    assert_eq!(err, StoreError::Conflict(String::from("x/y.cbor")));
    assert_eq!(err.code(), "store-conflict");
}

#[test]
fn a_remote_that_does_not_exist_is_a_backend_error() {
    let mut st = store();
    let err = st.sync("nowhere").unwrap_err();
    assert!(matches!(err, StoreError::Backend(_)));
    assert!(err.to_string().contains("git said"));
}

#[test]
fn the_merge_of_two_devices_reads_the_same_issue_on_both() {
    // Both devices drain nothing: each writes its own replies to the issue, offline.
    let server = MemServer::new();
    let mut one = client(&server);
    let mut two = client(&server);
    let a = born(EntityKind::Issue, "the issue");
    one.append(std::slice::from_ref(&a)).unwrap();
    one.sync("origin").unwrap();
    two.sync("origin").unwrap();

    let ra = reply(&a.id, EntityKind::Issue, 2000, "from the first device");
    let rb = reply(&a.id, EntityKind::Issue, 2100, "from the second device");
    one.append(std::slice::from_ref(&ra)).unwrap();
    two.append(std::slice::from_ref(&rb)).unwrap();
    one.sync("origin").unwrap();
    two.sync("origin").unwrap();
    one.sync("origin").unwrap();

    let x = one.load(&hasher(), &[ShardKind::Issues]).unwrap();
    let y = two.load(&hasher(), &[ShardKind::Issues]).unwrap();
    let ex = fold(&x.set, &a.id).unwrap();
    let ey = fold(&y.set, &a.id).unwrap();
    assert_eq!(ex, ey);
    let bodies: Vec<&str> = ex.comments.iter().map(|c| c.body.as_str()).collect();
    assert_eq!(
        bodies,
        vec!["from the first device", "from the second device"]
    );
}

#[test]
fn the_error_codes_are_distinct() {
    let errors = [
        StoreError::Moved,
        StoreError::Missing(String::from("x")),
        StoreError::Conflict(String::from("x")),
        StoreError::Backend(String::from("x")),
        StoreError::Ops(OpsError::IdMismatch),
        StoreError::Busy(String::from("x")),
        StoreError::Limit(String::from("x")),
    ];
    let mut codes: Vec<&str> = errors.iter().map(StoreError::code).collect();
    codes.sort_unstable();
    codes.dedup();
    assert_eq!(codes.len(), errors.len());
    assert!(errors.iter().all(|e| !e.to_string().is_empty()));
}
