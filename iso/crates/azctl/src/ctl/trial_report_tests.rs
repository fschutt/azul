//! `azctl trial report`: every item holds on positive evidence only (REVIEW28 C6-7, X-AR3-NE7).
//! The rows are made by the code that writes them in production (`verify::audit_detail`,
//! `trial::suite_detail`, `overflow::drill_audit`), the verdicts are read by the report's own
//! functions, and the READY path runs through `report` over a seeded database, so an item that
//! ticks on nothing is red here: for each item the green database is spoilt by the one row that
//! says otherwise.

use super::super::{dev, env};
use super::*;

const DAYS: i64 = 86_400;

/// The token master of the run's keychain: the generation that signs the restore request the green database
/// holds, and the one item 5 checks it by.
fn token_master() -> azlin_proto::master::MasterKey {
    azlin_proto::master::MasterKey::new(0, [5; 32])
}

/// [`super::super::schema::tests::with_db`] as `env`, with [`token_master`] in the run's keychain
/// (`AZLIN_SECRET_<ENV>_TOKEN_MASTER` stands in for the entry).
fn with_master_db<F, Fut>(state: &std::path::Path, env: &str, f: F)
where
    F: FnOnce(Ctl) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let var = format!("AZLIN_SECRET_{}_TOKEN_MASTER", env.to_ascii_uppercase());
    super::super::schema::tests::with_db_vars(
        state,
        env,
        &[(var.as_str(), token_master().entry())],
        f,
    );
}

// ---- the rows, written by their producers and read by the report ---------------------------------

fn report_of(objects: u64, records: u64) -> verify::Report {
    verify::Report {
        bucket: "b1".into(),
        objects,
        verified_against_records: records,
        ok: true,
        ..verify::Report::default()
    }
}

/// A verify run's row as production writes it.
fn clean_run() -> String {
    verify::audit_detail(&report_of(120, 120), false)
}

/// The producer and the consumer of the verify row agree: what is written is what is read.
#[test]
fn c6_7_the_verify_row_is_read_as_written() {
    let mut rep = report_of(7, 3);
    rep.etag_mismatch.push("k: etag x != md5".into());
    rep.size_mismatch.push("k: listed 1 got 2".into());
    rep.wrong_bytes.push("w".into());
    rep.unreadable.push("u".into());
    rep.missing_from_bucket.push("m".into());
    rep.ok = false;
    let row = verify::read_audit(&verify::audit_detail(&rep, true)).expect("a v1 row");
    assert_eq!(row, verify::AuditRow::of(&rep, true));
    assert_eq!(
        (
            row.objects,
            row.wrong,
            row.unreadable,
            row.missing,
            row.size_mismatches,
            row.etag,
            row.records
        ),
        (7, 1, 1, 1, 1, 1, 3)
    );
    assert!(row.limited && !row.ok && row.has_findings() && !row.is_clean());
    // a text row of an older azctl, and a row of another version, are not this one
    assert_eq!(
        verify::read_audit("b1: 5 objects, 0 wrong, 0 unreadable, 0 missing"),
        None
    );
    assert_eq!(
        verify::read_audit(&clean_run().replace("\"v\":1", "\"v\":2")),
        None
    );
}

#[test]
fn x_ar3_ne7_the_suite_row_is_read_as_written() {
    assert_eq!(suite_passed(&suite_detail("processes", 0)), Some(true));
    assert_eq!(suite_passed(&suite_detail("processes", 1)), Some(false));
    assert_eq!(
        suite_passed(&suite_detail("5000 ops seed 7", 0)),
        Some(true),
        "a what with colons and digits"
    );
    assert_eq!(suite_passed("processes"), None);
    assert_eq!(suite_passed("processes: maybe"), None);
}

fn drill_doc(ok: bool) -> overflow::DrillDoc {
    overflow::DrillDoc {
        block: "overflow".into(),
        ok,
        objects: 20,
        bytes: 20 << 20,
        write_secs: ok.then_some(1.5),
        read_secs: ok.then_some(0.5),
        detail: if ok {
            "ok: 20 objects, 20 MiB written in 1.5 s, read back in 0.5 s, deleted".into()
        } else {
            "FAILED: put k3: 500".into()
        },
    }
}

#[test]
fn x_ar3_ne7_the_drill_row_is_read_as_written_and_the_older_text_rows_still_read() {
    let ok = overflow::read_drill(&overflow::drill_audit(&drill_doc(true))).expect("a row");
    assert!(ok.ok && ok.objects == 20 && ok.block == "overflow");
    let bad = overflow::read_drill(&overflow::drill_audit(&drill_doc(false))).expect("a row");
    assert!(!bad.ok);
    // the text an older azctl wrote: the block's name, then how it went
    let old = |d: &overflow::DrillDoc| format!("{}: {}", d.block, d.detail);
    assert_eq!(
        overflow::read_drill(&old(&drill_doc(true))).map(|r| r.ok),
        Some(true)
    );
    assert_eq!(
        overflow::read_drill(&old(&drill_doc(false))).map(|r| r.ok),
        Some(false)
    );
    // the chaos suite's row
    let suite = |n: u64| format!("b2 remote-s3 against s3s-fs: {n} checks failed");
    assert_eq!(overflow::read_drill(&suite(0)).map(|r| r.ok), Some(true));
    assert_eq!(overflow::read_drill(&suite(3)).map(|r| r.ok), Some(false));
    assert!(overflow::read_drill("whatever").is_none());
    assert!(overflow::read_drill("overflow: it went").is_none());
}

// ---- item 1: verify, chaos, differential ---------------------------------------------------------

fn strings(rows: &[&str]) -> Vec<String> {
    rows.iter().map(ToString::to_string).collect()
}

fn state_of(verifies: &[String], suites: &[String]) -> State {
    verify_item(verifies, suites, SuitesFrom::Here).0
}

#[test]
fn c6_7_item1_holds_with_a_clean_whole_bucket_verify_and_a_passed_suite() {
    let (state, evidence) = verify_item(
        &[clean_run()],
        &[suite_detail("processes", 0)],
        SuitesFrom::Here,
    );
    assert_eq!(state, State::Held, "{evidence}");
    assert!(
        evidence.contains("1 clean") && evidence.contains("against recorded hashes"),
        "{evidence}"
    );
}

/// N-E7 (a): `failed_suites == 0` over an empty list ticked the item with no chaos, differential
/// or e2e run at all.
#[test]
fn c6_7_item1_does_not_tick_with_zero_suite_runs() {
    let (state, evidence) = verify_item(&[clean_run()], &[], SuitesFrom::Here);
    assert_eq!(state, State::NotHeld, "{evidence}");
    assert!(evidence.contains("0 suite runs"), "{evidence}");
}

#[test]
fn c6_7_item1_does_not_tick_without_a_verify_run() {
    assert_eq!(
        state_of(&[], &[suite_detail("processes", 0)]),
        State::NotHeld
    );
}

/// C6-7: the audit row left out the size and ETag mismatches, so a run that found them read as
/// "0 wrong, 0 unreadable, 0 missing".
#[test]
fn c6_7_item1_does_not_tick_over_a_size_or_etag_mismatch() {
    let ok_suite = [suite_detail("processes", 0)];
    let mut etag = report_of(120, 0);
    etag.etag_mismatch.push("k: etag x != md5".into());
    etag.ok = false;
    let mut size = report_of(120, 0);
    size.size_mismatch.push("k: listed 1 got 2".into());
    size.ok = false;
    for rep in [etag, size] {
        let row = verify::audit_detail(&rep, false);
        let (state, evidence) = verify_item(&[clean_run(), row], &ok_suite, SuitesFrom::Here);
        assert_eq!(state, State::NotHeld, "{evidence}");
        assert!(evidence.contains("1 with findings"), "{evidence}");
    }
}

/// N-E7 (a): a run over no object, and a run that stopped at its limit, said "0 wrong bytes" too.
#[test]
fn c6_7_item1_does_not_tick_over_a_verify_that_read_nothing_or_stopped_early() {
    let ok_suite = [suite_detail("processes", 0)];
    let empty = verify::audit_detail(&report_of(0, 0), false);
    let cut = verify::audit_detail(&report_of(3, 0), true);
    for row in [empty, cut] {
        let (state, evidence) = verify_item(&[row], &ok_suite, SuitesFrom::Here);
        assert_eq!(state, State::NotHeld, "{evidence}");
        assert!(
            evidence.contains("1 over no object or cut short"),
            "{evidence}"
        );
    }
}

/// Rows from before the JSON row cannot say what the size and ETag checks found: they are not
/// evidence of a clean bucket, and one that found something still counts against it.
#[test]
fn c6_7_item1_reads_an_older_text_row_as_unknown_when_it_found_nothing_and_as_bad_when_it_did() {
    let ok_suite = [suite_detail("processes", 0)];
    let old_clean = "b1: 40 objects, 0 wrong, 0 unreadable, 0 missing".to_string();
    let old_bad = "b1: 40 objects, 2 wrong, 0 unreadable, 0 missing".to_string();
    let (state, evidence) = verify_item(
        std::slice::from_ref(&old_clean),
        &ok_suite,
        SuitesFrom::Here,
    );
    assert_eq!(
        state,
        State::NotHeld,
        "an older row alone is no evidence: {evidence}"
    );
    assert!(
        evidence.contains("1 older rows that cannot say"),
        "{evidence}"
    );
    assert_eq!(
        state_of(&[clean_run(), old_clean], &ok_suite),
        State::Held,
        "an older clean row does not hurt a new clean one"
    );
    assert_eq!(
        state_of(&[clean_run(), old_bad], &ok_suite),
        State::NotHeld,
        "an older row that found something does"
    );
}

#[test]
fn c6_7_item1_does_not_tick_over_a_failed_suite_or_one_it_cannot_read() {
    let verifies = [clean_run()];
    assert_eq!(
        state_of(
            &verifies,
            &[suite_detail("processes", 0), suite_detail("vms", 1)]
        ),
        State::NotHeld
    );
    // a row that says neither is not a pass
    assert_eq!(
        state_of(&verifies, &strings(&["processes"])),
        State::NotHeld
    );
}

// ---- item 3: the overflow drill ------------------------------------------------------------------

#[test]
fn x_ar3_ne7_item3_holds_on_a_drill_that_went_well() {
    let rows = [(1_000, overflow::drill_audit(&drill_doc(true)))];
    let (state, evidence) = drill_item(&rows);
    assert_eq!(state, State::Held, "{evidence}");
}

/// N-E7 (b): any `overflow-drill` row ticked the item, a `FAILED: ...` one too.
#[test]
fn x_ar3_ne7_item3_does_not_tick_on_a_drill_that_failed_or_a_row_it_cannot_read() {
    let failed = [(1_000, overflow::drill_audit(&drill_doc(false)))];
    let (state, evidence) = drill_item(&failed);
    assert_eq!(state, State::NotHeld, "{evidence}");
    assert!(evidence.contains("FAILED"), "{evidence}");
    // the text an older azctl wrote
    let old = [(1_000, "overflow: FAILED: put k3: 500".to_string())];
    assert_eq!(drill_item(&old).0, State::NotHeld);
    // a drill that failed after one that went well: the newest counts
    let after = [
        (2_000, overflow::drill_audit(&drill_doc(false))),
        (1_000, overflow::drill_audit(&drill_doc(true))),
    ];
    assert_eq!(drill_item(&after).0, State::NotHeld);
    let unreadable = [(1_000, "overflow: it went".to_string())];
    assert_eq!(drill_item(&unreadable).0, State::NotHeld);
    assert_eq!(drill_item(&[]).0, State::NotHeld);
}

// ---- item 6: 30 days of heartbeats ---------------------------------------------------------------

/// N-E7 (c): "30 days of heartbeats" was `now - min(node_status.reported_at)`, a row every
/// heartbeat overwrites: seconds on a healthy fleet. It is the first heartbeat ever recorded.
#[test]
fn x_ar3_ne7_item6_counts_days_from_the_first_heartbeat_and_wants_no_page() {
    let now = 1_800_000_000;
    let at = azlin_proto::units::UnixSecs::new(now);
    let none: [(String, i64); 0] = [];
    assert_eq!(daily_item(Some(now - 40 * DAYS), at, &none).0, State::Held);
    assert_eq!(daily_item(Some(now - 30 * DAYS), at, &none).0, State::Held);
    let (state, evidence) = daily_item(Some(now - 29 * DAYS), at, &none);
    assert_eq!(state, State::NotHeld, "{evidence}");
    let (state, evidence) = daily_item(None, at, &none);
    assert_eq!(state, State::NotHeld, "{evidence}");
    assert!(evidence.contains("no heartbeat recorded"), "{evidence}");
    let page = [("node_down".to_string(), now - 3 * DAYS)];
    let (state, evidence) = daily_item(Some(now - 40 * DAYS), at, &page);
    assert_eq!(state, State::NotHeld, "{evidence}");
    assert!(
        evidence.contains("1 page(s)") && evidence.contains("node_down"),
        "{evidence}"
    );
}

// ---- the whole report, over a seeded database ----------------------------------------------------

/// Every part of the green database; `green` seeds the ones not named in `leave_out`.
async fn green(ctl: &Ctl, leave_out: &[&str]) {
    ctl.apply_schema().await.unwrap();
    let t = azinit::util::now();
    let has = |part: &str| !leave_out.contains(&part);
    let log = |at: i64, action: &str, detail: String| {
        let sql = "insert into rollout_log(at, actor, action, detail) values(?, 'ctl', ?, ?)";
        ctl.client.execute(sql, args![at, action, detail])
    };
    if has("verify") {
        log(t - DAYS, "verify", clean_run()).await.unwrap();
    }
    if has("suite") {
        log(t - DAYS, "test-chaos", suite_detail("processes", 0))
            .await
            .unwrap();
    }
    if has("drill") {
        let detail = overflow::drill_audit(&drill_doc(true));
        log(t - DAYS, "overflow-drill", detail).await.unwrap();
    }
    if has("rollout") {
        log(t - DAYS, "rollout", "node 1 to v2".into())
            .await
            .unwrap();
    }
    if has("repair") {
        let ev = "insert into node_events(node_id, at, level, kind, message) values(1, ?, 'warning', ?, 'x')";
        for (at, kind) in [
            (t - 20 * DAYS, "disk_failed"),
            (t - 20 * DAYS + 60, "repair_started"),
            (t - 20 * DAYS + 3_600, "repair_finished"),
        ] {
            ctl.client.execute(ev, args![at, kind]).await.unwrap();
        }
    }
    if has("restore") {
        // the token server's request, signed, and finished by the leader
        let signed = azlin_proto::rowsig::restore_insert(&token_master(), "r1", "b1", "", 0, 0);
        ctl.client.execute(&signed.sql, signed.args).await.unwrap();
        let sql = "update restore_requests set status = 'done' where id = 'r1'";
        ctl.client.execute(sql, vec![]).await.unwrap();
        // ... and latched by the token server (ARCH29 9.11): the end item 5 counts is the latch's, never the word of the row
        latch_done(&ctl, "r1", "b1", "", 0, 0).await;
    }
    if has("lockdown") {
        let sql = "insert into lockdown_log(drive, at, action, authorized_by) values('d1', 1, 'lock', 'ctl')";
        ctl.client.execute(sql, vec![]).await.unwrap();
    }
    if has("heartbeat") {
        let sql = "insert into block_stats(block_id, at, stored_bytes) values(1, ?, 0)";
        ctl.client.execute(sql, args![t - 40 * DAYS]).await.unwrap();
    }
}

/// The end of request `id` latched by the token server, as its tick writes it (ARCH29 9.11): what item 5 counts.
async fn latch_done(
    ctl: &crate::ctl::control::Ctl,
    id: &str,
    bucket: &str,
    prefix: &str,
    as_of: i64,
    requested_at: i64,
) {
    let request = azlin_proto::restore_status::Request {
        id: id.into(),
        bucket: bucket.into(),
        prefix: prefix.into(),
        as_of,
        requested_at: azlin_proto::units::UnixSecs::new(requested_at),
    };
    crate::ctl::incident::insert_done_latch(
        ctl,
        &token_master(),
        &request,
        4,
        7,
        azinit::util::now(),
    )
    .await;
}

/// One more thing the seeded database holds.
enum Extra {
    /// A request the token server signed whose row says `done` and that no latch covers: a node's word over a signed request (X-DELTA-OFFSITE6-1).
    SignedDoneWord,
    /// A `rollout_log` row, newer than the green ones.
    Row(&'static str, String),
    /// A page opened a day ago.
    Page,
    /// A table gone: its query fails.
    DropTable(&'static str),
    /// A `done` row a node token wrote: no signature, a count of objects of its own (X-DELTA-OFFSITE4-6).
    ForgedRestore,
    /// Junk rows of shape number `n` of the matrix (X-DELTA-OFFSITE5), each saying `done`.
    Junk(usize),
    /// A `done` row whose report is a REAL infinity (`9e999`, stored through SQL text: JSON has no infinity), a value the
    /// control database's client refuses to read (X-DELTA-OFFSITE5-2).
    InfiniteRestore,
}

/// The report over the green database without `leave_out`, with `extra` added. The database is the
/// local stack's, which the suites record in: the report of another environment reads them there
/// (`x_delta_money_apps_9_*`).
fn run_report(leave_out: &'static [&'static str], extra: Vec<Extra>) -> TrialDoc {
    let dir = tempfile::tempdir().unwrap();
    let out = std::sync::Arc::new(std::sync::Mutex::new(None));
    let slot = out.clone();
    with_master_db(dir.path(), env::DEV, |ctl| async move {
        green(&ctl, leave_out).await;
        let t = azinit::util::now();
        for x in extra {
            match x {
                Extra::Row(action, detail) => {
                    let sql =
                        "insert into rollout_log(at, actor, action, detail) values(?, 'ctl', ?, ?)";
                    ctl.client
                        .execute(sql, args![t, action, detail])
                        .await
                        .unwrap();
                }
                Extra::Page => {
                    let sql = "insert into pages(block_id, kind, message, sent_at) values(1, 'node_down', 'x', ?)";
                    ctl.client.execute(sql, args![t - DAYS]).await.unwrap();
                }
                Extra::DropTable(table) => {
                    let sql = format!("drop table {table}");
                    ctl.client.execute(&sql, vec![]).await.unwrap();
                }
                Extra::SignedDoneWord => {
                    let signed = azlin_proto::rowsig::restore_insert(
                        &token_master(),
                        "r_word",
                        "b1",
                        "",
                        0,
                        1,
                    );
                    ctl.client.execute(&signed.sql, signed.args).await.unwrap();
                    let sql = "update restore_requests set status = 'done', done_at = 1, objects = 99 where id = 'r_word'";
                    ctl.client.execute(sql, vec![]).await.unwrap();
                }
                Extra::ForgedRestore => {
                    let sql = "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, done_at, objects) values('r_forged', 'b1', '', 0, 0, 'done', 1, 99)";
                    ctl.client.execute(sql, vec![]).await.unwrap();
                }
                Extra::InfiniteRestore => {
                    let sql = format!("insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, done_at, objects) values('r_inf', 'b1', '', 0, {t}, 'done', 9e999, 9e999)");
                    ctl.client.execute(&sql, vec![]).await.unwrap();
                }
                Extra::Junk(n) => {
                    use azlin_proto::restore_matrix as matrix;
                    let shapes = matrix::shapes();
                    let shape = shapes.get(n).expect("a shape");
                    let w = matrix::World {
                        bucket: "b1".into(),
                        now: azlin_proto::units::UnixSecs::new(t),
                        request_at: azlin_proto::units::UnixSecs::new(t - 7_200),
                    };
                    for i in 0..shape.count(10, 3) {
                        let mut v = shape.row(n, matrix::Role::Sweep, i, &w).to_vec();
                        if shape.column != "status" {
                            if let Some(word) = v.get_mut(5) {
                                *word = azlin_proto::hrana::Value::Text("done".into());
                            }
                        }
                        ctl.client
                            .execute(&shape.insert_sql(), v)
                            .await
                            .unwrap_or_else(|e| {
                                panic!("{}: the stand-in refused: {e}", shape.name)
                            });
                    }
                }
            }
        }
        let doc = report(&ctl).await.unwrap();
        *slot.lock().unwrap() = Some(doc);
    });
    let doc = out.lock().unwrap().take().expect("the report ran");
    doc
}

fn not_held(doc: &TrialDoc) -> Vec<usize> {
    doc.items
        .iter()
        .enumerate()
        .filter(|(_, i)| i.state != State::Held)
        .map(|(n, _)| n + 1)
        .collect()
}

/// The READY path, which nothing ever ran: a fleet that has everything on record is ready, and the
/// document says so.
#[test]
fn x_ar3_ne7_the_report_is_ready_when_every_item_has_its_evidence() {
    let doc = run_report(&[], vec![]);
    assert!(doc.ready, "{doc:#?}");
    assert_eq!(doc.items.len(), 6);
    assert!(doc.items.iter().all(|i| i.ok && i.state == State::Held));
    assert!(
        !doc.items[0].evidence.contains("of the local stack"),
        "the report of the local stack reads its own rows: {:?}",
        doc.items[0]
    );
    let text = report_text(&doc);
    assert!(
        text.contains("READY") && !text.contains("NOT READY"),
        "{text}"
    );
    assert!(!text.contains("[ ]") && !text.contains("[?]"), "{text}");
}

/// Positive controls: the green database loses one kind of row and exactly that item turns red.
#[test]
fn x_ar3_ne7_each_item_turns_red_when_its_evidence_is_missing() {
    let cases: [(&'static [&'static str], usize); 8] = [
        (&["verify"], 1),
        (&["suite"], 1),
        (&["repair"], 2),
        (&["drill"], 3),
        (&["rollout"], 4),
        (&["restore"], 5),
        (&["lockdown"], 5),
        (&["heartbeat"], 6),
    ];
    for (leave_out, item) in cases {
        let doc = run_report(leave_out, vec![]);
        assert!(!doc.ready, "without {leave_out:?}: {doc:#?}");
        assert_eq!(
            not_held(&doc),
            vec![item],
            "without {leave_out:?}: {doc:#?}"
        );
    }
}

/// ... and gets the one row that says it went badly.
#[test]
fn x_ar3_ne7_each_item_turns_red_when_a_row_says_it_went_badly() {
    let mut etag = report_of(120, 0);
    etag.etag_mismatch.push("k: etag x != md5".into());
    etag.ok = false;
    let spoilt: Vec<(&str, usize, Extra)> = vec![
        (
            "an etag mismatch",
            1,
            Extra::Row("verify", verify::audit_detail(&etag, false)),
        ),
        (
            "a failed suite",
            1,
            Extra::Row("test-e2e", suite_detail("vms", 1)),
        ),
        (
            "a failed drill",
            3,
            Extra::Row("overflow-drill", overflow::drill_audit(&drill_doc(false))),
        ),
        ("a page", 6, Extra::Page),
    ];
    for (what, item, extra) in spoilt {
        let doc = run_report(&[], vec![extra]);
        assert!(!doc.ready, "{what}: {doc:#?}");
        assert_eq!(not_held(&doc), vec![item], "{what}: {doc:#?}");
    }
}

/// X-DELTA-OFFSITE4-6: item 5 ("a restore ran") counted the rows that say `done`, and a node token can
/// write one: one INSERT ticked the evidence a go-live rests on. Now only a request the token server signed
/// counts. A forged row alone leaves the item open and says why; beside the one the token server signed it
/// is not counted and said. On the old code the forged row ticks the item (first failing assertion: the
/// item is held).
#[test]
fn x_delta_offsite4_6_a_done_row_a_node_token_wrote_does_not_tick_item_5() {
    let doc = run_report(&["restore"], vec![Extra::ForgedRestore]);
    assert!(!doc.ready, "{doc:#?}");
    assert_eq!(not_held(&doc), vec![5], "{doc:#?}");
    let five = &doc.items[4];
    assert_eq!(five.state, State::NotHeld, "{five:?}");
    assert!(
        five.evidence.contains("0 restores done") && five.evidence.contains("altered"),
        "{five:?}"
    );
    // the control: beside a request the token server signed, the forged row is said and not counted
    let doc = run_report(&[], vec![Extra::ForgedRestore]);
    let five = &doc.items[4];
    assert_eq!(five.state, State::Held, "{five:?}");
    assert!(
        five.evidence.contains("1 restores done")
            && five
                .evidence
                .contains("1 row(s) say done and no verified latch covers them"),
        "{five:?}"
    );
}

/// X-DELTA-OFFSITE6-1 (ARCH29 9.11, P-C): item 5 counts the ends the token server LATCHED, not the word of a request the token server signed. A signed
/// request whose row says `done` and that no latch covers leaves the item open and says it is not counted; beside the one the token server latched it is
/// said and not counted. On the old code the signed row with the word ticks the item (first failing assertion: the item is held).
#[test]
fn x_delta_offsite6_1_a_signed_request_that_says_done_and_has_no_latch_does_not_tick_item_5() {
    let doc = run_report(&["restore"], vec![Extra::SignedDoneWord]);
    assert!(!doc.ready, "{doc:#?}");
    assert_eq!(not_held(&doc), vec![5], "{doc:#?}");
    let five = &doc.items[4];
    assert_eq!(five.state, State::NotHeld, "{five:?}");
    assert!(
        five.evidence.contains("0 restores done")
            && five
                .evidence
                .contains("1 row(s) say done and no verified latch covers them"),
        "{five:?}"
    );
    // the control: beside a request the token server latched, the word is said and not counted
    let doc = run_report(&[], vec![Extra::SignedDoneWord]);
    let five = &doc.items[4];
    assert_eq!(five.state, State::Held, "{five:?}");
    assert!(
        five.evidence.contains("1 restores done")
            && five
                .evidence
                .contains("1 row(s) say done and no verified latch covers them"),
        "{five:?}"
    );
}

/// A query that fails is an item nobody could read, not "0 restores done".
#[test]
fn x_ar3_ne7_an_item_whose_evidence_cannot_be_read_is_unread_and_the_report_is_not_ready() {
    let doc = run_report(&[], vec![Extra::DropTable("lockdown_log")]);
    assert!(!doc.ready, "{doc:#?}");
    let five = &doc.items[4];
    assert_eq!(five.state, State::Unread, "{five:?}");
    assert!(
        !five.ok && five.evidence.contains("could not read"),
        "{five:?}"
    );
    assert_eq!(not_held(&doc), vec![5]);
    let text = report_text(&doc);
    assert!(text.contains("[?]") && text.contains("NOT READY"), "{text}");
    let json = serde_json::to_value(&doc).unwrap();
    assert_eq!(json["items"][4]["state"], "unread");
    assert_eq!(json["items"][4]["ok"], false);
}

// ---- the suites' rows: recorded in the local stack, read by the report of any environment --------

/// The local stack's control plane: a second stand-in database on a port of its own, `dev.json` in
/// `state` naming it as `azctl dev up` writes it, the schema applied. The report's database is the
/// environment's.
async fn a_local_stack(state: &std::path::Path) -> Ctl {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let db = std::sync::Arc::new(crate::localdb::Standin::open(None, None).unwrap());
    tokio::spawn(crate::localdb::serve(listener, db));
    let dev_json = dev::DevJson {
        control_url: format!("libsql://{addr}?tls=0"),
        ..dev::DevJson::default()
    };
    std::fs::write(
        state.join("dev.json"),
        serde_json::to_vec(&dev_json).unwrap(),
    )
    .unwrap();
    let stack = local_stack().expect("dev.json names a stack");
    stack.apply_schema().await.unwrap();
    stack
}

async fn rows_of_action(ctl: &Ctl, action: &str) -> i64 {
    let sql = "select count(*) as n from rollout_log where action = ?";
    count(ctl, sql, args![action]).await.unwrap()
}

/// X-DELTA-MONEY-APPS-9: `azctl test ..` records a suite in the local stack and never in the
/// trial's database, and item 1 wanted a passed suite among the rows of the database it reads - so
/// the report of the trial could not hold it. The writer (`record_suite`) and the report run
/// against two databases: the trial's, green but for the suite, and the stack's.
#[test]
fn x_delta_money_apps_9_the_report_of_the_trial_counts_the_suites_the_local_stack_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().to_path_buf();
    let inner = state.clone();
    with_master_db(&state, "trial", |trial| async move {
        // everything the trial's database holds, but a suite's row
        green(&trial, &["suite"]).await;
        let stack = a_local_stack(&inner).await;

        // no suite has run: item 1 is open, and says where it looked
        let doc = report(&trial).await.unwrap();
        assert_eq!(not_held(&doc), vec![1], "{doc:#?}");
        assert!(
            doc.items[0]
                .evidence
                .contains("0 suite runs of the local stack"),
            "{:?}",
            doc.items[0]
        );

        // `azctl test e2e` passed: its row goes to the stack, and the trial's report counts it there
        record_suite("test-e2e", "processes", 0)
            .await
            .expect("recorded in the local stack");
        let doc = report(&trial).await.unwrap();
        assert!(doc.ready, "{doc:#?}");
        assert!(
            doc.items[0]
                .evidence
                .contains("1 suite runs of the local stack (1 passed, 0 failed"),
            "{:?}",
            doc.items[0]
        );
        assert_eq!(rows_of_action(&stack, "test-e2e").await, 1);
        assert_eq!(
            rows_of_action(&trial, "test-e2e").await,
            0,
            "the trial's database never received the row"
        );

        // a run that failed turns it red again
        record_suite("test-e2e", "vms", 1).await.unwrap();
        let doc = report(&trial).await.unwrap();
        assert_eq!(not_held(&doc), vec![1], "{doc:#?}");
        assert!(
            doc.items[0].evidence.contains("1 failed"),
            "{:?}",
            doc.items[0]
        );

        // a stack that cannot be read is an item nobody could read, not "no suite ran"
        stack
            .client
            .execute("drop table rollout_log", vec![])
            .await
            .unwrap();
        let doc = report(&trial).await.unwrap();
        let one = &doc.items[0];
        assert_eq!(one.state, State::Unread, "{one:?}");
        assert!(
            one.evidence
                .contains("the suite runs are kept in the local stack"),
            "{one:?}"
        );
        assert_eq!(not_held(&doc), vec![1]);
    });
}

/// With no local stack there is nowhere the suites' rows are: item 1 of another environment's
/// report is unread and says why, and a suite's outcome is refused with the same reason - the
/// rows of the report's own database are not the suites' (nothing writes one there).
#[test]
fn x_delta_money_apps_9_without_a_local_stack_the_trial_s_item_1_is_unread_and_says_why() {
    let dir = tempfile::tempdir().unwrap();
    with_master_db(dir.path(), "trial", |trial| async move {
        green(&trial, &[]).await;
        let doc = report(&trial).await.unwrap();
        let one = &doc.items[0];
        assert_eq!(one.state, State::Unread, "{one:?}");
        assert!(
            one.evidence
                .contains("the suite runs are kept in the local stack")
                && one.evidence.contains("azctl dev up"),
            "{one:?}"
        );
        assert_eq!(not_held(&doc), vec![1], "{doc:#?}");
        let err = record_suite("test-e2e", "processes", 0)
            .await
            .expect_err("there is no stack to record in");
        assert!(format!("{err:#}").contains("azctl dev up"), "{err:#}");
    });
}

/// X-DELTA-OFFSITE5-2: item 5 reads the newest 200 `done` rows with the seven bounded columns and counts the ones the token
/// server signed. `select *` made ten rows of a megabyte, or a value the client refuses, an error: the item went unread and
/// the trial could not be called ready for want of a read the junk made fail. With rows of every shape the stand-in takes,
/// each saying `done`: the item is held, counts the one signed request and says the rest do not verify.
#[test]
fn x_delta_offsite5_2_trial_item_5_reads_through_junk_of_every_shape() {
    use azlin_proto::restore_matrix as matrix;
    for (n, shape) in matrix::shapes().iter().enumerate() {
        if shape.refused || shape.name.contains("9e999") {
            continue;
        }
        let doc = run_report(&[], vec![Extra::Junk(n)]);
        let item = &doc.items[4];
        assert!(
            item.ok && item.state == State::Held,
            "{}: item 5 is held through the junk: {item:?}",
            shape.name
        );
        assert!(
            item.evidence.starts_with("1 restores done"),
            "{}: only the request the token server signed counts: {}",
            shape.name,
            item.evidence
        );
    }
}

/// X-DELTA-OFFSITE5-2, the value the client refuses: a `done` row whose report is `9e999`. `select *` carried it to the
/// client, which refuses a value that does not read: the whole read failed and item 5 went unread. The seven columns the item uses
/// are bounded in SQL and do not hold the report: the item is held and counts the one signed request. On the old code the item
/// is not held (it is unread, with the client's words).
#[test]
fn x_delta_offsite5_2_a_value_the_client_refuses_does_not_make_item_5_unread() {
    let doc = run_report(&[], vec![Extra::InfiniteRestore]);
    let item = &doc.items[4];
    assert!(
        item.ok && item.state == State::Held,
        "item 5 is held: {item:?}"
    );
    assert!(
        item.evidence.starts_with("1 restores done"),
        "{}",
        item.evidence
    );
}
