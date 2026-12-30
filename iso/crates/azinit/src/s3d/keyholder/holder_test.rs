//! Who gets a copy of a key of the group: the servers that the newest signed map names as voters, whatever a database says.

use azlin_keys::OsEntropy;
use azlin_proto::placement::fixture::{dc, first, map_key, root, server, vouched};
use azlin_proto::placement::map::{Rule, ServerState};
use azlin_proto::placement::ClusterMap;
use azlin_regbase::{KeyEpoch, MetaGroupId};
use azlin_registry::rows::KeyKind;

use super::*;
use crate::s3d::BuildKind;

const T0: i64 = 1_760_000_000;

fn founding() -> ClusterMap {
    let mut map = first("eu1", Rule::ONE_SERVER, T0);
    map.dcs.push(dc(1));
    map.servers.extend((1..=2).map(|id| server(id, 1)));
    map.seeds = vec![1];
    map
}

/// The maps of a node that has taken `all`, one after the other.
fn maps(all: &[ClusterMap]) -> Arc<MapState> {
    let state = MapState::load("eu1", Some(root().id()), BuildKind::Release, None);
    let key = map_key(0);
    for map in all {
        let took = state.judge(&[vouched(&key, T0)], &[key.sign(map).unwrap()], T0);
        assert_eq!(took.took, Some(map.epoch), "{took:?}");
    }
    Arc::new(state)
}

fn label(epoch: u32, voter: u64) -> SealLabel {
    SealLabel {
        group: MetaGroupId::FIRST,
        kind: KeyKind::Credential,
        epoch: KeyEpoch::new(epoch),
        voter: VoterId::new(voter),
    }
}

#[test]
fn a_copy_opens_on_the_server_it_is_for_and_as_what_it_is() {
    let seed = Seed::generate();
    let maps = maps(&[founding()]);
    let holder = Holder::new(&seed, 1, maps.clone());
    let key = DocumentKey::generate(&mut OsEntropy).unwrap();
    let copy = holder.seal_to(&label(5, 1), &key, &mut OsEntropy).unwrap();
    let opened = holder.open_own(&label(5, 1), &copy).unwrap();
    assert_eq!(opened.public(), key.public());
    assert_eq!(
        holder.open_own(&label(6, 1), &copy).unwrap_err(),
        HolderError::Broken,
        "key 5 shown as key 6"
    );
    assert_eq!(
        holder.open_own(&label(5, 2), &copy).unwrap_err(),
        HolderError::NotForMe
    );
    let thief = Holder::new(&Seed::generate(), 1, maps);
    assert_eq!(
        thief.open_own(&label(5, 1), &copy).unwrap_err(),
        HolderError::Broken,
        "another seed"
    );
}

/// Server 1 seals to itself by the first map. The second map takes it out, or leaves it in and lets only server 2 vote.
#[test]
fn a_server_that_the_newest_map_does_not_name_as_a_voter_gets_no_copy() {
    let seed = Seed::generate();
    let key = DocumentKey::generate(&mut OsEntropy).unwrap();
    let old = founding();
    let seals = |maps| {
        let holder = Holder::new(&seed, 1, maps);
        let sealed = holder.seal_to(&label(1, 1), &key, &mut OsEntropy);
        sealed.map(drop)
    };
    assert_eq!(seals(maps(&[old.clone()])), Ok(()));
    let mut removed = old.successor(T0);
    removed.servers[0].state = ServerState::Removed;
    removed.seeds = vec![2];
    let mut other_voter = old.successor(T0);
    other_voter.meta_eligible = vec![2];
    for next in [removed, other_voter] {
        let refused = seals(maps(&[old.clone(), next]));
        assert_eq!(refused, Err(HolderError::UnknownVoter));
    }
}

#[test]
fn without_a_map_nobody_gets_a_copy() {
    let key = DocumentKey::generate(&mut OsEntropy).unwrap();
    let holder = Holder::new(&Seed::generate(), 1, maps(&[]));
    let sealed = holder.seal_to(&label(1, 1), &key, &mut OsEntropy);
    assert_eq!(sealed.unwrap_err(), HolderError::Unavailable);
}
