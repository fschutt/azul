//! Where a person pays, on a device that has only the list of the seeds and on one that has a map.

use azlin_cluster_map::{
    fixture,
    keys::MapKey,
    map::{ClusterMap, Rule, SignUp},
    open::{Anchors, Refused, SignedMap, SignedSeeds},
    pay_at::PayAt,
};
use azlin_known::Read;

use super::{Chart, Seller};

fn signs() -> MapKey {
    fixture::map_key(0)
}

fn signed(map: &ClusterMap) -> Vec<u8> {
    let row = signs().sign(map).unwrap();
    let signed = SignedMap::of(&row, &fixture::vouched(&signs(), 1));
    signed.to_bytes().unwrap()
}

fn seeds_of(map: &ClusterMap) -> Vec<u8> {
    seeds_by(&signs(), map)
}

fn seeds_by(key: &MapKey, map: &ClusterMap) -> Vec<u8> {
    let row = key.sign(map).unwrap();
    let list = SignedSeeds::of(&row, map, &fixture::vouched(key, 1));
    list.to_bytes().unwrap()
}

/// Anna opens an account. She pays before the storage knows her, so her device has no map, and the list of the seeds says where. Later the operator
/// takes no money any more. Her map says so, and the old list on her disk does not bring the site back.
#[test]
fn a_stranger_goes_by_the_list_and_everybody_else_by_the_map() {
    let anchors = Anchors {
        root: fixture::root().id(),
        cluster: None,
    };
    let (chart, _) = Chart::from_kept(anchors, Read::NotThere).unwrap();
    assert_eq!(chart.seller(), None);

    let mut first = fixture::grid(1, 1, 1, Rule::ONE_SERVER, fixture::even);
    first.sign_up = SignUp::Paid;
    first.pay_at = fixture::pay_at();
    let list = chart.seeds_opener()(&seeds_of(&first)).unwrap();
    chart.meets(&list);
    let sells = Seller {
        issuer: fixture::issuer(),
        sign_up: SignUp::Paid,
        pay_at: fixture::pay_at(),
    };
    assert_eq!(chart.seller(), Some(sells.clone()));

    let mut next = first.successor(first.created_at + 1);
    next.sign_up = SignUp::Invited;
    next.pay_at = PayAt::Nobody;
    let opened = chart.opener()(&signed(&next)).unwrap();
    chart.take(&opened);
    let sells_nothing = Seller {
        sign_up: SignUp::Invited,
        pay_at: PayAt::Nobody,
        ..sells
    };
    assert_eq!(chart.seller(), Some(sells_nothing.clone()));
    chart.meets(&list);
    assert_eq!(chart.seller(), Some(sells_nothing));
}

/// The operator has replaced a map key that was stolen, and Anna's new device has accepted a list by the next one. The thief makes a map and a list with
/// higher numbers. The device has seen no map yet, and still takes neither.
#[test]
fn the_first_map_is_not_by_a_key_that_was_replaced() {
    let anchors = Anchors {
        root: fixture::root().id(),
        cluster: None,
    };
    let (chart, _) = Chart::from_kept(anchors, Read::NotThere).unwrap();
    let first = fixture::grid(1, 1, 1, Rule::ONE_SERVER, fixture::even);
    let list = chart.seeds_opener()(&seeds_by(&fixture::map_key(1), &first)).unwrap();
    chart.meets(&list);

    let next = first.successor(first.created_at + 1);
    let replaced = Refused::ReplacedKey {
        seen: 1,
        offered: 0,
    };
    assert_eq!(chart.opener()(&signed(&next)).unwrap_err(), replaced);
    assert_eq!(
        chart.seeds_opener()(&seeds_of(&next)).unwrap_err(),
        replaced
    );
}
