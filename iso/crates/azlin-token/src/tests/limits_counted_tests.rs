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

// ---- the restore queue ----------------------------------------------------------------------

/// A restore of `d-x` already queued: what an earlier request left, signed as the token server signs
/// it (the cap counts only the rows it signed, X-OFFSITE2-1).
fn queued_restore(id: &str) -> String {
    let sig = master().sign_row(&rowsig::restore_msg(id, "d-x", "old/", 1, 1));
    format!(
        "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, sig) values('{id}', 'd-x', 'old/', 1, 1, 'queued', '{sig}')"
    )
}

/// A row a node token writes: no signature, the word `queued`.
fn forged_restore(id: &str) -> String {
    format!(
        "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status) values('{id}', 'd-x', 'old/', 1, 1, 'queued')"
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
            "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, sig) values('f_{i}', 'd-x', 'old/', 1, 1, 'queued', 'AAAA')"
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
    db.interleave("insert into restore_requests", &forged_restore("f_late"));
    assert_eq!(ask(&svc, restore(), T).status, 429, "the window of one try");
    db.assert_spent();
    assert_eq!(
        ask(&svc, restore(), T + 1).status,
        202,
        "and the next one is queued"
    );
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
/// request is refused again (first failing assertion: the rows the tick dropped, 103 left of 0).
#[test]
fn x_delta_offsite4_5_103_forged_running_rows_shut_the_cap_until_the_tick_drops_them() {
    let restore = || {
        let body = json!({"prefix": "docs/", "as_of": T - 3600}).to_string();
        call("POST", "/v1/drives/d_x/restore", &body)
    };
    let past = T - (crate::kept::RESTORES_WAITING_SECS.to_i64() + 3_600);
    // each rule on its own: a row with the shape of a signature (SQL cannot tell it from a real one) and a
    // stamp that fails one rule, and a row with no signature at all and a stamp as young as a real one
    for (what, stamp, shaped) in [
        (
            "older than the leader would refuse them",
            past.to_string(),
            true,
        ),
        ("a text stamp", "'z'".to_string(), true),
        (
            "a stamp in the far future",
            "9000000000000".to_string(),
            true,
        ),
        (
            "a stamp ten minutes ahead of the tick's clock",
            (T + 600).to_string(),
            true,
        ),
        (
            "no signature and a stamp of two hours ago",
            (T - 2 * 3_600).to_string(),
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
        assert_eq!(
            r.status,
            429,
            "{what}: 103 rows of a node's own shut the cap: {}",
            body_of(&r)
        );
        assert_eq!(body_of(&r)["error"], "too_many_restores", "{what}");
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
/// ends at the age the leader would refuse it (a node token that keeps writing such rows is ended by
/// rotating its token: X-AR2-A3 holds the verbs).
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

/// The request the leader finished (its `FINISH_SQL`, which writes status, done_at, objects and
/// error: none of them signed) answers what the leader reported, with its objects and the time:
/// the poll refuses an edit, not a report. A failed one answers its error.
#[test]
fn x_delta_node5_1_the_poll_answers_the_report_of_a_request_the_leader_finished() {
    let (svc, db) = paid_drive();
    signed_restore(&db, "r_1");
    signed_restore(&db, "r_2");
    let finish = |id: &str, status: &str, objects: Option<i64>, error: Option<&str>| {
        db.stmt(&azlin_proto::hrana::Stmt::new(
            azlin_proto::restore_status::FINISH_SQL,
            azlin_proto::args![status, T - 5, objects, error.map(String::from), id],
        ));
    };
    finish("r_1", "done", Some(7), None);
    finish("r_2", "failed", None, Some("Error(\"x\")"));
    let done = body_of(&poll(&svc, "r_1"));
    assert_eq!(done["status"], "done", "{done}");
    assert_eq!(done["objects"], 7, "{done}");
    assert_eq!(
        done["done_at"],
        json!(azlin_proto::time::rfc3339(T - 5)),
        "{done}"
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
    let finish = |id: &str, status: &str, objects: Option<i64>, error: Option<&str>| {
        db.stmt(&azlin_proto::hrana::Stmt::new(
            azlin_proto::restore_status::FINISH_SQL,
            azlin_proto::args![status, T - 5, objects, error.map(String::from), id],
        ));
    };
    finish("r_done", "done", Some(7), None);
    finish("r_failed", "failed", None, Some("Error(\"x\")"));
    finish("r_edited", "done", Some(7), None);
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
