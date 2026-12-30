//! Which reports of the servers count, and the servers of the other tests that sign theirs.

use std::path::Path;

use azlin_proto::args;
use azlin_proto::control::Node;
use azlin_proto::keys::Seed;
use azlin_proto::master::MasterKey;
use azlin_proto::rowsig;
use azlin_proto::server_word::{
    Facts, GroupKey, HeldList, HeldMap, MissingPieces, PlacedPieces, Readiness, RepairAhead,
    SignedFacts,
};

use super::super::faulty_db_tests::sign_rows;
use super::super::schema::tests::with_db_vars;
use super::*;

/// The key that server `id` signs with in the tests.
pub(crate) fn key_of(id: u64) -> Seed {
    Seed([u8::try_from(id).expect("a small number"); 32])
}

/// Its public half, as the row of the server and the map name it.
pub(crate) fn pubkey_of(id: u64) -> String {
    key_of(id).public_keys().0
}

/// Server `id` reports now, signed with [`key_of`]: it is well and runs v1, and then `change`.
pub(crate) async fn says(ctl: &Ctl, id: u64, change: impl FnOnce(&mut Facts)) {
    signs(ctl, id, &key_of(id), change).await;
}

/// [`says`] with the key `by`.
pub(crate) async fn signs(ctl: &Ctl, id: u64, by: &Seed, change: impl FnOnce(&mut Facts)) {
    let now = ctl.db_now().await.expect("the clock").get();
    let mut facts = Facts {
        server: id,
        said_at: now,
        release: "v1".to_string(),
        started_at: now - 3_600,
        ready: Readiness::Ready,
        role: azlin_proto::admin_doc::RaftRole::Follower,
        term: 1,
        applied: 1,
        raft_protocol: azlin_proto::raft::PROTOCOL,
        disk_used: 1,
        disk_total: 2,
        failed_disks: Vec::new(),
        missing: MissingPieces::Known(0),
        repair: RepairAhead::default(),
        last_scrub_at: 0,
        map: HeldMap::None,
        placed: PlacedPieces::NoneHere,
        databases: HeldList::None,
        group_key: GroupKey::NotMade,
    };
    change(&mut facts);
    let row = i64::try_from(id).expect("a small number");
    ctl.client
        .execute(
            "insert or ignore into node_status(node_id) values(?)",
            args![row],
        )
        .await
        .expect("the row");
    let word = SignedFacts::sign(&facts, by).expect("a text").stmt();
    ctl.client
        .execute(&word.sql, word.args)
        .await
        .expect("the word");
}

fn server(id: u64) -> Node {
    Node {
        id: i64::try_from(id).expect("a small number"),
        block_id: 1,
        slot: u32::try_from(id).expect("a small number"),
        name: format!("n{id}"),
        sign_pubkey: pubkey_of(id),
        mesh_id: String::new(),
        box_pubkey: format!("box{id}"),
        cluster_addr: format!("10.0.0.{id}:7000"),
        public_url: format!("https://n{id}.test"),
        desired_release: None,
        created_at: 1,
        ipv4: Some(format!("203.0.113.{id}")),
        ipv6: None,
        site: None,
        profile: None,
        datacenter: None,
    }
}

/// `f` with a control database that has the cluster b1 with the servers n1 and n2, whose rows name the keys of [`key_of`].
pub(crate) fn with_two_servers<F, Fut>(dir: &Path, f: F)
where
    F: FnOnce(Ctl) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let master = MasterKey::new(0, [3; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    with_db_vars(dir, "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.expect("the schema");
        write(&ctl, "insert into blocks(id, name, endpoint, box_pubkey, k, m, backend, created_at) values(1, 'b1', 'http://b1.test', 'box', 2, 1, 'local', 1)").await;
        sign_rows(&ctl).await;
        for id in [1, 2] {
            ctl.client
                .transaction(&[rowsig::node_insert(&master, &server(id), 10)])
                .await
                .expect("the row of the server");
        }
        f(ctl).await;
    });
}

/// What somebody with a token of the database does: he writes what he likes.
pub(crate) async fn write(ctl: &Ctl, sql: &str) {
    ctl.client
        .execute(sql, vec![])
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
}

/// The names of the servers that are up in `azctl status`.
async fn up(ctl: &Ctl) -> Vec<i64> {
    let statuses = ctl.statuses().await.expect("a read");
    statuses
        .iter()
        .filter(|s| s.rollout_blockers().is_empty())
        .map(|s| s.node_id)
        .collect()
}

/// Server 2 is off, and somebody writes into the database that all is well: an update would go on to server 1 and stop it too.
#[test]
fn a_row_that_its_server_did_not_sign_never_says_well() {
    let dir = tempfile::tempdir().expect("a folder");
    with_two_servers(dir.path(), |ctl| async move {
        let now = DB_NOW_SQL;
        says(&ctl, 1, |_| {}).await;
        write(&ctl, &format!("insert into node_status(node_id, release, ready, missing_pieces, received_at, reported_at) values(2, 'v1', 1, 0, {now}, {now})")).await;
        assert_eq!(up(&ctl).await, [1], "no signature");
        write(&ctl, "update node_status set facts = (select facts from node_status where node_id = 1), sig = (select sig from node_status where node_id = 1) where node_id = 2").await;
        assert_eq!(up(&ctl).await, [1], "the word of server 1");
        signs(&ctl, 2, &key_of(9), |_| {}).await;
        assert_eq!(up(&ctl).await, [1], "a key of his own");

        says(&ctl, 2, |facts| facts.ready = Readiness::NotReady).await;
        write(&ctl, "update node_status set ready = 1 where node_id = 2").await;
        assert_eq!(up(&ctl).await, [1], "the column says more than the word");
        write(
            &ctl,
            "update node_status set facts = replace(facts, 'not-ready', 'ready') where node_id = 2",
        )
        .await;
        assert_eq!(up(&ctl).await, [1], "the text was changed");
        says(&ctl, 2, |_| {}).await;
        assert_eq!(up(&ctl).await, [1, 2]);
    });
}

/// He puts the word of yesterday back, with the time of now beside it.
#[test]
fn the_word_of_yesterday_does_not_say_ready() {
    let dir = tempfile::tempdir().expect("a folder");
    with_two_servers(dir.path(), |ctl| async move {
        says(&ctl, 1, |facts| facts.said_at -= 86_400).await;
        assert_eq!(up(&ctl).await, Vec::<i64>::new());
        let statuses = ctl.statuses().await.expect("a read");
        assert_eq!(statuses.len(), 1, "it is shown, as not ready");
    });
}

/// The clock of server 1 is 300 seconds behind, and the database took its report 30 seconds ago.
#[test]
fn the_age_of_a_word_is_read_on_the_clock_of_the_database() {
    let dir = tempfile::tempdir().expect("a folder");
    with_two_servers(dir.path(), |ctl| async move {
        says(&ctl, 1, |facts| facts.said_at -= 330).await;
        write(
            &ctl,
            &format!("update node_status set received_at = {DB_NOW_SQL} - 30"),
        )
        .await;
        let statuses = ctl.statuses().await.expect("a read");
        let status = statuses.first().expect("server 1");
        let age = status.heard_age.map(|age| age.get());
        assert!(
            matches!(age, Some(30..=32)),
            "a moment passes between the two: {age:?}"
        );
        assert!(status.ready);
    });
}
