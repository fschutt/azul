//! Every statement that a server sends to the control database, by its name.
//!
//! The store says "the rows of these buckets", and the rows program knows the SQL for it. A store that
//! somebody took over can ask these questions again. It cannot write one of its own, for example
//! `select * from accounts`.
//!
//! A server also reports about itself: its state, its events, its disks. The number of the server is an
//! argument there, and [`Own`] says which one. The rows program takes only its own number there, so no
//! server reports for another one. The statements of the leader (the use of a block, the daily fold of
//! the events) name the block or the servers of it, and the program does not know who leads. There the
//! signatures of the rows count, as before.
//!
//! A new statement of the store gets a line here. Without it the store refuses its own statement, and
//! `every_statement_in_the_source_is_on_the_list` is red.

use azlin_proto::control::DB_NOW_SQL;
use azlin_proto::hrana::{Stmt, Value};
use azlin_proto::restore_latch as latch;
use serde::{Deserialize, Serialize};

/// Where a list of numbers stands in a text: `where id in ({ids})`.
const IDS: &str = "{ids}";
/// Where a list of arguments stands in a text: `where id in ({marks})`, which is sent as `(?, ?)`.
const MARKS: &str = "{marks}";

/// Which argument of a statement is the number of the server that sends it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Own {
    /// The one with this index.
    Arg(usize),
    /// The statement is about no single server.
    Nobody,
    /// The suites create and delete buckets with it. Only a test build sends it.
    TestBuild,
}

macro_rules! statements {
    ($($(#[$doc:meta])* $name:ident, $own:expr, $text:expr;)+) => {
        /// A statement of the list.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum Statement { $($(#[$doc])* $name,)+ }

        impl Statement {
            /// All of them.
            pub const ALL: &'static [Statement] = &[$(Statement::$name,)+];

            /// Which argument is the number of the server that sends it.
            #[must_use]
            pub fn own(self) -> Own {
                match self { $(Statement::$name => $own,)+ }
            }

            /// Its text, with a sign where a list goes in.
            fn text(self) -> String {
                match self { $(Statement::$name => String::from($text),)+ }
            }
        }
    };
}

statements! {
    // the poll
    Generations, Own::Nobody, "select * from master_generations order by gen";
    OwnRow, Own::Arg(0), "select * from nodes where id = ?";
    BlockRow, Own::Nobody, "select * from blocks where id = ?";
    BlockServers, Own::Nobody, "select * from nodes where block_id = ? order by slot";
    BlockKey, Own::Arg(1), "select sealed_key from block_keys where block_id = ? and node_id = ?";
    BlockSecrets, Own::Nobody, "select * from block_secrets where block_id in ({ids}) and not_after > ?";
    Buckets, Own::Nobody, "select * from buckets where block_id in ({ids})";
    Revocations, Own::Nobody, "select revocations.* from revocations join buckets on buckets.name = 'd-' || substr(revocations.drive, 3) where revocations.created_at > ? and (buckets.block_id in ({ids}) or exists (select 1 from node_config where node_config.key = 'bucket_move:' || buckets.name and node_config.value like ?))";
    AccessKeys, Own::Nobody, "select access_keys.* from access_keys join buckets on buckets.name = access_keys.bucket where buckets.block_id in ({ids}) and access_keys.expires_at > ?";
    LinkBlocks, Own::Nobody, "select link_blocks.* from link_blocks join buckets on buckets.name = link_blocks.bucket where buckets.block_id in ({ids}) and (link_blocks.lifted_at is null or link_blocks.lifted_at > ?)";
    Certificates, Own::Nobody, "select * from tls_certs where block_id = ?";
    Settings, Own::Nobody, "select * from node_config";
    /// The buckets of a move: those that went away from this block, and those that come to it.
    MovedBuckets, Own::Nobody, "select buckets.* from buckets join node_config on node_config.key = 'bucket_move:' || buckets.name where node_config.value like ? and buckets.block_id not in ({ids})";
    OtherBlocks, Own::Nobody, "select * from blocks where id in ({ids})";
    OtherBlockKeys, Own::Arg(0), "select block_id, sealed_key from block_keys where node_id = ? and block_id in ({ids})";
    DomainCertificates, Own::Nobody, "select * from tls_domain_certs where block_id = ?";
    ShareGrants, Own::Nobody, "select share_grants.* from share_grants join buckets on buckets.name = share_grants.bucket where buckets.block_id in ({ids})";
    FrozenBytes, Own::Nobody, "select bucket_frozen.bucket as bucket, bucket_frozen.sealed as sealed, bucket_frozen.at as at, bucket_frozen.node_id as node_id, bucket_frozen.sig as sig from bucket_frozen join buckets on buckets.name = bucket_frozen.bucket where buckets.block_id in ({ids})";
    /// The keys of the blocks once more, at the end of a poll.
    BlockKeysNow, Own::Nobody, "select id, box_pubkey from blocks where id in ({ids})";
    /// The other servers that the map of the cluster lists.
    MapServers, Own::Nobody, "select * from nodes where block_id != ? and id in ({ids})";
    MapKeys, Own::Nobody, format!("select * from map_keys order by gen limit {}", crate::s3d::map::MAX_KEY_ROWS);
    Maps, Own::Nobody, crate::s3d::map::poll_maps_sql();
    PriceLists, Own::Nobody, crate::s3d::map::prices::LISTS_SQL;
    PriceChanges, Own::Nobody, crate::s3d::map::prices::CHANGES_SQL;
    /// What the operator has signed about keys and accounts. The leader of the metadata group brings it into the registry.
    KeyEnds, Own::Nobody, "select rowid as at, substr(key, 1, 8) as about, substr(text, 1, 16385) as text from key_ends where rowid > ? order by rowid limit 500";
    AccountOrders, Own::Nobody, "select rowid as at, substr(account, 1, 8) || ' ' || substr(number, 1, 20) as about, substr(text, 1, 16385) as text from account_orders where rowid > ? order by rowid limit 500";

    // releases
    ActiveImages, Own::Nobody, "select i.id, i.image_slug, i.version, i.manifest from images i join image_profiles p on p.image_id = i.id where p.slug = ? and i.arch = ? and i.state = 'active'";
    ImageSignatures, Own::Nobody, "select sig from image_sigs where image_id = ?";
    ImageApprovals, Own::Nobody, "select approval_text from image_approvals where image_id = ?";
    ApproverLists, Own::Nobody, "select seq, doc, sigs from approver_sets order by seq";
    ReleaseBlobs, Own::Nobody, format!("select seq, bytes from release_blobs where version = ? and target = ? and seq >= ? order by seq limit {}", azlin_proto::release::BLOB_ROWS_PER_READ);

    // what this server reports about itself
    Status, Own::Arg(0), "insert into node_status(node_id, release, role, term, applied_index, missing_pieces, repair_bytes_left, repair_rate, repair_eta, last_scrub_at, disk_used, disk_total, started_at, ready, reported_at, failed_disks) values(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16) on conflict(node_id) do update set release=excluded.release, role=excluded.role, term=excluded.term, applied_index=excluded.applied_index, missing_pieces=excluded.missing_pieces, repair_bytes_left=excluded.repair_bytes_left, repair_rate=excluded.repair_rate, repair_eta=excluded.repair_eta, last_scrub_at=excluded.last_scrub_at, disk_used=excluded.disk_used, disk_total=excluded.disk_total, started_at=excluded.started_at, ready=excluded.ready, reported_at=excluded.reported_at, failed_disks=excluded.failed_disks";
    Received, Own::Arg(1), format!("update node_status set reported_at = ?1, received_at = {DB_NOW_SQL} where node_id = ?2");
    /// What it says about itself, with its signature.
    Word, Own::Arg(2), azlin_proto::server_word::store_sql();
    TokenUntil, Own::Arg(1), "update node_status set token_until = ?1 where node_id = ?2";
    Conditions, Own::Arg(1), "update node_status set conditions = ?1 where node_id = ?2";
    RaftProtocol, Own::Arg(1), "update node_status set raft_protocol = ?1 where node_id = ?2";
    MapEpoch, Own::Arg(2), "update node_status set map_epoch = ?1, map_hash = ?2 where node_id = ?3";
    GroupHealth, Own::Arg(1), "update node_status set pg_health = ?1 where node_id = ?2";
    Event, Own::Arg(0), format!("insert into node_events(node_id, at, level, kind, message, count, received_at) select ?1, ?2, ?3, ?4, ?5, ?6, {DB_NOW_SQL} where not exists (select 1 from node_events where node_id = ?1 and at = ?2 and level = ?3 and kind = ?4 and message = ?5 and count = ?6)");
    DiskHealth, Own::Arg(0), format!("insert or replace into disk_health(node_id, disk, at, healthy, reallocated, pending, temp_c, power_on_hours, io_errors, received_at) values(?1,?2,?3,?4,?5,?6,?7,?8,?9,{DB_NOW_SQL})");
    DiskState, Own::Arg(0), "insert into disk_states (node_id, disk_tag, lifecycle, updated_at, body, sig) values (?, ?, ?, ?, ?, ?) on conflict(node_id, disk_tag) do update set lifecycle = excluded.lifecycle, updated_at = excluded.updated_at, body = excluded.body, sig = excluded.sig";
    BurnIn, Own::Arg(1), "insert into burnin_records (run_id, node_id, disk_tag, result, started_at, finished_at, body_sealed, sig) values (?, ?, ?, ?, ?, ?, ?, ?) on conflict(run_id) do nothing";
    Inventory, Own::Arg(0), "insert into node_inventory (node_id, reported_at, body, serials_sealed, sig) values (?, ?, ?, ?, ?) on conflict(node_id) do update set reported_at = excluded.reported_at, body = excluded.body, serials_sealed = excluded.serials_sealed, sig = excluded.sig";

    // its certificate and its token
    AskCertificate, Own::Arg(0), "insert into tls_requests(node_id, csr_pem, key_sha256, names, created_at, sig) values(?,?,?,?,?,?) on conflict(node_id) do update set csr_pem = excluded.csr_pem, key_sha256 = excluded.key_sha256, names = excluded.names, created_at = excluded.created_at, sig = excluded.sig";
    OwnCertificate, Own::Arg(0), "select * from tls_node_certs where node_id = ?";
    NewToken, Own::Arg(0), "select sealed, not_after from node_tokens where node_id = ? order by not_after desc limit 1";

    // what the leader reports about its block
    BlockStats, Own::Nobody, format!("insert or replace into block_stats(block_id, at, stored_bytes, objects, garbage_bytes, requests, errors, p50_ms, p99_ms) values(?1, {DB_NOW_SQL}, ?2, ?3, ?4, ?5, ?6, ?7, ?8)");
    QuotaUsage, Own::Nobody, format!("insert or replace into quota_usage(block_id, at, quota_bytes, buckets, stored_bytes, received_at) values(?1,?2,?3,?4,?5,{DB_NOW_SQL})");
    BucketFill, Own::Nobody, format!("insert or replace into bucket_fill(block_id, bucket, at, sealed, received_at) values(?1,?2,?3,?4,{DB_NOW_SQL})");
    /// The bytes of a bucket when it became read-only. The row has the signature of this server.
    Freeze, Own::Arg(3), "insert or ignore into bucket_frozen(bucket, sealed, at, node_id, sig) values(?1, ?2, ?3, ?4, ?5)";
    Thaw, Own::Nobody, "delete from bucket_frozen where bucket = ?1";
    CanaryRun, Own::Nobody, format!("insert or replace into canary_runs (at, bucket, ok, written, verified, lost, wrong, unreadable, detail, received_at) values ({DB_NOW_SQL}, ?, ?, ?, ?, ?, ?, ?, ?, {DB_NOW_SQL})");
    OldCanaryRuns, Own::Nobody, format!("delete from canary_runs where at < {DB_NOW_SQL} - ?");

    // the restores that somebody asked for
    DatabaseClock, Own::Nobody, latch::db_now_stmt().sql;
    RestoresFirst, Own::Nobody, restores(None);
    RestoresNext, Own::Nobody, restores(Some(&latch::Position { stamp: Value::Null, kind: String::new(), id_prefix: Vec::new() }));
    RestoreReport, Own::Arg(4), latch::REPORT_SQL;
    RestoreRuns, Own::Arg(0), latch::RUNNING_REPORT_SQL;

    // the daily fold of the reports
    OldEvents, Own::Nobody, format!("select id, node_id, at, level, kind, message, count from node_events where node_id in ({IDS}) and at < ? order by at, id limit {}", crate::s3d::compaction::BATCH);
    KeepArchive, Own::Nobody, "insert or replace into event_archives(block_id, day, object_key, bytes, events) values(?,?,?,?,?)";
    FoldEvents, Own::Nobody, "insert into event_rollups(day, node_id, level, kind, count, first_at, last_at, sample) values(?,?,?,?,?,?,?,?) on conflict(day, node_id, level, kind) do update set count = count + excluded.count, first_at = min(first_at, excluded.first_at), last_at = max(last_at, excluded.last_at)";
    DropEvents, Own::Nobody, "delete from node_events where id in ({ids})";
    OldStats, Own::Nobody, format!("select at, stored_bytes, objects, garbage_bytes, requests, errors, p99_ms from block_stats where block_id = ? and at < ? and at > ? order by at limit {}", crate::s3d::compaction::PAGE);
    FoldStats, Own::Nobody, "insert into stats_rollups(block_id, period, at, stored_bytes, objects, garbage_bytes, requests, errors, p99_ms_max) values(?,?,?,?,?,?,?,?,?) on conflict(block_id, period, at) do update set stored_bytes = (stored_bytes + excluded.stored_bytes) / 2, objects = (objects + excluded.objects) / 2, garbage_bytes = (garbage_bytes + excluded.garbage_bytes) / 2, requests = requests + excluded.requests, errors = errors + excluded.errors, p99_ms_max = max(p99_ms_max, excluded.p99_ms_max)";
    DropStats, Own::Nobody, "delete from block_stats where block_id = ? and at < ? and at <= ?";
    DropHours, Own::Nobody, "delete from stats_rollups where block_id = ? and period = 'hour' and at < ?";
    OldDiskHealth, Own::Nobody, format!("select rowid as rid, node_id, disk, at, healthy, reallocated, pending, temp_c, power_on_hours, io_errors from disk_health where node_id in ({IDS}) and at < ? and rowid > ? order by rowid limit {}", crate::s3d::compaction::PAGE);
    FoldDiskHealth, Own::Nobody, "insert into disk_health_daily(day, node_id, disk, healthy, reallocated, pending, temp_c_max, power_on_hours, io_errors) values(?,?,?,?,?,?,?,?,?) on conflict(day, node_id, disk) do update set healthy = min(healthy, excluded.healthy), reallocated = max(reallocated, excluded.reallocated), pending = max(pending, excluded.pending), temp_c_max = max(temp_c_max, excluded.temp_c_max), power_on_hours = max(power_on_hours, excluded.power_on_hours), io_errors = max(io_errors, excluded.io_errors)";
    DropDiskHealth, Own::Nobody, "delete from disk_health where node_id in ({ids}) and at < ? and rowid <= ?";
    OldArchives, Own::Nobody, "select object_key from event_archives where block_id = ? and day < ?";
    DropEventDays, Own::Nobody, "delete from event_rollups where node_id in ({ids}) and day < ?";
    DropArchives, Own::Nobody, "delete from event_archives where block_id = ? and day < ?";

    // the copy of old files at another provider
    StagedBundles, Own::Nobody, "select object_key from cold_bundle_bodies limit 100";
    StagedBundle, Own::Nobody, "select body, index_json from cold_bundle_bodies where object_key = ?";
    DropStagedBundle, Own::Nobody, "delete from cold_bundle_bodies where object_key = ?";
    BundleUploaded, Own::Nobody, "update cold_bundles set uploaded_at = ? where object_key = ?";
    BundlesUntil, Own::Nobody, "select max(exported_until) as t from cold_bundles where block_id = ?";
    KeepBundle, Own::Nobody, "insert or replace into cold_bundles(block_id, day, object_key, target, bytes, pieces, exported_until, created_at, uploaded_at) values(?,?,?,?,?,?,?,?,?)";

    // the suites
    TestBucket, Own::TestBuild, "insert or replace into buckets(name, block_id, quota_bytes, read_only, canary, retention_days, created_at, deleted_at) values(?,?,?,0,0,14,?,null)";
    DropTestBucket, Own::TestBuild, "update buckets set deleted_at = ? where name = ?";
}

/// A page of the asked-for restores, for as many blocks as the leader has.
fn restores(after: Option<&latch::Position>) -> String {
    latch::page_stmt(Some(&[0]), after, latch::PageClock::Database)
        .sql
        .replace("b.block_id in (?)", &format!("b.block_id in ({MARKS})"))
}

/// What goes in where a text has a sign.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum List {
    /// These numbers, as text.
    Numbers(Vec<i64>),
    /// So many arguments.
    Marks(u16),
}

/// A piece of a text.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Piece {
    Words(String),
    Numbers,
    Marks,
}

/// The texts of the list, read once.
#[derive(Debug)]
pub struct Texts {
    texts: Vec<(Statement, Vec<Piece>)>,
}

impl Default for Texts {
    fn default() -> Texts {
        Texts::new()
    }
}

impl Texts {
    #[must_use]
    pub fn new() -> Texts {
        let texts = Statement::ALL
            .iter()
            .map(|statement| (*statement, pieces(&statement.text())))
            .collect();
        Texts { texts }
    }

    /// The statement that `sql` is, and what stands in its lists. None: it is not on the list.
    #[must_use]
    pub fn find(&self, sql: &str) -> Option<(Statement, Vec<List>)> {
        self.texts
            .iter()
            .find_map(|(statement, pieces)| Some((*statement, lists_of(pieces, sql)?)))
    }

    /// The text of `statement` with `lists`. None: they do not fit it.
    #[must_use]
    pub fn sql(&self, statement: Statement, lists: &[List]) -> Option<String> {
        let (_, pieces) = self.texts.iter().find(|(name, _)| *name == statement)?;
        let mut lists = lists.iter();
        let mut sql = String::new();
        for piece in pieces {
            match piece {
                Piece::Words(words) => sql.push_str(words),
                Piece::Numbers => match lists.next()? {
                    List::Numbers(numbers) => {
                        let numbers: Vec<String> = numbers.iter().map(i64::to_string).collect();
                        sql.push_str(&numbers.join(","));
                    }
                    List::Marks(_) => return None,
                },
                Piece::Marks => match lists.next()? {
                    List::Marks(many) => sql.push_str(&vec!["?"; usize::from(*many)].join(", ")),
                    List::Numbers(_) => return None,
                },
            }
        }
        lists.next().is_none().then_some(sql)
    }
}

fn pieces(text: &str) -> Vec<Piece> {
    let mut found = Vec::new();
    let mut rest = text;
    loop {
        let next = [(IDS, Piece::Numbers), (MARKS, Piece::Marks)]
            .into_iter()
            .filter_map(|(sign, piece)| Some((rest.split_once(sign)?, piece)))
            .min_by_key(|((before, _), _)| before.len());
        let Some(((before, after), piece)) = next else {
            found.push(Piece::Words(rest.to_string()));
            return found;
        };
        found.push(Piece::Words(before.to_string()));
        found.push(piece);
        rest = after;
    }
}

/// The lists of `sql`, when it has the words of `pieces`.
fn lists_of(pieces: &[Piece], sql: &str) -> Option<Vec<List>> {
    let mut lists = Vec::new();
    let mut rest = sql;
    for piece in pieces {
        match piece {
            Piece::Words(words) => rest = rest.strip_prefix(words.as_str())?,
            Piece::Numbers => {
                let (list, after) = rest.split_at(rest.find(')')?);
                let numbers = match list {
                    "" => Vec::new(),
                    list => list
                        .split(',')
                        .map(|number| number.parse().ok())
                        .collect::<Option<Vec<i64>>>()?,
                };
                lists.push(List::Numbers(numbers));
                rest = after;
            }
            Piece::Marks => {
                let (list, after) = rest.split_at(rest.find(')')?);
                let marks = match list {
                    "" => 0,
                    list if list.split(", ").all(|mark| mark == "?") => list.split(", ").count(),
                    _ => return None,
                };
                lists.push(List::Marks(u16::try_from(marks).ok()?));
                rest = after;
            }
        }
    }
    rest.is_empty().then_some(lists)
}

/// One statement of a question, by its name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub statement: Statement,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lists: Vec<List>,
    /// The arguments, each as the database takes it ([`Value::to_json`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<serde_json::Value>,
}

/// Why a statement is not sent.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    #[error("this statement is not on the list of what a server sends: {0}")]
    NotOnTheList(String),
    #[error("{0:?} is sent by a test build only")]
    OnlyInTests(Statement),
    #[error("{0:?} is about this server and names another one")]
    AnotherServer(Statement),
    #[error("{0:?} does not come with the lists and the arguments it has")]
    DoesNotFit(Statement),
}

impl Step {
    /// `stmt` by its name.
    ///
    /// # Errors
    /// [`Refused::NotOnTheList`].
    pub fn of(texts: &Texts, stmt: &Stmt) -> Result<Step, Refused> {
        let (statement, lists) = texts.find(&stmt.sql).ok_or_else(|| {
            let begin: Vec<&str> = stmt.sql.split_whitespace().take(12).collect();
            Refused::NotOnTheList(begin.join(" "))
        })?;
        Ok(Step {
            statement,
            lists,
            args: stmt.args.iter().map(Value::to_json).collect(),
        })
    }

    /// The statement that goes to the database, for the server `node_id`.
    ///
    /// # Errors
    /// The step does not fit its statement, names another server, or is for the suites and this build
    /// has none of them (`tests`).
    pub fn stmt(&self, texts: &Texts, node_id: u64, tests: Tests) -> Result<Stmt, Refused> {
        let not_fitting = || Refused::DoesNotFit(self.statement);
        let args = self
            .args
            .iter()
            .map(Value::try_from_json)
            .collect::<Option<Vec<Value>>>()
            .ok_or_else(not_fitting)?;
        match self.statement.own() {
            Own::Nobody => {}
            Own::Arg(at) => match (args.get(at), i64::try_from(node_id)) {
                (Some(Value::Integer(named)), Ok(own)) if *named == own => {}
                (Some(_) | None, Ok(_) | Err(_)) => {
                    return Err(Refused::AnotherServer(self.statement))
                }
            },
            Own::TestBuild => match tests {
                Tests::Allowed => {}
                Tests::No => return Err(Refused::OnlyInTests(self.statement)),
            },
        }
        let sql = texts
            .sql(self.statement, &self.lists)
            .ok_or_else(not_fitting)?;
        Ok(Stmt::new(sql, args))
    }
}

/// Whether the statements of the suites are sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tests {
    Allowed,
    No,
}

#[cfg(test)]
#[path = "statement_test.rs"]
mod tests;
