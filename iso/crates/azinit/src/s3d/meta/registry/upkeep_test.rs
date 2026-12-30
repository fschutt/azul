//! The leader of a cluster of one server: its state machine, its folder, the signed map and the keys of the group.

use std::sync::atomic::{AtomicU64, Ordering};

use azlin_proto::keys::Seed;
use azlin_proto::placement::fixture::{dc, first, map_key, root, server, vouched};
use azlin_proto::placement::map::{GroupKey, Rule};
use azlin_proto::placement::sign::PublicKeys;
use azlin_proto::placement::{ClusterMap, ServerId};
use azlin_proto::raft::RaftResponse;
use azlin_regbase::{
    AnchorSet, AnchorsFrom, KeyEpoch, KeyWindow, LeaderTime, SignerId, SignerPublic, VoterId,
};
use azlin_registry::keys::KeyRows;
use azlin_registry::rows::{DeviceState, KeyKind, KeyState, VoterSet};
use azlin_registry::testkit::Fixture;
use azlin_registry::{Change, RegistryStore};
use azlin_seams::RestoreEpoch;
use openraft::storage::RaftStateMachine;
use openraft::{CommittedLeaderId, EntryPayload, LogId};
use tempfile::TempDir;

use super::super::issue::{NoSigner, Signs};
use super::super::look::look;
use super::super::SqlRegistry;
use super::*;
use crate::s3d::keyholder::{Before, Pins};
use crate::s3d::map::MapState;
use crate::s3d::meta::StateMachine;
use crate::s3d::BuildKind;

const T0: u64 = 1_800_000_000;
const DAY: u64 = 24 * 60 * 60;
const ME: ServerId = 1;
const GROUP: MetaGroupId = MetaGroupId::FIRST;

struct Leader {
    dir: TempDir,
    sm: StateMachine,
    maps: Arc<MapState>,
    map: ClusterMap,
    keys: Keys,
    /// The number of the last entry of the log.
    log: AtomicU64,
    now: AtomicU64,
}

impl Leads for Leader {
    fn signs(&self) -> &dyn Signs {
        &NoSigner
    }

    fn now(&self) -> LeaderTime {
        LeaderTime::from_secs(self.now.load(Ordering::SeqCst))
    }

    fn restores(&self) -> RestoreEpoch {
        RestoreEpoch::ZERO
    }

    async fn look<T: Send + 'static>(
        &self,
        rows: impl FnOnce(&dyn RegistryRead) -> Result<T, StoreError> + Send + 'static,
    ) -> Result<T, NodeError> {
        let read = look(&self.sm, rows).await;
        read.map_err(|why| NodeError::Internal(why.to_string()))
    }

    async fn log(&self, order: &Command) -> Result<Answer, NodeError> {
        let mut entry = order::request(order);
        entry.stamp(i64::try_from(self.now.load(Ordering::SeqCst)).unwrap());
        let index = self.log.fetch_add(1, Ordering::SeqCst) + 1;
        let entry = openraft::Entry {
            log_id: LogId::new(CommittedLeaderId::new(1, u64::from(ME)), index),
            payload: EntryPayload::Normal(entry),
        };
        let mut said: Vec<RaftResponse> = self
            .sm
            .clone()
            .apply([entry])
            .await
            .map_err(|why| NodeError::Internal(why.to_string()))?;
        order::answer(said.pop().unwrap()).map_err(NodeError::from)
    }
}

impl Leader {
    /// The operator has signed the first map. It names no identity key.
    fn new() -> Leader {
        let dir = tempfile::tempdir().unwrap();
        let sm = StateMachine::open(&dir.path().join("meta.db"), &dir.path().join("snaps"));
        let seed = Seed::generate();
        let maps = MapState::load("eu1", Some(root().id()), BuildKind::Release, None);
        let maps = Arc::new(maps);
        let folders = [dir.path().to_path_buf()];
        let pins = Arc::new(Pins::open(&folders, seed.clone(), ME, Before::New));
        let sm = sm.unwrap().with_pins(pins.clone());
        let keys = Keys::new(&seed, ME, dir.path(), pins, maps.clone(), sm.clone());
        let mut map = first("eu1", Rule::ONE_SERVER, i64::try_from(T0).unwrap());
        map.dcs.push(dc(1));
        map.servers.push(server(ME, 1));
        map.seeds = vec![ME];
        let mut leader = Leader {
            dir,
            sm,
            maps,
            map,
            keys,
            log: AtomicU64::new(0),
            now: AtomicU64::new(T0),
        };
        leader.sign_map();
        leader
    }

    /// The operator signs the map as it stands. The server takes it, and so does the registry.
    fn sign_map(&mut self) {
        let (key, at) = (map_key(0), i64::try_from(T0).unwrap());
        let row = key.sign(&self.map).unwrap();
        let report = self.maps.judge(&[vouched(&key, at)], &[row], at);
        assert_eq!(report.took, Some(self.map.epoch), "{report:?}");
        let mark = self.maps.current().unwrap().memory.mark().unwrap();
        let identity = self.map.groups.iter().map(|named| {
            let public = [&3u16.to_be_bytes()[..], &named.key.to_bytes()].concat();
            let window = KeyWindow {
                public: SignerPublic::from_bytes(&public).unwrap(),
                not_before: LeaderTime::from_secs(T0),
                not_after: None,
                revoked_from: None,
            };
            (GROUP, window)
        });
        self.commit(&[
            Change::PutAnchors(AnchorSet {
                identity: identity.collect(),
                from: AnchorsFrom::Map(mark),
                ..AnchorSet::empty()
            }),
            Change::PutVoters(VoterSet::new(vec![VoterId::new(u64::from(ME))]).unwrap()),
        ]);
    }

    /// The operator asks this server for a new identity key and signs a map that names it.
    async fn name_a_new_identity(&mut self) {
        let made = self.keys.identity_to_name().await.unwrap();
        self.map = self.map.successor(i64::try_from(T0).unwrap());
        self.map.groups = vec![GroupKey {
            group: GROUP.get(),
            key: PublicKeys::from_bytes(made.keys()).unwrap(),
            from: i64::try_from(T0).unwrap(),
            until: None,
        }];
        self.sign_map();
    }

    fn commit(&self, changes: &[Change]) {
        SqlRegistry::new(&self.sm.lock().conn)
            .commit(changes)
            .unwrap();
    }

    fn days_later(&self, days: u64) {
        self.now.store(T0 + days * DAY, Ordering::SeqCst);
    }

    fn entries(&self) -> u64 {
        self.log.load(Ordering::SeqCst)
    }

    async fn open(&self) -> SignerId {
        self.keys.open().await.unwrap()
    }

    fn state_of(&self, epoch: u32) -> KeyState {
        let db = self.sm.lock();
        let rows = KeyRows::read(&SqlRegistry::new(&db.conn), GROUP).unwrap();
        let row = rows
            .of_kind(KeyKind::Credential)
            .find(|row| row.epoch == KeyEpoch::new(epoch));
        row.unwrap().state
    }
}

const QUIET: Report = Report {
    needs: Vec::new(),
    faults: Vec::new(),
};

#[tokio::test]
async fn a_new_group_can_sign_after_one_look_and_then_logs_no_more() {
    let mut leader = Leader::new();
    let report = look_after_keys(&leader, &leader.keys).await;
    assert_eq!(report.needs, [OperatorNeed::FirstIdentity]);
    assert_eq!(leader.entries(), 0, "nobody has named a key yet");
    leader.name_a_new_identity().await;
    assert_eq!(look_after_keys(&leader, &leader.keys).await, QUIET);
    leader.open().await;
    let entries = leader.entries();
    assert_eq!(look_after_keys(&leader, &leader.keys).await, QUIET);
    assert_eq!(leader.entries(), entries);
}

#[tokio::test]
async fn the_next_key_waits_until_the_day_of_the_old_one_is_over() {
    let mut leader = Leader::new();
    leader.name_a_new_identity().await;
    look_after_keys(&leader, &leader.keys).await;
    let old = leader.open().await;
    leader.days_later(24);
    assert_eq!(look_after_keys(&leader, &leader.keys).await, QUIET);
    assert_eq!(leader.state_of(2), KeyState::Probed);
    assert_eq!(leader.open().await, old, "the new one waits");
    leader.days_later(30);
    assert_eq!(look_after_keys(&leader, &leader.keys).await, QUIET);
    assert_ne!(leader.open().await, old);
    // a credential of the old key may still be shown for half a day
    assert_eq!(leader.state_of(1), KeyState::Previous);
    leader.days_later(31);
    assert_eq!(look_after_keys(&leader, &leader.keys).await, QUIET);
    assert_eq!(leader.state_of(1), KeyState::Retired);
}

/// Server 2 made the key that the map names, and server 1 leads. Server 1 has no such key, so server 2 sends it.
#[tokio::test]
async fn an_identity_key_of_another_server_comes_in_when_the_map_names_it() {
    let mut leader = Leader::new();
    leader.name_a_new_identity().await;
    let made = leader.keys.step(Step::Identity, leader.now()).await;
    let made = to_vec(&Command::GroupKey(made.unwrap()));
    let mut not_named = Leader::new();
    let refused = identity_of_a_server(&not_named, &made).await;
    assert!(refused.is_err(), "the map of this group does not name it");
    not_named.name_a_new_identity().await;
    let refused = identity_of_a_server(&not_named, &made).await;
    assert!(refused.is_err(), "it names another one");
    identity_of_a_server(&leader, &made).await.unwrap();
    assert_eq!(look_after_keys(&leader, &leader.keys).await, QUIET);
    leader.open().await;
}

#[tokio::test]
async fn another_server_sends_no_other_order_this_way() {
    let mut leader = Leader::new();
    leader.name_a_new_identity().await;
    look_after_keys(&leader, &leader.keys).await;
    let before = leader.entries();
    let revoke = Command::GroupKey(KeyCmd::Revoke {
        kind: KeyKind::Credential,
        epoch: KeyEpoch::new(1),
        reason: azlin_registry::rows::RevokeReason::Lockdown,
    });
    let regular = Command::Tick(TickCmd {
        limit: PageLimit::MAX,
    });
    for order in [revoke, regular] {
        assert!(identity_of_a_server(&leader, &to_vec(&order))
            .await
            .is_err());
    }
    assert_eq!(leader.entries(), before);
    leader.open().await;
}

/// The file with the numbers of the keys cannot be written. An entry that gives out a key does not count then: after a crash the server
/// would have the key and not remember its number.
#[tokio::test]
async fn an_entry_about_a_key_does_not_count_before_its_number_is_on_the_disk() {
    let mut leader = Leader::new();
    leader.name_a_new_identity().await;
    look_after_keys(&leader, &leader.keys).await;
    leader.days_later(24);
    // a folder stands where the file belongs, so it cannot be replaced, whoever runs this test
    let place = leader.dir.path().join(crate::s3d::keyholder::pins::FILE);
    std::fs::remove_file(&place).unwrap();
    std::fs::create_dir(&place).unwrap();
    std::fs::write(place.join("in the way"), b"").unwrap();
    let report = look_after_keys(&leader, &leader.keys).await;
    assert_eq!(report.faults.len(), 1, "{report:?}");
    let rows = look(&leader.sm, |view| KeyRows::read(&view, GROUP)).await;
    let next = rows.unwrap().waiting().map(|row| row.epoch);
    assert_eq!(next, None);
}

#[tokio::test]
async fn what_is_due_is_done_once_and_an_empty_cluster_logs_no_entry() {
    let leader = Leader::new();
    assert_eq!(do_what_is_due(&leader).await, Vec::<String>::new());
    assert_eq!(leader.entries(), 0);
    let mut base = Fixture::personal();
    let new = base.add_device(base.account, base.owner, DeviceState::Pending);
    let mut row = base.reg.device(&new).unwrap().unwrap();
    row.hold_until = Some(LeaderTime::from_secs(T0 + DAY));
    let account = base.reg.account(&base.account).unwrap().unwrap();
    let member = base
        .reg
        .member(&base.account, &base.owner)
        .unwrap()
        .unwrap();
    leader.commit(&[
        Change::PutAccount(account),
        Change::PutMember(member),
        Change::PutDevice(row),
    ]);
    assert_eq!(do_what_is_due(&leader).await, Vec::<String>::new());
    assert_eq!(leader.entries(), 0, "it waits until tomorrow");
    leader.days_later(1);
    assert_eq!(do_what_is_due(&leader).await, Vec::<String>::new());
    assert_eq!(do_what_is_due(&leader).await, Vec::<String>::new());
    assert_eq!(leader.entries(), 1);
    let row = look(&leader.sm, move |view| view.device(&new)).await;
    assert_eq!(row.unwrap().unwrap().state, DeviceState::Active);
}
