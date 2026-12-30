//! Who gets a copy of a key of the group: the servers that the newest signed map names as voters, by the box key that it names, whatever a
//! database says.

use azlin_keys::OsEntropy;
use azlin_proto::placement::fixture::{dc, first, map_key, root, vouched};
use azlin_proto::placement::map::{Rule, ServerState};
use azlin_regbase::{KeyEpoch, MetaGroupId};
use azlin_registry::rows::KeyKind;

use super::super::bed::{server_of, T0};
use super::*;
use crate::s3d::BuildKind;

/// Two servers with their seeds, and a folder for the holder that is asked.
struct Two {
    seeds: [Seed; 2],
    home: tempfile::TempDir,
}

impl Two {
    fn new() -> Two {
        Two {
            seeds: [Seed::generate(), Seed::generate()],
            home: tempfile::tempdir().unwrap(),
        }
    }

    /// The first map. Each server is in it with the hash of the box key that it makes from its seed.
    fn founding(&self) -> ClusterMap {
        let mut map = first("eu1", Rule::ONE_SERVER, T0);
        map.dcs.push(dc(1));
        let [one, two] = &self.seeds;
        map.servers.extend([server_of(1, one), server_of(2, two)]);
        map.seeds = vec![1];
        map
    }

    /// Server 1, which has seen `maps` one after the other.
    fn holder(&self, maps: &[ClusterMap]) -> Holder {
        let others = Others::open(self.home.path());
        Holder::new(&self.seeds[0], 1, others, maps_of(maps))
    }

    fn box_key(&self, server: usize) -> String {
        self.seeds[server - 1].box_key().public_b64()
    }
}

/// The maps of a node that has taken `all`, one after the other.
fn maps_of(all: &[ClusterMap]) -> Arc<MapState> {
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

/// Whether `holder` seals a key for server `voter`.
fn seals(holder: &Holder, voter: u64) -> Result<(), HolderError> {
    let key = DocumentKey::generate(&mut OsEntropy).unwrap();
    let sealed = holder.seal_to(&label(1, voter), &key, &mut OsEntropy);
    sealed.map(drop)
}

#[test]
fn a_copy_opens_on_the_server_it_is_for_and_as_what_it_is() {
    let two = Two::new();
    let map = two.founding();
    let holder = two.holder(std::slice::from_ref(&map));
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
    // a copy for server 2 opens there and nowhere else
    holder.showed(2, &two.box_key(2)).unwrap();
    let copy = holder.seal_to(&label(5, 2), &key, &mut OsEntropy).unwrap();
    let home = tempfile::tempdir().unwrap();
    let on_two = |seed: &Seed| {
        let others = Others::open(home.path());
        let second = Holder::new(seed, 2, others, maps_of(std::slice::from_ref(&map)));
        second.open_own(&label(5, 2), &copy)
    };
    assert_eq!(on_two(&two.seeds[1]).unwrap().public(), key.public());
    assert_eq!(on_two(&two.seeds[0]).unwrap_err(), HolderError::Broken);
}

/// Server 1 seals to both by the first map. The second map takes one of them out, or lets only the other one vote.
#[test]
fn a_server_that_the_newest_map_does_not_name_as_a_voter_gets_no_copy() {
    let two = Two::new();
    let old = two.founding();
    let by = |maps: &[ClusterMap]| {
        let holder = two.holder(maps);
        // it had shown its key while it was a voter, so the key is in the file
        [seals(&holder, 1), seals(&holder, 2)]
    };
    two.holder(std::slice::from_ref(&old))
        .showed(2, &two.box_key(2))
        .unwrap();
    assert_eq!(by(std::slice::from_ref(&old)), [Ok(()), Ok(())]);
    for (gone, stays) in [(0, 2), (1, 1)] {
        let mut removed = old.successor(T0);
        removed.servers[gone].state = ServerState::Removed;
        removed.seeds = vec![stays];
        let mut other_voter = old.successor(T0);
        other_voter.meta_eligible = vec![stays];
        let mut said = [Ok(()), Ok(())];
        said[gone] = Err(HolderError::UnknownVoter);
        for next in [removed, other_voter] {
            assert_eq!(by(&[old.clone(), next]), said);
        }
    }
}

/// The name of server 2 with the key of another machine: in the answer to the leader's question, or in the row of a database.
#[test]
fn only_the_key_that_the_map_names_is_a_servers_own() {
    let two = Two::new();
    let holder = two.holder(&[two.founding()]);
    let stranger = Seed::generate().box_key().public_b64();
    assert_eq!(holder.to_ask(&[1, 2, 3].map(VoterId::new)), [2]);
    for key in [&stranger, &two.box_key(1)] {
        let refused = holder.showed(2, key);
        let refused = refused.unwrap_err().to_string();
        assert_eq!(refused, "the map names another key for this server");
    }
    assert!(holder.showed(2, "c29tZSB0ZXh0").is_err());
    assert!(holder.showed(3, &stranger).is_err(), "no such server");
    assert_eq!(seals(&holder, 2), Err(HolderError::Unavailable));
    holder.showed(2, &two.box_key(2)).unwrap();
    assert_eq!(seals(&holder, 2), Ok(()));
    assert!(holder.to_ask(&[1, 2].map(VoterId::new)).is_empty());
}

/// The operator let in another machine as server 1. This one seals no key of the group for itself.
#[test]
fn a_server_with_another_key_than_the_map_names_seals_nothing_for_itself() {
    let two = Two::new();
    let mut map = two.founding();
    map.servers[0] = server_of(1, &Seed::generate());
    let holder = two.holder(&[map]);
    assert_eq!(seals(&holder, 1), Err(HolderError::UnknownVoter));
}

/// Two maps with the number 2 are there, and by one of them server 2 may be out.
#[test]
fn while_two_maps_have_one_number_only_the_server_itself_gets_a_copy() {
    let two = Two::new();
    let maps = maps_of(&[two.founding()]);
    let others = Others::open(two.home.path());
    let holder = Holder::new(&two.seeds[0], 1, others, maps.clone());
    holder.showed(2, &two.box_key(2)).unwrap();
    assert_eq!(seals(&holder, 2), Ok(()));
    let key = map_key(0);
    let mut second = two.founding();
    second.operator = "Somebody else".into();
    maps.judge(&[vouched(&key, T0)], &[key.sign(&second).unwrap()], T0);
    assert!(maps.dispute().is_some());
    assert_eq!(seals(&holder, 2), Err(HolderError::Unavailable));
    assert_eq!(seals(&holder, 1), Ok(()));
}

#[test]
fn without_a_map_nobody_gets_a_copy() {
    let two = Two::new();
    let holder = two.holder(&[]);
    assert_eq!(seals(&holder, 1), Err(HolderError::Unavailable));
    assert!(holder.to_ask(&[1, 2].map(VoterId::new)).is_empty());
    assert!(holder.showed(2, &two.box_key(2)).is_err());
}
