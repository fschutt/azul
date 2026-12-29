//! Limits counted inside the insert, and facts written as one transaction (REVIEW28 T1-4,
//! X-AR1-12, X-AR1-13, X-AR1-14's token side), on Turso's SQL: each test runs the request on the
//! SQLite stand-in with the other writer's statements committed right before the guarded write
//! (`Sqlite::interleave`), or with the second statement of a pair failing (`fail_once`), so the
//! guard's own SQL decides - not a script answering it. Each has its control.
//!
//! A child of `repeats_sqlite_tests`, whose worlds and readers it uses.

use super::*;
use crate::cuts::every_cut;
use crate::sqlite_db::{change_bucket, seed_drive, sqlite_service};
use azlin_contract::{archive_statement, device_key_statement};
use azlin_proto::control::ReadOnlyWhy;
use azlin_proto::nodesig::NodeSigned;
use azlin_proto::restore_latch as rl;
use azlin_proto::units::UnixSecs;

// ---- the restore queue ----------------------------------------------------------------------

/// A restore of `d-x` already queued: what an earlier request left, made a minute before [`T`] (a request that waits: the cap counts
/// the requests made within the reach that no latch ended, ARCH29 9.11.5) and signed as the token server signs it (the cap counts only
/// the rows it signed, X-OFFSITE2-1).
fn queued_restore(id: &str) -> String {
    let sig = master().sign_row(&rowsig::restore_msg(id, "d-x", "old/", 1, T - 60));
    format!(
        "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, sig) values('{id}', 'd-x', 'old/', 1, {}, 'queued', '{sig}')",
        T - 60
    )
}

/// A row a node token writes: no signature, the word `queued`, made a minute before [`T`].
fn forged_restore(id: &str) -> String {
    format!(
        "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status) values('{id}', 'd-x', 'old/', 1, {}, 'queued')",
        T - 60
    )
}

/// A row a node token writes that has the shape the token server writes: a signature's length of text no generation made,
/// the word `queued`, made a minute before [`T`]. SQL cannot tell it from a request; the cap reads it and finds it unsigned.
fn forged_shaped(id: &str) -> String {
    let sig = "A".repeat(azlin_proto::keys::ed::SIG_B64_LEN);
    format!(
        "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, sig) values('{id}', 'd-x', 'old/', 1, {}, 'queued', '{sig}')",
        T - 60
    )
}

/// REVIEW28 T1-4: a drive's restores at once are counted in the insert that queues them. The
/// count was a read before the write: requests sent together, each under its own idempotency
/// key, all read two and all queued one, and the leader got as many whole-drive restores as the
/// client cared to send. Here another request queues the third restore between this one's read
/// and its write: this one finds three with its own and is refused whole - no row, no log line,
/// no kept answer. The control has a place free.
#[test]
fn t1_4_restores_sent_at_once_never_pass_their_limit() {
    let restore = || {
        let body = json!({"prefix": "docs/", "as_of": T - 3600}).to_string();
        call("POST", "/v1/drives/d_x/restore", &body)
    };
    let (svc, db) = paid_drive();
    db.exec(&queued_restore("r_1"));
    db.exec(&queued_restore("r_2"));
    db.interleave("insert into restore_requests", &queued_restore("r_3"));
    let r = ask(&svc, restore(), T);
    assert_eq!(r.status, 429, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "too_many_restores");
    db.assert_spent();
    assert_eq!(db.count("from restore_requests"), 3, "no fourth restore");
    assert_eq!(
        db.count("from lockdown_log where action = 'restore_requested'"),
        0
    );
    assert_eq!(db.count("from idempotent_answers"), 0, "no answer kept");
    // the control: a place is free
    let (svc, db) = paid_drive();
    db.exec(&queued_restore("r_1"));
    db.exec(&queued_restore("r_2"));
    let r = ask(&svc, restore(), T);
    assert_eq!(r.status, 202, "{}", body_of(&r));
    assert_eq!(db.count("from restore_requests"), 3);
}

/// X-OFFSITE2-1: the cap of three restores at once counts the rows the token server signed. A node
/// token that wrote unsigned `queued` rows (with no signature, or one that does not verify) used them
/// up, and the customer's restore was refused 429 until the leader refused them one round at a time.
/// Eight such rows, and the customer's restore is queued; the control: three SIGNED rows still refuse
/// the fourth; and forged rows beside two signed ones leave the third place free. On the old code the
/// first request answers 429.
#[test]
fn x_offsite2_1_rows_a_node_token_wrote_do_not_use_up_the_cap() {
    let restore = || {
        let body = json!({"prefix": "docs/", "as_of": T - 3600}).to_string();
        call("POST", "/v1/drives/d_x/restore", &body)
    };
    let (svc, db) = paid_drive();
    for i in 0..5 {
        db.exec(&forged_restore(&format!("f_{i}")));
    }
    for i in 5..8 {
        db.exec(&format!(
            "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, sig) values('f_{i}', 'd-x', 'old/', 1, {}, 'queued', 'AAAA')",
            T - 60
        ));
    }
    let r = ask(&svc, restore(), T);
    assert_eq!(
        r.status,
        202,
        "eight rows of a node's own and the cap is used up: {}",
        body_of(&r)
    );
    assert_eq!(
        db.count("from restore_requests"),
        9,
        "the request is queued beside them"
    );
    // the control: three signed rows are three restores, and the fourth is refused
    let (svc, db) = paid_drive();
    for id in ["r_1", "r_2", "r_3"] {
        db.exec(&queued_restore(id));
    }
    db.exec(&forged_restore("f_1"));
    let r = ask(&svc, restore(), T);
    assert_eq!(r.status, 429, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "too_many_restores");
    // forged rows beside two signed ones leave the third place free
    let (svc, db) = paid_drive();
    for id in ["r_1", "r_2"] {
        db.exec(&queued_restore(id));
    }
    db.exec(&forged_restore("f_1"));
    db.exec(&forged_restore("f_2"));
    let r = ask(&svc, restore(), T);
    assert_eq!(r.status, 202, "{}", body_of(&r));
    // a row that waits as `running` counts the same, signed or not
    let (svc, db) = paid_drive();
    for id in ["r_1", "r_2", "r_3"] {
        db.exec(&queued_restore(id));
    }
    db.exec("update restore_requests set status = 'running' where id = 'r_3'");
    assert_eq!(ask(&svc, restore(), T).status, 429);
    // the guard counts a signed row that comes in between this request's read and its write (two
    // requests at once never both pass, t1_4) and a row a node token writes in that window denies
    // this one try only: the next request reads it and leaves it out
    let (svc, db) = paid_drive();
    db.exec(&queued_restore("r_1"));
    db.exec(&queued_restore("r_2"));
    db.interleave("insert into restore_requests", &forged_shaped("f_late"));
    assert_eq!(ask(&svc, restore(), T).status, 429, "the window of one try");
    db.assert_spent();
    assert_eq!(
        ask(&svc, restore(), T + 1).status,
        202,
        "and the next one is queued"
    );
    // a row that is of no shape (no signature of a signature's length) is neither read nor counted: it denies not even
    // that one try (X-DELTA-OFFSITE5-1)
    let (svc, db) = paid_drive();
    db.exec(&queued_restore("r_1"));
    db.exec(&queued_restore("r_2"));
    db.interleave("insert into restore_requests", &forged_restore("f_late"));
    assert_eq!(
        ask(&svc, restore(), T).status,
        202,
        "a row of no shape counts for nothing"
    );
    db.assert_spent();
    // the most rows one count reads: that many forged rows are all left out
    let (svc, db) = paid_drive();
    for i in 0..azlin_proto::restore_status::WAITING_ROWS_MAX {
        db.exec(&forged_restore(&format!("f_{i}")));
    }
    assert_eq!(
        ask(&svc, restore(), T).status,
        202,
        "{} forged rows",
        azlin_proto::restore_status::WAITING_ROWS_MAX
    );
}

// ---- X-DELTA-OFFSITE4-5: rows a node token left that no leader writes or refuses ------------------

/// A row a node token wrote into `d-x`'s queue as `running` with the stamp `stamp` (SQL: a number,
/// `'z'`): no signature, and no leader writes or refuses the word.
fn forged_running(id: &str, stamp: &str) -> String {
    format!(
        "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status) values('{id}', 'd-x', 'old/', 1, {stamp}, 'running')"
    )
}

/// [`forged_running`] with a `sig` of the length of a signature and no signature in it: a node token that
/// knows the shape the token server writes (SQL cannot tell it from a real one).
fn forged_running_shaped(id: &str, stamp: &str) -> String {
    let sig = "A".repeat(azlin_proto::keys::ed::SIG_B64_LEN);
    format!(
        "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, sig) values('{id}', 'd-x', 'old/', 1, {stamp}, 'running', '{sig}')"
    )
}

/// A request the token server signed, made at `at`, in the word `status` (`running` is the word a
/// leader that marks its work would write).
fn signed_row(id: &str, status: &str, at: i64) -> String {
    let sig = master().sign_row(&rowsig::restore_msg(id, "d-x", "old/", 1, at));
    format!(
        "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, sig) values('{id}', 'd-x', 'old/', 1, {at}, '{status}', '{sig}')"
    )
}

/// The tick's retention over the stand-in, as `Service::tick` runs it: one `execute_many` of
/// `retention(now)`.
fn run_the_tick(svc: &Service<Sqlite>, now: i64) {
    let sweep = ready(svc.db.execute_many(&crate::retention(now)));
    assert!(sweep.is_ok(), "{:?}", sweep.err());
}

/// X-DELTA-OFFSITE4-5: 103 `running` rows a node token wrote shut a drive's cap for good. The cap reads
/// the oldest 100 waiting rows and leaves the unsigned ones out; the three it did not read count with
/// the new request (3 + 1 > 3). Nothing wrote or refused a `running` row (the leader's queue and its
/// refusals take `queued`) and the tick dropped finished rows only, so the cap stayed shut. Now the tick
/// drops a waiting row once the leader would refuse it anyway and any row whose stamp has no shape the
/// token server writes. Through the route and the tick, for each such stamp: the cap refuses (429), the
/// tick runs, the next request is accepted. On the old code the tick leaves the 103 rows and the next
/// request is refused again (first failing assertion: the rows the tick dropped, 103 left of 0). After ARCH31-4R the cap reads the
/// six days a request can run and counts the last hour only in its guard (ARCH29 9.11.5), so the rows older than the leader would
/// refuse them are no longer counted at all: they shut nothing, and the tick drops them all the same.
#[test]
fn x_delta_offsite4_5_103_forged_running_rows_shut_the_cap_until_the_tick_drops_them() {
    let restore = || {
        let body = json!({"prefix": "docs/", "as_of": T - 3600}).to_string();
        call("POST", "/v1/drives/d_x/restore", &body)
    };
    let past = T - (crate::kept::RESTORES_WAITING_SECS.to_i64() + 3_600);
    // each rule on its own: a row with the shape of a signature (SQL cannot tell it from a real one) and a
    // stamp that fails one rule, and a row with no signature at all and a stamp as young as a real one. A row of no
    // shape - a text stamp, no signature - is neither read nor counted by the cap any more (X-DELTA-OFFSITE5-1), so it
    // shuts nothing; the rest of the rules shut the cap until the tick drops the rows
    for (what, stamp, shaped, shuts) in [
        (
            "older than the leader would refuse them",
            past.to_string(),
            true,
            false,
        ),
        ("a text stamp", "'z'".to_string(), true, false),
        (
            "a stamp in the far future",
            "9000000000000".to_string(),
            true,
            true,
        ),
        (
            "a stamp ten minutes ahead of the tick's clock",
            (T + 600).to_string(),
            true,
            true,
        ),
        (
            "no signature and a stamp of two hours ago",
            (T - 2 * 3_600).to_string(),
            false,
            false,
        ),
    ] {
        let (svc, db) = paid_drive();
        for i in 0..103 {
            let id = format!("f_{i:03}");
            db.exec(&if shaped {
                forged_running_shaped(&id, &stamp)
            } else {
                forged_running(&id, &stamp)
            });
        }
        let r = ask(&svc, restore(), T);
        if shuts {
            assert_eq!(
                r.status,
                429,
                "{what}: 103 rows of a node's own shut the cap: {}",
                body_of(&r)
            );
            assert_eq!(body_of(&r)["error"], "too_many_restores", "{what}");
        } else {
            // a row of no shape counts for nothing, so the request it left room for is queued; that request's row is
            // taken out again, so the drop below is judged on the junk alone
            assert_eq!(r.status, 202, "{what}: {}", body_of(&r));
            db.exec("delete from restore_requests where id like 'r_%'");
        }
        run_the_tick(&svc, T);
        assert_eq!(
            db.count("from restore_requests"),
            0,
            "{what}: the tick drops the rows"
        );
        let r = ask(&svc, restore(), T);
        assert_eq!(
            r.status,
            202,
            "{what}: the next request is accepted: {}",
            body_of(&r)
        );
    }
}

/// The controls of the test above, at the same size: what the leader still works and what the cap
/// counts stays. A signed `running` row of the leader, young; signed queued rows (an hour old, and a
/// day inside the age the tick drops at); a finished one. The signed queued row just past that age goes
/// (a leader that is there refused it a day before), and so do the unsigned forged rows past their hour
/// and the one of that age. What SQL cannot tell from the leader's own stays: a forged row younger than
/// an hour (the leader refuses a queued one by then), and one with a signature's length of garbage, which
/// these statements cannot tell from a real one (the tick's own check of the signature drops it once it is an
/// hour old and no master this server holds made it: `drop_unverified_restores`, X-DELTA-OFFSITE5-3, a step of the
/// tick and not a statement of `retention`, which this test runs).
#[test]
fn x_delta_offsite4_5_the_tick_keeps_what_the_leader_still_works_and_what_the_cap_counts() {
    let (svc, db) = paid_drive();
    let waiting = crate::kept::RESTORES_WAITING_SECS.to_i64();
    db.exec(&signed_row("r_running", "running", T - 60));
    db.exec(&signed_row("r_queued", "queued", T - 3_600));
    db.exec(&signed_row("r_inside", "queued", T - (waiting - 3_600)));
    db.exec(&signed_row("r_outside", "queued", T - (waiting + 3_600)));
    db.exec(&signed_row("r_done", "done", T - 3_600));
    db.exec(&forged_running("f_young", &(T - 60).to_string()));
    db.exec(&forged_running(
        "f_old",
        &(T - (waiting + 3_600)).to_string(),
    ));
    db.exec(&forged_running("f_unsigned", &(T - 2 * 3_600).to_string()));
    db.exec(&forged_running_shaped(
        "f_garbage",
        &(T - 2 * 3_600).to_string(),
    ));
    run_the_tick(&svc, T);
    let mut ids: Vec<String> = db
        .column("select id from restore_requests")
        .into_iter()
        .flatten()
        .collect();
    ids.sort();
    assert_eq!(
        ids,
        ["f_garbage", "f_young", "r_done", "r_inside", "r_queued", "r_running"],
        "the leader's rows and the young ones stay; the ones past the leader's refusal and the unsigned ones past their hour go"
    );
}

// ---- the poll of a restore request: what a node token can edit (X-DELTA-NODE5-1) ---------------

/// The request `id` of `d-x` as the token server queues it: signed over its five columns by the
/// service's master, made a minute before [`T`].
fn signed_restore(db: &Sqlite, id: &str) {
    db.stmt(&rowsig::restore_insert(
        &master(),
        id,
        "d-x",
        "docs/",
        T - 3600,
        T - 60,
    ));
}

/// `GET /v1/drives/d_x/restore/{id}` as the drive's owner asks it.
fn poll(svc: &Service<Sqlite>, id: &str) -> Response {
    ask(
        svc,
        call("GET", &format!("/v1/drives/d_x/restore/{id}"), ""),
        T,
    )
}

// ---- the leader's signed report (ARCH31-4R, ARCH29 9.11): what the poll and the tick read the end of a request from ----------------------

fn node_seed() -> azlin_proto::keys::Seed {
    azlin_proto::keys::Seed([5; 32])
}

fn node_key() -> String {
    azlin_proto::b64(node_seed().identity().verifying_key().as_bytes())
}

/// The `nodes` row of node `id`, signed by the token master as `azctl` signs it, with the node's identity key; `signed: false` is a row a node
/// token wrote.
fn plant_node(db: &Sqlite, id: i64, signed: bool) {
    let n = azlin_proto::control::Node {
        id,
        block_id: 1,
        slot: 0,
        name: format!("n{id}"),
        sign_pubkey: node_key(),
        mesh_id: String::new(),
        box_pubkey: "box".into(),
        cluster_addr: "10.0.0.1:7000".into(),
        public_url: "http://n.test".into(),
        desired_release: None,
        created_at: 100,
        ipv4: None,
        ipv6: None,
        site: None,
        profile: None,
        datacenter: None,
    };
    let sig = if signed {
        master().sign_row(&rowsig::node_msg(&n, 1))
    } else {
        "AAAA".to_string()
    };
    db.exec(&format!(
        "insert into nodes(id, block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, created_at, version, sig) \
         values({id}, 1, 0, 'n{id}', '{}', 'box', '10.0.0.1:7000', 'http://n.test', 100, 1, '{sig}')",
        node_key()
    ));
}

/// The request `signed_row(id, _, at)` makes, as the leader reads it.
fn request_of(id: &str, at: i64) -> azlin_proto::restore_status::Request {
    azlin_proto::restore_status::Request {
        id: id.into(),
        bucket: "d-x".into(),
        prefix: "old/".into(),
        as_of: 1,
        requested_at: UnixSecs::new(at),
    }
}

/// The request [`signed_restore`] makes, as the leader reads it.
fn docs_request(id: &str) -> azlin_proto::restore_status::Request {
    azlin_proto::restore_status::Request {
        id: id.into(),
        bucket: "d-x".into(),
        prefix: "docs/".into(),
        as_of: T - 3600,
        requested_at: UnixSecs::new(T - 60),
    }
}

/// What the leader writes into the row of `request` when it ends or begins it: the four report columns, the node (4) and its signature
/// over them and over the request.
fn node_report(
    db: &Sqlite,
    request: &azlin_proto::restore_status::Request,
    status: rl::ReportStatus,
    done_at: Option<i64>,
    objects: Option<i64>,
    error: Option<&str>,
) {
    let r = rl::RestoreReport {
        node_id: 4,
        request_id: request.id.clone(),
        digest: rl::request_digest(request),
        status,
        done_at: done_at.map(UnixSecs::new),
        objects,
        error: error.map(str::to_string),
    };
    let sig = NodeSigned::sign(r, &node_seed()).sig().to_string();
    let n = |v: Option<i64>| v.map_or("null".to_string(), |v| v.to_string());
    let e = error.map_or("null".to_string(), |e| {
        format!("'{}'", e.replace('\'', "''"))
    });
    db.exec(&format!(
        "update restore_requests set status = '{}', done_at = {}, objects = {}, error = {e}, report_node = 4, report_sig = '{sig}' where id = '{}'",
        status.as_str(),
        n(done_at),
        n(objects),
        request.id
    ));
}

/// The latch step of the tick at `now` (`latch::tick`), over the stand-in with the real DDL.
fn latch_tick(svc: &Service<Sqlite>, now: i64) -> crate::latch::TickFound {
    ready(crate::latch::tick(svc, UnixSecs::new(now))).expect("the tick's latch step runs")
}

/// What a node token can do to a signed, queued request: its own SQL, since it holds all four verbs
/// on the table. Each edits a signed column (id, bucket, prefix, as_of, requested_at) or the
/// signature, and all but the signature alone write the word `done` beside it, so the customer's
/// poll would read that the restore ran when the leader found a row it does not run.
const TAMPERS: [(&str, &str); 5] = [
    (
        "as_of and the word",
        "update restore_requests set as_of = as_of + 1, status = 'done' where id = 'r_1'",
    ),
    (
        "the signature only",
        "update restore_requests set sig = 'AAAA' where id = 'r_1'",
    ),
    (
        "the prefix and the word",
        "update restore_requests set prefix = 'other/', status = 'done' where id = 'r_1'",
    ),
    (
        "requested_at and the word",
        "update restore_requests set requested_at = requested_at + 1, status = 'done' where id = 'r_1'",
    ),
    (
        "the signature of the other request",
        "update restore_requests set status = 'done', sig = (select sig from restore_requests where id = 'r_2') where id = 'r_1'",
    ),
];

/// X-DELTA-NODE5-1: the poll re-verifies the row before it answers. A request whose signed column
/// (or signature) a node token edited, with the word `done` beside it, answers `refused` and the
/// sentence that says to run it again - never `done`, never the objects or the time a node wrote.
/// The control is the request nobody edited, which answers what its row says. On the old code the
/// poll answered the stored word: `done`.
#[test]
fn x_delta_node5_1_the_poll_refuses_a_request_whose_signed_columns_were_edited() {
    for (what, tamper) in TAMPERS {
        let (svc, db) = paid_drive();
        signed_restore(&db, "r_1");
        signed_restore(&db, "r_2");
        db.exec(tamper);
        // a node's report beside the edit, as the leader's FINISH_SQL writes it
        db.stmt(&azlin_proto::hrana::Stmt::new(
            azlin_proto::restore_status::FINISH_SQL,
            azlin_proto::args!["done", T - 5, 7i64, Option::<String>::None, "r_1"],
        ));
        let r = poll(&svc, "r_1");
        let body = body_of(&r);
        assert_eq!(r.status, 200, "{what}: {body}");
        assert_eq!(
            body["status"], "refused",
            "{what}: an edited request never reads done: {body}"
        );
        assert_eq!(
            body["error"],
            azlin_proto::restore_status::ALTERED,
            "{what}: {body}"
        );
        assert!(
            body["objects"].is_null() && body["done_at"].is_null(),
            "{what}: no object count or time of a row nobody verified: {body}"
        );
        // the control: the request beside it, nobody edited it
        let ok = body_of(&poll(&svc, "r_2"));
        assert_eq!(ok["status"], "queued", "{what}: {ok}");
        assert!(ok["error"].is_null(), "{what}: {ok}");
    }
}

/// The request the leader finished answers what the leader reported, with its objects and the time: the poll refuses an edit, not a
/// report. The leader's report is the row's four report columns beside the node's signature over them (ARCH31-4R: the stored word is
/// a node's and answers nothing), and the poll answers it from the evidence the moment the row carries it, with the Worker's clock
/// and not the node's `done_at`. A failed one answers its error.
#[test]
fn x_delta_node5_1_the_poll_answers_the_report_of_a_request_the_leader_finished() {
    let (svc, db) = paid_drive();
    plant_node(&db, 4, true);
    signed_restore(&db, "r_1");
    signed_restore(&db, "r_2");
    let finish = |id: &str, status: rl::ReportStatus, objects: Option<i64>, error: Option<&str>| {
        node_report(&db, &docs_request(id), status, Some(T - 5), objects, error);
    };
    finish("r_1", rl::ReportStatus::Done, Some(7), None);
    finish("r_2", rl::ReportStatus::Failed, None, Some("Error(\"x\")"));
    let done = body_of(&poll(&svc, "r_1"));
    assert_eq!(done["status"], "done", "{done}");
    assert_eq!(done["objects"], 7, "{done}");
    assert_eq!(
        done["done_at"],
        json!(azlin_proto::time::rfc3339(T)),
        "the poll's own clock, never the node's: {done}"
    );
    assert!(done["error"].is_null(), "{done}");
    let failed = body_of(&poll(&svc, "r_2"));
    assert_eq!(failed["status"], "failed", "{failed}");
    assert_eq!(failed["error"], "Error(\"x\")", "{failed}");
}

/// A request a node token deleted, or moved to another bucket, is unknown to the poll (404): never
/// `done`. A row that is not this drive's is not read at all.
#[test]
fn x_delta_node5_1_a_deleted_or_moved_request_is_unknown_to_the_poll() {
    let (svc, db) = paid_drive();
    signed_restore(&db, "r_1");
    signed_restore(&db, "r_2");
    signed_restore(&db, "r_3");
    db.exec("delete from restore_requests where id = 'r_1'");
    db.exec("update restore_requests set bucket = 'd-other', status = 'done' where id = 'r_2'");
    for id in ["r_1", "r_2", "never_made"] {
        let r = poll(&svc, id);
        assert_eq!(r.status, 404, "{id}: {}", body_of(&r));
        assert_eq!(body_of(&r)["error"], "not_found", "{id}");
    }
    assert_eq!(body_of(&poll(&svc, "r_3"))["status"], "queued");
}

/// X-DELTA-OFFSITE4-4: a finished request keeps the poll's answer through the rotation that retires its
/// generation. `resign_all` signed again the queued requests only, so a request that ran under an older
/// generation (`done`, signed by it) was told "run the restore again" once the token server stopped
/// holding that generation, to a customer whose restore had already run (running it again rolls the
/// prefix back to its `as_of` and takes every later write with it). The rotation as `azctl` runs it
/// (adopting, as the root's first publication does), the old generation held by the operator and not by
/// the server: the finished and the failed request still answer what the leader reported. The controls:
/// a request a node token edited, and a finished row it wrote without a signature, are signed by no
/// rotation, an adopting one included, and still answer `refused`. On the old code the poll answers
/// `refused` for the finished request (first failing assertion: its status).
#[test]
fn x_delta_offsite4_4_a_finished_request_survives_the_rotation_that_retires_its_generation() {
    use azlin_proto::master::MasterKey;
    let (svc, db) = paid_drive();
    // the server holds the current generation (the one its drive tokens are made under); the requests
    // below were signed by the generation before it, which the operator still held at the rotation
    let (current, before) = (master(), MasterKey::new(1, [9; 32]));
    for id in ["r_done", "r_failed", "r_edited"] {
        db.stmt(&rowsig::restore_insert(
            &before,
            id,
            "d-x",
            "docs/",
            T - 3600,
            T - 60,
        ));
    }
    // the leader's reports, signed by its node (the poll answers a request's end from nothing else)
    plant_node(&db, 4, true);
    let finish = |id: &str, status: rl::ReportStatus, objects: Option<i64>, error: Option<&str>| {
        node_report(&db, &docs_request(id), status, Some(T - 5), objects, error);
    };
    finish("r_done", rl::ReportStatus::Done, Some(7), None);
    finish(
        "r_failed",
        rl::ReportStatus::Failed,
        None,
        Some("Error(\"x\")"),
    );
    finish("r_edited", rl::ReportStatus::Done, Some(7), None);
    // before the rotation the server cannot verify them: it does not hold the generation that signed them
    assert_eq!(
        body_of(&poll(&svc, "r_done"))["status"],
        "refused",
        "the setup: no held generation signed the finished request"
    );
    // a node token edits a signed column of one finished request and writes a finished row of its own
    db.exec("update restore_requests set as_of = as_of + 1 where id = 'r_edited'");
    db.exec(&format!(
        "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, done_at, objects) values('r_forged', 'd-x', 'docs/', 1, {}, 'done', {}, 9)",
        T - 60,
        T - 5
    ));
    // the rotation signs every row a held generation signed again, with the current one
    let held = [current.clone(), before.clone()];
    let resigned =
        ready(rowsig::resign_all(&svc.db, &held, &current, T, true)).expect("the rotation runs");
    let done = body_of(&poll(&svc, "r_done"));
    assert_eq!(
        done["status"], "done",
        "a request that ran is not told altered once its generation is gone: {done}"
    );
    assert_eq!(done["objects"], 7, "{done}");
    let failed = body_of(&poll(&svc, "r_failed"));
    assert_eq!(failed["status"], "failed", "{failed}");
    assert_eq!(failed["error"], "Error(\"x\")", "{failed}");
    assert_eq!(
        resigned.restores, 2,
        "the two finished requests, and no row a node wrote: {resigned:?}"
    );
    // the controls: nothing a node wrote was signed by the rotation
    for id in ["r_edited", "r_forged"] {
        let body = body_of(&poll(&svc, id));
        assert_eq!(body["status"], "refused", "{id}: {body}");
        assert_eq!(
            body["error"],
            azlin_proto::restore_status::ALTERED,
            "{id}: {body}"
        );
    }
}

// ---- shares ------------------------------------------------------------------------------------

/// A live share of `d_x` already given.
fn given_share(id: &str) -> String {
    format!(
        "insert into share_grants(id, bucket, prefix, owner_drive, grantee_drive, perms, cap_bytes, created_at, version) values('{id}', 'd-x', '{id}/', 'd_x', 'd_y', 'ro', 0, 1, 1)"
    )
}

/// REVIEW28 T1-4: the shares a drive gives are counted in the insert that makes one. Another
/// request gives the 64th between this one's read and its write: this one finds 65 with its own
/// and is refused whole, with no line in the log.
#[test]
fn t1_4_shares_given_at_once_never_pass_their_limit() {
    let max = crate::shares::SHARES_MAX;
    let create = || {
        let body = json!({"prefix": "new/", "grantee": "d_y", "perms": "ro"}).to_string();
        call("POST", "/v1/drives/d_x/shares", &body)
    };
    let seed = |db: &Sqlite, n: i64| {
        for i in 0..n {
            db.exec(&given_share(&format!("s_pre{i}")));
        }
    };
    let (svc, db) = two_drives();
    seed(&db, max - 1);
    db.interleave("insert into share_grants", &given_share("s_other"));
    let r = ask(&svc, create(), T);
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "too_many_shares");
    db.assert_spent();
    assert_eq!(db.count("from share_grants"), max, "no share too many");
    assert_eq!(logged(&db, "share_created"), 0, "and no line for it");
    // the control: the last place is free
    let (svc, db) = two_drives();
    seed(&db, max - 1);
    let r = ask(&svc, create(), T);
    assert_eq!(r.status, 201, "{}", body_of(&r));
    assert_eq!(db.count("from share_grants"), max);
    assert_eq!(logged(&db, "share_created"), 1);
}

// ---- device keys -------------------------------------------------------------------------------

/// A device key of `d_x` already registered.
fn registered_key(n: i64) -> String {
    format!(
        "insert into device_keys(id, drive, family, pubkey, created_at, mac) values('dk_pre{n}', 'd_x', 'f_p', 'pk{n}', 1, 'x')"
    )
}

/// REVIEW28 T1-4: a drive's device keys are counted in the insert that registers one. The unique
/// index on (drive, key) catches the same key twice; the count race was open: another device
/// registers the 64th between this one's read and its write.
#[test]
fn t1_4_device_keys_registered_at_once_never_pass_their_limit() {
    let max = crate::drives::DEVICES_MAX;
    let register = |k: &SigningKey| {
        let pk = public(k);
        let sig = azlin_proto::keys::ed::sign_b64(k, device_key_statement("d_x", &pk).as_bytes());
        let body = json!({"public_key": pk, "signature": sig}).to_string();
        call("POST", "/v1/drives/d_x/device_keys", &body)
    };
    let seed = |db: &Sqlite, n: i64| {
        for i in 0..n {
            db.exec(&registered_key(i));
        }
    };
    let (svc, db) = paid_drive();
    seed(&db, max - 1);
    db.interleave("insert into device_keys", &registered_key(max));
    let r = ask(&svc, register(&key(5)), T);
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "too_many_keys");
    db.assert_spent();
    assert_eq!(db.count("from device_keys"), max, "no key too many");
    // the control: the last place is free
    let (svc, db) = paid_drive();
    seed(&db, max - 1);
    let r = ask(&svc, register(&key(5)), T);
    assert_eq!(r.status, 201, "{}", body_of(&r));
    assert_eq!(db.count("from device_keys"), max);
}

// ---- the grant and its line ---------------------------------------------------------------------

/// REVIEW28 X-AR1-12: a share's grant and its log line are one write. The grant went in as one
/// of two independent statements: a failing line left a share that existed under a 5xx the owner
/// took for "nothing happened", and the next try made a second one.
#[test]
fn x_ar1_12_a_share_and_its_line_are_one_write() {
    let create = || {
        let body = json!({"prefix": "new/", "grantee": "d_y", "perms": "ro"}).to_string();
        call("POST", "/v1/drives/d_x/shares", &body)
    };
    let (svc, db) = two_drives();
    db.fail_once("insert into lockdown_log");
    let r = ask(&svc, create(), T);
    assert!(r.status >= 500, "{}", body_of(&r));
    db.assert_spent();
    assert_eq!(
        db.count("from share_grants"),
        0,
        "no share without its line"
    );
    assert_eq!(logged(&db, "share_created"), 0);
    // the control
    let r = ask(&svc, create(), T);
    assert_eq!(r.status, 201, "{}", body_of(&r));
    assert_eq!(
        (db.count("from share_grants"), logged(&db, "share_created")),
        (1, 1)
    );
}

// ---- the dev signup and the dev payment -----------------------------------------------------

/// A dev server on a database with one block, its one node reporting just now (a block nobody
/// reports for takes no drive).
fn dev_server() -> (Service<Sqlite>, Sqlite) {
    let (svc, db) = sqlite_service();
    svc.cfg.lock().unwrap().dev = true;
    db.exec("insert into blocks(id, name, endpoint, box_pubkey, k, m, backend, created_at) values(1, 'b1', 'http://127.0.0.1:9000', 'bk', 2, 1, 'local', 1)");
    db.exec("insert into nodes(id, block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, created_at) values(1, 1, 0, 'n1', 'sign1', 'box1', '10.0.0.1:7000', 'http://10.0.0.1:9000', 100)");
    db.sign_rows();
    let now = azlin_proto::control::DB_NOW_SQL;
    db.exec(&format!(
        "insert into node_status(node_id, ready, disk_used, disk_total, reported_at, received_at) values(1, 1, 10, 1000, {now}, {now})"
    ));
    (svc, db)
}

/// REVIEW28 X-AR1-13: a dev sign-up's bucket, drive and first token family are one fact. They
/// went in as two independent writes and a third: a cut between left a bucket no drive names, or
/// a drive nobody can open. Cut at every request, the three are whole or absent, and the retry
/// makes a whole drive.
#[test]
fn x_ar1_13_a_dev_signup_survives_a_cut_at_every_request() {
    let signup = |svc: &Service<Sqlite>| {
        ready(crate::drives::create_drive(svc, "100GB", false, 0, None, T))
            .map(|_| ())
            .map_err(|e| crate::error_code(&e))
    };
    let ran = every_cut(
        "create_drive",
        || {
            let (svc, db) = dev_server();
            (db, svc)
        },
        |_, svc| signup(svc),
        |_, svc| signup(svc),
        |db, _| {
            let (buckets, drives, owners) = (
                db.count("from buckets"),
                db.count("from drives"),
                db.count("from drive_tokens where member = 'owner'"),
            );
            if buckets == drives && drives == owners {
                Ok(())
            } else {
                Err(format!(
                    "{buckets} bucket(s), {drives} drive(s), {owners} owner family(ies)"
                ))
            }
        },
        |_, _| String::new(),
    );
    assert!(ran.requests >= 3, "{ran:?}");
}

/// REVIEW28 X-AR1-13: a declined dev payment's status and the event that says why are one write.
/// The status went first: a failing event left a declined checkout with no word why.
#[test]
fn x_ar1_13_a_declined_dev_payment_and_its_event_are_one_write() {
    let (svc, db) = dev_server();
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, currency) values('ck_p', '1TB', 'card', 12, 5999, 'DE', 190, 'pending', {}, 'EUR')",
        T - 60
    ));
    let pay = || {
        let body = json!({"card_number": "4000 0000 0000 0002"}).to_string();
        post("/v1/checkout/ck_p/pay", &body)
    };
    let status = |db: &Sqlite| one(db, "select status from checkouts where id = 'ck_p'");
    db.fail_once("insert into payment_events");
    let r = ask(&svc, pay(), T);
    assert!(r.status >= 500, "{}", body_of(&r));
    db.assert_spent();
    assert_eq!(
        status(&db),
        Some("pending".into()),
        "not declined without its event"
    );
    assert_eq!(
        db.count("from payment_events where checkout_id = 'ck_p'"),
        0
    );
    // the control: both
    let r = ask(&svc, pay(), T);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(status(&db), Some("declined".into()));
    assert_eq!(
        db.count("from payment_events where checkout_id = 'ck_p' and kind = 'declined'"),
        1
    );
}

// ---- a locked drive's proof ----------------------------------------------------------------------

/// REVIEW28 X-AR1-14 (the token side): a locked drive's proof and its log line are one write. A
/// locked drive whose owner holds the recovery code `key(3)`, its live copy already dropped.
fn locked_with_a_kit() -> (Service<Sqlite>, Sqlite) {
    let (svc, db) = sqlite_service();
    seed_drive(&db, "archived", T + 100 * 86_400, T);
    db.exec(&format!(
        "insert into drive_archives(drive, bucket, locked_at, period_until, state, released_at) values('d_x', 'd-x', {}, {}, 'locked', {})",
        T - 10 * 86_400,
        T + 100 * 86_400,
        T - 86_400
    ));
    change_bucket(&svc, |_, h| h.hold(ReadOnlyWhy::Archived));
    db.exec(&recovery_key("rk_kit", &key(3), "kit"));
    (svc, db)
}

/// The owner's proof of a locked drive: the challenge, then the statement signed with the kit.
fn prove(svc: &Service<Sqlite>, at: i64) -> Response {
    let r = ask(
        svc,
        call("POST", "/v1/drives/d_x/archive/challenge", "{}"),
        at,
    );
    let c = body_of(&r);
    assert_eq!(r.status, 200, "{c}");
    let nonce = c["nonce"].as_str().expect("a nonce");
    let expires = azlin_contract::Rfc3339::parse(c["expires_at"].as_str().expect("an expiry"))
        .expect("RFC 3339")
        .unix();
    let statement = archive_statement("d_x", nonce, expires, None);
    let signature = azlin_proto::keys::ed::sign_b64(&key(3), statement.as_bytes());
    let body = json!({"challenge": c["challenge"], "signature": signature}).to_string();
    ask(
        svc,
        call("POST", "/v1/drives/d_x/archive/proof", &body),
        at + 10,
    )
}

#[test]
fn x_ar1_14_a_locked_drives_proof_and_its_line_are_one_write() {
    let proof_at = |db: &Sqlite| {
        one(
            db,
            "select proof_at from drive_archives where drive = 'd_x'",
        )
    };
    let (svc, db) = locked_with_a_kit();
    db.fail_once("insert into lockdown_log");
    let r = prove(&svc, T);
    assert!(r.status >= 500, "{}", body_of(&r));
    db.assert_spent();
    assert_eq!(proof_at(&db), None, "no proof without its line");
    assert_eq!(logged(&db, "archive_proof"), 0);
    // the control
    let (svc, db) = locked_with_a_kit();
    let r = prove(&svc, T);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert!(proof_at(&db).is_some());
    assert_eq!(logged(&db, "archive_proof"), 1);
}

// ---- X-DELTA-OFFSITE5: the adversarial shape matrix through the token server ------------------------------

use azlin_proto::restore_matrix as matrix;

/// The most bytes any one answer of the control database may hold for these reads of the matrix's junk, which is of the
/// usual size or a little more (a page of 100 rows of the seven bounded columns is about 60 KB; a rotation's page of
/// 200 about 115 KB; the worst text the shape allows is measured in azinit's `x_delta_offsite5_2_the_largest_page_*`).
const ANSWER_MAX: usize = 400_000;

/// Plants the junk rows of `shape` into `d-x`'s queue as a node token writes them (`small` of a shape of small
/// values, `fat` of a fat one, in the roles the shape allows), through SQLite's own storage rules: how many rows the
/// table took. A shape its `not null` refuses plants none (asserted).
fn plant(
    db: &Sqlite,
    shape: &matrix::Shape,
    tag: usize,
    w: &matrix::World,
    small: usize,
    fat: usize,
) -> usize {
    let roles: &[matrix::Role] = if shape.most == usize::MAX {
        &[matrix::Role::Sweep, matrix::Role::Queue]
    } else {
        &[matrix::Role::Sweep]
    };
    let mut planted = 0;
    for role in roles {
        for i in 0..shape.count(small, fat) {
            match db.exec_values(&shape.insert_sql(), &shape.row(tag, *role, i, w)) {
                Ok(()) => planted += 1,
                Err(e) => {
                    assert!(
                        shape.refused,
                        "{}: the table refused a row it should keep: {e}",
                        shape.name
                    );
                    return planted;
                }
            }
        }
    }
    assert!(
        !shape.refused,
        "{}: the table's `not null` must refuse this shape",
        shape.name
    );
    planted
}

/// The world the junk of these tests is made in: `d-x`, the clock [`T`], and a request of ten minutes ago.
fn world() -> matrix::World {
    matrix::World {
        bucket: "d-x".into(),
        now: azlin_proto::units::UnixSecs::new(T),
        request_at: azlin_proto::units::UnixSecs::new(T - 600),
    }
}

/// `POST /v1/drives/d_x/restore` as the drive's owner asks it.
fn ask_restore(svc: &Service<Sqlite>) -> Response {
    let body = json!({"prefix": "docs/", "as_of": T - 3600}).to_string();
    ask(svc, call("POST", "/v1/drives/d_x/restore", &body), T)
}

/// X-DELTA-OFFSITE5-1 (c), -2 (d): the cap of three restores at once is shut by no junk row of any storage shape - a BLOB
/// or a NULL id, a megabyte of prefix, a signature of 88 bytes and a megabyte behind a NUL - and no read of it is large
/// or fails. Three rows of each shape in each role (the queue's and the sweep's) beside the request: it is queued (202). The
/// read took the id of a row with `Row::str`, which reads a BLOB or a NULL as `""`, and the guard's "ids read as unsigned"
/// list held `""` for it, so the guard counted the row: three such rows shut a drive's restores for good. And a page of
/// fat rows is an answer the control database refuses. The control, at the same size: three SIGNED rows beside the junk
/// still shut the cap.
#[test]
fn x_delta_offsite5_1_the_cap_is_shut_by_no_junk_row_of_any_shape_and_no_read_is_large() {
    let w = world();
    for (tag, shape) in matrix::shapes().iter().enumerate() {
        let (svc, db) = paid_drive();
        let planted = plant(&db, shape, tag, &w, 3, 3);
        db.reset_largest();
        let r = ask_restore(&svc);
        assert_eq!(
            r.status,
            202,
            "{}: {planted} junk rows of this shape shut a drive's restores: {}",
            shape.name,
            body_of(&r)
        );
        assert!(
            db.largest_answer() <= ANSWER_MAX,
            "{}: an answer of {} bytes",
            shape.name,
            db.largest_answer()
        );
        // the control: three signed rows still count, whatever lies beside them
        let (svc, db) = paid_drive();
        plant(&db, shape, tag, &w, 3, 3);
        for id in ["r_1", "r_2", "r_3"] {
            db.exec(&queued_restore(id));
        }
        let r = ask_restore(&svc);
        assert_eq!(
            r.status,
            429,
            "{}: three signed rows are three restores: {}",
            shape.name,
            body_of(&r)
        );
    }
}

/// X-DELTA-OFFSITE5-1 (c), the review's scenario: three waiting rows with a BLOB id and a signature's length of
/// text. The guard's list of ids read as unsigned held `""` for each, the guard counted all three (4 against 3 with the new
/// request) and every restore of the drive answered 429. Through the route.
#[test]
fn x_delta_offsite5_1_three_blob_id_waiting_rows_do_not_shut_the_cap() {
    let all = matrix::shapes();
    let at = all
        .iter()
        .position(|s| s.name == "a BLOB id")
        .expect("the shape");
    let shape = *all.get(at).expect("the shape");
    let (svc, db) = paid_drive();
    // three rows that wait: the queue's role of the shape (the word queued), a signature's length of text
    for i in 0..3 {
        db.exec_values(
            &shape.insert_sql(),
            &shape.row(at, matrix::Role::Queue, i, &world()),
        )
        .expect("the row");
    }
    assert_eq!(db.count("from restore_requests where status = 'queued'"), 3);
    let r = ask_restore(&svc);
    assert_eq!(r.status, 202, "{}", body_of(&r));
}

/// X-DELTA-OFFSITE5-1: the poll reads no column of a row as a default. A whole-drive request signs the empty prefix, which
/// the lenient read gave a BLOB (and a NULL): a node token that edited the prefix to a BLOB and wrote `done` made the
/// poll verify the row and answer `done`, while the leader (which keeps the row out) never ran it. For every shape of every
/// column the poll can reach (the id and the bucket are what it asks by): the answer is 200; an edit of a signed column or of
/// the signature - the empty prefix written as itself excepted - answers `refused` and the sentence that says the row could not
/// be verified; an edit of the report (the word, the time, the count, the error), which is a node's word and nothing the node
/// signed, answers `queued` and no number whatever it holds (a megabyte, a BLOB, a NUL in it: ARCH31-4R, P-C). No answer is large,
/// whatever a node put in a column.
#[test]
fn x_delta_offsite5_1_the_poll_reads_no_column_of_a_row_as_a_default() {
    let w = world();
    for (tag, shape) in matrix::shapes().iter().enumerate() {
        if shape.refused || matches!(shape.column, "id" | "bucket") {
            continue;
        }
        let (svc, db) = paid_drive();
        // a whole-drive request, as the token server signs it: the empty prefix is the value a lenient read gives a BLOB
        db.stmt(&rowsig::restore_insert(
            &master(),
            "r_1",
            "d-x",
            "",
            T - 3600,
            T - 60,
        ));
        let at = matrix::COLUMNS
            .iter()
            .position(|c| *c == shape.column)
            .expect("a column");
        let odd = shape.row(tag, matrix::Role::Sweep, 0, &w)[at].clone();
        // a node token's edit: the shape's value into the shape's column, and the word `done` beside it
        db.exec("update restore_requests set status = 'done' where id = 'r_1'");
        db.exec_values(
            &format!(
                "update restore_requests set {} = {} where id = 'r_1'",
                shape.column,
                shape.bind(1)
            ),
            std::slice::from_ref(&odd),
        )
        .expect("the edit");
        db.reset_largest();
        let r = poll(&svc, "r_1");
        let body = body_of(&r);
        assert_eq!(r.status, 200, "{}: {body}", shape.name);
        let signed_edit = matches!(shape.column, "prefix" | "as_of" | "requested_at" | "sig")
            && odd != azlin_proto::hrana::Value::Text(String::new());
        if signed_edit {
            assert_eq!(
                body["status"], "refused",
                "{}: an edited signed column never reads done: {body}",
                shape.name
            );
            assert_eq!(
                body["error"],
                azlin_proto::restore_status::ALTERED,
                "{}",
                shape.name
            );
        } else {
            // the report columns are a node's word: the poll answers `queued` and none of their numbers, whatever they hold
            assert_eq!(
                body["status"], "queued",
                "{}: a node's word is no answer: {body}",
                shape.name
            );
            assert!(
                body["objects"].is_null() && body["error"].is_null() && body["done_at"].is_null(),
                "{}: no number or sentence of a row nobody signed a report of: {body}",
                shape.name
            );
        }
        assert!(
            db.largest_answer() <= ANSWER_MAX,
            "{}: an answer of {} bytes",
            shape.name,
            db.largest_answer()
        );
    }
}

/// X-DELTA-OFFSITE5-3, -6 through the tick: what the token server's tick drops of a table a node token wrote into, run as the
/// scheduler runs it (`Service::tick`), for every shape. Four signed requests that wait, one in each word a leader may still
/// have to run (`queued`, `running`, a word of a node's own) and one that ended, beside the matrix. At the clock of the
/// junk, the rows whose signed columns have no shape (a BLOB or NULL id, a megabyte, a text stamp) or a stamp past the clock
/// by more than five minutes go at once and the rest of the young junk stays; two hours on, every row that waits and no
/// token master this server holds signed goes - a signature's length of garbage which no statement can tell from a real one
/// is checked by the server that made the real ones - and what stays is the four requests and the junk that says it ended
/// (the 30 days of an ended request). The four requests are never dropped, and the drops are told, by their number.
#[test]
fn x_delta_offsite5_3_the_tick_drops_every_junk_shape_it_can_tell_and_no_request_that_verifies() {
    let w = world();
    let (svc, db) = paid_drive();
    let legit = [
        ("r_queued", "queued"),
        ("r_running", "running"),
        ("r_odd", "cancelled"),
        ("r_done", "done"),
    ];
    for (id, word) in legit {
        db.exec(&signed_row(id, word, T - 600));
    }
    for (tag, shape) in matrix::shapes().iter().enumerate() {
        plant(&db, shape, tag, &w, 6, 1);
    }
    let all = db.count("from restore_requests");
    assert!(all > 500, "{all} rows");
    let signed_shape = azlin_proto::restore_status::signed_shape_sql("");
    db.reset_largest();
    // phase 1, the clock of the junk: the rows no signature can cover go, the young rest stays
    for i in 0..3 {
        ready(svc.tick(T + 60 * i, &crate::SchedulerToken::scheduler()));
    }
    assert_eq!(
        db.count(&format!("from restore_requests where not {signed_shape}")),
        0,
        "no row whose signed columns have no shape is left"
    );
    assert_eq!(
        db.count(&format!(
            "from restore_requests where requested_at > {}",
            T + 300 + 120
        )),
        0,
        "no row from the future is left"
    );
    for (id, _) in legit {
        assert_eq!(
            db.count(&format!("from restore_requests where id = '{id}'")),
            1,
            "{id}"
        );
    }
    assert!(
        db.count("from restore_requests") > legit.len() as i64 + 50,
        "the young junk of a shape a statement cannot tell stays an hour"
    );
    // phase 2, two hours on
    for i in 0..3 {
        ready(svc.tick(T + 7_200 + 60 * i, &crate::SchedulerToken::scheduler()));
    }
    for (id, _) in legit {
        assert_eq!(
            db.count(&format!("from restore_requests where id = '{id}'")),
            1,
            "{id} verifies and waits for its leader: never dropped"
        );
    }
    assert_eq!(
        db.count(
            "from restore_requests where id not in ('r_queued', 'r_running', 'r_odd', 'r_done') and status not in ('done', 'failed', 'refused')"
        ),
        0,
        "every junk row that waits and does not verify is gone: only what says it ended stays (and is dropped at 30 days)"
    );
    assert!(
        db.largest_answer() <= ANSWER_MAX,
        "an answer of {} bytes",
        db.largest_answer()
    );
    // told, by a count
    assert!(
        db.count("from node_events where node_id = 0 and message like 'restore_requests: %row(s) a node token wrote%'") >= 1,
        "the junk is told, by its number"
    );
    assert!(
        db.count("from node_events where node_id = 0 and message like 'restore_requests: %request row(s) that wait carried%'") >= 1,
        "so is the junk the server checked the signature of"
    );
}

/// X-DELTA-OFFSITE5-6: a flood is dropped in batches. 100,000 rows with a BLOB id (no row a leader can address): the tick's
/// statements delete at most [`azlin_proto::restore_status::DROP_BATCH_ROWS`] rows each, five batches of a kind a tick, so
/// one tick leaves 95,000 and says that rows over their retention remain; twenty ticks clear the table and the last says
/// nothing of a backlog. The old drop was ONE delete of the whole table under the control database's write lock while the
/// payments' webhooks write.
#[test]
fn x_delta_offsite5_6_a_flood_of_a_hundred_thousand_rows_is_dropped_in_batches_and_the_rest_is_said(
) {
    let (svc, db) = paid_drive();
    db.exec(&format!(
        "with recursive n(i) as (select 1 union all select i + 1 from n where i < 100000) \
         insert into restore_requests(id, bucket, prefix, as_of, requested_at, status) \
         select cast('b' || i as blob), 'd-x', '', 1, {}, 'queued' from n",
        T - 60
    ));
    assert_eq!(db.count("from restore_requests"), 100_000);
    let batch = azlin_proto::restore_status::DROP_BATCH_ROWS as u64;
    let rounds = azlin_proto::restore_status::DROP_BATCHES as i64;
    let mut left = 100_000i64;
    let mut backlog_said = 0;
    for tick in 1..=21 {
        let stmts = crate::retention_at(
            azlin_proto::units::UnixSecs::new(T),
            azlin_proto::units::UnixSecs::new(T),
        );
        let results = ready(svc.db.execute_many(&stmts)).expect("the drops run");
        let drops: Vec<u64> = stmts
            .iter()
            .zip(&results)
            .filter(|(s, _)| s.sql.starts_with("delete from restore_requests "))
            .map(|(_, r)| r.affected_rows)
            .collect();
        assert!(
            drops.iter().all(|n| *n <= batch),
            "tick {tick}: a delete took more than a batch: {drops:?}"
        );
        left = (left - rounds * batch as i64).max(0);
        assert_eq!(db.count("from restore_requests"), left, "tick {tick}");
        let said = crate::restore_report(&stmts, &results);
        let backlog = said
            .iter()
            .any(|m| m.contains("may remain after this tick"));
        if left > 0 {
            assert!(backlog, "tick {tick}: the rest is said: {said:?}");
            backlog_said += 1;
        } else if tick == 21 {
            assert!(
                !backlog,
                "a tick that finds nothing says nothing of a backlog: {said:?}"
            );
        }
    }
    assert_eq!(left, 0, "twenty ticks of five batches clear 100,000 rows");
    assert_eq!(backlog_said, 19, "every tick that left rows said so");
}

/// X-DELTA-OFFSITE5-6: the bound of the stamps no request has yet is the clock AT THE DELETE, not the tick's start. A
/// tick whose earlier steps took ten minutes bound `requested_at <= now + 300` with `now` the start: a request a customer
/// queued 500 seconds after it was a row from the future, dropped, and the poll answered 404 for a restore the devices had
/// already been told was queued. The host's clock at the delete is a Worker's `Date.now()`: here ten minutes after the
/// tick's start. The request queued at start + 500 stays; a row stamped past the clock at the delete by more than five
/// minutes still goes.
#[test]
fn x_delta_offsite5_6_a_request_queued_after_the_ticks_start_survives_the_tick() {
    let (svc, db) = paid_drive();
    db.exec(&signed_row("r_late", "queued", T + 500));
    db.exec(&signed_row("r_future", "queued", T + 600 + 400));
    let svc = svc.with_clock(Box::new(|| T + 600));
    ready(svc.tick(T, &crate::SchedulerToken::scheduler()));
    assert_eq!(
        db.count("from restore_requests where id = 'r_late'"),
        1,
        "a request queued after the tick began is no row from the future"
    );
    assert_eq!(
        db.count("from restore_requests where id = 'r_future'"),
        0,
        "a stamp past the clock at the delete by more than five minutes still goes"
    );
}

/// X-DELTA-OFFSITE5-5 (K27/K19): the key rotation reads the table in pages of bounded columns and aborts for no row. `resign_all`
/// read `select *` of the whole table: ten rows of a megabyte, or one value the client refuses, made the control database's
/// answer an error and stopped the rotation before it signed a single row. With 250 junk rows of each shape (twelve of a fat
/// one) beside a queued request and a finished one that a generation signed which this server no longer holds: the rotation
/// runs, signs the two requests again (the poll answers them) and counts what it left as `left`; no answer is large. On
/// the old code the first fat shape fails it: "an id of 1 MiB".
#[test]
fn x_delta_offsite5_5_a_rotation_signs_what_reads_and_aborts_for_no_row() {
    use azlin_proto::master::MasterKey;
    let w = world();
    let (current, before) = (master(), MasterKey::new(1, [9; 32]));
    for (tag, shape) in matrix::shapes().iter().enumerate() {
        let (svc, db) = paid_drive();
        for id in ["r_queued", "r_done"] {
            db.stmt(&rowsig::restore_insert(
                &before,
                id,
                "d-x",
                "docs/",
                T - 3600,
                T - 60,
            ));
        }
        plant_node(&db, 4, true);
        node_report(
            &db,
            &docs_request("r_done"),
            rl::ReportStatus::Done,
            Some(T - 5),
            Some(7),
            None,
        );
        plant(&db, shape, tag, &w, matrix::ROWS, matrix::FAT_ROWS);
        assert_eq!(
            body_of(&poll(&svc, "r_done"))["status"],
            "refused",
            "{}: the setup: the server holds no generation that signed the requests",
            shape.name
        );
        db.reset_largest();
        let held = [current.clone(), before.clone()];
        let resigned = ready(rowsig::resign_all(&svc.db, &held, &current, T, false))
            .unwrap_or_else(|e| panic!("{}: the rotation aborted: {e}", shape.name));
        assert_eq!(
            resigned.restores, 2,
            "{}: the two requests are signed again, and no junk row: {resigned:?}",
            shape.name
        );
        for (id, word) in [("r_queued", "queued"), ("r_done", "done")] {
            assert_eq!(
                body_of(&poll(&svc, id))["status"],
                word,
                "{}: {id} verifies under the current generation",
                shape.name
            );
        }
        assert!(
            db.largest_answer() <= ANSWER_MAX,
            "{}: an answer of {} bytes",
            shape.name,
            db.largest_answer()
        );
    }
}

/// The rotation resumes: it stops after the first page (a control database that fails the second read) and runs again over
/// the same rows, which it signs without double counting (X-DELTA-OFFSITE5-5). Rows made of 450 requests across three pages.
#[test]
fn x_delta_offsite5_5_a_rotation_over_three_pages_signs_every_request_and_runs_again() {
    use azlin_proto::master::MasterKey;
    let (current, before) = (master(), MasterKey::new(1, [9; 32]));
    let (svc, db) = paid_drive();
    for i in 0..450 {
        db.stmt(&rowsig::restore_insert(
            &before,
            &format!("r_{i:04}"),
            "d-x",
            "docs/",
            T - 3600,
            T - 60,
        ));
    }
    let held = [current.clone(), before.clone()];
    // a read of the second page fails: the rotation is an error, nothing is signed (the statements run at the end)
    db.fail_nth(ROTATION_PAGE, 2);
    assert!(ready(rowsig::resign_all(&svc.db, &held, &current, T, false)).is_err());
    assert_eq!(
        body_of(&poll(&svc, "r_0000"))["status"],
        "refused",
        "nothing was signed by the run that failed"
    );
    // run again: every request, once
    let resigned =
        ready(rowsig::resign_all(&svc.db, &held, &current, T, false)).expect("the rotation runs");
    assert_eq!(resigned.restores, 450, "{resigned:?}");
    for i in [0, 199, 200, 399, 400, 449] {
        assert_eq!(
            body_of(&poll(&svc, &format!("r_{i:04}")))["status"],
            "queued",
            "r_{i:04}"
        );
    }
}

/// X-DELTA-OFFSITE6-6, the rows a node token numbers itself: it can insert a row with a `rowid` of its own, a negative one, the
/// smallest integer, the largest. The rotation and the tick's check of signatures read the table by `rowid` and began at 0: a
/// signed request moved below it was never signed again (it read `refused` once its generation retired) and junk below it was
/// never checked, so it stayed for six days. They read from the smallest integer for a while; since X-DELTA-OFFSITE7-1 they read by
/// the KEY (the hex of the id) and no number a node token chooses decides where a row is read - this test holds either way.
/// Three requests of a generation this server no longer holds, at such rowids, are signed again by the rotation (the poll
/// answers them); three rows that wait with a garbage word and a signature's length of garbage, an hour and more old, at such
/// rowids, are dropped by the tick, and the request that verifies, at a negative rowid too, stays.
#[test]
fn x_delta_offsite6_6_the_rotation_and_the_tick_reach_rows_numbered_by_the_node_token() {
    use azlin_proto::master::MasterKey;
    let (current, before) = (master(), MasterKey::new(1, [9; 32]));
    let (svc, db) = paid_drive();
    for (id, rowid) in [("r_neg", -7i64), ("r_min", i64::MIN), ("r_max", i64::MAX)] {
        db.stmt(&rowsig::restore_insert(
            &before,
            id,
            "d-x",
            "docs/",
            T - 3600,
            T - 60,
        ));
        db.exec(&format!(
            "update restore_requests set rowid = {rowid} where id = '{id}'"
        ));
    }
    let old = (T - 2 * 3_600).to_string();
    for (id, rowid) in [
        ("j_neg", -9i64),
        ("j_min", i64::MIN + 1),
        ("j_max", i64::MAX - 1),
    ] {
        db.exec(&forged_running_shaped(id, &old));
        db.exec(&format!(
            "update restore_requests set rowid = {rowid} where id = '{id}'"
        ));
    }
    // the rotation: a generation of the server's own signs what a generation it no longer holds signed
    let held = [current.clone(), before.clone()];
    let resigned =
        ready(rowsig::resign_all(&svc.db, &held, &current, T, false)).expect("the rotation runs");
    assert_eq!(
        resigned.restores, 3,
        "the three requests are signed again, wherever their rowid is: {resigned:?}"
    );
    for id in ["r_neg", "r_min", "r_max"] {
        assert_eq!(
            body_of(&poll(&svc, id))["status"],
            "queued",
            "{id} verifies under the current generation"
        );
    }
    // the tick, two hours on: the junk that waits and verifies under no master goes, the requests stay
    for i in 0..3 {
        ready(svc.tick(T + 7_200 + 60 * i, &crate::SchedulerToken::scheduler()));
    }
    for id in ["j_neg", "j_min", "j_max"] {
        assert_eq!(
            db.count(&format!("from restore_requests where id = '{id}'")),
            0,
            "{id}: a row numbered by the node token is checked and dropped like any other"
        );
    }
    for id in ["r_neg", "r_min", "r_max"] {
        assert_eq!(
            db.count(&format!("from restore_requests where id = '{id}'")),
            1,
            "{id}: a request that verifies is never dropped"
        );
    }
}

/// X-DELTA-OFFSITE5-3, the race the brief names: the token server's tick and the leader write the same row. A row that waits
/// with a word of a node's own and a signature's length of garbage: (1) the leader refuses it first - `REFUSE_ODD_SQL`, written
/// only while the row says that word - and the tick, which drops what waits and does not verify, leaves the row that ended
/// alone; (2) the tick drops it first, and the leader's write, which arrives after, changes no row and writes nothing back. Neither
/// undoes the other, and a request that verifies is never in either.
#[test]
fn x_delta_offsite5_3_a_leaders_refusal_and_the_ticks_drop_of_one_row_do_not_undo_each_other() {
    let (svc, db) = paid_drive();
    let old = (T - 2 * 3_600).to_string();
    for id in ["f_first", "f_second"] {
        db.exec(&forged_running_shaped(id, &old));
        db.exec(&format!(
            "update restore_requests set status = 'cancelled' where id = '{id}'"
        ));
    }
    db.exec(&signed_row("r_real", "cancelled", T - 2 * 3_600));
    let refuse = |id: &str| {
        ready(svc.db.execute(
            azlin_proto::restore_status::REFUSE_ODD_SQL,
            azlin_proto::args!["refused: x", id, "cancelled"],
        ))
        .expect("the leader's write")
    };
    // (1) the leader first
    assert_eq!(
        refuse("f_first"),
        1,
        "the row still says the word it was read with"
    );
    assert_eq!(
        refuse("f_first"),
        0,
        "and it is written once: the row says refused now"
    );
    ready(svc.tick(T + 3_600, &crate::SchedulerToken::scheduler()));
    assert_eq!(
        db.column("select status from restore_requests where id = 'f_first'"),
        [Some("refused".to_string())],
        "the tick leaves a row that ended to its 30 days"
    );
    // (2) the tick first
    assert_eq!(
        db.count("from restore_requests where id = 'f_second'"),
        0,
        "the tick dropped the row that waits and does not verify"
    );
    assert_eq!(
        refuse("f_second"),
        0,
        "a write that arrives after the drop changes no row"
    );
    assert_eq!(
        db.count("from restore_requests where id = 'f_second'"),
        0,
        "and brings nothing back"
    );
    assert_eq!(
        db.count("from restore_requests where id = 'r_real'"),
        1,
        "a request that verifies is in neither"
    );
}

// ---- X-DELTA-OFFSITE7-1: the rotation and the tick stand on the key of a row, not on a number a node token reassigns -------------
//
// The tests above read a table that is static while the loops read it. These change it BETWEEN two reads of one run, from the
// test, with the node token's own statements (`Sqlite::interleave`: another writer's SQL committed right before the request
// that carries the needle): the dimension the shape matrix of the third round did not have.

/// What every page of the rotation's read of `restore_requests` carries (the old statement and the new): its limit.
const ROTATION_PAGE: &str = " limit 200";

/// What every read of the tick's check of signatures carries (the old statement and the new): its words and its age.
const TICK_CANDIDATES: &str =
    "r.status not in ('done', 'failed', 'refused') and r.requested_at < ?";

/// X-DELTA-OFFSITE7-1, the rotation: 450 requests of a generation the server no longer holds, three pages of 200. Between the
/// first page's read and the second's a node token renumbers `r_0300` - a request the second page reads - to a `rowid` below
/// everything the first page held. The rotation paged by `rowid` from the smallest integer, so the row was behind its cursor: never
/// read, never signed again, not counted in `left` - and it read `refused` to its customer once the generation retired. Paged by
/// the key of the id it is read by the second page wherever its number is: all 450 are signed again. On the old code
/// `resigned.restores` is 449.
#[test]
fn x_delta_offsite7_1_a_rotation_reaches_a_request_the_node_token_renumbers_between_two_pages() {
    use azlin_proto::master::MasterKey;
    let (current, before) = (master(), MasterKey::new(1, [9; 32]));
    let (svc, db) = paid_drive();
    for i in 0..450 {
        db.stmt(&rowsig::restore_insert(
            &before,
            &format!("r_{i:04}"),
            "d-x",
            "docs/",
            T - 3600,
            T - 60,
        ));
    }
    let held = [current.clone(), before.clone()];
    // the first page is read as it is, the second after the renumbering
    db.interleave(ROTATION_PAGE, "select 1");
    db.interleave(
        ROTATION_PAGE,
        "update restore_requests set rowid = -5 where id = 'r_0300'",
    );
    let resigned =
        ready(rowsig::resign_all(&svc.db, &held, &current, T, false)).expect("the rotation runs");
    db.assert_spent();
    assert_eq!(
        resigned.restores, 450,
        "every request is signed again, the renumbered one too: {resigned:?}"
    );
    assert_eq!(
        body_of(&poll(&svc, "r_0300"))["status"],
        "queued",
        "the request a node token renumbered verifies under the current generation"
    );
}

/// X-DELTA-OFFSITE7-1, the tick's check of signatures: 600 rows that wait, are two hours old and verify under no master (the
/// shape of a request, a signature's length of garbage), two pages of the candidates' 500. Between the first read and the second a
/// node token renumbers one of the second page, `f_0550`, to a `rowid` below the first page's. The check paged by `rowid`: the row
/// was behind its cursor, never read in the tick, and stayed. By key it is read: the tick drops all 600 and the request that
/// verifies, in the same table, stays. On the old code `f_0550` is left after the tick.
#[test]
fn x_delta_offsite7_1_the_ticks_check_reads_a_junk_row_the_node_token_renumbers_between_two_pages()
{
    let (svc, db) = paid_drive();
    let old = (T - 2 * 3_600).to_string();
    for i in 0..600 {
        db.exec(&forged_running_shaped(&format!("f_{i:04}"), &old));
    }
    db.exec(&signed_row("r_real", "queued", T - 2 * 3_600));
    db.interleave(TICK_CANDIDATES, "select 1");
    db.interleave(
        TICK_CANDIDATES,
        "update restore_requests set rowid = -5 where id = 'f_0550'",
    );
    ready(svc.tick(T + 3_600, &crate::SchedulerToken::scheduler()));
    db.assert_spent();
    assert_eq!(
        db.count("from restore_requests where id like 'f_%'"),
        0,
        "the tick read every junk row there was, the renumbered one too"
    );
    assert_eq!(
        db.count("from restore_requests where id = 'r_real'"),
        1,
        "a request that verifies is never dropped"
    );
}

/// X-DELTA-OFFSITE7-1, the tick's delete: a row that waits and verifies under no master (`j_doomed`) and a signed request that
/// waits (`r_real`, two hours old). Between the tick's read of the candidates and its delete a node token swaps their `rowid`s. The
/// delete named the doomed rows by `rowid`: it took the signed request and left the junk. By key it takes the row that was read:
/// `j_doomed` goes and `r_real` stays. On the old code `r_real` is gone.
#[test]
fn x_delta_offsite7_1_a_swap_of_rowids_between_the_ticks_read_and_its_delete_drops_no_signed_request(
) {
    let (svc, db) = paid_drive();
    let old = (T - 2 * 3_600).to_string();
    db.exec(&forged_running_shaped("j_doomed", &old));
    db.exec(&signed_row("r_real", "queued", T - 2 * 3_600));
    db.interleave(
        "json_each(?)) and status not in",
        "update restore_requests set rowid = rowid + 1000000 where id = 'j_doomed'; update restore_requests set rowid = (select rowid - 1000000 from restore_requests where id = 'j_doomed') where id = 'r_real';",
    );
    ready(svc.tick(T + 3_600, &crate::SchedulerToken::scheduler()));
    db.assert_spent();
    assert_eq!(
        db.count("from restore_requests where id = 'r_real'"),
        1,
        "the signed request that took the number of the doomed row is not dropped"
    );
    assert_eq!(
        db.count("from restore_requests where id = 'j_doomed'"),
        0,
        "the row that was read and found unsigned is the row that goes"
    );
}

/// X-DELTA-OFFSITE7-1, the cap's guard. The route reads the waiting rows of the drive, finds three that are no request the server
/// signed and leaves them out of the count of the queueing transaction by name. It named them by `rowid`: a node token that
/// renumbers rows between the read and the guard - the three junk rows away from the numbers of the list, or the two signed
/// requests onto them - made the guard count the junk and leave the signed requests out, and a customer who had two restores
/// waiting and three junk rows beside them was answered 429 `too_many_restores`. The guard names them by key (the hex of the
/// id) now: the request is queued in both. On the old code the first assertion fails with 429.
#[test]
fn x_delta_offsite7_1_three_junk_rows_renumbered_between_the_caps_read_and_its_guard_shut_nothing()
{
    let restore = || {
        let body = json!({"prefix": "docs/", "as_of": T - 3600}).to_string();
        call("POST", "/v1/drives/d_x/restore", &body)
    };
    for (what, renumber) in [
        (
            "the junk rows moved off the numbers of the list",
            "update restore_requests set rowid = rowid + 1000 where id like 'fz%'",
        ),
        (
            "the junk rows moved off and the signed requests onto the numbers of the list",
            "update restore_requests set rowid = rowid + 1000 where id like 'fz%'; update restore_requests set rowid = rowid + 3 where id in ('r_1', 'r_2')",
        ),
    ] {
        let (svc, db) = paid_drive();
        db.exec(&queued_restore("r_1"));
        db.exec(&queued_restore("r_2"));
        for i in 0..3 {
            db.exec(&forged_shaped(&format!("fz{i}")));
        }
        // the queueing transaction is the first request that carries the insert; the cap's read came before it
        db.interleave("insert into restore_requests", renumber);
        let r = ask(&svc, restore(), T);
        db.assert_spent();
        assert_eq!(
            r.status,
            202,
            "{what}: two signed restores and three junk rows leave a place free: {}",
            body_of(&r)
        );
        assert_eq!(db.count("from restore_requests"), 6, "{what}: the request is queued");
    }
    // the control: a third SIGNED row that comes in with the renumbering is a restore that waits, whatever happens to the junk
    let (svc, db) = paid_drive();
    for id in ["r_1", "r_2"] {
        db.exec(&queued_restore(id));
    }
    for i in 0..3 {
        db.exec(&forged_shaped(&format!("fz{i}")));
    }
    db.interleave(
        "insert into restore_requests",
        &format!(
            "update restore_requests set rowid = rowid + 1000 where id like 'fz%'; {}",
            queued_restore("r_3")
        ),
    );
    let r = ask_restore(&svc);
    db.assert_spent();
    assert_eq!(r.status, 429, "{}", body_of(&r));
}

// ---- the claims of the allowance text about the cap (X-DELTA-NODE-DATA-2), run -----------------------------------------------

/// `n` rows that wait and are of the shape the token server writes - a signature's length of text no generation made - made at
/// `at`, ids `fj_<i>`: what a node token writes in one statement.
fn plant_waiting_junk(db: &Sqlite, n: usize, at: i64) {
    db.exec(&format!(
        "with recursive c(i) as (select 1 union all select i + 1 from c where i < {n}) \
         insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, sig) \
         select 'fj_' || printf('%05d', i), 'd-x', 'old/', 1, {at}, 'queued', '{}' from c",
        "A".repeat(azlin_proto::keys::ed::SIG_B64_LEN)
    ));
}

/// X-OFFSITE2-1 (OPEN: the cure is to count the rows that verify, read in pages), as the allowance text of `authority.rs` states
/// it: the route reads the oldest `WAITING_ROWS_MAX` waiting rows of the drive and leaves the unsigned ones it read out of the
/// guard's count; every row beyond them counts whatever it is. So 102 junk rows of the shape leave the one place free and 103 shut
/// the drive's restores (4 against 3 with the new request) - 429, `too_many_restores`, said to the customer - until the tick drops
/// them an hour after they were written, and then the next request is queued. A denial and no loss: no request is ever lost to it.
#[test]
fn x_offsite2_1_open_the_cap_counts_every_row_beyond_the_hundred_it_reads() {
    let max = azlin_proto::restore_status::WAITING_ROWS_MAX as usize;
    let at_once = crate::drives::RESTORES_AT_ONCE as usize;
    // the first number that shuts the drive: the hundred read, `at_once` beyond them and the new request
    let shut = max + at_once;
    assert_eq!(shut, 103, "the number the allowance text states");
    for (junk, status) in [(shut - 1, 202), (shut, 429)] {
        let (svc, db) = paid_drive();
        plant_waiting_junk(&db, junk, T - 60);
        let r = ask_restore(&svc);
        assert_eq!(
            r.status,
            status,
            "{junk} junk rows of the shape: {}",
            body_of(&r)
        );
    }
    // an hour after they were written the tick drops them (it checks the signature) and the drive's restores are open again
    let (svc, db) = paid_drive();
    plant_waiting_junk(&db, shut, T - 60);
    assert_eq!(ask_restore(&svc).status, 429);
    ready(svc.tick(T + 3_600, &crate::SchedulerToken::scheduler()));
    assert_eq!(
        db.count("from restore_requests"),
        0,
        "the tick dropped the junk"
    );
    let r = ask_restore(&svc);
    assert_eq!(r.status, 202, "{}", body_of(&r));
}

/// X-OFFSITE2-1, the other half of the sentence (PARTIAL after ARCH31-4R, ARCH29 9.11.5): the cap counts the requests that WAIT, and what
/// ends a request for it is the token server's latch (`restore_outcomes`), never the word of a row. Three finished requests whose leader's
/// signed reports no tick has latched yet still wait for the cap (the tick runs every five minutes), though the poll already answers
/// `done` from the reports; once the tick has latched them the drive's restores are open and no UPDATE of a node token - the three words
/// put back to `queued`, the reports wiped, once or in a loop - holds the drive at 429 any more. The control: three words `done` with no
/// report and no latch end nothing. On the old code the flip of the words shut the cap until the leader reported them again, and for as long
/// as the flip was repeated. What stays, said in the allowance text: a request a node token deletes before the leader's first read, and a
/// node KEY's false `done`.
#[test]
fn x_offsite2_1_three_finished_signed_requests_put_back_to_queued_hold_nothing_once_the_latch_says_they_ended(
) {
    let (svc, db) = paid_drive();
    plant_node(&db, 4, true);
    for id in ["r_1", "r_2", "r_3"] {
        db.exec(&signed_row(id, "queued", T - 600));
        node_report(
            &db,
            &request_of(id, T - 600),
            rl::ReportStatus::Done,
            Some(T - 300),
            Some(7),
            None,
        );
    }
    assert_eq!(body_of(&poll(&svc, "r_1"))["status"], "done");
    let r = ask_restore(&svc);
    assert_eq!(r.status, 429, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "too_many_restores");
    // the tick latches them: three restores are not waiting
    assert_eq!(latch_tick(&svc, T).latched, 3);
    assert_eq!(ask_restore(&svc).status, 202);
    // a node token's three UPDATEs, and the loop of them: the words back to `queued`, the reports wiped; the latch says they ended
    for _ in 0..2 {
        db.exec("update restore_requests set status = 'queued', report_sig = null, report_node = null where id in ('r_1', 'r_2', 'r_3')");
        assert_eq!(latch_tick(&svc, T + 30).latched, 0);
    }
    let r = ask_restore(&svc);
    assert_eq!(r.status, 202, "{}", body_of(&r));
    assert_eq!(body_of(&poll(&svc, "r_1"))["status"], "done");
    // the control: the word `done` alone, with no report and no latch, ends nothing for the cap
    let (svc, db) = paid_drive();
    for id in ["r_1", "r_2", "r_3"] {
        db.exec(&signed_row(id, "done", T - 600));
    }
    let r = ask_restore(&svc);
    assert_eq!(r.status, 429, "{}", body_of(&r));
}

/// The allowance text of `authority.rs` states the cap's numbers as the code has them (X-DELTA-NODE-DATA-2), after ARCH31-4R (ARCH29 9.11): the more
/// than hundred junk rows naming a bucket that shut a drive's restores, the hour they shut it for, and the three restores at once; and what stays when
/// the word is read by nobody (a request a node token deletes before the leader's first read, a node key's false `done`); and no longer the sentence
/// that was false ("the cap counts only rows of the shape that it verified, so rows a node adds do not use it up") nor the one that the word of a row
/// is what the cap counts.
#[test]
fn x_delta_node_data_2_the_allowance_text_states_the_cap_the_code_has() {
    let why = azlin_proto::authority::UNSIGNED_ACTED_ON
        .iter()
        .find(|a| a.table == "restore_requests")
        .expect("the allowance of restore_requests")
        .why;
    let max = azlin_proto::restore_status::WAITING_ROWS_MAX;
    let at_once = crate::drives::RESTORES_AT_ONCE;
    for says in [
        "more than 100 junk rows naming its bucket".to_string(),
        "shut one drive's cap for an hour".to_string(),
        "delete a request before the leader's first read".to_string(),
        "a node KEY, not a token, can latch a false `done`".to_string(),
        "the latch `restore_outcomes`".to_string(),
        "X-DELTA-OFFSITE8B-4 stays PARTIAL".to_string(),
    ] {
        assert!(why.contains(&says), "the allowance does not say {says:?}");
    }
    assert_eq!(max, 100, "the text spells the hundred as a word");
    assert_eq!(at_once, 3, "and the three restores of a drive as a word");
    assert!(!why.contains("so rows a node adds do not use it up"));
    assert!(
        !why.contains("counts the rows"),
        "the cap counts the requests no latch ended, never the word of a row"
    );
}

// ---- the token server's half of the restore latch (ARCH31-4R, ARCH29 9.11) ------------------------------------------------

#[path = "latch_tests.rs"]
mod latch_tests;
