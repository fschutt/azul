//! A Stop reaches the longest steps of a bucket move (X-DELTA-STRUCT-KIT-1, -4, -14): the copy pass
//! asks for it at every batch, the sweep at every try and every batch, and a run that was stopped
//! ends as the stop it is - the CLI's exit code is `CANCELLED`, the lease is given back and the
//! partial copy is cleaned up to its end. The blocks are S3 stand-ins that answer what the mover
//! asks (a listing, HEAD, GET, PUT, DELETE, DeleteObjects, an upload that is never finished) and that
//! can set the run's cancel flag, as the window's Stop does, when the n-th request of a kind arrives.

use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::{Request, Response};

use super::*;
use crate::ctl::operation::OpKind;
use crate::ctx::{self, Io};

pub(crate) type Hook = Box<dyn FnOnce() + Send>;

/// What the stand-in holds and saw.
#[derive(Default)]
pub(crate) struct S3 {
    /// (bucket, key) to bytes.
    pub(crate) objects: BTreeMap<(String, String), Vec<u8>>,
    /// The objects that carry the mover's mark.
    marked: BTreeSet<(String, String)>,
    /// The buckets that have moved away from here: they take no upload.
    pub(crate) moved_away: BTreeSet<String>,
    /// The numbers of the unfinished uploads.
    pub(crate) uploads: BTreeSet<String>,
    /// Every request, as `METHOD /path?query`.
    pub(crate) log: Vec<String>,
    /// Runs once, before the stand-in answers the `n`-th request whose line starts with the prefix.
    hook: Option<(String, usize, Hook)>,
    /// Requests seen so far that match the hook's prefix.
    pub(crate) matched: usize,
}

pub(crate) type Shared = Arc<Mutex<S3>>;

impl S3 {
    /// The objects of `bucket`.
    pub(crate) fn holds(&self, bucket: &str) -> usize {
        self.objects.keys().filter(|(b, _)| b == bucket).count()
    }

    /// The requests so far that start with `prefix` (`GET /bucket/k`).
    pub(crate) fn asked(&self, prefix: &str) -> usize {
        self.log.iter().filter(|l| l.starts_with(prefix)).count()
    }
}

/// Path-style S3 as far as the mover uses it: a listing (the keys of the bucket in order, at most
/// `max-keys`), HEAD, GET, PUT, DELETE, DeleteObjects, and the start, the question for and the end of
/// an upload without parts. Signatures are not checked.
async fn serve(s3: Shared, req: Request<Incoming>) -> Result<Response<Full<Bytes>>, Infallible> {
    let method = req.method().as_str().to_string();
    let path = req.uri().path().trim_start_matches('/').to_string();
    let query = req.uri().query().unwrap_or("").to_string();
    let mark = azlin_proto::raft::MOVED_HEADER;
    let marked = req.headers().contains_key(mark);
    let body = req.into_body().collect().await.unwrap().to_bytes().to_vec();
    let line = if query.is_empty() {
        format!("{method} /{path}")
    } else {
        format!("{method} /{path}?{query}")
    };
    let due = {
        let mut s = s3.lock().unwrap();
        s.log.push(line.clone());
        let hit = s
            .hook
            .as_ref()
            .is_some_and(|(prefix, _, _)| line.starts_with(prefix.as_str()));
        if hit {
            s.matched += 1;
        }
        let n = s.hook.as_ref().map_or(0, |(_, n, _)| *n);
        if hit && s.matched == n {
            s.hook.take().map(|(_, _, run)| run)
        } else {
            None
        }
    };
    if let Some(run) = due {
        run();
    }
    let (bucket, key) = path.split_once('/').unwrap_or((path.as_str(), ""));
    let at = (bucket.to_string(), key.to_string());
    let mut s = s3.lock().unwrap();
    let answer = |status: u16, body: Vec<u8>| {
        Response::builder()
            .status(status)
            .header("etag", "\"e\"")
            .body(Full::new(Bytes::from(body)))
            .unwrap()
    };
    let upload = query
        .split('&')
        .find_map(|kv| kv.strip_prefix("uploadId="))
        .map(String::from);
    let r = match method.as_str() {
        "POST" if query.starts_with("uploads") => {
            if s.moved_away.contains(bucket) {
                answer(
                    301,
                    b"<Error><Code>PermanentRedirect</Code></Error>".to_vec(),
                )
            } else {
                let id = format!("u{}", s.log.len());
                s.uploads.insert(id.clone());
                let text = format!("<InitiateMultipartUploadResult><UploadId>{id}</UploadId></InitiateMultipartUploadResult>");
                answer(200, text.into_bytes())
            }
        }
        "GET" if upload.is_some() => {
            if upload.is_some_and(|id| s.uploads.contains(&id)) {
                answer(200, b"<ListPartsResult></ListPartsResult>".to_vec())
            } else {
                answer(404, b"<Error><Code>NoSuchUpload</Code></Error>".to_vec())
            }
        }
        "DELETE" if upload.is_some() => {
            s.uploads.retain(|id| Some(id) != upload.as_ref());
            answer(204, vec![])
        }
        "HEAD" if s.objects.contains_key(&at) => {
            let mut head = answer(200, vec![]);
            if s.marked.contains(&at) {
                let value = hyper::header::HeaderValue::from_static("1");
                head.headers_mut().insert(mark, value);
            }
            head
        }
        "HEAD" => answer(404, vec![]),
        "GET" if key.is_empty() && query.contains("list-type=2") => {
            let max: usize = query
                .split('&')
                .find_map(|kv| kv.strip_prefix("max-keys="))
                .and_then(|n| n.parse().ok())
                .unwrap_or(1000);
            let listed: Vec<(String, usize)> = s
                .objects
                .iter()
                .filter(|((b, _), _)| b == bucket)
                .take(max)
                .map(|((_, k), v)| (k.clone(), v.len()))
                .collect();
            let contents: String = listed
                .iter()
                .map(|(k, n)| format!("<Contents><Key>{k}</Key><ETag>\"e\"</ETag><Size>{n}</Size><LastModified>2026-01-01T00:00:00.000Z</LastModified></Contents>"))
                .collect();
            answer(
                200,
                format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListBucketResult><KeyCount>{}</KeyCount><IsTruncated>false</IsTruncated>{contents}</ListBucketResult>", listed.len()).into_bytes(),
            )
        }
        "GET" => match s.objects.get(&at) {
            Some(o) => answer(200, o.clone()),
            None => answer(404, vec![]),
        },
        "PUT" => {
            if marked {
                s.marked.insert(at.clone());
            } else {
                s.marked.remove(&at);
            }
            s.objects.insert(at, body);
            answer(200, vec![])
        }
        "DELETE" => {
            s.objects.remove(&at);
            answer(204, vec![])
        }
        "POST" if query.contains("delete") => {
            let asked = azlin_proto::s3req::xml_all(&String::from_utf8_lossy(&body), "Key")
                .into_iter()
                .map(azlin_proto::s3req::xml_unescape)
                .collect::<Vec<_>>();
            let mut done = String::new();
            for k in &asked {
                s.objects.remove(&(bucket.to_string(), k.clone()));
                done.push_str(&format!("<Deleted><Key>{k}</Key></Deleted>"));
            }
            answer(
                200,
                format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?><DeleteResult>{done}</DeleteResult>"
                )
                .into_bytes(),
            )
        }
        _ => answer(405, vec![]),
    };
    Ok(r)
}

/// A stand-in on a port of the current runtime: its URL and what it holds and saw.
pub(crate) async fn stand_in() -> (String, Shared) {
    let s3: Shared = Arc::new(Mutex::new(S3::default()));
    (address_of(&s3).await, s3)
}

/// One more address of the stand-in `s3`, as a cluster has one for each of its servers.
pub(crate) async fn address_of(s3: &Shared) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let shared = s3.clone();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let s = shared.clone();
            tokio::spawn(async move {
                let svc = hyper::service::service_fn(move |req| serve(s.clone(), req));
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(hyper_util::rt::TokioIo::new(stream), svc)
                    .await;
            });
        }
    });
    format!("http://{addr}")
}

/// A server in slot 0 of `block`, reached at `url`, that is alive and reads what a bucket move
/// writes. Its number.
pub(crate) async fn a_server(
    ctl: &Ctl,
    (block, key): &(Signed<Block>, azlin_proto::keys::BoxKey),
    name: &str,
    url: &str,
) -> i64 {
    let (node, _) = ctl
        .node_add(
            block,
            key,
            0,
            name,
            &format!("{name}.test:7000"),
            url,
            None,
            None,
            Some("a token".into()),
            Ports::default(),
            Vec::new(),
            None,
            Dev::default(),
        )
        .await
        .unwrap();
    let now = azlin_proto::control::DB_NOW_SQL;
    ctl.client
        .execute(
            &format!(
                "insert into node_status (node_id, ready, raft_protocol, received_at, reported_at) \
                 values (?, 1, ?, {now}, {now})"
            ),
            args![node.id, azlin_proto::raft::MOVE_PROTOCOL],
        )
        .await
        .unwrap();
    node.id
}

/// `n` objects of one byte, `k000`..., in `bucket`.
fn fill(s3: &Shared, bucket: &str, n: usize) {
    fill_with(s3, bucket, n, &[1]);
}

/// `n` objects `k000`... of `body` in `bucket`.
pub(crate) fn fill_with(s3: &Shared, bucket: &str, n: usize, body: &[u8]) {
    let mut s = s3.lock().unwrap();
    for i in 0..n {
        s.objects
            .insert((bucket.to_string(), format!("k{i:03}")), body.to_vec());
    }
}

/// From the `n`-th request that starts with `prefix`, the run is told to stop (the window's Stop).
pub(crate) fn stop_at(s3: &Shared, prefix: &str, n: usize, cancel: &Arc<AtomicBool>) {
    let cancel = cancel.clone();
    s3.lock().unwrap().hook = Some((
        prefix.to_string(),
        n,
        Box::new(move || cancel.store(true, Ordering::SeqCst)),
    ));
}

fn mark() -> (String, String) {
    ("x-amz-meta-azlin-moved".to_string(), "1".to_string())
}

fn client() -> reqwest::Client {
    azinit::util::install_crypto_provider();
    azinit::util::http::build_client(std::time::Duration::from_secs(30))
}

/// A run that nobody reads the output of, and the flag that stops it.
fn quiet_run() -> (Io, Arc<AtomicBool>) {
    let io = Io::new(std::io::sink(), std::io::sink());
    let cancel = io.cancel.clone();
    (io, cancel)
}

// ---- the copy pass: a Stop is seen at the next batch ----------------------------------------------

/// X-DELTA-STRUCT-KIT-1: `copy_pass` asked the lease before each batch of 64 and never the cancel
/// flag, so a Stop in the first minute of a pass over a terabyte was seen at the end of the pass,
/// hours later, while batches went on writing on the destination. The Stop comes when the first
/// object is read; the batch in flight finishes (64 objects), and no second batch is sent: the
/// pass ends with the stop (a typed error), 136 objects short of the end.
#[tokio::test]
async fn x_delta_struct_kit_1_a_stop_ends_a_copy_pass_at_its_next_batch_not_at_its_end() {
    let (url, s3) = stand_in().await;
    fill(&s3, "src", 200);
    let (io, cancel) = quiet_run();
    let (_run, _entered) = ctx::begin(io);
    stop_at(&s3, "GET /src/k", 1, &cancel);
    let src = S3Client::with_static_keys(&url, "src", "ak", "sk");
    let dst = S3Client::with_static_keys(&url, "dst", "ak", "sk");
    // a plan holds no lease and still honours the cancel
    let e = copy_pass(&client(), &src, &dst, None, None, &mark(), None)
        .await
        .expect_err("the pass went on to its end after the Stop");
    assert!(ctx::was_cancelled(&e), "{e:#}");
    let s = s3.lock().unwrap();
    assert_eq!(
        s.holds("dst"),
        64,
        "the batch in flight finished and no further batch was sent"
    );
    assert_eq!(s.holds("src"), 200, "the source is only read");
}

// ---- the sweep: through the function the move and `bucket sweep` call ---------------------------------

/// `f` with a stand-in control database and a trial environment's token master (the rows a block and
/// a bucket need are signed), the schema applied.
fn with_db<F, Fut>(f: F)
where
    F: FnOnce(Ctl) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let master = azlin_proto::master::MasterKey::new(0, [3; 32]);
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        f(ctl).await
    });
}

/// Two blocks (ids 1 and 2, no nodes) and the lease of a move of `d-x`.
async fn two_blocks_and_a_lease(ctl: &Ctl) -> ([i64; 2], Arc<Operation>) {
    let (b1, _) = ctl
        .block_create("b1", "http://b1.test", 2, 1, "local")
        .await
        .unwrap();
    let (b2, _) = ctl
        .block_create("b2", "http://b2.test", 2, 1, "local")
        .await
        .unwrap();
    let op = Operation::begin(ctl, OpKind::BucketMove, "d-x")
        .await
        .expect("the move's lease");
    ([b1.id, b2.id], Arc::new(op))
}

/// X-DELTA-STRUCT-KIT-14 (and -1): the sweep, through `sweep_until_done`, stops before the first
/// DELETE on the destination when its lease is lost: the lease is lost while the pass lists the two
/// buckets (the run was stopped for as long as its lease lasts), and the pass asks the lease before
/// its first batch of deletes. The old tests called `end_sweep` and the plan functions; none ran a
/// sweep, so the guard of X-DELTA-OPS-CMD-1 (`Some(op)` in the pass, the proof before a batch) was
/// pinned by nothing. The run ends at once with the loss ([`operation::Lost`]), not after the
/// 30 seconds between two tries.
#[test]
fn x_delta_struct_kit_14_a_sweep_that_loses_its_lease_sends_no_delete() {
    with_db(|ctl| async move {
        let (url, s3) = stand_in().await;
        // the destination holds 100 keys the source no longer has: the sweep deletes them all
        fill(&s3, "dst", 100);
        let (blocks, op) = two_blocks_and_a_lease(&ctl).await;
        let lost = op.clone();
        s3.lock().unwrap().hook = Some((
            "GET /dst?list-type=2".to_string(),
            1,
            Box::new(move || lost.stalled_for_test(OpKind::BucketMove.ttl())),
        ));
        let src = S3Client::with_static_keys(&url, "src", "ak", "sk");
        let dst = S3Client::with_static_keys(&url, "dst", "ak", "sk");
        let began = std::time::Instant::now();
        let e = sweep_until_done(
            &ctl,
            &client(),
            &src,
            &dst,
            1_000,
            &mark(),
            blocks,
            &azlin_proto::control::bucket_freeze_key("d-x"),
            &op,
        )
        .await
        .expect_err("a sweep without its lease went on");
        assert!(
            e.downcast_ref::<operation::Lost>().is_some(),
            "the loss, typed: {e:#}"
        );
        assert!(
            began.elapsed() < std::time::Duration::from_secs(10),
            "it waited for a retry: {:?}",
            began.elapsed()
        );
        let s = s3.lock().unwrap();
        assert_eq!(s.asked("DELETE /dst/"), 0, "{:?}", s.log);
        assert_eq!(s.holds("dst"), 100, "the destination is as it was");
    });
}

/// X-DELTA-STRUCT-KIT-1: a Stop in a sweep ends it at its next batch, with the stop's own error and
/// at once (no retry in 30 seconds), and the sweep stays pending: its freeze knob stays.
#[test]
fn x_delta_struct_kit_1_a_stop_ends_a_sweep_at_its_next_batch_and_it_stays_pending() {
    with_db(|ctl| async move {
        let (url, s3) = stand_in().await;
        fill(&s3, "dst", 130);
        let (blocks, op) = two_blocks_and_a_lease(&ctl).await;
        let knob = azlin_proto::control::bucket_freeze_key("d-x");
        ctl.node_config_set(
            &knob,
            &azlin_proto::control::bucket_freeze_value(blocks[0], 1_000),
        )
        .await
        .unwrap();
        let (io, cancel) = quiet_run();
        let (_run, _entered) = ctx::begin(io);
        stop_at(&s3, "DELETE /dst/k", 1, &cancel);
        let src = S3Client::with_static_keys(&url, "src", "ak", "sk");
        let dst = S3Client::with_static_keys(&url, "dst", "ak", "sk");
        let began = std::time::Instant::now();
        let e = sweep_until_done(
            &ctl,
            &client(),
            &src,
            &dst,
            1_000,
            &mark(),
            blocks,
            &knob,
            &op,
        )
        .await
        .expect_err("a sweep that was told to stop went on");
        assert!(ctx::was_cancelled(&e), "{e:#}");
        assert!(
            began.elapsed() < std::time::Duration::from_secs(10),
            "it waited for a retry: {:?}",
            began.elapsed()
        );
        {
            let s = s3.lock().unwrap();
            assert_eq!(
                s.asked("DELETE /dst/"),
                64,
                "the batch in flight finished, no further batch was sent"
            );
        }
        let held = ctl
            .client
            .query(
                "select value from node_config where key = ?",
                args![knob.clone()],
            )
            .await
            .unwrap();
        assert_eq!(held.len(), 1, "a stopped sweep is pending: its knob stays");
    });
}

/// X-DELTA-NODE2-5: `end_sweep` said that the freeze knob stayed and swallowed the failure ("the sweep
/// is done", "nothing worse"), so a sweep whose knob delete failed (a blip of the control database)
/// answered done: `bucket move --finish` went on and purged the old copy under a pending sweep, and the
/// next `bucket sweep` read the emptied old copy and deleted the live destination's mover copies. The
/// sweep, through `sweep_until_done`, is NOT done while its knob stands: the error says so and the
/// knob stays. A control database that refuses the delete is a trigger here. RED by the fix
/// reverted: the sweep answered `Ok`.
#[test]
fn x_delta_node2_5_a_sweep_whose_freeze_knob_cannot_be_deleted_is_not_done() {
    with_db(|ctl| async move {
        let (url, s3) = stand_in().await;
        // nothing to carry or delete: the pass is done at once
        let _ = &s3;
        let (blocks, op) = two_blocks_and_a_lease(&ctl).await;
        let knob = azlin_proto::control::bucket_freeze_key("d-x");
        let value = azlin_proto::control::bucket_freeze_value(blocks[0], 1_000);
        ctl.node_config_set(&knob, &value).await.unwrap();
        ctl.client
            .execute(
                "create trigger refuse_freeze_delete before delete on node_config \
                 when old.key like 'bucket_move_freeze:%' \
                 begin select raise(abort, 'the control database refused'); end",
                vec![],
            )
            .await
            .unwrap();
        let src = S3Client::with_static_keys(&url, "src", "ak", "sk");
        let dst = S3Client::with_static_keys(&url, "dst", "ak", "sk");
        let e = sweep_until_done(
            &ctl,
            &client(),
            &src,
            &dst,
            1_000,
            &mark(),
            blocks,
            &knob,
            &op,
        )
        .await
        .expect_err("a sweep whose knob stayed was called done");
        let text = format!("{e:#}");
        assert!(
            text.contains(&knob) && text.contains("stays pending"),
            "the error names the knob and says the sweep is pending: {text}"
        );
        let held = ctl
            .client
            .query(
                "select value from node_config where key = ?",
                args![knob.clone()],
            )
            .await
            .unwrap();
        assert_eq!(held.len(), 1, "the knob stands: the sweep is pending");
        assert_eq!(
            held.first().map(|r| r.str("value")),
            Some(value),
            "and it is the value this sweep read"
        );
    });
}

/// X-DELTA-NODE2-5, the second guard: the old copy's deletion rests on the freeze knob being gone
/// (`old_copy_checks`, proved by the lease before the purge and before each batch). A knob that
/// stands means the sweep, which reads the old copy, is pending. Through `Operation::own`, as
/// `finish_purging` and the move's `--finish` prove it: refused while the knob stands, with the
/// reason; proved once it is gone. RED by the fix reverted: the proof was given with the knob
/// standing.
#[test]
fn x_delta_node2_5_the_old_copy_is_not_deleted_while_the_freeze_knob_stands() {
    with_db(|ctl| async move {
        let (blocks, op) = two_blocks_and_a_lease(&ctl).await;
        let freeze = azlin_proto::control::bucket_freeze_key("d-x");
        let knob = "bucket_move:d-x".to_string();
        let raw = azlin_proto::control::bucket_move_value(blocks[0], 1_000, blocks[1]);
        ctl.node_config_set(&knob, &raw).await.unwrap();
        ctl.node_config_set(
            &freeze,
            &azlin_proto::control::bucket_freeze_value(blocks[0], 1_000),
        )
        .await
        .unwrap();
        let refused = op
            .own(&ctl, old_copy_checks("d-x", blocks[0], &knob, &raw))
            .await
            .expect_err("the old copy was proved deletable under a pending sweep");
        assert!(
            format!("{refused}").contains("freeze knob is still there"),
            "{refused}"
        );
        ctl.client
            .execute(
                "delete from node_config where key = ?",
                args![freeze.clone()],
            )
            .await
            .unwrap();
        assert!(
            op.own(&ctl, old_copy_checks("d-x", blocks[0], &knob, &raw))
                .await
                .is_ok(),
            "the sweep is done and nothing else stands in the way"
        );
    });
}

/// X-DELTA-STRUCT-KIT-14: the knob test called `end_sweep`, so a sweep that went back to deleting
/// its knob by the key passed it. Through `sweep_until_done`: a sweep that is done deletes the knob
/// it read (block 1, frozen at 1000) and leaves the knob of a newer move of the bucket (block 3, at
/// 2000) where it is.
#[test]
fn x_delta_struct_kit_14_a_done_sweep_through_sweep_until_done_keeps_a_newer_moves_knob() {
    with_db(|ctl| async move {
        let (url, s3) = stand_in().await;
        // nothing to carry or delete: the pass is done at once
        let _ = &s3;
        let (blocks, op) = two_blocks_and_a_lease(&ctl).await;
        let knob = azlin_proto::control::bucket_freeze_key("d-x");
        let value = || async {
            ctl.client
                .query(
                    "select value from node_config where key = ?",
                    args![knob.clone()],
                )
                .await
                .unwrap()
                .first()
                .map(|r| r.str("value"))
        };
        let src = S3Client::with_static_keys(&url, "src", "ak", "sk");
        let dst = S3Client::with_static_keys(&url, "dst", "ak", "sk");
        let (http, moved) = (client(), mark());
        let sweep = || sweep_until_done(&ctl, &http, &src, &dst, 1_000, &moved, blocks, &knob, &op);
        // a newer move of the bucket froze it again meanwhile: its knob stays
        let newer = azlin_proto::control::bucket_freeze_value(3, 2_000);
        ctl.client
            .execute(
                "insert into node_config(key, value) values(?, ?)",
                args![knob.clone(), newer.clone()],
            )
            .await
            .unwrap();
        sweep().await.expect("nothing to sweep");
        assert_eq!(value().await.as_deref(), Some(newer.as_str()));
        // the knob this sweep read goes with it
        ctl.client
            .execute(
                "update node_config set value = ? where key = ?",
                args![
                    azlin_proto::control::bucket_freeze_value(blocks[0], 1_000),
                    knob.clone()
                ],
            )
            .await
            .unwrap();
        sweep().await.expect("nothing to sweep");
        assert_eq!(value().await, None, "its own knob goes");
    });
}

// ---- the command: `bucket move` through the run the CLI makes -----------------------------------------

/// A writer the test reads back.
#[derive(Clone, Default)]
struct Sink(Arc<Mutex<Vec<u8>>>);

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Sink {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

/// A run whose configuration, keychain and secrets live in `dir`, on the control database `url`,
/// with the trial environment's token master and the cancel flag `cancel`.
fn run_in(dir: &Path, url: &str, cancel: &Arc<AtomicBool>) -> (Io, Sink, Sink) {
    let master = azlin_proto::master::MasterKey::new(0, [3; 32]);
    let (out, err) = (Sink::default(), Sink::default());
    let io = Io::new(out.clone(), err.clone())
        .with_cancel(cancel.clone())
        .with_var("AZLIN_CONFIG_DIR", dir.join("config"))
        .with_var("AZLIN_KEYCHAIN", "file")
        .with_var("AZLIN_KEYCHAIN_PASSPHRASE", "a passphrase of the test")
        .with_var("AZLIN_DEV_STATE", dir.join("dev"))
        .with_var("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())
        .with_var("AZLIN_TURSO_URL", url);
    (io, out, err)
}

/// X-DELTA-STRUCT-KIT-4 and -14, through `crate::run` with a whole production command: `azctl bucket
/// move d-x --to b2 --yes` over two stand-in blocks, the source holding 130 objects. The Stop comes
/// when the first object is read. The run
/// - ends with the stop's exit code, `CANCELLED`, as a run of a change does: it printed "error:
///   cancelled" and exited 1, and AzCtl read an exit of 1 as "the command ended by itself" and
///   wrote "the stop came too late" under a run that ended BECAUSE of the stop;
/// - was stopped at the next batch (no more than the batch in flight was copied), not at the end of
///   the pass;
/// - cleaned up after itself to the end: the partial copy on the destination is deleted (the
///   cleanup does not ask for the flag), its knob is gone and its lease is given back;
/// - under `--json` prints the error document (what it did before the stop, kind and message),
///   and the same exit code.
#[test]
fn x_delta_struct_kit_4_a_stopped_bucket_move_exits_with_the_stop_cleans_up_and_gives_its_lease_back(
) {
    use azlin_proto::units::{ByteSize, Days};
    azinit::util::install_crypto_provider();
    let dir = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let (url, on_b1, on_b2) = rt.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let db = Arc::new(crate::localdb::Standin::open(None, None).unwrap());
        tokio::spawn(crate::localdb::serve(listener, db));
        let (b1, on_b1) = stand_in().await;
        let (b2, on_b2) = stand_in().await;
        // the database: two blocks and the bucket on the first (signed rows: the token master)
        let never = Arc::new(AtomicBool::new(false));
        let (setup, _, _) = run_in(dir.path(), &format!("libsql://{addr}?tls=0"), &never);
        let (_run, _entered) = ctx::begin(setup);
        let ctl = Ctl::with_token(&format!("libsql://{addr}?tls=0"), None, "trial");
        ctl.apply_schema().await.unwrap();
        let first = ctl.block_create("b1", &b1, 2, 1, "local").await.unwrap();
        let second = ctl.block_create("b2", &b2, 2, 1, "local").await.unwrap();
        a_server(&ctl, &first, "n1", &b1).await;
        a_server(&ctl, &second, "n2", &b2).await;
        ctl.bucket_create("d-x", &first.0, ByteSize::gib(1), false, Days::new(14))
            .await
            .unwrap();
        (format!("libsql://{addr}?tls=0"), on_b1, on_b2)
    });
    let ctl = Ctl::with_token(&url, None, "trial");
    let rows = |sql: &'static str| {
        rt.block_on(async { ctl.client.query(sql, vec![]).await.unwrap().len() })
    };
    fill(&on_b1, "d-x", 130);

    for json in [false, true] {
        let what = if json { "--json" } else { "text" };
        let cancel = Arc::new(AtomicBool::new(false));
        stop_at(&on_b1, "GET /d-x/k", 1, &cancel);
        let (io, out, err) = run_in(dir.path(), &url, &cancel);
        let mut args: Vec<String> = ["ctl", "--env", "trial", "--yes"]
            .iter()
            .map(|a| a.to_string())
            .collect();
        if json {
            args.push("--json".to_string());
        }
        args.extend(["bucket", "move", "d-x", "--to", "b2"].map(String::from));
        let code = crate::run(args, io);
        assert_eq!(
            code,
            crate::CANCELLED,
            "{what}: a run that was stopped exits with the stop's code: stdout {:?} stderr {:?}",
            out.text(),
            err.text()
        );
        let said = format!("{}{}", out.text(), err.text());
        assert!(said.contains("nothing switched"), "{what}: {said}");
        assert!(said.contains("cancelled"), "{what}: {said}");
        if json {
            let doc: serde_json::Value =
                serde_json::from_str(out.text().trim()).unwrap_or_else(|e| {
                    panic!("{what}: one document on stdout ({e}): {:?}", out.text())
                });
            assert!(
                doc["error"]["message"]
                    .as_str()
                    .is_some_and(|m| m.contains("cancelled")),
                "{doc}"
            );
        }
        {
            let s = on_b2.lock().unwrap();
            assert_eq!(
                s.holds("d-x"),
                0,
                "{what}: the partial copy on the destination was deleted to its end"
            );
            assert!(
                s.asked("POST /d-x?delete") >= 1,
                "{what}: the cleanup ran: {:?}",
                s.log
            );
        }
        let s = on_b1.lock().unwrap();
        assert_eq!(s.holds("d-x"), 130, "{what}: the source is untouched");
        assert_eq!(s.asked("DELETE"), 0, "{what}: {:?}", s.log);
        drop(s);
        assert_eq!(
            rows("select 1 from leases where name = 'bucket-move:d-x'"),
            0,
            "{what}: the lease was given back"
        );
        assert_eq!(
            rows("select 1 from node_config where key = 'bucket_move:d-x'"),
            0,
            "{what}: the move's knob ended with the partial copy"
        );
        on_b2.lock().unwrap().log.clear();
        on_b1.lock().unwrap().log.clear();
        on_b1.lock().unwrap().matched = 0;
    }
}
