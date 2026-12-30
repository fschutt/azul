//! The acceptance suites of §10.2 and §12.3: the AzDrive profile (exactly what `azul-storage` sends), the
//! metadata-repo profile (conditional writes, the compare-and-swap race), multipart, errors, the token
//! server flow, and `aws s3api` / `rclone` round-trips when those tools are installed.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use azlin_proto::s3req::{self, S3Client};
use futures::StreamExt;
use serde_json::{json, Value};

use super::purchase::with_price;
use super::{header, send, Suite, Target};
use azinit::util::md5_hex;

fn data(n: usize, seed: u64) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

async fn put(t: &Target, key: &str, body: Vec<u8>, ct: &str) -> Result<(u16, String), String> {
    let r = send(
        &t.http,
        t.client.put_object((t.now)(), key, body, ct, vec![]),
    )
    .await
    .map_err(|e| e.to_string())?;
    let etag = header(&r.1, "etag")
        .unwrap_or("")
        .trim_matches('"')
        .to_string();
    Ok((r.0, etag))
}

async fn get(
    t: &Target,
    key: &str,
    range: Option<(u64, Option<u64>)>,
) -> Result<(u16, Vec<(String, String)>, Vec<u8>), String> {
    send(&t.http, t.client.get_object((t.now)(), key, range, vec![]))
        .await
        .map_err(|e| e.to_string())
}

fn expect(cond: bool, msg: String) -> Result<(), String> {
    if cond {
        Ok(())
    } else {
        Err(msg)
    }
}

/// A claim key pair for one checkout (CLAIM CONTRACT v1): the secret, and the public half as the
/// `claim_key` of `POST /v1/checkout` (standard padded base64).
fn claim_pair() -> ([u8; 32], String) {
    let (secret, public) = azlin_proto::claim::generate();
    (secret, azlin_proto::b64(&public))
}

/// A checkout poll's `sealed_signup`, opened with the checkout's claim secret: the signup response.
fn open_signup(secret: &[u8; 32], checkout: &str, poll: &Value) -> Result<Value, String> {
    let sealed = poll["sealed_signup"]
        .as_str()
        .ok_or_else(|| format!("no sealed_signup: {poll}"))?;
    let plain = azlin_proto::claim::open(secret, checkout, sealed).map_err(|e| e.to_string())?;
    serde_json::from_slice(&plain).map_err(|e| e.to_string())
}

pub async fn azdrive_profile(t: &Target) -> Suite {
    let mut s = Suite::new("azdrive-profile");
    let prefix = format!("e2e/{}/", azlin_proto::random_id(""));
    let small = data(1024 * 1024 + 17, 1);
    let small_md5 = md5_hex(&small);
    let key = format!("{prefix}file.bin");

    s.run_text(
        "PutObject with Content-Type returns the MD5 ETag",
        || async {
            let (st, etag) = put(t, &key, small.clone(), "application/octet-stream").await?;
            expect(st == 200, format!("status {st}"))?;
            expect(etag == small_md5, format!("etag {etag} != md5 {small_md5}"))?;
            Ok(format!("etag {etag}"))
        },
    )
    .await;

    s.run_text(
        "HeadObject has Content-Length, Last-Modified, ETag",
        || async {
            let r = send(&t.http, t.client.head_object((t.now)(), &key))
                .await
                .map_err(|e| e.to_string())?;
            expect(r.0 == 200, format!("status {}", r.0))?;
            let len: u64 = header(&r.1, "content-length")
                .and_then(|v| v.parse().ok())
                .ok_or("no content-length")?;
            expect(len == small.len() as u64, format!("length {len}"))?;
            let lm = header(&r.1, "last-modified").ok_or("no last-modified")?;
            azlin_proto::time::parse_http_date(lm).ok_or(format!("bad last-modified {lm}"))?;
            expect(
                header(&r.1, "etag").map(|e| e.trim_matches('"')) == Some(small_md5.as_str()),
                "etag".into(),
            )?;
            Ok(format!("{len} bytes, {lm}"))
        },
    )
    .await;

    s.run_text("GetObject returns the bytes", || async {
        let (st, _, body) = get(t, &key, None).await?;
        expect(st == 200, format!("status {st}"))?;
        expect(body == small, "bytes differ".into())?;
        Ok(format!("{} bytes", body.len()))
    })
    .await;

    s.run_text("ranged GET answers 206 with Content-Range", || async {
        let (st, h, body) = get(t, &key, Some((10, Some(19)))).await?;
        expect(st == 206, format!("status {st}"))?;
        expect(body == small[10..20], "range bytes differ".into())?;
        let cr = header(&h, "content-range").unwrap_or("");
        expect(
            cr == format!("bytes 10-19/{}", small.len()),
            format!("content-range {cr}"),
        )?;
        let (st2, _, tail) = get(t, &key, Some((small.len() as u64 - 5, None))).await?;
        expect(
            st2 == 206 && tail == small[small.len() - 5..],
            "open-ended range".into(),
        )?;
        Ok(cr.to_string())
    })
    .await;

    s.run_text("unsatisfiable range answers 416 InvalidRange", || async {
        let (st, _, body) = get(t, &key, Some((small.len() as u64 + 100, None))).await?;
        expect(st == 416, format!("status {st}"))?;
        let e = s3req::parse_error(&String::from_utf8_lossy(&body));
        expect(e.code == "InvalidRange", format!("code {}", e.code))?;
        Ok(e.code)
    })
    .await;

    let big = data(9 * 1024 * 1024 + 123, 2);
    let big_key = format!("{prefix}big.bin");
    s.run_text(
        "a 9 MiB object spans chunks and reads back whole and by range",
        || async {
            let (st, etag) = put(t, &big_key, big.clone(), "application/octet-stream").await?;
            expect(
                st == 200 && etag == md5_hex(&big),
                format!("status {st} etag {etag}"),
            )?;
            let (st, _, body) = get(t, &big_key, None).await?;
            expect(st == 200 && body == big, "whole read".into())?;
            // AzDrive downloads in 8 MiB ranges
            let (st, _, r1) = get(t, &big_key, Some((0, Some(8 * 1024 * 1024 - 1)))).await?;
            expect(
                st == 206 && r1 == big[..8 * 1024 * 1024],
                "first 8 MiB".into(),
            )?;
            let (st, _, r2) = get(t, &big_key, Some((8 * 1024 * 1024, None))).await?;
            expect(st == 206 && r2 == big[8 * 1024 * 1024..], "rest".into())?;
            let (st, _, r3) = get(
                t,
                &big_key,
                Some((4 * 1024 * 1024 - 7, Some(4 * 1024 * 1024 + 7))),
            )
            .await?;
            expect(
                st == 206 && r3 == big[4 * 1024 * 1024 - 7..4 * 1024 * 1024 + 8],
                "chunk boundary".into(),
            )?;
            Ok(format!("{} bytes", big.len()))
        },
    )
    .await;

    s.run_text(
        "Size and LastModified identical from every node",
        || async {
            let mut seen: Vec<(String, String, String)> = Vec::new();
            for n in &t.nodes {
                let c = t.for_node(n);
                let r = send(&t.http, c.head_object((t.now)(), &big_key))
                    .await
                    .map_err(|e| format!("{n}: {e}"))?;
                expect(r.0 == 200, format!("{n}: status {}", r.0))?;
                seen.push((
                    header(&r.1, "content-length").unwrap_or("").into(),
                    header(&r.1, "last-modified").unwrap_or("").into(),
                    header(&r.1, "etag").unwrap_or("").into(),
                ));
            }
            expect(seen.windows(2).all(|w| w[0] == w[1]), format!("{seen:?}"))?;
            Ok(format!("{} nodes agree: {:?}", seen.len(), seen.first()))
        },
    )
    .await;

    s.run_text("empty PUT of prefix/ is a folder marker", || async {
        let (st, etag) = put(t, &format!("{prefix}folder/"), vec![], "").await?;
        expect(st == 200, format!("status {st}"))?;
        expect(etag == md5_hex(b""), format!("etag {etag}"))?;
        let r = send(
            &t.http,
            t.client
                .list_v2((t.now)(), &prefix, Some("/"), 1000, None, None),
        )
        .await
        .map_err(|e| e.to_string())?;
        let l = s3req::parse_list_v2(&String::from_utf8_lossy(&r.2));
        expect(
            l.common_prefixes
                .iter()
                .any(|p| p == &format!("{prefix}folder/")),
            format!("prefixes {:?}", l.common_prefixes),
        )?;
        Ok("listed as a common prefix".into())
    })
    .await;

    s.run_text(
        "ListObjectsV2 with delimiter, max-keys and continuation tokens",
        || async {
            for i in 0..7 {
                put(
                    t,
                    &format!("{prefix}dir/f{i}.txt"),
                    format!("f{i}").into_bytes(),
                    "text/plain",
                )
                .await?;
            }
            put(
                t,
                &format!("{prefix}dir/sub/x.txt"),
                b"x".to_vec(),
                "text/plain",
            )
            .await?;
            let mut keys = Vec::new();
            let mut token: Option<String> = None;
            let mut pages = 0;
            loop {
                let r = send(
                    &t.http,
                    t.client.list_v2(
                        (t.now)(),
                        &format!("{prefix}dir/"),
                        Some("/"),
                        3,
                        token.as_deref(),
                        None,
                    ),
                )
                .await
                .map_err(|e| e.to_string())?;
                expect(
                    r.0 == 200,
                    format!("status {} {}", r.0, String::from_utf8_lossy(&r.2)),
                )?;
                let l = s3req::parse_list_v2(&String::from_utf8_lossy(&r.2));
                pages += 1;
                for c in &l.contents {
                    expect(c.size == 2 || c.size == 1, format!("size {}", c.size))?;
                    azlin_proto::time::parse_iso(&c.last_modified)
                        .ok_or(format!("bad LastModified {}", c.last_modified))?;
                    keys.push(c.key.clone());
                }
                if l.common_prefixes
                    .iter()
                    .any(|p| p == &format!("{prefix}dir/sub/"))
                {
                    keys.push("sub/".into());
                }
                if l.is_truncated {
                    token = Some(
                        l.next_token
                            .ok_or("truncated page without NextContinuationToken")?,
                    );
                } else {
                    break;
                }
                expect(pages < 20, "too many pages".into())?;
            }
            expect(
                keys.iter().filter(|k| k.ends_with(".txt")).count() == 7,
                format!("keys {keys:?}"),
            )?;
            expect(
                keys.iter().any(|k| k == "sub/"),
                "sub/ prefix missing".into(),
            )?;
            Ok(format!("{pages} pages, {} entries", keys.len()))
        },
    )
    .await;

    s.run_text(
        "CopyObject is metadata-only and returns CopyObjectResult",
        || async {
            let dst = format!("{prefix}copy.bin");
            let started = Instant::now();
            let r = send(&t.http, t.client.copy_object((t.now)(), &big_key, &dst))
                .await
                .map_err(|e| e.to_string())?;
            let body = String::from_utf8_lossy(&r.2).to_string();
            expect(r.0 == 200, format!("status {} {body}", r.0))?;
            expect(
                body.contains("CopyObjectResult")
                    && body.contains("<ETag>")
                    && body.contains("<LastModified>"),
                format!("body {body}"),
            )?;
            let (st, _, b) = get(t, &dst, None).await?;
            expect(st == 200 && b == big, "copy content".into())?;
            Ok(format!(
                "copied 9 MiB in {} ms",
                started.elapsed().as_millis()
            ))
        },
    )
    .await;

    s.run_text(
        "DeleteObject: 204, then NoSuchKey XML with RequestId; deleting again is 204",
        || async {
            let r = send(&t.http, t.client.delete_object((t.now)(), &key))
                .await
                .map_err(|e| e.to_string())?;
            expect(r.0 == 204, format!("status {}", r.0))?;
            let (st, h, body) = get(t, &key, None).await?;
            expect(st == 404, format!("status {st}"))?;
            let e = s3req::parse_error(&String::from_utf8_lossy(&body));
            expect(
                e.code == "NoSuchKey" && !e.request_id.is_empty(),
                format!("{e:?}"),
            )?;
            expect(
                header(&h, "x-amz-request-id").is_some(),
                "x-amz-request-id header".into(),
            )?;
            let r2 = send(&t.http, t.client.delete_object((t.now)(), &key))
                .await
                .map_err(|e| e.to_string())?;
            expect(r2.0 == 204, format!("second delete {}", r2.0))?;
            Ok(format!("request id {}", e.request_id))
        },
    )
    .await;

    s.run_text("x-amz-content-sha256 mismatch is rejected", || async {
        let mut req = t.client.put_object(
            (t.now)(),
            &format!("{prefix}bad.bin"),
            b"hello".to_vec(),
            "text/plain",
            vec![],
        );
        req.body = b"HELLO".to_vec(); // the signed hash no longer matches the body
        let r = send(&t.http, req).await.map_err(|e| e.to_string())?;
        // named by its code, not any refusal (TESTREVIEW27 e2e.rs:360)
        let body = String::from_utf8_lossy(&r.2).into_owned();
        expect(
            r.0 == 400 && body.contains("XAmzContentSHA256Mismatch"),
            format!("status {} {body}", r.0),
        )?;
        let (st, _, _) = get(t, &format!("{prefix}bad.bin"), None).await?;
        expect(st == 404, format!("object was stored anyway: {st}"))?;
        Ok(format!("status {}", r.0))
    })
    .await;

    s.run_text("a bad signature is 403 SignatureDoesNotMatch", || async {
        let mut c = t.client.clone();
        c.secret_access_key.expose_mut().push('x');
        // a GET, whose answer has a body to name the code in (a HEAD's has none)
        let r = send(&t.http, c.get_object((t.now)(), &big_key, None, vec![]))
            .await
            .map_err(|e| e.to_string())?;
        let body = String::from_utf8_lossy(&r.2).into_owned();
        expect(
            r.0 == 403 && body.contains("SignatureDoesNotMatch"),
            format!("status {} {body}", r.0),
        )?;
        Ok("403 SignatureDoesNotMatch".into())
    })
    .await;

    s.run_text(
        "300 small PUTs in parallel, then a 1000-key listing",
        || async {
            let keys: Vec<String> = (0..300)
                .map(|i| format!("{prefix}many/{i:04}.eml"))
                .collect();
            let results: Vec<Result<(u16, String), String>> =
                futures::stream::iter(keys.iter().cloned())
                    .map(|k| async move { put(t, &k, data(700, 3), "message/rfc822").await })
                    .buffer_unordered(16)
                    .collect()
                    .await;
            for r in &results {
                let (st, _) = r.as_ref().map_err(|e| e.clone())?;
                expect(*st == 200, format!("status {st}"))?;
            }
            let r = send(
                &t.http,
                t.client
                    .list_v2((t.now)(), &format!("{prefix}many/"), None, 1000, None, None),
            )
            .await
            .map_err(|e| e.to_string())?;
            let l = s3req::parse_list_v2(&String::from_utf8_lossy(&r.2));
            expect(
                l.contents.len() == 300 && !l.is_truncated,
                format!("{} listed, truncated {}", l.contents.len(), l.is_truncated),
            )?;
            expect(
                l.contents.windows(2).all(|w| w[0].key < w[1].key),
                "not sorted".into(),
            )?;
            Ok("300 objects".into())
        },
    )
    .await;
    s
}

pub async fn metadata_repo_profile(t: &Target) -> Suite {
    let mut s = Suite::new("metadata-repo-profile");
    let manifest = format!("e2e/{}/.azlin/meta/manifest", azlin_proto::random_id(""));
    let etag1 = Arc::new(std::sync::Mutex::new(String::new()));

    s.run_text(
        "PUT with If-None-Match: * creates once, then 412",
        || async {
            let r = send(
                &t.http,
                t.client.put_object(
                    (t.now)(),
                    &manifest,
                    b"{\"seq\":0}".to_vec(),
                    "application/json",
                    vec![("if-none-match".into(), "*".into())],
                ),
            )
            .await
            .map_err(|e| e.to_string())?;
            expect(r.0 == 200, format!("first status {}", r.0))?;
            *etag1.lock().unwrap() = header(&r.1, "etag").unwrap_or("").to_string();
            let r2 = send(
                &t.http,
                t.client.put_object(
                    (t.now)(),
                    &manifest,
                    b"{\"seq\":9}".to_vec(),
                    "application/json",
                    vec![("if-none-match".into(), "*".into())],
                ),
            )
            .await
            .map_err(|e| e.to_string())?;
            expect(r2.0 == 412, format!("second status {}", r2.0))?;
            let e = s3req::parse_error(&String::from_utf8_lossy(&r2.2));
            expect(e.code == "PreconditionFailed", format!("code {}", e.code))?;
            expect(
                header(&r2.1, "x-azlin-error") == Some("name_conflict"),
                format!("x-azlin-error {:?}", header(&r2.1, "x-azlin-error")),
            )?;
            Ok("412 PreconditionFailed, x-azlin-error name_conflict".into())
        },
    )
    .await;

    s.run_text(
        "GET with If-None-Match: <etag> is 304, with another etag 200",
        || async {
            let etag = etag1.lock().unwrap().clone();
            let r = send(
                &t.http,
                t.client.get_object(
                    (t.now)(),
                    &manifest,
                    None,
                    vec![("if-none-match".into(), etag.clone())],
                ),
            )
            .await
            .map_err(|e| e.to_string())?;
            expect(r.0 == 304, format!("status {}", r.0))?;
            let r2 = send(
                &t.http,
                t.client.get_object(
                    (t.now)(),
                    &manifest,
                    None,
                    vec![("if-none-match".into(), "\"other\"".into())],
                ),
            )
            .await
            .map_err(|e| e.to_string())?;
            expect(r2.0 == 200, format!("status {}", r2.0))?;
            Ok("304 then 200".into())
        },
    )
    .await;

    s.run_text(
        "PUT with If-Match: the current etag wins once, the stale etag gets 412",
        || async {
            let etag = etag1.lock().unwrap().clone();
            let r = send(
                &t.http,
                t.client.put_object(
                    (t.now)(),
                    &manifest,
                    b"{\"seq\":1}".to_vec(),
                    "application/json",
                    vec![("if-match".into(), etag.clone())],
                ),
            )
            .await
            .map_err(|e| e.to_string())?;
            expect(r.0 == 200, format!("status {}", r.0))?;
            let r2 = send(
                &t.http,
                t.client.put_object(
                    (t.now)(),
                    &manifest,
                    b"{\"seq\":2}".to_vec(),
                    "application/json",
                    vec![("if-match".into(), etag)],
                ),
            )
            .await
            .map_err(|e| e.to_string())?;
            expect(r2.0 == 412, format!("stale status {}", r2.0))?;
            Ok("200 then 412".into())
        },
    )
    .await;

    s.run_text(
        "CAS race: 2 clients x 500 attempts, every success accounted for",
        || async {
            let successes = Arc::new(AtomicU64::new(0));
            let conflicts = Arc::new(AtomicU64::new(0));
            let mut handles = Vec::new();
            for _ in 0..2 {
                let t = t.clone();
                let manifest = manifest.clone();
                let successes = successes.clone();
                let conflicts = conflicts.clone();
                handles.push(tokio::spawn(async move {
                    for _ in 0..500 {
                        let (st, h, body) = get(&t, &manifest, None).await?;
                        expect(st == 200, format!("get {st}"))?;
                        let etag = header(&h, "etag").unwrap_or("").to_string();
                        let v: Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
                        let seq = v["seq"].as_u64().unwrap_or(0);
                        let r = send(
                            &t.http,
                            t.client.put_object(
                                (t.now)(),
                                &manifest,
                                json!({"seq": seq + 1}).to_string().into_bytes(),
                                "application/json",
                                vec![("if-match".into(), etag)],
                            ),
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        match r.0 {
                            200 => successes.fetch_add(1, Ordering::Relaxed),
                            412 => conflicts.fetch_add(1, Ordering::Relaxed),
                            other => {
                                return Err(format!(
                                    "unexpected status {other} {}",
                                    String::from_utf8_lossy(&r.2)
                                ))
                            }
                        };
                    }
                    Ok::<(), String>(())
                }));
            }
            for h in handles {
                h.await.map_err(|e| e.to_string())??;
            }
            let (_, _, body) = get(t, &manifest, None).await?;
            let v: Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
            let final_seq = v["seq"].as_u64().unwrap_or(0);
            let ok = successes.load(Ordering::Relaxed);
            let conf = conflicts.load(Ordering::Relaxed);
            expect(
                final_seq == ok + 1,
                format!("final seq {final_seq} != successes {ok} + 1"),
            )?;
            expect(ok + conf == 1000, format!("{ok} + {conf} != 1000"))?;
            Ok(format!(
                "{ok} wins, {conf} conflicts, final seq {final_seq}"
            ))
        },
    )
    .await;

    // TESTREVIEW27 (e2e.rs:427): If-Match on a key that does not exist, or no longer does, is
    // 412 and creates nothing: a CAS on a deleted manifest must not recreate it
    let gone = format!("e2e/{}/.azlin/meta/gone", azlin_proto::random_id(""));
    s.run_text(
        "if_match_on_a_missing_key_is_412_and_creates_nothing",
        || async {
            let put = |key: String, extra: Vec<(String, String)>| {
                send(
                    &t.http,
                    t.client.put_object(
                        (t.now)(),
                        &key,
                        b"{\"seq\":1}".to_vec(),
                        "application/json",
                        extra,
                    ),
                )
            };
            let r = put(gone.clone(), vec![("if-match".into(), "\"0123\"".into())])
                .await
                .map_err(|e| e.to_string())?;
            expect(r.0 == 412, format!("never written: status {}", r.0))?;
            let g = send(&t.http, t.client.get_object((t.now)(), &gone, None, vec![]))
                .await
                .map_err(|e| e.to_string())?;
            expect(g.0 == 404, format!("never written: GET {}", g.0))?;
            // written, then deleted: its old ETag no longer matches anything
            let w = put(gone.clone(), vec![]).await.map_err(|e| e.to_string())?;
            expect(w.0 == 200, format!("write {}", w.0))?;
            let old = header(&w.1, "etag").unwrap_or("").to_string();
            let d = send(&t.http, t.client.delete_object((t.now)(), &gone))
                .await
                .map_err(|e| e.to_string())?;
            expect(d.0 == 204 || d.0 == 200, format!("delete {}", d.0))?;
            let r = put(gone.clone(), vec![("if-match".into(), old)])
                .await
                .map_err(|e| e.to_string())?;
            expect(r.0 == 412, format!("deleted: status {}", r.0))?;
            let g = send(&t.http, t.client.get_object((t.now)(), &gone, None, vec![]))
                .await
                .map_err(|e| e.to_string())?;
            expect(
                g.0 == 404,
                format!("deleted: GET {} (the CAS recreated it)", g.0),
            )?;
            Ok("412 on a missing and on a deleted key; GET stays 404".into())
        },
    )
    .await;

    // TESTREVIEW27: creates of one key at once with If-None-Match: * have one winner. Report 5:
    // two requests sent one after the other give one 200 and one 412 as well, so many rounds on
    // fresh keys, several creates at once each, and the key holds the winner's body
    let raced = format!("e2e/{}/.azlin/meta/raced", azlin_proto::random_id(""));
    s.run_text("two_concurrent_creates_have_one_winner", || async {
        const ROUNDS: usize = 10;
        const AT_ONCE: usize = 4;
        for round in 0..ROUNDS {
            let key = format!("{raced}-{round}");
            let create = |seq: usize| {
                let body = format!("{{\"round\":{round},\"seq\":{seq}}}").into_bytes();
                let req = t.client.put_object(
                    (t.now)(),
                    &key,
                    body.clone(),
                    "application/json",
                    vec![("if-none-match".into(), "*".into())],
                );
                async move { send(&t.http, req).await.map(|r| (r.0, body)) }
            };
            let replies = futures::future::join_all((0..AT_ONCE).map(create)).await;
            let mut won = Vec::new();
            let mut statuses = Vec::new();
            for r in replies {
                let (status, body) = r.map_err(|e| e.to_string())?;
                statuses.push(status);
                if status == 200 {
                    won.push(body);
                }
            }
            expect(
                won.len() == 1 && statuses.iter().all(|s| *s == 200 || *s == 412),
                format!("round {round}: statuses {statuses:?}"),
            )?;
            let g = send(&t.http, t.client.get_object((t.now)(), &key, None, vec![]))
                .await
                .map_err(|e| e.to_string())?;
            expect(
                g.0 == 200 && g.2 == won[0],
                format!(
                    "round {round}: GET {} gives {:?}, the 200 sent {:?}",
                    g.0,
                    String::from_utf8_lossy(&g.2),
                    String::from_utf8_lossy(&won[0])
                ),
            )?;
        }
        Ok(format!(
            "{ROUNDS} rounds of {AT_ONCE} at once: one 200 each, its body stored"
        ))
    })
    .await;
    s
}

pub async fn multipart_profile(t: &Target) -> Suite {
    let mut s = Suite::new("multipart");
    let key = format!("e2e/{}/mp.bin", azlin_proto::random_id(""));
    let parts: Vec<Vec<u8>> = vec![
        data(5 * 1024 * 1024, 11),
        data(5 * 1024 * 1024 + 9, 12),
        data(777, 13),
    ];
    let whole: Vec<u8> = parts.concat();

    s.run_text(
        "Create, 3 parts in reverse order, ListParts, Complete -> ETag md5-of-md5s-3",
        || async {
            let r = send(
                &t.http,
                t.client
                    .create_multipart((t.now)(), &key, "application/octet-stream"),
            )
            .await
            .map_err(|e| e.to_string())?;
            expect(r.0 == 200, format!("create {}", r.0))?;
            let upload_id = s3req::xml_text(&String::from_utf8_lossy(&r.2), "UploadId")
                .ok_or("no UploadId")?
                .to_string();
            let mut etags = vec![String::new(); 3];
            for (i, p) in parts.iter().enumerate().rev() {
                let r = send(
                    &t.http,
                    t.client
                        .upload_part((t.now)(), &key, &upload_id, i as u32 + 1, p.clone()),
                )
                .await
                .map_err(|e| e.to_string())?;
                expect(r.0 == 200, format!("part {} status {}", i + 1, r.0))?;
                etags[i] = header(&r.1, "etag")
                    .unwrap_or("")
                    .trim_matches('"')
                    .to_string();
                expect(etags[i] == md5_hex(p), "part etag".into())?;
            }
            let r = send(&t.http, t.client.list_parts((t.now)(), &key, &upload_id))
                .await
                .map_err(|e| e.to_string())?;
            let xml = String::from_utf8_lossy(&r.2).to_string();
            expect(
                r.0 == 200 && s3req::xml_all(&xml, "Part").len() == 3,
                format!("list parts {} {}", r.0, super::truncate(&xml, 200)),
            )?;
            let plist: Vec<(u32, String)> = etags
                .iter()
                .enumerate()
                .map(|(i, e)| (i as u32 + 1, e.clone()))
                .collect();
            let r = send(
                &t.http,
                t.client
                    .complete_multipart((t.now)(), &key, &upload_id, &plist, vec![]),
            )
            .await
            .map_err(|e| e.to_string())?;
            let xml = String::from_utf8_lossy(&r.2).to_string();
            expect(r.0 == 200, format!("complete {} {xml}", r.0))?;
            let etag = s3req::xml_text(&xml, "ETag")
                .map(|e| s3req::xml_unescape(e).trim_matches('"').to_string())
                .ok_or_else(|| format!("no ETag in {xml}"))?;
            let mut cat = Vec::new();
            for e in &etags {
                cat.extend(
                    azlin_proto::hex_decode(e)
                        .ok_or_else(|| format!("a part's ETag {e} is no MD5"))?,
                );
            }
            let want = format!("{}-3", md5_hex(&cat));
            expect(etag == want, format!("etag {etag} != {want}"))?;
            let (st, h, body) = get(t, &key, None).await?;
            expect(
                st == 200 && body == whole,
                format!("get {st}, {} bytes", body.len()),
            )?;
            expect(
                header(&h, "etag").map(|e| e.trim_matches('"')) == Some(want.as_str()),
                "get etag".into(),
            )?;
            Ok(format!("{} bytes, etag {etag}", whole.len()))
        },
    )
    .await;

    s.run_text(
        "Complete with a wrong ETag is InvalidPart; a small middle part is EntityTooSmall",
        || async {
            let k2 = format!("{key}.2");
            let r = send(&t.http, t.client.create_multipart((t.now)(), &k2, ""))
                .await
                .map_err(|e| e.to_string())?;
            let upload_id = s3req::xml_text(&String::from_utf8_lossy(&r.2), "UploadId")
                .ok_or("no UploadId")?
                .to_string();
            let r1 = send(
                &t.http,
                t.client
                    .upload_part((t.now)(), &k2, &upload_id, 1, data(100, 1)),
            )
            .await
            .map_err(|e| e.to_string())?;
            let e1 = header(&r1.1, "etag")
                .unwrap_or("")
                .trim_matches('"')
                .to_string();
            let r2 = send(
                &t.http,
                t.client
                    .upload_part((t.now)(), &k2, &upload_id, 2, data(100, 2)),
            )
            .await
            .map_err(|e| e.to_string())?;
            let e2 = header(&r2.1, "etag")
                .unwrap_or("")
                .trim_matches('"')
                .to_string();
            let r = send(
                &t.http,
                t.client.complete_multipart(
                    (t.now)(),
                    &k2,
                    &upload_id,
                    &[(1, "deadbeef".into()), (2, e2.clone())],
                    vec![],
                ),
            )
            .await
            .map_err(|e| e.to_string())?;
            let e = s3req::parse_error(&String::from_utf8_lossy(&r.2));
            expect(
                r.0 == 400 && e.code == "InvalidPart",
                format!("{} {}", r.0, e.code),
            )?;
            let r = send(
                &t.http,
                t.client.complete_multipart(
                    (t.now)(),
                    &k2,
                    &upload_id,
                    &[(1, e1), (2, e2)],
                    vec![],
                ),
            )
            .await
            .map_err(|e| e.to_string())?;
            let e = s3req::parse_error(&String::from_utf8_lossy(&r.2));
            expect(
                r.0 == 400 && e.code == "EntityTooSmall",
                format!("{} {}", r.0, e.code),
            )?;
            let r = send(
                &t.http,
                t.client.abort_multipart((t.now)(), &k2, &upload_id),
            )
            .await
            .map_err(|e| e.to_string())?;
            expect(r.0 == 204, format!("abort {}", r.0))?;
            let r = send(&t.http, t.client.list_parts((t.now)(), &k2, &upload_id))
                .await
                .map_err(|e| e.to_string())?;
            expect(r.0 == 404, format!("list after abort {}", r.0))?;
            Ok("InvalidPart, EntityTooSmall, abort 204, NoSuchUpload".into())
        },
    )
    .await;

    s.run_text("DeleteObjects removes several keys at once", || async {
        let keys: Vec<String> = (0..3).map(|i| format!("{key}.del{i}")).collect();
        for k in &keys {
            put(t, k, b"x".to_vec(), "").await?;
        }
        let r = send(&t.http, t.client.delete_objects((t.now)(), &keys))
            .await
            .map_err(|e| e.to_string())?;
        let xml = String::from_utf8_lossy(&r.2).to_string();
        expect(
            r.0 == 200 && s3req::xml_all(&xml, "Deleted").len() == 3,
            format!("{} {}", r.0, super::truncate(&xml, 200)),
        )?;
        for k in &keys {
            let (st, _, _) = get(t, k, None).await?;
            expect(st == 404, format!("{k} still there"))?;
        }
        Ok("3 deleted".into())
    })
    .await;

    s.run_text("a presigned GET URL works without headers", || async {
        let url = t.client.presign_get((t.now)(), &key, 300);
        let r = t.http.get(&url).send().await.map_err(|e| e.to_string())?;
        let st = r.status().as_u16();
        let body = r.bytes().await.map_err(|e| e.to_string())?;
        expect(st == 200 && body.to_vec() == whole, format!("status {st}"))?;
        Ok("200".into())
    })
    .await;
    s
}

/// The token server flow (§10.1): signup, credentials, refresh + reuse detection, checkout, vouchers,
/// blind tokens, lockdown, restore.
pub async fn token_flow(t: &Target, token_url: &str) -> Suite {
    let mut s = Suite::new("token-server");
    let http = t.http.clone();
    let post = |path: String, body: Value, bearer: Option<String>| {
        let http = http.clone();
        let url = format!("{token_url}{path}");
        async move {
            let mut r = http.post(&url).json(&body);
            if let Some(b) = bearer {
                r = r.bearer_auth(b);
            }
            let resp = r.send().await.map_err(|e| e.to_string())?;
            let st = resp.status().as_u16();
            let v: Value = resp.json().await.unwrap_or(Value::Null);
            Ok::<(u16, Value), String>((st, v))
        }
    };
    let getj = |path: String, bearer: Option<String>| {
        let http = http.clone();
        let url = format!("{token_url}{path}");
        async move {
            let mut r = http.get(&url);
            if let Some(b) = bearer {
                r = r.bearer_auth(b);
            }
            let resp = r.send().await.map_err(|e| e.to_string())?;
            let st = resp.status().as_u16();
            let v: Value = resp.json().await.unwrap_or(Value::Null);
            Ok::<(u16, Value), String>((st, v))
        }
    };
    // an order with the price that its buyer reads
    let priced = |order: Value| with_price(&http, &token_url, order);
    let signup = Arc::new(std::sync::Mutex::new(Value::Null));

    s.run_text("GET /v1/tiers lists the ladder", || async {
        let (st, v) = getj("/v1/tiers".into(), None).await?;
        expect(
            st == 200 && v["tiers"].as_array().map(|a| a.len()).unwrap_or(0) >= 6,
            format!("{st} {v}"),
        )?;
        Ok(format!("{} tiers", v["tiers"].as_array().unwrap().len()))
    })
    .await;

    s.run_text(
        "POST /v1/drives (dev) returns drive, credentials, failover and drive_token",
        || async {
            let (st, v) = post(
                "/v1/drives".into(),
                json!({"tier": "100GB", "name": "Azlin Storage"}),
                None,
            )
            .await?;
            expect(st == 201, format!("{st} {v}"))?;
            for k in [
                "drive",
                "credentials",
                "failover",
                "drive_token",
                "quota_bytes",
                "nodes",
            ] {
                expect(!v[k].is_null(), format!("missing {k}"))?;
            }
            expect(
                v["drive"]["location"]["auth"]["type"] == "azlin",
                format!("auth {}", v["drive"]["location"]["auth"]),
            )?;
            expect(
                v["drive"]["location"]["path_style"] == true,
                "path_style".into(),
            )?;
            *signup.lock().unwrap() = v.clone();
            Ok(format!(
                "drive {} bucket {}",
                v["drive"]["id"], v["drive"]["location"]["bucket"]
            ))
        },
    )
    .await;

    let s3_from = |v: &Value| -> S3Client {
        let c = &v["credentials"];
        let creds = azlin_proto::creds::Credentials {
            access_key_id: c["access_key_id"].as_str().unwrap_or("").into(),
            secret_access_key: c["secret_access_key"].as_str().unwrap_or("").into(),
            session_token: c["session_token"].as_str().unwrap_or("").into(),
            expires_at: 0,
        };
        S3Client::new(
            v["drive"]["location"]["endpoint"].as_str().unwrap_or(""),
            v["drive"]["location"]["bucket"].as_str().unwrap_or(""),
            &creds,
        )
    };

    s.run_text(
        "the returned credentials PUT and GET on the cluster",
        || async {
            let v = signup.lock().unwrap().clone();
            let c = s3_from(&v);
            let r = send(
                &t.http,
                c.put_object((t.now)(), "hello.txt", b"hi".to_vec(), "text/plain", vec![]),
            )
            .await
            .map_err(|e| e.to_string())?;
            expect(
                r.0 == 200,
                format!("put {} {}", r.0, String::from_utf8_lossy(&r.2)),
            )?;
            let r = send(&t.http, c.get_object((t.now)(), "hello.txt", None, vec![]))
                .await
                .map_err(|e| e.to_string())?;
            expect(r.0 == 200 && r.2 == b"hi", format!("get {}", r.0))?;
            let other = t.client.clone();
            let r = send(
                &t.http,
                S3Client {
                    bucket: other.bucket.clone(),
                    ..c.clone()
                }
                .head_object((t.now)(), "hello.txt"),
            )
            .await
            .map_err(|e| e.to_string())?;
            expect(
                r.0 == 403,
                format!("another bucket should be 403, got {}", r.0),
            )?;
            Ok("put/get ok, other bucket 403".into())
        },
    )
    .await;

    s.run_text(
        "another drive's token is refused on every route of a drive, and that drive is left as it was",
        || async {
            // TESTREVIEW27 (e2e.rs:809): drive A's token on drive B's routes
            let a = signup.lock().unwrap().clone();
            let a_token = a["drive_token"].as_str().unwrap_or("").to_string();
            let (st, b) = post(
                "/v1/drives".into(),
                json!({"tier": "100GB", "name": "Azlin Storage"}),
                None,
            )
            .await?;
            expect(st == 201, format!("signup B: {st} {b}"))?;
            let b_id = b["drive"]["id"].as_str().unwrap_or("").to_string();
            let b_token = b["drive_token"].as_str().unwrap_or("").to_string();
            expect(!b_id.is_empty() && b_id != a["drive"]["id"].as_str().unwrap_or(""), format!("B: {b}"))?;
            // B's own long-lived key, which A's token tries to revoke below; it must still
            // serve after (TESTREVIEW27 e2e.rs:1083: B's "keys" were read from a field
            // GET /v1/drives/{b} does not have, so null was compared with null)
            let (st, key) = post(
                format!("/v1/drives/{b_id}/keys"),
                json!({"perms": "rw", "expires_days": 1}),
                Some(b_token.clone()),
            )
            .await?;
            expect(st == 201 || st == 200, format!("B's own key: {st} {key}"))?;
            let b_akid = key["access_key_id"].as_str().unwrap_or("").to_string();
            expect(!b_akid.is_empty(), format!("B's key names no id: {key}"))?;
            let b_key_client = S3Client::new(
                b["drive"]["location"]["endpoint"].as_str().unwrap_or(""),
                b["drive"]["location"]["bucket"].as_str().unwrap_or(""),
                &azlin_proto::creds::Credentials {
                    access_key_id: b_akid.clone(),
                    secret_access_key: key["secret_access_key"].as_str().unwrap_or("").into(),
                    session_token: "".into(),
                    expires_at: 0,
                },
            );
            let seen_by_b = || async {
                let (st, v) = getj(format!("/v1/drives/{b_id}"), Some(b_token.clone())).await?;
                expect(st == 200, format!("B's own view: {st} {v}"))?;
                // TESTREVIEW27 (e2e.rs:953): its keys and shares too, not only its period
                let (st, shares) =
                    getj(format!("/v1/drives/{b_id}/shares"), Some(b_token.clone())).await?;
                expect(st == 200, format!("B's own shares: {st} {shares}"))?;
                // its recovery keys through their own route, a list (never a null that equals null)
                let (st, recovery) =
                    getj(format!("/v1/drives/{b_id}/recovery_keys"), Some(b_token.clone())).await?;
                expect(
                    st == 200 && recovery["keys"].is_array(),
                    format!("B's own recovery keys: {st} {recovery}"),
                )?;
                Ok::<Value, String>(json!({
                    "period_until": v["period_until"],
                    "members": v["members"],
                    "status": v["status"],
                    "recovery": recovery["keys"],
                    "shares": shares,
                }))
            };
            // the positive control: A's token is good right now, on A's own drive
            let a_id = a["drive"]["id"].as_str().unwrap_or("").to_string();
            let (st, own) = getj(format!("/v1/drives/{a_id}"), Some(a_token.clone())).await?;
            expect(st == 200, format!("A's token on A's own drive: {st} {own}"))?;
            let before = seen_by_b().await?;
            let as_of = azlin_proto::time::rfc3339((t.now)() - 60);
            let tried: Vec<(&str, String, Value)> = vec![
                ("GET", format!("/v1/drives/{b_id}"), Value::Null),
                ("POST", format!("/v1/drives/{b_id}/credentials"), json!({})),
                ("POST", format!("/v1/drives/{b_id}/members"), json!({"name": "intruder"})),
                ("DELETE", format!("/v1/drives/{b_id}/members/owner"), Value::Null),
                ("POST", format!("/v1/drives/{b_id}/keys"), json!({"perms": "rw", "expires_days": 1})),
                ("POST", format!("/v1/drives/{b_id}/lockdown"), json!({})),
                ("POST", format!("/v1/drives/{b_id}/shares"), json!({"prefix": "x/", "grantee": a["drive"]["id"], "perms": "rw", "cap_bytes": 1000})),
                ("GET", format!("/v1/drives/{b_id}/shares"), Value::Null),
                ("POST", format!("/v1/drives/{b_id}/restore"), json!({"prefix": "", "as_of": as_of})),
                ("POST", format!("/v1/drives/{b_id}/redeem"), json!({"tier": "100GB", "year": 2026, "nonce": "00", "signature": "AA", "randomizer": "AA"})),
                ("GET", format!("/v1/drives/{b_id}/recovery_keys"), Value::Null),
                ("POST", format!("/v1/drives/{b_id}/recovery_keys"), json!({"recovery_pubkey": "AAAAC3NzaC1lZDI1NTE5AAAAIEw3Q2pNYW5vdGhlcmtleWZvcnRoZXRlc3Q", "label": "intruder", "nonce": "00"})),
                ("DELETE", format!("/v1/drives/{b_id}/keys/{b_akid}"), Value::Null),
                ("POST", format!("/v1/drives/{b_id}/archive/challenge"), json!({})),
            ];
            let mut wrong = Vec::new();
            for (method, path, body) in &tried {
                let url = format!("{token_url}{path}");
                let r = match *method {
                    "GET" => t.http.get(&url),
                    "DELETE" => t.http.delete(&url),
                    _ => t.http.post(&url).json(body),
                }
                .bearer_auth(&a_token)
                .send()
                .await
                .map_err(|e| e.to_string())?;
                let st = r.status().as_u16();
                if !matches!(st, 401 | 403) {
                    let v: Value = r.json().await.unwrap_or(Value::Null);
                    wrong.push(format!("{method} {path}: {st} {v}"));
                }
            }
            expect(wrong.is_empty(), wrong.join("; "))?;
            let after = seen_by_b().await?;
            expect(before == after, format!("B changed: {before} -> {after}"))?;
            // B's key was not revoked by A's DELETE: it still writes once the nodes polled
            // (a revocation reaches them within a couple of dev polls)
            tokio::time::sleep(std::time::Duration::from_secs(6)).await;
            let (st, _, body) = send(
                &t.http,
                b_key_client.put_object((t.now)(), "b-key-still-serves", b"b".to_vec(), "text/plain", vec![]),
            )
            .await
            .map_err(|e| e.to_string())?;
            expect(
                st == 200,
                format!("B's own key after A's DELETE: {st} {}", String::from_utf8_lossy(&body)),
            )?;
            // and B's own token still works
            let (st, v) = post(format!("/v1/drives/{b_id}/credentials"), json!({}), Some(b_token.clone())).await?;
            expect(st == 200, format!("B's own credentials: {st} {v}"))?;
            Ok(format!("{} routes refused A's token; B as it was", tried.len()))
        },
    )
    .await;

    s.run_text(
        "credential refresh rotates the drive token; a lost answer is retried with the old one; reusing it after the new one was used revokes the family",
        || async {
            let v = signup.lock().unwrap().clone();
            let id = v["drive"]["id"].as_str().unwrap_or("").to_string();
            let old = v["drive_token"].as_str().unwrap_or("").to_string();
            let (st, r1) = post(
                format!("/v1/drives/{id}/credentials"),
                json!({}),
                Some(old.clone()),
            )
            .await?;
            expect(
                st == 200 && !r1["drive_token"].is_null(),
                format!("refresh {st} {r1}"),
            )?;
            let new = r1["drive_token"].as_str().unwrap_or("").to_string();
            expect(new != old, "token did not rotate".into())?;
            expect(
                r1["nodes"]
                    .as_array()
                    .map(|a| !a.is_empty())
                    .unwrap_or(false)
                    && !r1["drive"]["location"]["endpoint"].is_null(),
                "no node list / endpoint".into(),
            )?;
            // the answer was lost: until the token it answered is presented, the old token
            // refreshes again (AZDRIVE-INTEGRATION 4)
            let (st_again, r_again) = post(
                format!("/v1/drives/{id}/credentials"),
                json!({}),
                Some(old.clone()),
            )
            .await?;
            let answered = r_again["drive_token"].as_str().unwrap_or("").to_string();
            expect(
                st_again == 200 && !answered.is_empty(),
                format!("lost-answer retry {st_again} {r_again}"),
            )?;
            // the answered token's first use ends that grace
            let (st_used, r_used) = post(
                format!("/v1/drives/{id}/credentials"),
                json!({}),
                Some(answered),
            )
            .await?;
            let newest = r_used["drive_token"].as_str().unwrap_or("").to_string();
            expect(
                st_used == 200 && !newest.is_empty(),
                format!("refresh with the answered token {st_used} {r_used}"),
            )?;
            let (st2, r2) =
                post(format!("/v1/drives/{id}/credentials"), json!({}), Some(old)).await?;
            expect(
                st2 == 401 && r2["error"] == "token_reuse",
                format!("reuse {st2} {r2}"),
            )?;
            let (st3, _) =
                post(format!("/v1/drives/{id}/credentials"), json!({}), Some(newest)).await?;
            expect(st3 == 401, format!("family should be revoked, got {st3}"))?;
            // nodes pick the revocation up on their next poll
            let c = s3_from(&r1);
            let mut last = 0;
            for _ in 0..20 {
                let r = send(&t.http, c.head_object((t.now)(), "hello.txt"))
                    .await
                    .map_err(|e| e.to_string())?;
                last = r.0;
                if r.0 == 403 {
                    expect(
                        header(&r.1, "x-azlin-error") == Some("credentials_revoked"),
                        format!("x-azlin-error {:?}", header(&r.1, "x-azlin-error")),
                    )?;
                    return Ok("rotated, reuse detected, nodes cut the credentials off".into());
                }
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            }
            Err(format!(
                "credentials still accepted after revocation (last status {last})"
            ))
        },
    )
    .await;

    s.run_text(
        "checkout: card 4242 approves, 4000...0002 declines, bank transfer approves after 5 s",
        || async {
            let (st, none) = post(
                "/v1/checkout".into(),
                json!({"tier": "1TB", "method": "card", "months": 3}),
                None,
            )
            .await?;
            expect(
                st == 400 && none["error"] == "claim_key_required",
                format!("a checkout without a claim key: {st} {none}"),
            )?;
            let (secret, claim_key) = claim_pair();
            let (st, ck) = post(
                "/v1/checkout".into(),
                priced(json!({
                    "tier": "1TB", "method": "card", "months": 3, "vat_country": "DE",
                    "claim_key": claim_key,
                }))
                .await?,
                None,
            )
            .await?;
            expect(st == 201 && !ck["pay_url"].is_null(), format!("{st} {ck}"))?;
            let id = ck["checkout_id"].as_str().unwrap_or("").to_string();
            // three months at the active ladder's price of the tier
            let (_, tiers) = getj("/v1/tiers".into(), None).await?;
            let month = tiers["tiers"]
                .as_array()
                .and_then(|a| a.iter().find(|t| t["id"] == "1TB"))
                .and_then(|t| t["price_cents_month"].as_i64())
                .ok_or_else(|| format!("no 1TB tier in {tiers}"))?;
            expect(
                ck["amount_cents"] == 3 * month,
                format!("amount {} for 3 x {month}", ck["amount_cents"]),
            )?;
            let (st, p) = post(
                format!("/v1/checkout/{id}/pay"),
                json!({"card_number": "4242 4242 4242 4242", "withdrawal_consent": true}),
                None,
            )
            .await?;
            expect(
                st == 200 && p["status"] == "approved",
                format!("pay {st} {p}"),
            )?;
            let (st, g) = getj(format!("/v1/checkout/{id}"), None).await?;
            expect(
                st == 200 && g["status"] == "approved" && g["signup"].is_null(),
                format!("poll {st} {g}"),
            )?;
            let signup = open_signup(&secret, &id, &g)?;
            expect(
                !signup["drive_token"].is_null() && !signup["drive"]["id"].is_null(),
                format!("the opened signup: {signup}"),
            )?;
            let (other, _) = claim_pair();
            expect(
                open_signup(&other, &id, &g).is_err(),
                "another claim key opened the sealed signup".into(),
            )?;
            let (st, g2) = getj(format!("/v1/checkout/{id}"), None).await?;
            expect(
                st == 200 && g2["sealed_signup"] == g["sealed_signup"] && g2["signup"].is_null(),
                format!("the sealed signup stays for the next poll: {st} {g2}"),
            )?;
            let (_, claim2) = claim_pair();
            let (_, ck2) = post(
                "/v1/checkout".into(),
                priced(
                    json!({"tier": "100GB", "method": "card", "months": 1, "claim_key": claim2}),
                )
                .await?,
                None,
            )
            .await?;
            let id2 = ck2["checkout_id"].as_str().unwrap_or("").to_string();
            let (_, p2) = post(
                format!("/v1/checkout/{id2}/pay"),
                json!({"card_number": "4000 0000 0000 0002"}),
                None,
            )
            .await?;
            expect(p2["status"] == "declined", format!("decline {p2}"))?;
            let (_, claim3) = claim_pair();
            let (_, ck3) = post(
                "/v1/checkout".into(),
                priced(json!({
                    "tier": "100GB", "method": "bank_transfer", "months": 12,
                    "claim_key": claim3,
                }))
                .await?,
                None,
            )
            .await?;
            let id3 = ck3["checkout_id"].as_str().unwrap_or("").to_string();
            let (st, p3) = post(
                format!("/v1/checkout/{id3}/pay"),
                json!({"bank_transfer": true}),
                None,
            )
            .await?;
            expect(
                st == 202 && p3["status"] == "pending",
                format!("bank transfer {st} {p3}"),
            )?;
            // pending at first, approved within 15 s: polled, not one fixed sleep (TESTREVIEW27
            // e2e.rs:1131), and pending before its 5 s are up
            let started = std::time::Instant::now();
            let (_, g3) = getj(format!("/v1/checkout/{id3}"), None).await?;
            expect(g3["status"] == "pending", "should still be pending".into())?;
            let mut last = g3["status"].clone();
            let mut approved_after = None;
            while started.elapsed() < std::time::Duration::from_secs(15) {
                let (_, g) = getj(format!("/v1/checkout/{id3}"), None).await?;
                last = g["status"].clone();
                if last == "approved" {
                    approved_after = Some(started.elapsed());
                    break;
                }
                if started.elapsed() < std::time::Duration::from_secs(4) {
                    expect(last == "pending", format!("before its 5 s: {last}"))?;
                }
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            }
            expect(last == "approved", format!("after 15 s: {last}"))?;
            // an approval seen within the first 4 s broke the loop before the check above: it is
            // checked here (TESTREVIEW27 e2e.rs:1218)
            let after =
                approved_after.ok_or_else(|| "approved, but no poll saw when".to_string())?;
            expect(
                after >= std::time::Duration::from_secs(4),
                format!("approved after {} ms, before its 5 s", after.as_millis()),
            )?;
            Ok(format!(
                "approve, decline, delayed approval after {} ms",
                started.elapsed().as_millis()
            ))
        },
    )
    .await;

    s.run_text("blind period tokens: issue with the sealed issue key one month at a time, redeem once each, no timestamps", || async {
        let (secret, claim_key) = claim_pair();
        let order = priced(json!({"tier": "100GB", "method": "sepa", "months": 3, "claim_key": claim_key})).await?;
        let (_, ck) = post("/v1/checkout".into(), order, None).await?;
        let id = ck["checkout_id"].as_str().unwrap_or("").to_string();
        let (st, p) = post(format!("/v1/checkout/{id}/pay"), json!({"iban": "DE89 3704 0044 0532 0130 00"}), None).await?;
        expect(st == 200 && p["status"] == "approved", format!("iban {st} {p}"))?;
        let (_, g) = getj(format!("/v1/checkout/{id}"), None).await?;
        let signup = open_signup(&secret, &id, &g)?;
        let drive = signup["drive"]["id"].as_str().unwrap_or("").to_string();
        let token = signup["drive_token"].as_str().unwrap_or("").to_string();
        let (st, keys) = getj("/v1/tokens/keys".into(), None).await?;
        expect(st == 200, format!("keys {st}"))?;
        let k = keys["keys"].as_array().and_then(|a| a.iter().find(|k| k["tier"] == "100GB")).cloned().ok_or("no 100GB key")?;
        let pem = k["public_key_pem"].as_str().unwrap_or("").to_string();
        let year = k["year"].as_i64().unwrap_or(0);
        // the key the tokens are blinded for travels with the request (a year may turn meanwhile)
        let key_id = k["key_id"].as_str().unwrap_or("").to_string();
        let mut client_tokens = Vec::new();
        let mut blinded = Vec::new();
        for _ in 0..3 {
            let (ct, b) = azlin_token::blind::client_blind(&pem, "100GB", year)?;
            client_tokens.push(ct);
            blinded.push(b);
        }
        // the issue key comes only inside the sealed signup (AZLINSEC17 F24): the checkout id alone,
        // which the provider knows, issues nothing
        let issue_key = signup["period_tokens"]["issue_key"].as_str().unwrap_or("").to_string();
        expect(!issue_key.is_empty(), format!("no period_tokens.issue_key in the signup: {signup}"))?;
        expect(signup["period_tokens"]["months"] == 3, format!("period_tokens {}", signup["period_tokens"]))?;
        // one month at a time: the first is due at the approval, the next 30 days later
        let one = vec![blinded[0].clone()];
        let (st, bare) = post("/v1/tokens/issue".into(), json!({"checkout_id": id, "blinded": one}), None).await?;
        expect(st == 400 && bare["error"] == "issue_key_required", format!("no issue key: {st} {bare}"))?;
        let (st, wrong) = post("/v1/tokens/issue".into(), json!({"checkout_id": id, "issue_key": "AAAA", "key_id": key_id, "blinded": one}), None).await?;
        expect(st == 403 && wrong["error"] == "issue_key_wrong", format!("a wrong issue key: {st} {wrong}"))?;
        let (st, unnamed) = post("/v1/tokens/issue".into(), json!({"checkout_id": id, "issue_key": issue_key, "blinded": one}), None).await?;
        expect(st == 400 && unnamed["error"] == "key_id_required", format!("no key_id: {st} {unnamed}"))?;
        let stale = format!("100GB/{}", year - 1);
        let (st, changed) = post("/v1/tokens/issue".into(), json!({"checkout_id": id, "issue_key": issue_key, "key_id": stale, "blinded": one}), None).await?;
        expect(st == 409 && changed["error"] == "key_changed" && changed["key_id"] == key_id.as_str(), format!("a key the server no longer issues with: {st} {changed}"))?;
        let (st, all) = post("/v1/tokens/issue".into(), json!({"checkout_id": id, "issue_key": issue_key, "key_id": key_id, "blinded": blinded}), None).await?;
        expect(st == 409 && all["error"] == "not_due" && all["schedule"]["issued"] == 0, format!("the whole prepay at once: {st} {all}"))?;
        let (st, issued) = post("/v1/tokens/issue".into(), json!({"checkout_id": id, "issue_key": issue_key, "key_id": key_id, "blinded": one}), None).await?;
        expect(st == 200 && issued["schedule"]["months"] == 3 && issued["schedule"]["issued"] == 1, format!("issue {st} {issued}"))?;
        expect(issued["schedule"]["next_issue_at"].is_string(), format!("the next month's date: {issued}"))?;
        // the same request again (its answer was lost): the same answer, nothing counted twice
        let (st, replay) = post("/v1/tokens/issue".into(), json!({"checkout_id": id, "issue_key": issue_key, "key_id": key_id, "blinded": one}), None).await?;
        expect(st == 200 && replay["blind_signatures"] == issued["blind_signatures"], format!("the same request again: {st} {replay}"))?;
        let sigs: Vec<String> = issued["blind_signatures"].as_array().unwrap_or(&vec![]).iter().filter_map(|s| s.as_str().map(String::from)).collect();
        expect(sigs.len() == 1, format!("{} signatures", sigs.len()))?;
        let (st, early) = post("/v1/tokens/issue".into(), json!({"checkout_id": id, "issue_key": issue_key, "key_id": key_id, "blinded": [blinded[1]]}), None).await?;
        expect(st == 409 && early["error"] == "not_due", format!("the second month before it is due: {st} {early}"))?;
        let (sig, rnd) = azlin_token::blind::client_finalize(&pem, "100GB", year, &client_tokens[0], &sigs[0])?;
        let body = json!({"tier": "100GB", "year": year, "nonce": client_tokens[0].nonce_hex, "signature": sig, "randomizer": rnd});
        let (st, r) = post(format!("/v1/drives/{drive}/redeem"), body.clone(), Some(token.clone())).await?;
        expect(st == 200 && !r["period_until"].is_null(), format!("redeem {st} {r}"))?;
        // the same token again from the same drive (a lost answer): the same period, not a second month
        let (st2, r2) = post(format!("/v1/drives/{drive}/redeem"), body.clone(), Some(token.clone())).await?;
        expect(st2 == 200 && r2["period_until"] == r["period_until"], format!("the same token again {st2} {r2}"))?;
        // TESTREVIEW27 (e2e.rs:1198): the same token on another drive buys nothing there
        let (_, other) = post("/v1/drives".into(), json!({"tier": "100GB"}), None).await?;
        let b = other["drive"]["id"].as_str().unwrap_or("").to_string();
        let b_token = other["drive_token"].as_str().unwrap_or("").to_string();
        // both reads answered (TESTREVIEW27 e2e.rs:1298: a failing read compared null with null)
        let (st_before, before) = getj(format!("/v1/drives/{b}"), Some(b_token.clone())).await?;
        expect(st_before == 200, format!("the drive before: {st_before} {before}"))?;
        let (st3, used) = post(format!("/v1/drives/{b}/redeem"), body, Some(b_token.clone())).await?;
        expect(st3 == 409 && used["error"] == "token_used", format!("a spent token on another drive: {st3} {used}"))?;
        let (st_after, after) = getj(format!("/v1/drives/{b}"), Some(b_token)).await?;
        expect(st_after == 200, format!("the drive after: {st_after} {after}"))?;
        expect(after["period_until"] == before["period_until"], format!("its period moved: {} -> {}", before["period_until"], after["period_until"]))?;
        Ok("1 of 3 issued, the next not due, redeemed once, refused on another drive".into())
    })
    .await;

    s.run_text(
        "vouchers: AZLIN-TEST-1M creates a drive, a second redemption of a real code fails",
        || async {
            let (st, v) = post(
                "/v1/vouchers/redeem".into(),
                json!({"code": "AZLIN-TEST-1M", "tier": "100GB"}),
                None,
            )
            .await?;
            expect(
                st == 201 && !v["drive_token"].is_null(),
                format!("{st} {v}"),
            )?;
            let (st, bad) = post(
                "/v1/vouchers/redeem".into(),
                json!({"code": "AZ-NOPE"}),
                None,
            )
            .await?;
            expect(
                st == 400 && bad["error"] == "voucher_invalid",
                format!("{st} {bad}"),
            )?;
            Ok("test voucher accepted, bad code rejected".into())
        },
    )
    .await;

    // TESTREVIEW27 (e2e.rs:1205): a real voucher redeems once - two claimants at the same moment
    // get one drive between them, and a later one none
    s.run_text(
        "vouchers: a real code redeems once, also asked twice at once",
        || async {
            let issued = super::purchase::azctl(&[
                "voucher", "issue", "--tier", "100GB", "--months", "1", "--count", "1",
            ])?;
            let code = issued["codes"][0]
                .as_str()
                .ok_or_else(|| format!("no code: {issued}"))?
                .to_string();
            let body = json!({"code": code, "tier": "100GB"});
            let (a, b) = tokio::join!(
                post("/v1/vouchers/redeem".into(), body.clone(), None),
                post("/v1/vouchers/redeem".into(), body.clone(), None)
            );
            let (a, b) = (a?, b?);
            let made = [&a, &b].iter().filter(|(st, _)| *st == 201).count();
            expect(
                made == 1,
                format!("two at once: {} {} / {} {}", a.0, a.1, b.0, b.1),
            )?;
            let refused = if a.0 == 201 { &b } else { &a };
            expect(
                refused.0 == 400 && refused.1["error"] == "voucher_invalid",
                format!("the second: {} {}", refused.0, refused.1),
            )?;
            let (st, late) = post("/v1/vouchers/redeem".into(), body, None).await?;
            expect(
                st == 400 && late["error"] == "voucher_invalid",
                format!("a later claimant: {st} {late}"),
            )?;
            Ok("one drive for one voucher".into())
        },
    )
    .await;

    s.run_text(
        "lockdown from a trusted device revokes every other family and the nodes cut them off",
        || async {
            let (_, v) = post("/v1/drives".into(), json!({"tier": "100GB"}), None).await?;
            let id = v["drive"]["id"].as_str().unwrap_or("").to_string();
            let owner = v["drive_token"].as_str().unwrap_or("").to_string();
            let (st, m) = post(
                format!("/v1/drives/{id}/members"),
                json!({"member": "laptop2"}),
                Some(owner.clone()),
            )
            .await?;
            expect(st == 201, format!("member {st} {m}"))?;
            let other = m["drive_token"].as_str().unwrap_or("").to_string();
            let (st, oc) = post(
                format!("/v1/drives/{id}/credentials"),
                json!({}),
                Some(other.clone()),
            )
            .await?;
            expect(st == 200, format!("other creds {st}"))?;
            let other_s3 = s3_from(&oc);
            let r = send(
                &t.http,
                other_s3.put_object((t.now)(), "before.txt", b"x".to_vec(), "", vec![]),
            )
            .await
            .map_err(|e| e.to_string())?;
            expect(r.0 == 200, format!("other put before lockdown {}", r.0))?;
            let (st, l) = post(
                format!("/v1/drives/{id}/lockdown"),
                json!({}),
                Some(owner.clone()),
            )
            .await?;
            expect(
                st == 200 && !l["drive_token"].is_null() && !l["credentials"].is_null(),
                format!("lockdown {st} {l}"),
            )?;
            let (st2, _) = post(
                format!("/v1/drives/{id}/credentials"),
                json!({}),
                Some(oc["drive_token"].as_str().unwrap_or("").to_string()),
            )
            .await?;
            expect(st2 == 401, format!("the other device must be out: {st2}"))?;
            let mut last = 0;
            for _ in 0..20 {
                let r = send(
                    &t.http,
                    other_s3.put_object((t.now)(), "after.txt", b"x".to_vec(), "", vec![]),
                )
                .await
                .map_err(|e| e.to_string())?;
                last = r.0;
                if r.0 == 403 {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            }
            expect(
                last == 403,
                format!("other device still writes after lockdown ({last})"),
            )?;
            let new_s3 = s3_from(&l);
            let r = send(
                &t.http,
                new_s3.put_object((t.now)(), "after.txt", b"y".to_vec(), "", vec![]),
            )
            .await
            .map_err(|e| e.to_string())?;
            expect(
                r.0 == 200,
                format!("the locking device keeps working: {}", r.0),
            )?;
            let (st, info) = getj(
                format!("/v1/drives/{id}"),
                Some(l["drive_token"].as_str().unwrap_or("").to_string()),
            )
            .await?;
            expect(
                st == 200 && info["members"].is_array(),
                format!("info {st} {info}"),
            )?;
            Ok("other device cut off within the poll interval".into())
        },
    )
    .await;

    s.run_text(
        "canary routing (D53): test drives get the newest release first, normal drives last",
        || async {
            let dev = super::super::dev::load_dev().map_err(|e| e.to_string())?;
            let (_, normal) = post("/v1/drives".into(), json!({"tier": "100GB"}), None).await?;
            let (_, canary) = post(
                "/v1/drives".into(),
                json!({"tier": "100GB", "canary": true}),
                None,
            )
            .await?;
            let names = |v: &Value| -> Result<Vec<String>, String> {
                v["nodes"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|n| n["name"].as_str().map(String::from))
                            .collect()
                    })
                    .ok_or_else(|| format!("no nodes in {v}"))
            };
            let (nn, cn) = (names(&normal)?, names(&canary)?);
            expect(
                nn.len() == dev.nodes.len() && cn.len() == dev.nodes.len(),
                format!("node lists: {nn:?} {cn:?}"),
            )?;
            let Some(newest) = dev
                .canary_release
                .as_ref()
                .and_then(|_| dev.nodes.last().map(|n| n.name.clone()))
            else {
                expect(
                    nn == cn,
                    "without a canary release both lists are in slot order".into(),
                )?;
                return Ok("no canary release configured; slot order".into());
            };
            let canary_first = cn.first() == Some(&newest);
            let normal_last = nn.last() == Some(&newest);
            // the override takes effect with the node's first heartbeat; allow one refresh
            expect(
                canary_first && normal_last,
                format!("canary {cn:?}, normal {nn:?}, newest {newest}"),
            )?;
            Ok(format!("canary {cn:?}; normal {nn:?}"))
        },
    )
    .await;

    // a drive whose doc.txt is v1, then v2, then deleted, restored as of v1's time; with how many
    // seconds the nodes' clock stood behind this machine's when v1 was written
    let restore_as_of = || async {
        let (_, v) = post("/v1/drives".into(), json!({"tier": "100GB"}), None).await?;
        let id = v["drive"]["id"].as_str().unwrap_or("").to_string();
        let tok = v["drive_token"].as_str().unwrap_or("").to_string();
        let c = s3_from(&v);
        let r = send(
            &t.http,
            c.put_object((t.now)(), "doc.txt", b"v1".to_vec(), "", vec![]),
        )
        .await
        .map_err(|e| e.to_string())?;
        expect(
            r.0 == 200,
            format!("put {} {}", r.0, String::from_utf8_lossy(&r.2)),
        )?;
        let here = azlin_proto::time::unix_now();
        // "as of" is a time on the servers' clock, as a version's LastModified names it: this
        // machine's clock may differ from a node's by more than the seconds between the two
        // versions (a VM's clock started from its whole-second RTC)
        let r = send(&t.http, c.head_object((t.now)(), "doc.txt"))
            .await
            .map_err(|e| e.to_string())?;
        let lm = header(&r.1, "last-modified").ok_or("no last-modified on v1")?;
        let as_of =
            azlin_proto::time::parse_http_date(lm).ok_or(format!("bad last-modified {lm}"))?;
        tokio::time::sleep(std::time::Duration::from_millis(2200)).await;
        let r = send(
            &t.http,
            c.put_object((t.now)(), "doc.txt", b"v2-ransomware".to_vec(), "", vec![]),
        )
        .await
        .map_err(|e| e.to_string())?;
        expect(r.0 == 200, "overwrite".into())?;
        let r = send(&t.http, c.delete_object((t.now)(), "doc.txt"))
            .await
            .map_err(|e| e.to_string())?;
        expect(r.0 == 204, "delete".into())?;
        let (st, rr) = post(
            format!("/v1/drives/{id}/restore"),
            json!({"prefix": "", "as_of": as_of}),
            Some(tok.clone()),
        )
        .await?;
        expect(st == 202, format!("restore {st} {rr}"))?;
        let rid = rr["request_id"].as_str().unwrap_or("").to_string();
        let mut status = String::new();
        for _ in 0..40 {
            let (_, g) = getj(format!("/v1/drives/{id}/restore/{rid}"), Some(tok.clone())).await?;
            status = g["status"].as_str().unwrap_or("").to_string();
            if status == "done" || status == "failed" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
        expect(status == "done", format!("restore status {status}"))?;
        let r = send(&t.http, c.get_object((t.now)(), "doc.txt", None, vec![]))
            .await
            .map_err(|e| e.to_string())?;
        expect(
            r.0 == 200 && r.2 == b"v1",
            format!("after restore: {} {:?}", r.0, String::from_utf8_lossy(&r.2)),
        )?;
        Ok::<(String, i64), String>(("doc.txt is v1 again".into(), here - as_of))
    };
    s.run_text(
        "restore as of a time brings a deleted object back (D38)",
        || async { restore_as_of().await.map(|(done, _)| done) },
    )
    .await;
    // the same with every node's clock 2 s behind this machine's, as a VM's may stand (it starts
    // from the whole-second RTC): "as of" taken on this machine's clock made v2 current there
    let shifted = shift_node_clocks(-2).await;
    let what =
        "restore as of a time brings a deleted object back with the nodes' clocks 2 s behind (D38)";
    if shifted.is_empty() {
        s.skip(what, "skipped: no node of this stack takes test faults");
        return s;
    }
    s.run_text(what, || async {
        let (done, behind) = restore_as_of().await?;
        expect(
            behind >= 2,
            format!("the nodes' clocks stood {behind} s behind this machine's, not 2"),
        )?;
        Ok(format!("{done}, the nodes {behind} s behind"))
    })
    .await;
    // a clock left shifted skews every later check of this stack: its reset is a check too
    s.run_text("the nodes' clocks are this machine's again", || async {
        for n in &shifted {
            super::dev_helpers::set_fault(n, json!({"clock_offset": 0})).await?;
        }
        Ok(format!("{} nodes", shifted.len()))
    })
    .await;
    s
}

/// Shifts the clock of every node of the dev stack that takes test faults by `secs`; the nodes
/// it shifted, for the caller to put back on this machine's clock (the dev nodes run on it).
/// Shared folders (S14) on the running stack: a grantee's writes into the owner's folder count
/// against the share's cap and never against the owner's quota; its credentials name only the
/// folder; ending the share cuts them, and the folder's files are the owner's from then on.
pub async fn share_flow(t: &Target, token_url: &str) -> Suite {
    let mut s = Suite::new("shares");
    let http = t.http.clone();
    let call = |method: &'static str, path: String, body: Value, bearer: Option<String>| {
        let http = http.clone();
        let url = format!("{token_url}{path}");
        async move {
            let mut r = match method {
                "GET" => http.get(&url),
                "DELETE" => http.delete(&url),
                _ => http.post(&url).json(&body),
            };
            if let Some(b) = bearer {
                r = r.bearer_auth(b);
            }
            let resp = r.send().await.map_err(|e| e.to_string())?;
            let st = resp.status().as_u16();
            let v: Value = resp.json().await.unwrap_or(Value::Null);
            Ok::<(u16, Value), String>((st, v))
        }
    };
    // (drive id, drive token, signup answer) of the owner and the grantee
    let owner = Arc::new(std::sync::Mutex::new((
        String::new(),
        String::new(),
        Value::Null,
    )));
    let grantee = Arc::new(std::sync::Mutex::new((
        String::new(),
        String::new(),
        Value::Null,
    )));
    let share = Arc::new(std::sync::Mutex::new((String::new(), Value::Null)));
    const CAP: u64 = 300_000;

    s.run_text("two drives sign up", || async {
        for who in [&owner, &grantee] {
            let (st, v) = call("POST", "/v1/drives".into(), json!({"tier": "100GB"}), None).await?;
            expect(st == 201, format!("{st} {v}"))?;
            let id = v["drive"]["id"].as_str().unwrap_or("").to_string();
            let tok = v["drive_token"].as_str().unwrap_or("").to_string();
            *who.lock().unwrap() = (id, tok, v);
        }
        Ok("owner and grantee".into())
    })
    .await;

    // the drive token rotates at every grant call's refresh; these calls never refresh, so the
    // signup's token stays the one to use
    s.run_text(
        "the owner shares a folder; credentials wait for the grantee",
        || async {
            let (oid, otok, _) = owner.lock().unwrap().clone();
            let (gid, gtok, _) = grantee.lock().unwrap().clone();
            let body =
                json!({"prefix": "shared/", "grantee": gid, "perms": "rw", "cap_bytes": CAP});
            let (st, v) =
                call("POST", format!("/v1/drives/{oid}/shares"), body, Some(otok)).await?;
            expect(st == 201, format!("share {st} {v}"))?;
            let sid = v["share"]["id"].as_str().unwrap_or("").to_string();
            let (st, v) = call(
                "POST",
                format!("/v1/drives/{gid}/shares/{sid}/credentials"),
                json!({}),
                Some(gtok),
            )
            .await?;
            expect(st == 403, format!("before it is taken: {st} {v}"))?;
            *share.lock().unwrap() = (sid.clone(), Value::Null);
            Ok(sid)
        },
    )
    .await;

    s.run_text(
        "the grantee takes it and writes into the folder, within the cap",
        || async {
            let (gid, gtok, _) = grantee.lock().unwrap().clone();
            let (sid, _) = share.lock().unwrap().clone();
            let (st, v) = call(
                "POST",
                format!("/v1/drives/{gid}/shares/{sid}/accept"),
                json!({}),
                Some(gtok.clone()),
            )
            .await?;
            expect(st == 200, format!("accept {st} {v}"))?;
            let (st, v) = call(
                "POST",
                format!("/v1/drives/{gid}/shares/{sid}/credentials"),
                json!({}),
                Some(gtok),
            )
            .await?;
            expect(st == 200, format!("credentials {st} {v}"))?;
            let c = share_client(&v);
            // the nodes take the share at their next poll of the control tables
            let deadline = Instant::now() + std::time::Duration::from_secs(90);
            loop {
                let r = send(
                    &t.http,
                    c.put_object(
                        (t.now)(),
                        "shared/one.bin",
                        data(100_000, 1),
                        "application/octet-stream",
                        vec![],
                    ),
                )
                .await
                .map_err(|e| e.to_string())?;
                if r.0 == 200 {
                    break;
                }
                if Instant::now() > deadline {
                    return Err(format!(
                        "the share's first write: {} {}",
                        r.0,
                        String::from_utf8_lossy(&r.2)
                    ));
                }
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            }
            let out = send(
                &t.http,
                c.put_object(
                    (t.now)(),
                    "outside.bin",
                    data(10, 2),
                    "application/octet-stream",
                    vec![],
                ),
            )
            .await
            .map_err(|e| e.to_string())?;
            expect(out.0 == 403, format!("outside the folder: {}", out.0))?;
            let big = send(
                &t.http,
                c.put_object(
                    (t.now)(),
                    "shared/big.bin",
                    data(250_000, 3),
                    "application/octet-stream",
                    vec![],
                ),
            )
            .await
            .map_err(|e| e.to_string())?;
            // refused for the cap, not any refusal (a 500 or a 503 passed; TESTREVIEW27 e2e.rs:1619)
            {
                use azlin_proto::errors::AzlinError;
                let (status, _) = AzlinError::QuotaExceeded.s3();
                let code = header(&big.1, "x-azlin-error");
                expect(
                    big.0 == status && code == Some(AzlinError::QuotaExceeded.as_str()),
                    format!("past the cap: {} {code:?}", big.0),
                )?;
            }
            let head = send(
                &t.http,
                c.build(
                    (t.now)(),
                    "HEAD",
                    c.bucket_path(),
                    vec![],
                    vec![],
                    vec![],
                    "",
                ),
            )
            .await
            .map_err(|e| e.to_string())?;
            let used = header(&head.1, "x-azlin-used-bytes")
                .unwrap_or("")
                .to_string();
            let quota = header(&head.1, "x-azlin-quota-bytes")
                .unwrap_or("")
                .to_string();
            expect(
                used == "100000" && quota == CAP.to_string(),
                format!("the share's own usage: {used} of {quota}"),
            )?;
            *share.lock().unwrap() = (sid, v);
            Ok(format!("{used} of {quota} bytes"))
        },
    )
    .await;

    s.run_text(
        "the owner's quota does not count the grantee's bytes",
        || async {
            let (_, _, ov) = owner.lock().unwrap().clone();
            let c = owner_client(&ov);
            let head = send(
                &t.http,
                c.build(
                    (t.now)(),
                    "HEAD",
                    c.bucket_path(),
                    vec![],
                    vec![],
                    vec![],
                    "",
                ),
            )
            .await
            .map_err(|e| e.to_string())?;
            let used = header(&head.1, "x-azlin-used-bytes")
                .unwrap_or("")
                .to_string();
            expect(used == "0", format!("the owner's used bytes: {used}"))?;
            let r = send(
                &t.http,
                c.put_object(
                    (t.now)(),
                    "mine.txt",
                    b"my own work".to_vec(),
                    "text/plain",
                    vec![],
                ),
            )
            .await
            .map_err(|e| e.to_string())?;
            expect(r.0 == 200, format!("the owner's own write: {}", r.0))?;
            Ok("owner pays for its own only".into())
        },
    )
    .await;

    s.run_text(
        "revoking ends the share's credentials; its files are the owner's",
        || async {
            let (oid, otok, ov) = owner.lock().unwrap().clone();
            let (sid, sv) = share.lock().unwrap().clone();
            let (st, v) = call(
                "DELETE",
                format!("/v1/drives/{oid}/shares/{sid}"),
                json!({}),
                Some(otok),
            )
            .await?;
            expect(st == 200, format!("revoke {st} {v}"))?;
            let c = share_client(&sv);
            let deadline = Instant::now() + std::time::Duration::from_secs(90);
            loop {
                let r = send(
                    &t.http,
                    c.get_object((t.now)(), "shared/one.bin", None, vec![]),
                )
                .await
                .map_err(|e| e.to_string())?;
                // refused as revoked, not any 403 (TESTREVIEW27 e2e.rs:1713)
                let code = header(&r.1, "x-azlin-error");
                if r.0 == 403 && code == Some("credentials_revoked") {
                    break;
                }
                if Instant::now() > deadline {
                    return Err(format!("the revoked share still reads: {} {code:?}", r.0));
                }
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            }
            let oc = owner_client(&ov);
            let head = send(
                &t.http,
                oc.build(
                    (t.now)(),
                    "HEAD",
                    oc.bucket_path(),
                    vec![],
                    vec![],
                    vec![],
                    "",
                ),
            )
            .await
            .map_err(|e| e.to_string())?;
            let used = header(&head.1, "x-azlin-used-bytes")
                .unwrap_or("")
                .to_string();
            let want = (100_000 + "my own work".len()).to_string();
            expect(
                used == want,
                format!("the owner's used bytes after the share: {used}, want {want}"),
            )?;
            Ok("revoked; the folder is the owner's".into())
        },
    )
    .await;
    s
}

/// The S3 client of a share's credentials answer.
fn share_client(v: &Value) -> S3Client {
    let c = &v["credentials"];
    let creds = azlin_proto::creds::Credentials {
        access_key_id: c["access_key_id"].as_str().unwrap_or("").into(),
        secret_access_key: c["secret_access_key"].as_str().unwrap_or("").into(),
        session_token: c["session_token"].as_str().unwrap_or("").into(),
        expires_at: 0,
    };
    S3Client::new(
        v["location"]["endpoint"].as_str().unwrap_or(""),
        v["location"]["bucket"].as_str().unwrap_or(""),
        &creds,
    )
}

/// The S3 client of a signup answer.
fn owner_client(v: &Value) -> S3Client {
    let c = &v["credentials"];
    let creds = azlin_proto::creds::Credentials {
        access_key_id: c["access_key_id"].as_str().unwrap_or("").into(),
        secret_access_key: c["secret_access_key"].as_str().unwrap_or("").into(),
        session_token: c["session_token"].as_str().unwrap_or("").into(),
        expires_at: 0,
    };
    S3Client::new(
        v["drive"]["location"]["endpoint"].as_str().unwrap_or(""),
        v["drive"]["location"]["bucket"].as_str().unwrap_or(""),
        &creds,
    )
}

async fn shift_node_clocks(secs: i64) -> Vec<super::super::dev::DevNode> {
    let Ok(view) = super::dev_helpers::DevView::load() else {
        return Vec::new();
    };
    let mut shifted = Vec::new();
    for n in &view.nodes {
        if super::dev_helpers::set_fault(n, json!({"clock_offset": secs}))
            .await
            .is_ok()
        {
            shifted.push(n.clone());
        }
    }
    shifted
}

/// `aws s3api` round-trips when the CLI is installed (skipped otherwise).
pub async fn aws_cli(t: &Target) -> Suite {
    let mut s = Suite::new("aws-s3api");
    if !which("aws") {
        s.skip("aws cli present", "skipped: `aws` not installed");
        return s;
    }
    let tmp = tempfile::tempdir().expect("tmp");
    let file = tmp.path().join("in.bin");
    std::fs::write(&file, data(3 * 1024 * 1024 + 5, 7)).expect("write");
    let out = tmp.path().join("out.bin");
    let run = |args: Vec<String>| {
        let t = t.clone();
        async move {
            let o = crate::ctx::async_command("aws")
                .args(["--endpoint-url", &t.endpoint, "--region", "us-east-1"])
                .args(&args)
                // v1 has no --no-cli-pager; the variable works for both
                .env("AWS_PAGER", "")
                .env("AWS_ACCESS_KEY_ID", &t.client.access_key_id)
                .env("AWS_SECRET_ACCESS_KEY", t.client.secret_access_key.expose())
                .env(
                    "AWS_SESSION_TOKEN",
                    t.client
                        .session_token
                        .as_ref()
                        .map(|t| t.expose_owned())
                        .unwrap_or_default(),
                )
                .env("AWS_EC2_METADATA_DISABLED", "true")
                .output()
                .await
                .map_err(|e| e.to_string())?;
            if !o.status.success() {
                return Err(format!(
                    "aws {}: {}",
                    args.join(" "),
                    String::from_utf8_lossy(&o.stderr)
                ));
            }
            Ok(String::from_utf8_lossy(&o.stdout).to_string())
        }
    };
    let b = t.bucket.clone();
    s.run_text(
        "put-object / head-object / get-object / copy-object / delete-object",
        || async {
            run(vec![
                "s3api".into(),
                "put-object".into(),
                "--bucket".into(),
                b.clone(),
                "--key".into(),
                "aws/in.bin".into(),
                "--body".into(),
                file.to_string_lossy().into(),
            ])
            .await?;
            let head = run(vec![
                "s3api".into(),
                "head-object".into(),
                "--bucket".into(),
                b.clone(),
                "--key".into(),
                "aws/in.bin".into(),
            ])
            .await?;
            expect(head.contains("ContentLength"), head.clone())?;
            run(vec![
                "s3api".into(),
                "get-object".into(),
                "--bucket".into(),
                b.clone(),
                "--key".into(),
                "aws/in.bin".into(),
                out.to_string_lossy().into(),
            ])
            .await?;
            expect(
                std::fs::read(&out).ok() == std::fs::read(&file).ok(),
                "bytes differ".into(),
            )?;
            run(vec![
                "s3api".into(),
                "copy-object".into(),
                "--bucket".into(),
                b.clone(),
                "--key".into(),
                "aws/copy.bin".into(),
                "--copy-source".into(),
                format!("{b}/aws/in.bin"),
            ])
            .await?;
            let list = run(vec![
                "s3api".into(),
                "list-objects-v2".into(),
                "--bucket".into(),
                b.clone(),
                "--prefix".into(),
                "aws/".into(),
            ])
            .await?;
            expect(
                list.contains("aws/copy.bin") && list.contains("aws/in.bin"),
                list.clone(),
            )?;
            run(vec![
                "s3api".into(),
                "delete-object".into(),
                "--bucket".into(),
                b.clone(),
                "--key".into(),
                "aws/in.bin".into(),
            ])
            .await?;
            Ok("ok".into())
        },
    )
    .await;
    s.run_text(
        "aws s3 cp of a 20 MiB file uses multipart and reads back",
        || async {
            let bigf = tmp.path().join("big.bin");
            std::fs::write(&bigf, data(20 * 1024 * 1024, 9)).expect("write");
            run(vec![
                "s3".into(),
                "cp".into(),
                bigf.to_string_lossy().into(),
                format!("s3://{b}/aws/big.bin"),
            ])
            .await?;
            let back = tmp.path().join("big.back");
            run(vec![
                "s3".into(),
                "cp".into(),
                format!("s3://{b}/aws/big.bin"),
                back.to_string_lossy().into(),
            ])
            .await?;
            expect(
                std::fs::read(&back).ok() == std::fs::read(&bigf).ok(),
                "bytes differ".into(),
            )?;
            Ok("20 MiB round trip".into())
        },
    )
    .await;
    s
}

/// `rclone` round-trips when installed (skipped otherwise).
pub async fn rclone(t: &Target) -> Suite {
    let mut s = Suite::new("rclone");
    if !which("rclone") {
        s.skip("rclone present", "skipped: `rclone` not installed");
        return s;
    }
    let tmp = tempfile::tempdir().expect("tmp");
    let src = tmp.path().join("src");
    std::fs::create_dir_all(src.join("sub")).expect("mkdir");
    for i in 0..20 {
        std::fs::write(
            src.join(format!("f{i}.bin")),
            data(10_000 + i * 13, i as u64),
        )
        .expect("write");
    }
    std::fs::write(src.join("sub").join("big.bin"), data(6 * 1024 * 1024, 42)).expect("write");
    let dst = tmp.path().join("dst");
    let run = |args: Vec<String>| {
        let t = t.clone();
        async move {
            let o = crate::ctx::async_command("rclone")
                .args(&args)
                .env("RCLONE_CONFIG_AZ_TYPE", "s3")
                .env("RCLONE_CONFIG_AZ_PROVIDER", "Other")
                .env("RCLONE_CONFIG_AZ_ENDPOINT", &t.endpoint)
                .env("RCLONE_CONFIG_AZ_ACCESS_KEY_ID", &t.client.access_key_id)
                .env(
                    "RCLONE_CONFIG_AZ_SECRET_ACCESS_KEY",
                    t.client.secret_access_key.expose(),
                )
                .env(
                    "RCLONE_CONFIG_AZ_SESSION_TOKEN",
                    t.client
                        .session_token
                        .as_ref()
                        .map(|t| t.expose_owned())
                        .unwrap_or_default(),
                )
                .env("RCLONE_CONFIG_AZ_FORCE_PATH_STYLE", "true")
                .env("RCLONE_CONFIG_AZ_REGION", "us-east-1")
                // rclone's AWS SDK cannot load a custom bundle through its own transport
                .env_remove("AWS_CA_BUNDLE")
                .output()
                .await
                .map_err(|e| e.to_string())?;
            if !o.status.success() {
                return Err(format!(
                    "rclone {}: {}",
                    args.join(" "),
                    String::from_utf8_lossy(&o.stderr)
                ));
            }
            Ok(String::from_utf8_lossy(&o.stdout).to_string())
        }
    };
    let b = t.bucket.clone();
    s.run_text("rclone copy up, rclone check, rclone copy down", || async {
        run(vec![
            "copy".into(),
            src.to_string_lossy().into(),
            format!("az:{b}/rclone"),
            "--s3-upload-cutoff".into(),
            "5M".into(),
            "--s3-chunk-size".into(),
            "5M".into(),
        ])
        .await?;
        run(vec![
            "check".into(),
            src.to_string_lossy().into(),
            format!("az:{b}/rclone"),
        ])
        .await?;
        run(vec![
            "copy".into(),
            format!("az:{b}/rclone"),
            dst.to_string_lossy().into(),
        ])
        .await?;
        expect(
            std::fs::read(dst.join("sub").join("big.bin")).ok()
                == std::fs::read(src.join("sub").join("big.bin")).ok(),
            "big.bin differs".into(),
        )?;
        let ls = run(vec!["lsf".into(), "-R".into(), format!("az:{b}/rclone")]).await?;
        expect(
            ls.lines().count() >= 21,
            format!("lsf: {}", ls.lines().count()),
        )?;
        Ok("21 files round trip".into())
    })
    .await;
    s
}

fn which(bin: &str) -> bool {
    crate::ctx::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(bin).is_file()))
        .unwrap_or(false)
}
