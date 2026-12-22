//! Servers that behave as MariaDB does towards the router and the switch: every write has the number of its server, `read_only` binds a
//! user without rights and no administrator, a replica receives writes and applies them.

use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    Arc, Mutex,
};

use super::{
    config::{Kind, Node, Role, Topology},
    router::{Connect, Router},
};
use crate::relay::backend::{BackendKind, BindValue, Column, QueryResult, RelayError, SqlBackend};

#[derive(Default)]
pub struct FakeDb {
    pub id: u64,
    pub down: AtomicBool,
    pub read_only: AtomicBool,
    /// The user of the site has the rights of an administrator.
    pub site_is_admin: AtomicBool,
    /// The writes that are applied here: the server that made each, and its number.
    pub log: Mutex<Vec<(u64, u64)>>,
    /// Writes of a source of before: in its list for good, and no replica ever gets them.
    pub former: Mutex<Vec<(u64, u64)>>,
    /// The writes that were received and are not applied. One is applied with each look at the replication.
    pub waiting: Mutex<Vec<(u64, u64)>>,
    pub source: Mutex<Option<Arc<FakeDb>>>,
    /// The name of its connection to the source; empty for the usual one.
    pub source_name: Mutex<String>,
    /// The wire breaks when its replication is asked.
    pub mute: AtomicBool,
    /// The source died in the middle of a write: the two positions stay apart.
    pub half_a_write: AtomicBool,
    /// It applies with several threads: the one that hands out the work says that it has read everything while the others still apply.
    pub has_workers: AtomicBool,
    /// It follows by the place in the log, without GTIDs.
    pub by_place: AtomicBool,
    /// Its list of writes holds its own only, as without `log_slave_updates`.
    pub logs_own_only: AtomicBool,
    /// A server that is started again when the replication of this one is asked.
    pub wakes: Mutex<Option<Arc<FakeDb>>>,
    /// The replication runs.
    pub follows: AtomicBool,
    /// It follows and gets nothing.
    pub stuck: AtomicBool,
    pub writes: Mutex<Vec<String>>,
    pub reads: AtomicUsize,
    /// This many writes answer with a conflict before one goes through.
    pub conflicts: AtomicUsize,
    /// The wire breaks in the next write, after it ran.
    pub breaks: AtomicBool,
    pub member: AtomicBool,
    /// The next order to open or close is carried out, and its answer is lost.
    pub loses_answer: AtomicBool,
    /// It cannot be opened.
    pub stays_closed: AtomicBool,
}

impl FakeDb {
    fn sync(&self) {
        if !self.follows.load(SeqCst) || self.stuck.load(SeqCst) {
            return;
        }
        let Some(source) = self.source.lock().unwrap().clone().filter(|source| !source.down.load(SeqCst)) else { return };
        let theirs = source.log.lock().unwrap().clone();
        let mut log = self.log.lock().unwrap();
        for write in theirs {
            if !log.contains(&write) {
                log.push(write);
            }
        }
    }

    /// The number of the last write.
    pub fn at(&self) -> u64 {
        self.sync();
        self.log.lock().unwrap().last().map_or(0, |(_, number)| *number)
    }

    /// Makes `count` writes.
    pub fn advance(&self, count: u64) {
        for _ in 0..count {
            let next = self.at() + 1;
            self.log.lock().unwrap().push((self.id, next));
        }
    }

    pub fn wrote(&self) -> Vec<String> {
        self.writes.lock().unwrap().clone()
    }

    /// `gtid_current_pos` and `gtid_binlog_state`.
    fn position(&self) -> (String, String) {
        self.sync();
        let log = self.log.lock().unwrap();
        let last = log.last().map_or(String::new(), |(server, number)| format!("0-{server}-{number}"));
        let mut state: std::collections::BTreeMap<u64, u64> = self.former.lock().unwrap().iter().copied().collect();
        for (server, number) in log.iter().filter(|(server, _)| !self.logs_own_only.load(SeqCst) || *server == self.id) {
            state.insert(*server, *number);
        }
        (last, state.iter().map(|(server, number)| format!("0-{server}-{number}")).collect::<Vec<_>>().join(","))
    }
}

/// A connection to a [`FakeDb`].
pub struct Wire {
    pub db: Arc<FakeDb>,
    pub admin: bool,
}

fn rows(names: &[&str], cells: Vec<Vec<String>>) -> QueryResult {
    let columns = names.iter().map(|name| Column { name: (*name).to_string(), org_name: String::new(), sql_type: String::new() }).collect();
    QueryResult { columns, rows: cells.into_iter().map(|row| row.into_iter().map(BindValue::Text).collect()).collect(), ..QueryResult::empty_ok(0, None) }
}

fn one(cells: &[&str]) -> QueryResult {
    rows(&[], vec![cells.iter().map(|cell| (*cell).to_string()).collect()])
}

impl SqlBackend for Wire {
    fn kind(&self) -> BackendKind {
        BackendKind::MySql
    }

    fn check(&self) -> Result<(), RelayError> {
        self.execute("SELECT 1", &[], 1).map(|_| ())
    }

    fn prepare(&self, _sql: &str) -> Result<(), RelayError> {
        Ok(())
    }

    fn execute(&self, sql: &str, _args: &[BindValue], _row_cap: usize) -> Result<QueryResult, RelayError> {
        let db = &self.db;
        let rights = self.admin || db.site_is_admin.load(SeqCst);
        let closed = if db.read_only.load(SeqCst) { "1" } else { "0" };
        if db.down.load(SeqCst) {
            return Err(RelayError::Io("connection refused".to_string()));
        }
        match sql {
            "SELECT VERSION()" => return Ok(one(&["11.4.14-MariaDB-log"])),
            "SHOW GRANTS" => return Ok(one(&[if db.site_is_admin.load(SeqCst) { "GRANT ALL PRIVILEGES ON *.* TO `shop`@`%` IDENTIFIED BY PASSWORD '*45EA'" } else { "GRANT ALL PRIVILEGES ON `shop`.* TO `shop`@`%`" }])),
            _ => {}
        }
        if sql.contains("gtid_current_pos") {
            let (last, state) = db.position();
            return Ok(one(&[&last, &state, &last, closed]));
        }
        if sql.contains("wsrep_ready") {
            let member = db.member.load(SeqCst);
            return Ok(rows(&[], vec![vec!["wsrep_ready".to_string(), if member { "ON" } else { "OFF" }.to_string()], vec!["wsrep_cluster_status".to_string(), if member { "Primary" } else { "non-Primary" }.to_string()]]));
        }
        if sql.starts_with("SET GLOBAL") || sql.contains("SLAVE") {
            if !rights {
                return Err(RelayError::Backend("MySQL error 1227: denied".to_string()));
            }
            match sql {
                "SET GLOBAL read_only = ON" => db.read_only.store(true, SeqCst),
                "SET GLOBAL read_only = OFF" => {
                    if !db.stays_closed.load(SeqCst) {
                        db.read_only.store(false, SeqCst);
                    }
                }
                "STOP ALL SLAVES" => db.follows.store(false, SeqCst),
                "START ALL SLAVES" => db.follows.store(db.source.lock().unwrap().is_some(), SeqCst),
                "SHOW ALL SLAVES STATUS" => {
                    if db.mute.load(SeqCst) {
                        return Err(RelayError::Timeout("no answer in time".to_string()));
                    }
                    if let Some(other) = db.wakes.lock().unwrap().take() {
                        other.down.store(false, SeqCst);
                    }
                    if db.source.lock().unwrap().is_none() {
                        return Ok(rows(&["Connection_name"], Vec::new()));
                    }
                    let mut waiting = db.waiting.lock().unwrap();
                    let half = usize::from(db.half_a_write.load(SeqCst));
                    let state = if waiting.is_empty() || db.has_workers.load(SeqCst) { "Slave has read all relay log; waiting for more updates" } else { "Reading event from the relay log" };
                    let names = ["Connection_name", "Master_Log_File", "Read_Master_Log_Pos", "Relay_Master_Log_File", "Exec_Master_Log_Pos", "Slave_SQL_Running", "Slave_SQL_Running_State", "Gtid_IO_Pos", "Using_Gtid"];
                    let gtid = |write: Option<&(u64, u64)>| if db.by_place.load(SeqCst) { String::new() } else { write.map_or(String::new(), |(server, number)| format!("0-{server}-{number}")) };
                    let applied = db.log.lock().unwrap().iter().rev().find(|(server, _)| *server != db.id).copied();
                    let (received, using) = (gtid(waiting.last().or(applied.as_ref())), if db.by_place.load(SeqCst) { "No" } else { "Slave_Pos" }.to_string());
                    let row = vec![db.source_name.lock().unwrap().clone(), "bin.1".to_string(), "900".to_string(), "bin.1".to_string(), (900 - waiting.len() - half).to_string(), "Yes".to_string(), state.to_string(), received, using];
                    if !waiting.is_empty() {
                        let write = waiting.remove(0);
                        db.log.lock().unwrap().push(write);
                    }
                    return Ok(rows(&names, vec![row]));
                }
                other => {
                    // `RESET SLAVE ALL` means the connection without a name.
                    let name = db.source_name.lock().unwrap().clone();
                    let order = if name.is_empty() { "RESET SLAVE ALL".to_string() } else { format!("RESET SLAVE '{name}' ALL") };
                    assert_eq!(other, order);
                    *db.source.lock().unwrap() = None;
                }
            }
            if sql.starts_with("SET GLOBAL") && db.loses_answer.swap(false, SeqCst) {
                return Err(RelayError::Timeout("no answer in time".to_string()));
            }
            return Ok(QueryResult::empty_ok(0, None));
        }
        if sql.starts_with("SELECT") {
            db.reads.fetch_add(1, SeqCst);
            return Ok(one(&[&db.at().to_string()]));
        }
        if db.read_only.load(SeqCst) && !rights {
            return Err(RelayError::Backend("MySQL error 1290: read-only".to_string()));
        }
        if db.conflicts.fetch_sub(usize::from(db.conflicts.load(SeqCst) > 0), SeqCst) > 0 {
            return Err(RelayError::Backend("MySQL error 1213: Deadlock found".to_string()));
        }
        db.writes.lock().unwrap().push(sql.to_string());
        db.advance(1);
        if db.breaks.swap(false, SeqCst) {
            db.down.store(true, SeqCst);
            return Err(RelayError::Io("connection reset".to_string()));
        }
        Ok(QueryResult::empty_ok(1, None))
    }
}

/// `count` servers called `db1`, `db2`, ...: the first is the primary, the others are closed and follow it.
pub fn followers(count: usize) -> (Vec<Arc<FakeDb>>, Topology) {
    let head = Arc::new(FakeDb { id: 1, ..FakeDb::default() });
    let mut servers = vec![Arc::clone(&head)];
    for at in 1..count {
        let replica = FakeDb { id: at as u64 + 1, ..FakeDb::default() };
        replica.read_only.store(true, SeqCst);
        replica.follows.store(true, SeqCst);
        *replica.source.lock().unwrap() = Some(Arc::clone(&head));
        servers.push(Arc::new(replica));
    }
    let nodes = (0..count).map(|at| Node { role: if at == 0 { Role::Primary } else { Role::Replica }, ..Node::new(&format!("db{}", at + 1), &format!("mock://{at}"), "DB") }).collect();
    (servers, Topology { kind: Kind::Replicas, nodes, ..Topology::default() })
}

fn wires(servers: &[Arc<FakeDb>], admin: bool) -> Connect {
    let servers = servers.to_vec();
    Box::new(move |node, _| {
        let at: usize = node.address.trim_start_matches("mock://").parse().unwrap();
        Ok(Arc::new(Wire { db: Arc::clone(&servers[at]), admin }) as Arc<dyn SqlBackend>)
    })
}

/// Connections of the user of the site.
pub fn connect(servers: &[Arc<FakeDb>]) -> Connect {
    wires(servers, false)
}

/// Connections of an administrator.
pub fn connect_admin(servers: &[Arc<FakeDb>]) -> Connect {
    wires(servers, true)
}

pub fn still(servers: &[Arc<FakeDb>], topology: &Topology) -> Router {
    let router = Router::still(topology.clone(), None, connect(servers)).unwrap();
    router.look_at_all();
    router
}
