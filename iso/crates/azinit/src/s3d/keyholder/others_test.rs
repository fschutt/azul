//! The box keys of the other voters: what is kept, and what a damaged file does.

use azlin_proto::keys::Seed;
use azlin_proto::placement::fixture::{dc, first};
use azlin_proto::placement::map::{Rule, ServerState};

use super::super::bed::{server_of, T0};
use super::*;

/// A map of the servers 1 to 3, each with the hash of the key that it makes from its seed.
fn three() -> (ClusterMap, [Seed; 3]) {
    let seeds = [Seed::generate(), Seed::generate(), Seed::generate()];
    let mut map = first("eu1", Rule::ONE_SERVER, T0);
    map.dcs.push(dc(1));
    map.servers = (1..)
        .zip(&seeds)
        .map(|(id, seed)| server_of(id, seed))
        .collect();
    map.seeds = vec![1];
    (map, seeds)
}

fn key(seed: &Seed) -> String {
    seed.box_key().public_b64()
}

#[test]
fn a_key_is_there_after_a_restart_and_goes_when_its_server_is_removed() {
    let home = tempfile::tempdir().unwrap();
    let (mut map, seeds) = three();
    let others = Others::open(home.path());
    for server in [1, 2] {
        let (named, seed) = (&map.servers[server], &seeds[server]);
        others.keep(&map, named, &key(seed)).unwrap();
    }
    let again = Others::open(home.path());
    assert_eq!(again.of(&map.servers[1]), Some(key(&seeds[1])));
    assert_eq!(again.of(&map.servers[2]), Some(key(&seeds[2])));
    // server 2 is out, and server 3 was set up anew: the map has the hash of another key
    map.servers[1].state = ServerState::Removed;
    let new = Seed::generate();
    map.servers[2] = server_of(3, &new);
    assert_eq!(again.of(&map.servers[1]), None);
    assert_eq!(again.of(&map.servers[2]), None);
    again.keep(&map, &map.servers[2], &key(&new)).unwrap();
    let file = std::fs::read_to_string(home.path().join(FILE)).unwrap();
    assert_eq!(file, format!("3 {}\n", key(&new)));
}

/// The key that was there stays when another one is shown.
#[test]
fn a_wrong_key_takes_no_place() {
    let home = tempfile::tempdir().unwrap();
    let (map, seeds) = three();
    let (others, second) = (Others::open(home.path()), &map.servers[1]);
    others.keep(&map, second, &key(&seeds[1])).unwrap();
    let wrong = others.keep(&map, second, &key(&seeds[2]));
    assert!(matches!(wrong, Err(NotItsKey::Map(NoSeal::OtherKey))));
    let long = format!("s3:{}", "A".repeat(TEXT_MAX));
    let wrong = others.keep(&map, second, &long);
    assert!(matches!(wrong, Err(NotItsKey::Form(_))));
    assert_eq!(others.of(second), Some(key(&seeds[1])));
}

#[test]
fn a_damaged_file_counts_as_empty() {
    let home = tempfile::tempdir().unwrap();
    let (map, seeds) = three();
    for text in ["2", "two s3:AAAA", "\u{0}"] {
        std::fs::write(home.path().join(FILE), text).unwrap();
        assert_eq!(Others::open(home.path()).of(&map.servers[1]), None);
    }
    let others = Others::open(home.path());
    others.keep(&map, &map.servers[1], &key(&seeds[1])).unwrap();
    let again = Others::open(home.path());
    assert_eq!(again.of(&map.servers[1]), Some(key(&seeds[1])));
}
