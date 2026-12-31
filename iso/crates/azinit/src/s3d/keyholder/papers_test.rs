use azlin_chain::{Document, SpaceLog};
use azlin_keys::ChainSeq;
use azlin_regbase::{
    document_verifier, AccountId, LeaderTime, Place, SignatureSet, SignerPublic, SpaceId,
};
use azlin_seams::{Hash48, RestoreEpoch};

use super::super::bed::{at, Bed, DAY};
use super::super::clock::AnotherTime;
use super::*;

const ACCOUNT: AccountId = AccountId::from_bytes([1; 16]);
const SPACE: SpaceId = SpaceId::from_bytes([4; 16]);

fn place() -> Place {
    Place {
        seq: ChainSeq::MIN,
        hash: Hash48::from_bytes([5; 48]),
        restores: RestoreEpoch::ZERO,
    }
}

fn team_head(hash: u8) -> TeamHead {
    TeamHead {
        account: ACCOUNT,
        place: place(),
        state: Hash48::from_bytes([hash; 48]),
        times: Hash48::from_bytes([5; 48]),
        signed: at(60),
    }
}

fn space_head() -> SpaceHead {
    SpaceHead {
        account: ACCOUNT,
        space: SPACE,
        place: place(),
        times: Hash48::from_bytes([5; 48]),
        log: SpaceLog::Never {
            restores: RestoreEpoch::ZERO,
        },
        signed: at(60),
    }
}

/// The time of the metadata group `of` (the first one is 0), for three questions: `{1: of, 2: the time, 3: 3, 4: the root}`.
fn the_time(of: u8) -> SignedTime {
    let mut text = vec![0xa4, 1, of, 2, 0x1a];
    text.extend(u32::try_from(at(60).as_secs()).unwrap().to_be_bytes());
    text.extend([3, 3, 4, 0x58, 48]);
    text.extend([8; 48]);
    SignedTime::read(&text).unwrap()
}

fn ends() -> SignedEnds {
    SignedEnds {
        account: ACCOUNT,
        space: SPACE,
        at: at(60),
        ends: vec![],
    }
}

/// Both signatures are those of `key`, over the document that was asked for.
fn holds<D: Document + PartialEq>(signed: &Signed<D>, says: &D, key: &SignerPublic) -> bool {
    let set = SignatureSet::from_bytes(signed.signatures()).unwrap();
    let checked = key.check(&document_verifier(), &signed.signed_bytes(), &set);
    signed.told() == says && signed.signer() == key.id() && checked.is_ok()
}

#[tokio::test]
async fn the_active_key_signs_the_four_documents() {
    let bed = Bed::founded().await;
    let id = bed.keys.active().await.unwrap();
    let mut keys = bed.key_rows().into_iter().map(|row| row.public);
    let key = keys.find(|key| key.id() == id).unwrap();
    let team = bed.keys.team_head(team_head(7)).await.unwrap();
    assert!(holds(&team, &team_head(7), &key));
    let space = bed.keys.space_head(space_head()).await.unwrap();
    assert!(holds(&space, &space_head(), &key));
    let time = the_time(0);
    let signed = bed.keys.signed_time(time).await.unwrap();
    assert!(holds(&signed, &time, &key));
    let logs = bed.keys.log_ends(ends()).await.unwrap();
    assert!(holds(&logs, &ends(), &key));
}

#[tokio::test]
async fn a_server_without_a_key_signs_no_head() {
    let bed = Bed::new();
    let answer = bed.keys.space_head(space_head()).await;
    assert_eq!(answer.unwrap_err(), NotSigned::NoKey);
}

/// A head counts for ten minutes. One from next week would be fresh next week, whatever happens until then.
#[tokio::test]
async fn no_document_gets_the_time_of_next_week() {
    let bed = Bed::founded().await;
    let (keys, asked) = (&bed.keys, at(7 * DAY));
    let far = NotSigned::AnotherTime(AnotherTime::TooFar {
        asked: asked.as_secs(),
        own: at(0).as_secs(),
    });
    let team = TeamHead {
        signed: asked,
        ..team_head(7)
    };
    assert_eq!(keys.team_head(team).await.unwrap_err(), far);
    let space = SpaceHead {
        signed: asked,
        ..space_head()
    };
    assert_eq!(keys.space_head(space).await.unwrap_err(), far);
    let logs = SignedEnds {
        at: asked,
        ..ends()
    };
    assert_eq!(keys.log_ends(logs).await.unwrap_err(), far);
    let time = SignedTime {
        time: asked,
        ..the_time(0)
    };
    assert_eq!(keys.signed_time(time).await.unwrap_err(), far);
}

/// A tree with the root of zeros was never counted: somebody forgot to fill the head in.
#[tokio::test]
async fn a_document_that_breaks_its_rules_is_not_signed() {
    let bed = Bed::founded().await;
    match bed.keys.team_head(team_head(0)).await {
        Err(NotSigned::Fault(why)) => assert!(why.contains("breaks a rule"), "{why}"),
        other => panic!("{other:?}"),
    }
}

/// Each group signs for its own accounts. Its time says something to those alone who trust its key.
#[tokio::test]
async fn the_time_of_another_group_is_not_signed() {
    let bed = Bed::founded().await;
    let answer = bed.keys.signed_time(the_time(1)).await;
    assert!(matches!(answer, Err(NotSigned::Fault(_))), "{answer:?}");
}
