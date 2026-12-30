//! The keys of the group on a cluster of one server, from the first identity key to a signed credential, and what happens when a key is
//! revoked or the database is that of last week.

use azlin_creds::{Credential, Holder as PaperFor, LogRef, Scope, Scopes};
use azlin_keys::ChainSeq;
use azlin_regbase::{CredentialNonce, MemberId, Place, PolicyEpoch};
use azlin_registry::rows::RevokeReason;
use azlin_registry::Change;
use azlin_seams::{Hash48, RestoreEpoch};

use super::super::bed::{at, Bed, DAY};
use super::*;

fn facts(account: u8, now: LeaderTime) -> GrantClaims {
    let log = LogRef::from_bytes([3; 16]);
    GrantClaims {
        account: AccountId::from_bytes([account; 16]),
        member: MemberId::from_bytes([2; 16]),
        device: None,
        family: None,
        policy_epoch: PolicyEpoch::ZERO,
        scopes: Some(Scopes::new(vec![Scope::LogAppend { log }]).unwrap()),
        issued_at: now,
        expires_at: LeaderTime::from_secs(now.as_secs() + 60),
        nonce: CredentialNonce::from_bytes([4; 16]),
        sso: None,
        holder: PaperFor::WhoeverHasIt,
        hardware: None,
        place: Place {
            seq: ChainSeq::MIN,
            hash: Hash48::from_bytes([5; 48]),
            restores: RestoreEpoch::ZERO,
        },
    }
}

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
    let revoke = KeyCmd::Revoke {
        kind: KeyKind::Credential,
        epoch: KeyEpoch::new(1),
        reason: RevokeReason::Lockdown,
    };
    bed.apply(&revoke, at(60));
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
    let revoke = KeyCmd::Revoke {
        kind: KeyKind::Credential,
        epoch: KeyEpoch::new(1),
        reason: RevokeReason::Lockdown,
    };
    bed.apply(&revoke, at(7 * DAY));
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

#[test]
fn one_account_gets_so_many_papers_in_an_hour_and_the_others_get_theirs() {
    let mut papers = Papers::new(PAPERS_IN_AN_HOUR);
    let begin = papers.since;
    let (greedy, other) = (
        AccountId::from_bytes([1; 16]),
        AccountId::from_bytes([2; 16]),
    );
    for _ in 0..PAPERS_IN_AN_HOUR {
        papers.one_more(greedy, begin).unwrap();
    }
    assert_eq!(papers.one_more(greedy, begin), Err(NotSigned::TooMany));
    assert_eq!(papers.one_more(other, begin), Ok(()));
    let later = begin + Duration::from_secs(60 * 60);
    assert_eq!(papers.one_more(greedy, later), Ok(()));
}
