//! The first start of a storage that came back, with a stop at every place where one can happen.

use std::time::Duration;

use azlin_registry::rows::DeviceState;
use azlin_registry::RegistryRead as _;
use openraft::CommittedLeaderId;
use openraft::LogId;

use super::super::start::tests::{Lost, NOW};
use super::*;
use crate::s3d::meta::db::MetaDb;
use crate::s3d::meta::registry::SqlRegistry;
use crate::s3d::meta::StateMachine;
use crate::s3d::raft::tests::test_net;
use crate::s3d::raft::RaftNode;

const ME: u64 = 1;

/// The folder of the first new server. It has an empty database, and the prepared one lies beside it.
struct Server {
    dir: tempfile::TempDir,
    lost: Lost,
    log: LogStore,
}

impl Server {
    fn new() -> Server {
        let dir = tempfile::tempdir().unwrap();
        let lost = Lost::new();
        lost.comes_back(&dir.path().join(FOLDER));
        drop(MetaDb::open(&dir.path().join("meta.db")).unwrap());
        let snapshots = dir.path().join("snapshots");
        std::fs::create_dir(&snapshots).unwrap();
        std::fs::write(snapshots.join("snap-1.db"), b"of the empty group").unwrap();
        std::fs::write(dir.path().join(RECOVER_FILE), b"").unwrap();
        let log = LogStore::open(&dir.path().join("raft.db")).unwrap();
        Server { dir, lost, log }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    async fn begins(&self) -> io::Result<Began> {
        begin(self.dir.path(), None, ME, &self.log).await
    }

    async fn term(&self) -> u64 {
        let vote = self.log.clone().read_vote().await.unwrap();
        vote.map_or(0, |vote| vote.leader_id.term)
    }

    /// The accounts are there, and the phone that was thrown out is out.
    fn is_back(&self) {
        let db = MetaDb::open(&self.path("meta.db")).unwrap();
        let rows = SqlRegistry::new(&db.conn);
        let state = |device| rows.device(device).unwrap().map(|row| row.state);
        assert_eq!(state(&self.lost.laptop), Some(DeviceState::Active));
        assert_eq!(state(&self.lost.phone), Some(DeviceState::Revoked));
        assert!(!self.path(FOLDER).join(READY).exists());
        assert!(!self.path(RECOVER_FILE).exists());
        assert!(!self.path("snapshots").exists());
    }
}

const WITH: Began = Began::With { number: NOW };

#[tokio::test]
async fn a_start_without_a_restore_changes_nothing() {
    let server = Server::new();
    std::fs::remove_dir_all(server.path(FOLDER)).unwrap();
    assert_eq!(server.begins().await.unwrap(), Began::AsBefore);
    assert_eq!(server.term().await, 0);
    assert!(server.path("snapshots").exists());
}

/// RED when the empty database stays, or when something of it is deleted: whoever ordered the restore by mistake has to find it again.
#[tokio::test]
async fn the_prepared_database_takes_the_place_of_the_empty_one() {
    let server = Server::new();
    assert_eq!(server.begins().await.unwrap(), WITH);
    server.is_back();
    assert_eq!(server.term().await, NOW);
    let old = server.path(&format!("before-restore-{NOW}"));
    for name in ["meta.db", "snapshots/snap-1.db", RECOVER_FILE] {
        assert!(old.join(name).exists(), "{name}");
    }
    // the next start is one like every other
    assert_eq!(server.begins().await.unwrap(), Began::AsBefore);
    server.is_back();
}

/// The power goes off after each of the steps. RED when the next start does not do the rest, or does something twice.
#[tokio::test]
async fn a_start_that_was_cut_off_goes_on() {
    type Step = fn(&Server);
    let moves_the_old: Step = |server| {
        let old = server.path(&format!("before-restore-{NOW}"));
        std::fs::create_dir(&old).unwrap();
        std::fs::rename(server.path("meta.db"), old.join("meta.db")).unwrap();
    };
    let puts_the_new: Step = |server| {
        let prepared = server.path(FOLDER).join(PREPARED);
        std::fs::rename(prepared, server.path("meta.db")).unwrap();
        // everything else was moved before it
        std::fs::remove_dir_all(server.path("snapshots")).unwrap();
        std::fs::remove_file(server.path(RECOVER_FILE)).unwrap();
    };
    for steps in [
        &[] as &[Step],
        &[moves_the_old],
        &[moves_the_old, puts_the_new],
    ] {
        let server = Server::new();
        votes_from(&server.log, ME, NOW).await.unwrap();
        for step in steps {
            step(&server);
        }
        assert_eq!(server.begins().await.unwrap(), WITH, "{}", steps.len());
        server.is_back();
        assert!(server.term().await >= NOW);
    }
}

/// RED when the store starts as an empty server although a restore was prepared: the first client would write into it.
#[tokio::test]
async fn a_prepared_restore_that_does_not_fit_stops_the_start() {
    type Spoil = fn(&Server);
    let cases: [(&str, Spoil); 4] = [
        ("the prepared database is damaged", |server| {
            let prepared = server.path(FOLDER).join(PREPARED);
            let mut bytes = std::fs::read(&prepared).unwrap();
            let last = bytes.last_mut().unwrap();
            *last ^= 1;
            std::fs::write(&prepared, bytes).unwrap();
        }),
        ("the note does not read", |server| {
            std::fs::write(server.path(FOLDER).join(READY), b"{}").unwrap();
        }),
        ("it was made for another server", |server| {
            let note = server.path(FOLDER).join(READY);
            let mut ready: Ready = serde_json::from_slice(&std::fs::read(&note).unwrap()).unwrap();
            ready.server = 2;
            std::fs::write(note, serde_json::to_vec(&ready).unwrap()).unwrap();
        }),
        ("there is no database at all", |server| {
            std::fs::remove_file(server.path(FOLDER).join(PREPARED)).unwrap();
            std::fs::remove_file(server.path("meta.db")).unwrap();
        }),
    ];
    for (what, spoil) in cases {
        let server = Server::new();
        spoil(&server);
        for _ in 0..2 {
            assert!(server.begins().await.is_err(), "{what}");
        }
        assert_eq!(server.term().await, 0, "{what}");
        assert!(server.path("snapshots").exists(), "{what}");
    }
}

/// The whole way with the real library of the log. RED when the server does not lead a group with itself, takes no entry, or gives an entry a place
/// that a device can know from before the fire.
#[tokio::test]
async fn the_server_leads_the_group_and_takes_entries() {
    let server = Server::new();
    server.begins().await.unwrap();
    let sm = StateMachine::open(&server.path("meta.db"), &server.path("snapshots")).unwrap();
    let config = RaftNode::config(true);
    let node = RaftNode::start(ME, config, test_net(), server.log.clone(), sm);
    let node = node.await.unwrap();
    let leads = async {
        while !node.is_leader().await {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    let soon = Duration::from_secs(60);
    tokio::time::timeout(soon, leads).await.expect("no leader");
    let metrics = node.handle().unwrap().metrics().borrow().clone();
    assert!(metrics.current_term > NOW);
    let last = metrics.last_applied.unwrap();
    assert!(last > LogId::new(CommittedLeaderId::new(NOW, ME), 1 << 32));
    let voters = metrics.membership_config.voter_ids();
    assert_eq!(voters.collect::<Vec<u64>>(), [ME]);
    let db = MetaDb::open_reader(&server.path("meta.db")).unwrap();
    let rows = SqlRegistry::new(&db.conn);
    let laptop = rows.device(&server.lost.laptop).unwrap();
    assert_eq!(laptop.map(|row| row.state), Some(DeviceState::Active));
}
