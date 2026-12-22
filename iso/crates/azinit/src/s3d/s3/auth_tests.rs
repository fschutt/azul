//! The real access hooks in-process (TESTREVIEW27, auth.rs:605): [`Auth`] as the listeners run it
//! (s3s with [`super::s3_config`], behind [`super::Front`]), before the stub store, over a
//! [`Control`] installed from a fixture snapshot. The front tests run `StubAuth`/`StubAccess`;
//! these run `impl S3Auth for Auth` and `impl S3Access for Auth` themselves, with temporary
//! credentials minted as the token server mints them, and check what a client is told: the
//! status, the S3 code and `x-azlin-error`, and whether the store was reached.
//!
//! The snapshot is a database from before generations (no generation rows, no anchors): every
//! row counts unsigned, as the row-signature tests (`control.rs`, `rowsig`) assume of what reaches
//! [`Auth`]. What stays uncovered here: the forced poll of an unknown bucket or generation (no
//! control plane), the long-lived keys' generations (control.rs), and the operations behind the
//! hooks (the stub store answers).
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::indexing_slicing)]

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::control::{
    bucket_freeze_key, bucket_freeze_value, Block, BlockSecret, Bucket, ControlSnapshot, LinkBlock,
    ReadOnlyWhy, Revocation, ShareGrant,
};
use azlin_proto::creds::{self, Credentials, Perms, Principal};
use azlin_proto::keys::{seal_to_b64, BoxKey, Seed};

use super::auth::{Auth, AuthNode, OUTSIDE_PREFIX};
use super::fake_turso_tests::FakeTurso;
use super::stub::{self, Answer, Seen};
use crate::s3d::control::Control;

/// The block the fixture's node serves.
const BLOCK: u32 = 1;

/// A node as the hooks see it: a control cache, request ids, no peers, a drain switch.
struct TestNode {
    control: Arc<Control>,
    seq: AtomicU64,
    draining: AtomicBool,
}

impl AuthNode for TestNode {
    fn control(&self) -> &Control {
        &self.control
    }
    fn request_id(&self) -> String {
        format!("test-{}", self.seq.fetch_add(1, Ordering::Relaxed))
    }
    fn endpoints(&self) -> Vec<String> {
        Vec::new()
    }
    fn draining(&self) -> bool {
        self.draining.load(Ordering::Relaxed)
    }
}

/// The node's keys and the block secret of the current epoch.
struct Fx {
    /// The node's seed: its box key opens the block key.
    seed: Seed,
    /// The block's box key: it opens the block secrets.
    block_key: BoxKey,
    /// The current epoch's block secret, which temporary credentials are minted with.
    secret: [u8; 32],
    now: i64,
}

fn fx() -> Fx {
    let mut secret = [0u8; 32];
    azlin_proto::random_bytes(&mut secret);
    Fx {
        seed: Seed::generate(),
        block_key: BoxKey::generate(),
        secret,
        now: crate::util::now(),
    }
}

/// A writable bucket of the block.
fn bucket(name: &str) -> Bucket {
    Bucket {
        name: name.into(),
        block_id: i64::from(BLOCK),
        quota_bytes: azlin_proto::units::ByteSize::tib(1),
        read_only: false,
        canary: false,
        created_at: 0,
        deleted_at: None,
        retention_days: azlin_proto::units::Days::new(14),
        lockdown_until: None,
        ban_until: None,
        read_only_reason: ReadOnlyWhy::default(),
    }
}

/// The block's rows with buckets `d-x` and `d-y`: its key sealed to the node, the current
/// epoch's secret sealed to the block, fetched now.
fn snapshot(f: &Fx) -> ControlSnapshot {
    let (_, node_box) = f.seed.public_keys();
    let word = creds::epoch_of(f.now);
    ControlSnapshot {
        fetched_at: f.now,
        block: Some(Block {
            id: i64::from(BLOCK),
            name: "b1".into(),
            endpoint: "http://127.0.0.1:9000".into(),
            box_pubkey: f.block_key.public_b64(),
            k: 2,
            m: 1,
            created_at: 0,
            backend: "local".into(),
        }),
        block_key_sealed: Some(seal_to_b64(&node_box, &f.block_key.0.to_bytes()).unwrap()),
        block_secrets: vec![BlockSecret {
            block_id: i64::from(BLOCK),
            epoch: i64::from(word),
            sealed: seal_to_b64(&f.block_key.public_b64(), &f.secret).unwrap(),
            not_before: f.now - 3600,
            not_after: f.now + 30 * 86_400,
            sig: None,
        }],
        buckets: vec![bucket("d-x"), bucket("d-y")],
        ..Default::default()
    }
}

/// A node over `snap`.
fn node(f: &Fx, snap: ControlSnapshot) -> Arc<TestNode> {
    let box_secret = BoxKey(f.seed.box_secret());
    let control = Control::new(1, None, None, box_secret, Duration::from_secs(10), 86_400);
    control.install_snapshot(snap);
    Arc::new(TestNode {
        control: Arc::new(control),
        seq: AtomicU64::new(0),
        draining: AtomicBool::new(false),
    })
}

/// The front the listeners serve, with the real hooks over `node`.
fn hooked(node: &Arc<TestNode>) -> (super::Front, Seen) {
    let hooks = |n: &Arc<TestNode>| Auth {
        node: n.clone() as Arc<dyn AuthNode>,
    };
    let (svc, seen) = stub::front_with(super::s3_config(), hooks(node), hooks(node));
    (super::Front(svc, None, super::limits::S3_BODY), seen)
}

/// A principal of drive `d_x` for its bucket `d-x`, issued now.
fn principal(f: &Fx, perms: Perms, prefix: Option<&str>, member: Option<&str>) -> Principal {
    creds::new_principal(
        BLOCK,
        f.now,
        "d_x",
        "d-x",
        perms,
        prefix.map(String::from),
        member.map(String::from),
    )
}

/// The credentials the token server mints for `p` with the current epoch's secret.
fn mint(f: &Fx, p: &Principal) -> Credentials {
    creds::issue(&f.secret, p)
}

/// `method` of `path` signed with `c`, its session token in `x-amz-security-token`.
fn request(c: &Credentials, method: &str, path: &str, body: &[u8]) -> http::Request<s3s::Body> {
    let token = [("x-amz-security-token", c.session_token.expose().as_str())];
    stub::signed_by(
        &c.access_key_id,
        c.secret_access_key.expose(),
        method,
        path,
        &[],
        &token,
        body,
        &stub::now_amz(),
    )
}

async fn send(front: &super::Front, req: http::Request<s3s::Body>) -> Answer {
    stub::send_via(front, req).await
}

/// `(status, S3 code, x-azlin-error)` of an answer.
fn said(a: &Answer) -> (u16, &str, Option<&str>) {
    (a.status, a.code.as_str(), a.azlin.as_deref())
}

#[tokio::test]
async fn auth_a_member_writes_its_own_bucket_and_no_other() {
    let f = fx();
    let n = node(&f, snapshot(&f));
    let (front, seen) = hooked(&n);
    let c = mint(&f, &principal(&f, Perms::Rw, None, Some("m_laptop")));
    let a = send(&front, request(&c, "PUT", "/d-x/a.txt", b"hello")).await;
    assert_eq!(a.status, 200, "{a:?}");
    assert!(
        seen.all()
            .contains(&"store PutObject d-x/a.txt 5".to_string()),
        "{:?}",
        seen.all()
    );
    // the bucket of another drive on the same block: the key does not grant it
    let a = send(&front, request(&c, "GET", "/d-y/a.txt", b"")).await;
    assert_eq!(said(&a), (403, "AccessDenied", None), "{a:?}");
    assert!(
        a.body
            .contains("this key does not grant access to that bucket"),
        "{a:?}"
    );
    assert!(
        !seen.all().iter().any(|s| s.starts_with("store GetObject")),
        "{:?}",
        seen.all()
    );
}

#[tokio::test]
async fn auth_a_revoked_device_reads_nothing_and_its_sibling_goes_on() {
    let f = fx();
    let mut snap = snapshot(&f);
    // the phone was removed now; the drive's revocation of the phone only
    snap.revocations = vec![Revocation {
        drive: "d_x".into(),
        member: Some("m_phone".into()),
        not_before: f.now,
        created_at: f.now,
    }];
    let n = node(&f, snap);
    let (front, seen) = hooked(&n);
    let phone = mint(&f, &principal(&f, Perms::Rw, None, Some("m_phone")));
    let a = send(&front, request(&phone, "GET", "/d-x/a.txt", b"")).await;
    assert_eq!(
        said(&a),
        (403, "InvalidAccessKeyId", Some("credentials_revoked")),
        "{a:?}"
    );
    assert!(!seen.stored(), "{:?}", seen.all());
    let laptop = mint(&f, &principal(&f, Perms::Rw, None, Some("m_laptop")));
    let a = send(&front, request(&laptop, "GET", "/d-x/a.txt", b"")).await;
    assert_eq!(a.status, 200, "{a:?}");
    assert!(seen.stored(), "{:?}", seen.all());
}

/// A credential that was never issued: drive A's token with its bucket rewritten to B's, signed
/// with A's key but not by the block secret (its MAC is not the token's).
#[tokio::test]
async fn auth_a_token_rewritten_to_another_bucket_is_an_invalid_session_token() {
    let f = fx();
    let n = node(&f, snapshot(&f));
    let (front, seen) = hooked(&n);
    let mine = principal(&f, Perms::Rw, None, Some("m_laptop"));
    let c = mint(&f, &mine);
    let other = Principal {
        drive: "d_y".into(),
        bucket: "d-y".into(),
        ..mine
    };
    // same nonce, epoch and block: the same key id, a token whose MAC is no block secret's
    let forged = creds::issue(&[0x5a; 32], &other);
    assert_eq!(forged.access_key_id, c.access_key_id);
    let stolen = Credentials {
        session_token: forged.session_token,
        ..c
    };
    let a = send(&front, request(&stolen, "GET", "/d-y/a.txt", b"")).await;
    assert_eq!(said(&a), (403, "AccessDenied", None), "{a:?}");
    assert!(a.body.contains("invalid session token"), "{a:?}");
    assert!(!seen.stored(), "{:?}", seen.all());
}

#[tokio::test]
async fn auth_a_key_of_an_epoch_the_node_does_not_hold_is_a_session_to_refresh() {
    let f = fx();
    let n = node(&f, snapshot(&f));
    let (front, seen) = hooked(&n);
    // three epochs ahead, generation 0: no row of the snapshot, no newer generation to poll for
    let mut p = principal(&f, Perms::Rw, None, Some("m_laptop"));
    p.epoch = creds::epoch_word(creds::epoch_of(f.now) + 3, 0);
    let c = creds::issue(&[0x11; 32], &p);
    let a = send(&front, request(&c, "GET", "/d-x/a.txt", b"")).await;
    assert_eq!(
        said(&a),
        (403, "InvalidAccessKeyId", Some("session_expired")),
        "{a:?}"
    );
    // a credential of the current epoch whose 12 h are over
    let mut old = principal(&f, Perms::Rw, None, Some("m_laptop"));
    old.issued_at = f.now - creds::TEMP_LIFETIME_SECS.to_i64() - 60;
    old.expires_at = f.now - 60;
    let c = mint(&f, &old);
    let a = send(&front, request(&c, "GET", "/d-x/a.txt", b"")).await;
    assert_eq!(
        said(&a),
        (403, "ExpiredToken", Some("session_expired")),
        "{a:?}"
    );
    assert!(!seen.stored(), "{:?}", seen.all());
}

fn grant(bucket: &str) -> ShareGrant {
    ShareGrant {
        id: "s1".into(),
        bucket: bucket.into(),
        prefix: "shared/".into(),
        owner_drive: "d_x".into(),
        grantee_drive: "d_y".into(),
        perms: "rw".into(),
        cap_bytes: azlin_proto::units::ByteSize::gib(1),
        created_at: 1,
        accepted_at: Some(2),
        revoked_at: None,
    }
}

/// A share's credentials (S14) as the token server mints them: under the owner's drive, for the
/// shared prefix, member `share:<id>`.
#[tokio::test]
async fn auth_a_share_s_credential_works_inside_its_live_grant_only() {
    let f = fx();
    let share = principal(&f, Perms::Rw, Some("shared/"), Some("share:s1"));
    let c = mint(&f, &share);
    // the live grant: the shared folder takes the write, the rest of the bucket is out of scope
    let mut snap = snapshot(&f);
    snap.share_grants = vec![grant("d-x")];
    let n = node(&f, snap);
    let (live, seen) = hooked(&n);
    let a = send(&live, request(&c, "PUT", "/d-x/shared/f.txt", b"hello")).await;
    assert_eq!(a.status, 200, "{a:?}");
    assert!(
        seen.all()
            .contains(&"store PutObject d-x/shared/f.txt 5".to_string()),
        "{:?}",
        seen.all()
    );
    let a = send(&live, request(&c, "PUT", "/d-x/private/f.txt", b"hello")).await;
    assert_eq!(said(&a), (403, "AccessDenied", None), "{a:?}");
    assert!(a.body.contains(OUTSIDE_PREFIX), "{a:?}");
    // the grant revoked: nothing at all, named as a revocation
    let mut snap = snapshot(&f);
    snap.share_grants = vec![ShareGrant {
        revoked_at: Some(f.now - 1),
        ..grant("d-x")
    }];
    let n = node(&f, snap);
    let (revoked, seen) = hooked(&n);
    let a = send(&revoked, request(&c, "GET", "/d-x/shared/f.txt", b"")).await;
    assert_eq!(
        said(&a),
        (403, "InvalidAccessKeyId", Some("credentials_revoked")),
        "{a:?}"
    );
    assert!(a.body.contains("this share was revoked"), "{a:?}");
    assert!(!seen.stored(), "{:?}", seen.all());
    // a grant of another bucket under the same id: the credential does not match it
    let mut snap = snapshot(&f);
    snap.share_grants = vec![grant("d-y")];
    let n = node(&f, snap);
    let (elsewhere, seen) = hooked(&n);
    let a = send(&elsewhere, request(&c, "GET", "/d-x/shared/f.txt", b"")).await;
    assert_eq!(
        said(&a),
        (403, "InvalidAccessKeyId", Some("credentials_revoked")),
        "{a:?}"
    );
    assert!(
        a.body.contains("the credential does not match its share"),
        "{a:?}"
    );
    assert!(!seen.stored(), "{:?}", seen.all());
}

#[tokio::test]
async fn auth_an_unpaid_drive_takes_its_owner_s_deletes_and_refuses_new_data_by_its_reason() {
    let f = fx();
    let mut snap = snapshot(&f);
    let mut unpaid = bucket("d-x");
    unpaid.set_read_only(Some(ReadOnlyWhy::Unpaid));
    snap.buckets = vec![unpaid];
    let n = node(&f, snap);
    let (front, seen) = hooked(&n);
    let c = mint(&f, &principal(&f, Perms::Rw, None, Some("m_laptop")));
    let a = send(&front, request(&c, "PUT", "/d-x/a.txt", b"hello")).await;
    assert_eq!(
        said(&a),
        (403, "AccessDenied", Some("read_only_unpaid")),
        "{a:?}"
    );
    assert!(!seen.stored(), "{:?}", seen.all());
    // the delete passes the hooks: the stub store has no DeleteObject, s3s answers for it
    let a = send(&front, request(&c, "DELETE", "/d-x/a.txt", b"")).await;
    assert_eq!(
        (a.status, a.code.as_str()),
        (501, "NotImplemented"),
        "{a:?}"
    );
    // reads go on
    let a = send(&front, request(&c, "GET", "/d-x/a.txt", b"")).await;
    assert_eq!(a.status, 200, "{a:?}");
}

#[tokio::test]
async fn auth_read_only_credentials_are_stale_for_a_member_and_refused_for_a_link() {
    let f = fx();
    let n = node(&f, snapshot(&f));
    let (front, seen) = hooked(&n);
    // a device's credential minted while the drive was unpaid; the drive takes writes again
    let member = mint(&f, &principal(&f, Perms::Ro, None, Some("m_laptop")));
    let a = send(&front, request(&member, "PUT", "/d-x/a.txt", b"hello")).await;
    assert_eq!(
        said(&a),
        (403, "AccessDenied", Some("credentials_stale")),
        "{a:?}"
    );
    // an access link's credential is read-only by design: refused as it is, nothing to refresh
    let link = mint(&f, &principal(&f, Perms::Ro, Some("pub/"), Some("link:l1")));
    let a = send(&front, request(&link, "PUT", "/d-x/pub/a.txt", b"hello")).await;
    assert_eq!(said(&a), (403, "AccessDenied", None), "{a:?}");
    assert!(a.body.contains("read-only credentials"), "{a:?}");
    assert!(!seen.stored(), "{:?}", seen.all());
    let a = send(&front, request(&link, "GET", "/d-x/pub/a.txt", b"")).await;
    assert_eq!(a.status, 200, "{a:?}");
}

/// A bucket move's write freeze (OD21) is asked after the credential's own permission: a
/// read-only credential is told it is read-only, a writer that the move holds back is told
/// the drive is moving, the owner's deletes and the mover's writes go on.
#[tokio::test]
async fn auth_a_move_s_freeze_holds_writers_after_their_permission_and_not_the_mover() {
    let f = fx();
    let mut snap = snapshot(&f);
    snap.node_config.insert(
        bucket_freeze_key("d-x"),
        bucket_freeze_value(i64::from(BLOCK), f.now),
    );
    let n = node(&f, snap);
    let (front, seen) = hooked(&n);
    let member = mint(&f, &principal(&f, Perms::Rw, None, Some("m_laptop")));
    let a = send(&front, request(&member, "PUT", "/d-x/a.txt", b"hello")).await;
    assert_eq!(
        said(&a),
        (403, "AccessDenied", Some("read_only_moving")),
        "{a:?}"
    );
    let link = mint(&f, &principal(&f, Perms::Ro, Some("pub/"), Some("link:l1")));
    let a = send(&front, request(&link, "PUT", "/d-x/pub/a.txt", b"hello")).await;
    assert_eq!(said(&a), (403, "AccessDenied", None), "{a:?}");
    assert!(a.body.contains("read-only credentials"), "{a:?}");
    assert!(!seen.stored(), "{:?}", seen.all());
    let a = send(&front, request(&member, "DELETE", "/d-x/a.txt", b"")).await;
    assert_eq!(
        (a.status, a.code.as_str()),
        (501, "NotImplemented"),
        "{a:?}"
    );
    let mover = mint(&f, &principal(&f, Perms::Rw, None, Some("ctl:move")));
    let a = send(&front, request(&mover, "PUT", "/d-x/a.txt", b"hello")).await;
    assert_eq!(a.status, 200, "{a:?}");
    assert!(seen.stored(), "{:?}", seen.all());
}

/// A key outside the credential's prefix is refused as outside before a link block is looked
/// at: a link's holder never learns which objects of the bucket were reported.
#[tokio::test]
async fn auth_the_prefix_is_judged_before_a_link_block() {
    let f = fx();
    let mut snap = snapshot(&f);
    let block = |id: i64, key: &str| LinkBlock {
        id,
        bucket: "d-x".into(),
        link_id: None,
        object_key: Some(key.into()),
        reason: "report".into(),
        report_id: None,
        created_at: f.now,
        lifted_at: None,
    };
    snap.link_blocks = vec![block(1, "pub/bad.jpg"), block(2, "secret/bad.jpg")];
    let n = node(&f, snap);
    let (front, seen) = hooked(&n);
    let link = mint(&f, &principal(&f, Perms::Ro, Some("pub/"), Some("link:l1")));
    let a = send(&front, request(&link, "GET", "/d-x/secret/bad.jpg", b"")).await;
    assert_eq!(said(&a), (403, "AccessDenied", None), "{a:?}");
    assert!(a.body.contains(OUTSIDE_PREFIX), "{a:?}");
    let a = send(&front, request(&link, "GET", "/d-x/pub/bad.jpg", b"")).await;
    assert_eq!(
        said(&a),
        (403, "AccessDenied", Some("link_blocked")),
        "{a:?}"
    );
    assert!(!seen.stored(), "{:?}", seen.all());
    let a = send(&front, request(&link, "GET", "/d-x/pub/ok.jpg", b"")).await;
    assert_eq!(a.status, 200, "{a:?}");
    assert!(seen.stored(), "{:?}", seen.all());
}

/// A replaced node answers nothing; a node whose control cache is too old, or that drains,
/// still serves reads and refuses writes, each named.
#[tokio::test]
async fn auth_a_fenced_stale_or_draining_node_refuses_what_it_must() {
    let f = fx();
    let c = mint(&f, &principal(&f, Perms::Rw, None, Some("m_laptop")));
    let fenced = node(&f, snapshot(&f));
    fenced.control.note_registration(false);
    let (front, seen) = hooked(&fenced);
    let a = send(&front, request(&c, "GET", "/d-x/a.txt", b"")).await;
    assert_eq!(
        (a.status, a.code.as_str()),
        (503, "ServiceUnavailable"),
        "{a:?}"
    );
    assert!(!seen.stored(), "{:?}", seen.all());
    // a cache two days old (writes stop past a day)
    let mut old = snapshot(&f);
    old.fetched_at = f.now - 2 * 86_400;
    let stale = node(&f, old);
    let (front, seen) = hooked(&stale);
    let a = send(&front, request(&c, "PUT", "/d-x/a.txt", b"hello")).await;
    assert_eq!(said(&a), (503, "SlowDown", Some("unavailable")), "{a:?}");
    assert!(a.body.contains("control cache too old"), "{a:?}");
    assert!(!seen.stored(), "{:?}", seen.all());
    let a = send(&front, request(&c, "GET", "/d-x/a.txt", b"")).await;
    assert_eq!(a.status, 200, "{a:?}");
    // draining
    let draining = node(&f, snapshot(&f));
    draining.draining.store(true, Ordering::Relaxed);
    let (front, seen) = hooked(&draining);
    let a = send(&front, request(&c, "PUT", "/d-x/a.txt", b"hello")).await;
    assert_eq!(
        said(&a),
        (503, "ServiceUnavailable", Some("maintenance")),
        "{a:?}"
    );
    assert!(!seen.stored(), "{:?}", seen.all());
    let a = send(&front, request(&c, "GET", "/d-x/a.txt", b"")).await;
    assert_eq!(a.status, 200, "{a:?}");
}

/// What a request is told in the table below.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Told {
    /// Through the hooks: the stub store answers (200; 501 for an operation it lacks).
    Pass,
    /// Refused with this `x-azlin-error`, at the status and S3 code the contract gives it.
    Azlin(azlin_proto::errors::AzlinError),
    /// Refused with this plain S3 status and code, no `x-azlin-error`.
    Plain(u16, &'static str),
}

/// The operations of the table: GetObject, PutObject, DeleteObject, UploadPart, ListObjectsV2 and
/// a presigned GetObject, each signed by the owner's read-write device.
const OPS: [&str; 6] = [
    "GET",
    "PUT",
    "DELETE",
    "UploadPart",
    "List",
    "presigned GET",
];

/// `op` of OPS with `c`.
fn op_request(c: &Credentials, op: &str) -> http::Request<s3s::Body> {
    match op {
        "GET" => request(c, "GET", "/d-x/a.txt", b""),
        "PUT" => request(c, "PUT", "/d-x/a.txt", b"hello"),
        "DELETE" => request(c, "DELETE", "/d-x/a.txt", b""),
        "UploadPart" => {
            let token = [("x-amz-security-token", c.session_token.expose().as_str())];
            stub::signed_by(
                &c.access_key_id,
                c.secret_access_key.expose(),
                "PUT",
                "/d-x/a.txt",
                &[("partNumber", "1"), ("uploadId", "u1")],
                &token,
                b"part",
                &stub::now_amz(),
            )
        }
        "List" => {
            let token = [("x-amz-security-token", c.session_token.expose().as_str())];
            stub::signed_by(
                &c.access_key_id,
                c.secret_access_key.expose(),
                "GET",
                "/d-x",
                &[("list-type", "2")],
                &token,
                b"",
                &stub::now_amz(),
            )
        }
        _ => {
            let amz = stub::now_amz();
            let params = azlin_proto::sigv4::SigningParams {
                access_key_id: &c.access_key_id,
                secret_access_key: c.secret_access_key.expose(),
                region: stub::REGION,
                service: "s3",
                amz_date: &amz,
            };
            let url = azlin_proto::sigv4::presign(
                &params,
                "GET",
                &format!("http://{}", stub::HOST),
                "/d-x/a.txt",
                Vec::new(),
                600,
                Some(c.session_token.expose().as_str()),
            );
            let path = url
                .strip_prefix(&format!("http://{}", stub::HOST))
                .unwrap_or(&url)
                .to_string();
            stub::plain("GET", &path)
        }
    }
}

/// TESTREVIEW27 (auth_tests.rs:373): every drive state against every kind of operation through
/// the real hooks: what the client is told (status, S3 code, `x-azlin-error`, Retry-After), and
/// whether the stub store was reached. The states: writable, unpaid, banned within its grace and
/// after it (a presigned link too), locked (archived), a lockdown's delete pause and its pending
/// notice, a move's freeze, the old copy of a moved bucket, a deleted bucket. (A CopyObject whose
/// source is another drive's bucket passes the hooks - its destination is the caller's - and is
/// refused by the store, `copy source must be in the same bucket`; the isolation harness covers
/// it end to end.)
#[tokio::test]
async fn auth_drive_state_by_op_table() {
    use azlin_proto::errors::AzlinError as E;
    use Told::{Azlin, Pass, Plain};
    let f = fx();
    let state = |change: &dyn Fn(&mut ControlSnapshot, &mut Bucket)| {
        let mut snap = snapshot(&f);
        let mut b = bucket("d-x");
        change(&mut snap, &mut b);
        snap.buckets = vec![b, bucket("d-y")];
        snap
    };
    let lockdown = ReadOnlyWhy::LockdownPending.code();
    let unpaid = ReadOnlyWhy::Unpaid.code();
    let moving = ReadOnlyWhy::Moving.code();
    let no_bucket = Plain(404, "NoSuchBucket");
    #[rustfmt::skip]
    let table: Vec<(&str, ControlSnapshot, [Told; 6])> = vec![
        //                                                            GET  PUT  DELETE  UploadPart  List  presigned
        ("writable", state(&|_, _| {}),
            [Pass, Pass, Pass, Pass, Pass, Pass]),
        ("unpaid", state(&|_, b| b.set_read_only(Some(ReadOnlyWhy::Unpaid))),
            [Pass, Azlin(unpaid), Pass, Azlin(unpaid), Pass, Pass]),
        ("banned in its grace", state(&|_, b| b.ban_until = Some(f.now + 7 * 86_400)),
            [Pass, Azlin(E::DriveBanned), Azlin(E::DriveBanned), Azlin(E::DriveBanned), Pass, Azlin(E::DriveBanned)]),
        ("banned past its grace", state(&|_, b| b.ban_until = Some(f.now - 60)),
            [Azlin(E::DriveBanned); 6]),
        ("archived", state(&|_, b| b.set_read_only(Some(ReadOnlyWhy::Archived))),
            [Azlin(E::DriveArchived); 6]),
        ("a lockdown's delete pause", state(&|_, b| b.lockdown_until = Some(f.now + 3_600)),
            [Pass, Pass, Azlin(E::DeletePaused), Pass, Pass, Pass]),
        ("a lockdown's pending notice", state(&|_, b| b.set_read_only(Some(ReadOnlyWhy::LockdownPending))),
            [Pass, Azlin(lockdown), Azlin(lockdown), Azlin(lockdown), Pass, Pass]),
        ("a move's freeze", state(&|s, _| {
            s.node_config.insert(bucket_freeze_key("d-x"), bucket_freeze_value(i64::from(BLOCK), f.now));
        }),
            [Pass, Azlin(moving), Pass, Azlin(moving), Pass, Pass]),
        ("moved away", state(&|s, _| s.moved_away = vec!["d-x".into()]),
            [Pass, Azlin(E::WrongBlock), Azlin(E::WrongBlock), Azlin(E::WrongBlock), Pass, Pass]),
        ("deleted", state(&|_, b| b.deleted_at = Some(f.now - 60)),
            [no_bucket; 6]),
    ];
    let c = mint(&f, &principal(&f, Perms::Rw, None, Some("m_laptop")));
    for (name, snap, want) in table {
        let n = node(&f, snap);
        let (front, seen) = hooked(&n);
        for (op, want) in OPS.iter().zip(want) {
            let before = seen.all().len();
            let a = send(&front, op_request(&c, op)).await;
            let reached = seen.all()[before..].iter().any(|s| s.starts_with("store "));
            let at = format!("{name}, {op}: {a:?}");
            match want {
                Pass => {
                    assert_eq!(a.azlin, None, "{at}");
                    if matches!(*op, "DELETE" | "UploadPart") {
                        // the stub store has neither: s3s answers for it, after the hooks
                        assert_eq!((a.status, a.code.as_str()), (501, "NotImplemented"), "{at}");
                    } else {
                        assert_eq!(a.status, 200, "{at}");
                        assert!(reached, "the store was not reached: {at}");
                    }
                }
                Azlin(code) => {
                    let (status, s3) = code.s3();
                    assert_eq!(said(&a), (status, s3, Some(code.as_str())), "{at}");
                    assert!(!reached, "the store was reached: {at}");
                    if code == E::DeletePaused {
                        let left: u64 = a
                            .retry_after
                            .as_deref()
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(0);
                        assert!((3_500..=3_600).contains(&left), "Retry-After {left}: {at}");
                    }
                }
                Plain(status, s3) => {
                    assert_eq!(said(&a), (status, s3, None), "{at}");
                    assert!(!reached, "the store was reached: {at}");
                }
            }
        }
    }
}

/// REVIEW28 B6-TS8: "the fence comes before the credentials" was a comparison of byte offsets in
/// the text of auth.rs (`let _ = fence(..)` passed it, and so did a fence after the credentials'
/// first use). Through the real hooks the order shows in what an anonymous request is told: a
/// registered node looks at its credentials and finds none (403 AccessDenied); a fenced node has
/// refused it already (503 ServiceUnavailable), and reaches no store.
#[tokio::test]
async fn b6_ts8_a_fenced_node_refuses_before_it_looks_at_credentials() {
    let f = fx();
    let n = node(&f, snapshot(&f));
    let (front, seen) = hooked(&n);
    let anonymous = || stub::plain("GET", "/d-x/a.txt");
    let registered = send(&front, anonymous()).await;
    assert_eq!(
        (registered.status, registered.code.as_str()),
        (403, "AccessDenied"),
        "setup: the credentials are looked at, and there are none: {registered:?}"
    );
    n.control.note_registration(false);
    let fenced = send(&front, anonymous()).await;
    assert_eq!(
        (fenced.status, fenced.code.as_str()),
        (503, "ServiceUnavailable"),
        "B6-TS8: the fenced node looked at the credentials first: {fenced:?}"
    );
    assert!(!seen.stored(), "{:?}", seen.all());
}

/// TESTREVIEW27 s3/tests.rs:373: the fence was checked by finding its call before the
/// credentials in auth.rs's text, so `let _ = fence(..)` passed. Run through the real hooks: a
/// valid signed GET to a node whose `nodes` row is gone is 503 ServiceUnavailable and reaches no
/// store; the same GET once the row is back is served.
#[tokio::test]
async fn auth_a_removed_node_refuses_a_valid_request_and_serves_it_once_registered() {
    let f = fx();
    let n = node(&f, snapshot(&f));
    let (front, seen) = hooked(&n);
    let c = mint(&f, &principal(&f, Perms::Rw, None, Some("m_laptop")));
    let put = send(&front, request(&c, "PUT", "/d-x/fenced.txt", b"x")).await;
    assert_eq!(put.status, 200, "registered, it serves: {put:?}");
    n.control.note_registration(false);
    assert!(n.control.removed());
    let stored = |seen: &Seen| {
        seen.all()
            .iter()
            .filter(|e| e.starts_with("store "))
            .count()
    };
    let before = stored(&seen);
    let a = send(&front, request(&c, "GET", "/d-x/fenced.txt", b"")).await;
    assert_eq!(
        (a.status, a.code.as_str()),
        (503, "ServiceUnavailable"),
        "{a:?}"
    );
    assert_eq!(
        stored(&seen),
        before,
        "a fenced node reached its store: {:?}",
        seen.all()
    );
    n.control.note_registration(true);
    let back = send(&front, request(&c, "GET", "/d-x/fenced.txt", b"")).await;
    assert_eq!(back.status, 200, "{back:?}");
}

// ---- E3 of the audit of the owner's edge cases: how long a removed device's credential works ------

/// The control database a poll reads, with the fixture's rows ([`snapshot`], as SQL): the block and
/// its key sealed to the node, the node's own row, the current epoch's secret sealed to the block,
/// the buckets `d-x` and `d-y`. A database from before generations: no generation rows, every row
/// counts unsigned (as the module's snapshot is).
fn seeded(f: &Fx) -> FakeTurso {
    let turso = FakeTurso::start();
    let (node_sign, node_box) = f.seed.public_keys();
    let sealed_key = seal_to_b64(&node_box, &f.block_key.0.to_bytes()).unwrap();
    let sealed_secret = seal_to_b64(&f.block_key.public_b64(), &f.secret).unwrap();
    let word = creds::epoch_of(f.now);
    turso.exec(&format!(
        "insert into blocks(id, name, endpoint, box_pubkey, k, m, backend, created_at) values({BLOCK}, 'b1', 'http://127.0.0.1:9000', '{}', 2, 1, 'local', 0);
         insert into nodes(id, block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, created_at, version) values(1, {BLOCK}, 0, 'n1', '{node_sign}', '{node_box}', '127.0.0.1:1', 'http://127.0.0.1:9000', 0, 0);
         insert into block_keys(block_id, node_id, sealed_key) values({BLOCK}, 1, '{sealed_key}');
         insert into block_secrets(block_id, epoch, sealed, not_before, not_after) values({BLOCK}, {word}, '{sealed_secret}', {}, {});
         insert into buckets(name, block_id, quota_bytes, created_at) values('d-x', {BLOCK}, 1099511627776, 0), ('d-y', {BLOCK}, 1099511627776, 0);",
        f.block_key.public_b64(),
        f.now - 3600,
        f.now + 30 * 86_400,
    ));
    turso
}

/// A node whose control plane is the real [`Control`] polling `turso` every `poll`, as
/// `s3d::run` makes it (the cache's age bound is production's, [`CONTROL_CACHE_MAX_AGE`]).
fn polled_node(f: &Fx, turso: &FakeTurso, poll: Duration) -> Arc<TestNode> {
    let client = crate::util::http::control_client(turso.url(), None);
    let control = Control::new(
        1,
        Some(client),
        None,
        BoxKey(f.seed.box_secret()),
        poll,
        azlin_proto::cadence::CONTROL_CACHE_MAX_AGE.to_i64(),
    );
    Arc::new(TestNode {
        control: Arc::new(control),
        seq: AtomicU64::new(0),
        draining: AtomicBool::new(false),
    })
}

/// A revocation of member `member` of drive `d_x`, as the token server writes it when a device is
/// removed, with the stamp `not_before` (credentials issued at or before it are cut off).
fn removal_row(member: &str, not_before: i64, created_at: i64) -> String {
    format!(
        "insert into revocations(drive, member, not_before, created_at) values('d_x', '{member}', {not_before}, {created_at})"
    )
}

/// What `method` of `path` with `c` is told (a write carries a body of five bytes).
async fn told(front: &super::Front, c: &Credentials, method: &str, path: &str) -> Answer {
    let body: &[u8] = if method == "GET" { b"" } else { b"hello" };
    send(front, request(c, method, path, body)).await
}

/// E3, T18: a device removed from a drive is refused by every node at its next poll of the control
/// database. The removal commits a revocation row in Turso; the node's own loop (`Control::start`:
/// a poll, then a sleep of the poll interval, for ever) reads the row with the next poll and the
/// device's credential - good for 12 h, and until then judged by the node alone - is refused as
/// revoked (403 `credentials_revoked`), its sibling's goes on. Production's interval is 30 s
/// (`cadence::POLL`); the loop runs here on a short one (1.5 s, long enough that a loaded machine
/// does not bunch two polls before the test looks) so the test needs no 30 s, and what it bounds is
/// the number of polls, not seconds: at most two start after the commit's moment (the one in flight
/// may have read before it) - "one poll" of delay plus the poll's own duration, which is what a
/// removal costs the owner: at most 30 s plus a poll.
#[tokio::test]
async fn auth_a_removed_device_is_refused_within_one_poll() {
    let f = fx();
    let turso = seeded(&f);
    assert_eq!(
        crate::s3d::poll_interval(None),
        Duration::from_secs(30),
        "the interval a node polls Turso by, without node.toml's [dev] poll_interval_secs"
    );
    let poll = Duration::from_millis(1500);
    let n = polled_node(&f, &turso, poll);
    n.control.start().await;
    assert!(
        n.control.is_loaded(),
        "the first poll loaded the block: {:?}",
        n.control.last_error.read().map(|e| e.clone())
    );
    let (front, seen) = hooked(&n);
    let phone = mint(&f, &principal(&f, Perms::Rw, None, Some("m_phone")));
    let laptop = mint(&f, &principal(&f, Perms::Rw, None, Some("m_laptop")));
    let a = told(&front, &phone, "GET", "/d-x/a.txt").await;
    assert_eq!(a.status, 200, "before the removal: {a:?}");
    // the removal commits in Turso while the node is between two polls
    let polls_before = turso.ran("select revocations.*");
    turso.exec(&removal_row("m_phone", f.now, f.now));
    let committed = std::time::Instant::now();
    let refused = loop {
        let a = told(&front, &phone, "GET", "/d-x/a.txt").await;
        if a.status != 200 {
            break a;
        }
        assert!(
            committed.elapsed() < Duration::from_secs(20),
            "the removed device is still served 20 s after the removal: {a:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(
        said(&refused),
        (403, "InvalidAccessKeyId", Some("credentials_revoked")),
        "{refused:?}"
    );
    let polls = turso.ran("select revocations.*") - polls_before;
    assert!(
        polls <= 2,
        "{polls} polls started between the removal's commit and the refusal: one may have been in flight, the next must see it"
    );
    // its sibling is not the removed member
    let a = told(&front, &laptop, "GET", "/d-x/a.txt").await;
    assert_eq!(a.status, 200, "{a:?}");
    assert!(seen.stored(), "{:?}", seen.all());
}

/// E3, T19: the documented worst case, pinned. A node cut off from Turso serves from its cache: a
/// removal made meanwhile reaches it only at its first good poll, so a credential minted before the
/// removal is accepted - reads AND writes - until its own end, 12 h after it was issued
/// (`creds::TEMP_LIFETIME_SECS`), and while the cache is under a day old (`CONTROL_CACHE_MAX_AGE`);
/// then it is refused as expired. Past a day without a poll every write is refused (503 whoever
/// asks) and reads go on. When the poll recovers the removal applies at once. The clocks are the
/// credential's issue time and the cache's age (`Control::extra_age`, the node's own
/// `control_age_secs` fault): the checks read `now() - stamp`, so a 13-hour timeline is the stamps
/// moved, to the minute.
#[tokio::test]
async fn auth_a_node_cut_off_from_turso_accepts_a_revoked_credential_only_until_its_expiry() {
    let f = fx();
    let turso = seeded(&f);
    let life = creds::TEMP_LIFETIME_SECS.to_i64();
    let day = azlin_proto::cadence::CONTROL_CACHE_MAX_AGE.to_i64();
    assert_eq!(life, 12 * 3600, "a temporary credential lives 12 h");
    assert_eq!(day, 24 * 3600, "a node writes from a cache up to a day old");
    let n = polled_node(&f, &turso, crate::s3d::poll_interval(None));
    n.control.poll_once().await.expect("the first poll");
    assert!(n.control.is_loaded());
    // Turso is out of reach; the phone is removed there three hours ago
    turso.answer(false);
    turso.exec(&removal_row("m_phone", f.now - 3 * 3600, f.now - 3 * 3600));
    assert!(
        n.control.poll_once().await.is_err(),
        "the poll cannot reach Turso"
    );
    let (front, seen) = hooked(&n);
    let phone = |issued_ago: i64| {
        let mut p = principal(&f, Perms::Rw, None, Some("m_phone"));
        p.issued_at = f.now - issued_ago;
        p.expires_at = p.issued_at + life;
        mint(&f, &p)
    };
    // T0 + 12 h 59 min: the last poll was 12 h 59 min ago, the credential was minted 11 h 59 min
    // ago (T0 + 1 h) and has a minute left
    n.control.extra_age.store(life + 59 * 60, Ordering::Relaxed);
    let c = phone(life - 60);
    let a = told(&front, &c, "GET", "/d-x/a.txt").await;
    assert_eq!(
        a.status, 200,
        "a removed device reads from a stale cache: {a:?}"
    );
    let a = told(&front, &c, "PUT", "/d-x/a.txt").await;
    assert_eq!(
        a.status, 200,
        "and writes while the cache is under a day: {a:?}"
    );
    assert!(seen.stored(), "{:?}", seen.all());
    // T0 + 13 h: the same credential's 12 h are over
    let gone = phone(life + 60);
    let a = told(&front, &gone, "GET", "/d-x/a.txt").await;
    assert_eq!(
        said(&a),
        (403, "ExpiredToken", Some("session_expired")),
        "{a:?}"
    );
    // a day and a minute without a poll: every write is refused, reads go on
    n.control.extra_age.store(day + 60, Ordering::Relaxed);
    let laptop = mint(&f, &principal(&f, Perms::Rw, None, Some("m_laptop")));
    let a = told(&front, &laptop, "PUT", "/d-x/b.txt").await;
    assert_eq!(a.status, 503, "{a:?}");
    assert!(a.body.contains("control cache too old"), "{a:?}");
    let a = told(&front, &c, "GET", "/d-x/a.txt").await;
    assert_eq!(a.status, 200, "reads go on from the cache: {a:?}");
    // Turso answers again: the first good poll applies the removal
    turso.answer(true);
    n.control.extra_age.store(0, Ordering::Relaxed);
    n.control.poll_once().await.expect("the first good poll");
    let a = told(&front, &c, "GET", "/d-x/a.txt").await;
    assert_eq!(
        said(&a),
        (403, "InvalidAccessKeyId", Some("credentials_revoked")),
        "{a:?}"
    );
    let a = told(&front, &laptop, "PUT", "/d-x/b.txt").await;
    assert_eq!(a.status, 200, "writes again: {a:?}");
}

#[path = "only_adds_tests.rs"]
mod only_adds_tests;
