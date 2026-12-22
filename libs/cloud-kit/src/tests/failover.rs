//! The four failover layers of an Azlin drive's requests (D35) and their retries:
//!
//! 1. the block endpoint;
//! 2. the hint of a node that cannot serve (`503` + `x-azlin-alt-endpoints`): the SAME request
//!    goes there at once;
//! 3. the node list of the last credential refresh, ready nodes first - the one that answered
//!    stays first for ten minutes;
//! 4. a node whose name does not resolve is reached at its addresses, its name still the one the
//!    request (and TLS) goes to.
//!
//! What is tried again, and how, is the class of the answer in `user_errors` (no table of its
//! own): busy is asked again after a backoff, a pause a node asks for is kept (a long one is the
//! caller's to wait out), a drive that moved is followed, an answer the user must act on (full,
//! signed out, a conflict) is not repeated. An Azlin drive reaches the nodes its last refresh
//! listed, also after a restart.

use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use azul_storage::{
    keyring::KeyringNamespace,
    config::keyring_key,
    keyring::{KeyringStore, MemoryKeyring},
    testing::TempDir,
    Credentials, Drive, DriveError, HttpCall, HttpReply, ListRequest, Method, S3Config, Transport,
};

use super::{bundle, empty_listing, fake_s3::FakeS3, header, json, Fake, Shared, S3, TOKEN};
use crate::{
    bucket::Bucket,
    drive::{AzlinDrive, TransportFactory},
    failover::{cached_nodes, read_nodes, Node, Retry, NODES_FILE_MAX, NODES_MAX, STICKY_SECS},
    shared::SharedKeyring,
    AzlinSession, DriveBundle,
};

const N1: &str = "http://127.0.0.1:19001";
const N2: &str = "http://127.0.0.1:19002";
const MOVED: &str = "http://127.0.0.1:19005";

/// The pauses a bucket took.
type Pauses = Arc<Mutex<Vec<Duration>>>;

fn factory(fake: &Arc<Fake>) -> TransportFactory {
    let fake = fake.clone();
    Arc::new(move || Box::new(Shared(fake.clone())) as Box<dyn Transport>)
}

fn config() -> S3Config {
    S3Config {
        endpoint: S3.to_string(),
        region: String::from("us-east-1"),
        bucket: String::from("d-1"),
        path_style: true,
    }
}

/// A bucket on `transports` whose pauses are recorded, not slept.
fn bucket_with(transports: TransportFactory, clock: Arc<AtomicU64>) -> (Bucket, Pauses) {
    let pauses: Pauses = Arc::new(Mutex::new(Vec::new()));
    let heard = pauses.clone();
    let bucket = Bucket::new(
        config(),
        Credentials::new("AKID1", "secret-of-AKID1"),
        transports,
    )
    .unwrap()
    .with_clock(move || clock.load(Ordering::SeqCst))
    .with_sleep(Arc::new(move |pause| heard.lock().unwrap().push(pause)));
    (bucket, pauses)
}

fn clock() -> Arc<AtomicU64> {
    Arc::new(AtomicU64::new(1_791_590_400))
}

fn reply(status: u16, headers: &[(&str, &str)], body: &str) -> HttpReply {
    HttpReply {
        status,
        headers: headers
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        body: body.as_bytes().to_vec(),
    }
}

fn hosts(fake: &Fake) -> Vec<String> {
    fake.calls()
        .iter()
        .map(|c| {
            let rest = c.url.split_once("://").map_or("", |(_, r)| r);
            let authority = rest.split('/').next().unwrap_or("");
            format!("http://{authority}")
        })
        .collect()
}

fn node(name: &str, url: &str, ready: bool) -> Node {
    Node {
        name: name.to_string(),
        url: url.to_string(),
        addresses: Vec::new(),
        ready,
        iroh_id: None,
        iroh_addrs: Vec::new(),
    }
}

#[test]
fn a_node_that_cannot_serve_hands_the_same_request_to_the_node_it_names() {
    let s3 = FakeS3::new();
    s3.write("a.txt", b"alpha".to_vec());
    let service = s3.clone();
    let fake = Fake::new(move |call, _| {
        if call.url.starts_with(S3) {
            return Ok(reply(
                503,
                &[
                    ("x-azlin-error", "unavailable"),
                    ("x-azlin-alt-endpoints", N2),
                    ("Retry-After", "0"),
                ],
                "<Error><Code>ServiceUnavailable</Code><Message>draining</Message></Error>",
            ));
        }
        Ok(service.answer(call))
    });
    let (bucket, pauses) = bucket_with(factory(&fake), clock());
    // the hint names a node of the drive's list, the last one to ask by the list's order
    let bucket = bucket.with_nodes(vec![node("n1", N1, true), node("n2", N2, false)]);
    assert_eq!(bucket.get("a.txt").unwrap().unwrap(), b"alpha");
    assert_eq!(
        hosts(&fake),
        vec![S3.to_string(), N2.to_string()],
        "the hint comes before the node list"
    );
    assert!(
        pauses.lock().unwrap().is_empty(),
        "Retry-After: 0 - at once"
    );
}

#[test]
fn without_a_hint_the_node_list_is_asked_ready_nodes_first() {
    let s3 = FakeS3::new();
    s3.write("a.txt", b"alpha".to_vec());
    let service = s3.clone();
    let fake = Fake::new(move |call, _| {
        if call.url.starts_with(S3) {
            return Err(String::from("connection refused"));
        }
        Ok(service.answer(call))
    });
    let (bucket, _) = bucket_with(factory(&fake), clock());
    let bucket = bucket.with_nodes(Node::list(&[
        serde_json::json!({"name": "n1", "url": N1, "ready": false}),
        serde_json::json!({"name": "n2", "url": N2, "ready": true, "ipv4": "127.0.0.1"}),
    ]));
    assert_eq!(bucket.get("a.txt").unwrap().unwrap(), b"alpha");
    assert_eq!(hosts(&fake), vec![S3.to_string(), N2.to_string()]);
}

#[test]
fn the_node_list_reads_the_token_servers_names_urls_and_addresses() {
    let nodes = Node::list(&[
        serde_json::json!({"name": "n1", "url": N1, "host": "127.0.0.1", "ipv4": "192.0.2.1",
                           "ipv6": "2001:db8::1", "ready": true}),
        serde_json::json!({"name": "n2", "public_url": N2, "ipv4": null, "ready": true}),
        serde_json::json!({"name": "no url"}),
    ]);
    assert_eq!(nodes.len(), 2, "{nodes:?}");
    assert_eq!(nodes[0].url, N1);
    assert_eq!(nodes[0].addresses, vec!["192.0.2.1", "2001:db8::1"]);
    assert_eq!(nodes[1].url, N2);
    assert!(nodes[1].addresses.is_empty());
}

/// Answers through the fake service, but a host that is no IP address resolves only once the
/// transport was told its addresses.
struct Resolving {
    s3: Arc<FakeS3>,
    told: Mutex<Vec<(String, Vec<String>)>>,
    calls: Mutex<Vec<HttpCall>>,
    /// Hosts that refuse the connection (once resolved).
    refused: Vec<&'static str>,
}

impl Transport for Resolving {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.calls.lock().unwrap().push(call.clone());
        let rest = call.url.split_once("://").map_or("", |(_, r)| r);
        let host = rest
            .split('/')
            .next()
            .unwrap_or("")
            .rsplit_once(':')
            .map_or(rest, |(h, _)| h)
            .to_string();
        let known = host.parse::<std::net::IpAddr>().is_ok()
            || self.told.lock().unwrap().iter().any(|(h, _)| *h == host);
        if !known {
            return Err(format!("DNS resolution failed for {}", call.url));
        }
        if self.refused.contains(&host.as_str()) {
            return Err(String::from("connection refused"));
        }
        Ok(self.s3.answer(call))
    }

    fn fallback_addresses(&self, host: &str, addresses: &[String]) -> bool {
        self.told
            .lock()
            .unwrap()
            .push((host.to_string(), addresses.to_vec()));
        true
    }
}

struct SharedResolving(Arc<Resolving>);

impl Transport for SharedResolving {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.0.send(call)
    }
    fn fallback_addresses(&self, host: &str, addresses: &[String]) -> bool {
        self.0.fallback_addresses(host, addresses)
    }
}

#[test]
fn a_node_whose_name_does_not_resolve_is_reached_at_its_address_under_its_name() {
    let s3 = FakeS3::new();
    s3.write("a.txt", b"alpha".to_vec());
    let resolving = Arc::new(Resolving {
        s3: s3.clone(),
        told: Mutex::new(Vec::new()),
        calls: Mutex::new(Vec::new()),
        refused: vec!["block.nodes.test"],
    });
    let shared = resolving.clone();
    let transports: TransportFactory =
        Arc::new(move || Box::new(SharedResolving(shared.clone())) as Box<dyn Transport>);
    let pauses: Pauses = Arc::new(Mutex::new(Vec::new()));
    let heard = pauses.clone();
    let bucket = Bucket::new(
        S3Config {
            endpoint: String::from("http://block.nodes.test:19000"),
            ..config()
        },
        Credentials::new("AKID1", "secret-of-AKID1"),
        transports,
    )
    .unwrap()
    .with_sleep(Arc::new(move |pause| heard.lock().unwrap().push(pause)))
    .with_nodes(vec![Node {
        addresses: vec![String::from("127.0.0.1")],
        ..node("n2", "http://n2.nodes.test:19002", true)
    }]);
    assert_eq!(bucket.get("a.txt").unwrap().unwrap(), b"alpha");
    assert!(
        resolving.told.lock().unwrap().contains(&(
            String::from("n2.nodes.test"),
            vec![String::from("127.0.0.1")]
        )),
        "the node's addresses were known before the request"
    );
    let last = resolving.calls.lock().unwrap().last().cloned().unwrap();
    assert!(
        last.url.starts_with("http://n2.nodes.test:19002/"),
        "the request still names the node (TLS verifies that name): {}",
        last.url
    );
}

#[test]
fn the_node_that_answered_stays_first_for_ten_minutes() {
    let s3 = FakeS3::new();
    s3.write("a.txt", b"alpha".to_vec());
    let service = s3.clone();
    let block_down = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let down = block_down.clone();
    let fake = Fake::new(move |call, _| {
        if call.url.starts_with(S3) && down.load(Ordering::SeqCst) {
            return Err(String::from("connection refused"));
        }
        Ok(service.answer(call))
    });
    let now = clock();
    let (bucket, _) = bucket_with(factory(&fake), now.clone());
    let bucket = bucket.with_nodes(vec![node("n2", N2, true)]);
    bucket.get("a.txt").unwrap();
    block_down.store(false, Ordering::SeqCst);
    bucket.get("a.txt").unwrap();
    assert_eq!(
        hosts(&fake),
        vec![S3.to_string(), N2.to_string(), N2.to_string()],
        "the second request goes to the node that answered"
    );
    now.fetch_add(STICKY_SECS + 1, Ordering::SeqCst);
    bucket.get("a.txt").unwrap();
    assert_eq!(
        hosts(&fake).last().unwrap(),
        S3,
        "ten minutes on: the block endpoint"
    );
}

#[test]
fn a_busy_service_is_asked_again_after_a_growing_backoff() {
    let s3 = FakeS3::new();
    s3.write("a.txt", b"alpha".to_vec());
    let service = s3.clone();
    let fake = Fake::new(move |call, n| {
        if n < 2 {
            return Ok(reply(
                503,
                &[],
                "<Error><Code>SlowDown</Code><Message>later</Message></Error>",
            ));
        }
        Ok(service.answer(call))
    });
    let (bucket, pauses) = bucket_with(factory(&fake), clock());
    assert_eq!(bucket.get("a.txt").unwrap().unwrap(), b"alpha");
    assert_eq!(fake.calls().len(), 3);
    let pauses = pauses.lock().unwrap().clone();
    assert_eq!(pauses.len(), 2, "{pauses:?}");
    assert!(pauses[1] > pauses[0], "the backoff grows: {pauses:?}");
}

#[test]
fn a_node_busy_everywhere_is_asked_again_after_a_backoff_not_at_once() {
    // A node past its download bound says so after making the GET wait, with Retry-After: 0 -
    // another node at once. When every node of the drive said it, the next round waits.
    let s3 = FakeS3::new();
    s3.write("a.txt", b"alpha".to_vec());
    let service = s3.clone();
    let fake = Fake::new(move |call, n| {
        if n < 2 {
            return Ok(reply(
                503,
                &[("x-azlin-error", "unavailable"), ("Retry-After", "0")],
                "<Error><Code>SlowDown</Code><Message>too many downloads at once on this \
                 node</Message></Error>",
            ));
        }
        Ok(service.answer(call))
    });
    let (bucket, pauses) = bucket_with(factory(&fake), clock());
    assert_eq!(bucket.get("a.txt").unwrap().unwrap(), b"alpha");
    assert_eq!(fake.calls().len(), 3);
    let pauses = pauses.lock().unwrap().clone();
    assert_eq!(pauses.len(), 2, "{pauses:?}");
    assert!(
        pauses.iter().all(|pause| !pause.is_zero()),
        "Retry-After: 0 names another node, not the same one at once: {pauses:?}"
    );
    assert!(pauses[1] > pauses[0], "the backoff grows: {pauses:?}");
}

#[test]
fn a_busy_node_hands_the_read_to_another_node_of_the_placement() {
    // Past its download bound a node says so (Retry-After: 0, another node at once); one whose
    // request failed inside answers 500 InternalError: the read goes on at the next node of the
    // drive, without a pause.
    let s3 = FakeS3::new();
    s3.write("a.txt", b"alpha".to_vec());
    let service = s3.clone();
    let fake = Fake::new(move |call, _| {
        if call.url.starts_with(S3) {
            return Ok(reply(
                503,
                &[("x-azlin-error", "unavailable"), ("Retry-After", "0")],
                "<Error><Code>SlowDown</Code><Message>too many downloads at once on this \
                 node</Message></Error>",
            ));
        }
        if call.url.starts_with(N1) {
            return Ok(reply(
                500,
                &[],
                "<Error><Code>InternalError</Code><Message>the request failed inside the node; \
                 send it again</Message></Error>",
            ));
        }
        Ok(service.answer(call))
    });
    let (bucket, pauses) = bucket_with(factory(&fake), clock());
    let bucket = bucket.with_nodes(vec![node("n1", N1, true), node("n2", N2, true)]);
    assert_eq!(bucket.get("a.txt").unwrap().unwrap(), b"alpha");
    assert_eq!(
        hosts(&fake),
        vec![S3.to_string(), N1.to_string(), N2.to_string()],
        "the next node of the drive, each once"
    );
    assert!(pauses.lock().unwrap().is_empty(), "another node at once");
}

#[test]
fn a_download_cut_off_after_a_minute_resumes_where_it_stopped() {
    // A node cuts off a GET whose reader took nothing for a minute (the app was suspended): the
    // ranges already written stay, and the next download asks only for the rest, by Range -
    // never from the first byte again.
    let tmp = TempDir::new("azcloud-failover-resume");
    let s3 = FakeS3::new();
    let bytes: Vec<u8> = (0..10 * 1024).map(|i| (i % 251) as u8).collect();
    s3.write("film.bin", bytes.clone());
    let service = s3.clone();
    let cut = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let cutting = cut.clone();
    let ranges = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen = ranges.clone();
    let fake = Fake::new(move |call, _| {
        let range = header(call, "range").map(str::to_string);
        if let Some(range) = &range {
            seen.lock().unwrap().push(range.clone());
        }
        if cutting.load(Ordering::SeqCst)
            && range.as_deref().is_some_and(|r| r.starts_with("bytes=4096-"))
        {
            return Err(String::from("the node cut off a body nobody read for a minute"));
        }
        Ok(service.answer(call))
    });
    let (mut bucket, _) = bucket_with(factory(&fake), clock());
    bucket.set_part_size(1024);
    bucket.set_parallel(1);
    let dest = tmp.path().join("film.bin");
    assert!(bucket.download_to("film.bin", &dest, &mut |_| {}).is_err(), "cut off");
    cut.store(false, Ordering::SeqCst);
    let before = ranges.lock().unwrap().len();
    bucket.download_to("film.bin", &dest, &mut |_| {}).unwrap();
    assert_eq!(std::fs::read(&dest).unwrap(), bytes);
    let asked: Vec<String> = ranges.lock().unwrap()[before..].to_vec();
    assert!(
        !asked.iter().any(|r| r.starts_with("bytes=0-")),
        "never from the first byte again: {asked:?}"
    );
    assert!(
        asked.iter().any(|r| r.starts_with("bytes=4096-")),
        "the range that was cut off, asked for again: {asked:?}"
    );
}

#[test]
fn the_pause_a_node_asks_for_is_kept_and_a_long_one_is_the_callers_to_wait_out() {
    let s3 = FakeS3::new();
    s3.write("a.txt", b"alpha".to_vec());
    let service = s3.clone();
    let fake = Fake::new(move |call, n| {
        if n == 0 {
            return Ok(reply(
                503,
                &[("x-azlin-error", "maintenance"), ("Retry-After", "2")],
                "",
            ));
        }
        Ok(service.answer(call))
    });
    let (bucket, pauses) = bucket_with(factory(&fake), clock());
    bucket.get("a.txt").unwrap();
    assert_eq!(*pauses.lock().unwrap(), vec![Duration::from_secs(2)]);

    let long = Fake::new(|_, _| {
        Ok(reply(
            503,
            &[("x-azlin-error", "maintenance"), ("Retry-After", "3600")],
            "",
        ))
    });
    let (bucket, pauses) = bucket_with(factory(&long), clock());
    match bucket.get("a.txt") {
        Err(crate::CloudError::Drive(DriveError::Service(e))) => {
            assert_eq!(e.azlin_error, Some(azul_storage::AzlinError::Maintenance));
            assert_eq!(e.retry_after, Some(3600));
        }
        other => panic!("not the node's answer: {other:?}"),
    }
    assert_eq!(long.calls().len(), 1, "not asked again within the call");
    assert!(pauses.lock().unwrap().is_empty());
}

#[test]
fn an_answer_the_user_must_act_on_is_not_asked_again() {
    for (status, code) in [
        (403, Some("quota_exceeded")),
        (403, Some("credentials_revoked")),
        (412, None),
        (404, None),
    ] {
        let fake = Fake::new(move |_, _| {
            let headers: Vec<(&str, &str)> =
                code.map(|c| ("x-azlin-error", c)).into_iter().collect();
            Ok(reply(
                status,
                &headers,
                "<Error><Code>Refused</Code><Message>no</Message></Error>",
            ))
        });
        let (bucket, pauses) = bucket_with(factory(&fake), clock());
        let bucket = bucket.with_nodes(vec![node("n2", N2, true)]);
        let _ = bucket.put_if("a.txt", b"x", None);
        assert_eq!(
            fake.calls().len(),
            1,
            "{status} {code:?}: {:?}",
            hosts(&fake)
        );
        assert!(pauses.lock().unwrap().is_empty());
    }
}

#[test]
fn an_expired_session_is_not_asked_again_at_another_node_or_after_a_pause() {
    // Every node refuses credentials that ran out: the drive refreshes them and sends the call
    // again (drive.rs), so the failover hands the refusal up at once.
    let fake = Fake::new(|_, _| {
        Ok(reply(
            403,
            &[("x-azlin-error", "session_expired")],
            "<Error><Code>ExpiredToken</Code><Message>expired</Message></Error>",
        ))
    });
    let (bucket, pauses) = bucket_with(factory(&fake), clock());
    let bucket = bucket.with_nodes(vec![node("n2", N2, true)]);
    let _ = bucket.put_if("a.txt", b"x", None);
    assert_eq!(fake.calls().len(), 1, "{:?}", hosts(&fake));
    assert!(pauses.lock().unwrap().is_empty());
}

#[test]
fn a_drive_that_moved_is_followed_to_the_endpoint_the_answer_names_when_its_node_list_does() {
    let s3 = FakeS3::new();
    s3.write("a.txt", b"alpha".to_vec());
    let service = s3.clone();
    let fake = Fake::new(move |call, _| {
        if call.url.starts_with(S3) {
            return Ok(reply(
                301,
                &[("x-azlin-error", "wrong_block")],
                &format!(
                    "<Error><Code>PermanentRedirect</Code><Message>moved</Message>\
                     <Endpoint>{MOVED}</Endpoint></Error>"
                ),
            ));
        }
        Ok(service.answer(call))
    });
    let (bucket, _) = bucket_with(factory(&fake), clock());
    let bucket = bucket.with_nodes(vec![node("n1", N1, true), node("n5", MOVED, false)]);
    assert_eq!(bucket.get("a.txt").unwrap().unwrap(), b"alpha");
    assert_eq!(hosts(&fake), vec![S3.to_string(), MOVED.to_string()]);
}

#[test]
fn each_part_of_a_big_upload_fails_over_on_its_own() {
    let s3 = FakeS3::new();
    let service = s3.clone();
    let fake = Fake::new(move |call, _| {
        if call.url.starts_with(S3) && call.url.contains("partNumber=2&") {
            return Err(String::from("connection reset"));
        }
        Ok(service.answer(call))
    });
    let (mut bucket, _) = bucket_with(factory(&fake), clock());
    bucket.set_part_size(4);
    let bucket = bucket.with_nodes(vec![node("n2", N2, true)]);
    let data: Vec<u8> = (0..23u8).collect();
    bucket.put("big.bin", &data).unwrap();
    assert_eq!(s3.read("big.bin").unwrap(), data, "the upload is whole");
    let calls = fake.calls();
    assert!(
        calls
            .iter()
            .any(|c| c.url.starts_with(N2) && c.url.contains("partNumber=2&")),
        "the part the block endpoint dropped went to the node: {:?}",
        hosts(&fake)
    );
    assert!(
        calls
            .iter()
            .any(|c| c.url.starts_with(S3) && c.url.contains("partNumber=2&")),
        "it was the block endpoint that dropped it: {:?}",
        hosts(&fake)
    );
}

/// The token server answers a refresh with a bundle whose node list names `N2`; the block
/// endpoint gives no answer, the node answers a listing.
fn cloud_with_nodes() -> Arc<Fake> {
    Fake::new(move |call, _| {
        if call.url.starts_with(TOKEN) {
            return Ok(match header(call, "authorization") {
                Some("Bearer dt_f.0.aaa") => json(
                    200,
                    &bundle("AKID2", "2026-10-09T09:15:00Z", "dt_f.1.bbb").replace(
                        r#""nodes": []"#,
                        &format!(r#""nodes": [{{"name": "n2", "url": "{N2}", "ready": true}}]"#),
                    ),
                ),
                _ => json(401, r#"{"error": "token_reuse", "message": "reused"}"#),
            });
        }
        if call.url.starts_with(S3) {
            return Err(String::from("connection refused"));
        }
        Ok(empty_listing())
    })
}

fn azlin_drive(
    fake: &Arc<Fake>,
    dir: &TempDir,
    now: u64,
    nodes_file: &std::path::Path,
) -> AzlinDrive {
    azlin_drive_choice(true, fake, dir, now, nodes_file)
}

/// The drive as a build that takes the kept node list in full (`honour`: a test build) or as
/// hints (a shipped one) starts it.
fn azlin_drive_choice(
    honour: bool,
    fake: &Arc<Fake>,
    dir: &TempDir,
    now: u64,
    nodes_file: &std::path::Path,
) -> AzlinDrive {
    let first = DriveBundle::parse(&bundle("AKID1", "2026-10-08T21:15:00Z", "dt_f.0.aaa")).unwrap();
    let keyring = Arc::new(MemoryKeyring::new());
    keyring
        .set(&keyring_key("d_1"), &first.session().to_keyring_secret())
        .unwrap();
    let shared =
        SharedKeyring::with_lock_root(keyring, KeyringNamespace::azlin_shared(), dir.path());
    AzlinDrive::new(
        &first.entry_named("Cloud", TOKEN),
        first.session(),
        TOKEN,
        shared,
        factory(fake),
        Box::new(|_: &AzlinSession, _: Result<(), String>| {}),
    )
    .unwrap()
    .with_clock(move || now)
    .with_nodes_file_for(honour, nodes_file)
}

#[test]
fn an_azlin_drive_reaches_the_nodes_its_last_refresh_listed_also_after_a_restart() {
    let dir = TempDir::new("azcloud-failover");
    let nodes_file = dir.path().join("nodes").join("d_1.json");
    let fake = cloud_with_nodes();
    // 2026-10-08T21:05:00Z: the first credentials run out - the refresh lists the nodes.
    let drive = azlin_drive(&fake, &dir, 1_791_493_500, &nodes_file);
    drive.failover().set_retry(Retry::once());
    drive.list(&ListRequest::folder("")).unwrap();
    assert_eq!(drive.nodes(), vec![node("n2", N2, true)]);
    assert!(
        fake.calls().iter().any(|c| c.url.starts_with(N2)),
        "the listing went to the node"
    );
    assert!(
        nodes_file.is_file(),
        "the node list is kept for the next start"
    );

    // The app starts again, with credentials that need no refresh: the kept list is used.
    let again = Fake::new(|call, _| {
        if call.url.starts_with(S3) {
            return Err(String::from("connection refused"));
        }
        Ok(empty_listing())
    });
    let drive = azlin_drive(&again, &dir, 1_791_450_900, &nodes_file);
    drive.failover().set_retry(Retry::once());
    drive.list(&ListRequest::folder("")).unwrap();
    assert_eq!(hosts(&again), vec![S3.to_string(), N2.to_string()]);
}

/// A node of the list at `addresses`.
fn node_at(name: &str, url: &str, addresses: &[&str], ready: bool) -> Node {
    Node {
        addresses: addresses.iter().map(|a| a.to_string()).collect(),
        ..node(name, url, ready)
    }
}

#[test]
fn with_dns_down_from_the_start_the_block_endpoint_answers_at_the_nodes_addresses() {
    let s3 = FakeS3::new();
    s3.write("a.txt", b"alpha".to_vec());
    let resolving = Arc::new(Resolving {
        s3: s3.clone(),
        told: Mutex::new(Vec::new()),
        calls: Mutex::new(Vec::new()),
        refused: Vec::new(),
    });
    let shared = resolving.clone();
    let transports: TransportFactory =
        Arc::new(move || Box::new(SharedResolving(shared.clone())) as Box<dyn Transport>);
    let bucket = Bucket::new(
        S3Config {
            endpoint: String::from("http://block.nodes.test:19000"),
            ..config()
        },
        Credentials::new("AKID1", "secret-of-AKID1"),
        transports,
    )
    .unwrap()
    .with_sleep(Arc::new(|_| {}))
    .with_nodes(vec![
        node_at("n2", "http://n2.nodes.test:19002", &["127.0.0.2"], false),
        node_at(
            "n1",
            "http://n1.nodes.test:19001",
            &["127.0.0.1", "::1"],
            true,
        ),
    ]);
    assert_eq!(bucket.get("a.txt").unwrap().unwrap(), b"alpha");
    let calls = resolving.calls.lock().unwrap().clone();
    assert_eq!(
        calls.len(),
        1,
        "the addresses were known before the first request: no request failed on a name"
    );
    assert!(
        calls[0].url.starts_with("http://block.nodes.test:19000/"),
        "still the block endpoint, under its name (its certificate covers it): {}",
        calls[0].url
    );
    let told = resolving.told.lock().unwrap().clone();
    let of = |host: &str| -> Vec<String> {
        told.iter()
            .find(|(h, _)| h == host)
            .map(|(_, a)| a.clone())
            .unwrap_or_default()
    };
    assert_eq!(
        of("block.nodes.test"),
        vec!["127.0.0.1", "::1", "127.0.0.2"],
        "the block host: every node's addresses, the ready nodes' first"
    );
    assert_eq!(of("n1.nodes.test"), vec!["127.0.0.1", "::1"]);
    assert_eq!(of("n2.nodes.test"), vec!["127.0.0.2"]);
}

#[test]
fn the_node_list_reads_each_nodes_iroh_id_and_iroh_sockets() {
    let nodes = Node::list(&[
        serde_json::json!({"name": "n1", "url": N1, "ready": true, "iroh_id": "aa",
                           "iroh_addrs": ["192.0.2.1:7001", "[2001:db8::1]:7001"]}),
        serde_json::json!({"name": "n2", "url": N2, "ready": true, "sign_pubkey": "bb"}),
        serde_json::json!({"name": "n3", "ready": true, "iroh_id": "cc",
                           "iroh_addrs": ["192.0.2.3:7001"]}),
        serde_json::json!({"name": "n4", "ready": true}),
    ]);
    assert_eq!(
        nodes.len(),
        3,
        "a node without a URL is kept when it can be dialed: {nodes:?}"
    );
    assert_eq!(nodes[0].iroh_id.as_deref(), Some("aa"));
    assert_eq!(
        nodes[0].iroh_addrs,
        vec!["192.0.2.1:7001", "[2001:db8::1]:7001"]
    );
    assert_eq!(
        nodes[1].iroh_id.as_deref(),
        Some("bb"),
        "sign_pubkey is the iroh id"
    );
    assert!(nodes[1].iroh_addrs.is_empty());
    assert_eq!(nodes[2].name, "n3");
    assert!(nodes[2].url.is_empty());
    let kept: Vec<Node> = serde_json::from_str(&serde_json::to_string(&nodes).unwrap()).unwrap();
    assert_eq!(kept, nodes, "the nodes file keeps them");
    let older: Vec<Node> =
        serde_json::from_str(r#"[{"name": "n1", "url": "http://n1", "ready": true}]"#).unwrap();
    assert_eq!(older[0].iroh_id, None, "a nodes file of before reads");
}

/// A 503 of the block endpoint whose hint names `named`.
fn draining_naming(named: &'static str) -> Arc<Fake> {
    let s3 = FakeS3::new();
    s3.write("a.txt", b"alpha".to_vec());
    Fake::new(move |call, _| {
        if call.url.starts_with(S3) || call.url.starts_with("https://b1.nodes.test") {
            return Ok(reply(
                503,
                &[
                    ("x-azlin-error", "unavailable"),
                    ("x-azlin-alt-endpoints", named),
                    ("Retry-After", "0"),
                ],
                "<Error><Code>ServiceUnavailable</Code><Message>draining</Message></Error>",
            ));
        }
        Ok(s3.answer(call))
    })
}

#[test]
fn a_hint_naming_an_endpoint_outside_the_node_list_is_not_followed_and_asks_for_a_refresh() {
    // One node (or the iroh-reached one) must not move a drive's traffic, its bodies and its
    // session token to a host of its choice: only the token server's list is followed.
    let fake = draining_naming("http://evil.example:19009");
    let (bucket, _) = bucket_with(factory(&fake), clock());
    let bucket = bucket
        .with_nodes(vec![node("n2", N2, true)])
        .with_retry(Retry::once());
    let _ = bucket.get("a.txt");
    assert!(
        !hosts(&fake).iter().any(|h| h.contains("evil.example")),
        "{:?}",
        hosts(&fake)
    );
    assert_eq!(hosts(&fake), vec![S3.to_string(), N2.to_string()]);
    assert!(
        bucket.failover().take_view_refresh(),
        "a node the list does not know: the drive asks the token server for its list again"
    );
    assert!(!bucket.failover().take_view_refresh(), "asked once");
    assert!(
        !bucket.failover().alternatives().iter().any(|a| a.contains("evil")),
        "nothing of it is remembered"
    );
}

#[test]
fn a_hint_to_plain_http_is_not_followed_for_an_https_block_even_when_listed() {
    let fake = draining_naming("http://n2.nodes.test:19002");
    let pauses: Pauses = Arc::new(Mutex::new(Vec::new()));
    let heard = pauses.clone();
    let bucket = Bucket::new(
        S3Config {
            endpoint: String::from("https://b1.nodes.test"),
            ..config()
        },
        Credentials::new("AKID1", "secret-of-AKID1"),
        factory(&fake),
    )
    .unwrap()
    .with_sleep(Arc::new(move |pause| heard.lock().unwrap().push(pause)))
    .with_retry(Retry::once())
    .with_nodes(vec![node("n2", "http://n2.nodes.test:19002", true)]);
    let _ = bucket.get("a.txt");
    let calls = fake.calls();
    assert!(
        calls.iter().all(|c| c.url.starts_with("https://")),
        "no request of an https drive goes out as plain http: {:?}",
        calls.iter().map(|c| c.url.clone()).collect::<Vec<_>>()
    );
    assert!(!calls.is_empty());
}

#[test]
fn a_drive_moved_to_an_endpoint_nobody_listed_is_not_followed_and_asks_for_a_refresh() {
    let fake = Fake::new(move |call, _| {
        if call.url.starts_with(S3) {
            return Ok(reply(
                301,
                &[("x-azlin-error", "wrong_block")],
                &format!(
                    "<Error><Code>PermanentRedirect</Code><Message>moved</Message>\
                     <Endpoint>{MOVED}</Endpoint></Error>"
                ),
            ));
        }
        Ok(empty_listing())
    });
    let (bucket, _) = bucket_with(factory(&fake), clock());
    let bucket = bucket.with_retry(Retry::once());
    assert!(bucket.get("a.txt").is_err(), "the move is the refresh's to confirm");
    assert_eq!(hosts(&fake), vec![S3.to_string()]);
    assert!(bucket.failover().take_view_refresh());
}

#[test]
fn every_request_names_the_map_epoch_of_the_last_refresh() {
    let s3 = FakeS3::new();
    s3.write("a.txt", b"alpha".to_vec());
    let service = s3.clone();
    let fake = Fake::new(move |call, _| Ok(service.answer(call)));
    let (bucket, _) = bucket_with(factory(&fake), clock());
    bucket.get("a.txt").unwrap();
    assert_eq!(
        header(&fake.calls()[0], "x-azlin-map"),
        None,
        "no map known yet: no header (a node serves such a request)"
    );
    bucket.failover().set_map_epoch(Some(7));
    bucket.get("a.txt").unwrap();
    assert_eq!(header(&fake.calls()[1], "x-azlin-map"), Some("7"));
}

/// A node at map epoch 8: a request naming an older epoch is answered 409 `map_stale` with the
/// node's epoch and hash, one naming 8 is served.
fn node_at_epoch_8() -> Arc<Fake> {
    let s3 = FakeS3::new();
    s3.write("a.txt", b"alpha".to_vec());
    Fake::new(move |call, _| match header(call, "x-azlin-map") {
        Some(epoch) if epoch != "8" => Ok(reply(
            409,
            &[("x-azlin-error", "map_stale"), ("x-azlin-map", "8 9f86d081884c7d65")],
            "<Error><Code>AzlinMapStale</Code><Message>the map is at epoch 8</Message></Error>",
        )),
        _ => Ok(s3.answer(call)),
    })
}

#[test]
fn a_node_with_a_newer_map_gets_the_same_request_again_with_its_epoch() {
    let fake = node_at_epoch_8();
    let (bucket, _) = bucket_with(factory(&fake), clock());
    bucket.failover().set_map_epoch(Some(7));
    assert_eq!(bucket.get("a.txt").unwrap().unwrap(), b"alpha");
    let calls = fake.calls();
    assert_eq!(calls.len(), 2, "{:?}", hosts(&fake));
    assert_eq!(header(&calls[0], "x-azlin-map"), Some("7"));
    assert_eq!(header(&calls[1], "x-azlin-map"), Some("8"));
    assert_eq!(hosts(&fake), vec![S3.to_string(), S3.to_string()], "the same node");
    assert_eq!(bucket.failover().map_epoch(), Some(8));
    assert!(
        bucket.failover().take_view_refresh(),
        "the map moved on: the drive takes the token server's view of it"
    );
    bucket.get("a.txt").unwrap();
    assert_eq!(fake.calls().len(), 3, "the next request names 8 at once");
}

#[test]
fn a_map_stale_answer_that_names_no_newer_epoch_is_handed_up() {
    let fake = Fake::new(|_, _| {
        Ok(reply(
            409,
            &[("x-azlin-error", "map_stale"), ("x-azlin-map", "7 00")],
            "<Error><Code>AzlinMapStale</Code><Message>stale</Message></Error>",
        ))
    });
    let (bucket, _) = bucket_with(factory(&fake), clock());
    let bucket = bucket.with_retry(Retry::once());
    bucket.failover().set_map_epoch(Some(7));
    assert!(bucket.get("a.txt").is_err());
    assert_eq!(fake.calls().len(), 1, "never the same request in a loop");
    assert_eq!(bucket.failover().map_epoch(), Some(7));
}

/// md5("a"): one part of an upload, as the node names it.
const PART_A: &str = "0cc175b9c0f1b6a831c399e269772661";

/// The ETag of a completed upload of the one part [`PART_A`]: the MD5 of its MD5, `-1`.
fn completed_a() -> String {
    azul_storage::s3::multipart_etag(&[(1, format!("\"{PART_A}\""))]).expect("an MD5 part")
}

#[test]
fn a_completion_whose_answer_was_lost_is_checked_by_its_etag_not_sent_again() {
    let done = completed_a();
    let etag = format!("\"{done}\"");
    let fake = Fake::new(move |call, _| match call.method {
        // the node completed the upload, the answer never arrived
        Method::Post => Err(String::from("connection reset")),
        Method::Head => Ok(reply(200, &[("etag", etag.as_str())], "")),
        _ => Ok(reply(500, &[], "")),
    });
    let (bucket, _) = bucket_with(factory(&fake), clock());
    let bucket = bucket.with_nodes(vec![node("n2", N2, true)]);
    let parts = [(1, format!("\"{PART_A}\""))];
    let completed = bucket.drive().complete_multipart("big.bin", "up-1", &parts, None);
    assert_eq!(completed.unwrap(), Some(done));
    let posts = fake.calls().iter().filter(|c| c.method == Method::Post).count();
    assert_eq!(posts, 1, "the completion was not sent blind a second time");
}

#[test]
fn a_completion_without_an_answer_that_did_not_happen_is_sent_again() {
    let done = completed_a();
    let etag = format!("\"{done}\"");
    let fake = Fake::new(move |call, n| match call.method {
        Method::Post if n == 0 => Err(String::from("connection reset")),
        Method::Post => Ok(reply(200, &[("etag", etag.as_str())], "")),
        Method::Head => Ok(reply(
            404,
            &[],
            "<Error><Code>NoSuchKey</Code><Message>no</Message></Error>",
        )),
        _ => Ok(reply(500, &[], "")),
    });
    let (bucket, _) = bucket_with(factory(&fake), clock());
    let bucket = bucket.with_nodes(vec![node("n2", N2, true)]);
    let parts = [(1, format!("\"{PART_A}\""))];
    let completed = bucket.drive().complete_multipart("big.bin", "up-1", &parts, None);
    assert_eq!(completed.unwrap(), Some(done));
    let posts = fake.calls().iter().filter(|c| c.method == Method::Post).count();
    assert_eq!(posts, 2, "the object is not there: the completion goes to the next node");
}

// ==== The node list kept on disk is a hint (X-DELTA-AZDRIVE-KEYS-38) ====

/// A node as a hostile file writes it: its own host, its own iroh key and socket.
fn hostile_node() -> Node {
    Node {
        name: String::from("n9"),
        url: String::from("https://evil.example"),
        addresses: vec![String::from("203.0.113.9"), String::from("evil.example")],
        ready: true,
        iroh_id: Some("ab".repeat(32)),
        iroh_addrs: vec![String::from("203.0.113.9:41000")],
    }
}

/// The file is one any process of the user can write: a list of any size is not read, a list of
/// any length is cut, a node of no size a node has is left out, and a file that is no list is
/// none.
#[test]
fn a_node_list_file_is_read_within_bounds() {
    let dir = TempDir::new("azcloud-nodes-bounds");
    let path = dir.path().join("nodes.json");
    let write = |value: &serde_json::Value| {
        std::fs::write(&path, serde_json::to_vec(value).unwrap()).unwrap()
    };

    // A normal list is read.
    write(&serde_json::json!([{"name": "n2", "url": N2, "ready": true}]));
    assert_eq!(read_nodes(&path), vec![node("n2", N2, true)]);

    // Longer than the bound: the first NODES_MAX.
    let many: Vec<serde_json::Value> = (0..NODES_MAX + 50)
        .map(|i| serde_json::json!({"name": format!("n{i}"), "url": N2, "ready": true}))
        .collect();
    write(&serde_json::Value::Array(many));
    assert_eq!(read_nodes(&path).len(), NODES_MAX);

    // A node of a size no node has is left out; the others stay.
    write(&serde_json::json!([
        {"name": "ok", "url": N2, "ready": true},
        {"name": "x".repeat(300), "url": N2, "ready": true},
        {"name": "far", "url": format!("https://{}.example", "a".repeat(3000)), "ready": true},
        {"name": "wide", "url": N2, "addresses": (0..40).map(|i| format!("10.0.0.{i}")).collect::<Vec<_>>()},
    ]));
    assert_eq!(read_nodes(&path), vec![node("ok", N2, true)]);

    // A file larger than the bound is not read at all (it is no list a refresh wrote).
    let filler = "x".repeat(usize::try_from(NODES_FILE_MAX).unwrap());
    write(&serde_json::json!([{"name": filler, "url": N2, "ready": true}]));
    assert!(read_nodes(&path).is_empty());

    // No list, no file: none.
    std::fs::write(&path, b"{\"not\": \"a list\"}").unwrap();
    assert!(read_nodes(&path).is_empty());
    std::fs::write(&path, b"\xff\xfe not json").unwrap();
    assert!(read_nodes(&path).is_empty());
    assert!(read_nodes(&dir.path().join("missing.json")).is_empty());
}

/// A SHIPPED start takes the HINTS of a kept list - IP addresses to try the block host at - and
/// nothing that makes a node a place requests go to: no URL, no iroh id, no iroh sockets, no
/// address that is not an IP. A test build takes the list as it is.
#[test]
fn a_shipped_start_takes_only_the_address_hints_of_a_kept_node_list() {
    let honest = Node {
        addresses: vec![String::from("10.0.0.2"), String::from("fd00::2")],
        iroh_id: Some("cd".repeat(32)),
        iroh_addrs: vec![String::from("10.0.0.2:41000")],
        ..node("n2", N2, true)
    };
    let list = vec![honest.clone(), hostile_node(), node("n3", N1, true)];

    let hints = cached_nodes(list.clone(), false);
    assert_eq!(
        hints.len(),
        2,
        "a node with no IP address is no hint: {hints:?}"
    );
    for hint in &hints {
        assert!(hint.url.is_empty(), "a URL came with the file: {hint:?}");
        assert!(
            hint.iroh_id.is_none() && hint.iroh_addrs.is_empty(),
            "{hint:?}"
        );
        assert!(
            hint.addresses
                .iter()
                .all(|a| a.parse::<std::net::IpAddr>().is_ok()),
            "{hint:?}"
        );
    }
    assert_eq!(hints[0].name, "n2");
    assert_eq!(
        hints[0].addresses,
        vec![String::from("10.0.0.2"), String::from("fd00::2")]
    );
    assert_eq!(hints[1].name, "n9");
    assert_eq!(hints[1].addresses, vec![String::from("203.0.113.9")]);

    assert_eq!(
        cached_nodes(list.clone(), true),
        list,
        "a test build takes the list"
    );
}

/// The wiring, through the drive: after a restart a shipped drive sends nothing to a node the
/// file names (the kept list of the first run is used by a test build, as the test above has it),
/// and a hostile file adds no host, no failover URL and no iroh target.
#[test]
fn a_shipped_drive_does_not_route_by_the_node_list_file() {
    let dir = TempDir::new("azcloud-failover-shipped");
    let nodes_file = dir.path().join("nodes").join("d_1.json");
    let fake = cloud_with_nodes();
    let drive = azlin_drive(&fake, &dir, 1_791_493_500, &nodes_file);
    drive.failover().set_retry(Retry::once());
    drive.list(&ListRequest::folder("")).unwrap();
    assert!(
        nodes_file.is_file(),
        "the refresh kept the list for the next start"
    );

    // The next start, shipped: the kept node is a hint, not a route.
    let again = Fake::new(|call, _| {
        if call.url.starts_with(S3) {
            return Err(String::from("connection refused"));
        }
        Ok(empty_listing())
    });
    let drive = azlin_drive_choice(false, &again, &dir, 1_791_450_900, &nodes_file);
    drive.failover().set_retry(Retry::once());
    let _ = drive.list(&ListRequest::folder(""));
    assert_eq!(
        hosts(&again),
        vec![S3.to_string()],
        "a node of the file was asked: {:?}",
        hosts(&again)
    );
    assert!(drive.nodes().iter().all(|n| n.url.is_empty()));

    // A file a stranger wrote: nothing of it is a host, an alternative or an iroh target.
    std::fs::write(
        &nodes_file,
        serde_json::to_vec(&vec![hostile_node()]).unwrap(),
    )
    .unwrap();
    let hostile = Fake::new(|call, _| {
        if call.url.starts_with(S3) {
            return Err(String::from("connection refused"));
        }
        Ok(empty_listing())
    });
    let drive = azlin_drive_choice(false, &hostile, &dir, 1_791_450_900, &nodes_file);
    drive.failover().set_retry(Retry::once());
    let _ = drive.list(&ListRequest::folder(""));
    assert!(
        hosts(&hostile).iter().all(|h| !h.contains("evil")),
        "the request reached the file's host: {:?}",
        hosts(&hostile)
    );
    assert!(drive
        .failover()
        .nodes()
        .iter()
        .all(|n| n.iroh_id.is_none() && n.iroh_addrs.is_empty() && n.url.is_empty()));
    assert!(!drive.failover().route().iter().any(|u| u.contains("evil")));
}

/// Whoever deletes looked at the drive just before. A computer that slept in the middle of the request does not send
/// it again when it wakes (the drive may have been put back to an older state meanwhile); everything else is sent
/// again as ever, and so is a delete within its minute.
#[test]
fn a_delete_is_not_sent_again_after_a_sleep() {
    use crate::failover::delete_is_late;

    let began = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
    let after = |secs: u64| began + Duration::from_secs(secs);
    assert!(!delete_is_late(Method::Delete, began, began));
    assert!(!delete_is_late(Method::Delete, began, after(60)));
    assert!(delete_is_late(Method::Delete, began, after(61)));
    assert!(delete_is_late(Method::Delete, began, after(3 * 86_400)));
    assert!(delete_is_late(Method::Delete, after(100), began), "the clock was set back");
    for other in [Method::Get, Method::Head, Method::Put, Method::Post] {
        assert!(!delete_is_late(other, began, after(3 * 86_400)));
    }
}
