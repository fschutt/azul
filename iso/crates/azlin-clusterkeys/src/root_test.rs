use azlin_proto::placement::fixture;
use azlin_proto::placement::map::{ClusterMap, Founding, Rule};
use azlin_proto::placement::sign::{verify_row, Refusal, KEY_OVERLAP_SECS};
use azul_crypto::rng::OsRng;

use super::*;
use crate::kit::{ExportKey, OffSite};

const EXPORT: &str = "AGE-SECRET-KEY-1QPZRY9X8GF2TVDW0S3JN54KHCE6MUA7LQPZRY9X8GF2TVDW0S3JN54KHCE";
const THEN: i64 = 1_798_588_800;
const LATER: i64 = THEN + 90 * 86_400;

fn founded() -> (Founded, RecoveryKit) {
    let about = About {
        cluster: "eu1".to_string(),
        made: UnixSecs::new(THEN),
        copy: OffSite::None,
        export: ExportKey::parse(EXPORT).unwrap(),
    };
    found(about, &mut OsRng).unwrap()
}

fn first_map(root: RootId) -> ClusterMap {
    ClusterMap::first(Founding {
        cluster: "eu1",
        operator: "Test",
        root,
        rule: Rule::ONE_SERVER,
        created_at: THEN,
    })
}

#[test]
fn the_first_map_of_a_founded_cluster_counts() {
    let (founded, kit) = founded();
    assert_eq!(founded.root, kit.root());
    assert_eq!(founded.map_key.gen, 0);
    let trust = key_trust(Some(&founded.root), &[], &[founded.row]);
    let row = founded.map_key.sign(&first_map(founded.root)).unwrap();
    assert!(verify_row(&trust, &row, THEN).is_ok());
}

/// The laptop is gone with the map key on it. What a reader knew from the beginning is the name of the root, and it still is the same.
#[test]
fn a_lost_map_key_is_replaced_and_no_connection_text_changes() {
    let (founded, kit) = founded();
    let from_paper = RecoveryKit::from_text(&kit.to_text()).unwrap();
    let rows = [founded.row.clone()];
    let next = from_paper
        .new_map_key(KnownKeys::Running(&rows), UnixSecs::new(LATER), &mut OsRng)
        .unwrap();
    assert_eq!((next.key.gen, next.from), (1, MadeFrom::TheKit));
    assert_eq!(from_paper.root(), founded.root);

    let trust = key_trust(Some(&founded.root), &rows, &[next.row]);
    let second = first_map(founded.root).successor(LATER);
    let new = next.key.sign(&second).unwrap();
    assert!(verify_row(&trust, &new, LATER).is_ok());
    // whoever has the old laptop signs for one day more, and then no longer
    let old = founded.map_key.sign(&second).unwrap();
    assert!(matches!(
        verify_row(&trust, &old, LATER + KEY_OVERLAP_SECS),
        Err(Refusal::RetiredKey { .. })
    ));
}

/// The kit was used once and not printed again: its map key may be the one that was stolen now.
#[test]
fn the_map_key_of_the_kit_is_used_once() {
    let (founded, kit) = founded();
    let at = |days: i64| UnixSecs::new(LATER + days * 86_400);
    let mut rows = vec![founded.row];
    let first = kit
        .new_map_key(KnownKeys::Running(&rows), at(0), &mut OsRng)
        .unwrap();
    rows.push(first.row);
    let second = kit
        .new_map_key(KnownKeys::Running(&rows), at(9), &mut OsRng)
        .unwrap();
    assert_eq!((second.key.gen, second.from), (2, MadeFrom::Now));
    assert_ne!(second.key.public(), first.key.public());
    // the copy is from before the first replacement and cannot say that the key was used
    let from_copy = kit
        .new_map_key(KnownKeys::FromACopy(&rows[..1]), at(9), &mut OsRng)
        .unwrap();
    assert_eq!(from_copy.from, MadeFrom::Now);
}

/// An app saw map key 1, which was made after the copy. Another key 1 would be refused by it for ever.
#[test]
fn after_a_copy_no_number_is_given_out_twice() {
    let (founded, kit) = founded();
    let rows = [founded.row];
    let now = UnixSecs::new(LATER);
    let seen = kit
        .new_map_key(KnownKeys::Running(&rows), now, &mut OsRng)
        .unwrap();
    let again = kit
        .new_map_key(KnownKeys::FromACopy(&rows), now, &mut OsRng)
        .unwrap();
    assert_eq!(again.key.gen, GAP_AFTER_A_COPY);
    let app = key_trust(Some(&kit.root()), &[seen.row], &[again.row]);
    assert!(app.refused().is_empty(), "{:?}", app.refused());
    assert_eq!(app.newest(), Some(GAP_AFTER_A_COPY));
}

/// No row, or only rows of a stranger, is no cluster without a map key.
#[test]
fn an_empty_list_of_map_keys_is_no_answer() {
    let (_, kit) = founded();
    let now = UnixSecs::new(LATER);
    let strange = fixture::vouched_by(&fixture::root_of(9), &fixture::map_key(5), THEN);
    for rows in [&[][..], std::slice::from_ref(&strange)] {
        for known in [KnownKeys::Running(rows), KnownKeys::FromACopy(rows)] {
            let refused = kit.new_map_key(known, now, &mut OsRng).unwrap_err();
            assert_eq!(refused, KitError::NoKeyKnown);
        }
    }
    let said = kit
        .new_map_key(KnownKeys::HighestSeen(3), now, &mut OsRng)
        .unwrap();
    assert_eq!(said.key.gen, 3 + GAP_AFTER_A_COPY);
    let last = kit.new_map_key(KnownKeys::HighestSeen(u32::MAX), now, &mut OsRng);
    assert_eq!(last.unwrap_err(), KitError::NumbersUsedUp);
}

/// The clock of the new laptop stands in 1970. The key that is replaced ends all the same.
#[test]
fn a_clock_that_is_behind_does_not_bring_the_old_key_back() {
    let (founded, kit) = founded();
    let rows = [founded.row];
    let next = kit
        .new_map_key(KnownKeys::Running(&rows), UnixSecs::new(5), &mut OsRng)
        .unwrap();
    assert_eq!(next.row.activated_at, THEN);
    let trust = key_trust(Some(&founded.root), &rows, &[next.row]);
    assert!(!trust.accepts(0, THEN + KEY_OVERLAP_SECS));
    assert!(trust.accepts(1, THEN + KEY_OVERLAP_SECS));
}
