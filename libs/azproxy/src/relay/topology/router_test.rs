use std::sync::atomic::Ordering::SeqCst;

use super::{super::fake::{connect, followers, still, FakeDb}, *};
use crate::relay::topology::config::even_map;

const READ: &str = "SELECT name FROM shop WHERE id = ?";
const WRITE: &str = "INSERT INTO shop VALUES (?)";

fn run(router: &Router, scope: &[u8], sql: &str) -> Result<QueryResult, RelayError> {
    let (claims, behind) = (BTreeMap::new(), AtomicBool::new(false));
    router.execute_in(&ExecCtx { kind: allowlist::Kind::guess(sql), handle: None, scope, claims: &claims, behind: &behind }, sql, &[], 10)
}

/// A router whose servers have a write already, and the replicas have it.
fn begun(servers: &[Arc<FakeDb>], topology: &Topology) -> Router {
    let router = still(servers, topology);
    run(&router, b"somebody", WRITE).unwrap();
    router.look_at_all();
    router
}

/// What stands still has stood still for a minute.
fn a_minute_later(router: &Router) {
    for server in &router.fleet().servers {
        if let Some((_, since)) = held(&server.stands).as_mut() {
            *since = Instant::now().checked_sub(Duration::from_secs(60)).unwrap();
        }
    }
}

fn position(result: &QueryResult) -> u64 {
    let BindValue::Text(text) = &result.rows[0][0] else { panic!() };
    text.parse().unwrap()
}

#[test]
fn writes_go_to_the_primary_and_reads_to_the_replicas() {
    let (servers, topology) = followers(3);
    let router = still(&servers, &topology);
    for round in 0..40u8 {
        run(&router, &[round], WRITE).unwrap();
        router.look_at_all();
        run(&router, b"reader", READ).unwrap();
    }
    assert_eq!(servers[0].wrote().len(), 40);
    assert!(servers[1].wrote().is_empty() && servers[2].wrote().is_empty());
    assert_eq!(servers[0].reads.load(SeqCst), 0);
    assert!(servers[1].reads.load(SeqCst) > 0 && servers[2].reads.load(SeqCst) > 0);
}

#[test]
fn a_visitor_sees_the_own_write_at_once() {
    let (servers, topology) = followers(2);
    let router = begun(&servers, &topology);
    servers[1].stuck.store(true, SeqCst);
    for round in 2..=20u64 {
        run(&router, b"ada", WRITE).unwrap();
        assert_eq!(position(&run(&router, b"ada", READ).unwrap()), round);
    }
    assert_eq!(servers[1].reads.load(SeqCst), 0, "the replica does not have it");
    assert_eq!(position(&run(&router, b"bob", READ).unwrap()), 1, "another visitor may read the replica");
    servers[1].stuck.store(false, SeqCst);
    router.look_at_all();
    run(&router, b"ada", READ).unwrap();
    assert_eq!(servers[1].reads.load(SeqCst), 2);
}

#[test]
fn without_the_primary_the_reads_go_on_and_the_writes_wait() {
    let (servers, topology) = followers(3);
    let router = still(&servers, &topology);
    run(&router, b"ada", WRITE).unwrap();
    router.look_at_all();
    servers[0].down.store(true, SeqCst);
    // The first write finds the wire broken; the ones after it are answered at once with 503.
    assert!(matches!(run(&router, b"ada", WRITE), Err(RelayError::Io(_))));
    assert!(matches!(run(&router, b"ada", WRITE), Err(RelayError::Busy { .. })));
    router.look_at_all();
    assert_eq!(position(&run(&router, b"ada", READ).unwrap()), 1);
    assert_eq!(servers[0].wrote().len(), 1);
    assert!(servers[1].wrote().is_empty() && servers[2].wrote().is_empty());
    servers[0].down.store(false, SeqCst);
    router.look_at_all();
    run(&router, b"ada", WRITE).unwrap();
}

#[test]
fn a_write_that_runs_while_the_primary_closes_is_not_confirmed() {
    let (servers, topology) = followers(2);
    // A user that a closed server does not stop: the switch refuses it, a person who closes by hand does not.
    servers[0].site_is_admin.store(true, SeqCst);
    let router = still(&servers, &topology);
    servers[0].read_only.store(true, SeqCst);
    assert!(run(&router, b"ada", WRITE).is_err(), "nobody can say whether the next primary gets it");
    assert!(matches!(run(&router, b"ada", WRITE), Err(RelayError::Busy { .. })));
}

#[test]
fn a_proxy_that_was_not_told_of_a_switch_writes_nothing() {
    let (servers, topology) = followers(2);
    let router = begun(&servers, &topology);
    // Another proxy made db2 the primary while this one was away; then somebody started db1 again, open as its configuration says.
    servers[1].follows.store(false, SeqCst);
    servers[1].read_only.store(false, SeqCst);
    servers[1].advance(2);
    run(&router, b"ada", WRITE).unwrap();
    let wait_out = |router: &Router| {
        router.look_at_all();
        a_minute_later(router);
        router.look_at_all();
    };
    router.look_at_all();
    run(&router, b"ada", WRITE).unwrap();
    wait_out(&router);
    assert!(matches!(run(&router, b"ada", WRITE), Err(RelayError::Busy { .. })), "db2 has got nothing of db1 for a minute");
    assert!(router.report(0)["trouble"].as_str().unwrap().contains("db2 takes writes and gets none of db1"));
    // Closing it ends that, and so does a primary that is away: a switch with --lost must not wait.
    servers[1].read_only.store(true, SeqCst);
    router.look_at_all();
    router.look_at_all();
    run(&router, b"ada", WRITE).unwrap();
    servers[1].read_only.store(false, SeqCst);
    wait_out(&router);
    assert!(router.report(0)["trouble"].is_string());
    servers[0].down.store(true, SeqCst);
    router.look_at_all();
    assert!(router.report(0)["trouble"].is_null());
}

#[test]
fn an_open_replica_with_writes_of_its_own_does_not_stop_the_site() {
    let (servers, topology) = followers(2);
    let router = begun(&servers, &topology);
    servers[1].read_only.store(false, SeqCst);
    // A heartbeat of some monitor writes on it, and it follows all the same.
    for _ in 0..20 {
        servers[1].advance(1);
        router.look_at_all();
        a_minute_later(&router);
        run(&router, b"ada", WRITE).unwrap();
    }
}

/// The primary was filled from another server once, and nobody writes for a while: the replica has everything it can ever have.
#[test]
fn a_source_of_before_does_not_stop_a_quiet_site() {
    let (servers, topology) = followers(2);
    servers[0].former.lock().unwrap().push((9, 500));
    let router = begun(&servers, &topology);
    servers[1].read_only.store(false, SeqCst);
    router.look_at_all();
    servers[1].advance(1);
    for _ in 0..3 {
        router.look_at_all();
        a_minute_later(&router);
    }
    assert!(router.report(0)["trouble"].is_null());
    run(&router, b"ada", WRITE).unwrap();
}

/// After `promote --lost` the machine of the old primary starts again by itself: open, and with writes that nobody else has.
#[test]
fn an_old_primary_that_comes_back_does_not_stop_the_proxies_that_know_the_switch() {
    let (servers, mut topology) = followers(2);
    servers[0].advance(1);
    servers[1].at();
    servers[1].follows.store(false, SeqCst);
    servers[1].read_only.store(false, SeqCst);
    servers[1].advance(10);
    let router = begun(&servers, &topology);
    // For this proxy db2 was the primary before, and db1 is it now.
    topology.nodes[1].former = 3;
    let knows = begun(&servers, &topology);
    let quiet = |router: &Router| {
        for _ in 0..3 {
            servers[0].advance(1);
            router.look_at_all();
            a_minute_later(router);
        }
        router.report(0)["trouble"].is_null()
    };
    assert!(quiet(&knows), "it was given up");
    run(&knows, b"ada", WRITE).unwrap();
    assert!(!quiet(&router), "a proxy that was not told sees two that take writes");
    // It is set up again and follows: from then on it is a replica like any other.
    servers[1].log.lock().unwrap().clear();
    servers[1].read_only.store(true, SeqCst);
    servers[1].follows.store(true, SeqCst);
    assert!(quiet(&knows));
    servers[1].follows.store(false, SeqCst);
    servers[1].read_only.store(false, SeqCst);
    servers[1].advance(1);
    assert!(!quiet(&knows));
}

#[test]
fn a_read_that_a_replica_refuses_goes_to_the_primary() {
    struct Refuses;
    impl SqlBackend for Refuses {
        fn kind(&self) -> BackendKind {
            BackendKind::MySql
        }
        fn check(&self) -> Result<(), RelayError> {
            Ok(())
        }
        fn prepare(&self, _: &str) -> Result<(), RelayError> {
            Ok(())
        }
        fn execute(&self, _: &str, _: &[BindValue], _: usize) -> Result<QueryResult, RelayError> {
            Err(RelayError::Backend("MySQL error 1792: read only transaction".to_string()))
        }
    }
    let (servers, topology) = followers(2);
    let wires = connect(&servers);
    let router = Router::still(topology, None, Box::new(move |node, use_of| if node.role == Role::Replica && use_of == Use::Statements { Ok(Arc::new(Refuses) as Arc<dyn SqlBackend>) } else { wires(node, use_of) })).unwrap();
    router.look_at_all();
    run(&router, b"x", WRITE).unwrap();
    router.look_at_all();
    run(&router, b"ada", "SELECT note_a_visit(?)").unwrap();
    assert_eq!(servers[0].reads.load(SeqCst), 1);
}

#[test]
fn an_answer_of_a_replica_without_the_last_write_is_marked() {
    let (servers, topology) = followers(2);
    let router = begun(&servers, &topology);
    servers[1].stuck.store(true, SeqCst);
    let (claims, behind) = (BTreeMap::new(), AtomicBool::new(false));
    let read = |scope: &[u8]| {
        behind.store(false, SeqCst);
        let ctx = ExecCtx { kind: allowlist::Kind::Read, handle: None, scope, claims: &claims, behind: &behind };
        let part = router.part_of(&ctx, &[]).unwrap();
        router.execute_in(&ctx, READ, &[], 10).unwrap();
        (part.look, behind.load(SeqCst))
    };
    assert_eq!(read(b"bob"), (true, false));
    run(&router, b"ada", WRITE).unwrap();
    assert_eq!(read(b"bob"), (true, true), "an old answer, and it may not be kept");
    assert_eq!(read(b"ada"), (false, false), "the one who wrote gets no kept answer, and is sent to the primary");
}

#[test]
fn a_write_that_died_with_the_primary_is_not_hidden_from_its_visitor() {
    let (servers, topology) = followers(2);
    let router = begun(&servers, &topology);
    servers[1].stuck.store(true, SeqCst);
    // Within one second two positions are one sample; a real primary has been up for longer.
    thread::sleep(Duration::from_millis(1_050));
    run(&router, b"ada", WRITE).unwrap();
    router.look_at_all();
    servers[0].down.store(true, SeqCst);
    router.look_at_all();
    // Any time later: the replica has one of the two writes. Others read it, the visitor who made the second one is told to wait.
    assert!(matches!(run(&router, b"ada", READ), Err(RelayError::Busy { .. })));
    assert_eq!(position(&run(&router, b"bob", READ).unwrap()), 1);
    let fleet = router.fleet();
    assert!(fleet.mark_time("", 3_600_000) < 60_000, "the clock of the marks stands still");
    assert_eq!(held(&fleet.histories)[""].lag_ms(3_600_000, &crate::relay::topology::position::Position::mariadb("0-1-1", "0-1-1", "").unwrap()).map(|lag| lag < 5_000), Some(true));
}

#[test]
fn a_write_whose_answer_was_lost_is_not_sent_again() {
    let (servers, mut topology) = followers(3);
    let router = still(&servers, &topology);
    servers[0].breaks.store(true, SeqCst);
    assert!(run(&router, b"ada", WRITE).is_err());
    assert_eq!(servers.iter().map(|one| one.wrote().len()).sum::<usize>(), 1);
    // The same in a cluster, where another server could take it.
    topology.kind = Kind::MultiPrimary;
    for (node, server) in topology.nodes.iter_mut().zip(&servers) {
        node.role = Role::Member;
        server.down.store(false, SeqCst);
        server.read_only.store(false, SeqCst);
        server.member.store(true, SeqCst);
        server.breaks.store(true, SeqCst);
        server.writes.lock().unwrap().clear();
    }
    let router = still(&servers, &topology);
    assert!(run(&router, b"ada", WRITE).is_err());
    assert_eq!(servers.iter().map(|one| one.wrote().len()).sum::<usize>(), 1);
}

#[test]
fn a_read_goes_on_at_another_server_when_the_wire_breaks() {
    let (servers, topology) = followers(4);
    let router = begun(&servers, &topology);
    servers[1].down.store(true, SeqCst);
    servers[2].down.store(true, SeqCst);
    for _ in 0..20 {
        run(&router, b"bob", READ).unwrap();
    }
    assert!(servers[3].reads.load(SeqCst) > 0);
}

#[test]
fn a_conflict_in_a_cluster_is_tried_again_and_then_told() {
    let (servers, mut topology) = followers(3);
    topology.kind = Kind::MultiPrimary;
    for (node, server) in topology.nodes.iter_mut().zip(&servers) {
        node.role = Role::Member;
        server.read_only.store(false, SeqCst);
        server.member.store(true, SeqCst);
        server.conflicts.store(1, SeqCst);
    }
    let router = still(&servers, &topology);
    run(&router, b"ada", WRITE).unwrap();
    for server in &servers {
        server.conflicts.store(50, SeqCst);
    }
    let error = run(&router, b"ada", WRITE).unwrap_err();
    assert_eq!(mysql_code(&error), Some(1213));
    for server in &servers {
        server.member.store(false, SeqCst);
    }
    router.look_at_all();
    assert!(matches!(run(&router, b"ada", WRITE), Err(RelayError::Busy { .. })), "servers that are in no cluster take nothing");
}

#[test]
fn a_statement_that_locks_or_asks_its_connection_goes_to_the_primary() {
    for sql in ["SELECT id FROM t WHERE id = ? FOR UPDATE", "SELECT LAST_INSERT_ID()", "SELECT @x", "WITH a AS (SELECT ?) DELETE FROM t", "SELECT GET_LOCK(?, ?)", "SELECT SQL_CALC_FOUND_ROWS id FROM t", "INSERT INTO t VALUES (?)", ""] {
        assert!(!replica_may_answer(sql), "{sql}");
    }
    for sql in [READ, "SHOW TABLES", "WITH a AS (SELECT ?) SELECT * FROM a", "select updated_at, locked from t"] {
        assert!(replica_may_answer(sql), "{sql}");
    }
}

fn shards() -> (Vec<Arc<FakeDb>>, Topology) {
    let servers: Vec<Arc<FakeDb>> = (1..3).map(|id| Arc::new(FakeDb { id, ..FakeDb::default() })).collect();
    let node = |at: usize, shard: &str| Node { shard: shard.to_string(), ..Node::new(&format!("db{at}"), &format!("mock://{at}"), "DB") };
    let topology = Topology {
        kind: Kind::Sharded,
        nodes: vec![node(0, "a"), node(1, "b")],
        shard_claim: Some("tenant".to_string()),
        shard_args: [("h_add".to_string(), 2)].into(),
        shard_map: even_map(&["a".to_string(), "b".to_string()]),
        ..Topology::default()
    };
    (servers, topology)
}

#[test]
fn the_shard_comes_from_the_checked_claim_or_the_approved_argument_only() {
    let (servers, topology) = shards();
    let router = still(&servers, &topology);
    let send = |tenant: Option<i64>, handle: Option<&str>, args: &[BindValue]| {
        let claims: BTreeMap<String, SqlValue> = tenant.map(|id| ("tenant".to_string(), SqlValue::Int(id))).into_iter().collect();
        let behind = AtomicBool::new(false);
        router.execute_in(&ExecCtx { kind: allowlist::Kind::Write, handle, scope: b"v", claims: &claims, behind: &behind }, WRITE, args, 10)
    };
    for tenant in 0..60i64 {
        let home = topology.nodes.iter().position(|node| Some(node.shard.as_str()) == topology.shard_of(bucket_of(tenant.to_string().as_bytes()))).unwrap();
        let before = servers[home].wrote().len();
        send(Some(tenant), None, &[]).unwrap();
        send(Some(tenant), Some("h_add"), &[BindValue::Null, BindValue::Int(tenant)]).unwrap();
        send(Some(tenant), Some("h_add"), &[BindValue::Null, BindValue::Text(tenant.to_string())]).unwrap();
        assert_eq!(servers[home].wrote().len(), before + 3);
    }
    let denied = |result: Result<QueryResult, RelayError>| assert_eq!(result.unwrap_err().code(), "AZ_DENIED_SHARD");
    denied(send(Some(1), Some("h_add"), &[BindValue::Null, BindValue::Int(2)]));
    denied(send(None, Some("h_add"), &[BindValue::Null, BindValue::Int(2)]));
    denied(send(Some(1), Some("h_add"), &[BindValue::Null]));
    denied(send(None, Some("h_other"), &[BindValue::Null, BindValue::Int(2)]));
    denied(send(None, None, &[]));
}

#[test]
fn without_a_claim_the_approved_argument_picks_the_shard() {
    let (servers, mut topology) = shards();
    topology.shard_claim = None;
    let router = still(&servers, &topology);
    let (claims, behind) = (BTreeMap::new(), AtomicBool::new(false));
    let send = |value: BindValue| router.execute_in(&ExecCtx { kind: allowlist::Kind::Write, handle: Some("h_add"), scope: b"v", claims: &claims, behind: &behind }, WRITE, &[BindValue::Null, value], 10);
    // The database takes these for the same tenant, so they are the same bucket or are refused.
    send(BindValue::Text("Acme".to_string())).unwrap();
    send(BindValue::Text("acme".to_string())).unwrap();
    assert_eq!(servers.iter().filter(|one| !one.wrote().is_empty()).count(), 1);
    for word in ["nan", "inf", "3e11fa47-71ca-11e1-9e33-c80aa9429562"] {
        send(BindValue::Text(word.to_string())).unwrap();
    }
    for other in ["05", "5.0", "5e0", ".5", "-0", " acme", "acme ", "acm\u{e9}", "", "a'b"] {
        assert_eq!(send(BindValue::Text(other.to_string())).unwrap_err().code(), "AZ_DENIED_SHARD", "{other:?}");
    }
}

#[test]
fn a_new_epoch_is_taken_without_a_restart() {
    let held = azul_storage::testing::TempDir::new("azproxy-topology-reload");
    let dir = held.path().join("relay");
    let (servers, topology) = followers(2);
    topology.save(&dir).unwrap();
    let router = Router::still(topology.clone(), Some(dir.clone()), connect(&servers)).unwrap();
    router.look_at_all();
    run(&router, b"ada", WRITE).unwrap();
    let mut next = topology.clone();
    (next.nodes[0].role, next.nodes[1].role, next.epoch) = (Role::Replica, Role::Primary, 2);
    assert_eq!(router.reload(), None);
    assert_eq!(router.topology().epoch, 1);
    next.save(&dir).unwrap();
    servers[1].read_only.store(false, SeqCst);
    assert_eq!(router.reload(), None);
    run(&router, b"ada", WRITE).unwrap();
    assert_eq!((servers[0].wrote().len(), servers[1].wrote().len()), (1, 1));
    std::fs::write(dir.join(super::super::config::FILE), "kind = 3").unwrap();
    assert!(router.reload().is_some());
    run(&router, b"ada", WRITE).unwrap();
}

#[test]
fn the_marks_of_the_visitors_have_a_cap_and_stay_with_their_shard() {
    let floor = |node: usize| Floor { position: None, until_ms: 100, node };
    let mut floors = Floors::default();
    floors.set("b", b"bob", floor(1), 0, true);
    for visitor in 0..(MOST_FLOORS as u32 + 5) {
        floors.set("a", &visitor.to_be_bytes(), floor(0), 0, true);
    }
    assert!(floors.each.len() <= MOST_FLOORS);
    // The marks that were dropped are covered by the last one of their own shard.
    assert_eq!(floors.get("a", &7u32.to_be_bytes(), 50).unwrap().node, 0);
    assert_eq!(floors.get("b", b"bob", 50).unwrap().node, 1);
    assert_eq!(floors.get("c", b"bob", 50), None);
    assert_eq!(floors.get("a", &7u32.to_be_bytes(), 100), None);
}

#[test]
fn a_procedure_is_not_run_twice() {
    assert!(is_one_change("INSERT INTO t VALUES (?)") && is_one_change(" update t set a = ?"));
    assert!(!is_one_change("CALL move_money(?, ?)") && !is_one_change("WITH a AS (SELECT ?) DELETE FROM t"));
}
