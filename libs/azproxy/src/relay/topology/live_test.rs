//! The router against MariaDB servers that run: `AZPROXY_TEST_DBS=DIR cargo test --features real-databases ... live::`. DIR holds `secret/pw`, `tls/ca.crt` and
//! `run/NAME.pid`; p1, r2, r3 are on the ports 25301 to 25303 (GTID replication), g1, g2, g3 on 25311 to 25313 (Galera).

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    process::Command,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

use zeroize::Zeroizing;

use super::{
    config::{even_map, Kind, Node, Role, Topology},
    promote::{promote, Hands, Pace, Promoted},
    router::{Connect, Router, Use},
};
use crate::{
    relay::{
        backend::{BindValue, DbAddress, ExecCtx, RelayError, SqlBackend, TlsMode},
        build_pool,
    },
    sqlgate::{allowlist::Kind as Statement, normalize::Value as SqlValue},
};

fn bed() -> PathBuf {
    PathBuf::from(std::env::var("AZPROXY_TEST_DBS").expect("AZPROXY_TEST_DBS names the folder of the test servers"))
}

fn port(name: &str) -> u16 {
    match name {
        "p1" => 25_301,
        "r2" => 25_302,
        "r3" => 25_303,
        "g1" => 25_311,
        "g2" => 25_312,
        _ => 25_313,
    }
}

fn node(name: &str, role: Role, user: &str) -> Node {
    let tls = TlsMode::VerifyCa(bed().join("tls/ca.crt"));
    Node { role, tls, ..Node::new(name, &format!("mysql://{user}@127.0.0.1:{}/shop", port(name)), "PW") }
}

fn connect() -> Connect {
    connect_as("")
}

/// Connections as `user`; as the user of the address when it is empty.
fn connect_as(user: &'static str) -> Connect {
    Box::new(move |node, use_of| {
        let password = Zeroizing::new(std::fs::read_to_string(bed().join("secret/pw")).unwrap().trim().to_string());
        let mut address = DbAddress::parse(node.engine(), &node.address)?;
        if !user.is_empty() {
            address.user = user.to_string();
        }
        let config = address.with_secret(password, node.tls.clone(), Duration::from_secs(if use_of == Use::Switch { 20 } else { 3 }));
        Ok(build_pool(&config, if use_of == Use::Probe { 1 } else { 16 })? as Arc<dyn SqlBackend>)
    })
}

fn replicas(user: &str) -> Topology {
    Topology { kind: Kind::Replicas, nodes: vec![node("p1", Role::Primary, user), node("r2", Role::Replica, user), node("r3", Role::Replica, user)], ..Topology::default() }
}

/// The switch as a person makes it: the site signs in as `shop`, and `boss` closes and opens.
fn switch(topology: &Topology, name: &str, lost: bool) -> Result<Promoted, String> {
    promote(topology, name, lost, &Hands { site: &connect(), admin: Some(&connect_as("boss")) }, Pace::default())
}

fn run(router: &Router, scope: &[u8], sql: &str, args: &[BindValue]) -> Result<Vec<Vec<BindValue>>, RelayError> {
    let (claims, behind) = (BTreeMap::new(), AtomicBool::new(false));
    router.execute_in(&ExecCtx { kind: Statement::guess(sql), handle: None, scope, claims: &claims, behind: &behind }, sql, args, 100).map(|result| result.rows)
}

fn number(rows: &[Vec<BindValue>]) -> i64 {
    match rows.first().and_then(|row| row.first()) {
        Some(BindValue::Int(number)) => *number,
        Some(BindValue::Text(text)) => text.parse().unwrap_or(-1),
        _ => -1,
    }
}

fn direct(name: &str, sql: &str) -> Vec<Vec<BindValue>> {
    connect()(&node(name, Role::Primary, "boss"), Use::Probe).unwrap().execute(sql, &[], 100).unwrap().rows
}

/// What the load did.
#[derive(Default)]
struct Score {
    writes: AtomicU64,
    refused: AtomicU64,
    unsure: AtomicU64,
    reads: AtomicU64,
    read_errors: AtomicU64,
    /// How often a visitor did not see the own last write, and which visitors.
    stale: AtomicU64,
    blind: Mutex<BTreeSet<usize>>,
    /// The writes that were answered with "done": visitor and number.
    kept: Mutex<Vec<(usize, i64)>>,
}

/// `visitors` threads that write a number and read it back until `stop`.
fn load(router: &Arc<Router>, visitors: usize, mark: &str, stop: &Arc<AtomicBool>, score: &Arc<Score>) -> Vec<thread::JoinHandle<()>> {
    (0..visitors)
        .map(|visitor| {
            let (router, stop, score, who) = (Arc::clone(router), Arc::clone(stop), Arc::clone(score), format!("{mark}-{visitor}"));
            thread::spawn(move || {
                let (mut n, mut seen) = (0i64, 0i64);
                while !stop.load(SeqCst) {
                    n += 1;
                    match run(&router, who.as_bytes(), "INSERT INTO visits (who, n) VALUES (?, ?)", &[BindValue::Text(who.clone()), BindValue::Int(n)]) {
                        Ok(_) => {
                            seen = n;
                            score.writes.fetch_add(1, SeqCst);
                            score.kept.lock().unwrap().push((visitor, n));
                        }
                        Err(RelayError::Busy { .. }) => {
                            score.refused.fetch_add(1, SeqCst);
                            thread::sleep(Duration::from_millis(50));
                        }
                        Err(_) => {
                            score.unsure.fetch_add(1, SeqCst);
                        }
                    }
                    for _ in 0..3 {
                        match run(&router, who.as_bytes(), "SELECT MAX(n) FROM visits WHERE who = ?", &[BindValue::Text(who.clone())]) {
                            Ok(rows) => {
                                score.reads.fetch_add(1, SeqCst);
                                if seen > 0 && number(&rows) < seen {
                                    score.stale.fetch_add(1, SeqCst);
                                    score.blind.lock().unwrap().insert(visitor);
                                }
                            }
                            Err(_) => {
                                score.read_errors.fetch_add(1, SeqCst);
                                thread::sleep(Duration::from_millis(20));
                            }
                        }
                    }
                }
            })
        })
        .collect()
}

/// Visitors who only read, as most are: these are the ones that the replicas are for.
fn readers(router: &Arc<Router>, count: usize, stop: &Arc<AtomicBool>, errors: &Arc<AtomicU64>) -> Vec<thread::JoinHandle<()>> {
    (0..count)
        .map(|reader| {
            let (router, stop, errors) = (Arc::clone(router), Arc::clone(stop), Arc::clone(errors));
            thread::spawn(move || {
                while !stop.load(SeqCst) {
                    if run(&router, format!("reader-{reader}").as_bytes(), "SELECT COUNT(*) FROM visits WHERE who = 'a-0'", &[]).is_err() {
                        errors.fetch_add(1, SeqCst);
                        thread::sleep(Duration::from_millis(20));
                    }
                }
            })
        })
        .collect()
}

fn say(step: &str, score: &Score, router: &Router) {
    let get = |one: &AtomicU64| one.load(SeqCst);
    println!("{step}: writes {} refused {} unsure {} reads {} read errors {} stale {}", get(&score.writes), get(&score.refused), get(&score.unsure), get(&score.reads), get(&score.read_errors), get(&score.stale));
    for row in router.report(0)["nodes"].as_array().unwrap() {
        println!("   {} {} up {} writable {} lag {} served {} failed {}", row["name"], row["role"], row["up"], row["writable"], row["lag_ms"], row["served"], row["failed"]);
    }
}

fn kill(name: &str) {
    let pid = std::fs::read_to_string(bed().join(format!("run/{name}.pid"))).unwrap();
    assert!(Command::new("kill").args(["-9", pid.trim()]).status().unwrap().success());
}

/// Replication, a planned switch under load, then the new primary is killed and the last replica takes over.
#[test]
#[cfg_attr(not(feature = "real-databases"), ignore = "needs the MariaDB servers of the test bed")]
fn a_primary_is_switched_and_killed_under_load() {
    direct("p1", "DELETE FROM shop.visits");
    let dir = azul_storage::testing::TempDir::new("azproxy-live");
    let relay_dir = dir.path().join("relay");
    let topology = replicas("shop");
    topology.save(&relay_dir).unwrap();
    let router = Router::start(topology.clone(), Some(relay_dir.clone()), connect()).unwrap();
    let (stop, score) = (Arc::new(AtomicBool::new(false)), Arc::new(Score::default()));
    let mut threads = load(&router, 12, "a", &stop, &score);
    let missed = Arc::new(AtomicU64::new(0));
    threads.extend(readers(&router, 4, &stop, &missed));
    thread::sleep(Duration::from_secs(5));
    say("replicas", &score, &router);
    let served = |at: usize| router.report(0)["nodes"][at]["served"].as_u64().unwrap();
    assert!(served(1) > 100 && served(2) > 100, "both replicas are read");
    assert_eq!(missed.load(SeqCst), 0, "nobody who only reads was refused");

    let started = Instant::now();
    let done = switch(&topology, "r2", false).unwrap();
    done.topology.save(&relay_dir).unwrap();
    println!("switch to r2 took {:?}: {:?}", started.elapsed(), done.notes);
    let before = score.writes.load(SeqCst);
    thread::sleep(Duration::from_secs(4));
    say("after the switch", &score, &router);
    assert!(score.writes.load(SeqCst) > before, "writes go on at r2");
    // Nobody wrote to the old primary after it was closed.
    let count = |name: &str| number(&direct(name, "SELECT COUNT(*) FROM shop.visits"));
    let old = count("p1");
    thread::sleep(Duration::from_secs(1));
    assert_eq!(count("p1"), old);
    // r3 follows the new primary, as the note asks for.
    direct("r3", "STOP SLAVE");
    direct("r3", "CHANGE MASTER TO MASTER_PORT=25302");
    direct("r3", "START SLAVE");
    thread::sleep(Duration::from_secs(3));

    let before_the_kill = score.kept.lock().unwrap().len();
    thread::sleep(Duration::from_secs(2));
    kill("r2");
    thread::sleep(Duration::from_secs(3));
    let (writes, reads) = (score.writes.load(SeqCst), score.reads.load(SeqCst));
    thread::sleep(Duration::from_secs(2));
    say("r2 is dead", &score, &router);
    println!("readers were refused {} times", missed.load(SeqCst));
    assert_eq!(score.writes.load(SeqCst), writes, "no write is taken while there is no primary");
    assert!(score.reads.load(SeqCst) > reads, "r3 is read");
    assert!(switch(&done.topology, "r3", false).unwrap_err().contains("--lost"));
    assert_eq!(score.stale.load(SeqCst), 0, "every visitor saw the own last write, through the switch and without a primary");
    let last = switch(&done.topology, "r3", true).unwrap();
    last.topology.save(&relay_dir).unwrap();
    thread::sleep(Duration::from_secs(4));
    say("r3 is the primary", &score, &router);
    assert!(score.writes.load(SeqCst) > writes);
    stop.store(true, SeqCst);
    for thread in threads {
        thread.join().unwrap();
    }
    let kept = score.kept.lock().unwrap().clone();
    let rows: Vec<(String, i64)> = connect()(&node("r3", Role::Primary, "boss"), Use::Probe).unwrap().execute("SELECT who, n FROM shop.visits", &[], 100_000).unwrap().rows.iter().map(|row| {
        let BindValue::Text(who) = &row[0] else { panic!() };
        (who.clone(), number(&[vec![row[1].clone()]]))
    }).collect();
    let have: std::collections::HashSet<(String, i64)> = rows.iter().cloned().collect();
    let missing = |writes: &[(usize, i64)]| writes.iter().filter(|(visitor, n)| !have.contains(&(format!("a-{visitor}"), *n))).count();
    println!("{} writes were confirmed, {} of them are not on r3, {} rows, {} of them twice", kept.len(), missing(&kept), rows.len(), rows.len() - have.len());
    assert_eq!(missing(&kept[..before_the_kill]), 0, "a planned switch loses nothing, and what r3 had time to get is there");
    assert_eq!(rows.len(), have.len(), "no write ran twice");
    // What r2 confirmed and handed to nobody died with it: its visitor finds an older state on r3. Nobody else may.
    let bereft: BTreeSet<usize> = kept.iter().filter(|(visitor, n)| !have.contains(&(format!("a-{visitor}"), *n))).map(|(visitor, _)| *visitor).collect();
    let blind = score.blind.lock().unwrap().clone();
    println!("visitors whose write died with r2: {bereft:?}; visitors who saw an older state after it: {blind:?}");
    assert!(blind.is_subset(&bereft));
}

/// Who may switch and who may not, on a real server.
#[test]
#[cfg_attr(not(feature = "real-databases"), ignore = "needs the MariaDB servers of the test bed")]
fn a_user_with_no_rights_switches_nothing_and_a_privileged_site_is_refused() {
    let writable = |name: &str| number(&direct(name, "SELECT @@global.read_only")) == 0;
    let before = ["p1", "r2", "r3"].map(writable);
    let why = promote(&replicas("shop"), "r3", false, &Hands { site: &connect(), admin: None }, Pace::default()).unwrap_err();
    assert!(why.contains("may not close"), "{why}");
    let why = switch(&replicas("boss"), "r3", false).unwrap_err();
    assert!(why.contains("may write to a server that is closed") && !why.contains('*'), "{why}");
    assert_eq!(["p1", "r2", "r3"].map(writable), before);
}

/// The old primary comes back with writes that nobody else has.
#[test]
#[cfg_attr(not(feature = "real-databases"), ignore = "needs the MariaDB servers of the test bed")]
fn an_old_primary_with_leftovers_is_not_taken_back() {
    // r2 and r3 get nothing for a while, and p1 dies with ten writes of its own.
    for name in ["r2", "r3"] {
        direct(name, "STOP SLAVE");
    }
    for n in 0..10 {
        direct("p1", &format!("INSERT INTO shop.visits (who, n) VALUES ('leftover', {n})"));
    }
    kill("p1");
    let after = switch(&replicas("shop"), "r2", true).unwrap();
    println!("{:?}", after.notes);
    direct("r2", "INSERT INTO shop.visits (who, n) VALUES ('after', 1)");
    assert!(Command::new("bash").arg(bed().join("db-setup.sh")).arg("ONE").arg("p1").status().unwrap().success());
    direct("p1", "SET GLOBAL read_only = ON");
    let why = switch(&after.topology, "p1", false).unwrap_err();
    println!("{why}");
    assert!(why.contains("did not get the last writes of r2") && why.contains("Nothing was switched"));
    assert_eq!(number(&direct("r2", "SELECT @@global.read_only")), 0, "r2 takes writes again");
}

/// r2 applies with four threads, and a reader on it holds a row for eight seconds. The primary changes that row, in the domain `domain`, and
/// makes five more writes; then it is killed. All six were received by r2 and are nowhere else.
fn received_and_not_applied(domain: u32) {
    for sql in ["STOP ALL SLAVES", "SET GLOBAL slave_parallel_threads = 4", "START ALL SLAVES"] {
        direct("r2", sql);
    }
    direct("p1", "INSERT INTO shop.visits (who, n) VALUES ('held', 0)");
    thread::sleep(Duration::from_secs(1));
    let hold = thread::spawn(|| connect_as("boss")(&node("r2", Role::Replica, "shop"), Use::Switch).unwrap().execute("UPDATE shop.visits SET n = n WHERE who = 'held' AND SLEEP(8) = 0", &[], 1).map(|_| ()));
    thread::sleep(Duration::from_millis(700));
    // Every call has a session of its own, which takes the domain of the server.
    direct("p1", &format!("SET GLOBAL gtid_domain_id = {domain}"));
    direct("p1", "UPDATE shop.visits SET n = 1 WHERE who = 'held'");
    direct("p1", "SET GLOBAL gtid_domain_id = 0");
    for n in 0..5 {
        direct("p1", &format!("INSERT INTO shop.visits (who, n) VALUES ('late', {n})"));
    }
    thread::sleep(Duration::from_millis(700));
    kill("p1");
    let late = || number(&direct("r2", "SELECT COUNT(*) FROM shop.visits WHERE who = 'late'"));
    let held = || number(&direct("r2", "SELECT n FROM shop.visits WHERE who = 'held'"));
    println!("before: {} of 5 writes, and the change of the row: {}", late(), held());
    assert_eq!(held(), 0, "the change is not applied yet, or this test shows nothing");
    let begun = Instant::now();
    let done = switch(&replicas("shop"), "r2", true).unwrap();
    println!("switched after {:.1} s: {} of 5 writes, and the change of the row: {} ({:?})", begun.elapsed().as_secs_f32(), late(), held(), done.notes);
    hold.join().unwrap().unwrap();
    assert_eq!((late(), held()), (5, 1));
}

/// "Has read all relay log" is what such a replica says while writes are left.
#[test]
#[cfg_attr(not(feature = "real-databases"), ignore = "needs the MariaDB servers of the test bed")]
fn what_a_replica_with_several_threads_received_is_not_lost() {
    received_and_not_applied(0);
}

/// Here the place in the log is the last one too: the writes of the other domain are done.
#[test]
#[cfg_attr(not(feature = "real-databases"), ignore = "needs the MariaDB servers of the test bed")]
fn a_long_change_in_a_domain_of_its_own_is_not_lost() {
    received_and_not_applied(1);
}

#[test]
#[cfg_attr(not(feature = "real-databases"), ignore = "needs the Galera cluster of the test bed")]
fn a_cluster_goes_on_when_one_server_is_killed() {
    direct("g1", "DELETE FROM shop.visits");
    let topology = Topology { kind: Kind::MultiPrimary, nodes: ["g1", "g2", "g3"].map(|name| node(name, Role::Member, "shop")).to_vec(), ..Topology::default() };
    let router = Router::start(topology, None, connect()).unwrap();
    let (stop, score) = (Arc::new(AtomicBool::new(false)), Arc::new(Score::default()));
    let threads = load(&router, 12, "g", &stop, &score);
    // One row that everybody changes: the servers have to sort out who was first.
    run(&router, b"x", "INSERT INTO visits (who, n) VALUES ('hot', 0)", &[]).unwrap();
    thread::sleep(Duration::from_secs(1));
    let conflicts = Arc::new(AtomicU64::new(0));
    let hot: Vec<_> = (0..6u8).map(|at| {
        let (router, conflicts) = (Arc::clone(&router), Arc::clone(&conflicts));
        thread::spawn(move || (0..100).filter(|_| run(&router, &[at], "UPDATE visits SET n = n + 1 WHERE who = 'hot'", &[]).map_err(|error| { conflicts.fetch_add(1, SeqCst); error }).is_ok()).count())
    }).collect();
    let done: usize = hot.into_iter().map(|thread| thread.join().unwrap()).sum();
    thread::sleep(Duration::from_secs(1));
    let total = number(&direct("g1", "SELECT n FROM shop.visits WHERE who = 'hot'"));
    println!("600 changes of one row: {done} done, {} told as a conflict, the row says {total}", conflicts.load(SeqCst));
    assert_eq!(total, done as i64, "a change that was tried again counts once");
    say("cluster", &score, &router);
    kill("g3");
    thread::sleep(Duration::from_secs(8));
    let writes = score.writes.load(SeqCst);
    thread::sleep(Duration::from_secs(3));
    say("g3 is dead", &score, &router);
    assert!(score.writes.load(SeqCst) > writes, "two of three are a majority");
    stop.store(true, SeqCst);
    for thread in threads {
        thread.join().unwrap();
    }
    let kept = score.kept.lock().unwrap().len();
    let rows = number(&direct("g1", "SELECT COUNT(*) FROM shop.visits WHERE who <> 'hot'"));
    let twice = number(&direct("g1", "SELECT COUNT(*) FROM (SELECT who, n FROM shop.visits WHERE who <> 'hot' GROUP BY who, n HAVING COUNT(*) > 1) t"));
    println!("{kept} confirmed, {rows} rows, {twice} twice, {} stale reads of {}", score.stale.load(SeqCst), score.reads.load(SeqCst));
    assert!(rows >= kept as i64 && twice == 0);
}

/// Two servers that do not know each other, as two shards.
#[test]
#[cfg_attr(not(feature = "real-databases"), ignore = "needs the MariaDB servers of the test bed")]
fn every_tenant_is_on_one_shard_only() {
    let shard = |name: &str, shard: &str| Node { shard: shard.to_string(), ..node(name, Role::Primary, "shop") };
    let topology = Topology { kind: Kind::Sharded, nodes: vec![shard("p1", "a"), shard("g1", "b")], shard_claim: Some("tenant".to_string()), shard_map: even_map(&["a".to_string(), "b".to_string()]), ..Topology::default() };
    let router = Router::start(topology, None, connect()).unwrap();
    for tenant in 0..40i64 {
        let claims: BTreeMap<String, SqlValue> = [("tenant".to_string(), SqlValue::Int(tenant))].into();
        let behind = AtomicBool::new(false);
        let ctx = |kind| ExecCtx { kind, handle: None, scope: b"s", claims: &claims, behind: &behind };
        let who = [BindValue::Text(format!("tenant-{tenant}"))];
        router.execute_in(&ctx(Statement::Write), "DELETE FROM visits WHERE who = ?", &who, 1).unwrap();
        router.execute_in(&ctx(Statement::Write), "INSERT INTO visits (who, n) VALUES (?, 1)", &who, 1).unwrap();
        assert_eq!(number(&router.execute_in(&ctx(Statement::Read), "SELECT COUNT(*) FROM visits WHERE who = ?", &who, 1).unwrap().rows), 1);
    }
    let count = |name: &str| number(&direct(name, "SELECT COUNT(*) FROM shop.visits WHERE who LIKE 'tenant-%'"));
    let (a, b) = (count("p1"), count("g1"));
    println!("shard a holds {a} tenants, shard b {b}");
    assert!(a + b == 40 && a > 5 && b > 5);
    assert_eq!(run(&router, b"s", "SELECT 1", &[]).unwrap_err().code(), "AZ_DENIED_SHARD");
}
