//! Tests of the S3 front as the listeners run it: s3s with [`super::s3_config`], in front of the
//! stubs in `stub.rs`. They check the router, the signature checks, s3s's limits and our query
//! rules, without a node.

use super::stub::*;

/// What the listeners hold an S3 connection to over TCP, with a request's head within `head`:
/// the tests serve their connections through `serve_conn` as the node does.
fn tcp_limits(head: std::time::Duration) -> crate::util::serve::ConnLimits {
    crate::util::serve::ConnLimits {
        head,
        ..crate::s3d::S3_TCP
    }
}

#[tokio::test]
async fn a_signed_browser_form_upload_never_reaches_put_object() {
    let date = now_amz();
    // the fixture is a form s3s takes: with s3s's own defaults it is stored
    let (open, seen) = front(s3s::config::S3Config::default());
    let a = send(&open, post_form(&date, "outside/x.txt")).await;
    assert!(a.status < 300, "the fixture is a valid form: {a:?}");
    assert!(seen.stored(), "{:?}", seen.all());
    // ours refuses it before the store ever sees it
    let (ours, seen) = front(super::s3_config());
    let a = send(&ours, post_form(&date, "outside/x.txt")).await;
    assert_eq!(a.status, 403, "{a:?}");
    assert!(!seen.stored(), "{:?}", seen.all());
}

#[tokio::test]
async fn a_presigned_link_with_an_encoded_signature_name_is_still_a_presigned_link() {
    let date = now_amz();
    let (svc, seen) = front(super::s3_config());
    let link = presigned_get(&format!("/{BUCKET}/photo.jpg"), &date);
    let a = send(&svc, plain("GET", &link)).await;
    assert_eq!(a.status, 200, "{a:?}");
    // the same link with its signature's name percent-encoded: s3s decodes it and verifies it
    let encoded = link.replace("X-Amz-Signature=", "X-Amz-%53ignature=");
    assert_ne!(encoded, link);
    let a = send(&svc, plain("GET", &encoded)).await;
    assert_eq!(a.status, 200, "s3s takes it as query auth: {a:?}");
    let seen = seen.all();
    let access: Vec<&String> = seen.iter().filter(|s| s.starts_with("access")).collect();
    assert_eq!(access.len(), 2, "{seen:?}");
    assert!(
        access.iter().all(|s| s.ends_with("presigned=true")),
        "the ban's link rule sees both: {seen:?}"
    );
}

/// TESTREVIEW27 (front_tests.rs:23): a presigned link past its X-Amz-Expires, one valid longer
/// than 7 days and one whose credential scope names another service than S3 are refused before
/// the store; the same link within its time and for S3 is taken (the control).
#[tokio::test]
async fn a_presigned_link_past_its_time_longer_than_a_week_or_for_another_service_is_refused() {
    let (svc, seen) = front(super::s3_config());
    let path = format!("/{BUCKET}/photo.jpg");
    let date = now_amz();
    let ok = send(
        &svc,
        plain("GET", &presigned("GET", &path, &date, 600, "s3")),
    )
    .await;
    assert_eq!(ok.status, 200, "the control: {ok:?}");
    let reached = seen.all().len();
    // signed twenty minutes ago for ten
    let old = azlin_proto::time::amz_date(crate::util::now() - 1_200);
    let a = send(
        &svc,
        plain("GET", &presigned("GET", &path, &old, 600, "s3")),
    )
    .await;
    assert_eq!(a.status, 403, "{a:?}");
    assert!(
        a.body.contains("AccessDenied") && a.body.contains("Request has expired"),
        "{a:?}"
    );
    // a week and a second
    let a = send(
        &svc,
        plain("GET", &presigned("GET", &path, &date, 604_801, "s3")),
    )
    .await;
    assert!(a.status >= 400, "{a:?}");
    assert!(
        a.body.contains("AuthorizationQueryParametersError"),
        "{a:?}"
    );
    // exactly a week is a link like any other
    let week = send(
        &svc,
        plain("GET", &presigned("GET", &path, &date, 604_800, "s3")),
    )
    .await;
    assert_eq!(week.status, 200, "{week:?}");
    // a credential scope for STS: this node serves S3 only
    let a = send(
        &svc,
        plain("GET", &presigned("GET", &path, &date, 600, "sts")),
    )
    .await;
    assert!(a.status >= 400, "{a:?}");
    assert!(a.body.contains("NotImplemented"), "{a:?}");
    let access = |all: &[String]| all.iter().filter(|s| s.starts_with("access")).count();
    assert_eq!(
        access(&seen.all()),
        2,
        "only the control and the week reached access ({reached} before): {:?}",
        seen.all()
    );
    assert_eq!(super::s3_config().sig_v4_allowed_services, ["s3"]);
}

#[tokio::test]
async fn a_client_that_never_finishes_its_request_head_is_cut_off() {
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (svc, _) = front(super::s3_config());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        if let Ok((stream, _)) = listener.accept().await {
            let limits = tcp_limits(Duration::from_millis(200));
            let _ =
                crate::util::serve::serve_conn(stream, svc, crate::s3d::s3_panicked, limits).await;
        }
    });
    let mut c = tokio::net::TcpStream::connect(addr).await.expect("connect");
    c.write_all(b"GET /drive-a HTTP/1.1\r\nHost: node.test\r\n")
        .await
        .expect("write");
    // the server closes the half-sent request (or answers it with an error) well before 5 s
    let mut buf = [0u8; 512];
    let ended = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match c.read(&mut buf).await {
                Ok(0) | Err(_) => return,
                Ok(_) => continue,
            }
        }
    })
    .await;
    assert!(ended.is_ok(), "the half-sent head is still open after 5 s");
}

/// TESTROUND29: a refusal before the body (here an anonymous PUT; on a node the drive's share of
/// it, or a control cache too old for writes) was reset under the client, because the connection
/// closed with the body unread, and the client never read the answer. The front reads the rest
/// of the body first, so a client that sends all of it reads the 403.
#[tokio::test]
async fn testround29_a_refusal_before_the_body_is_read_by_the_client_not_reset() {
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    const LEN: usize = 8 << 20;
    let (svc, seen) = front(super::s3_config());
    let front = super::Front(svc, None, super::limits::S3_BODY);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        if let Ok((stream, _)) = listener.accept().await {
            let limits = tcp_limits(Duration::from_secs(5));
            let _ = crate::util::serve::serve_conn(stream, front, crate::s3d::s3_panicked, limits)
                .await;
        }
    });
    let mut c = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let head =
        format!("PUT /drive-a/k HTTP/1.1\r\nHost: node.test\r\nContent-Length: {LEN}\r\n\r\n");
    c.write_all(head.as_bytes()).await.expect("head");
    let sent = tokio::time::timeout(Duration::from_secs(20), c.write_all(&vec![7u8; LEN])).await;
    assert!(matches!(sent, Ok(Ok(()))), "the body was cut off: {sent:?}");
    let mut answer = Vec::new();
    let read = tokio::time::timeout(Duration::from_secs(20), async {
        let mut buf = [0u8; 4096];
        loop {
            match c.read(&mut buf).await {
                Ok(0) => return Ok(()),
                Ok(n) => {
                    answer.extend_from_slice(&buf[..n]);
                    if answer.windows(4).any(|w| w == b"\r\n\r\n") {
                        return Ok(());
                    }
                }
                Err(e) => return Err(e),
            }
        }
    })
    .await;
    assert!(matches!(read, Ok(Ok(()))), "no answer read: {read:?}");
    let text = String::from_utf8_lossy(&answer);
    assert!(text.starts_with("HTTP/1.1 403"), "{text}");
    assert!(!seen.stored(), "{:?}", seen.all());
}

/// REVIEW28 B6-TS9, the enforcement through the config the node serves with (`service_config`, the
/// dev rewrite included): a PUT that DECLARES more than 5 GiB is refused `EntityTooLarge` before the
/// store sees it, and one that declares what fits goes through. `s3_config()` alone was read by the
/// old test; the listeners serve with `service_config()`.
#[tokio::test]
async fn b6_ts9_a_put_that_declares_more_than_5_gib_is_refused_before_the_store() {
    let (svc, seen) = front(crate::s3d::service_config(crate::s3d::BUILD));
    let date = now_amz();
    let mut big = signed("PUT", "/drive-a/big", &[], &[], b"x", &date);
    big.headers_mut().insert(
        http::header::CONTENT_LENGTH,
        http::HeaderValue::from((5u64 << 30) + 1),
    );
    let a = send(&svc, big).await;
    assert_eq!(a.status, 400, "{a:?}");
    assert_eq!(a.code, "EntityTooLarge", "{a:?}");
    assert!(!seen.stored(), "{:?}", seen.all());
    let ok = send(&svc, signed("PUT", "/drive-a/small", &[], &[], b"x", &date)).await;
    assert_eq!(ok.status, 200, "{ok:?}");
    assert!(seen.stored(), "{:?}", seen.all());
}

/// The request head as it goes on the wire: the line and the headers `signed` builds for a request
/// with a body, for a test that sends the body itself, a piece at a time.
fn wire_head(req: &http::Request<s3s::Body>) -> String {
    let target = req.uri().path_and_query().map_or("/", |p| p.as_str());
    let mut head = format!("{} {target} HTTP/1.1\r\n", req.method());
    for (name, value) in req.headers() {
        head.push_str(&format!("{name}: {}\r\n", value.to_str().unwrap_or("")));
    }
    head.push_str("\r\n");
    head
}

/// Serves `front` to one connection on a loopback port.
async fn serve_one(front: super::Front) -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        if let Ok((stream, _)) = listener.accept().await {
            let limits = tcp_limits(std::time::Duration::from_secs(5));
            let _ = crate::util::serve::serve_conn(stream, front, crate::s3d::s3_panicked, limits)
                .await;
        }
    });
    addr
}

/// The status and the body of an HTTP/1.1 answer in `raw`, and whether all of the body is there.
fn parse_answer(raw: &[u8]) -> Option<(u16, String, bool)> {
    let text = String::from_utf8_lossy(raw);
    let (head, body) = text.split_once("\r\n\r\n")?;
    let status = head.split_whitespace().nth(1)?.parse().ok()?;
    let len = head
        .lines()
        .filter_map(|l| l.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.trim().parse::<usize>().ok())
        .unwrap_or(0);
    Some((status, body.to_string(), body.len() >= len))
}

/// The status and the body of the answer a client reads within `limit`; none when it reads none.
async fn read_answer(
    c: &mut tokio::net::TcpStream,
    limit: std::time::Duration,
) -> Option<(u16, String)> {
    use tokio::io::AsyncReadExt;
    let mut raw = Vec::new();
    let _ = tokio::time::timeout(limit, async {
        let mut buf = [0u8; 4096];
        loop {
            match c.read(&mut buf).await {
                Ok(0) | Err(_) => return,
                Ok(n) => {
                    raw.extend_from_slice(buf.get(..n).unwrap_or(&[]));
                    if parse_answer(&raw).is_some_and(|(_, _, whole)| whole) {
                        return;
                    }
                }
            }
        }
    })
    .await;
    parse_answer(&raw).map(|(status, body, _)| (status, body))
}

/// A body budget that cuts a body after a second of silence (the node's is a minute).
fn short_idle() -> azlin_proto::budget::Budget {
    azlin_proto::budget::Budget {
        idle: azlin_proto::units::Secs::new(1),
        total: None,
        floor: None,
        window: azlin_proto::units::Secs::new(60),
        grace: azlin_proto::units::Secs::new(120),
        max: azlin_proto::units::ByteSize::mib(4),
    }
}

/// X-AR4-14: the XML body of a DeleteObjects that stops after its first bytes was read by s3s with
/// no limit of time at all, and held the request, its slots, for ever. The front puts its budget
/// around every body, whoever reads it: the request is cut at the idle limit (here one second)
/// and answered as the timeout it is, not as the 500 s3s gives the error it met. Over a real
/// connection, through the front the listeners serve.
#[tokio::test]
async fn an_xml_body_that_stops_is_cut_at_the_idle_limit_and_answered_as_a_timeout() {
    use std::time::Duration;
    use tokio::io::AsyncWriteExt;
    let xml = "<Delete><Object><Key>a</Key></Object><Object><Key>b</Key></Object></Delete>";
    let date = now_amz();
    let req = signed(
        "POST",
        "/drive-a",
        &[("delete", "")],
        &[],
        xml.as_bytes(),
        &date,
    );
    let (svc, seen) = front(super::s3_config());
    let addr = serve_one(super::Front(svc, None, short_idle())).await;
    let mut c = tokio::net::TcpStream::connect(addr).await.expect("connect");
    c.write_all(wire_head(&req).as_bytes()).await.expect("head");
    c.write_all(&xml.as_bytes()[..10])
        .await
        .expect("the first bytes");
    let before = super::limits::BODY_CUTS.count(azlin_proto::budget::Over::Idle);
    let started = tokio::time::Instant::now();
    let answer = read_answer(&mut c, Duration::from_secs(20)).await;
    let (status, body) = answer.expect("an answer, not a connection held for ever");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "answered after {:?}",
        started.elapsed()
    );
    assert_eq!(status, 400, "{body}");
    assert!(body.contains("<Code>RequestTimeout</Code>"), "{body}");
    assert!(!seen.stored(), "{:?}", seen.all());
    assert!(
        super::limits::BODY_CUTS.count(azlin_proto::budget::Over::Idle) > before,
        "the cut is counted"
    );
}

/// B6-1 end to end (the wiring the delta found untested, X-DELTA-NODE-DATA-23): a PUT whose body
/// goes silent after its first bytes meets the cut of the budget the front carries when it reads
/// the body - the stub store reads it and says what it met - and a PUT that sends all of its body
/// is stored (the control), through the front the listeners serve.
#[tokio::test]
async fn a_put_body_that_stops_is_cut_by_the_front_and_one_that_arrives_is_stored() {
    use std::time::Duration;
    use tokio::io::AsyncWriteExt;
    let date = now_amz();
    let req = signed("PUT", "/drive-a/k", &[], &[], b"hello world", &date);
    // the control: the whole body arrives
    let (svc, seen) = front(super::s3_config());
    let addr = serve_one(super::Front(svc, None, short_idle())).await;
    let mut c = tokio::net::TcpStream::connect(addr).await.expect("connect");
    c.write_all(wire_head(&req).as_bytes()).await.expect("head");
    c.write_all(b"hello world").await.expect("the body");
    let (status, body) = read_answer(&mut c, Duration::from_secs(20))
        .await
        .expect("an answer");
    assert_eq!(status, 200, "{body}");
    assert!(
        seen.all()
            .contains(&"store PutObject drive-a/k 11".to_string()),
        "{:?}",
        seen.all()
    );
    // the cut: five bytes of eleven, then nothing
    let (svc, seen) = front(super::s3_config());
    let addr = serve_one(super::Front(svc, None, short_idle())).await;
    let mut c = tokio::net::TcpStream::connect(addr).await.expect("connect");
    c.write_all(wire_head(&req).as_bytes()).await.expect("head");
    c.write_all(b"hello").await.expect("the first bytes");
    let before = super::limits::BODY_CUTS.count(azlin_proto::budget::Over::Idle);
    let (status, body) = read_answer(&mut c, Duration::from_secs(20))
        .await
        .expect("an answer, not a connection held for ever");
    assert_eq!(status, 400, "{body}");
    assert!(
        body.contains("went over its budget: idle"),
        "the store met the front's cut: {body}"
    );
    assert!(!seen.stored(), "{:?}", seen.all());
    assert!(super::limits::BODY_CUTS.count(azlin_proto::budget::Over::Idle) > before);
}

// ---- conformance: how the front treats odd but valid requests ----------------------------------

#[tokio::test]
async fn keys_are_names_never_paths_whatever_their_bytes() {
    let date = now_amz();
    let (svc, seen) = front(super::s3_config());
    // (the path as sent, the key the store is handed)
    let cases: &[(&str, &str)] = &[
        ("/drive-a/../etc/passwd", "../etc/passwd"),
        ("/drive-a/%2e%2e/x", "../x"),
        ("/drive-a/%252e%252e/x", "%2e%2e/x"),
        ("/drive-a/a%00b", "a\u{0}b"),
        ("/drive-a/back%5Cslash", "back\\slash"),
        ("/drive-a//abs", "/abs"),
        ("/drive-a/e%CC%81", "e\u{301}"),
        ("/drive-a/%C3%A9", "\u{e9}"),
        ("/drive-a/.azlin/shares/x.azs", ".azlin/shares/x.azs"),
        ("/drive-a/volumes/v00000001.dat", "volumes/v00000001.dat"),
        ("/drive-a/meta/meta.db", "meta/meta.db"),
    ];
    for (path, key) in cases {
        let a = send(&svc, signed("PUT", path, &[], &[], b"hello", &date)).await;
        assert_eq!(a.status, 200, "{path}: {a:?}");
        let want = format!("store PutObject {BUCKET}/{key} 5");
        assert!(seen.all().contains(&want), "{path}: {:?}", seen.all());
    }
}

#[tokio::test]
async fn the_front_refuses_bad_encodings_long_keys_tampering_skew_and_unsigned_headers() {
    let date = now_amz();
    let (svc, seen) = front(super::s3_config());
    let put = |path: &str| signed("PUT", path, &[], &[], b"hello", &date);
    let a = send(&svc, put("/drive-a/%C0%AE%C0%AE/x")).await;
    assert_eq!(
        (a.status, a.code.as_str()),
        (400, "InvalidURI"),
        "overlong UTF-8: {a:?}"
    );
    let a = send(&svc, put(&format!("/drive-a/{}", "k".repeat(1025)))).await;
    assert_eq!(
        (a.status, a.code.as_str()),
        (400, "KeyTooLongError"),
        "{a:?}"
    );
    // a signed request with one query value changed
    let list = [("list-type", "2"), ("prefix", "a")];
    let mut r = signed("GET", "/drive-a", &list, &[], b"", &date);
    *r.uri_mut() = "/drive-a?list-type=2&prefix=b".parse().expect("uri");
    let a = send(&svc, r).await;
    assert_eq!(
        (a.status, a.code.as_str()),
        (403, "SignatureDoesNotMatch"),
        "{a:?}"
    );
    // signed 16 minutes ago
    let old = azlin_proto::time::amz_date(crate::util::now() - 16 * 60);
    let a = send(&svc, signed("GET", "/drive-a", &list, &[], b"", &old)).await;
    assert_eq!(
        (a.status, a.code.as_str()),
        (403, "RequestTimeTooSkewed"),
        "{a:?}"
    );
    // an x-amz-* header added after signing
    let mut r = signed("GET", "/drive-a", &list, &[], b"", &date);
    r.headers_mut()
        .insert("x-amz-meta-sneaky", http::HeaderValue::from_static("1"));
    let a = send(&svc, r).await;
    assert_eq!((a.status, a.code.as_str()), (403, "AccessDenied"), "{a:?}");
    // another key than the one signed with
    let mut r = signed("GET", "/drive-a", &list, &[], b"", &date);
    let auth = r
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .replace(AK, "AKIDOTHER");
    r.headers_mut().insert(
        "authorization",
        http::HeaderValue::from_str(&auth).expect("header"),
    );
    let a = send(&svc, r).await;
    assert_eq!(
        (a.status, a.code.as_str()),
        (403, "InvalidAccessKeyId"),
        "{a:?}"
    );
    assert!(!seen.stored(), "{:?}", seen.all());
}

#[tokio::test]
async fn the_query_is_decoded_once_and_signed_as_aws_encodes_it() {
    let date = now_amz();
    let (svc, seen) = front(super::s3_config());
    let prefix = "a b+c%/\u{fc}~*";
    let q = [("list-type", "2"), ("prefix", prefix)];
    let a = send(&svc, signed("GET", "/drive-a", &q, &[], b"", &date)).await;
    assert_eq!(a.status, 200, "{a:?}");
    let want = format!("store ListObjectsV2 {BUCKET} prefix={prefix:?}");
    assert!(seen.all().contains(&want), "{:?}", seen.all());
}

#[tokio::test]
async fn header_values_are_folded_and_repeated_headers_joined_as_aws_signs_them() {
    let date = now_amz();
    let (svc, seen) = front(super::s3_config());
    let headers = [
        ("x-amz-meta-note", "hello    world  "),
        ("x-amz-test-dup", "one"),
        ("x-amz-test-dup", "two"),
    ];
    let a = send(
        &svc,
        signed("PUT", "/drive-a/folded", &[], &headers, b"hello", &date),
    )
    .await;
    assert_eq!(a.status, 200, "{a:?}");
    assert!(seen.stored(), "{:?}", seen.all());
}

/// A refusal names its reason in `x-azlin-error`, for a HEAD (whose answer has no body to carry
/// the S3 code) as for a GET: a request signed with a clock far off is `clock_skew`, so a client
/// tells it from expired credentials and other 403s. A refusal for another reason names no skew.
#[tokio::test]
async fn a_refusal_names_its_reason_in_a_header_for_a_head_as_for_a_get() {
    let (svc, _seen) = front(super::s3_config());
    let front = super::Front(svc, None, super::limits::S3_BODY);
    let old = azlin_proto::time::amz_date(crate::util::now() - 16 * 60);
    for method in ["HEAD", "GET"] {
        let a = send_via(&front, signed(method, "/drive-a/k", &[], &[], b"", &old)).await;
        assert_eq!(a.status, 403, "{method}: {a:?}");
        assert_eq!(a.azlin.as_deref(), Some("clock_skew"), "{method}: {a:?}");
    }
    let mut r = signed("HEAD", "/drive-a/k", &[], &[], b"", &now_amz());
    *r.uri_mut() = "/drive-a/other".parse().expect("uri");
    let a = send_via(&front, r).await;
    assert_eq!(a.status, 403, "{a:?}");
    assert_eq!(a.azlin, None, "a bad signature is no skew: {a:?}");
}

/// A client that names an older map epoch (`x-azlin-map`) is answered 409 with the node's epoch
/// and its hash: it fetches that map and resends. With the node's epoch, or none, or no map on
/// the node yet, the request goes on; a newer epoch makes the node fetch that map and go on.
#[test]
fn a_client_s_older_map_epoch_is_answered_with_the_newer_one() {
    use super::{map_epoch_answer, MapAnswer};
    let held = Some((7u64, super::MapHash::from_bytes([0xab; 48])));
    let newer = format!("7 {}", "ab".repeat(48));
    assert_eq!(map_epoch_answer(Some("6"), held), MapAnswer::Stale(newer));
    assert_eq!(map_epoch_answer(Some("7"), held), MapAnswer::Serve);
    assert_eq!(map_epoch_answer(Some(" 9 "), held), MapAnswer::Newer(9));
    assert_eq!(map_epoch_answer(None, held), MapAnswer::Serve);
    assert_eq!(
        map_epoch_answer(Some("x"), held),
        MapAnswer::Serve,
        "not an epoch: ignored"
    );
    assert_eq!(
        map_epoch_answer(Some("6"), None),
        MapAnswer::Serve,
        "no map here yet"
    );
}

/// The front answers the 409 itself, before the store sees the request, and names it in
/// `x-azlin-error` (`map_stale`) and in the S3 code.
#[tokio::test]
async fn the_front_answers_an_older_map_epoch_before_the_store_sees_it() {
    struct Held;
    impl crate::s3d::cluster::shards::MapView for Held {
        fn current(&self) -> Option<(u64, super::MapHash)> {
            Some((7, super::MapHash::from_bytes([1; 48])))
        }
        fn pg_of(&self, _chunk: &[u8; 16]) -> u32 {
            0
        }
        fn may_hold(&self, _disk: u32, _pg: u32, _pos: u8) -> bool {
            false
        }
    }
    let (svc, seen) = front(super::s3_config());
    let held: std::sync::Arc<dyn crate::s3d::cluster::shards::MapView> = std::sync::Arc::new(Held);
    let front = super::Front(svc, Some(held), super::limits::S3_BODY);
    let old = signed(
        "PUT",
        "/drive-a/k",
        &[],
        &[("x-azlin-map", "6")],
        b"hi",
        &now_amz(),
    );
    let a = send_via(&front, old).await;
    assert_eq!(a.status, 409, "{a:?}");
    assert_eq!(a.azlin.as_deref(), Some("map_stale"), "{a:?}");
    assert_eq!(a.code, "AzlinMapStale", "{a:?}");
    assert!(!seen.stored(), "{:?}", seen.all());
    let current = signed(
        "PUT",
        "/drive-a/k",
        &[],
        &[("x-azlin-map", "7")],
        b"hi",
        &now_amz(),
    );
    let a = send_via(&front, current).await;
    assert_eq!(a.status, 200, "{a:?}");
    assert!(seen.stored(), "{:?}", seen.all());
}

/// n27: a single PUT, or one part, may declare at most 5 GiB, and the front refuses more before
/// the store reads a byte of the body. One Raft entry takes 2048 chunks of 4 MiB (8 GiB), so the
/// Raft cap never is what stops a write after all of its bytes were stored.
#[tokio::test]
async fn a_put_or_a_part_over_5_gib_is_refused_before_its_body() {
    let date = now_amz();
    let (svc, seen) = front(super::s3_config());
    let over = ((5u64 << 30) + 1).to_string();
    for query in [vec![], vec![("partNumber", "1"), ("uploadId", "u1")]] {
        let mut r = signed("PUT", "/drive-a/big", &query, &[], b"hello", &date);
        r.headers_mut().insert(
            "content-length",
            http::HeaderValue::from_str(&over).expect("header"),
        );
        let a = send(&svc, r).await;
        assert_eq!(
            (a.status, a.code.as_str()),
            (400, "EntityTooLarge"),
            "{query:?}: {a:?}"
        );
    }
    assert!(!seen.stored(), "{:?}", seen.all());
    let raft_cap = crate::s3d::raft::MAX_CHUNKS_PER_ENTRY as u64
        * azlin_proto::raft::CHUNK_SIZE.to_usize() as u64;
    assert!(5u64 << 30 < raft_cap, "5 GiB fits in one entry");
}

/// TESTREVIEW27 (front_tests.rs:201): an old presigned link refused for another reason (its
/// expiry, its scope) is not named `clock_skew`: s3s refuses a presigned link for the clock only
/// when it is dated in the future. Before the fix the front took |now - X-Amz-Date| for links
/// too, so a link signed an hour ago with a 10-minute expiry was told to check its clock.
#[test]
fn an_old_presigned_link_refused_for_another_reason_is_not_named_clock_skew() {
    let now = 1_800_000_000;
    assert!(
        !super::skewed(now - 3600, now, true),
        "an hour-old presigned link is named clock_skew"
    );
    assert!(
        super::skewed(now + 901, now, true),
        "a link dated in the future is"
    );
    assert!(
        super::skewed(now - 3600, now, false),
        "setup: a request signed in its headers an hour ago is"
    );
    let date = azlin_proto::time::amz_date(now - 3600);
    let link = http::Request::builder()
        .uri(format!(
            "/drive-a/k?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Date={date}&X-Amz-Expires=600"
        ))
        .body(())
        .unwrap();
    assert_eq!(super::signed_at(&link), Some((now - 3600, true)));
    let header = http::Request::builder()
        .uri("/drive-a/k")
        .header("x-amz-date", date.as_str())
        .body(())
        .unwrap();
    assert_eq!(super::signed_at(&header), Some((now - 3600, false)));
}

/// TESTREVIEW27 (front_tests.rs:132): skew was tried at -16 minutes only. The front's own line
/// and s3s's are the same: 900 s either way is in, 901 s out, a request dated in the future
/// too; past it s3s answers RequestTimeTooSkewed and the front names `clock_skew`.
#[tokio::test]
async fn a_request_signed_up_to_fifteen_minutes_either_way_is_taken_and_past_it_is_named_clock_skew(
) {
    let now = crate::util::now();
    assert!(!super::skewed(now - 900, now, false) && !super::skewed(now + 900, now, false));
    assert!(super::skewed(now - 901, now, false) && super::skewed(now + 901, now, false));
    // K8 PATTERN: the ends of the range are skewed, never a wrapped difference. -1 - i64::MAX
    // is i64::MIN, whose abs() the old `now.saturating_sub(at).abs()` overflowed on (a panic in
    // a debug build, i64::MIN - never skewed - in a release one; TESTREVIEW27 report 6)
    assert!(super::skewed(i64::MIN, now, false) && super::skewed(i64::MAX, now, false));
    assert!(super::skewed(i64::MAX, -1, false) && super::skewed(i64::MIN, 1, false));
    assert!(super::skewed(i64::MAX, now, true) && !super::skewed(i64::MIN, now, true));
    let (svc, _) = front(super::s3_config());
    let f = super::Front(svc, None, super::limits::S3_BODY);
    let list = [("list-type", "2")];
    // the line itself over HTTP (TESTREVIEW27 front_tests.rs:389): each request is made right
    // after a second begins, so s3s's clock and the one that dated it read the same second, and
    // 900 s ahead is taken while 901 s is refused and named; behind, s3s's sub-second clock
    // reads a date 900 s old as 900.02 s (TESTROUND28), so 899 s is the last one taken; a margin
    // either side
    for (offset, taken) in [
        (-899, true),
        (900, true),
        (-901, false),
        (901, false),
        (-890, true),
        (890, true),
        (-910, false),
        (910, false),
    ] {
        let into = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .subsec_millis();
        tokio::time::sleep(std::time::Duration::from_millis(u64::from(1_020 - into))).await;
        let date = azlin_proto::time::amz_date(crate::util::now() + offset);
        let a = send_via(&f, signed("GET", "/drive-a", &list, &[], b"", &date)).await;
        if taken {
            assert_eq!(a.status, 200, "{offset}: {a:?}");
        } else {
            assert_eq!(
                (a.status, a.code.as_str(), a.azlin.as_deref()),
                (403, "RequestTimeTooSkewed", Some("clock_skew")),
                "{offset}: {a:?}"
            );
        }
    }
}

/// CHAOSBLOCK28 clock-skew: the skew is judged on the node's clock (`util::now`, with its offset),
/// not on the system clock s3s reads. A request signed 7 minutes ago is in time for a node on time
/// and 17 minutes off for a node 10 minutes ahead, which refuses it as RequestTimeTooSkewed; the
/// node took it, because only s3s judged, on the system clock.
#[test]
fn the_skew_is_judged_on_the_nodes_clock_not_the_system_clock() {
    let real = azlin_proto::time::unix_now();
    let req = http::Request::builder()
        .uri("/drive-a/k")
        .header(
            "x-amz-date",
            azlin_proto::time::amz_date(real - 420).as_str(),
        )
        .body(())
        .unwrap();
    assert!(super::skew_refusal(&req, real).is_none(), "in time on time");
    let refused = super::skew_refusal(&req, real + 600).expect("a node 10 min ahead refuses it");
    assert_eq!(refused.status(), 403);
    assert_eq!(
        refused
            .headers()
            .get("x-azlin-error")
            .and_then(|v| v.to_str().ok()),
        Some("clock_skew")
    );
    let unsigned = http::Request::builder().uri("/drive-a/k").body(()).unwrap();
    assert!(
        super::skew_refusal(&unsigned, real + 600).is_none(),
        "not signed: no clock to judge"
    );
}

/// A link that opens in a browser: the page gets the object and the refusal of a signed address, and nothing that is
/// signed in its headers or not at all.
#[tokio::test]
async fn a_page_reads_the_answers_to_signed_addresses_and_to_nothing_else() {
    let (svc, seen) = front(super::s3_config());
    let front = super::Front(svc, None, super::limits::S3_BODY);
    let date = now_amz();
    let path = format!("/{BUCKET}/photo.jpg");
    let link = presigned_get(&path, &date);
    let may = |answer: &s3s::HttpResponse| answer.headers().get("access-control-allow-origin").cloned();
    let good = front.call(plain("GET", &link)).await.unwrap();
    assert_eq!((good.status().as_u16(), may(&good).unwrap().as_bytes()), (200, &b"*"[..]));
    let (address, rest) = link.split_once("X-Amz-Signature=").unwrap();
    let wrong = format!("{address}X-Amz-Signature={}{}", "0".repeat(64), &rest[64..]);
    let over = front.call(plain("GET", &wrong)).await.unwrap();
    assert_eq!((over.status().as_u16(), may(&over).is_some()), (403, true), "a page tells it from no connection");
    let before = seen.all().len();
    let mut asks = plain("OPTIONS", &link);
    asks.headers_mut().insert("access-control-request-method", http::HeaderValue::from_static("GET"));
    let answer = front.call(asks).await.unwrap();
    assert_eq!((answer.status().as_u16(), may(&answer).is_some()), (204, true));
    assert_eq!(seen.all().len(), before, "the store is not asked");
    for request in [signed("GET", &path, &[], &[], b"", &date), plain("GET", &path)] {
        let answer = front.call(request).await.unwrap();
        assert!(may(&answer).is_none(), "{}", answer.status());
    }
}
