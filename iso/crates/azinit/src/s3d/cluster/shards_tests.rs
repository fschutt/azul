use super::*;
use crate::s3d::cluster::{bind, serve, tls, Door, Peer, Pins, RpcHandler};
use crate::s3d::store::faults::Faults;
use crate::s3d::store::shard::index::IndexConfig;
use crate::s3d::store::shard::reader::ReadConfig;
use crate::s3d::store::shard::{DiskSpec, ShardConfig, ShardStore};
use azlin_proto::shard::{frame, GetShard, HasShard, Held, ListPg, ShardKey};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

fn node_key() -> ed25519_dalek::SigningKey {
    ed25519_dalek::SigningKey::from_bytes(&[3; 32])
}

/// A map at epoch 5: every position may go to disk 1, only position 0 to disk 2.
#[derive(Default)]
struct TestMap {
    /// The newest epoch a request brought.
    newer: AtomicU64,
    /// No map yet.
    empty: bool,
}

impl MapView for TestMap {
    fn current(&self) -> Option<(u64, [u8; 32])> {
        (!self.empty).then_some((5, [5; 32]))
    }
    fn pg_of(&self, chunk: &[u8; 16]) -> u32 {
        u32::from(chunk[0])
    }
    fn may_hold(&self, disk: u32, _pg: u32, pos: u8) -> bool {
        disk == 1 || (disk == 2 && pos == 0)
    }
    fn saw_newer(&self, epoch: u64) {
        self.newer.fetch_max(epoch, Ordering::Relaxed);
    }
}

fn service(dir: &std::path::Path, map: Arc<TestMap>) -> ShardService {
    let cfg = ShardConfig {
        volume_bytes: 1 << 20,
        preallocate: true,
        queue_bytes: 8 << 20,
        queue_wait: Duration::from_secs(2),
        read: ReadConfig {
            threads: 1,
            queue: 16,
            direct: false,
            ..ReadConfig::default()
        },
        index: IndexConfig { cache_kib: 1024 },
        burnin: crate::s3d::store::shard::BurnInGate::Off,
    };
    let specs = (1..=2)
        .map(|id| DiskSpec {
            id,
            dir: dir.join(format!("azlin-data{id}")),
            index: None,
            tag: String::new(),
        })
        .collect();
    let store = ShardStore::open(specs, node_key(), Arc::new(Faults::default()), cfg).unwrap();
    ShardService {
        store: Arc::new(store),
        map,
    }
}

fn put_req(from: u64, disk: u32, chunk: u8, pos: u8, bytes: &[u8]) -> PutShard {
    PutShard {
        from,
        disk,
        key: ShardKey {
            pg: u32::from(chunk),
            chunk: [chunk; 16],
            pos,
        },
        bucket: 2,
        epoch: 5,
        k: 4,
        m: 2,
        blake3: *blake3::hash(bytes).as_bytes(),
        chunk_len: 4 * bytes.len() as u32,
        chunk_blake3: [1; 32],
    }
}

async fn call(
    svc: &ShardService,
    caller: Option<u64>,
    path: &str,
    body: Vec<u8>,
) -> Result<Bytes, (StatusCode, String)> {
    let refusals = Refusals::default();
    handle(svc, caller, &refusals, "POST", path, Bytes::from(body)).await
}

async fn put(svc: &ShardService, caller: Option<u64>, req: &PutShard, bytes: &[u8]) -> PutReply {
    let body = call(svc, caller, shard::PUT, frame(req, bytes))
        .await
        .unwrap();
    rpc::decode(&body).unwrap()
}

#[tokio::test]
async fn a_put_from_a_node_of_the_cluster_is_stored_and_answered_with_a_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let svc = service(dir.path(), Arc::default());
    let bytes = vec![7u8; 5000];
    let req = put_req(3, 1, 9, 2, &bytes);
    match put(&svc, Some(3), &req, &bytes).await {
        PutReply::Stored(r) => {
            assert_eq!((r.epoch, r.disk, r.pos, r.len), (5, 1, 2, 5000));
            assert_eq!(r.verify(&node_key().verifying_key()), Ok(()));
        }
        other => panic!("{other:?}"),
    }
    let again = put(&svc, Some(3), &req, &bytes).await;
    assert!(matches!(again, PutReply::Stored(_)), "a repeat: {again:?}");
    let other = vec![8u8; 5000];
    let conflict = put(&svc, Some(3), &put_req(3, 1, 9, 2, &other), &other).await;
    let held = *blake3::hash(&bytes).as_bytes();
    assert_eq!(conflict, PutReply::Conflict { blake3: held });
}

/// TESTREVIEW27 (shards_tests.rs:31): the test map takes every position on disk 1, so only the
/// RPC's own check stands between a put of a position outside the code (6, 255) or of another
/// code (2+1, 10+5) and the disk: each is refused as a bad request and nothing is stored; the
/// last position of the map's code is stored.
#[tokio::test]
async fn a_put_for_a_position_outside_the_code_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let svc = service(dir.path(), Arc::default());
    let bytes = vec![7u8; 100];
    let mut cases = Vec::new();
    for pos in [6u8, 255] {
        cases.push(put_req(3, 1, 9, pos, &bytes));
    }
    for (k, m, pos) in [(2u8, 1u8, 0u8), (10, 5, 12), (4, 3, 6)] {
        let mut r = put_req(3, 1, 10, pos, &bytes);
        r.k = k;
        r.m = m;
        cases.push(r);
    }
    for req in &cases {
        let r = call(&svc, Some(3), shard::PUT, frame(req, &bytes)).await;
        let (status, why) = r.expect_err("taken");
        assert_eq!(status, StatusCode::BAD_REQUEST, "{why}");
        assert!(why.contains("not the map's"), "{why}");
        let held = svc.store.has(None, &req.key).await.unwrap();
        assert!(held.is_none(), "stored: {:?}", req.key);
    }
    let last = put_req(3, 1, 11, 5, &bytes);
    assert!(matches!(
        put(&svc, Some(3), &last, &bytes).await,
        PutReply::Stored(_)
    ));
}

/// The TLS handshake proves which node calls; a request that names another node as its sender,
/// or comes over a connection that proves nothing, is refused.
#[tokio::test]
async fn a_shard_request_that_speaks_for_another_node_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let svc = service(dir.path(), Arc::default());
    let bytes = vec![7u8; 100];
    let req = put_req(4, 1, 9, 0, &bytes);
    let r = call(&svc, Some(3), shard::PUT, frame(&req, &bytes)).await;
    assert_eq!(
        r.unwrap_err().0,
        StatusCode::FORBIDDEN,
        "node 3 speaks for node 4"
    );
    let r = call(&svc, None, shard::PUT, frame(&req, &bytes)).await;
    assert_eq!(
        r.unwrap_err().0,
        StatusCode::FORBIDDEN,
        "a plain connection"
    );
    let get = GetShard {
        from: 4,
        disk: None,
        key: req.key,
        range: None,
    };
    let r = call(&svc, Some(3), shard::GET, rpc::encode(&get)).await;
    assert_eq!(r.unwrap_err().0, StatusCode::FORBIDDEN, "reads too");
    let has = svc.store.has(None, &req.key).await.unwrap();
    assert!(has.is_none(), "nothing was stored");
}

#[tokio::test]
async fn a_put_under_another_map_epoch_is_answered_with_what_the_server_knows() {
    let dir = tempfile::tempdir().unwrap();
    let map = Arc::new(TestMap::default());
    let svc = service(dir.path(), map.clone());
    let bytes = vec![7u8; 100];
    let mut old = put_req(3, 1, 9, 0, &bytes);
    old.epoch = 4;
    let stale = put(&svc, Some(3), &old, &bytes).await;
    assert_eq!(
        stale,
        PutReply::StaleMap {
            epoch: 5,
            hash: [5; 32]
        }
    );
    let mut new = put_req(3, 1, 9, 0, &bytes);
    new.epoch = 6;
    let ahead = put(&svc, Some(3), &new, &bytes).await;
    assert!(matches!(ahead, PutReply::Busy(_)), "{ahead:?}");
    assert_eq!(
        map.newer.load(Ordering::Relaxed),
        6,
        "the server fetches the newer map"
    );
    let none = service(
        &dir.path().join("other"),
        Arc::new(TestMap {
            empty: true,
            ..Default::default()
        }),
    );
    let r = put(&none, Some(3), &put_req(3, 1, 9, 0, &bytes), &bytes).await;
    assert!(matches!(r, PutReply::Busy(_)), "no map yet: {r:?}");
}

#[tokio::test]
async fn a_put_to_a_disk_that_is_no_candidate_or_with_a_wrong_pg_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let svc = service(dir.path(), Arc::default());
    let bytes = vec![7u8; 100];
    let r = put(&svc, Some(3), &put_req(3, 2, 9, 3, &bytes), &bytes).await;
    assert_eq!(r, PutReply::NotCandidate, "disk 2 takes position 0 only");
    let r = put(&svc, Some(3), &put_req(3, 9, 9, 0, &bytes), &bytes).await;
    assert_eq!(r, PutReply::NotCandidate, "not this server's disk");
    let r = put(&svc, Some(3), &put_req(3, 2, 9, 0, &bytes), &bytes).await;
    assert!(matches!(r, PutReply::Stored(_)), "{r:?}");
    let mut wrong = put_req(3, 1, 9, 1, &bytes);
    wrong.key.pg = 10;
    let r = call(&svc, Some(3), shard::PUT, frame(&wrong, &bytes)).await;
    assert_eq!(
        r.unwrap_err().0,
        StatusCode::BAD_REQUEST,
        "the PG is not the chunk's"
    );
    let mut lying = put_req(3, 1, 9, 1, &bytes);
    lying.blake3 = [0; 32];
    let r = call(&svc, Some(3), shard::PUT, frame(&lying, &bytes)).await;
    assert_eq!(
        r.unwrap_err().0,
        StatusCode::BAD_REQUEST,
        "bytes against their hash"
    );
}

#[tokio::test]
async fn get_has_list_and_digest_answer_from_the_server_s_disks() {
    let dir = tempfile::tempdir().unwrap();
    let svc = service(dir.path(), Arc::default());
    let bytes: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
    let req = put_req(3, 1, 9, 1, &bytes);
    assert!(matches!(
        put(&svc, Some(3), &req, &bytes).await,
        PutReply::Stored(_)
    ));
    let get = GetShard {
        from: 3,
        disk: None,
        key: req.key,
        range: None,
    };
    let body = call(&svc, Some(3), shard::GET, rpc::encode(&get))
        .await
        .unwrap();
    let (head, at) = shard::unframe(&body).unwrap();
    match rpc::decode::<GetReply>(head).unwrap() {
        GetReply::Found(info) => {
            assert_eq!((info.disk, info.len, info.k, info.m), (1, 200_000, 4, 2));
            assert_eq!(info.chunk_blake3, Some([1; 32]));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(&body[at..], &bytes[..]);
    let ranged = GetShard {
        range: Some((70_000, 50)),
        ..get.clone()
    };
    let body = call(&svc, Some(3), shard::GET, rpc::encode(&ranged))
        .await
        .unwrap();
    let (_, at) = shard::unframe(&body).unwrap();
    assert_eq!(&body[at..], &bytes[70_000..70_050]);
    let missing = GetShard {
        key: ShardKey { pos: 5, ..req.key },
        ..get.clone()
    };
    let body = call(&svc, Some(3), shard::GET, rpc::encode(&missing))
        .await
        .unwrap();
    let (head, at) = shard::unframe(&body).unwrap();
    assert_eq!(rpc::decode::<GetReply>(head).unwrap(), GetReply::Missing);
    assert_eq!(at, body.len());
    let has = HasShard {
        from: 3,
        disk: Some(1),
        key: req.key,
    };
    let body = call(&svc, Some(3), shard::HAS, rpc::encode(&has))
        .await
        .unwrap();
    let receipt: Option<Receipt> = rpc::decode(&body).unwrap();
    assert_eq!(receipt.map(|r| (r.disk, r.len)), Some((1, 200_000)));
    let list = ListPg {
        from: 3,
        disk: 1,
        pg: 9,
        after: None,
        limit: 10,
    };
    let body = call(&svc, Some(3), shard::LIST, rpc::encode(&list))
        .await
        .unwrap();
    let page: ListReply = rpc::decode(&body).unwrap();
    assert_eq!(page.entries.len(), 1);
    assert_eq!(page.entries[0].chunk, [9; 16]);
    let digest = DigestPg {
        from: 3,
        disk: 1,
        pg: 9,
    };
    let body = call(&svc, Some(3), shard::DIGEST, rpc::encode(&digest))
        .await
        .unwrap();
    let d: PgDigest = rpc::decode(&body).unwrap();
    assert_eq!(d.shards, 1);
}

#[tokio::test]
async fn a_garbled_shard_request_is_a_bad_request() {
    let dir = tempfile::tempdir().unwrap();
    let svc = service(dir.path(), Arc::default());
    let r = call(&svc, Some(3), shard::PUT, vec![0, 0, 0, 200, 1]).await;
    assert_eq!(
        r.unwrap_err().0,
        StatusCode::BAD_REQUEST,
        "a head past the body"
    );
    let r = call(&svc, Some(3), shard::PUT, frame(&"not a put", b"x")).await;
    assert_eq!(r.unwrap_err().0, StatusCode::BAD_REQUEST);
    let r = call(&svc, Some(3), shard::GET, vec![0xff; 3]).await;
    assert_eq!(r.unwrap_err().0, StatusCode::BAD_REQUEST);
    let r = call(&svc, Some(3), "/rpc/shard/nothing", vec![]).await;
    assert_eq!(r.unwrap_err().0, StatusCode::NOT_FOUND);
}

/// The whole way: a pinned node's client puts and gets a shard over the cluster's mutual TLS, and
/// the server knows the caller by its certificate's key.
#[tokio::test]
async fn a_shard_goes_to_another_server_and_back_over_the_cluster_s_mutual_tls() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let dir = tempfile::tempdir().unwrap();
    let seed = azlin_proto::keys::Seed::generate;
    let (server_seed, caller_seed) = (seed(), seed());
    let (server_id, caller_id) = (server_seed.identity(), caller_seed.identity());
    let listener = bind("127.0.0.1:0".parse().unwrap()).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let pins = Arc::new(Pins::default());
    pins.set_nodes(vec![
        (1, addr.to_string(), server_id.verifying_key().to_bytes()),
        (
            2,
            "127.0.0.1:1".into(),
            caller_id.verifying_key().to_bytes(),
        ),
    ]);
    let (cert, key) = tls::node_identity(&server_id, "n1").unwrap();
    let server_cfg = tls::server_config(cert, key, pins.clone()).unwrap();
    let handler: Arc<dyn RpcHandler> = Arc::new(TestNode {
        svc: service(dir.path(), Arc::default()),
        pins: pins.clone(),
        refusals: Refusals::default(),
    });
    let door = Door {
        tls: server_cfg,
        pins: pins.clone(),
    };
    tokio::spawn(serve(listener, Some(door), handler));
    let (cert, key) = tls::node_identity(&caller_id, "n2").unwrap();
    let client_cfg = tls::client_config(cert, key, pins.clone()).unwrap();
    let box_secret = caller_seed.box_key();
    let control = crate::s3d::control::Control::new(
        2,
        None,
        None,
        box_secret,
        Duration::from_secs(10),
        86_400,
    );
    let client = Client::new(Arc::new(control), Some(client_cfg)).unwrap();
    client
        .addr_override
        .write()
        .unwrap()
        .insert(1, addr.to_string());
    let bytes = vec![5u8; 30_000];
    let req = put_req(0, 1, 9, 0, &bytes);
    let reply = client.put_shard(1, req.clone(), &bytes).await.unwrap();
    let PutReply::Stored(receipt) = reply else {
        panic!("{reply:?}");
    };
    assert_eq!(receipt.verify(&node_key().verifying_key()), Ok(()));
    let get = GetShard {
        from: 0,
        disk: Some(1),
        key: req.key,
        range: None,
    };
    let (reply, got) = client.get_shard(1, get).await.unwrap();
    assert!(matches!(reply, GetReply::Found(_)), "{reply:?}");
    assert_eq!(&got[..], &bytes[..]);
    let has = HasShard {
        from: 0,
        disk: None,
        key: req.key,
    };
    assert!(client.has_shard(1, has).await.unwrap().is_some());
}

/// What the node's dispatch does for the shard paths: the caller is the node the pins name for
/// the handshake's key.
struct TestNode {
    svc: ShardService,
    pins: Arc<Pins>,
    refusals: Refusals,
}

impl RpcHandler for TestNode {
    fn handle(
        &self,
        peer: Peer,
        method: String,
        path: String,
        _headers: http::HeaderMap,
        body: Bytes,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = (StatusCode, Bytes)> + Send + '_>> {
        Box::pin(async move {
            let caller = match peer {
                Peer::Key(k) => self.pins.node_of(&k),
                Peer::Plain => None,
            };
            match handle(&self.svc, caller, &self.refusals, &method, &path, body).await {
                Ok(b) => (StatusCode::OK, b),
                Err((st, msg)) => (st, Bytes::from(msg)),
            }
        })
    }
}

#[tokio::test]
async fn a_server_answers_many_digests_and_peeks_for_its_disks_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let svc = service(dir.path(), Arc::default());
    let bytes = vec![7u8; 5000];
    let req = put_req(3, 1, 9, 2, &bytes);
    assert!(matches!(
        put(&svc, Some(3), &req, &bytes).await,
        PutReply::Stored(_)
    ));
    let many = DigestMany {
        from: 3,
        disk: 1,
        pgs: vec![9, 10],
    };
    let body = call(&svc, Some(3), shard::DIGESTS, rpc::encode(&many))
        .await
        .unwrap();
    let r: DigestsReply = rpc::decode(&body).unwrap();
    assert_eq!(r.digests.len(), 2);
    assert_eq!((r.digests[0].shards, r.digests[1].shards), (1, 0));
    let other = ShardKey {
        pg: 9,
        chunk: [9; 16],
        pos: 3,
    };
    let peek = Peek {
        from: 3,
        disk: 1,
        keys: vec![req.key, other],
    };
    let body = call(&svc, Some(3), shard::PEEK, rpc::encode(&peek))
        .await
        .unwrap();
    let r: PeekReply = rpc::decode(&body).unwrap();
    assert!(matches!(r.held[0], Held::Live { len: 5000, .. }), "{r:?}");
    assert_eq!(r.held[1], Held::Absent);
    let forged = call(&svc, Some(4), shard::PEEK, rpc::encode(&peek)).await;
    assert_eq!(forged.unwrap_err().0, StatusCode::FORBIDDEN);
    let too_many = DigestMany {
        from: 3,
        disk: 1,
        pgs: vec![0; shard::MAX_DIGESTS + 1],
    };
    let r = call(&svc, Some(3), shard::DIGESTS, rpc::encode(&too_many)).await;
    assert_eq!(r.unwrap_err().0, StatusCode::BAD_REQUEST);
    let none = DigestMany {
        from: 3,
        disk: 7,
        pgs: vec![1],
    };
    let r = call(&svc, Some(3), shard::DIGESTS, rpc::encode(&none)).await;
    assert_eq!(r.unwrap_err().0, StatusCode::NOT_FOUND, "no such disk");
}

/// TESTREVIEW27 (report 2): the sender's identity holds on every shard RPC, not only PUT, GET
/// and PEEK: each of the seven paths refuses a request that names node 4 from node 3, and one
/// over a connection that proves nobody, with 403.
#[tokio::test]
async fn every_shard_rpc_refuses_a_request_that_speaks_for_another_node() {
    use azlin_proto::shard::{DigestMany, DigestPg, Peek};
    let dir = tempfile::tempdir().unwrap();
    let svc = service(dir.path(), Arc::default());
    let bytes = vec![7u8; 100];
    let put = put_req(4, 1, 9, 0, &bytes);
    let key = put.key;
    let bodies: Vec<(&str, Vec<u8>)> = vec![
        (shard::PUT, frame(&put, &bytes)),
        (
            shard::GET,
            rpc::encode(&GetShard {
                from: 4,
                disk: None,
                key,
                range: None,
            }),
        ),
        (
            shard::HAS,
            rpc::encode(&HasShard {
                from: 4,
                disk: None,
                key,
            }),
        ),
        (
            shard::LIST,
            rpc::encode(&ListPg {
                from: 4,
                disk: 1,
                pg: key.pg,
                after: None,
                limit: 10,
            }),
        ),
        (
            shard::DIGEST,
            rpc::encode(&DigestPg {
                from: 4,
                disk: 1,
                pg: key.pg,
            }),
        ),
        (
            shard::DIGESTS,
            rpc::encode(&DigestMany {
                from: 4,
                disk: 1,
                pgs: vec![key.pg],
            }),
        ),
        (
            shard::PEEK,
            rpc::encode(&Peek {
                from: 4,
                disk: 1,
                keys: vec![key],
            }),
        ),
    ];
    for (path, body) in bodies {
        for caller in [Some(3), None] {
            let r = call(&svc, caller, path, body.clone()).await;
            assert!(
                matches!(r, Err((StatusCode::FORBIDDEN, _))),
                "{path} from {caller:?} speaking for n4: {:?}",
                r.map(|b| b.len())
            );
        }
    }
    assert!(
        svc.store.has(None, &key).await.unwrap().is_none(),
        "nothing stored"
    );
}
