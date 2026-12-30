//! What the feed reads from the copy of this server.

use azlin_proto::placement::fixture::root_of;
use azlin_proto::placement::sign::Issuer;
use azlin_regbase::{AccountId, SpaceId};
use azlin_registry::Change;
use azlin_wire::ids::HeadNumber;

use super::super::test_source::head_row;
use super::heads_of;
use crate::s3d::meta::db::MetaError;
use crate::s3d::meta::registry::leader_tests::Leader;

const ANNA: AccountId = AccountId::from_bytes([1; 16]);
const PLANS: SpaceId = SpaceId::from_bytes([2; 16]);

/// A device compares its spaces with this server. The group follows the root key of a thief, and he wrote the rows. RED when the feed opens
/// the registry by itself: then the device hears that the space has the head 9.
#[tokio::test]
async fn the_feed_believes_no_registry_that_follows_another_root_key() {
    let leader = Leader::without_a_map();
    let ours = leader.maps.starts_from().unwrap();
    leader.commit(&[Change::PutIssuer(ours.clone()), head_row(ANNA, PLANS, 9)]);
    let asked = vec![(ANNA, PLANS)];
    let heads = heads_of(&leader.sm, asked.clone()).await.unwrap();
    assert_eq!(heads, [(PLANS, HeadNumber::new(9))]);

    let theirs = Issuer {
        root: root_of(9).id(),
        ..ours
    };
    leader.commit(&[Change::PutIssuer(theirs)]);
    let heads = heads_of(&leader.sm, asked).await;
    assert!(matches!(heads, Err(MetaError::Unread(_))), "{heads:?}");
}
