//! `azctl speed` and `azctl selftest`: the S3 path from the operator's side, with credentials ctl
//! mints itself (the same code the token server runs).
//!
//! `speed` uploads and downloads `count` objects of `size` bytes through each block's endpoint (the
//! load balancer) and, with `--nodes`, through each node directly, timing both ways, and deletes
//! them. `selftest` puts one test object, heads it, reads it back and compares its blake3, finds it
//! in a listing, deletes it and checks it is gone - every step timed; `--nodes` also reads it
//! through every node of the block. The bucket is `--bucket`, else the dev environment's test bucket
//! on its block, else `azlin-selftest-<block>` (made with a 10 GB quota when missing).

use std::time::{Duration, Instant};

use azlin_proto::control::Block;
use azlin_proto::creds::Perms;
use azlin_proto::s3req::{S3Client, SignedRequest};
use serde::Serialize;

use super::dev;
use super::ops::Ops;
use super::out;
use super::signed::Signed;
use azinit::util::now;

/// Bytes a second: `bytes` over `secs`; nothing measured is 0.
pub fn rate(bytes: u64, secs: f64) -> f64 {
    if secs > 0.0 {
        bytes as f64 / secs
    } else {
        0.0
    }
}

/// `size` deterministic pseudo-random bytes for `seed` (xorshift; not compressible, not constant).
pub fn test_body(seed: u64, size: usize) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..size)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

/// The key of a self-test object: its own prefix, the time and a salt.
pub fn selftest_key(now: i64, salt: u16) -> String {
    format!("azctl-selftest/{now}-{salt:04x}.bin")
}

/// One place to talk S3 to: a block's endpoint or one of its nodes.
struct Place {
    target: String,
    kind: &'static str,
    block: String,
    node: Option<String>,
    url: String,
}

/// A block's test bucket, its client and the places to reach the block.
struct Site {
    bucket: String,
    client: S3Client,
    places: Vec<Place>,
}

/// The blocks to test (`--block`, else every block), each with its bucket and credentials.
async fn sites(
    ops: &Ops,
    block: Option<&str>,
    bucket: Option<&str>,
    nodes: bool,
) -> anyhow::Result<Vec<Site>> {
    let blocks: Vec<Signed<Block>> = ops
        .ctl
        .blocks()
        .await?
        .into_iter()
        .filter(|b| block.map(|x| x == b.name).unwrap_or(true))
        .collect();
    if let Some(b) = block {
        if blocks.is_empty() {
            return Err(out::err(out::NOT_FOUND, format!("no block named {b}")));
        }
    }
    let all_nodes = ops.ctl.nodes(None).await?;
    let master = ops.ctl.token_master()?;
    let dev_env = if super::env::Env::of(&ops.env).is_dev() {
        dev::load_dev().ok()
    } else {
        None
    };
    let mut out = Vec::new();
    for b in blocks {
        // a Stop is looked at between blocks: the run is a change (it makes a test bucket), so the
        // driver does not drop it at an await (X-DELTA-OPS-CMD-21)
        crate::ctx::checkpoint()?;
        let name = match (bucket, &dev_env) {
            (Some(x), _) => x.to_string(),
            (None, Some(d)) if d.block_id == b.id => d.test_bucket.clone(),
            (None, _) => {
                let name = format!("azlin-selftest-{}", b.name);
                let exists = ops
                    .ctl
                    .buckets(Some(b.id))
                    .await?
                    .iter()
                    .any(|x| x.name == name && x.deleted_at.is_none());
                if !exists {
                    ops.ctl
                        .bucket_create(
                            &name,
                            &b,
                            azlin_proto::units::ByteSize::gb(10),
                            false,
                            azlin_proto::units::Days::new(14),
                        )
                        .await?;
                    say!("created the test bucket {name} on {}", b.name);
                    // the nodes learn the new bucket on their next poll (a Stop ends the wait)
                    if crate::ctx::sleep(Duration::from_secs(if dev_env.is_some() {
                        3
                    } else {
                        20
                    }))
                    .await
                    {
                        crate::ctx::checkpoint()?;
                    }
                }
                name
            }
        };
        let creds = ops.ctl.issue_creds(
            &master,
            b.id as u32,
            &name,
            "d_selftest",
            Perms::Rw,
            Some("ctl".into()),
        );
        let mut places = vec![Place {
            target: b.name.clone(),
            kind: "endpoint",
            block: b.name.clone(),
            node: None,
            url: b.endpoint.clone(),
        }];
        if nodes {
            for n in all_nodes.iter().filter(|n| n.block_id == b.id) {
                places.push(Place {
                    target: n.name.clone(),
                    kind: "node",
                    block: b.name.clone(),
                    node: Some(n.name.clone()),
                    url: n.public_url.clone(),
                });
            }
        }
        out.push(Site {
            client: S3Client::new(&b.endpoint, &name, &creds),
            bucket: name,
            places,
        });
    }
    Ok(out)
}

fn client_for(c: &S3Client, url: &str) -> S3Client {
    let mut c = c.clone();
    c.endpoint = url.trim_end_matches('/').to_string();
    c
}

/// A signed request sent with its timings: status, time to the response head, total time, body.
async fn send_timed(
    http: &reqwest::Client,
    r: SignedRequest,
) -> Result<(u16, f64, f64, Vec<u8>), String> {
    let method = reqwest::Method::from_bytes(r.method.as_bytes()).map_err(|e| e.to_string())?;
    let mut req = http.request(method, &r.url);
    for (k, v) in &r.headers {
        req = req.header(k, v);
    }
    if !r.body.is_empty() {
        req = req.body(r.body);
    }
    let t = Instant::now();
    let resp = req.send().await.map_err(|e| e.to_string())?;
    let head = t.elapsed().as_secs_f64();
    let status = resp.status().as_u16();
    // the body is what the speed test measures, of the size the test asked for
    #[allow(clippy::disallowed_methods)]
    let body = resp.bytes().await.map_err(|e| e.to_string())?.to_vec();
    Ok((status, head, t.elapsed().as_secs_f64(), body))
}

// ---- speed ------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct SpeedDoc {
    pub size: u64,
    pub count: u32,
    pub bucket: String,
    pub results: Vec<SpeedResult>,
    pub ok: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SpeedResult {
    pub target: String,
    /// `endpoint` | `node`.
    pub kind: String,
    pub block: String,
    pub node: Option<String>,
    pub url: String,
    pub upload_bytes: u64,
    pub upload_secs: f64,
    pub upload_bytes_per_sec: f64,
    pub download_bytes: u64,
    pub download_secs: f64,
    pub download_bytes_per_sec: f64,
    pub first_byte_ms: Option<f64>,
    pub ok: bool,
    pub error: Option<String>,
}

pub struct SpeedOpts {
    pub size: u64,
    pub count: u32,
    pub block: Option<String>,
    pub bucket: Option<String>,
    pub nodes: bool,
}

pub async fn speed(ops: &Ops, o: &SpeedOpts) -> anyhow::Result<SpeedDoc> {
    let sites = sites(ops, o.block.as_deref(), o.bucket.as_deref(), o.nodes).await?;
    let mut results = Vec::new();
    let mut buckets = Vec::new();
    let run = now();
    for site in &sites {
        buckets.push(site.bucket.clone());
        for p in &site.places {
            crate::ctx::checkpoint()?;
            say!("speed: {} ({}) ...", p.target, p.url);
            let c = client_for(&site.client, &p.url);
            let mut r = SpeedResult {
                target: p.target.clone(),
                kind: p.kind.into(),
                block: p.block.clone(),
                node: p.node.clone(),
                url: p.url.clone(),
                upload_bytes: 0,
                upload_secs: 0.0,
                upload_bytes_per_sec: 0.0,
                download_bytes: 0,
                download_secs: 0.0,
                download_bytes_per_sec: 0.0,
                first_byte_ms: None,
                ok: true,
                error: None,
            };
            let keys: Vec<String> = (0..o.count)
                .map(|i| format!("azctl-speed/{run}/{}-{i}.bin", p.target))
                .collect();
            let outcome: Result<(), String> = async {
                for (i, k) in keys.iter().enumerate() {
                    let body = test_body(run as u64 ^ i as u64, o.size as usize);
                    let (st, _, secs, b) = send_timed(
                        &ops.http,
                        c.put_object(now(), k, body, "application/octet-stream", vec![]),
                    )
                    .await?;
                    if st != 200 {
                        return Err(format!(
                            "put {k}: {st} {}",
                            String::from_utf8_lossy(&b)
                                .chars()
                                .take(120)
                                .collect::<String>()
                        ));
                    }
                    r.upload_bytes += o.size;
                    r.upload_secs += secs;
                }
                for k in &keys {
                    let (st, head, secs, b) =
                        send_timed(&ops.http, c.get_object(now(), k, None, vec![])).await?;
                    if st != 200 {
                        return Err(format!("get {k}: {st}"));
                    }
                    if b.len() as u64 != o.size {
                        return Err(format!("get {k}: {} bytes, expected {}", b.len(), o.size));
                    }
                    let fb = head * 1000.0;
                    r.first_byte_ms = Some(r.first_byte_ms.map_or(fb, |x: f64| x.min(fb)));
                    r.download_bytes += o.size;
                    r.download_secs += secs;
                }
                Ok(())
            }
            .await;
            for k in &keys {
                let _ = send_timed(&ops.http, c.delete_object(now(), k)).await;
            }
            r.upload_bytes_per_sec = rate(r.upload_bytes, r.upload_secs);
            r.download_bytes_per_sec = rate(r.download_bytes, r.download_secs);
            if let Err(e) = outcome {
                r.ok = false;
                r.error = Some(e);
            }
            results.push(r);
        }
    }
    buckets.dedup();
    Ok(SpeedDoc {
        size: o.size,
        count: o.count,
        bucket: buckets.join(","),
        ok: results.iter().all(|r| r.ok),
        results,
    })
}

pub fn speed_text(d: &SpeedDoc) -> String {
    let mbit = |b: f64| b * 8.0 / 1_000_000.0;
    let mut out = format!(
        "{} x {} per target, bucket {}\n",
        d.count,
        azinit::util::human_bytes(d.size),
        d.bucket
    );
    for r in &d.results {
        match &r.error {
            None => out.push_str(&format!(
                "  {:<8} {:<8} up {:>8.1} Mbit/s  down {:>8.1} Mbit/s  first byte {} ({})\n",
                r.target,
                r.kind,
                mbit(r.upload_bytes_per_sec),
                mbit(r.download_bytes_per_sec),
                r.first_byte_ms
                    .map(|m| format!("{m:.1} ms"))
                    .unwrap_or_else(|| "-".into()),
                r.url
            )),
            Some(e) => out.push_str(&format!(
                "  {:<8} {:<8} FAILED: {e} ({})\n",
                r.target, r.kind, r.url
            )),
        }
    }
    out
}

// ---- selftest ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct SelftestDoc {
    pub bucket: String,
    pub key: String,
    pub size: u64,
    pub blake3: String,
    pub targets: Vec<SelftestTarget>,
    pub ok: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SelftestTarget {
    pub target: String,
    pub kind: String,
    pub block: String,
    pub node: Option<String>,
    pub url: String,
    pub steps: Vec<Step>,
    pub ok: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Step {
    /// `put` | `head` | `get` | `compare` | `list` | `delete` | `gone`.
    pub step: String,
    pub ok: bool,
    pub ms: f64,
    pub detail: String,
}

pub struct SelftestOpts {
    pub size: u64,
    pub block: Option<String>,
    pub bucket: Option<String>,
    pub nodes: bool,
}

fn step(name: &str, t: Instant, r: Result<String, String>) -> Step {
    let (ok, detail) = match r {
        Ok(d) => (true, d),
        Err(e) => (false, e),
    };
    Step {
        step: name.into(),
        ok,
        ms: t.elapsed().as_secs_f64() * 1000.0,
        detail,
    }
}

fn header<'a>(h: &'a reqwest::header::HeaderMap, name: &str) -> Option<&'a str> {
    h.get(name).and_then(|v| v.to_str().ok())
}

pub async fn selftest(ops: &Ops, o: &SelftestOpts) -> anyhow::Result<SelftestDoc> {
    let sites = sites(ops, o.block.as_deref(), o.bucket.as_deref(), o.nodes).await?;
    let t0 = now();
    let salt = (std::process::id() as u16) ^ (t0 as u16);
    let key = selftest_key(t0, salt);
    let body = test_body(t0 as u64 ^ u64::from(salt), o.size as usize);
    let hash = blake3::hash(&body).to_hex().to_string();
    let mut targets = Vec::new();
    let mut buckets = Vec::new();
    for site in &sites {
        buckets.push(site.bucket.clone());
        let Some(endpoint) = site.places.iter().find(|p| p.kind == "endpoint") else {
            continue;
        };
        crate::ctx::checkpoint()?;
        say!("selftest: {} ({}) ...", endpoint.target, endpoint.url);
        let c = client_for(&site.client, &endpoint.url);
        let mut steps = Vec::new();
        let mut node_targets = Vec::new();
        let t = Instant::now();
        let put = send_timed(
            &ops.http,
            c.put_object(
                now(),
                &key,
                body.clone(),
                "application/octet-stream",
                vec![],
            ),
        )
        .await
        .and_then(|(st, ..)| {
            if st == 200 {
                Ok(st.to_string())
            } else {
                Err(format!("{st}"))
            }
        });
        let stored = put.is_ok();
        steps.push(step("put", t, put));
        if stored {
            let t = Instant::now();
            let head: Result<String, String> = async {
                let r = c.head_object(now(), &key);
                let method =
                    reqwest::Method::from_bytes(r.method.as_bytes()).map_err(|e| e.to_string())?;
                let mut req = ops.http.request(method, &r.url);
                for (k, v) in &r.headers {
                    req = req.header(k, v);
                }
                let resp = req.send().await.map_err(|e| e.to_string())?;
                let st = resp.status().as_u16();
                let len =
                    header(resp.headers(), "content-length").and_then(|l| l.parse::<u64>().ok());
                match (st, len) {
                    (200, Some(l)) if l == o.size => Ok(format!("200, {l} bytes")),
                    (200, l) => Err(format!("200, length {l:?}, expected {}", o.size)),
                    (st, _) => Err(format!("{st}")),
                }
            }
            .await;
            steps.push(step("head", t, head));
            let t = Instant::now();
            let got = send_timed(&ops.http, c.get_object(now(), &key, None, vec![])).await;
            let data = match &got {
                Ok((200, _, _, b)) => Some(b.clone()),
                _ => None,
            };
            steps.push(step(
                "get",
                t,
                match &got {
                    Ok((200, _, _, b)) => Ok(format!("200, {} bytes", b.len())),
                    Ok((st, ..)) => Err(format!("{st}")),
                    Err(e) => Err(e.clone()),
                },
            ));
            let t = Instant::now();
            steps.push(step(
                "compare",
                t,
                match &data {
                    Some(b) if blake3::hash(b).to_hex().as_str() == hash => {
                        Ok("blake3 matches".into())
                    }
                    Some(b) => Err(format!(
                        "blake3 {} != {}",
                        &blake3::hash(b).to_hex().as_str()[..16],
                        &hash[..16]
                    )),
                    None => Err("nothing read".into()),
                },
            ));
            let t = Instant::now();
            let listed = send_timed(&ops.http, c.list_v2(now(), &key, None, 10, None, None))
                .await
                .and_then(|(st, _, _, b)| {
                    if st != 200 {
                        return Err(format!("{st}"));
                    }
                    let page = azlin_proto::s3req::parse_list_v2(&String::from_utf8_lossy(&b));
                    if page.contents.iter().any(|x| x.key == key) {
                        Ok("listed".into())
                    } else {
                        Err("not in the listing".into())
                    }
                });
            steps.push(step("list", t, listed));
            // the object through every node of the block, while it is there
            for p in site.places.iter().filter(|p| p.kind == "node") {
                let n = client_for(&site.client, &p.url);
                let mut nsteps = Vec::new();
                let t = Instant::now();
                let got = send_timed(&ops.http, n.get_object(now(), &key, None, vec![])).await;
                let data = match &got {
                    Ok((200, _, _, b)) => Some(b.clone()),
                    _ => None,
                };
                nsteps.push(step(
                    "get",
                    t,
                    match &got {
                        Ok((200, _, _, b)) => Ok(format!("200, {} bytes", b.len())),
                        Ok((st, ..)) => Err(format!("{st}")),
                        Err(e) => Err(e.clone()),
                    },
                ));
                let t = Instant::now();
                nsteps.push(step(
                    "compare",
                    t,
                    match &data {
                        Some(b) if blake3::hash(b).to_hex().as_str() == hash => {
                            Ok("blake3 matches".into())
                        }
                        Some(_) => Err("blake3 differs".into()),
                        None => Err("nothing read".into()),
                    },
                ));
                node_targets.push(SelftestTarget {
                    target: p.target.clone(),
                    kind: "node".into(),
                    block: p.block.clone(),
                    node: p.node.clone(),
                    url: p.url.clone(),
                    ok: nsteps.iter().all(|s| s.ok),
                    steps: nsteps,
                });
            }
            let t = Instant::now();
            let deleted = send_timed(&ops.http, c.delete_object(now(), &key))
                .await
                .and_then(|(st, ..)| {
                    if st == 204 || st == 200 {
                        Ok(st.to_string())
                    } else {
                        Err(format!("{st}"))
                    }
                });
            steps.push(step("delete", t, deleted));
            let t = Instant::now();
            let gone = send_timed(&ops.http, c.head_object(now(), &key))
                .await
                .and_then(|(st, ..)| {
                    if st == 404 {
                        Ok("404 after delete".into())
                    } else {
                        Err(format!("{st} after delete, expected 404"))
                    }
                });
            steps.push(step("gone", t, gone));
        }
        targets.push(SelftestTarget {
            target: endpoint.target.clone(),
            kind: "endpoint".into(),
            block: endpoint.block.clone(),
            node: None,
            url: endpoint.url.clone(),
            ok: steps.iter().all(|s| s.ok),
            steps,
        });
        targets.extend(node_targets);
    }
    buckets.dedup();
    Ok(SelftestDoc {
        bucket: buckets.join(","),
        key,
        size: o.size,
        blake3: hash,
        ok: !targets.is_empty() && targets.iter().all(|t| t.ok),
        targets,
    })
}

pub fn selftest_text(d: &SelftestDoc) -> String {
    let mut out = format!(
        "{} ({}, blake3 {}) in {}\n",
        d.key,
        azinit::util::human_bytes(d.size),
        &d.blake3[..d.blake3.len().min(16)],
        d.bucket
    );
    for t in &d.targets {
        out.push_str(&format!(
            "  {} {} ({})\n",
            if t.ok { "ok  " } else { "FAIL" },
            t.target,
            t.url
        ));
        for s in &t.steps {
            out.push_str(&format!(
                "    {} {:<8} {:>8.1} ms  {}\n",
                if s.ok { "ok  " } else { "FAIL" },
                s.step,
                s.ms,
                s.detail
            ));
        }
    }
    out.push_str(if d.ok { "ok\n" } else { "FAILED\n" });
    out
}
