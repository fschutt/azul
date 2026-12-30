//! The numbers of the group's keys are on the disk before an entry or a snapshot that raises them counts.

use azlin_proto::keys::Seed;
use azlin_regbase::KeyEpoch;
use azlin_registry::keys::{KeyOutcome, Pinned};
use azlin_registry::rows::KeyKind;

use super::*;
use crate::s3d::keyholder::pins::FILE;
use crate::s3d::keyholder::{Before, Step};
use crate::s3d::meta::registry::issue::Leads;
use crate::s3d::meta::registry::leader_tests::Leader;

/// The highest number that `pins` remember of the credential key.
fn credential_key_of(pins: &Pins) -> KeyEpoch {
    match pins.now() {
        Pinned::Known(pins) => pins.pin(KeyKind::Credential).given_out(),
        Pinned::Missing => panic!("this server has no numbers"),
    }
}

/// The disk of the file is broken. After a power cut the server would have the new key and not know that its number was given out.
#[tokio::test]
async fn an_entry_that_gives_out_a_key_does_not_count_while_its_number_is_on_no_disk() {
    let mut leader = Leader::new().await;
    leader.name_a_new_identity().await;
    let cmd = leader.keys.step(Step::Identity, leader.now()).await;
    let cmd = cmd.unwrap();
    // a folder stands where the file belongs, so nobody can replace it, whoever runs this test
    let place = leader.dir.path().join(FILE);
    std::fs::remove_file(&place).unwrap();
    std::fs::create_dir(&place).unwrap();
    std::fs::write(place.join("in the way"), b"").unwrap();
    leader.log_key(cmd.clone()).await.unwrap_err();
    assert!(leader.key_rows().active(KeyKind::Identity).is_none());
    std::fs::remove_file(place.join("in the way")).unwrap();
    std::fs::remove_dir(&place).unwrap();
    assert_eq!(leader.log_key(cmd).await.unwrap(), KeyOutcome::Done);
    assert!(leader.key_rows().active(KeyKind::Identity).is_some());
}

/// A second server was away while the group got its keys, and catches up with a snapshot.
#[tokio::test]
async fn a_snapshot_raises_the_numbers_before_it_takes_the_place_of_meta_db() {
    let mut leader = Leader::founded().await;
    let snap = leader.sm.build_snapshot().await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let pins = Pins::open(
        &[dir.path().to_path_buf()],
        Seed::generate(),
        1,
        Before::New,
    );
    let current = leader.maps.current().unwrap();
    let mark = current.memory.mark().unwrap();
    pins.seen_map(&current.map, mark).unwrap();
    assert_eq!(credential_key_of(&pins), KeyEpoch::new(0));
    let pins = Arc::new(pins);
    let late = StateMachine::open(&dir.path().join("meta.db"), &dir.path().join("snaps"));
    let mut late = late.unwrap().with_pins(pins.clone());
    let mut incoming = late.begin_receiving_snapshot().await.unwrap();
    let mut from = snap.snapshot;
    tokio::io::copy(&mut from, &mut incoming).await.unwrap();
    let ended = tokio::io::AsyncWriteExt::shutdown(&mut incoming).await;
    ended.unwrap();
    late.install_snapshot(&snap.meta, incoming).await.unwrap();
    assert_eq!(credential_key_of(&pins), KeyEpoch::new(1));
}
