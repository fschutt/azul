//! The leader of a group of two servers: who gets a copy of the keys, and what happens when the second server is away, shows a key that is not
//! its own, or is taken out.

use std::collections::BTreeMap;

use azlin_proto::keys::Seed;
use azlin_proto::placement::map::ServerState;
use azlin_regbase::{KeyEpoch, VoterId};
use azlin_registry::keys::{KeyCmd, SealLabel};
use azlin_registry::rows::{KeyEpochRow, KeyKind, RevokeReason, VoterSet};
use azlin_registry::Change;

use super::super::bed::{at, Bed, GROUP, T0};
use super::*;

/// What each other server says when it is asked for its box key. One that is not in the list is away.
struct Says(BTreeMap<ServerId, String>);

impl Voters for Says {
    async fn box_key(&self, server: ServerId) -> Result<String, String> {
        self.0.get(&server).cloned().ok_or("away".to_string())
    }
}

/// The leader asks the others, which say `says`, and does what the plan says. Gives the reasons of everything that did not go.
async fn led(bed: &mut Bed, says: &[(ServerId, &Seed)]) -> Vec<String> {
    let says = says.iter();
    let says = says.map(|(id, seed)| (*id, seed.box_key().public_b64()));
    let mut failed = the_others(&Says(says.collect()), &bed.keys).await;
    failed.extend(bed.lead(at(60)).await);
    failed
}

const ALL_WENT: Vec<String> = Vec::new();

/// Whether `seed` opens a copy of `row` that is sealed to server `id`.
fn opens(row: &KeyEpochRow, id: u64, seed: &Seed) -> bool {
    let voter = VoterId::new(id);
    let label = SealLabel {
        group: GROUP,
        kind: row.kind,
        epoch: row.epoch,
        voter,
    };
    let mut copies = row.sealed.iter().filter(|(to, _)| *to == voter);
    copies.any(|(_, blob)| {
        let opened = seed
            .box_key()
            .open_strong(&label.to_bytes(), blob.as_bytes());
        opened.is_ok()
    })
}

fn revoke_the_first() -> KeyCmd {
    KeyCmd::Revoke {
        kind: KeyKind::Credential,
        epoch: KeyEpoch::new(1),
        reason: RevokeReason::Lockdown,
    }
}

/// A group of two servers whose map names the first identity key.
async fn two_servers() -> (Bed, Seed) {
    let (mut bed, second) = (Bed::new(), Seed::generate());
    bed.let_in(2, &second);
    bed.name_the_identity().await;
    (bed, second)
}

#[tokio::test]
async fn the_first_keys_are_made_and_every_voter_gets_its_copy() {
    let (mut bed, second) = two_servers().await;
    assert_eq!(led(&mut bed, &[(2, &second)]).await, ALL_WENT);
    bed.keys.open().await.unwrap();
    let rows = bed.key_rows();
    let kinds: Vec<KeyKind> = rows.iter().map(|row| row.kind).collect();
    assert!(kinds.contains(&KeyKind::Identity) && kinds.contains(&KeyKind::Credential));
    for row in &rows {
        assert!(opens(row, 1, &bed.seed) && opens(row, 2, &second));
        assert!(!opens(row, 2, &Seed::generate()));
    }
    // the next look asks nobody and finds everything done
    assert_eq!(led(&mut bed, &[]).await, ALL_WENT);
    assert_eq!(bed.key_rows(), rows);
}

/// The answer of server 2, or the row of a database from which somebody reads it, has the key of a stranger. The map has the hash of
/// server 2's own.
#[tokio::test]
async fn another_key_in_the_place_of_a_servers_own_gets_nothing() {
    let (mut bed, second) = two_servers().await;
    let stranger = Seed::generate();
    let failed = led(&mut bed, &[(2, &stranger)]).await;
    assert_eq!(
        failed[0],
        "the box key of server 2: the map names another key for this server"
    );
    assert_eq!(bed.key_rows(), Vec::new());
    // a restart brings the stranger's key back from no file, and the right one is taken
    bed.restart();
    assert_eq!(led(&mut bed, &[(2, &second)]).await, ALL_WENT);
    for row in &bed.key_rows() {
        assert!(opens(row, 2, &second) && !opens(row, 2, &stranger));
    }
}

/// Server 2 showed its key once. Then server 1 starts again, server 2 is away, and the credential key is revoked.
#[tokio::test]
async fn a_new_key_is_sealed_to_a_voter_that_is_away() {
    let (mut bed, second) = two_servers().await;
    led(&mut bed, &[(2, &second)]).await;
    bed.apply(&revoke_the_first(), at(60));
    bed.restart();
    assert_eq!(led(&mut bed, &[]).await, ALL_WENT);
    let rows = bed.key_rows();
    let new = rows.iter().max_by_key(|row| row.epoch).unwrap();
    assert!(opens(new, 2, &second));
}

/// A server that comes later gets a copy of the keys that are there already.
#[tokio::test]
async fn a_server_that_was_let_in_later_gets_the_keys_that_are_there() {
    let mut bed = Bed::founded().await;
    let second = Seed::generate();
    bed.let_in(2, &second);
    let away = led(&mut bed, &[]).await;
    assert_eq!(away[0], "the box key of server 2: away");
    bed.keys.open().await.unwrap();
    assert_eq!(led(&mut bed, &[(2, &second)]).await, ALL_WENT);
    for row in &bed.key_rows() {
        assert!(opens(row, 2, &second));
    }
}

/// The database is set back to when server 2 still voted: its list of voters has server 2, and the newest map says that it is gone.
#[tokio::test]
async fn a_server_that_was_removed_gets_no_new_copy() {
    let (mut bed, second) = two_servers().await;
    led(&mut bed, &[(2, &second)]).await;
    bed.map = bed.map.successor(T0);
    bed.map.servers[1].state = ServerState::Removed;
    bed.sign_map();
    let list = |voters: &[u64]| {
        let voters = voters.iter().map(|id| VoterId::new(*id));
        Change::PutVoters(VoterSet::new(voters.collect()).unwrap())
    };
    bed.commit(&[list(&[1, 2])]);
    let before = bed.key_rows();
    bed.apply(&revoke_the_first(), at(60));
    let failed = led(&mut bed, &[(2, &second)]).await;
    assert_ne!(failed, ALL_WENT);
    assert_eq!(bed.key_rows().len(), before.len());
    // the leader has taken the voters of the newest map again
    bed.commit(&[list(&[1])]);
    assert_eq!(led(&mut bed, &[(2, &second)]).await, ALL_WENT);
    let rows = bed.key_rows();
    let new = rows.iter().max_by_key(|row| row.epoch).unwrap();
    assert_eq!(new.epoch, KeyEpoch::new(2));
    assert!(opens(new, 1, &bed.seed) && !opens(new, 2, &second));
}

/// The three files of the group's keys lie in the home of the node's state, so a move of the home takes them along.
#[tokio::test]
async fn k1_2_the_group_keys_write_only_registry_files_in_the_state_home() {
    use super::super::bed::server_of;
    use super::super::{identity, others, pins};
    let home = tempfile::tempdir().unwrap();
    let (bed, second) = (Bed::new(), Seed::generate());
    let folders = [home.path().to_path_buf()];
    let before = pins::Before::New;
    let kept = pins::Pins::open(&folders, bed.seed.clone(), 1, before);
    let current = bed.maps.current().unwrap();
    let mark = current.memory.mark().unwrap();
    kept.seen_map(&current.map, mark).unwrap();
    let waits = identity::Waiting::open(home.path(), &bed.seed.box_key(), 1);
    waits.public().unwrap();
    let mut map = bed.map.clone();
    map.servers.push(server_of(2, &second));
    let key = second.box_key().public_b64();
    let keys = others::Others::open(home.path());
    keys.keep(&map, &map.servers[1], &key).unwrap();
    for name in [pins::FILE, identity::FILE, others::FILE] {
        assert!(home.path().join(name).exists(), "{name} was not written");
    }
    let left = crate::s3d::state::unregistered_files(home.path());
    assert!(
        left.is_empty(),
        "files the registry does not carry: {left:?}"
    );
}
