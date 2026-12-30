//! The keys of the group on a cluster of one server, from the first identity key to a signed credential, and what happens when a key is
//! revoked or the database is that of last week.

use azlin_creds::{Credential, Holder as PaperFor};
use azlin_keys::Span;
use azlin_regbase::{AccountId, DeviceId, KeyEpoch};
use azlin_registry::rows::KeyKind;
use azlin_registry::session::MAX_CREDENTIAL_TTL;
use azlin_registry::Change;

use super::super::bed::{assertion, at, facts, Bed, DAY};
use super::super::clock::AnotherTime;
use super::super::counts::{For, VISITS_IN_AN_HOUR};
use super::*;

#[tokio::test]
async fn a_new_group_gets_its_keys_and_signs_a_credential() {
    let mut bed = Bed::new();
    assert_eq!(bed.keys.open().await, Err(NotSigned::NoKey));
    bed = Bed::founded().await;
    let id = bed.keys.open().await.unwrap();
    let paper = bed.keys.credential(id, facts(1, at(60))).await.unwrap();
    let paper = Credential::decode(&paper).unwrap();
    assert_eq!(paper.certificate().cred_pub.id(), id);
    assert_eq!(paper.claims().account, AccountId::from_bytes([1; 16]));
    // the server restarts, opens its sealed copy again, and it is the same key
    bed.restart();
    assert_eq!(bed.keys.open().await, Ok(id));
}

/// The refresh was logged with key 1, and the entry that revokes key 1 is applied before the credential is signed.
#[tokio::test]
async fn a_key_that_was_revoked_signs_nothing_more() {
    let mut bed = Bed::founded().await;
    let old = bed.keys.open().await.unwrap();
    bed.keys.credential(old, facts(1, at(60))).await.unwrap();
    bed.revoke(KeyEpoch::new(1), at(60));
    let late = bed.keys.credential(old, facts(1, at(61))).await;
    assert_eq!(late, Err(NotSigned::AnotherKey));
    assert_eq!(bed.keys.open().await, Err(NotSigned::NoKey));
    bed.lead(at(62)).await;
    let new = bed.keys.open().await.unwrap();
    assert_ne!(new, old);
    bed.keys.credential(new, facts(1, at(63))).await.unwrap();
}

#[tokio::test]
async fn a_database_of_last_week_brings_no_old_key_back() {
    let mut bed = Bed::founded().await;
    let old = bed.keys.open().await.unwrap();
    let last_week = bed.key_rows();
    bed.revoke(KeyEpoch::new(1), at(7 * DAY));
    bed.lead(at(7 * DAY)).await;
    let gone = bed
        .key_rows()
        .into_iter()
        .map(|row| Change::DeleteKeyEpoch(azlin_registry::testkit::key_of(&row)));
    bed.commit(&gone.collect::<Vec<_>>());
    let back = last_week.into_iter().map(Change::PutKeyEpoch);
    bed.commit(&back.collect::<Vec<_>>());
    bed.restart();
    match bed.keys.open().await {
        Err(NotSigned::Fault(why)) => assert!(why.contains("older than what"), "{why}"),
        other => panic!("the stolen key is open again: {other:?}"),
    }
    let late = bed.keys.credential(old, facts(1, at(7 * DAY))).await;
    assert_eq!(late, Err(NotSigned::NoKey));
    // the leader makes a key with a number above all that were given out
    bed.lead(at(7 * DAY)).await;
    let new = bed.keys.open().await.unwrap();
    assert_ne!(new, old);
    let paper = bed.keys.credential(new, facts(1, at(7 * DAY))).await;
    let paper = Credential::decode(&paper.unwrap()).unwrap();
    assert!(paper.certificate().epoch > KeyEpoch::new(2));
}

/// Somebody has taken over the program that asks, and wants papers for the time after he is thrown out. PROTOCOL-final.md 8.4 names this test.
#[tokio::test]
async fn the_keyholder_signs_no_time_of_next_week() {
    let bed = Bed::founded().await;
    let (keys, key) = (&bed.keys, bed.keys.open().await.unwrap());
    let before = LeaderTime::from_secs(at(0).as_secs() - 601);
    for asked in [at(7 * DAY), at(601), before] {
        let far = AnotherTime::TooFar {
            asked: asked.as_secs(),
            own: at(0).as_secs(),
        };
        let credential = keys.credential(key, facts(1, asked)).await;
        assert_eq!(credential, Err(NotSigned::AnotherTime(far)));
        let paper = keys.assertion(key, assertion(asked)).await;
        assert_eq!(paper, Err(NotSigned::AnotherTime(far)));
        for step in [Step::NextKey, Step::Try, Step::Identity] {
            let made = keys.step(step, asked).await;
            assert_eq!(made, Err(NoStep::AnotherTime(far)));
        }
    }
    for near in [at(0), at(599)] {
        keys.credential(key, facts(1, near)).await.unwrap();
        keys.assertion(key, assertion(near)).await.unwrap();
    }
}

/// He says that the credential lives for a week. It is one of today all the same.
#[tokio::test]
async fn the_end_of_a_credential_is_made_here() {
    let bed = Bed::founded().await;
    let key = bed.keys.open().await.unwrap();
    let end = async |asked: LeaderTime| {
        let facts = GrantClaims {
            expires_at: asked,
            device: Some(DeviceId::from_bytes([6; 16])),
            scopes: None,
            holder: PaperFor::Key(SignerId::from_bytes([7; 48])),
            ..facts(1, at(5))
        };
        let paper = bed.keys.credential(key, facts).await?;
        Ok::<_, NotSigned>(Credential::decode(&paper).unwrap().claims().expires_at)
    };
    assert_eq!(end(at(5 + 60)).await, Ok(at(5 + 60)));
    let longest = MAX_CREDENTIAL_TTL.as_secs();
    assert_eq!(MAX_CREDENTIAL_TTL, Span::hours(12));
    assert_eq!(end(at(7 * DAY)).await, Ok(at(5 + longest)));
    assert!(matches!(end(at(4)).await, Err(NotSigned::Fault(_))));
}

/// The leader's word alone makes no key: the rows say when one is due.
#[tokio::test]
async fn a_credential_key_is_made_when_the_rows_ask_for_one() {
    let mut bed = Bed::founded().await;
    let before = bed.key_rows();
    let made = bed.keys.step(Step::NextKey, at(0)).await;
    assert_eq!(made, Err(NoStep::NotDue));
    assert_eq!(bed.lead(at(22 * DAY)).await, Vec::<String>::new());
    assert_eq!(bed.key_rows(), before);
    assert_eq!(bed.lead(at(23 * DAY)).await, Vec::<String>::new());
    let rows = bed.key_rows();
    let mut new = rows.iter().filter(|row| !before.contains(row));
    let new = new.next().unwrap();
    assert_eq!(new.kind, KeyKind::Credential);
    assert_eq!(new.epoch, KeyEpoch::new(2));
    assert_eq!(new.not_before, at(23 * DAY));
}

/// A link of the account stands on a page that a million people read. RED when their credentials and those of the account's own devices are
/// counted together: then nobody of the account gets in any more, and a stranger decides when.
#[tokio::test]
async fn strangers_at_a_link_take_no_paper_away_from_the_devices_of_its_account() {
    let bed = Bed::founded().await;
    let id = bed.keys.open().await.unwrap();
    let account = facts(1, at(60)).account;
    for _ in 0..VISITS_IN_AN_HOUR {
        let counted = bed.keys.way().keeper().one_more(For::Visit(account));
        counted.unwrap();
    }
    let visitor = bed.keys.credential(id, facts(1, at(60))).await;
    assert_eq!(visitor, Err(NotSigned::TooMany));
    let device = GrantClaims {
        device: Some(DeviceId::from_bytes([6; 16])),
        holder: PaperFor::Key(SignerId::from_bytes([7; 48])),
        ..facts(1, at(60))
    };
    assert!(bed.keys.credential(id, device).await.is_ok());
}
