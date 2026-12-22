//! ARCH31-4R (ARCH29 9.11): the token server's half of the restore latch, through the production path (`Service::handle` for the poll and the
//! cap, the tick's `latch::tick`) over the SQLite stand-in with the real DDL. Each test names the property it keeps - P-A a signed restore
//! request is answered whatever a node writes into the database; P-B a round's work is bounded by what it asks for; P-C the poll never reads a
//! node's word as the truth about a restore - and the architecture section (`planning/architecture.md` 2.17, S43, 4.1).
//!
//! A child of `limits_counted_tests`, whose worlds and readers it uses.

use super::*;

/// [`node_report`] for the request `signed_row(id, _, at)` made.
fn report(
    db: &Sqlite,
    id: &str,
    at: i64,
    status: rl::ReportStatus,
    done_at: Option<i64>,
    objects: Option<i64>,
    error: Option<&str>,
) {
    node_report(db, &request_of(id, at), status, done_at, objects, error);
}

/// A latch row the token server wrote for `id` (a request made at `at`): signed by the token master, as `latch::write_latch` makes it.
fn latch_row(db: &Sqlite, id: &str, at: i64, status: rl::ReportStatus, latched_at: i64) {
    db.exec(&latch_row_sql(id, at, status, latched_at));
}

/// The statement [`latch_row`] runs.
fn latch_row_sql(id: &str, at: i64, status: rl::ReportStatus, latched_at: i64) -> String {
    let mut o = rl::Outcome {
        request_id: id.into(),
        status,
        done_at: status.terminal().then(|| UnixSecs::new(latched_at)),
        objects: status.terminal().then_some(7),
        error: None,
        node_id: 4,
        report_sig: "A".repeat(azlin_proto::keys::ed::SIG_B64_LEN),
        latched_at: UnixSecs::new(latched_at),
        sig: None,
    };
    o.sig = Some(master().sign_row(&rl::outcome_msg(
        &o,
        &rl::request_digest(&request_of(id, at)),
    )));
    format!(
        "insert into restore_outcomes(request_id, status, done_at, objects, error, node_id, report_sig, latched_at, sig) values('{id}', '{}', {}, {}, null, 4, '{}', {latched_at}, '{}')",
        status.as_str(),
        o.done_at.map_or("null".to_string(), |d| d.get().to_string()),
        o.objects.map_or("null".to_string(), |v| v.to_string()),
        o.report_sig,
        o.sig.clone().unwrap_or_default()
    )
}

fn tick(svc: &Service<Sqlite>, now: i64) -> crate::latch::TickFound {
    latch_tick(svc, now)
}

// ---- the poll ---------------------------------------------------------------------------------------------------------------

/// P-C (4.1, 2.17; X-DELTA-OFFSITE6-1, X-AR2-A4): a node token's word over a signed request - `done`, objects, a time, no signature of the
/// node's over them - is no answer: the poll says `queued` and carries none of the numbers.
#[test]
fn x_delta_offsite6_1_a_node_tokens_done_word_over_a_signed_request_is_no_answer() {
    let (svc, db) = paid_drive();
    db.exec(&signed_row("r_1", "queued", T - 60));
    db.exec(&format!(
        "update restore_requests set status = 'done', done_at = {T}, objects = 99, error = 'x' where id = 'r_1'"
    ));
    let r = poll(&svc, "r_1");
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let b = body_of(&r);
    assert_eq!(b["status"], "queued", "the poll read a node's word: {b}");
    assert!(
        b["objects"].is_null() && b["error"].is_null() && b["done_at"].is_null(),
        "{b}"
    );
}

/// P-C: a report the node signed is answered from the evidence the moment the row carries it, with the Worker's clock and not the node's; and
/// the poll writes NOTHING (a GET that writes can fail the customer's poll: X-DELTA-4RD-10).
#[test]
fn a_report_the_node_signed_is_answered_from_its_evidence_and_the_poll_writes_nothing() {
    let (svc, db) = paid_drive();
    plant_node(&db, 4, true);
    db.exec(&signed_row("r_1", "queued", T - 60));
    report(
        &db,
        "r_1",
        T - 60,
        rl::ReportStatus::Done,
        Some(T - 5),
        Some(7),
        None,
    );
    let r = poll(&svc, "r_1");
    let b = body_of(&r);
    assert_eq!(b["status"], "done", "{b}");
    assert_eq!(b["objects"], 7);
    assert_eq!(
        b["done_at"],
        azlin_proto::time::rfc3339(T),
        "the poll's own clock, never the node's done_at: {b}"
    );
    assert_eq!(
        db.count("from restore_outcomes"),
        0,
        "the poll wrote a latch row"
    );
    // an edit of any signed column afterwards breaks the signature: no report
    db.exec("update restore_requests set objects = 8 where id = 'r_1'");
    assert_eq!(body_of(&poll(&svc, "r_1"))["status"], "queued");
}

/// P-C: a report of a node whose `nodes` row a token master did not sign (a node token wrote it) is no report.
#[test]
fn a_report_of_a_node_whose_row_does_not_verify_is_no_report() {
    let (svc, db) = paid_drive();
    plant_node(&db, 4, false);
    db.exec(&signed_row("r_1", "queued", T - 60));
    report(
        &db,
        "r_1",
        T - 60,
        rl::ReportStatus::Done,
        Some(T - 5),
        Some(7),
        None,
    );
    assert_eq!(body_of(&poll(&svc, "r_1"))["status"], "queued");
    assert_eq!(tick(&svc, T).latched, 0);
    assert_eq!(db.count("from restore_outcomes"), 0);
}

/// P-C (X-DELTA-4RD-12): a request older than the reach that nobody reported on answers `queued` with the hint "not started: ask again"
/// (derived, never stored); a younger one answers plain `queued`; a `running` report or latch takes the hint away.
#[test]
fn x_delta_4rd_12_a_request_nobody_began_tells_its_customer_to_ask_again() {
    let (svc, db) = paid_drive();
    plant_node(&db, 4, true);
    db.exec(&signed_row("r_old", "queued", T - 2 * 3_600));
    db.exec(&signed_row("r_new", "queued", T - 60));
    let (old, new) = (body_of(&poll(&svc, "r_old")), body_of(&poll(&svc, "r_new")));
    assert_eq!(
        (old["status"].as_str(), old["error"].as_str()),
        (Some("queued"), Some("not started: ask again")),
        "{old}"
    );
    assert_eq!(
        (new["status"].as_str(), new["error"].is_null()),
        (Some("queued"), true),
        "{new}"
    );
    report(
        &db,
        "r_old",
        T - 2 * 3_600,
        rl::ReportStatus::Running,
        None,
        None,
        None,
    );
    let again = body_of(&poll(&svc, "r_old"));
    assert_eq!(again["status"], "running", "{again}");
    assert_eq!(db.count("from restore_requests"), 2);
}

// ---- the latch: the tick, the first terminal report, squatters ---------------------------------------------------------------------

/// P-A, P-C (4.1): the tick latches the first verified terminal report; the poll then answers the latch (its `latched_at`), a LATER report of
/// the node that says `failed` changes nothing, and a second tick writes nothing.
#[test]
fn the_tick_latches_the_first_terminal_report_and_a_later_one_changes_nothing() {
    let (svc, db) = paid_drive();
    plant_node(&db, 4, true);
    db.exec(&signed_row("r_1", "queued", T - 60));
    report(
        &db,
        "r_1",
        T - 60,
        rl::ReportStatus::Done,
        Some(T - 5),
        Some(7),
        None,
    );
    let found = tick(&svc, T + 30);
    assert_eq!(found.latched, 1);
    assert_eq!(db.count("from restore_outcomes where status = 'done'"), 1);
    // the node writes a different end afterwards (a node key's lie, or a bug): the first one stands
    report(
        &db,
        "r_1",
        T - 60,
        rl::ReportStatus::Failed,
        Some(T),
        None,
        Some("late"),
    );
    assert_eq!(tick(&svc, T + 60).latched, 0);
    assert_eq!(
        db.count("from restore_outcomes"),
        1,
        "a second terminal row was written"
    );
    let r = body_of(&poll(&svc, "r_1"));
    assert_eq!(r["status"], "done", "{r}");
    assert_eq!(
        r["done_at"],
        azlin_proto::time::rfc3339(T + 30),
        "the latch's own time: {r}"
    );
}

/// P-A (4.1): a node token that squats the latch's key with a row of its own (a signature no master made) does not keep the true latch out: the
/// tick deletes the row that does not verify and writes the true one; the poll never believed the squatter.
#[test]
fn a_squatter_in_the_latch_is_replaced_and_never_believed() {
    let (svc, db) = paid_drive();
    plant_node(&db, 4, true);
    db.exec(&signed_row("r_1", "queued", T - 60));
    db.exec(&format!(
        "insert into restore_outcomes(request_id, status, done_at, objects, error, node_id, report_sig, latched_at, sig) values('r_1', 'done', {T}, 99, null, 4, 'x', {T}, 'forged')"
    ));
    assert_eq!(
        body_of(&poll(&svc, "r_1"))["status"],
        "queued",
        "the poll believed a forged latch row"
    );
    report(
        &db,
        "r_1",
        T - 60,
        rl::ReportStatus::Done,
        Some(T - 5),
        Some(7),
        None,
    );
    assert_eq!(tick(&svc, T).latched, 1);
    assert_eq!(db.count("from restore_outcomes"), 1);
    let r = body_of(&poll(&svc, "r_1"));
    assert_eq!(
        (r["status"].as_str(), r["objects"].as_i64()),
        (Some("done"), Some(7)),
        "{r}"
    );
}

/// P-A (4.1, ARCH29 9.11.4): the first terminal row wins a RACE between two ticks. The second tick read the latch rows before the first one wrote its
/// terminal row and inserts its own after it: the unique index keeps the first row and the insert changes nothing (`insert or ignore`), so the time the
/// customer is shown (`latched_at`) never moves. With `insert or replace` the second tick would replace the first row and move it.
#[test]
fn the_first_terminal_row_wins_a_race_between_two_ticks() {
    let (svc, db) = paid_drive();
    plant_node(&db, 4, true);
    db.exec(&signed_row("r_1", "queued", T - 60));
    report(
        &db,
        "r_1",
        T - 60,
        rl::ReportStatus::Done,
        Some(T - 5),
        Some(7),
        None,
    );
    // the other tick's row, signed by the same master, lands between this tick's read and its insert
    db.interleave(
        "into restore_outcomes(",
        &latch_row_sql("r_1", T - 60, rl::ReportStatus::Done, T - 100),
    );
    let found = tick(&svc, T);
    db.assert_spent();
    assert_eq!(
        found.latched, 0,
        "the second insert wrote nothing: {found:?}"
    );
    assert_eq!(
        db.column("select latched_at from restore_outcomes where request_id = 'r_1'"),
        vec![Some((T - 100).to_string())],
        "the row that stands is the first one's"
    );
}

/// P-C (4.1): a `running` report is latched once, by the first tick that finds it (the time the leader began, as the Worker saw it), never moves, and
/// does not shadow the end: the terminal report that follows is latched beside it and the poll answers the end; the page counts a request with a
/// fresh `running` latch as reported.
#[test]
fn a_running_report_is_latched_once_and_never_shadows_the_end() {
    let (svc, db) = paid_drive();
    plant_node(&db, 4, true);
    db.exec(&signed_row("r_1", "queued", T - 2 * 3_600));
    report(
        &db,
        "r_1",
        T - 2 * 3_600,
        rl::ReportStatus::Running,
        None,
        None,
        None,
    );
    assert_eq!(body_of(&poll(&svc, "r_1"))["status"], "running");
    let first = tick(&svc, T);
    assert_eq!((first.latched, first.unreported), (1, 0), "{first:?}");
    assert_eq!(
        tick(&svc, T + 60).latched,
        0,
        "a second tick writes nothing"
    );
    assert_eq!(
        db.column("select latched_at from restore_outcomes where request_id = 'r_1' and status = 'running'"),
        vec![Some(T.to_string())],
        "the first stamp is kept"
    );
    report(
        &db,
        "r_1",
        T - 2 * 3_600,
        rl::ReportStatus::Done,
        Some(T + 90),
        Some(7),
        None,
    );
    assert_eq!(tick(&svc, T + 120).latched, 1);
    assert_eq!(
        db.count("from restore_outcomes"),
        2,
        "the running row and the end"
    );
    assert_eq!(body_of(&poll(&svc, "r_1"))["status"], "done");
}

/// P-A (4.1, ARCH29 9.11.4): a node token's squatter at the true row's key does not keep the true latch out, whatever it looks like: the unique key
/// `restore_outcomes_one_end` refuses an insert beside ANY row of the request whose status is not `running` (a terminal status of the other word, a
/// status that is none) and the primary key one of the same status. A row that reads (the shape of the table, a signature that is none) is deleted by
/// compare-and-swap on its signature, one that no read can name (a text where a number belongs, a signature past its bound, a status of no word) by its
/// shape; the true row is written in the same tick and the poll answers it.
#[test]
fn a_squatter_does_not_keep_the_true_latch_out_whatever_it_looks_like() {
    let row = |status: &str, done_at: &str, node: &str, report_sig: &str, latched: &str| {
        format!("insert into restore_outcomes(request_id, status, done_at, objects, error, node_id, report_sig, latched_at, sig) values('r_1', '{status}', {done_at}, null, null, {node}, {report_sig}, {latched}, 'forged')")
    };
    let long = format!("'{}'", "A".repeat(2_000));
    for squat in [
        // reads: a row of the shape with a signature no master made, under the same status and under the other terminal one
        row("done", "null", "4", "'x'", &T.to_string()),
        row("failed", "null", "4", "'x'", &T.to_string()),
        // no read can name them
        row("done", "null", "'x'", "'x'", &T.to_string()),
        row("done", "null", "4", "'x'", "'late'"),
        row("done", "'now'", "4", "'x'", &T.to_string()),
        row("done", "null", "4", &long, &T.to_string()),
        row("failed", "null", "'x'", "'x'", &T.to_string()),
        row("cancelled", "null", "4", "'x'", &T.to_string()),
        row("", "null", "4", "'x'", &T.to_string()),
    ] {
        let (svc, db) = paid_drive();
        plant_node(&db, 4, true);
        db.exec(&signed_row("r_1", "queued", T - 60));
        db.exec(&squat);
        assert_eq!(body_of(&poll(&svc, "r_1"))["status"], "queued", "{squat}");
        report(
            &db,
            "r_1",
            T - 60,
            rl::ReportStatus::Done,
            Some(T - 5),
            Some(7),
            None,
        );
        assert_eq!(tick(&svc, T).latched, 1, "{squat}");
        assert_eq!(db.count("from restore_outcomes"), 1, "{squat}");
        let r = body_of(&poll(&svc, "r_1"));
        assert_eq!(
            (r["status"].as_str(), r["objects"].as_i64()),
            (Some("done"), Some(7)),
            "{squat}: {r}"
        );
    }
    // a running report: the squatter at its own key goes the same way
    let (svc, db) = paid_drive();
    plant_node(&db, 4, true);
    db.exec(&signed_row("r_1", "queued", T - 60));
    db.exec(&row("running", "null", "'x'", "'x'", &T.to_string()));
    report(
        &db,
        "r_1",
        T - 60,
        rl::ReportStatus::Running,
        None,
        None,
        None,
    );
    assert_eq!(tick(&svc, T).latched, 1);
    assert_eq!(
        db.column("select node_id from restore_outcomes where request_id = 'r_1'"),
        vec![Some("4".to_string())],
        "the true running row replaced the squatter"
    );
}

/// X-DELTA-4RD-7: a node whose clock is an hour off still latches: the Worker's `latched_at` is what the customer sees.
#[test]
fn x_delta_4rd_7_a_node_whose_clock_is_an_hour_off_still_latches() {
    let (svc, db) = paid_drive();
    plant_node(&db, 4, true);
    db.exec(&signed_row("r_1", "queued", T - 60));
    report(
        &db,
        "r_1",
        T - 60,
        rl::ReportStatus::Done,
        Some(T + 3_600),
        Some(7),
        None,
    );
    assert_eq!(tick(&svc, T).latched, 1);
}

/// P-A (R14, X-DELTA-4RD-4): the tick counts the requests older than the reach that nobody reported on, and counts a `running` latch younger than
/// a day as a report and an older one as none: a node key's `running` mutes the page for a day, not for ever.
#[test]
fn the_tick_counts_the_requests_nobody_reported_on() {
    let (svc, db) = paid_drive();
    plant_node(&db, 4, true);
    db.exec(&signed_row("r_young", "queued", T - 60));
    db.exec(&signed_row("r_old", "queued", T - 2 * 3_600));
    let found = tick(&svc, T);
    assert_eq!(
        (found.unreported, found.oldest.get()),
        (1, 2 * 3_600),
        "{found:?}"
    );
    // the young one ends (its end is latched), so the ticks below judge the old one alone as the hours go by
    latch_row(&db, "r_young", T - 60, rl::ReportStatus::Done, T - 30);
    // a leader began the old one and its running latch is fresh: reported
    latch_row(
        &db,
        "r_old",
        T - 2 * 3_600,
        rl::ReportStatus::Running,
        T - 600,
    );
    assert_eq!(tick(&svc, T).unreported, 0);
    // a day later the running latch is stale: unreported again
    assert_eq!(tick(&svc, T + 25 * 3_600 - 600 + 1).unreported, 1);
    // a terminal latch ends it
    latch_row(&db, "r_old", T - 2 * 3_600, rl::ReportStatus::Done, T);
    assert_eq!(tick(&svc, T + 3_600).unreported, 0);
    let msg = crate::latch::unreported_message(&found);
    assert!(
        msg.contains("1 request(s)") && !msg.contains("d-x") && !msg.contains("r_old"),
        "{msg}"
    );
}

/// P-B (4.1): a flood of 1,200 well-formed junk rows in the window is counted as junk and not worked, and the tick still ends: its work is its
/// five pages of 200 visited rows, whatever the table holds.
#[test]
fn a_flood_of_junk_rows_costs_the_tick_five_pages_and_is_counted() {
    let (svc, db) = paid_drive();
    plant_waiting_junk(&db, 1_200, T - 120);
    let found = tick(&svc, T);
    assert!(
        found.cut,
        "the window was cut at the thousand newest rows: {found:?}"
    );
    assert!(
        found.junk >= 1_000 - 20,
        "the junk the tick saw was counted: {found:?}"
    );
    assert_eq!(found.latched, 0);
}

// ---- the cap ---------------------------------------------------------------------------------------------------------------------

/// P-A, P-C (X-OFFSITE2-1, X-DELTA-4RD-3): the cap counts the signed requests that WAIT - no terminal latch row - within the six days a request can
/// run, whatever word their row says; a finished request a node token flips back to `queued` does not count once the token server's latch says it
/// ended; a long restore (a `running` latch) counts for as long as it runs and a request nobody began that is older than the reach does not.
#[test]
fn the_cap_counts_what_waits_by_the_latch_and_not_by_the_word() {
    // three signed requests made a minute ago wait, whatever their rows say
    for word in ["queued", "running", "done"] {
        let (svc, db) = paid_drive();
        for id in ["r_1", "r_2", "r_3"] {
            db.exec(&signed_row(id, word, T - 60));
        }
        let r = ask_restore(&svc);
        assert_eq!(
            r.status,
            429,
            "three requests that no latch ended, the row saying {word}: {}",
            body_of(&r)
        );
    }
    // the token server's latch says they ended: the word a node token puts back counts for nothing
    let (svc, db) = paid_drive();
    for id in ["r_1", "r_2", "r_3"] {
        db.exec(&signed_row(id, "queued", T - 600));
        latch_row(&db, id, T - 600, rl::ReportStatus::Done, T - 300);
    }
    let r = ask_restore(&svc);
    assert_eq!(r.status, 202, "{}", body_of(&r));
    // a long restore: three hours old, a running latch, counts; the same age with nothing behind it does not
    let (svc, db) = paid_drive();
    for id in ["r_1", "r_2", "r_3"] {
        db.exec(&signed_row(id, "queued", T - 3 * 3_600));
        latch_row(&db, id, T - 3 * 3_600, rl::ReportStatus::Running, T - 3_000);
    }
    assert_eq!(
        ask_restore(&svc).status,
        429,
        "three restores that are running"
    );
    let (svc, db) = paid_drive();
    for id in ["r_1", "r_2", "r_3"] {
        db.exec(&signed_row(id, "queued", T - 3 * 3_600));
    }
    assert_eq!(
        ask_restore(&svc).status,
        202,
        "three requests nobody began are not waiting"
    );
    // past the six days nothing counts
    let (svc, db) = paid_drive();
    for id in ["r_1", "r_2", "r_3"] {
        db.exec(&signed_row(id, "queued", T - 7 * 86_400));
        latch_row(
            &db,
            id,
            T - 7 * 86_400,
            rl::ReportStatus::Running,
            T - 7 * 86_400,
        );
    }
    assert_eq!(ask_restore(&svc).status, 202);
}

/// P-A, P-C: a latch row a node token forged for a request cannot make the cap count MORE (it only lowers it), and the poll and the leader read the
/// verified rows only; the anti-join is the only place the cap reads a row it cannot verify.
#[test]
fn a_forged_latch_row_only_lowers_the_cap() {
    let (svc, db) = paid_drive();
    for id in ["r_1", "r_2"] {
        db.exec(&signed_row(id, "queued", T - 60));
    }
    db.exec(&format!(
        "insert into restore_outcomes(request_id, status, done_at, objects, error, node_id, report_sig, latched_at, sig) values('r_1', 'done', {T}, 1, null, 4, 'x', {T}, 'forged')"
    ));
    // r_1's forged latch hides it from the count (a fourth request may be queued: harmless); r_2 counts; the new request is the second
    let r = ask_restore(&svc);
    assert_eq!(r.status, 202, "{}", body_of(&r));
}
