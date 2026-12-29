//! Tests of the S3 front's rules that need no node: the s3s configuration, the access helpers, and
//! the pure parts of the handlers. The front as a whole is tested in `front_tests.rs`.

use super::*;

#[test]
fn a_browser_form_upload_is_a_write_and_the_front_takes_none() {
    // s3s runs PostObject through put_object: it must count as a write wherever writes are refused
    assert!(auth::is_write("PostObject"));
    let c = s3_config();
    assert!(
        !c.allow_post_signature,
        "presigned POST is not in §6: a signed form is refused before access"
    );
    // an anonymous form is parsed before the access check: its fields and file stay tiny
    assert_eq!(
        c.post_object_max_file_size, 0,
        "an anonymous form's file is never buffered"
    );
    assert!(
        c.form_max_fields_size <= 64 * 1024,
        "{}",
        c.form_max_fields_size
    );
    assert!(
        c.form_max_field_size <= 8 * 1024,
        "{}",
        c.form_max_field_size
    );
    assert!(c.form_max_parts <= 16, "{}", c.form_max_parts);
}

#[test]
fn a_prefix_scoped_credential_names_no_key_and_lists_nothing_outside_its_prefix() {
    let p = Some("photos/");
    assert!(auth::key_in_scope(p, "photos/a.jpg"));
    assert!(!auth::key_in_scope(p, "docs/a.pdf"));
    assert!(
        !auth::key_in_scope(p, "photos"),
        "the prefix without its slash is outside"
    );
    assert!(auth::key_in_scope(None, "anything"));
    assert!(auth::prefix_in_scope(p, "photos/"));
    assert!(auth::prefix_in_scope(p, "photos/2024/"));
    assert!(!auth::prefix_in_scope(p, ""), "the whole bucket");
    assert!(
        !auth::prefix_in_scope(p, "pho"),
        "a shorter prefix lists the neighbours' names"
    );
    assert!(!auth::prefix_in_scope(p, "docs/"));
    assert!(auth::prefix_in_scope(None, ""));
}

#[test]
fn an_upload_id_names_one_key_and_another_key_finds_no_such_upload() {
    assert!(auth::upload_for_key("photos/a.mov", "photos/a.mov"));
    assert!(!auth::upload_for_key("docs/b.mov", "photos/a.mov"));
}

#[test]
fn a_presigned_link_is_told_by_the_query_s3s_decodes_however_its_names_are_encoded() {
    let q = "X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-%53ignature=ab12";
    assert!(auth::is_presigned(Some(q)), "s3s decodes the name");
    assert!(auth::is_presigned(Some("X%2DAmz%2DSignature=ab")));
    assert!(
        auth::is_presigned(Some("Signature=ab&AWSAccessKeyId=x")),
        "SigV2 query auth"
    );
    assert!(
        !auth::is_presigned(Some("list-type=2&prefix=X-Amz-Signature")),
        "a value is not a name"
    );
    assert!(!auth::is_presigned(None));
}

#[test]
fn a_range_of_an_empty_object_is_not_satisfiable_and_no_range_arithmetic_wraps() {
    let suffix = |length| Range::Suffix { length };
    let from = |first, last| Range::Int { first, last };
    assert_eq!(read_range(Some(&suffix(5)), 0), None, "bytes=-5 of 0 bytes");
    assert_eq!(
        read_range(Some(&from(0, None)), 0),
        None,
        "bytes=0- of 0 bytes"
    );
    assert_eq!(
        read_range(None, 0),
        Some((0, 0, false)),
        "no range: the empty body"
    );
    assert_eq!(read_range(Some(&suffix(5)), 3), Some((0, 3, true)));
    assert_eq!(
        read_range(Some(&from(2, Some(99))), 10),
        Some((2, 10, true))
    );
    assert_eq!(read_range(Some(&from(10, None)), 10), None);
    assert_eq!(content_range(2, 10, 10), "bytes 2-9/10");
    // never called for an empty range, and still no `0 - 1`
    assert_eq!(content_range(0, 0, 0), "bytes */0");
}

/// REVIEW28 B6-TS9: this pinned `s3_config()`, while the listeners serve with the config
/// `service_config()` makes of it, and the dev block that rewrites one value was never run. It
/// reads what the node serves with: every limit as `s3_config` has it, and the skew the build
/// says.
#[test]
fn the_front_holds_request_bodies_to_what_one_node_can_afford() {
    let c = crate::s3d::service_config(crate::s3d::BuildKind::Release);
    assert!(c.xml_max_body_size <= 4 << 20, "{}", c.xml_max_body_size);
    assert!(
        c.aws_chunked_stream_max_chunk_size <= 16 << 20,
        "a signed aws-chunked chunk is buffered whole: {}",
        c.aws_chunked_stream_max_chunk_size
    );
    assert_eq!(
        c.put_object_max_size,
        Some(5 << 30),
        "a PUT or a part: 5 GiB"
    );
    assert!(!c.enable_sig_v2);
    // a dev build widens the skew s3s judges on the system clock (the node's clock decides); a
    // release build keeps the front's own 900 s
    assert_eq!(c.presigned_url_max_skew_time_secs, 900);
    let dev = crate::s3d::service_config(crate::s3d::BuildKind::Dev);
    assert_eq!(dev.presigned_url_max_skew_time_secs, 400 * 86_400);
    assert_eq!(c.presigned_url_max_expires_secs, 7 * 86_400);
    assert!(
        c.unsigned_amz_header_allowlist.is_empty(),
        "every x-amz-* header is signed"
    );
    // and it is `s3_config` otherwise: the rewrite touches the skew and nothing else
    let base = s3_config();
    assert_eq!(c.xml_max_body_size, base.xml_max_body_size);
    assert_eq!(c.put_object_max_size, base.put_object_max_size);
    assert_eq!(
        c.aws_chunked_stream_max_chunk_size,
        base.aws_chunked_stream_max_chunk_size
    );
    assert_eq!(c.sig_v4_allowed_services, base.sig_v4_allowed_services);
    assert_eq!(c.allow_post_signature, base.allow_post_signature);
    assert_eq!(c.post_object_max_file_size, base.post_object_max_file_size);
}

#[test]
fn a_delete_of_more_than_1000_keys_or_a_completion_of_more_than_10000_parts_is_malformed() {
    assert!(delete_batch_ok(1000));
    assert!(!delete_batch_ok(1001));
    assert!(complete_list_ok(MAX_PARTS as usize));
    assert!(!complete_list_ok(MAX_PARTS as usize + 1));
    assert!(!complete_list_ok(0));
}

/// A request body of `frames` (each of so many bytes after its pause), then its end, or silence
/// for good: what a client sends, for the tests of the cut the front puts around every body.
fn sent(
    frames: Vec<(std::time::Duration, usize)>,
    then_silent: bool,
) -> impl http_body::Body<Data = Bytes, Error = std::convert::Infallible> + Send + Sync + Unpin + 'static
{
    use futures::future::Either;
    let frames = futures::stream::unfold(frames.into_iter(), |mut left| async move {
        let (pause, len) = left.next()?;
        tokio::time::sleep(pause).await;
        let frame = http_body::Frame::data(Bytes::from(vec![b'x'; len]));
        Some((Ok::<_, std::convert::Infallible>(frame), left))
    });
    let end = if then_silent {
        Either::Left(futures::stream::pending())
    } else {
        Either::Right(futures::stream::empty())
    };
    http_body_util::StreamBody::new(Box::pin(frames.chain(end)))
}

/// REVIEW28 B6-1 / X-DELTA-NODE-DATA-23: a body that sends nothing for the idle time ends with a
/// timeout, through the guard the front puts around every request body ([`guard_body`]) and the
/// mapping a handler reads it by ([`AzlinS3::body_stream`]): `BodyTimeout`, the answer
/// `RequestTimeout`. It stays ended, the flag says why, and the cut is counted. A body that keeps
/// sending is never cut. (The wiring tests of both B6-1 limits: with the pace removed from
/// `body_stream` this fails.)
#[tokio::test(start_paused = true)]
async fn a_body_that_sends_nothing_for_the_idle_time_ends_with_a_timeout() {
    use std::time::Duration;
    let before = limits::BODY_CUTS.count(Over::Idle);
    let (body, flag) = guard_body(sent(Vec::new(), true), limits::S3_BODY);
    let started = tokio::time::Instant::now();
    let mut s = AzlinS3::body_stream(Some(StreamingBlob::from(body)));
    let first = s.next().await;
    assert!(
        matches!(first, Some(Err(NodeError::BodyTimeout))),
        "{first:?}"
    );
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_secs(60) && waited <= Duration::from_secs(63),
        "cut after {waited:?}"
    );
    assert!(s.next().await.is_none(), "a timeout ends the body");
    assert!(s.next().await.is_none(), "for good");
    assert_eq!(flag.get(), Some(Over::Idle));
    assert!(limits::BODY_CUTS.count(Over::Idle) > before, "counted");
    // a body that keeps sending is never cut: 16 KiB a second, then the end
    let steady = sent(vec![(Duration::from_secs(1), 16 * 1024); 5], false);
    let (body, flag) = guard_body(steady, limits::S3_BODY);
    let got: Vec<_> = AzlinS3::body_stream(Some(StreamingBlob::from(body)))
        .collect()
        .await;
    assert_eq!(got.len(), 5);
    assert!(got.iter().all(Result::is_ok), "{got:?}");
    assert_eq!(flag.get(), None);
}

/// REVIEW28 B6-1: the idle limit lets a body through that sends a byte a minute, for a day, and
/// four such uploads held every write slot of a node. One that moves under 8 KiB/s is cut by the
/// floor and told it was too slow - not that it sent nothing (X-DELTA-NODE-DATA-22) - one that
/// flows is not cut. Through the guard and the mapping a PUT's handler reads the body by.
#[tokio::test(start_paused = true)]
async fn a_request_body_that_crawls_is_cut_while_one_that_flows_is_not() {
    use std::time::Duration;
    let before = limits::BODY_CUTS.count(Over::TooSlow);
    // a byte every 59 s: the idle limit (60 s) never fires, the floor does
    let crawl = sent(vec![(Duration::from_secs(59), 1); 100], false);
    let (body, flag) = guard_body(crawl, limits::S3_BODY);
    let mut s = AzlinS3::body_stream(Some(StreamingBlob::from(body)));
    let mut passed = 0;
    let cut = loop {
        match s.next().await {
            Some(Ok(_)) => passed += 1,
            other => break other,
        }
    };
    assert!(
        matches!(cut, Some(Err(NodeError::BodyTooSlow))),
        "{cut:?} after {passed} pieces"
    );
    assert!(
        (2..=4).contains(&passed),
        "the grace, then the window: {passed}"
    );
    assert!(s.next().await.is_none(), "a cut body stays cut");
    assert_eq!(flag.get(), Some(Over::TooSlow));
    assert!(limits::BODY_CUTS.count(Over::TooSlow) > before, "counted");
    // 480 KiB every 30 s is twice the floor: never cut
    let flow = sent(vec![(Duration::from_secs(30), 480 * 1024); 10], false);
    let (body, flag) = guard_body(flow, limits::S3_BODY);
    let all: Vec<_> = AzlinS3::body_stream(Some(StreamingBlob::from(body)))
        .collect()
        .await;
    assert_eq!(all.len(), 10);
    assert!(all.iter().all(Result::is_ok), "{all:?}");
    assert_eq!(flag.get(), None);
}

/// REVIEW28 B6-1: a GET whose client takes a 64 KiB piece every 50 s is cut at the end of its first
/// window while the node's read streams are short, and not while the node has one free.
#[tokio::test(start_paused = true)]
async fn a_slow_reader_is_cut_only_while_the_node_s_read_streams_are_short() {
    use std::time::Duration;
    let pool: &'static limits::WriteSlots = Box::leak(Box::new(limits::WriteSlots::new(2)));
    for other_holds_one in [true, false] {
        let mine = pool.acquire("d-a").await.expect("a slot");
        let other = if other_holds_one {
            pool.acquire("d-b").await
        } else {
            None
        };
        let (tx, rx) = tokio::sync::mpsc::channel(2);
        let before = limits::GET_CUTS.count(Over::TooSlow);
        let mut body = RecvStream::new(None, rx, None, mine, pool);
        let mut cut_at = None;
        for n in 1..=4u32 {
            tokio::time::sleep(Duration::from_secs(50)).await;
            tx.send(Ok(Bytes::from(vec![0u8; 64 * 1024])))
                .await
                .unwrap();
            match body.next().await {
                Some(Ok(_)) => {}
                Some(Err(_)) => {
                    cut_at = Some(n);
                    break;
                }
                None => panic!("the body ended at piece {n}"),
            }
        }
        if other_holds_one {
            assert_eq!(
                cut_at,
                Some(2),
                "pool full: cut at the first piece after the window (100 s)"
            );
            assert!(body.next().await.is_none(), "a cut body stays cut");
            assert!(
                limits::GET_CUTS.count(Over::TooSlow) > before,
                "the cut is counted"
            );
        } else {
            assert_eq!(
                cut_at, None,
                "a free read stream: a slow reader is left alone"
            );
            assert_eq!(limits::GET_CUTS.count(Over::TooSlow), before);
        }
        drop(body);
        drop(other);
    }
}

/// X-DELTA-NODE-DATA-22: the time the node takes to read a piece is not the client's. A node whose
/// disks are busy with a repair needs 50 s a piece, and a client that takes each piece at once is
/// not slow; judged by the wall clock it was under 64 KiB/s from the second piece on and, the
/// pool being short, was cut - and came back for the same range, adding to the load.
#[tokio::test(start_paused = true)]
async fn the_time_the_node_takes_to_read_a_piece_is_not_the_client_s() {
    use std::time::Duration;
    let pool: &'static limits::WriteSlots = Box::leak(Box::new(limits::WriteSlots::new(2)));
    let mine = pool.acquire("d-a").await.expect("a slot");
    let _other = pool.acquire("d-b").await.expect("the pool is short");
    let (tx, rx) = tokio::sync::mpsc::channel(2);
    let mut body = RecvStream::new(None, rx, None, mine, pool);
    let node = tokio::spawn(async move {
        for _ in 0..6 {
            tokio::time::sleep(Duration::from_secs(50)).await;
            if tx
                .send(Ok(Bytes::from(vec![0u8; 64 * 1024])))
                .await
                .is_err()
            {
                return;
            }
        }
    });
    let mut got = 0;
    while let Some(piece) = body.next().await {
        assert!(
            piece.is_ok(),
            "a client that takes every piece at once is not slow: {piece:?}"
        );
        got += 1;
    }
    assert_eq!(got, 6);
    node.await.unwrap();
}

/// A body read to its end can be drained again: a PUT reads the body to its end, its last chunk's
/// write fails (the node is cut off), and the error path drains the rest of the body (the chaos
/// scenario partition-leader aborted the node there: "Unfold must not be polled after it returned
/// Poll::Ready(None)"). A cut body is over for good too.
#[tokio::test(start_paused = true)]
async fn a_body_read_to_its_end_can_be_drained_again() {
    use std::time::Duration;
    let one = sent(vec![(Duration::ZERO, 1)], false);
    let (body, _) = guard_body(one, limits::S3_BODY);
    let mut s = AzlinS3::body_stream(Some(StreamingBlob::from(body)));
    assert!(matches!(s.next().await, Some(Ok(_))));
    assert!(s.next().await.is_none(), "the end");
    assert!(s.next().await.is_none(), "and the end again");
    let (body, _) = guard_body(sent(Vec::new(), true), limits::S3_BODY);
    let mut s = AzlinS3::body_stream(Some(StreamingBlob::from(body)));
    assert!(matches!(s.next().await, Some(Err(NodeError::BodyTimeout))));
    assert!(s.next().await.is_none(), "a timeout ends the body");
    assert!(s.next().await.is_none(), "for good");
}

/// A body the front cut is what it was cut for, wherever in the chain of sources the cut sits:
/// s3s wraps the error of the body under an aws-chunked stream's own, and a size limit it raises
/// itself is `TooLarge` too.
#[test]
fn a_cut_body_is_what_it_was_cut_for_however_deep_s3s_wrapped_its_error() {
    #[derive(Debug)]
    struct Wrapped(Box<dyn std::error::Error + Send + Sync>);
    impl std::fmt::Display for Wrapped {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "wrapped: {}", self.0)
        }
    }
    impl std::error::Error for Wrapped {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            Some(self.0.as_ref())
        }
    }
    for deep in [false, true] {
        let boxed = |e: Box<dyn std::error::Error + Send + Sync>| -> Box<dyn std::error::Error + Send + Sync> {
            if deep {
                Box::new(Wrapped(Box::new(Wrapped(e))))
            } else {
                e
            }
        };
        let cut = |over| boxed(Box::new(Cut::Over(over)));
        assert!(matches!(
            body_error(cut(Over::Idle)),
            NodeError::BodyTimeout
        ));
        assert!(matches!(
            body_error(cut(Over::TooSlow)),
            NodeError::BodyTooSlow
        ));
        assert!(matches!(body_error(cut(Over::TooBig)), NodeError::TooLarge));
        assert!(matches!(body_error(cut(Over::Total)), NodeError::Body(_)));
        let broke = boxed(Box::new(Cut::Body("connection reset".into())));
        assert!(matches!(body_error(broke), NodeError::Body(m) if m.contains("connection reset")));
        let limit = boxed(Box::new(s3s::BodySizeLimitExceeded { size: 9, limit: 8 }));
        assert!(matches!(body_error(limit), NodeError::TooLarge));
        let other = boxed("a broken pipe".into());
        assert!(matches!(body_error(other), NodeError::Body(m) if m.contains("a broken pipe")));
    }
}

/// X-DELTA-NODE-DATA-22: a body that moved too slowly is not told it sent nothing, and the floor
/// it is told is the budget's.
#[test]
fn a_body_that_was_too_slow_is_not_told_it_sent_nothing() {
    let slow = errors::from_node(NodeError::BodyTooSlow, &[], "rid-1");
    let idle = errors::from_node(NodeError::BodyTimeout, &[], "rid-1");
    assert_eq!(slow.code(), &S3ErrorCode::RequestTimeout);
    assert_eq!(idle.code(), &S3ErrorCode::RequestTimeout);
    let slow_words = slow.message().unwrap_or("");
    let idle_words = idle.message().unwrap_or("");
    assert!(idle_words.contains("sent nothing"), "{idle_words}");
    assert!(
        slow_words.contains("too slowly") && !slow_words.contains("sent nothing"),
        "{slow_words}"
    );
    let floor = format!("{} KiB/s", limits::BODY_FLOOR.get() / 1024);
    assert!(slow_words.contains(&floor), "{slow_words}: {floor}");
}

/// X-AR4-14: where s3s was reading the body when it was cut (an XML body: DeleteObjects), s3s
/// answers 500 for the error it met, and the front answers the cut's words instead, the status of
/// `RequestTimeout`; an answer that is no server error is the handler's own, and so is any answer
/// to a body that was not cut.
#[tokio::test(start_paused = true)]
async fn the_answer_to_a_cut_body_is_the_cut_s_not_a_server_error() {
    let response = |status: u16| -> Result<s3s::HttpResponse, s3s::HttpError> {
        let mut r = http::Response::new(s3s::Body::empty());
        *r.status_mut() = http::StatusCode::from_u16(status).unwrap();
        Ok(r)
    };
    let (body, cut) = guard_body(sent(Vec::new(), true), limits::S3_BODY);
    assert!(matches!(
        StreamingBlob::from(body).next().await,
        Some(Err(_))
    ));
    assert_eq!(cut.get(), Some(Over::Idle));
    let told = cut_answer(response(500), &cut).expect("an answer");
    assert_eq!(told.status(), http::StatusCode::BAD_REQUEST);
    let text = http_body_util::BodyExt::collect(told.into_body())
        .await
        .unwrap()
        .to_bytes();
    let text = String::from_utf8_lossy(&text);
    assert!(text.contains("<Code>RequestTimeout</Code>"), "{text}");
    assert!(text.contains("sent nothing"), "{text}");
    for status in [200, 400, 403, 404] {
        let kept = cut_answer(response(status), &cut).expect("an answer");
        assert_eq!(kept.status().as_u16(), status, "the handler's own answer");
    }
    let kept = cut_answer(response(500), &CutFlag::default()).expect("an answer");
    assert_eq!(kept.status().as_u16(), 500, "a body that was not cut");
}

#[test]
fn a_copy_never_serves_a_reported_object_again_under_a_new_key() {
    let block = azlin_proto::control::LinkBlock {
        id: 1,
        bucket: "drive-a".into(),
        link_id: None,
        object_key: Some("data/ab/reported".into()),
        reason: "report".into(),
        report_id: Some(7),
        created_at: 1_791_255_600,
        lifted_at: None,
    };
    let blocks = vec![block.clone()];
    let refusal = |granted, key| auth::copy_source_refusal(granted, &blocks, "drive-a", key);
    assert_eq!(
        refusal(None, "data/ab/reported"),
        Some(auth::SourceRefusal::LinkBlocked)
    );
    assert_eq!(refusal(None, "data/ab/other"), None);
    assert_eq!(
        refusal(Some("photos/"), "data/ab/other"),
        Some(auth::SourceRefusal::OutsidePrefix)
    );
    // a lifted block, or one of another bucket, refuses nothing
    let lifted = vec![azlin_proto::control::LinkBlock {
        lifted_at: Some(1_791_300_000),
        ..block.clone()
    }];
    assert_eq!(
        auth::copy_source_refusal(None, &lifted, "drive-a", "data/ab/reported"),
        None
    );
    assert_eq!(
        auth::copy_source_refusal(None, &blocks, "drive-b", "data/ab/reported"),
        None
    );
}

#[test]
fn an_unverified_key_of_an_unknown_generation_forces_at_most_one_control_poll_per_window() {
    let last = std::sync::atomic::AtomicI64::new(0);
    let t = 1_791_255_600;
    assert!(auth::take_poll_turn(&last, t, 10));
    assert!(!auth::take_poll_turn(&last, t, 10), "the same second");
    assert!(!auth::take_poll_turn(&last, t + 9, 10));
    assert!(auth::take_poll_turn(&last, t + 10, 10), "the next window");
    assert!(
        !auth::take_poll_turn(&last, t + 3, 10),
        "a clock step back polls nothing"
    );
}

#[test]
fn a_body_s_digests_are_checked_the_same_for_a_put_and_a_part() {
    // md5 and sha256 of "hello"
    let md5 = "5d41402abc4b2a76b9719d911017c592";
    let sha = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
    let md5_b64 = "XUFAKrxLKna5cZ2REBfFkg==";
    let code = |sha_h: Option<&str>, md5_h: Option<&str>| {
        digest_mismatch(sha_h, md5_h, md5, sha).map(|(c, _)| c.as_str().to_string())
    };
    assert_eq!(code(None, None), None);
    assert_eq!(code(Some(sha), Some(md5_b64)), None);
    assert_eq!(
        code(Some(&sha.to_uppercase()), None),
        None,
        "hex in any case"
    );
    assert_eq!(code(Some("UNSIGNED-PAYLOAD"), None), None, "not a hash");
    assert_eq!(
        code(Some(&"0".repeat(64)), None).as_deref(),
        Some("XAmzContentSHA256Mismatch")
    );
    assert_eq!(
        code(None, Some("AAAAAAAAAAAAAAAAAAAAAA==")).as_deref(),
        Some("BadDigest"),
        "a well-formed MD5 of other bytes"
    );
    assert_eq!(
        code(None, Some("not base64!")).as_deref(),
        Some("InvalidDigest"),
        "a malformed Content-MD5 is AWS's InvalidDigest"
    );
    assert_eq!(
        code(None, Some("aGVsbG8=")).as_deref(),
        Some("InvalidDigest"),
        "base64, but not 16 bytes"
    );
}

#[test]
fn a_multipart_object_is_held_to_5_tb_like_any_other() {
    let part = |number, size| azlin_proto::raft::PartMeta {
        number,
        size: azlin_proto::units::ByteSize::new(size),
        etag: format!("e{number}"),
        chunks: Vec::new(),
        at: 0,
    };
    let five_gib = 5u64 << 30;
    let up = UploadMeta {
        key: "big.bin".into(),
        content_type: None,
        user_meta: Vec::new(),
        created_at: 0,
        parts: (1..=MAX_PARTS).map(|n| part(n, five_gib)).collect(),
    };
    let named = |n: u32| -> Vec<(u32, String)> { (1..=n).map(|i| (i, format!("e{i}"))).collect() };
    assert!(
        !complete_too_large(&up, &named(1000)),
        "1,000 x 5 GiB = 5,000 GiB"
    );
    assert!(complete_too_large(&up, &named(1025)), "past 5 TiB");
    assert!(complete_too_large(&up, &named(MAX_PARTS)), "50 TB");
    // a part that was never uploaded adds nothing
    let missing = vec![(MAX_PARTS + 7, "x".to_string())];
    assert!(!complete_too_large(&up, &missing));
}

#[test]
fn user_metadata_over_2_kib_is_refused_as_aws_does() {
    let m = |k: &str, v: String| -> Option<Metadata> {
        Some([(k.to_string(), v)].into_iter().collect())
    };
    assert!(!meta_too_large(&None));
    assert!(!meta_too_large(&m("note", "x".repeat(2000))));
    assert!(
        meta_too_large(&m("note", "x".repeat(2045))),
        "name and value over 2048 bytes"
    );
}

#[test]
fn a_body_over_the_size_limit_is_entity_too_large_not_an_incomplete_body() {
    let e: Box<dyn std::error::Error + Send + Sync> =
        Box::new(s3s::BodySizeLimitExceeded { size: 10, limit: 5 });
    assert!(matches!(body_error(e), NodeError::TooLarge));
    let e: Box<dyn std::error::Error + Send + Sync> = "connection reset".into();
    assert!(matches!(body_error(e), NodeError::Body(_)));
}

#[test]
fn a_quota_check_never_overflows_and_a_zero_quota_holds_nothing() {
    // as control::row_bucket reads the column: below zero is 0
    let quota = |q: i64| {
        QuotaCheck::of_quota(Some(
            azlin_proto::units::ByteSize::from_i64(q).unwrap_or_default(),
        ))
    };
    assert!(quota(100).refuses(u64::MAX - 1, 10, 0));
    assert!(quota(100).refuses(95, 10, 0));
    assert!(!quota(100).refuses(10, 10, 0));
    assert!(
        !quota(100).refuses(95, 10, 5),
        "the replaced version's bytes are freed"
    );
    assert!(quota(0).refuses(0, 1, 0), "0 is no room, not no quota");
    assert!(quota(-1).refuses(0, 1, 0));
    assert!(
        QuotaCheck::of_quota(None).refuses(0, 1, 0),
        "an unknown bucket has no room"
    );
    let restore = QuotaCheck::Exempt(azlin_proto::raft::ExemptReason::OffsiteRestore);
    assert!(!restore.refuses(u64::MAX, u64::MAX, 0));
}

/// An expired session and a device removed from the drive are told apart in `x-azlin-error`:
/// the first only needs a refresh, the second a new sign-in. Each code keeps the S3 code an S3
/// client knows for it.
#[test]
fn an_expired_session_and_a_removed_device_are_named_apart() {
    use azlin_proto::creds::CredError;
    assert_eq!(
        auth::cred_refusal(&CredError::Expired),
        Some(AzlinError::SessionExpired)
    );
    assert_eq!(
        auth::cred_refusal(&CredError::Epoch),
        Some(AzlinError::SessionExpired)
    );
    assert_eq!(
        auth::cred_refusal(&CredError::Revoked),
        Some(AzlinError::CredentialsRevoked)
    );
    assert_eq!(auth::cred_refusal(&CredError::Signature), None);
    for (code, name, s3) in [
        (
            AzlinError::SessionExpired,
            "session_expired",
            (403, "ExpiredToken"),
        ),
        (
            AzlinError::ClockSkew,
            "clock_skew",
            (403, "RequestTimeTooSkewed"),
        ),
    ] {
        assert_eq!(code.as_str(), name);
        assert_eq!(AzlinError::parse(name), Some(code));
        assert_eq!(code.s3(), s3);
    }
}

/// A node whose `nodes` row is gone (replaced by `server add --replace` or `node replace`) is
/// fenced: every S3 request is refused before credentials are even looked at, so a lost server
/// that comes back can never serve, or take writes for, the block its replacement now holds.
///
/// REVIEW28 B6-TS8: the order - the fence before the credentials - was checked here by comparing
/// byte offsets in the text of auth.rs. It is run through the real hooks now, in `auth_tests.rs`:
/// `b6_ts8_a_fenced_node_refuses_before_it_looks_at_credentials` (an anonymous request is told
/// 503 by a fenced node and 403 by a registered one) and
/// `auth_a_removed_node_refuses_a_valid_request_and_serves_it_once_registered`.
#[test]
fn a_fenced_node_refuses_every_s3_request_before_looking_at_credentials() {
    let refused = auth::fence(true, "r1").expect_err("fenced");
    assert_eq!(refused.code(), &s3s::S3ErrorCode::ServiceUnavailable);
    assert!(auth::fence(false, "r1").is_ok());
}

/// A write with read-only credentials on a bucket that takes writes: a drive member's credentials
/// were minted while the drive was read-only (unpaid until its payment arrived), so they are
/// stale - the client refreshes them and sends again - instead of a refusal the app can only show.
/// An access link's or a long-lived key's read-only credential is refused as it was.
#[test]
fn read_only_credentials_of_a_member_on_a_writable_bucket_are_stale() {
    let caller = |prefix: Option<&str>, member: Option<&str>| auth::Caller {
        principal: Some(azlin_proto::creds::new_principal(
            1,
            1_791_255_600,
            "d_x",
            "d-x",
            azlin_proto::creds::Perms::Ro,
            prefix.map(String::from),
            member.map(String::from),
        )),
        bucket: "d-x".into(),
        perms: azlin_proto::creds::Perms::Ro,
        key: "AZT".into(),
        folder: None,
    };
    assert_eq!(
        auth::stale_credentials_refusal(&caller(None, Some("owner"))),
        Some(AzlinError::CredentialsStale)
    );
    assert_eq!(AzlinError::CredentialsStale.as_str(), "credentials_stale");
    assert_eq!(AzlinError::CredentialsStale.s3(), (403, "AccessDenied"));
    assert_eq!(
        auth::stale_credentials_refusal(&caller(Some("shared/"), Some("owner"))),
        None
    );
    assert_eq!(
        auth::stale_credentials_refusal(&caller(None, Some("ctl:ops"))),
        None
    );
    assert_eq!(auth::stale_credentials_refusal(&caller(None, None)), None);
    let long_lived = auth::Caller {
        principal: None,
        bucket: "d-x".into(),
        perms: azlin_proto::creds::Perms::Ro,
        key: "AZT".into(),
        folder: None,
    };
    assert_eq!(auth::stale_credentials_refusal(&long_lived), None);
}

/// A read-only bucket says why: a payment that did not come, someone's use of the recovery code
/// (the owner's devices must see that warning, not "your payment"), or the operator.
#[test]
fn a_write_to_a_read_only_bucket_is_refused_with_the_code_of_its_reason() {
    use azlin_proto::control::ReadOnlyWhy;
    assert_eq!(
        auth::read_only_refusal(ReadOnlyWhy::Unpaid).0,
        AzlinError::ReadOnlyUnpaid
    );
    assert_eq!(
        auth::read_only_refusal(ReadOnlyWhy::LockdownPending).0,
        AzlinError::ReadOnlyLockdown
    );
    assert_eq!(
        auth::read_only_refusal(ReadOnlyWhy::Operator).0,
        AzlinError::ReadOnlyOperator
    );
    let e = errors::azlin(
        auth::read_only_refusal(ReadOnlyWhy::LockdownPending).0,
        "frozen",
        &[],
        "n1-1",
    );
    let h = e.headers().cloned().unwrap_or_default();
    assert_eq!(h.get("x-azlin-error").unwrap(), "read_only_lockdown");
    assert_eq!(e.status_code().map(|s| s.as_u16()), Some(403));
}

/// A locked drive (unpaid past its read-only time) serves nothing to its own devices, its links
/// or a long-lived key - no read, no listing, no write - while the operator's credential reads
/// its files out to offline storage and writes them back in.
#[test]
fn a_locked_bucket_serves_nothing_but_the_operator_who_moves_its_files() {
    use auth::WriteGate;
    use azlin_proto::control::ReadOnlyWhy;
    let locked = Some(ReadOnlyWhy::Archived);
    assert_eq!(auth::archived_refusal(locked, false), Some(auth::ARCHIVED));
    assert_eq!(
        auth::archived_refusal(locked, true),
        None,
        "the operator moves its files"
    );
    // every other read-only reason still reads
    for why in [
        ReadOnlyWhy::Unpaid,
        ReadOnlyWhy::LockdownPending,
        ReadOnlyWhy::Operator,
        ReadOnlyWhy::Unknown,
    ] {
        assert_eq!(auth::archived_refusal(Some(why), false), None, "{why:?}");
    }
    assert_eq!(auth::archived_refusal(None, false), None);
    // the operator's writes bring the files back; nobody else's pass the gate
    assert_eq!(auth::gate_reason(locked, true), None);
    assert_eq!(auth::gate_reason(locked, false), locked);
    assert_eq!(
        auth::write_gate("PutObject", auth::gate_reason(locked, false), None, 0),
        WriteGate::ReadOnly(ReadOnlyWhy::Archived)
    );
    assert_eq!(
        auth::read_only_refusal(ReadOnlyWhy::Archived).0,
        AzlinError::DriveArchived
    );
    let e = errors::azlin(AzlinError::DriveArchived, auth::ARCHIVED, &[], "n1-1");
    let h = e.headers().cloned().unwrap_or_default();
    assert_eq!(h.get("x-azlin-error").unwrap(), "drive_archived");
    assert_eq!(e.status_code().map(|s| s.as_u16()), Some(403));
}

/// The old copy of a moved bucket serves reads and lists to everyone, and takes the clean-up
/// deletes from the operator's credential only (a move's `ctl:move`). A client that has not
/// refreshed and deletes there deleted from the old copy alone: the delete never reached the new
/// block and the file came back (ST-20, ENTERPRISE27 n28). It is told the bucket moved instead
/// and deletes on the new block.
#[test]
fn the_old_copy_of_a_moved_bucket_takes_deletes_from_the_operator_only() {
    for op in ["DeleteObject", "DeleteObjects", "AbortMultipartUpload"] {
        assert!(auth::moved_copy_refuses(op, false), "{op} from a client");
        assert!(
            !auth::moved_copy_refuses(op, true),
            "{op} from the operator"
        );
    }
    for op in [
        "PutObject",
        "PostObject",
        "CopyObject",
        "CreateMultipartUpload",
        "UploadPart",
        "CompleteMultipartUpload",
        "PutObjectTagging",
        "DeleteObjectTagging",
    ] {
        assert!(auth::moved_copy_refuses(op, false), "{op} from a client");
        assert!(auth::moved_copy_refuses(op, true), "{op} from the operator");
    }
    for op in ["GetObject", "HeadObject", "ListObjectsV2", "ListParts"] {
        assert!(!auth::moved_copy_refuses(op, false), "{op} reads");
    }
}

/// An unpaid drive takes no new data, but its owner still deletes (rule V7): DeleteObject (a
/// version too, the same operation), DeleteObjects and a multipart abort pass, every other write
/// keeps its reason's code. The owner's credential, minted read-only while the drive is unpaid,
/// may delete there. An operator's freeze (`azctl bucket set --read-only`, a bucket move's final
/// pass) takes its owner's deletes the same way (RODEL25, OD21: the move's sweep deletes on the
/// new block what was deleted meanwhile). A lockdown pauses deletes with what is left of the
/// pause.
#[test]
fn an_unpaid_or_operator_frozen_drive_still_takes_its_owners_deletes_but_a_lockdown_pauses_them() {
    use auth::WriteGate;
    use azlin_proto::control::ReadOnlyWhy;
    let now = 1_791_255_600;
    let deletes = ["DeleteObject", "DeleteObjects", "AbortMultipartUpload"];
    let writes = [
        "PutObject",
        "PostObject",
        "CopyObject",
        "CreateMultipartUpload",
        "UploadPart",
        "UploadPartCopy",
        "CompleteMultipartUpload",
        "PutObjectTagging",
        "DeleteObjectTagging",
    ];
    let unpaid = Some(ReadOnlyWhy::Unpaid);
    for op in deletes {
        assert_eq!(
            auth::write_gate(op, unpaid, None, now),
            WriteGate::Open,
            "{op}"
        );
    }
    for op in writes {
        assert_eq!(
            auth::write_gate(op, unpaid, None, now),
            WriteGate::ReadOnly(ReadOnlyWhy::Unpaid),
            "{op}"
        );
    }
    // an operator's freeze: deletes pass, every other write keeps read_only_operator
    let frozen = Some(ReadOnlyWhy::Operator);
    for op in deletes {
        assert_eq!(
            auth::write_gate(op, frozen, None, now),
            WriteGate::Open,
            "{op} on an operator-frozen drive"
        );
    }
    for op in writes {
        assert_eq!(
            auth::write_gate(op, frozen, None, now),
            WriteGate::ReadOnly(ReadOnlyWhy::Operator),
            "{op} on an operator-frozen drive"
        );
    }
    // a reason this build does not know holds everything
    for op in deletes.iter().chain(writes.iter()) {
        assert_eq!(
            auth::write_gate(op, Some(ReadOnlyWhy::Unknown), None, now),
            WriteGate::ReadOnly(ReadOnlyWhy::Unknown),
            "{op}"
        );
    }
    // an operator's freeze of a drive in a lockdown's pause: the pause holds its deletes
    assert_eq!(
        auth::write_gate("DeleteObject", frozen, Some(now + 3_600), now),
        WriteGate::DeletePaused(3_600)
    );
    // a lockdown: deletes wait out the pause, writes are frozen with read_only_lockdown
    let lockdown = Some(ReadOnlyWhy::LockdownPending);
    let until = Some(now + 3_600);
    for op in ["DeleteObject", "DeleteObjects"] {
        assert_eq!(
            auth::write_gate(op, lockdown, until, now),
            WriteGate::DeletePaused(3_600),
            "{op}"
        );
    }
    assert_eq!(
        auth::write_gate("PutObject", lockdown, until, now),
        WriteGate::ReadOnly(ReadOnlyWhy::LockdownPending)
    );
    // a lockdown's freeze that outlasts its pause still deletes nothing
    assert_eq!(
        auth::write_gate("DeleteObject", lockdown, Some(now - 1), now),
        WriteGate::ReadOnly(ReadOnlyWhy::LockdownPending)
    );
    // a writable bucket: open, and a pause holds its deletes alone
    assert_eq!(
        auth::write_gate("PutObject", None, None, now),
        WriteGate::Open
    );
    assert_eq!(
        auth::write_gate("DeleteObject", None, None, now),
        WriteGate::Open
    );
    assert_eq!(
        auth::write_gate("DeleteObject", None, until, now),
        WriteGate::DeletePaused(3_600)
    );
    assert_eq!(
        auth::write_gate("PutObject", None, until, now),
        WriteGate::Open
    );

    // the owner's read-only credential deletes on the unpaid drive, nowhere else, nothing else
    let caller = |prefix: Option<&str>, member: Option<&str>| auth::Caller {
        principal: Some(azlin_proto::creds::new_principal(
            1,
            now,
            "d_x",
            "d-x",
            azlin_proto::creds::Perms::Ro,
            prefix.map(String::from),
            member.map(String::from),
        )),
        bucket: "d-x".into(),
        perms: azlin_proto::creds::Perms::Ro,
        key: "AZT".into(),
        folder: None,
    };
    let owner = caller(None, Some("owner"));
    for op in deletes {
        assert!(auth::read_only_owner_deletes(op, unpaid, &owner), "{op}");
    }
    assert!(!auth::read_only_owner_deletes("PutObject", unpaid, &owner));
    assert!(!auth::read_only_owner_deletes("DeleteObject", None, &owner));
    assert!(!auth::read_only_owner_deletes(
        "DeleteObject",
        lockdown,
        &owner
    ));
    // an unpaid drive the operator froze (a move's final pass) keeps its owner's
    // read-only credential deleting
    for op in deletes {
        assert!(
            auth::read_only_owner_deletes(op, frozen, &owner),
            "{op} on an operator-frozen drive"
        );
    }
    assert!(!auth::read_only_owner_deletes("PutObject", frozen, &owner));
    assert!(!auth::read_only_owner_deletes(
        "DeleteObject",
        Some(ReadOnlyWhy::Unknown),
        &owner
    ));
    let link = caller(Some("shared/"), Some("owner"));
    assert!(!auth::read_only_owner_deletes(
        "DeleteObject",
        unpaid,
        &link
    ));
    let operator = caller(None, Some("ctl:ops"));
    assert!(!auth::read_only_owner_deletes(
        "DeleteObject",
        unpaid,
        &operator
    ));
    let long_lived = auth::Caller {
        principal: None,
        bucket: "d-x".into(),
        perms: azlin_proto::creds::Perms::Ro,
        key: "AZT".into(),
        folder: None,
    };
    assert!(!auth::read_only_owner_deletes(
        "DeleteObject",
        unpaid,
        &long_lived
    ));
}

/// On an encrypted drive a delete is a commit of the drive's index (azul-storage `meta`): a new
/// pack and its idx, a new log entry and a larger manifest under `.azlin/meta/`, then the deletes
/// of the file's `data/` objects. A drive that keeps its owner's deletes but takes no writes
/// (unpaid, the operator's hold) takes these commits from the owner's devices while the drive's
/// stored bytes stay within INDEX_ALLOWANCE (64 MiB) of what it stored when it turned read-only,
/// each object at most INDEX_OBJECT_MAX (64 MiB). A `data/` object, the drive's keys, a share's
/// or a link's credential, a bucket move's freeze, a lockdown and a locked drive take none.
#[test]
fn an_unpaid_encrypted_drive_s_owner_commits_its_index_within_the_allowance_and_nothing_else() {
    use auth::WriteGate;
    use azlin_proto::control::{CredentialKind, DriveAccess, ReadOnlyWhy};
    use azlin_proto::creds::Perms;
    const MIB: u64 = 1 << 20;
    let now = 1_791_255_600;
    let caller = |prefix: Option<&str>, member: Option<&str>, perms: Perms| auth::Caller {
        principal: Some(azlin_proto::creds::new_principal(
            1,
            now,
            "d_x",
            "d-x",
            perms,
            prefix.map(String::from),
            member.map(String::from),
        )),
        bucket: "d-x".into(),
        perms,
        key: "AZT".into(),
        folder: None,
    };
    // a device's credential minted while the drive is unpaid is read-only: it commits all the same
    let owner = caller(None, Some("owner"), Perms::Ro);
    let member = caller(None, Some("m_laptop"), Perms::Rw);
    assert_eq!(
        auth::credential_kind(&owner),
        CredentialKind::MemberReadOnly
    );
    assert_eq!(
        auth::credential_kind(&member),
        CredentialKind::MemberReadWrite
    );
    let unpaid = Some(ReadOnlyWhy::Unpaid);
    let manifest = ".azlin/meta/manifest";
    let pack = ".azlin/meta/wal/5f0c1e.pack";
    let idx = ".azlin/meta/wal/5f0c1e.idx";
    let log = ".azlin/meta/log/0000000000000007-a1b2c3";
    // the index: everything under .azlin/meta/
    for key in [
        manifest,
        pack,
        idx,
        log,
        ".azlin/meta/checkpoints/0000000000000007",
        ".azlin/meta/leases/maintenance",
    ] {
        assert!(auth::is_index_key(key), "{key}");
        for op in ["PutObject", "CompleteMultipartUpload"] {
            for who in [&owner, &member] {
                assert!(
                    auth::index_commit(op, Some(key), unpaid, false, who),
                    "{op} {key}"
                );
            }
        }
    }
    // not the index: the drive's keys, drops, shares, period state, probe, file bytes
    for key in [
        ".azlin/meta/",
        ".azlin/keys/recovery.key",
        ".azlin/drop/0001",
        ".azlin/shares/s_1",
        ".azlin/period/v1",
        ".azlin/probe",
        ".azlin/metadata",
        "data/ab/0123456789abcdef0123456789abcdef",
    ] {
        assert!(!auth::is_index_key(key), "{key}");
        assert!(
            !auth::index_commit("PutObject", Some(key), unpaid, false, &owner),
            "{key}"
        );
    }
    // a data object is refused with the drive's reason
    assert_eq!(
        auth::write_gate("PutObject", unpaid, None, now),
        WriteGate::ReadOnly(ReadOnlyWhy::Unpaid)
    );
    // the contract's budget for the owner's commits on the unpaid drive
    let fits = |stored: u64, frozen: Option<u64>, replaced: u64, new: u64| {
        auth::index_put_fits(
            DriveAccess::ReadOnly(ReadOnlyWhy::Unpaid),
            CredentialKind::MemberReadOnly,
            pack,
            stored,
            frozen,
            replaced,
            new,
        )
    };
    // a delete's sequence on a drive that stored 900 MiB when it turned read-only: the pack and
    // its idx, the log entry, a manifest larger than the one it replaces, then the data's deletes
    let frozen = 900 * MIB;
    let mut stored = frozen;
    for (replaced, new) in [
        (0, 300 << 10),
        (0, 4 << 10),
        (0, 1 << 10),
        (12 << 10, 13 << 10),
    ] {
        assert!(
            fits(stored, Some(frozen), replaced, new),
            "{replaced} -> {new} at {stored}"
        );
        stored = stored + new - replaced;
    }
    for op in ["DeleteObject", "DeleteObjects"] {
        assert_eq!(auth::write_gate(op, unpaid, None, now), WriteGate::Open);
        assert!(auth::read_only_owner_deletes(op, unpaid, &owner), "{op}");
    }
    // filling past what it stored plus the allowance is refused; up to the line is taken
    let line = frozen + auth::INDEX_ALLOWANCE;
    assert!(fits(line - MIB, Some(frozen), 0, MIB));
    assert!(!fits(line - MIB, Some(frozen), 0, MIB + 1));
    assert!(fits(line, Some(frozen), 2 * MIB, 2 * MIB));
    assert!(!fits(line, Some(frozen), 2 * MIB, 2 * MIB + 1));
    // no object over INDEX_OBJECT_MAX, however much room is left
    assert!(fits(0, Some(frozen), 0, auth::INDEX_OBJECT_MAX));
    assert!(!fits(0, Some(frozen), 0, auth::INDEX_OBJECT_MAX + 1));
    assert_eq!(auth::INDEX_ALLOWANCE, 64 * MIB);
    assert_eq!(auth::INDEX_OBJECT_MAX, 64 * MIB);
    // nothing recorded yet when it turned read-only: nothing fits until the leader records it
    assert!(!fits(0, None, 0, 1));
    // the contract takes no share's commit, and none on a moving drive
    for (access, credential) in [
        (
            DriveAccess::ReadOnly(ReadOnlyWhy::Unpaid),
            CredentialKind::Share,
        ),
        (
            DriveAccess::ReadOnly(ReadOnlyWhy::Moving),
            CredentialKind::MemberReadWrite,
        ),
    ] {
        assert!(
            !auth::index_put_fits(access, credential, pack, frozen, Some(frozen), 0, 1),
            "{access:?} {credential:?}"
        );
    }
    // a share's credential (read-write or not), a link, the operator, a long-lived key: none
    let share = caller(None, Some("share:s_1"), Perms::Rw);
    let link = caller(Some("shared/"), Some("owner"), Perms::Ro);
    let operator = caller(None, Some("ctl:ops"), Perms::Rw);
    assert_eq!(auth::credential_kind(&share), CredentialKind::Share);
    assert_eq!(auth::credential_kind(&link), CredentialKind::Share);
    assert_eq!(auth::credential_kind(&operator), CredentialKind::Unknown);
    let long_lived = auth::Caller {
        principal: None,
        bucket: "d-x".into(),
        perms: Perms::Rw,
        key: "AZK".into(),
        folder: None,
    };
    for (who, c) in [
        ("share", &share),
        ("link", &link),
        ("operator", &operator),
        ("key", &long_lived),
    ] {
        assert!(
            !auth::index_commit("PutObject", Some(manifest), unpaid, false, c),
            "{who}"
        );
    }
    // the operator's hold takes them; a bucket move's freeze, a lockdown, a locked drive and a
    // reason this build does not know do not, and a writable drive needs no pass
    assert!(auth::index_commit(
        "PutObject",
        Some(manifest),
        Some(ReadOnlyWhy::Operator),
        false,
        &owner
    ));
    for read_only in [unpaid, Some(ReadOnlyWhy::Operator), None] {
        assert!(
            !auth::index_commit("PutObject", Some(manifest), read_only, true, &owner),
            "{read_only:?} in a move's freeze"
        );
    }
    for why in [
        ReadOnlyWhy::LockdownPending,
        ReadOnlyWhy::Archived,
        ReadOnlyWhy::Unknown,
    ] {
        assert!(
            !auth::index_commit("PutObject", Some(manifest), Some(why), false, &owner),
            "{why:?}"
        );
    }
    assert!(!auth::index_commit(
        "PutObject",
        Some(manifest),
        None,
        false,
        &owner
    ));
    // every other write to the index stays refused: a part or a copy stores bytes no commit names
    for op in [
        "CreateMultipartUpload",
        "UploadPart",
        "UploadPartCopy",
        "CopyObject",
        "PostObject",
        "PutObjectTagging",
    ] {
        assert!(
            !auth::index_commit(op, Some(pack), unpaid, false, &owner),
            "{op}"
        );
    }
}

/// Only the operator's credential (a bucket move's `ctl:move`) writes the mover's mark
/// (`x-amz-meta-azlin-moved`, any case): a client's PUT, copy or multipart upload that names it,
/// or copies it from a moved object, loses it, so the move's sweep never takes a client's write
/// for the mover's copy (OD21).
#[test]
fn only_the_operator_writes_the_mover_s_mark() {
    let pair = |k: &str, v: &str| (k.to_string(), v.to_string());
    let meta = vec![
        pair("azlin-moved", "1:1700000000:2"),
        pair("Azlin-Moved", "x"),
        // every name of the service's own (x-amz-meta-azlin-...), not only the mark
        pair("azlin-anything", "y"),
        pair("azl1-size", "42"),
        pair("azlinx", "z"),
    ];
    assert_eq!(
        own_meta(meta.clone(), false),
        vec![pair("azl1-size", "42"), pair("azlinx", "z")]
    );
    assert_eq!(
        own_meta(meta.clone(), true),
        meta,
        "the operator's move keeps it"
    );
    // the store keeps the contract's header without its x-amz-meta-
    assert_eq!(
        format!("x-amz-meta-{}", azlin_proto::raft::MOVED_META),
        azlin_proto::raft::MOVED_HEADER
    );
}

/// A PUT or CompleteMultipartUpload with `x-azlin-if-moved` is a bucket move's late write: from
/// the operator's credential it goes in a PutIfMoved, which replaces the key only while its
/// current version is the mover's copy (OD21); anyone else is refused; without the header the
/// write is proposed as it is.
#[test]
fn a_move_s_late_write_is_a_put_if_moved_and_the_operator_s_alone() {
    let put = RaftRequest::Put {
        bucket: "b".into(),
        key: "k".into(),
        meta: azlin_proto::raft::ObjectMeta::default(),
        if_match: None,
        if_none_match_any: false,
        quota: azlin_proto::raft::QuotaCheck::Enforce(azlin_proto::raft::StoredBytes(1)),
    };
    assert_eq!(
        moved_write(put.clone(), true, true),
        Ok(RaftRequest::PutIfMoved {
            inner: Box::new(put.clone())
        })
    );
    assert!(
        moved_write(put.clone(), true, false).is_err(),
        "not the operator"
    );
    assert_eq!(moved_write(put.clone(), false, false), Ok(put.clone()));
    assert_eq!(moved_write(put.clone(), false, true), Ok(put));
}

/// A bucket move's write freeze (its own knob, never the row's read-only reason) answers a write
/// 403 `read_only_moving`, the contract's reason for it (a move can take long; apps say so and
/// hold an encrypted drive's index commits); the owner's deletes go on (RODEL25), reads go on,
/// and the mover's operator credential is never held.
#[test]
fn a_move_s_freeze_holds_writes_but_not_deletes_reads_or_the_mover() {
    for op in [
        "PutObject",
        "CopyObject",
        "CreateMultipartUpload",
        "UploadPart",
        "CompleteMultipartUpload",
        "PutObjectTagging",
    ] {
        assert!(auth::move_freeze_refuses(op, false, true), "{op}");
        assert!(
            !auth::move_freeze_refuses(op, true, true),
            "{op}: the mover"
        );
        assert!(
            !auth::move_freeze_refuses(op, false, false),
            "{op}: no freeze"
        );
    }
    for op in [
        "DeleteObject",
        "DeleteObjects",
        "AbortMultipartUpload",
        "GetObject",
        "HeadObject",
        "ListObjectsV2",
    ] {
        assert!(!auth::move_freeze_refuses(op, false, true), "{op}");
    }
    let (code, why) = auth::read_only_refusal(azlin_proto::control::ReadOnlyWhy::Moving);
    assert_eq!((code, why), (AzlinError::ReadOnlyMoving, auth::MOVE_FROZEN));
    let e = errors::azlin(code, why, &[], "n1-1");
    let h = e.headers().cloned().unwrap_or_default();
    assert_eq!(h.get("x-azlin-error").unwrap(), "read_only_moving");
    assert_eq!(e.status_code().map(|s| s.as_u16()), Some(403));
    assert!(h.get("retry-after").is_none(), "{h:?}");
}

/// The S3 front decides by the contract's one table of drive states ([`DriveAccess::permits`]),
/// so the apps, which offer and send by the same table, never disagree with it: every read-only
/// reason's writes and deletes, a ban's and a closed drive's requests and links, a move's freeze.
#[test]
fn the_front_decides_by_the_contract_s_table_of_drive_states() {
    use auth::WriteGate;
    use azlin_proto::control::{BucketOp, DriveAccess, ReadOnlyWhy};
    let now = 1_791_255_600;
    let ops = [
        "GetObject",
        "HeadObject",
        "ListObjectsV2",
        "PutObject",
        "PostObject",
        "CopyObject",
        "CreateMultipartUpload",
        "UploadPart",
        "UploadPartCopy",
        "CompleteMultipartUpload",
        "PutObjectTagging",
        "DeleteObjectTagging",
        "DeleteObject",
        "DeleteObjects",
        "AbortMultipartUpload",
    ];
    assert_eq!(auth::bucket_op("DeleteObject"), BucketOp::Delete);
    assert_eq!(auth::bucket_op("AbortMultipartUpload"), BucketOp::Delete);
    assert_eq!(auth::bucket_op("PutObject"), BucketOp::Write);
    assert_eq!(auth::bucket_op("DeleteObjectTagging"), BucketOp::Write);
    assert_eq!(auth::bucket_op("GetObject"), BucketOp::Read);
    let reasons = ReadOnlyWhy::ALL.into_iter().chain([ReadOnlyWhy::Unknown]);
    for why in reasons {
        let access = DriveAccess::ReadOnly(why);
        for op in ops.iter().filter(|op| auth::is_write(op)) {
            let open = auth::write_gate(op, Some(why), None, now) == WriteGate::Open;
            assert_eq!(open, access.permits(auth::bucket_op(op)), "{why:?} {op}");
        }
        assert_eq!(
            auth::archived_refusal(Some(why), false).is_none(),
            access.permits(BucketOp::Read),
            "{why:?} reads"
        );
    }
    let until = Some(now + 3_600);
    for op in ops {
        let banned = auth::ban_refusal(until, op, false, false, now).is_none();
        assert_eq!(
            banned,
            DriveAccess::Banned.permits(auth::bucket_op(op)),
            "{op}"
        );
        let closed = auth::ban_refusal(Some(now), op, false, false, now).is_none();
        assert_eq!(
            closed,
            DriveAccess::Closed.permits(auth::bucket_op(op)),
            "{op}"
        );
        let linked = auth::ban_refusal(until, op, true, false, now).is_none();
        assert!(!linked, "{op}: a banned drive's links are dead");
        let moving = DriveAccess::ReadOnly(ReadOnlyWhy::Moving);
        assert_eq!(
            !auth::move_freeze_refuses(op, false, true),
            moving.permits(auth::bucket_op(op)),
            "{op} in a move's freeze"
        );
    }
}

/// TESTREVIEW27 s3/tests.rs:1020: the test above compares the front's gates with the same table
/// they are written with, so it pins nothing. Here each drive state's answer to reads, writes and
/// deletes is written out (the contract's words: an unpaid, an operator's or a moving drive takes
/// its owner's deletes but no writes; a pending lockdown takes neither; a locked drive serves
/// nothing; a banned one only reads within its grace and no links), with the code a refusal
/// carries: a change of the table or of a gate shows here.
#[test]
fn the_front_answers_each_drive_state_and_op_as_pinned() {
    use auth::WriteGate;
    use azlin_proto::control::ReadOnlyWhy;
    let now = 1_791_255_600;
    let reads = ["GetObject", "HeadObject", "ListObjectsV2"];
    let writes = [
        "PutObject",
        "CopyObject",
        "CreateMultipartUpload",
        "UploadPart",
        "CompleteMultipartUpload",
    ];
    let deletes = ["DeleteObject", "DeleteObjects", "AbortMultipartUpload"];
    // (reason, reads, writes, deletes, the code of a refused write)
    let table = [
        (
            ReadOnlyWhy::Unpaid,
            true,
            false,
            true,
            AzlinError::ReadOnlyUnpaid,
        ),
        (
            ReadOnlyWhy::Operator,
            true,
            false,
            true,
            AzlinError::ReadOnlyOperator,
        ),
        (
            ReadOnlyWhy::Moving,
            true,
            false,
            true,
            AzlinError::ReadOnlyMoving,
        ),
        (
            ReadOnlyWhy::LockdownPending,
            true,
            false,
            false,
            AzlinError::ReadOnlyLockdown,
        ),
        (
            ReadOnlyWhy::Unknown,
            true,
            false,
            false,
            AzlinError::ReadOnlyOperator,
        ),
        (
            ReadOnlyWhy::Archived,
            false,
            false,
            false,
            AzlinError::DriveArchived,
        ),
    ];
    for (why, read, write, delete, code) in table {
        for op in reads {
            assert_eq!(
                auth::archived_refusal(Some(why), false).is_none(),
                read,
                "{why:?} {op}"
            );
        }
        for (ops, open) in [(&writes[..], write), (&deletes[..], delete)] {
            for op in ops {
                match auth::write_gate(op, Some(why), None, now) {
                    WriteGate::Open => assert!(open, "{why:?} {op}: taken"),
                    WriteGate::ReadOnly(w) => {
                        assert!(!open, "{why:?} {op}: refused");
                        assert_eq!(auth::read_only_refusal(w).0, code, "{why:?} {op}");
                    }
                    other => panic!("{why:?} {op}: {other:?}"),
                }
            }
        }
        // the operator who moves a locked drive's files reads it
        if why == ReadOnlyWhy::Archived {
            assert!(auth::archived_refusal(Some(why), true).is_none());
        }
    }
    // a ban: within its grace reads only, no links; past it nothing; the operator always
    let grace = Some(now + 3_600);
    for op in reads {
        assert!(
            auth::ban_refusal(grace, op, false, false, now).is_none(),
            "banned {op}"
        );
        assert!(
            auth::ban_refusal(grace, op, true, false, now).is_some(),
            "banned link {op}"
        );
        assert!(
            auth::ban_refusal(Some(now), op, false, false, now).is_some(),
            "closed {op}"
        );
        assert!(
            auth::ban_refusal(Some(now), op, false, true, now).is_none(),
            "operator {op}"
        );
    }
    for op in writes.iter().chain(&deletes) {
        assert!(
            auth::ban_refusal(grace, op, false, false, now).is_some(),
            "banned {op}"
        );
        assert!(
            auth::ban_refusal(Some(now), op, false, false, now).is_some(),
            "closed {op}"
        );
    }
    // a move's freeze: the owner's deletes and reads go on, writes wait
    for op in reads.iter().chain(&deletes) {
        assert!(!auth::move_freeze_refuses(op, false, true), "frozen {op}");
    }
    for op in writes {
        assert!(auth::move_freeze_refuses(op, false, true), "frozen {op}");
        assert!(
            !auth::move_freeze_refuses(op, true, true),
            "the mover's {op}"
        );
    }
}

/// A lockdown's delete pause is `delete_paused` with the seconds it still holds in
/// `Retry-After` (a client waits it out instead of asking every five seconds for a day); before,
/// it was a plain AccessDenied the client could not tell from any other.
#[test]
fn the_delete_pause_answers_delete_paused_and_how_long_it_still_holds() {
    assert_eq!(
        auth::delete_pause_left(Some(1_000 + 86_400), 1_000),
        Some(86_400)
    );
    assert_eq!(auth::delete_pause_left(Some(1_000), 1_000), None);
    assert_eq!(auth::delete_pause_left(None, 1_000), None);
    let e = errors::azlin_after(
        AzlinError::DeletePaused,
        "paused",
        azlin_proto::units::Secs::hours(24),
        &[],
        "n1-2",
    );
    let h = e.headers().cloned().unwrap_or_default();
    assert_eq!(h.get("x-azlin-error").unwrap(), "delete_paused");
    assert_eq!(h.get("retry-after").unwrap(), "86400");
}

/// An app below the services' minimum is told so by a node too: 426 with `client_too_old` and
/// the contract to speak, before anything is read or written. A request without a hello (rclone
/// with a long-lived key, a browser on a presigned link) is no app and goes on.
#[test]
fn a_hello_below_the_minimum_is_answered_426_and_no_hello_goes_on() {
    let header = |v: &str| http::HeaderValue::from_str(v).unwrap();
    for old in ["azdrive/0.1", "azdrive/0.3.0; contract=0"] {
        let resp = client_too_old(Some(&header(old))).expect(old);
        assert_eq!(resp.status().as_u16(), 426, "{old}");
        assert_eq!(
            resp.headers().get("x-azlin-error").unwrap(),
            "client_too_old"
        );
        assert_eq!(
            resp.headers().get("x-azlin-min-contract").unwrap(),
            azlin_proto::errors::MIN_CONTRACT.to_string().as_str()
        );
    }
    let ours = format!(
        "azdrive/0.3.0; contract={}",
        azlin_proto::errors::MIN_CONTRACT
    );
    assert!(client_too_old(Some(&header(&ours))).is_none());
    assert!(client_too_old(None).is_none());
    assert_eq!(AzlinError::ClientTooOld.s3(), (426, "AzlinClientTooOld"));
}

/// A share's credential counts only while its signed grant is accepted and not revoked, for its
/// own bucket and prefix, and writes only through a read-write share (S14).
#[test]
fn a_share_s_credential_counts_only_with_its_live_grant() {
    use azlin_proto::control::ShareGrant;
    use azlin_proto::creds::{Perms, Principal};
    let grant = ShareGrant {
        id: "s1".into(),
        bucket: "d-x".into(),
        prefix: "shared/".into(),
        owner_drive: "d_x".into(),
        grantee_drive: "d_y".into(),
        perms: "rw".into(),
        cap_bytes: azlin_proto::units::ByteSize::new(1000),
        created_at: 1,
        accepted_at: Some(2),
        revoked_at: None,
    };
    let principal = |perms: Perms, prefix: Option<&str>| Principal {
        v: 1,
        drive: "d_x".into(),
        bucket: "d-x".into(),
        perms,
        prefix: prefix.map(String::from),
        member: Some("share:s1".into()),
        issued_at: 1,
        expires_at: 10,
        block_id: 1,
        epoch: 1,
        nonce: [0; 8],
    };
    let rw = principal(Perms::Rw, Some("shared/"));
    assert_eq!(auth::share_refusal(Some(&grant), &rw), None);
    assert!(auth::share_refusal(None, &rw).is_some(), "no grant");
    let revoked = ShareGrant {
        revoked_at: Some(3),
        ..grant.clone()
    };
    assert!(auth::share_refusal(Some(&revoked), &rw).is_some());
    let pending = ShareGrant {
        accepted_at: None,
        ..grant.clone()
    };
    assert!(
        auth::share_refusal(Some(&pending), &rw).is_some(),
        "not accepted yet"
    );
    let elsewhere = principal(Perms::Rw, Some("other/"));
    assert!(auth::share_refusal(Some(&grant), &elsewhere).is_some());
    let whole = principal(Perms::Rw, None);
    assert!(
        auth::share_refusal(Some(&grant), &whole).is_some(),
        "never the whole bucket"
    );
    let ro = ShareGrant {
        perms: "ro".into(),
        ..grant.clone()
    };
    assert!(
        auth::share_refusal(Some(&ro), &rw).is_some(),
        "a read-only share writes nothing"
    );
    let reader = principal(Perms::Ro, Some("shared/"));
    assert_eq!(auth::share_refusal(Some(&ro), &reader), None);
    // TESTREVIEW27 (tests.rs:1131): a share credential naming another bucket than its grant
    let other_bucket = Principal {
        bucket: "d-z".into(),
        ..rw.clone()
    };
    assert_eq!(
        auth::share_refusal(Some(&grant), &other_bucket),
        Some("the credential does not match its share")
    );
}

/// Only a share's writes are charged to it; the owner's and every other entry go as they are.
#[test]
fn only_a_share_s_writes_are_charged() {
    let put = RaftRequest::Put {
        bucket: "d-x".into(),
        key: "shared/a".into(),
        meta: ObjectMeta::default(),
        if_match: None,
        if_none_match_any: false,
        quota: QuotaCheck::of_quota(None),
    };
    assert!(matches!(
        charged(Some("s1"), put.clone()),
        RaftRequest::Charged { ref share, .. } if share == "s1"
    ));
    assert_eq!(charged(None, put.clone()), put);
    let del = RaftRequest::Delete {
        bucket: "d-x".into(),
        key: "shared/a".into(),
        at: 0,
        if_match: None,
    };
    assert_eq!(
        charged(Some("s1"), del.clone()),
        del,
        "a delete frees, it is not charged"
    );
}

/// A share's multipart parts are charged to it as its whole objects are (S14): a part counts
/// against the share's cap from the moment it is stored, not against the owner's quota.
#[test]
fn a_share_s_parts_are_charged_to_it() {
    let part = RaftRequest::PartPut {
        bucket: "d-x".into(),
        upload_id: "u".into(),
        part: azlin_proto::raft::PartMeta {
            number: 1,
            size: azlin_proto::units::ByteSize::new(5),
            etag: "e".into(),
            chunks: Vec::new(),
            at: 0,
        },
        quota: QuotaCheck::of_quota(None),
    };
    assert!(matches!(
        charged(Some("s1"), part.clone()),
        RaftRequest::Charged { ref share, .. } if share == "s1"
    ));
    assert_eq!(charged(None, part.clone()), part);
}

/// S3 caps a PutObject and a part at 5 GiB; a bigger head is refused before a byte of its body is
/// stored (ST-19: a bigger single PUT failed only after all its pieces were written, past the 8 GiB
/// of chunks one Raft entry holds). CHAOS27's oversized-put sends such heads to a node.
#[test]
fn a_put_or_a_part_over_5_gib_is_refused_at_its_head() {
    let gib5 = 5 * 1024 * 1024 * 1024;
    assert_eq!(MAX_PUT_SIZE.get(), gib5);
    assert!(!too_large_for_one_put(0));
    assert!(!too_large_for_one_put(gib5));
    assert!(too_large_for_one_put(gib5 + 1));
    assert!(too_large_for_one_put(MAX_OBJECT_SIZE.get()));
}

/// TESTREVIEW27 (auth.rs:488): the quota an unpaid owner's streamed index commit carries into
/// Raft is what holds it, as `index_quota` checks only the declared length: never past the line
/// (what the drive stored when it turned read-only, plus the allowance), a lower quota kept, an
/// exemption as it is.
#[test]
fn an_index_commit_s_quota_is_never_past_its_line() {
    use azlin_proto::control::{CredentialKind, DriveAccess, ReadOnlyWhy, INDEX_ALLOWANCE};
    use azlin_proto::raft::{ExemptReason, StoredBytes};
    let frozen = 5_000_000_000u64;
    let commit = auth::IndexCommit {
        code: AzlinError::ReadOnlyUnpaid,
        why: "unpaid",
        access: DriveAccess::ReadOnly(ReadOnlyWhy::Unpaid),
        credential: CredentialKind::MemberReadWrite,
        frozen_at: frozen,
    };
    let line = frozen + INDEX_ALLOWANCE;
    let enforce = |q: u64| QuotaCheck::Enforce(StoredBytes(q));
    assert_eq!(
        commit.quota(enforce(line + 1)),
        enforce(line),
        "cut to the line"
    );
    assert_eq!(commit.quota(enforce(u64::MAX)), enforce(line));
    assert_eq!(commit.quota(enforce(line)), enforce(line), "at the line");
    assert_eq!(
        commit.quota(enforce(line - 1)),
        enforce(line - 1),
        "a lower one kept"
    );
    let exempt = QuotaCheck::Exempt(ExemptReason::OffsiteRestore);
    assert_eq!(commit.quota(exempt), exempt, "an exemption as it is");
    // a drive frozen near the top of the range: the line saturates, it never wraps
    let top = auth::IndexCommit {
        frozen_at: u64::MAX - 1,
        ..commit
    };
    assert_eq!(top.quota(enforce(7)), enforce(7));
}

/// K5-1: HeadBucket's usage proof is signed only over bytes that were read. Before the fix a
/// meta.db read error made the drive's usage 0 (`held(..).unwrap_or(0)`), the node signed a proof
/// of 0 bytes, and the token server let the drive move to a tier its data does not fit. Now an
/// unread `held` is an error HeadBucket answers 503 with, and so is an unread retained count.
#[test]
fn k5_1_a_usage_that_does_not_read_signs_no_proof() {
    use crate::s3d::meta::db::MetaDb;
    use azlin_proto::outcome::Read;
    let seed = azlin_proto::keys::Seed([7; 32]);
    let db = MetaDb::open_memory().unwrap();
    assert_eq!(db.held("drive-a"), Read::Found(0), "setup: an empty drive");
    let proof = owner_usage_proof(&db, 1, "drive-a", 0, &seed, 100)
        .expect("setup: a usage that reads is signed");
    assert!(!proof.is_empty());
    db.break_table_for_test("parts");
    let read = db.held("drive-a");
    assert!(
        read.is_failed(),
        "setup: the broken table fails the read (the fault fired)"
    );
    assert!(
        read.required("held").is_err(),
        "K5-1: a usage that did not read is a number to sign"
    );
    db.break_table_for_test("objects");
    let signed = owner_usage_proof(&db, 1, "drive-a", 0, &seed, 100);
    assert!(
        signed.is_err(),
        "K5-1: a usage proof was signed for retained bytes that did not read: {signed:?}"
    );
}

/// X-DELTA-EDGE T26 (E13): a client that stalls without a word after 3.9 MB of a 16 MiB body. The
/// front's guard cuts the body at the idle limit (`BodyTimeout`, 60-63 s after the last byte, on
/// the paused clock) and the placed write aborts its session when it hears of it: exactly one
/// SessionAbort follows the SessionOpen, the hold ends, an orphan row is left for the garbage
/// collection and no shard was written (the body never made a whole chunk). The clock is paused
/// for the cut alone: the store's reads after it run on real threads.
#[tokio::test]
async fn a_silent_stall_aborts_the_session_after_the_front_cuts_the_body() {
    use crate::s3d::placed::tests::{Rig, ROOMY};
    use std::time::Duration;
    let rig = Rig::new();
    let declared = 16u64 << 20;
    tokio::time::pause();
    let (body, flag) = guard_body(
        sent(vec![(Duration::ZERO, 4_089_446)], true),
        limits::S3_BODY,
    );
    let stream = AzlinS3::body_stream(Some(StreamingBlob::from(body)));
    let started = tokio::time::Instant::now();
    let cut = rig
        .write(
            Some(declared),
            ROOMY,
            azlin_proto::units::ByteSize::new(declared),
            stream,
        )
        .await;
    let waited = started.elapsed();
    tokio::time::resume();
    assert!(matches!(cut, Err(NodeError::BodyTimeout)), "{cut:?}");
    assert!(
        waited >= Duration::from_secs(60) && waited <= Duration::from_secs(63),
        "the front cut the body after {waited:?} of silence"
    );
    assert_eq!(flag.get(), Some(Over::Idle));
    assert_eq!(
        rig.meta.kinds(),
        ["SessionOpen", "SessionAbort"],
        "exactly one abort, proposed once the cut reached the write"
    );
    assert_eq!(rig.meta.reserved(), 0, "the abort ended the hold");
    assert_eq!(
        rig.meta.with_db(|db| db.orphans(10).unwrap()).len(),
        1,
        "an orphan row names the session for the collection"
    );
    assert_eq!(rig.live_shards().await, 0, "no shard was written");
}
