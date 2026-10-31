//! The canary's keys, its bytes and what a round writes, verifies and deletes.

use super::*;

const NOW: i64 = 1_791_590_400;

#[test]
fn a_canary_key_names_its_round_and_size_and_parses_back() {
    let k = key(NOW, 3, 4 * 1024 * 1024 + 1);
    assert_eq!(k, format!("canary/{NOW}/03-4194305"));
    assert_eq!(parse_key(&k), Some((NOW, 4 * 1024 * 1024 + 1)));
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
    let a = key(NOW, 0, 5000);
    let b = key(NOW, 1, 5000);
    assert_eq!(pattern(&a, 5000), pattern(&a, 5000));
    assert_ne!(pattern(&a, 5000), pattern(&b, 5000));
    assert_eq!(pattern(&a, 0), Vec::<u8>::new());
    assert_eq!(pattern(&a, 5000).len(), 5000);
}

/// A round reads back what it just wrote and what the round before wrote, plus a sample of the
/// older objects, deletes what passed the retention, and names every object it expected that the
/// listing does not have.
#[test]
fn a_round_verifies_the_new_the_previous_and_a_sample_and_deletes_the_expired() {
    let retention = 2 * 86_400;
    let old = key(NOW - 3 * 86_400, 0, 1);
    let kept: Vec<String> = (0..40).map(|i| key(NOW - 86_400 + i, 0, 1)).collect();
    let previous = vec![key(NOW - 600, 0, 1), key(NOW - 600, 1, 4096)];
    let fresh = vec![key(NOW, 0, 1)];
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
    r.wrong.push(key(NOW, 0, 1));
    assert!(!r.judge());
    assert!(r.detail().contains("wrong bytes"), "{}", r.detail());
}

/// TESTREVIEW27 canary_tests.rs:71: an empty round was ok, so a round where every PUT failed and
/// nothing was read back kept the durability canary green.
#[test]
fn a_round_that_verified_nothing_is_not_ok() {
    let mut nothing = Round {
        write_failures: vec![format!("{}: 503", key(NOW, 0, 1))],
        ..Default::default()
    };
    assert!(!nothing.judge());
    assert!(nothing.detail().contains("nothing verified"), "{}", nothing.detail());
    let mut unread = Round {
        written: 3,
        ..Default::default()
    };
    assert!(!unread.judge(), "written, never read back");
    assert!(unread.detail().contains("nothing verified"), "{}", unread.detail());
}
