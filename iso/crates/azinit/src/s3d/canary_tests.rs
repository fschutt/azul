//! The canary's keys, its bytes and what a round writes, verifies and deletes.

use super::*;

const NOW: UnixSecs = UnixSecs::new(1_791_590_400);

fn at(offset: i64) -> UnixSecs {
    UnixSecs::new(NOW.get() + offset)
}

fn sz(n: usize) -> ByteSize {
    ByteSize::of_len(n)
}

#[test]
fn a_canary_key_names_its_round_and_size_and_parses_back() {
    let k = key(NOW, 3, sz(4 * 1024 * 1024 + 1));
    assert_eq!(k, format!("canary/{}/03-4194305", NOW.get()));
    assert_eq!(parse_key(&k), Some((NOW, sz(4 * 1024 * 1024 + 1))));
    assert_eq!(parse_key("canary/x/01-5"), None);
    assert_eq!(
        parse_key("other/123/01-5"),
        None,
        "only the canary's own prefix"
    );
    assert_eq!(parse_key("canary/123/01-"), None);
}

/// The bytes come from the key alone, so any runner (a new process, another machine) can check
/// any object without a ledger, and two objects never share their bytes.
#[test]
fn the_bytes_of_an_object_follow_from_its_key() {
    let a = key(NOW, 0, sz(5000));
    let b = key(NOW, 1, sz(5000));
    assert_eq!(pattern(&a, sz(5000)), pattern(&a, sz(5000)));
    assert_ne!(pattern(&a, sz(5000)), pattern(&b, sz(5000)));
    assert_eq!(pattern(&a, sz(0)), Vec::<u8>::new());
    assert_eq!(pattern(&a, sz(5000)).len(), 5000);
}

/// A round reads back what it just wrote and what the round before wrote, plus a sample of the
/// older objects, deletes what passed the retention, and names every object it expected that the
/// listing does not have.
#[test]
fn a_round_verifies_the_new_the_previous_and_a_sample_and_deletes_the_expired() {
    let retention = Secs::hours(48);
    let old = key(at(-3 * 86_400), 0, sz(1));
    let kept: Vec<String> = (0..40).map(|i| key(at(-86_400 + i), 0, sz(1))).collect();
    let previous = vec![key(at(-600), 0, sz(1)), key(at(-600), 1, sz(4096))];
    let fresh = vec![key(NOW, 0, sz(1))];
    let mut listed = vec![old.clone(), previous[0].clone(), fresh[0].clone()];
    listed.extend(kept.iter().cloned());
    let plan = plan_round(&listed, &previous, &fresh, NOW, retention, 8, 7);
    assert_eq!(plan.delete, vec![old.clone()]);
    assert_eq!(
        plan.missing,
        vec![previous[1].clone()],
        "listed objects only"
    );
    for k in previous.iter().take(1).chain(&fresh) {
        assert!(plan.verify.contains(k), "{k} is read back");
    }
    let sampled = plan.verify.iter().filter(|k| kept.contains(k)).count();
    assert_eq!(sampled, 8, "a sample of the older objects");
    assert!(
        !plan.verify.contains(&old),
        "an expired object is deleted, not read"
    );
    assert_eq!(
        plan,
        plan_round(&listed, &previous, &fresh, NOW, retention, 8, 7),
        "the same seed, the same sample"
    );
}

#[test]
fn a_round_with_damage_is_not_ok_and_its_detail_names_it() {
    let mut r = Round {
        written: 4,
        verified: 6,
        ..Default::default()
    };
    assert!(r.judge(), "a round that wrote and read back is ok");
    r.wrong.push(key(NOW, 0, sz(1)));
    assert!(!r.judge());
    assert!(r.detail().contains("wrong bytes"), "{}", r.detail());
}

/// TESTREVIEW27 canary_tests.rs:71: an empty round was ok, so a round where every PUT failed and
/// nothing was read back kept the durability canary green.
#[test]
fn a_round_that_verified_nothing_is_not_ok() {
    let mut nothing = Round {
        write_failures: vec![format!("{}: 503", key(NOW, 0, sz(1)))],
        ..Default::default()
    };
    assert!(!nothing.judge());
    assert!(
        nothing.detail().contains("nothing verified"),
        "{}",
        nothing.detail()
    );
    let mut unread = Round {
        written: 3,
        ..Default::default()
    };
    assert!(!unread.judge(), "written, never read back");
    assert!(
        unread.detail().contains("nothing verified"),
        "{}",
        unread.detail()
    );
}

/// REVIEW28 B1-4: one rule names the canary's buckets, for the round and for the S3 front (whose
/// reads of them go to the disks).
#[test]
fn b1_4_a_canary_bucket_is_named_by_one_rule() {
    for yes in ["azlin-canary", "azlin-canary-eu1", "azlin-canary-x"] {
        assert!(is_canary_bucket(yes), "{yes}");
    }
    for no in [
        "azlin-canary-",
        "azlin-canaryx",
        "my-azlin-canary",
        "d-abc",
        "",
    ] {
        assert!(!is_canary_bucket(no), "{no}");
    }
    let mut snap = ControlSnapshot::default();
    for name in [
        "azlin-canary",
        "azlin-canary-eu1",
        "azlin-canary-",
        "azlin-canaryx",
        "d-abc",
    ] {
        snap.buckets.push(bucket(name, 1));
    }
    let named = canary_buckets(&snap, 1);
    assert_eq!(
        named,
        vec!["azlin-canary".to_string(), "azlin-canary-eu1".to_string()]
    );
}

/// REVIEW28 B1-2: a round that wrote or verified nothing is not green, and is not damage either:
/// the page for damaged bytes is for an object lost, wrong or unreadable.
#[test]
fn b1_2_a_round_with_no_evidence_is_not_damage() {
    let mut blind = Round {
        write_failures: vec![format!("{}: 503", key(NOW, 0, sz(1)))],
        verified: 3,
        ..Default::default()
    };
    assert!(!blind.judge(), "not green");
    assert!(!blind.damaged(), "and no damage found");
    let mut lost = Round {
        written: 2,
        verified: 2,
        lost: vec!["canary/1/00-1".into()],
        ..Default::default()
    };
    assert!(!lost.judge());
    assert!(lost.damaged());
    for mut r in [
        Round {
            written: 1,
            verified: 1,
            wrong: vec!["x".into()],
            ..Default::default()
        },
        Round {
            written: 1,
            verified: 1,
            unreadable: vec!["x".into()],
            ..Default::default()
        },
    ] {
        r.judge();
        assert!(r.damaged());
    }
    let mut green = Round {
        written: 1,
        verified: 1,
        ..Default::default()
    };
    assert!(green.judge() && !green.damaged());
}

fn bucket(name: &str, block_id: i64) -> azlin_proto::control::Bucket {
    azlin_proto::control::Bucket {
        name: name.into(),
        block_id,
        quota_bytes: azlin_proto::units::ByteSize::new(1 << 30),
        read_only: false,
        canary: false,
        created_at: 0,
        deleted_at: None,
        retention_days: azlin_proto::units::Days::new(14),
        lockdown_until: None,
        ban_until: None,
        read_only_reason: azlin_proto::control::ReadOnlyWhy::Unpaid,
    }
}

/// ARCH27 M41: the canary had no production home - only `azctl canary --loop` on someone's
/// computer wrote rounds. Each block's leader runs one on its own block's canary buckets: the
/// shared name or `azlin-canary-*`, not another block's, a deleted or read-only one, or a name
/// that only starts the same.
#[test]
fn m41_a_blocks_leader_finds_its_own_canary_buckets() {
    let mut gone = bucket("azlin-canary-old", 1);
    gone.deleted_at = Some(NOW.get());
    let mut frozen = bucket("azlin-canary-ro", 1);
    frozen.read_only = true;
    let snap = ControlSnapshot {
        buckets: vec![
            bucket("azlin-canary", 1),
            bucket("azlin-canary-b1x", 1),
            bucket("azlin-canary-b2", 2),
            bucket("azlin-canaryx", 1),
            bucket("azlin-canary-", 1),
            bucket("photos", 1),
            gone,
            frozen,
        ],
        ..Default::default()
    };
    assert_eq!(
        canary_buckets(&snap, 1),
        vec!["azlin-canary".to_string(), "azlin-canary-b1x".to_string()]
    );
    assert_eq!(
        canary_buckets(&snap, 2),
        vec!["azlin-canary-b2".to_string()]
    );
    assert!(canary_buckets(&snap, 3).is_empty());
}

/// M41: a leader's rounds come often enough that one missed round never reads as a stopped
/// canary, and what it records is the round `azctl canary --report` and the watcher read.
#[test]
fn m41_a_leaders_rounds_come_well_inside_the_stall_and_land_in_canary_runs() {
    let every = ROUND_EVERY.to_i64();
    assert!(
        3 * every < azlin_proto::alerts::CANARY_STALLED_SECS.to_i64(),
        "two missed rounds do not page"
    );
    let mut r = Round {
        at: NOW,
        bucket: BUCKET.into(),
        written: 5,
        verified: 7,
        ..Default::default()
    };
    r.lost.push(key(at(-600), 1, sz(1)));
    r.judge();
    let stmts = record_stmts(&r);
    assert_eq!(stmts.len(), 2);
    let sql: Vec<String> = stmts.iter().map(|s| format!("{s:?}")).collect();
    assert!(
        sql[0].contains("insert or replace into canary_runs"),
        "{}",
        sql[0]
    );
    assert!(
        sql[0].contains("1 lost"),
        "the detail names the damage: {}",
        sql[0]
    );
    assert!(
        sql[1].contains("delete from canary_runs where at < ?"),
        "{}",
        sql[1]
    );
    assert!(
        sql[1].contains(&NOW.minus(KEEP_RUNS).get().to_string()),
        "rows older than 30 days go: {}",
        sql[1]
    );
}
