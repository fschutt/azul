//! Shared folders at the token server (S14): a drive shares a folder with another drive, the
//! grantee accepts it and gives up the cap from its own quota, its credentials name only the
//! folder, and ending the share cuts them and gives the cap back.

use azlin_proto::control::ShareGrant;
use azlin_proto::creds::{self, Perms, Principal};
use azlin_proto::master::MasterKey;
use azlin_proto::rowsig;
use serde_json::{json, Value as J};

use crate::drives::pending_tests::{body_of, call, logged_actions, rows, writes, T};
use crate::tests::{ready, scripted_sent, Row};

type Answers = Vec<(&'static str, Vec<Row>)>;

/// The needle of the query that reads the share's other drive (its own SQL, so it comes first).
const PEER: &str = "d.quota_bytes, d.status, d.period_until";

fn master() -> MasterKey {
    MasterKey::new(0, [7; 32])
}

/// The fixture's drive `d_x` with a quota of `quota`.
fn me(quota: i64) -> Answers {
    let mut a = rows("owner", false);
    for (needle, found) in a.iter_mut() {
        if *needle == "from drives d" {
            for (col, v) in found[0].iter_mut() {
                if *col == "quota_bytes" {
                    *v = json!(quota);
                }
            }
        }
    }
    a
}

/// Drive `d_y`, the other side of the share.
fn peer() -> Row {
    vec![
        ("id", json!("d_y")),
        ("bucket", json!("d-y")),
        ("tier", json!("100GB")),
        ("quota_bytes", json!(100_000)),
        ("status", json!("active")),
        ("period_until", json!(T + 30 * 86_400)),
        ("ban_reason", json!(null)),
        ("ban_until", json!(null)),
        ("ban_mac", json!(null)),
    ]
}

/// `a` with the peer drive `d_y`: its row, and the bucket statement's answer (the block of its bucket) after the answers that exist.
fn with_peer(a: Answers) -> Answers {
    let mut a = with(a, PEER, vec![peer()]);
    a.push((
        "from buckets where name",
        vec![vec![("block_id", json!(1))]],
    ));
    a
}

fn grant(owner: &str, grantee: &str, accepted: bool) -> ShareGrant {
    let bucket = format!("d-{}", owner.trim_start_matches("d_"));
    ShareGrant {
        id: "s_1".into(),
        bucket,
        prefix: "shared/".into(),
        owner_drive: owner.into(),
        grantee_drive: grantee.into(),
        perms: "rw".into(),
        cap_bytes: azlin_proto::units::ByteSize::new(1_000),
        created_at: T - 600,
        accepted_at: accepted.then_some(T - 300),
        revoked_at: None,
    }
}

fn grant_row(g: &ShareGrant) -> Row {
    vec![
        ("id", json!(g.id)),
        ("bucket", json!(g.bucket)),
        ("prefix", json!(g.prefix)),
        ("owner_drive", json!(g.owner_drive)),
        ("grantee_drive", json!(g.grantee_drive)),
        ("perms", json!(g.perms)),
        ("cap_bytes", json!(g.cap_bytes)),
        ("created_at", json!(g.created_at)),
        ("accepted_at", json!(g.accepted_at)),
        ("revoked_at", json!(g.revoked_at)),
        ("version", json!(1)),
        (
            "sig",
            json!(master().sign_row(&rowsig::share_grant_msg(g, 1))),
        ),
    ]
}

fn with(mut a: Answers, needle: &'static str, found: Vec<Row>) -> Answers {
    a.insert(0, (needle, found));
    a
}

/// The statement starting with `sql` among `sent`, with its arguments.
fn sent_stmt(sent: &std::sync::Mutex<Vec<J>>, sql: &str) -> Option<J> {
    sent.lock()
        .unwrap()
        .iter()
        .find(|s| s["sql"].as_str().is_some_and(|q| q.starts_with(sql)))
        .cloned()
}

fn arg(stmt: &J, i: usize) -> J {
    stmt["args"][i]["value"].clone()
}

#[test]
fn an_owner_shares_a_folder_signed_and_logged() {
    let a = with_peer(me(10_000));
    let (svc, _, sent) = scripted_sent(a);
    let body = json!({"prefix": "shared/", "grantee": "d_y", "perms": "rw", "cap_bytes": 5_000})
        .to_string();
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/shares", &body), T));
    let out = body_of(&r);
    assert_eq!(r.status, 201, "{out}");
    assert_eq!(out["share"]["prefix"], "shared/");
    assert_eq!(out["share"]["cap_bytes"], 5_000);
    assert!(
        out["share"]["accepted_at"].is_null(),
        "the grantee accepts it"
    );
    let ins = sent_stmt(&sent, "insert into share_grants").expect("the grant is written");
    let g = ShareGrant {
        id: arg(&ins, 0).as_str().unwrap().to_string(),
        bucket: "d-x".into(),
        prefix: "shared/".into(),
        owner_drive: "d_x".into(),
        grantee_drive: "d_y".into(),
        perms: "rw".into(),
        cap_bytes: azlin_proto::units::ByteSize::new(5_000),
        created_at: T,
        accepted_at: None,
        revoked_at: None,
    };
    let want = master().sign_row(&rowsig::share_grant_msg(&g, 1));
    assert_eq!(arg(&ins, 10), json!(want), "signed at version 1");
    assert!(logged_actions(&sent).iter().any(|a| a == "share_created"));
}

#[test]
fn a_share_names_a_folder_a_cap_and_another_drive() {
    let refused = [
        json!({"prefix": ".azlin/x/", "grantee": "d_y", "perms": "ro"}),
        json!({"prefix": "photos", "grantee": "d_y", "perms": "ro"}),
        json!({"prefix": "a/../b/", "grantee": "d_y", "perms": "ro"}),
        json!({"prefix": "shared/", "grantee": "d_y", "perms": "rw"}),
        json!({"prefix": "shared/", "grantee": "d_y", "perms": "rw", "cap_bytes": 0}),
        json!({"prefix": "shared/", "grantee": "d_x", "perms": "ro"}),
        json!({"prefix": "shared/", "grantee": "d_y", "perms": "admin"}),
    ];
    for body in refused {
        let (svc, seen, _) = scripted_sent(with_peer(me(10_000)));
        let r = ready(svc.handle(call("POST", "/v1/drives/d_x/shares", &body.to_string()), T));
        assert_eq!(r.status, 400, "{body}: {}", body_of(&r));
        assert!(writes(&seen).is_empty(), "{body}");
    }
}

/// Accepting a read-write share takes its cap from the grantee's own quota (the bucket row the
/// nodes enforce), so the grantee pays for what it writes into the owner's folder.
#[test]
fn accepting_a_share_takes_its_cap_from_the_grantee_s_quota() {
    let g = grant("d_y", "d_x", false);
    let a = with(
        me(10_000),
        "from share_grants where id",
        vec![grant_row(&g)],
    );
    // the caps of the shares the grantee holds: this one counted once it is accepted
    let a = with(
        a,
        "coalesce(sum(cap_bytes), 0) as caps",
        vec![vec![("caps", json!(1_000))]],
    );
    let (svc, _, sent) = scripted_sent(a);
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/shares/s_1/accept", "{}"), T));
    let out = body_of(&r);
    assert_eq!(r.status, 200, "{out}");
    assert!(!out["share"]["accepted_at"].is_null(), "{out}");
    let up = sent_stmt(&sent, "update share_grants set").expect("signed at the next version");
    assert_eq!(arg(&up, 4), json!("2"));
    let bucket = sent_stmt(&sent, "update buckets set").expect("the grantee's quota row");
    // update_bucket's arguments: block, quota, ...
    assert_eq!(arg(&bucket, 1), json!("9000"), "{bucket}");
    assert!(logged_actions(&sent).iter().any(|a| a == "share_accepted"));
}

#[test]
fn a_share_that_does_not_fit_the_grantee_s_quota_is_not_taken() {
    let g = grant("d_y", "d_x", false);
    let a = with(
        me(10_000),
        "from share_grants where id",
        vec![grant_row(&g)],
    );
    let a = with(
        a,
        "coalesce(sum(cap_bytes), 0) as caps",
        vec![vec![("caps", json!(9_500))]],
    );
    let (svc, seen, _) = scripted_sent(a);
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/shares/s_1/accept", "{}"), T));
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "quota_too_small");
    assert!(writes(&seen)
        .iter()
        .all(|w| !w.starts_with("update share_grants")));
}

/// The owner revoking: the share's credentials are cut on the owner's drive (member
/// `share:<id>`, which the owner's block loads), both drives' logs say so, the cap goes back.
#[test]
fn revoking_a_share_cuts_its_credentials_and_gives_the_cap_back() {
    let g = grant("d_x", "d_y", true);
    let a = with(
        me(10_000),
        "from share_grants where id",
        vec![grant_row(&g)],
    );
    let a = with_peer(a);
    let a = with(
        a,
        "coalesce(sum(cap_bytes), 0) as caps",
        vec![vec![("caps", json!(0))]],
    );
    let (svc, _, sent) = scripted_sent(a);
    let r = ready(svc.handle(call("DELETE", "/v1/drives/d_x/shares/s_1", ""), T));
    let out = body_of(&r);
    assert_eq!(r.status, 200, "{out}");
    assert!(!out["share"]["revoked_at"].is_null(), "{out}");
    let rev = sent_stmt(&sent, "insert into revocations").expect("the credentials are cut");
    assert_eq!(arg(&rev, 0), json!("d_x"), "on the owner's drive: {rev}");
    assert_eq!(arg(&rev, 1), json!("share:s_1"), "{rev}");
    let actions = logged_actions(&sent);
    assert_eq!(
        actions.iter().filter(|a| *a == "share_revoked").count(),
        2,
        "{actions:?}"
    );
    let bucket = sent_stmt(&sent, "update buckets set").expect("the grantee's quota comes back");
    assert_eq!(arg(&bucket, 1), json!("100000"), "{bucket}");
}

/// A share's credentials are the owner's bucket, the folder's prefix and the share's member;
/// read-write only through a read-write share of a drive that writes.
#[test]
fn a_share_s_credentials_name_only_its_folder() {
    let g = grant("d_y", "d_x", true);
    let a = with(
        me(10_000),
        "from share_grants where id",
        vec![grant_row(&g)],
    );
    let a = with_peer(a);
    let (svc, _, _) = scripted_sent(a);
    let r = ready(svc.handle(
        call("POST", "/v1/drives/d_x/shares/s_1/credentials", "{}"),
        T,
    ));
    let out = body_of(&r);
    assert_eq!(r.status, 200, "{out}");
    assert_eq!(out["location"]["bucket"], "d-y");
    assert_eq!(out["location"]["prefix"], "shared/");
    let p = principal_of(&out["credentials"]);
    assert_eq!(
        p.drive, "d_y",
        "the owner's drive: its block holds the revocations"
    );
    assert_eq!(p.bucket, "d-y");
    assert_eq!(p.prefix.as_deref(), Some("shared/"));
    assert_eq!(p.member.as_deref(), Some("share:s_1"));
    assert_eq!(p.perms, Perms::Rw);
    // not accepted yet: nothing
    let pending = grant("d_y", "d_x", false);
    let a = with(
        me(10_000),
        "from share_grants where id",
        vec![grant_row(&pending)],
    );
    let (svc, _, _) = scripted_sent(with_peer(a));
    let r = ready(svc.handle(
        call("POST", "/v1/drives/d_x/shares/s_1/credentials", "{}"),
        T,
    ));
    assert_eq!(r.status, 403, "{}", body_of(&r));
}

fn principal_of(c: &J) -> Principal {
    let akid = c["access_key_id"].as_str().unwrap_or("");
    let token = c["session_token"].as_str().unwrap_or("");
    let (block, word, _) = creds::parse_access_key_id(akid).expect("an access key id");
    let secret = creds::derive_block_secret(master().key.expose(), block, word);
    creds::verify(&secret, akid, token, T).expect("credentials a node takes")
}

#[test]
fn a_cap_comes_off_the_quota_but_never_to_no_quota() {
    assert_eq!(crate::shares::quota_left(10_000, 1_000), 9_000);
    assert_eq!(
        crate::shares::quota_left(10_000, 10_000),
        1,
        "0 would mean no quota"
    );
    assert_eq!(crate::shares::quota_left(10_000, -5), 10_000);
    assert!(crate::shares::prefix_ok("a/b/").is_ok());
    assert!(crate::shares::prefix_ok("/abs/").is_err());
}

/// The fixture's drive `d_x` with its status set to `status`.
fn me_as(status: &str) -> Answers {
    let mut a = me(10_000);
    for (needle, found) in a.iter_mut() {
        if *needle == "from drives d" {
            for (col, v) in found[0].iter_mut() {
                if *col == "status" {
                    *v = json!(status);
                }
            }
        }
    }
    a
}

/// TESTREVIEW27 (share_tests.rs:248): every call came from the owner or the grantee. A drive
/// outside the share can neither accept it, end it nor mint its credentials, and changes
/// nothing; a share not live (pending, revoked) mints nothing; a read-only share, or a grantee
/// whose own drive is read-only, gets read-only credentials.
#[test]
fn a_drive_outside_the_share_can_neither_accept_end_nor_mint_it() {
    // d_y shared with d_z; d_x (the caller's drive) is neither
    let other = grant("d_y", "d_z", true);
    let outside = || {
        let a = with(
            me(10_000),
            "from share_grants where id",
            vec![grant_row(&other)],
        );
        scripted_sent(with_peer(a))
    };
    for (method, path, status, error) in [
        (
            "POST",
            "/v1/drives/d_x/shares/s_1/accept",
            404,
            "no_such_share",
        ),
        ("DELETE", "/v1/drives/d_x/shares/s_1", 404, "no_such_share"),
        (
            "POST",
            "/v1/drives/d_x/shares/s_1/credentials",
            403,
            "share_not_live",
        ),
    ] {
        let (svc, seen, sent) = outside();
        let r = ready(svc.handle(call(method, path, "{}"), T));
        assert_eq!(
            (r.status, body_of(&r)["error"].as_str()),
            (status, Some(error)),
            "{method} {path}: {}",
            body_of(&r)
        );
        let touched: Vec<String> = writes(&seen)
            .into_iter()
            .filter(|w| {
                ["share_grants", "revocations", "lockdown_log", "buckets"]
                    .iter()
                    .any(|t| w.contains(t))
            })
            .collect();
        assert!(touched.is_empty(), "{method} {path}: {touched:?}");
        assert!(sent_stmt(&sent, "insert into revocations").is_none());
        assert!(body_of(&r)["credentials"].is_null());
    }
    // the grantee's own share, pending or revoked: no credentials, and it is named
    let mut revoked = grant("d_y", "d_x", true);
    revoked.revoked_at = Some(T - 60);
    for g in [grant("d_y", "d_x", false), revoked] {
        let a = with(
            me(10_000),
            "from share_grants where id",
            vec![grant_row(&g)],
        );
        let (svc, _, _) = scripted_sent(with_peer(a));
        let r = ready(svc.handle(
            call("POST", "/v1/drives/d_x/shares/s_1/credentials", "{}"),
            T,
        ));
        assert_eq!(
            (r.status, body_of(&r)["error"].as_str()),
            (403, Some("share_not_live")),
            "{g:?}"
        );
    }
    // a read-only share, and a read-write share while the grantee's drive is read-only: Ro
    let mut ro = grant("d_y", "d_x", true);
    ro.perms = "ro".into();
    for (g, mine) in [
        (ro, me(10_000)),
        (grant("d_y", "d_x", true), me_as("read_only")),
    ] {
        let a = with(mine, "from share_grants where id", vec![grant_row(&g)]);
        let (svc, _, _) = scripted_sent(with_peer(a));
        let r = ready(svc.handle(
            call("POST", "/v1/drives/d_x/shares/s_1/credentials", "{}"),
            T,
        ));
        let out = body_of(&r);
        assert_eq!(r.status, 200, "{out}");
        assert_eq!(principal_of(&out["credentials"]).perms, Perms::Ro, "{g:?}");
    }
}

/// The share `s_1` drive `d_x` received from `d_y`, as the cut of its credentials reads it.
fn received() -> (&'static str, Vec<Row>) {
    (
        "select id, owner_drive from share_grants",
        vec![vec![("id", json!("s_1")), ("owner_drive", json!("d_y"))]],
    )
}

/// Whether `sent` revokes member `share:s_1` on `d_y` (the owner's drive, where share
/// credentials are minted).
fn share_cut(sent: &std::sync::Mutex<Vec<J>>) -> bool {
    sent.lock().unwrap().iter().any(|s| {
        s["sql"]
            .as_str()
            .is_some_and(|q| q.starts_with("insert into revocations"))
            && arg(s, 0) == json!("d_y")
            && arg(s, 1) == json!("share:s_1")
    })
}

/// TESTREVIEW27 (shares.rs:409): share credentials are minted under the owner's drive, so a
/// grantee banned or locked down kept its live share credentials for their 12 h. Both cut them
/// (a revocation of the share's member on the owner's drive); the share itself stays.
#[test]
fn a_banned_or_locked_down_grantee_s_share_credentials_are_cut() {
    // a ban of the grantee d_x
    let mut a = rows("owner", false);
    a.insert(0, received());
    let (svc, _, sent) = scripted_sent(a);
    let banned = ready(crate::ban::ban_drive(
        &svc.db,
        // the script's rows carry no signature: a database before generations
        rowsig::Signer {
            master: &master(),
            counts: None,
        },
        "d_x",
        "d-x",
        "abuse",
        T + 7 * 86_400,
        "ctl",
        azlin_proto::units::UnixSecs::<azlin_proto::units::WorkerClock>::new(T),
        &[],
    ));
    assert!(
        share_cut(&sent),
        "the ban cuts the share's credentials ({banned:?})"
    );
    // a lockdown from one of the grantee's devices
    let mut a = rows("owner", false);
    a.insert(0, received());
    let (svc, _, sent) = scripted_sent(a);
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/lockdown", "{}"), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert!(
        share_cut(&sent),
        "the lockdown cuts the share's credentials"
    );
    assert!(
        sent_stmt(&sent, "update share_grants").is_none(),
        "the share itself stays"
    );
    // a drive that received no share: the lockdown cuts none
    let (svc, _, sent) = scripted_sent(rows("owner", false));
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/lockdown", "{}"), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert!(!share_cut(&sent));
}

/// K9-12: an owner whose drive is read-only (unpaid) is refused a new share with the contract's
/// code, which the apps know: `drive_read_only` was none of the contract's, so they read it as
/// an unknown error. Nothing is written.
#[test]
fn k9_12_a_read_only_owner_is_refused_a_share_with_the_contract_s_code() {
    let a = with_peer(me_as("read_only"));
    let (svc, _, sent) = scripted_sent(a);
    let body = json!({"prefix": "shared/", "grantee": "d_y", "perms": "ro"}).to_string();
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/shares", &body), T));
    let out = body_of(&r);
    assert_eq!(r.status, 403, "{out}");
    assert_eq!(out["error"], "read_only_unpaid", "{out}");
    assert_eq!(
        azlin_proto::AzlinError::parse(out["error"].as_str().unwrap_or_default()),
        Some(azlin_proto::AzlinError::ReadOnlyUnpaid)
    );
    assert!(
        sent_stmt(&sent, "insert into share_grants").is_none(),
        "no grant is written"
    );
}

/// The grantee `d_x` (from [`crate::sqlite_db::seed_drive`]) received three shares of `d_y`'s
/// bucket: `s_1` accepted and live, `s_2` never accepted, `s_3` revoked.
fn seed_shares(db: &crate::sqlite_db::Sqlite) {
    db.exec(&format!(
        "insert into drives(id, bucket, block_id, tier, quota_bytes, status, period_until, created_at) values('d_y', 'd-y', 1, '100GB', 1, 'active', {}, {})",
        T + 30 * 86_400,
        T - 86_400
    ));
    for (id, accepted, revoked) in [
        ("s_1", "1", "null"),
        ("s_2", "null", "null"),
        ("s_3", "1", "2"),
    ] {
        db.exec(&format!(
            "insert into share_grants(id, bucket, prefix, owner_drive, grantee_drive, perms, created_at, accepted_at, revoked_at) values('{id}', 'd-y', 'shared/{id}/', 'd_y', 'd_x', 'rw', 1, {accepted}, {revoked})"
        ));
    }
}

/// The share members whose credentials a revocation on the owner's drive `d_y` cuts, as the
/// database holds them (committed, not only sent).
fn cut_on_owner(db: &crate::sqlite_db::Sqlite) -> Vec<String> {
    let mut m: Vec<String> = db
        .column("select member from revocations where drive = 'd_y'")
        .into_iter()
        .flatten()
        .collect();
    m.sort();
    m
}

/// TESTREVIEW27 (share_tests.rs:439, shares.rs:409), on a real SQLite: each way a grantee loses
/// its devices' credentials - the operator's ban, the ban's grace running out (the tick), a
/// device's lockdown - commits a revocation of the live share's member on the owner's drive,
/// where share credentials are minted, and only of the live share (not one never accepted or
/// already revoked); the share itself stays. The ban's own result is checked, and the rows are
/// read back from the database, not from what was sent.
#[test]
fn a_grantee_banned_or_locked_down_loses_its_live_share_credentials_in_the_database() {
    use crate::sqlite_db::{seed_drive, sqlite_service};
    let live = vec!["share:s_1".to_string()];
    // the operator's ban
    let (svc, db) = sqlite_service();
    seed_drive(&db, "active", T + 30 * 86_400, T);
    seed_shares(&db);
    let banned = ready(crate::ban::ban_drive(
        &svc.db,
        // the script's rows carry no signature: a database before generations
        rowsig::Signer {
            master: &master(),
            counts: None,
        },
        "d_x",
        "d-x",
        "abuse",
        T + 7 * 86_400,
        "ctl",
        azlin_proto::units::UnixSecs::<azlin_proto::units::WorkerClock>::new(T),
        &[],
    ));
    assert!(banned.is_ok(), "the ban failed: {banned:?}");
    assert_eq!(
        db.count("from drives where id = 'd_x' and ban_until is not null"),
        1
    );
    assert_eq!(
        cut_on_owner(&db),
        live,
        "the ban cuts the live share's credentials"
    );
    assert_eq!(
        db.count("from share_grants where revoked_at is null"),
        2,
        "the shares themselves stay"
    );
    // the grace over: the tick marks the bucket deleted and cuts again (credentials minted
    // since the ban by a device the drive trusts again)
    db.exec("delete from revocations");
    ready(crate::ban::lock_bans(&svc, T + 8 * 86_400)).expect("the tick");
    assert_eq!(
        db.count("from lockdown_log where drive = 'd_x' and action = 'ban_locked'"),
        1,
        "the tick acted on the ban"
    );
    assert_eq!(cut_on_owner(&db), live, "the grace's end cuts them too");
    // a lockdown from one of the grantee's devices
    let (svc, db) = sqlite_service();
    seed_drive(&db, "active", T + 30 * 86_400, T);
    seed_shares(&db);
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/lockdown", "{}"), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(
        cut_on_owner(&db),
        live,
        "the lockdown cuts the live share's credentials"
    );
    assert_eq!(db.count("from share_grants where revoked_at is null"), 2);
    // a drive that received no share: its lockdown cuts nothing on another drive
    let (svc, db) = sqlite_service();
    seed_drive(&db, "active", T + 30 * 86_400, T);
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/lockdown", "{}"), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert!(cut_on_owner(&db).is_empty());
}
