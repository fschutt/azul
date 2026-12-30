//! The leader's restore loop after ARCH31-4R (ARCH29 9.11): `restore_pass` through the production path, over a control database of
//! SQLite (control.sql, the statements the node sends) and a real state machine (`MetaDb`). Each test names the property it keeps
//! (P-A a signed restore request is answered whatever a node writes into the database; P-B a round's work is bounded by what it asks
//! for, never by the size of a table a node can fill; P-C the poll never reads a node's word: the leader's report is signed) and the
//! architecture section that keeps it (`planning/architecture.md` 2.17, S43, 4.1).

use super::*;
use azlin_proto::hrana::{Rows, Stmt, Value};
use azlin_proto::keys::HasStoreKeys;
use azlin_proto::master::{evaluate, GenerationRow, MasterKey, Pin};
use azlin_proto::nodesig::NodeSigned;
use azlin_proto::raft::{ObjectMeta, QuotaCheck, StoredBytes};
use std::cell::{Cell, RefCell};

fn proposed(id: [u8; 16], req: RaftRequest) -> RaftRequest {
    RaftRequest::Proposed {
        id,
        from: 0,
        at: 0,
        inner: Box::new(req),
    }
}

fn param(v: &Value) -> rusqlite::types::Value {
    match v {
        Value::Integer(i) => rusqlite::types::Value::Integer(*i),
        Value::Float(f) => rusqlite::types::Value::Real(*f),
        Value::Text(t) => rusqlite::types::Value::Text(t.clone()),
        Value::Blob(b) => rusqlite::types::Value::Blob(b.clone()),
        Value::Null => rusqlite::types::Value::Null,
    }
}

/// The statement as the control database answers it: every storage class as it is, a refusal as the Hrana error the node would get.
fn control_query(
    db: &rusqlite::Connection,
    stmt: &Stmt,
) -> Result<Rows, azlin_proto::hrana::HranaError> {
    use azlin_proto::hrana::HranaError;
    let refused = |e: rusqlite::Error| HranaError::Stmt(e.to_string(), stmt.sql.clone());
    let mut q = db.prepare(&stmt.sql).map_err(refused)?;
    let cols: Vec<String> = q.column_names().map(String::from).collect();
    let rows = q
        .query_map(
            rusqlite::params_from_iter(stmt.args.iter().map(param)),
            |r| {
                (0..cols.len())
                    .map(|i| {
                        Ok(match r.get_ref(i)? {
                            rusqlite::types::ValueRef::Null => Value::Null,
                            rusqlite::types::ValueRef::Integer(n) => Value::Integer(n),
                            rusqlite::types::ValueRef::Real(f) => Value::Float(f),
                            rusqlite::types::ValueRef::Text(t) => Value::Text(
                                std::str::from_utf8(t)
                                    .map_err(|e| rusqlite::Error::Utf8Error(i, e))?
                                    .to_string(),
                            ),
                            rusqlite::types::ValueRef::Blob(b) => Value::Blob(b.to_vec()),
                        })
                    })
                    .collect::<rusqlite::Result<Vec<Value>>>()
            },
        )
        .map_err(refused)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(refused)?;
    Ok(Rows {
        cols,
        rows,
        ..Default::default()
    })
}

/// One run of the loop: the pages it proposed (their request ids) and what it wrote.
struct Run {
    ids: Vec<[u8; 16]>,
    writes: Vec<(String, &'static str, Vec<Value>)>,
}

impl Run {
    fn reports(&self, sql: &str) -> usize {
        self.writes.iter().filter(|(_, s, _)| *s == sql).count()
    }
}

struct Bed {
    db: RefCell<crate::s3d::meta::db::MetaDb>,
    index: Cell<u64>,
    master: MasterKey,
    trust: azlin_proto::master::Trust,
    seed: azlin_proto::keys::Seed,
    t: i64,
    control: rusqlite::Connection,
    /// Seconds added to the control database's clock when the loop asks for it (`db_now_stmt`): a leader that has led for hours.
    skew: Cell<i64>,
    /// The leader's replica cannot be read (`restore_ran` fails).
    unreadable: Cell<bool>,
    /// The control database answers no statement but its clock (a page that cannot be read).
    page_down: Cell<bool>,
}

const NODE: u64 = 4;

impl Bed {
    fn with_schema(schema: &str) -> Bed {
        use crate::s3d::meta::db::MetaDb;
        let t = azlin_proto::time::unix_now();
        let master = MasterKey::new(0, [7; 32]);
        let trust = evaluate(
            &[Pin::parse_anchor(&master.anchor()).unwrap()],
            &[],
            &[GenerationRow::root(&master, t - 3600)],
        );
        let control = rusqlite::Connection::open_in_memory().unwrap();
        control.execute_batch(schema).unwrap();
        control
            .execute(
                "insert into blocks(id, name, endpoint, box_pubkey, created_at) values (1, 'b1', 'http://x', 'k', 0)",
                [],
            )
            .unwrap();
        control
            .execute(
                "insert into buckets(name, block_id, quota_bytes, created_at) values ('b', 1, 100, 0)",
                [],
            )
            .unwrap();
        let bed = Bed {
            db: RefCell::new(MetaDb::open_memory().unwrap()),
            index: Cell::new(0),
            master,
            trust,
            seed: azlin_proto::keys::Seed([9; 32]),
            t,
            control,
            skew: Cell::new(0),
            unreadable: Cell::new(false),
            page_down: Cell::new(false),
        };
        for k in ["p/a", "p/b", "p/c", "q/x"] {
            bed.apply(RaftRequest::Put {
                bucket: "b".into(),
                key: k.into(),
                meta: ObjectMeta {
                    size: azlin_proto::units::ByteSize::new(10),
                    etag: "e".into(),
                    created_at: 1,
                    ..Default::default()
                },
                if_match: None,
                if_none_match_any: false,
                quota: QuotaCheck::Enforce(StoredBytes(u64::MAX)),
            });
            bed.apply(RaftRequest::Delete {
                bucket: "b".into(),
                key: k.into(),
                at: t - 10,
                if_match: None,
            });
        }
        bed
    }

    fn new() -> Bed {
        Bed::with_schema(azlin_proto::schema::CTL_SET)
    }

    fn apply(&self, req: RaftRequest) -> RaftResponse {
        use crate::s3d::meta::db::MetaDb;
        self.index.set(self.index.get() + 1);
        let mut db = self.db.borrow_mut();
        let tx = db.conn.transaction().unwrap();
        let r = MetaDb::apply(&tx, self.index.get(), &req).unwrap();
        tx.commit().unwrap();
        r
    }

    fn live(&self, key: &str) -> i64 {
        self.db
            .borrow()
            .conn
            .query_row(
                "select count(*) from objects where bucket='b' and key=?1 and deleted_at is null",
                [key],
                |r| r.get(0),
            )
            .unwrap()
    }

    /// A signed request `id` of `prefix`, `as_of` just before it, made `ago` seconds before now, as the token server queues it.
    fn queue(&self, id: &str, prefix: &str, ago: i64) {
        let insert = azlin_proto::rowsig::restore_insert(
            &self.master,
            id,
            "b",
            prefix,
            self.t - ago - 15,
            self.t - ago,
        );
        self.control
            .execute(
                &insert.sql,
                rusqlite::params_from_iter(insert.args.iter().map(param)),
            )
            .unwrap();
    }

    fn request(&self, id: &str) -> Request {
        self.control
            .query_row(
                "select bucket, prefix, as_of, requested_at from restore_requests where id = ?1",
                [id],
                |r| {
                    Ok(Request {
                        id: id.to_string(),
                        bucket: r.get(0)?,
                        prefix: r.get(1)?,
                        as_of: r.get(2)?,
                        requested_at: azlin_proto::units::UnixSecs::new(r.get(3)?),
                    })
                },
            )
            .unwrap()
    }

    /// The word a node token may write over a request.
    fn word(&self, id: &str, word: &str) {
        self.control
            .execute(
                "update restore_requests set status = ?1 where id = ?2",
                rusqlite::params![word, id],
            )
            .unwrap();
    }

    /// A latch row of `id` the token server wrote and a token master signed.
    fn latch(&self, id: &str, status: rl::ReportStatus) {
        let request = self.request(id);
        let mut o = rl::Outcome {
            request_id: id.to_string(),
            status,
            done_at: status
                .terminal()
                .then_some(azlin_proto::units::UnixSecs::new(self.t)),
            objects: status.terminal().then_some(7),
            error: None,
            node_id: i64::try_from(NODE).unwrap(),
            report_sig: "A".repeat(azlin_proto::keys::ed::SIG_B64_LEN),
            latched_at: azlin_proto::units::UnixSecs::new(self.t),
            sig: None,
        };
        o.sig = Some(
            self.master
                .sign_row(&rl::outcome_msg(&o, &rl::request_digest(&request))),
        );
        self.control
            .execute(
                rl::OUTCOME_INSERT_SQL,
                rusqlite::params![
                    o.request_id,
                    o.status.as_str(),
                    o.done_at.map(azlin_proto::units::UnixSecs::get),
                    o.objects,
                    o.error,
                    o.node_id,
                    o.report_sig,
                    o.latched_at.get(),
                    o.sig
                ],
            )
            .unwrap();
    }

    /// One round of the loop at `now`. `fail_after`: the proposals fail after that many (a leader that stopped half way);
    /// `leader_clock`: the leader's own clock for the round (it decides nothing).
    async fn round(
        &self,
        memory: &mut RestoreMemory,
        now: Instant,
        fail_after: Option<usize>,
        leader_clock: i64,
    ) -> Run {
        let ids = RefCell::new(Vec::new());
        let writes = RefCell::new(Vec::new());
        let buckets = vec!["b".to_string()];
        restore_pass(
            RestorePlan { now, memory },
            &[1],
            |stmt| {
                if self.page_down.get() && stmt.sql != rl::db_now_stmt().sql {
                    return std::future::ready(Err(azlin_proto::hrana::HranaError::Http(
                        503,
                        "the control database does not answer".into(),
                    )));
                }
                let mut answer = control_query(&self.control, &stmt);
                // the database's clock, moved by the test: the loop asks it once a stint
                if stmt.sql == rl::db_now_stmt().sql {
                    if let Ok(rows) = &mut answer {
                        if let Some(Value::Integer(n)) =
                            rows.rows.first_mut().and_then(|r| r.first_mut())
                        {
                            *n += self.skew.get();
                        }
                    }
                }
                std::future::ready(answer)
            },
            || async {
                RestoreRound {
                    buckets: &buckets,
                    trust: &self.trust,
                    overlap: 0,
                    speaks: true,
                    t: leader_clock,
                    page_keys: 2,
                    signer: Some((self.seed.store_keys(), NODE)),
                }
            },
            |req, rid| {
                let proposals = ids.borrow().len();
                if fail_after.is_some_and(|n| proposals >= n) {
                    return std::future::ready(Err(NodeError::Unavailable("no leader".into())));
                }
                ids.borrow_mut().push(rid);
                std::future::ready(Ok(self.apply(proposed(rid, req))))
            },
            |sql, values, id| {
                // the leader's write lands in the control database, as it does in production
                self.control
                    .execute(sql, rusqlite::params_from_iter(values.iter().map(param)))
                    .unwrap();
                writes.borrow_mut().push((id, sql, values));
                std::future::ready(())
            },
            |id| {
                std::future::ready(if self.unreadable.get() {
                    Read::Failed("the replica does not answer".into())
                } else {
                    self.db.borrow().restore_ran(&id, PAGES_MAX)
                })
            },
        )
        .await;
        Run {
            ids: ids.into_inner(),
            writes: writes.into_inner(),
        }
    }

    async fn once(&self, memory: &mut RestoreMemory) -> Run {
        self.round(memory, Instant::now(), None, self.t).await
    }

    fn first_page(id: &str) -> [u8; 16] {
        azlin_proto::raft::request_id_of(&restore_page_id(id, None))
    }

    /// Junk rows a node token writes: `n` rows of the shape the token server writes (a signature's length of text no generation made)
    /// at `stamp`, ids `<tag><i>`, the word `done`, a bucket that is one of the leader's or none.
    fn junk(&self, tag: &str, n: usize, stamp: i64, bucket: &str) {
        self.control
            .execute(
                &format!(
                    "with recursive c(i) as (select 1 union all select i + 1 from c where i < {n}) \
                     insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, sig) \
                     select '{tag}' || printf('%06d', i), '{bucket}', 'p/', 1, {stamp}, 'done', '{}' from c",
                    "A".repeat(azlin_proto::keys::ed::SIG_B64_LEN)
                ),
                [],
            )
            .unwrap();
    }
}

fn pages_in(run: &Run, id: &str) -> usize {
    let first = Bed::first_page(id);
    run.ids.iter().filter(|i| **i == first).count()
}

// ---- P-A: the word decides nothing -------------------------------------------------------------------------------

/// P-A (2.17, S43; X-AR2-A4): a signed request a node token put to `done`, to `running`, to `failed` or to a word nobody writes is run
/// all the same: the leader decides from its own replica and the token server's latch, never from the word of the row.
#[tokio::test]
async fn x_ar2_a4_a_request_a_node_token_set_to_any_word_runs_whatever_the_word_says() {
    for (i, word) in [
        "done",
        "running",
        "failed",
        "refused",
        "cancelled",
        "",
        "queued",
    ]
    .iter()
    .enumerate()
    {
        let bed = Bed::new();
        let id = format!("r_word{i}");
        bed.queue(&id, "p/", 60);
        bed.word(&id, word);
        let run = bed.once(&mut RestoreMemory::default()).await;
        assert!(
            pages_in(&run, &id) >= 1,
            "a request whose row says {word:?} was not run"
        );
        assert_eq!(
            bed.live("p/a"),
            1,
            "the prefix was restored under the word {word:?}"
        );
    }
}

/// P-A + P-B (2.17, S43, 4.1; X-DELTA-OFFSITE4-1): the request a node token put to `done` and hid under 1,000 well-formed junk rows
/// newer than itself, of every shape a node token can store, runs: the head page finds the junk, the cursor crosses it a page a round,
/// so the request is read after ceil(rows ahead / 200) rounds, never never.
#[tokio::test]
async fn x_delta_offsite4_1_a_request_hidden_under_a_thousand_junk_rows_is_read_after_the_pass_crosses_them(
) {
    let bed = Bed::new();
    bed.queue("r_hidden", "p/", 600);
    bed.word("r_hidden", "done");
    // 1,000 junk rows of the shape, newer than the request, of the leader's bucket, and the shapes SQL keeps out of the page's shape
    bed.junk("j_ok", 500, bed.t - 300, "b");
    bed.junk("j_other", 500, bed.t - 200, "nowhere");
    bed.control
        .execute_batch(&format!(
            "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, sig) values \
             (cast(x'C328FF' as text), 'b', 'p/', 1, {t}, 'done', 'x'), (cast(x'41' as blob), 'b', 'p/', 1, {t}, 'done', 'x'), \
             (null, 'b', 'p/', 1, {t}, 'done', 'x'), ('j_textstamp', 'b', 'p/', 1, 'abc', 'done', 'x');",
            t = bed.t - 100
        ))
        .unwrap();
    let mut memory = RestoreMemory::default();
    let mut found_at = None;
    for round in 1..=10 {
        let run = bed.once(&mut memory).await;
        if pages_in(&run, "r_hidden") >= 1 {
            found_at = Some(round);
            break;
        }
    }
    let round = found_at.expect("the request was never read: the junk hid it");
    // 1,000 + 4 rows newer than it: the head page is 200 rows, then 200 a round
    assert!(
        round <= 7,
        "the pass needed {round} rounds for about a thousand rows ahead"
    );
    assert_eq!(bed.live("p/a"), 1);
}

/// P-A (2.17): a request the token server queued 3 hours ago while the leader sat in a long restore, found by a leader that took over
/// after a release restarted the node - older than its floor, never reported on - still runs (today's queue runs it; X-DELTA-4RD-1).
#[tokio::test]
async fn x_delta_4rd_1_a_request_queued_behind_a_long_restore_runs_after_the_leader_changed() {
    let bed = Bed::new();
    bed.queue("r_old", "p/", 3 * 3_600);
    let run = bed.once(&mut RestoreMemory::default()).await;
    assert!(
        pages_in(&run, "r_old") >= 1,
        "a queued request three hours old was dropped after a leader change"
    );
    assert_eq!(bed.live("p/a"), 1);
}

/// P-A (2.17): a request a leader began (its `running` latch) whose answers are gone is told outside the reach and run inside it: it
/// may be a group rebuilt from an older snapshot, and a repeat rolls the prefix back again.
#[tokio::test]
async fn a_begun_request_whose_answers_are_gone_is_told_outside_the_reach_and_run_inside_it() {
    let bed = Bed::new();
    bed.queue("r_inside", "p/", 60);
    bed.latch("r_inside", rl::ReportStatus::Running);
    bed.queue("r_outside", "q/", 3 * 3_600);
    bed.latch("r_outside", rl::ReportStatus::Running);
    let mut memory = RestoreMemory::default();
    let run = bed.once(&mut memory).await;
    assert!(pages_in(&run, "r_inside") >= 1, "inside the reach it runs");
    assert_eq!(
        pages_in(&run, "r_outside"),
        0,
        "outside the reach it is told, not run"
    );
    assert!(memory
        .said
        .contains(&("r_outside".to_string(), rl::Why::Unreported)));
}

/// P-A (2.17, S43): a group rebuilt from an older snapshot has no answer of a restore that ran; the token server's latch says it ended,
/// so the request is not run again (a repeat rolls the prefix back and takes every later write with it) and the loss of the answers is
/// told once for the stint, not once a round.
#[tokio::test]
async fn a_request_the_latch_says_ended_is_not_run_again_by_a_replica_that_holds_no_answer() {
    let bed = Bed::new();
    for id in ["r_a", "r_b", "r_c"] {
        bed.queue(id, "p/", 60);
        bed.latch(id, rl::ReportStatus::Done);
    }
    let mut memory = RestoreMemory::default();
    for _ in 0..3 {
        let run = bed.once(&mut memory).await;
        assert!(run.ids.is_empty(), "an ended request was run again");
        assert_eq!(run.reports(rl::REPORT_SQL), 0);
    }
    assert_eq!(memory.no_answers.len(), 3);
    assert_eq!(
        memory.no_answers_said, 3,
        "one event for the stint, told again only when the set grows"
    );
    assert_eq!(bed.live("p/a"), 0, "the prefix was not restored again");
}

// ---- the order, the transitions, the reports -------------------------------------------------------------------------------------

/// P-A (2.17; X-DELTA-4RD-2): two restores of one prefix run in the order they were asked, whatever the page's order (newest first): the
/// customer's last request is the one that stands.
#[tokio::test]
async fn x_delta_4rd_2_two_overlapping_requests_run_oldest_first() {
    let bed = Bed::new();
    bed.queue("r_new", "p/", 300);
    bed.queue("r_old", "p/", 600);
    let run = bed.once(&mut RestoreMemory::default()).await;
    let (old, new) = (Bed::first_page("r_old"), Bed::first_page("r_new"));
    let pos = |id: [u8; 16]| run.ids.iter().position(|i| *i == id);
    assert!(pos(old).is_some() && pos(new).is_some(), "both ran");
    assert!(
        pos(old) < pos(new),
        "the older request ran after the newer one"
    );
}

/// P-C (4.1): the leader's report of a finished restore is signed with its node key over the four report columns, the request's digest
/// and its own id; the token server verifies exactly that, and an edit of any column afterwards does not.
#[tokio::test]
async fn the_leaders_terminal_report_is_signed_and_verifies_under_its_node_key() {
    let bed = Bed::new();
    bed.queue("r_signed", "p/", 60);
    let run = bed.once(&mut RestoreMemory::default()).await;
    let write = run
        .writes
        .iter()
        .find(|(_, sql, _)| *sql == rl::REPORT_SQL)
        .expect("the terminal report was written");
    let v = &write.2;
    let (
        Value::Text(status),
        Value::Integer(done_at),
        Value::Integer(objects),
        Value::Integer(node),
        Value::Text(sig),
    ) = (
        v.first().unwrap(),
        v.get(1).unwrap(),
        v.get(2).unwrap(),
        v.get(4).unwrap(),
        v.get(5).unwrap(),
    )
    else {
        panic!("the report's arguments are not as REPORT_SQL says: {v:?}");
    };
    assert_eq!(status, "done");
    let report = rl::RestoreReport {
        node_id: u64::try_from(*node).unwrap(),
        request_id: "r_signed".into(),
        digest: rl::request_digest(&bed.request("r_signed")),
        status: rl::ReportStatus::Done,
        done_at: Some(azlin_proto::units::UnixSecs::new(*done_at)),
        objects: Some(*objects),
        error: None,
    };
    let key = azlin_proto::b64(bed.seed.identity().verifying_key().as_bytes());
    assert_eq!(
        NodeSigned::new(report.clone(), sig.clone()).verify(NODE, &key),
        Ok(report.clone())
    );
    let edited = rl::RestoreReport {
        objects: Some(*objects + 1),
        ..report
    };
    assert!(
        NodeSigned::new(edited, sig.clone())
            .verify(NODE, &key)
            .is_err(),
        "an edit of a column verified"
    );
    // the row carries the same columns and the signature
    let stored: (Option<i64>, Option<String>) = bed
        .control
        .query_row(
            "select report_node, report_sig from restore_requests where id = 'r_signed'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(stored.0, Some(*node));
    assert_eq!(stored.1.as_deref(), Some(sig.as_str()));
}

/// R3 (X-AR1-23's twenty reports per round): a finished request the latch has not caught up with is reported once, and again only after
/// the retry (ten minutes), never every round; a latch that catches up ends it.
#[tokio::test]
async fn a_finished_request_is_reported_once_and_again_only_after_the_retry() {
    let bed = Bed::new();
    bed.queue("r_once", "p/", 60);
    let mut memory = RestoreMemory::default();
    let base = Instant::now();
    let first = bed.round(&mut memory, base, None, bed.t).await;
    assert_eq!(first.reports(rl::REPORT_SQL), 1, "the run's own report");
    // the leader's next rounds: the replica applied it whole, the latch says nothing yet
    for n in 1..=5u64 {
        let run = bed
            .round(&mut memory, base + Duration::from_secs(3 * n), None, bed.t)
            .await;
        assert_eq!(
            run.reports(rl::REPORT_SQL),
            0,
            "round {n}: a second report inside the retry"
        );
        assert!(run.ids.is_empty());
    }
    let later = bed
        .round(
            &mut memory,
            base + Duration::from_secs(11 * 60),
            None,
            bed.t,
        )
        .await;
    assert_eq!(
        later.reports(rl::REPORT_SQL),
        1,
        "the retry after ten minutes"
    );
    // the token server's tick latched it: nothing more is ever written
    bed.latch("r_once", rl::ReportStatus::Done);
    let end = bed
        .round(
            &mut memory,
            base + Duration::from_secs(30 * 60),
            None,
            bed.t,
        )
        .await;
    assert_eq!(end.reports(rl::REPORT_SQL), 0);
}

/// X-DELTA-4RD-11: an interrupted run re-enters every round and writes its `running` report once for the stint, not every three seconds;
/// and the report is written only over a row that still says `queued`.
#[tokio::test]
async fn x_delta_4rd_11_a_run_that_is_interrupted_writes_its_running_report_once() {
    let bed = Bed::new();
    bed.queue("r_long", "p/", 60);
    let mut memory = RestoreMemory::default();
    let base = Instant::now();
    let mut running = 0;
    for n in 0..4u64 {
        let run = bed
            .round(
                &mut memory,
                base + Duration::from_secs(3 * n),
                Some(1),
                bed.t,
            )
            .await;
        running += run.reports(rl::RUNNING_REPORT_SQL);
    }
    assert_eq!(running, 1, "the running report was written {running} times");
    let status: String = bed
        .control
        .query_row(
            "select status from restore_requests where id = 'r_long'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(status, "running");
    // a terminal report is never regressed by a later running one
    bed.control
        .execute(
            "update restore_requests set status = 'done' where id = 'r_long'",
            [],
        )
        .unwrap();
    let wrote = bed
        .control
        .execute(
            rl::RUNNING_REPORT_SQL,
            rusqlite::params![NODE as i64, "x", "r_long"],
        )
        .unwrap();
    assert_eq!(wrote, 0);
}

/// X-DELTA-4RD-6: the age is the database's, and the leader's own clock decides nothing: a leader whose clock is two days fast still runs
/// the request and reports it.
#[tokio::test]
async fn x_delta_4rd_6_a_leader_clock_two_days_off_decides_nothing() {
    for skew in [2 * 86_400] {
        let bed = Bed::new();
        bed.queue("r_clock", "p/", 60);
        let run = bed
            .round(
                &mut RestoreMemory::default(),
                Instant::now(),
                None,
                bed.t + skew,
            )
            .await;
        assert!(
            pages_in(&run, "r_clock") >= 1,
            "a leader {skew} seconds off did not run a young request"
        );
    }
}

/// The events of this thread since `logging::tap()` (the tap is off again after this): (kind, message).
fn events() -> Vec<(String, String)> {
    crate::util::logging::tapped()
        .into_iter()
        .map(|e| (e.kind, e.message))
        .collect()
}

/// X-DELTA-NODE5-1, X-DELTA-OFFSITE4-7, X-DELTA-OFFSITE5-3 (carried over by ARCH31-4R: the old tests of the edited request, of its event and of the refusals went with
/// the sweep): a signed request a node token edited (a signed column and the word `done` beside it) is not run, is told ONCE for the stint by a paged event that names it
/// and says what to do, and nothing is written for it (no refusal, no report); the request beside it that nobody edited runs and says nothing of the kind.
#[tokio::test]
async fn x_delta_node5_1_an_edited_signed_request_is_not_run_told_once_and_nothing_is_written_for_it(
) {
    let bed = Bed::new();
    bed.queue("r_ok", "p/", 60);
    bed.queue("r_edit", "q/", 90);
    bed.control
        .execute(
            "update restore_requests set as_of = as_of + 1, status = 'done' where id = 'r_edit'",
            [],
        )
        .unwrap();
    crate::util::logging::tap();
    let mut memory = RestoreMemory::default();
    let mut runs = Vec::new();
    for _ in 0..3 {
        runs.push(bed.once(&mut memory).await);
    }
    let said = events();
    assert!(
        pages_in(&runs[0], "r_ok") >= 1,
        "the request nobody edited runs"
    );
    assert!(
        runs.iter().all(|r| pages_in(r, "r_edit") == 0),
        "an edited request is not run"
    );
    assert!(
        runs.iter()
            .all(|r| !r.writes.iter().any(|(id, _, _)| id == "r_edit")),
        "and nothing is written for it"
    );
    let about = |id: &str| {
        said.iter()
            .filter(|(_, m)| m.contains(&format!("restore {id}:")))
            .collect::<Vec<_>>()
    };
    let edit = about("r_edit");
    assert_eq!(edit.len(), 1, "told once for the stint: {said:?}");
    assert_eq!(
        edit[0].0, "restore_altered",
        "a paged kind (X-DELTA-OFFSITE4-7)"
    );
    assert!(
        edit[0].1.contains("have the customer ask again")
            && edit[0].1.contains("look at who wrote it"),
        "{}",
        edit[0].1
    );
    assert!(
        about("r_ok").iter().all(|(k, _)| k != "restore_altered"),
        "a request nobody edited says nothing of the kind: {said:?}"
    );
}

/// X-DELTA-OFFSITE4-1 (carried over: the old test of the telling of junk): the rows of the window that do not verify are told a few by name (at most `RESTORE_TELL_MAX`
/// a round, each once for the stint) and the rest of a round in ONE event, so a node token that fills the window costs the operator one event and the leader a check
/// each, never a thousand events a minute that push out the events the operator needs.
#[tokio::test]
async fn x_delta_offsite4_1_junk_is_told_a_few_by_name_and_the_rest_in_one_event() {
    let bed = Bed::new();
    bed.junk("j_", 45, bed.t - 30, "b");
    let named = |said: &[(String, String)]| -> Vec<String> {
        said.iter()
            .filter(|(k, m)| k == "restore_altered" && m.contains("its row says"))
            .map(|(_, m)| m.clone())
            .collect()
    };
    crate::util::logging::tap();
    let mut memory = RestoreMemory::default();
    let _ = bed.once(&mut memory).await;
    let first = events();
    assert_eq!(named(&first).len(), RESTORE_TELL_MAX, "{first:?}");
    let rest: Vec<_> = first
        .iter()
        .filter(|(_, m)| m.contains("more rows of the window do not verify"))
        .collect();
    assert_eq!(rest.len(), 1, "the rest in one event: {first:?}");
    assert!(rest[0].1.contains("25 more rows"), "{}", rest[0].1);
    // the next round tells the rows it had no words left for, and none of the first twenty again
    crate::util::logging::tap();
    let _ = bed.once(&mut memory).await;
    let second = events();
    let again: Vec<String> = named(&second)
        .into_iter()
        .filter(|m| named(&first).contains(m))
        .collect();
    assert!(
        again.is_empty(),
        "a row is told once for the stint: {again:?}"
    );
    assert_eq!(
        named(&second).len(),
        20,
        "the twenty after them: {second:?}"
    );
}

/// X-AR2-A4 (carried over: `x_ar2_a4_a_replica_that_cannot_be_read_runs_and_reports_nothing`): a replica that cannot be read is no answer - not "never applied", which would run
/// the request again: it waits for the next round, nothing is proposed and nothing is written, and the round after, that reads, runs it.
#[tokio::test]
async fn x_ar2_a4_a_replica_that_cannot_be_read_is_no_answer_and_the_request_waits() {
    let bed = Bed::new();
    bed.queue("r_wait", "p/", 60);
    let mut memory = RestoreMemory::default();
    bed.unreadable.set(true);
    let run = bed.once(&mut memory).await;
    assert!(
        run.ids.is_empty() && run.writes.is_empty(),
        "a replica that cannot be read decided something: {:?} {:?}",
        run.ids,
        run.writes
    );
    bed.unreadable.set(false);
    let run = bed.once(&mut memory).await;
    assert!(
        pages_in(&run, "r_wait") >= 1,
        "the next round, that reads, runs it"
    );
}

/// X-DELTA-OFFSITE5-2 (carried over: the old tests of a queue or a sweep that cannot be read): a page that cannot be read works nothing and is tried again every round; after
/// `UNREAD_QUEUE_ROUNDS` rounds in a row (five minutes) it is told, once, by a paged event, and not before; the round that reads works the request again and the count starts over.
#[tokio::test]
async fn x_delta_offsite5_2_a_page_that_cannot_be_read_is_told_after_five_minutes_and_works_nothing(
) {
    let bed = Bed::new();
    let mut memory = RestoreMemory::default();
    // the first look reads the clock and sets the floor
    let _ = bed.once(&mut memory).await;
    bed.queue("r_wait", "p/", 60);
    bed.page_down.set(true);
    crate::util::logging::tap();
    for _ in 0..UNREAD_QUEUE_ROUNDS - 1 {
        let run = bed.once(&mut memory).await;
        assert!(
            run.ids.is_empty() && run.writes.is_empty(),
            "a page that cannot be read worked a request"
        );
    }
    let before = events();
    assert!(
        before
            .iter()
            .all(|(_, m)| !m.contains("could not be read for")),
        "told before the five minutes: {before:?}"
    );
    crate::util::logging::tap();
    let _ = bed.once(&mut memory).await;
    let said = events();
    let told: Vec<_> = said
        .iter()
        .filter(|(k, m)| k == "restore_altered" && m.contains("could not be read for"))
        .collect();
    assert_eq!(told.len(), 1, "told once, as a paged kind: {said:?}");
    bed.page_down.set(false);
    let run = bed.once(&mut memory).await;
    assert!(
        pages_in(&run, "r_wait") >= 1,
        "the round that reads works the request"
    );
    assert_eq!(memory.queue_failing, 0, "the count starts over");
}

/// X-DELTA-OFFSITE4-1 (carried over: a leader that changes in the middle of a pass starts the next from the top): what a leader remembers is dropped when it stops
/// leading, so a node that takes over reaches back an hour from its own first look only, says again what it finds and starts its pass from the newest rows.
#[test]
fn a_node_that_stops_leading_forgets_its_stint() {
    let mut l = RestoreLoop::default();
    let now = Instant::now();
    {
        let RestorePlan { memory, .. } = l.begin_at(true, now).expect("a leader's round");
        memory.floor = Some(5);
        memory.begun.insert("r".to_string());
        memory.told.insert("t".to_string());
    }
    assert!(
        l.begin_at(false, now).is_none(),
        "a node that does not lead has no round"
    );
    let RestorePlan { memory, .. } = l.begin_at(true, now).expect("a leader's round again");
    assert!(
        memory.floor.is_none()
            && memory.cursor.is_none()
            && memory.begun.is_empty()
            && memory.told.is_empty(),
        "{memory:?}"
    );
}

/// P-A (ARCH29 9.11.2, R3): a leader that has led without a break KEEPS the floor of its first look: a request made after it stays inside the reach for as long
/// as the leader leads, so a restore the leader began runs on for hours. The floor reset to an hour before the database's now every round would make that request
/// `Within` after an hour and tell it as not run. Two rounds of one stint, the database's clock two hours apart: a request begun ten minutes before the second
/// round's first look is run by the second round and nothing is told.
#[tokio::test]
async fn a_leader_that_has_led_without_a_break_keeps_the_floor_of_its_first_look() {
    let bed = Bed::new();
    let mut memory = RestoreMemory::default();
    // the first look: the floor is an hour before the database's now
    bed.once(&mut memory).await;
    bed.queue("r_begun", "p/", 600);
    bed.latch("r_begun", rl::ReportStatus::Running);
    // two hours on, the same stint: the same floor
    bed.skew.set(2 * 3_600);
    let run = bed.once(&mut memory).await;
    assert!(
        pages_in(&run, "r_begun") >= 1,
        "a request begun inside this stint's reach is run for as long as the stint lasts"
    );
    assert!(memory.said.is_empty(), "nothing is told: {:?}", memory.said);
}

/// P-A: a latch that appears while a run is in progress stops nothing: the loop reads no latch between two pages.
#[tokio::test]
async fn a_latch_that_appears_in_the_middle_of_a_run_stops_nothing() {
    let bed = Bed::new();
    bed.queue("r_mid", "p/", 60);
    let ids = RefCell::new(Vec::new());
    let buckets = vec!["b".to_string()];
    let mut memory = RestoreMemory::default();
    restore_pass(
        RestorePlan {
            now: Instant::now(),
            memory: &mut memory,
        },
        &[1],
        |stmt| std::future::ready(control_query(&bed.control, &stmt)),
        || async {
            RestoreRound {
                buckets: &buckets,
                trust: &bed.trust,
                overlap: 0,
                speaks: true,
                t: bed.t,
                page_keys: 1,
                signer: Some((bed.seed.store_keys(), NODE)),
            }
        },
        |req, rid| {
            ids.borrow_mut().push(rid);
            if ids.borrow().len() == 1 {
                bed.latch("r_mid", rl::ReportStatus::Done);
            }
            std::future::ready(Ok(bed.apply(proposed(rid, req))))
        },
        |sql, values, _| {
            bed.control
                .execute(sql, rusqlite::params_from_iter(values.iter().map(param)))
                .unwrap();
            std::future::ready(())
        },
        |id| std::future::ready(bed.db.borrow().restore_ran(&id, PAGES_MAX)),
    )
    .await;
    assert!(
        ids.borrow().len() >= 3,
        "the run was cut after {} pages by a latch that appeared",
        ids.borrow().len()
    );
    assert_eq!(bed.live("p/a") + bed.live("p/b") + bed.live("p/c"), 3);
}

// ---- the page --------------------------------------------------------------------------------------------------------------------

/// The VM steps SQLite takes to run `stmt` to its end.
fn steps(db: &rusqlite::Connection, stmt: &Stmt) -> i64 {
    let mut q = db.prepare(&stmt.sql).unwrap();
    let mut rows = q
        .query(rusqlite::params_from_iter(stmt.args.iter().map(param)))
        .unwrap();
    while rows.next().unwrap().is_some() {}
    drop(rows);
    i64::from(q.get_status(rusqlite::StatementStatus::VmStep))
}

/// P-B (4.1, S43; X-DELTA-OFFSITE6-4, X-DELTA-4RD-8): what one page costs does not grow with what the table holds. With junk above the
/// cursor, at its stamp below it and at older stamps, 8,000 rows of each cost no more than three times what 1,000 do (the kit's rule,
/// `q_registry::WORK_GROWTH_MAX`): a statement that walks past the rows it filters out, or loses its limit, grows eight times.
#[test]
fn x_delta_offsite6_4_the_work_of_a_page_does_not_grow_with_the_table() {
    let measure = |n: usize| -> i64 {
        let bed = Bed::new();
        let t = bed.t;
        for (tag, stamp) in [("a_", t - 100), ("j_", t - 200), ("o_", t - 300)] {
            bed.control
                .execute(
                    &format!(
                        "with recursive c(i) as (select 1 union all select i + 1 from c where i < {n}) \
                         insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, sig) \
                         select '{tag}' || printf('%08d', i), 'nowhere', 'p/', 1, {stamp}, 'done', 'x' from c"
                    ),
                    [],
                )
                .unwrap();
        }
        let cursor = rl::Position {
            stamp: Value::Integer(t - 200),
            kind: "text".into(),
            id_prefix: format!("j_{:08}", n / 2).into_bytes(),
        };
        let page = steps(
            &bed.control,
            &rl::page_stmt(Some(&[1]), Some(&cursor), rl::PageClock::Database),
        );
        let head = steps(
            &bed.control,
            &rl::page_stmt(Some(&[1]), None, rl::PageClock::Database),
        );
        page.max(head)
    };
    let (small, big) = (measure(1_000), measure(8_000));
    assert!(
        big <= small * azlin_proto::q_registry::WORK_GROWTH_MAX as i64,
        "a page took {small} VM steps with 1,000 junk rows of each position and {big} with 8,000: its work grows with the table"
    );
}

/// P-A (X-DELTA-OFFSITE7-1 carried over): the pass over the table visits every text id once, in order, across BLOB ids, NULL ids, texts
/// that are no UTF-8 and a stamp of a hundred rows - the typed cursor is the position of the last row VISITED, so a page of junk
/// advances it as a page of requests does.
#[test]
fn the_cursor_visits_every_text_id_once_across_every_shape_of_id() {
    let bed = Bed::new();
    let t = bed.t - 500;
    bed.control
        .execute_batch(&format!(
            "with recursive c(i) as (select 1 union all select i + 1 from c where i < 130) \
             insert into restore_requests(id, bucket, prefix, as_of, requested_at) select 't' || printf('%03d', i), 'b', 'p', 1, {t} + (i % 3) from c; \
             with recursive c(i) as (select 1 union all select i + 1 from c where i < 100) \
             insert into restore_requests(id, bucket, prefix, as_of, requested_at) select cast(printf('B%03d', i) as blob), 'b', 'p', 1, {t} + (i % 3) from c; \
             with recursive c(i) as (select 1 union all select i + 1 from c where i < 80) \
             insert into restore_requests(id, bucket, prefix, as_of, requested_at) select null, 'b', 'p', 1, {t} + (i % 3) from c; \
             insert into restore_requests(id, bucket, prefix, as_of, requested_at) values (cast(x'C328FF' as text), 'b', 'p', 1, {t}), (cast(x'80' as text), 'b', 'p', 1, {t} + 1);"
        ))
        .unwrap();
    let reference: Vec<String> = {
        let mut q = bed
            .control
            .prepare("select hex(cast(id as blob)) from restore_requests where typeof(id) = 'text' order by requested_at desc, id desc")
            .unwrap();
        q.query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let mut seen: Vec<String> = Vec::new();
    let mut after: Option<rl::Position> = None;
    for _ in 0..20 {
        let rows = control_query(
            &bed.control,
            &rl::page_stmt(Some(&[1]), after.as_ref(), rl::PageClock::Database),
        )
        .unwrap();
        let page = rl::read_page(&rows).unwrap();
        for e in &page.entries {
            if e.position.kind == "text" {
                seen.push(azlin_proto::hex(&e.position.id_prefix).to_uppercase());
            }
        }
        after = page.last().cloned();
        if !page.full() {
            break;
        }
    }
    assert_eq!(seen, reference, "the pass missed or repeated a text id");
}

/// P-A (4.1 "expand, switch, contract"): a leader of this release on a control database of the version before (no `restore_outcomes`, no
/// report columns) says the schema is behind and works no request: fail closed, paged, and the restore waits for `azctl schema apply`.
#[tokio::test]
async fn a_leader_on_a_database_of_the_version_before_works_nothing_and_says_so() {
    let bed = Bed::with_schema(include_str!("../../../../schema/fixtures/control-v3.sql"));
    let insert =
        azlin_proto::rowsig::restore_insert(&bed.master, "r_v3", "b", "p/", bed.t - 75, bed.t - 60);
    bed.control
        .execute(
            &insert.sql,
            rusqlite::params_from_iter(insert.args.iter().map(param)),
        )
        .unwrap();
    let mut memory = RestoreMemory::default();
    let run = bed.once(&mut memory).await;
    assert!(
        run.ids.is_empty() && run.writes.is_empty(),
        "a leader on a database that lacks its tables worked a request"
    );
    assert_eq!(memory.behind, Some(0), "the schema gap was not said");
}

/// The tellings of the three cells that leave a half-done or false restore behind are Warn events of the paged kind, once per request
/// and reason for the stint; `Why::paged` says which.
#[tokio::test]
async fn a_half_done_or_false_restore_is_told_once_per_stint_and_paged() {
    let bed = Bed::new();
    // half applied by a leader that stopped, and the latch says it ended (a snapshot taken mid-restore)
    bed.queue("r_part", "p/", 60);
    let _ = bed
        .round(
            &mut RestoreMemory::default(),
            Instant::now(),
            Some(1),
            bed.t,
        )
        .await;
    bed.latch("r_part", rl::ReportStatus::Done);
    // applied whole, and the latch says failed
    bed.queue("r_lie", "q/", 60);
    let mut memory = RestoreMemory::default();
    let _ = bed.once(&mut memory).await;
    bed.latch("r_lie", rl::ReportStatus::Failed);
    for _ in 0..3 {
        let _ = bed.once(&mut memory).await;
    }
    assert!(memory
        .said
        .contains(&("r_part".to_string(), rl::Why::EndedInPart)));
    assert!(memory
        .said
        .contains(&("r_lie".to_string(), rl::Why::Contradicts)));
    assert_eq!(memory.said.len(), 2, "once per request and reason");
    assert!(
        rl::Why::EndedInPart.paged() && rl::Why::Contradicts.paged() && rl::Why::HalfDone.paged()
    );
}

/// P-A (2.17, ARCH29 9.11.2): the tellings that leave a half-done or a false restore behind are events of the PAGED kind `restore_altered`, and the one that is only the
/// operator's record - the requests the token server's record says ended that this replica holds no answer of - is the kind `restore`, no page: what `Why::paged` says
/// is what the events do. The three cells through the production pass with the tap on (a request applied in part whose end the latch says, an applied one the latch says
/// failed, a request no replica answer exists of that the latch says ended); the test of the set of tellings alone could not tell an event of another kind.
#[tokio::test]
async fn the_tellings_that_leave_a_half_done_or_false_restore_behind_are_events_of_the_paged_kind()
{
    let bed = Bed::new();
    // half applied by a leader that stopped, and the latch says it ended (a snapshot taken mid-restore)
    bed.queue("r_part", "p/", 60);
    let _ = bed
        .round(
            &mut RestoreMemory::default(),
            Instant::now(),
            Some(1),
            bed.t,
        )
        .await;
    bed.latch("r_part", rl::ReportStatus::Done);
    // applied whole, and the latch says failed
    bed.queue("r_lie", "q/", 60);
    let mut earlier = RestoreMemory::default();
    let _ = bed.once(&mut earlier).await;
    bed.latch("r_lie", rl::ReportStatus::Failed);
    // a request the latch says ended and this replica never answered (a group rebuilt from an older snapshot)
    bed.queue("r_gone", "q/", 90);
    bed.latch("r_gone", rl::ReportStatus::Done);
    crate::util::logging::tap();
    let _ = bed.once(&mut RestoreMemory::default()).await;
    let said = events();
    let kind_of = |id: &str| {
        let about: Vec<_> = said
            .iter()
            .filter(|(_, m)| m.contains(&format!("restore {id}:")))
            .collect();
        assert_eq!(about.len(), 1, "{id}: told once: {said:?}");
        about[0].0.clone()
    };
    assert_eq!(
        kind_of("r_part"),
        "restore_altered",
        "applied in part, and ended by the record"
    );
    assert_eq!(
        kind_of("r_lie"),
        "restore_altered",
        "applied whole, and failed by the record"
    );
    let record: Vec<_> = said
        .iter()
        .filter(|(_, m)| m.contains("ended according to the token server's record"))
        .collect();
    assert_eq!(
        record.len(),
        1,
        "one event for the requests no answer exists of: {said:?}"
    );
    assert_eq!(record[0].0, "restore", "the operator's record, no page");
}

/// X-DELTA-OFFSITE5-7 (carried over by ARCH31-4R, X-DELTA-NODE-DATA-2; the old test of the sweep's numbers went with the sweep): the allowance of
/// `restore_requests` in `authority.rs` is text, and a text that states a number the code no longer has is a lie the next reader believes. It names
/// the numbers of the leader's loop and of the cap, each derived here from its constant: the page of 200 rows, the round of three seconds, the 240,000
/// well-formed rows written once that keep a request out of the hour of the leader's reach (1,200 rounds of 200), the twenty names a round, the 100
/// junk rows that shut a drive's cap. A constant that moves fails this test until the text says so too, and the sentences of the old sweep stay gone.
/// P-A (`planning/architecture.md` 4.1): that a request is answered whatever a node writes is the property the other tests of this file run through
/// the production pass; this one keeps the text that tells the operator its price true.
#[test]
fn x_delta_offsite5_7_the_allowance_text_states_the_numbers_the_code_has() {
    let why = azlin_proto::authority::UNSIGNED_ACTED_ON
        .iter()
        .find(|a| a.table == "restore_requests")
        .expect("the allowance of restore_requests")
        .why;
    let grouped = |n: usize| {
        let digits = n.to_string();
        let mut out = String::new();
        for (i, c) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i).is_multiple_of(3) {
                out.push(',');
            }
            out.push(c);
        }
        out
    };
    // the numbers the text spells as words
    let word = |n: usize| match n {
        3 => "three",
        20 => "twenty",
        n => panic!("the text spells {n} as a number: say so here"),
    };
    let page = rl::RESTORE_PAGE_ROWS;
    let rounds = usize::try_from(rl::RESTORE_REACH.to_i64() / RESTORE_ROUND.as_secs() as i64)
        .expect("the reach holds whole rounds");
    let must = [
        format!(
            "J well-formed rows newer than it delay it by ceil(J / {page}) rounds of {} seconds",
            word(RESTORE_ROUND.as_secs() as usize)
        ),
        format!("takes {} rows written once", grouped(rounds * page)),
        format!("one statement of {page} rows every round"),
        format!(
            "at most {} such rows by name a round",
            word(RESTORE_TELL_MAX)
        ),
        format!(
            "more than {} junk rows naming its bucket",
            azlin_proto::restore_status::WAITING_ROWS_MAX
        ),
    ];
    for says in must {
        assert!(why.contains(&says), "the allowance does not say {says:?}");
    }
    // the sentences that were false once the sweep went stay gone
    for gone in [
        "a sweep",
        "sweeps",
        "60,000",
        "a sustained",
        "by their row number",
        "refused by its row number",
        "so rows a node adds do not use it up",
    ] {
        assert!(!why.contains(gone), "the text still says {gone:?}");
    }
    assert_eq!(rl::RESTORE_REACH.get(), 3_600, "the text says the hour");
}
