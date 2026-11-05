//! `azctl test differential --ops N --seed S` (§16.5, D49): the same random operation sequence (put,
//! get, range, head, list, copy, delete, delete-objects, multipart, conditional) against our cluster and
//! the reference servers `s3s-fs` and MinIO; statuses, bytes, ETags and listings must match except for
//! the differences listed in [`KNOWN`]. The references run as local processes with static keys.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use azlin_proto::s3req::{self, S3Client};

use super::super::build::cache_dir;
use super::{header, send, Suite, Target};

/// Differences that are by design (reference, operation, note). A mismatch that matches one of these is
/// counted as "explained".
/// (reference, operation kind or `*`, the field [`compare`] names, why): a known difference
/// excuses that field of that operation only. An entry matched by the operation alone excused
/// any field, a 500 of ours included (TESTREVIEW27 known_differences_excuse_only_their_field).
pub const KNOWN: &[(&str, &str, &str, &str)] = &[
    ("s3s-fs", "put-if-none-match", "status", "s3s-fs does not evaluate If-None-Match on PUT (always 200)"),
    ("s3s-fs", "put-if-match", "status", "s3s-fs does not evaluate If-Match on PUT (always 200)"),
    ("s3s-fs", "multipart", "multipart-etag", "s3s-fs computes the multipart ETag over the whole body, not md5(part md5s)-N"),
    ("s3s-fs", "copy", "copy-etag", "s3s-fs answers CopyObject without an ETag in the body"),
    ("minio", "put-if-match", "status", "MinIO (single disk) does not evaluate If-Match on PUT"),
    ("minio", "range", "error-code", "MinIO answers an unsatisfiable range with 416 and no body; ours with 416 and an error body"),
];

pub struct Reference {
    pub name: &'static str,
    pub client: S3Client,
    child: Option<Child>,
    /// Held so the directory outlives the child.
    _dir: Option<tempfile::TempDir>,
}

impl Drop for Reference {
    fn drop(&mut self) {
        if let Some(c) = self.child.as_mut() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn tool(name: &str) -> Option<PathBuf> {
    let cached = cache_dir().join("tools").join("bin").join(name);
    if cached.exists() {
        return Some(cached);
    }
    crate::ctx::var_os("PATH").and_then(|p| {
        std::env::split_paths(&p)
            .map(|d| d.join(name))
            .find(|p| p.is_file())
    })
}

async fn wait_port(port: u16, secs: u64) -> bool {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < deadline {
        if tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_ok()
        {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    false
}

/// Starts `s3s-fs` on 9301 and MinIO on 9302 when they are installed (`azctl build fetch --only s3s-fs,minio`).
pub async fn references(http: &reqwest::Client, bucket: &str) -> (Vec<Reference>, Vec<String>) {
    let mut refs = Vec::new();
    let mut notes = Vec::new();
    let now = azinit::util::now;
    if let Some(bin) = tool("s3s-fs") {
        let dir = tempfile::tempdir().expect("tempdir");
        let child = crate::ctx::command(&bin)
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                "9301",
                "--access-key",
                "AKIADIFFERENTIAL0001",
                "--secret-key",
                "differential-secret-key-0001",
            ])
            .arg(dir.path())
            .stdout(Stdio::null())
            .stderr(Stdio::from(
                std::fs::File::create(dir.path().join("s3s-fs.log")).expect("log"),
            ))
            .spawn();
        match child {
            Ok(child) if wait_port(9301, 20).await => {
                let client = S3Client::with_static_keys(
                    "http://127.0.0.1:9301",
                    bucket,
                    "AKIADIFFERENTIAL0001",
                    "differential-secret-key-0001",
                );
                let _ = send(http, client.create_bucket(now())).await;
                refs.push(Reference {
                    name: "s3s-fs",
                    client,
                    child: Some(child),
                    _dir: Some(dir),
                });
            }
            Ok(mut c) => {
                let _ = c.kill();
                notes.push("s3s-fs did not come up on 9301".into());
            }
            Err(e) => notes.push(format!("s3s-fs: {e}")),
        }
    } else {
        notes.push("s3s-fs not installed (azctl build fetch --only s3s-fs)".into());
    }
    if let Some(bin) = tool("minio") {
        let dir = tempfile::tempdir().expect("tempdir");
        let child = crate::ctx::command(&bin)
            .args([
                "server",
                "--address",
                "127.0.0.1:9302",
                "--console-address",
                "127.0.0.1:9303",
            ])
            .arg(dir.path().join("data"))
            .env("MINIO_ROOT_USER", "differentialminio")
            .env("MINIO_ROOT_PASSWORD", "differential-minio-secret")
            .stdout(Stdio::null())
            .stderr(Stdio::from(
                std::fs::File::create(dir.path().join("minio.log")).expect("log"),
            ))
            .spawn();
        match child {
            Ok(child) if wait_port(9302, 30).await => {
                let client = S3Client::with_static_keys(
                    "http://127.0.0.1:9302",
                    bucket,
                    "differentialminio",
                    "differential-minio-secret",
                );
                tokio::time::sleep(Duration::from_secs(1)).await;
                let _ = send(http, client.create_bucket(now())).await;
                refs.push(Reference {
                    name: "minio",
                    client,
                    child: Some(child),
                    _dir: Some(dir),
                });
            }
            Ok(mut c) => {
                let _ = c.kill();
                notes.push("minio did not come up on 9302".into());
            }
            Err(e) => notes.push(format!("minio: {e}")),
        }
    } else {
        notes.push("minio not installed (azctl build fetch --only minio)".into());
    }
    (refs, notes)
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

fn data(n: usize, seed: u64) -> Vec<u8> {
    let mut r = Rng(seed | 1);
    (0..n).map(|_| r.next() as u8).collect()
}

#[derive(Debug, Clone)]
enum Op {
    Put {
        key: String,
        size: usize,
        seed: u64,
        if_none_match: bool,
        if_match: Option<String>,
    },
    Get {
        key: String,
    },
    Range {
        key: String,
        start: u64,
        end: Option<u64>,
    },
    Head {
        key: String,
    },
    List {
        prefix: String,
        delimiter: Option<String>,
        max_keys: u32,
    },
    Copy {
        from: String,
        to: String,
    },
    Delete {
        key: String,
    },
    DeleteMany {
        keys: Vec<String>,
    },
    Multipart {
        key: String,
        parts: Vec<(usize, u64)>,
        abort: bool,
    },
}

impl Op {
    fn kind(&self) -> &'static str {
        match self {
            Op::Put {
                if_none_match: true,
                ..
            } => "put-if-none-match",
            Op::Put {
                if_match: Some(_), ..
            } => "put-if-match",
            Op::Put { .. } => "put",
            Op::Get { .. } => "get",
            Op::Range { .. } => "range",
            Op::Head { .. } => "head",
            Op::List { .. } => "list",
            Op::Copy { .. } => "copy",
            Op::Delete { .. } => "delete",
            Op::DeleteMany { .. } => "delete-objects",
            Op::Multipart { abort: true, .. } => "multipart-abort",
            Op::Multipart { .. } => "multipart",
        }
    }
}

/// One server's normalized answer to an operation: comparable fields only.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Answer {
    status: u16,
    code: String,
    etag: String,
    body_hash: String,
    length: Option<u64>,
    listing: Vec<String>,
    prefixes: Vec<String>,
    truncated: Option<bool>,
}

fn etag_of(h: &[(String, String)]) -> String {
    header(h, "etag")
        .unwrap_or("")
        .trim_matches('"')
        .to_string()
}

async fn apply(
    http: &reqwest::Client,
    c: &S3Client,
    op: &Op,
    known_etags: &BTreeMap<String, String>,
) -> Result<Answer, String> {
    let now = azinit::util::now;
    let mut a = Answer::default();
    let r = match op {
        Op::Put {
            key,
            size,
            seed,
            if_none_match,
            if_match,
        } => {
            let mut h = Vec::new();
            if *if_none_match {
                h.push(("if-none-match".to_string(), "*".to_string()));
            }
            if let Some(e) = if_match {
                // empty: the key's current ETag as this server gave it; else the literal one
                let e = if e.is_empty() {
                    known_etags
                        .get(key)
                        .cloned()
                        .unwrap_or_else(|| STALE_ETAG.to_string())
                } else {
                    e.clone()
                };
                h.push(("if-match".to_string(), format!("\"{e}\"")));
            }
            send(
                http,
                c.put_object(
                    now(),
                    key,
                    data(*size, *seed),
                    "application/octet-stream",
                    h,
                ),
            )
            .await
        }
        Op::Get { key } => send(http, c.get_object(now(), key, None, vec![])).await,
        Op::Range { key, start, end } => {
            send(http, c.get_object(now(), key, Some((*start, *end)), vec![])).await
        }
        Op::Head { key } => send(http, c.head_object(now(), key)).await,
        Op::List {
            prefix,
            delimiter,
            max_keys,
        } => {
            send(
                http,
                c.list_v2(now(), prefix, delimiter.as_deref(), *max_keys, None, None),
            )
            .await
        }
        Op::Copy { from, to } => send(http, c.copy_object(now(), from, to)).await,
        Op::Delete { key } => send(http, c.delete_object(now(), key)).await,
        Op::DeleteMany { keys } => send(http, c.delete_objects(now(), keys)).await,
        Op::Multipart { key, parts, abort } => {
            let r = send(
                http,
                c.create_multipart(now(), key, "application/octet-stream"),
            )
            .await
            .map_err(|e| e.to_string())?;
            let Some(upload_id) =
                s3req::xml_text(&String::from_utf8_lossy(&r.2), "UploadId").map(String::from)
            else {
                a.status = r.0;
                a.code = s3req::parse_error(&String::from_utf8_lossy(&r.2)).code;
                return Ok(a);
            };
            let mut etags = Vec::new();
            for (i, (size, seed)) in parts.iter().enumerate() {
                let r = send(
                    http,
                    c.upload_part(now(), key, &upload_id, i as u32 + 1, data(*size, *seed)),
                )
                .await
                .map_err(|e| e.to_string())?;
                if r.0 != 200 {
                    a.status = r.0;
                    a.code = s3req::parse_error(&String::from_utf8_lossy(&r.2)).code;
                    return Ok(a);
                }
                etags.push((i as u32 + 1, etag_of(&r.1)));
            }
            if *abort {
                send(http, c.abort_multipart(now(), key, &upload_id)).await
            } else {
                send(
                    http,
                    c.complete_multipart(now(), key, &upload_id, &etags, vec![]),
                )
                .await
            }
        }
    }
    .map_err(|e| e.to_string())?;
    a.status = r.0;
    let text = String::from_utf8_lossy(&r.2).to_string();
    if r.0 >= 300 {
        a.code = s3req::parse_error(&text).code;
        return Ok(a);
    }
    match op {
        Op::Get { .. } | Op::Range { .. } => {
            a.body_hash = azlin_proto::hex(&azlin_proto::sha256(&r.2));
            a.length = Some(r.2.len() as u64);
            a.etag = etag_of(&r.1);
        }
        Op::Head { .. } => {
            a.length = header(&r.1, "content-length").and_then(|v| v.parse().ok());
            a.etag = etag_of(&r.1);
        }
        Op::Put { .. } => a.etag = etag_of(&r.1),
        Op::Copy { .. } => {
            a.etag = s3req::xml_text(&text, "ETag")
                .unwrap_or("")
                .trim_matches('"')
                .to_string()
        }
        Op::Multipart { abort: false, .. } => {
            a.etag = s3req::xml_text(&text, "ETag")
                .unwrap_or("")
                .trim_matches('"')
                .to_string()
        }
        Op::List { .. } => {
            let l = s3req::parse_list_v2(&text);
            a.listing = l
                .contents
                .iter()
                .map(|o| format!("{} {} {}", o.key, o.size, o.etag.trim_matches('"')))
                .collect();
            a.prefixes = l.common_prefixes.clone();
            a.truncated = Some(l.is_truncated);
        }
        _ => {}
    }
    Ok(a)
}

/// What a generated sequence exercises besides plain writes and reads of live keys: each must
/// happen for the comparison to say anything about it (TESTREVIEW27
/// differential_overwrites_and_misses: every key was new, so no object was ever overwritten,
/// the If-Match branch was dead and no 404 was compared).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Coverage {
    overwrites: u64,
    if_match_current: u64,
    if_match_stale: u64,
    if_none_match_existing: u64,
    reads_of_missing: u64,
    deletes_of_missing: u64,
}

impl Coverage {
    /// The kinds that did not happen.
    fn missing(&self) -> Vec<&'static str> {
        [
            ("overwrites", self.overwrites),
            ("If-Match with the current ETag", self.if_match_current),
            ("If-Match with a stale ETag", self.if_match_stale),
            (
                "If-None-Match on an existing key",
                self.if_none_match_existing,
            ),
            ("reads of a missing key", self.reads_of_missing),
            ("deletes of a missing key", self.deletes_of_missing),
        ]
        .into_iter()
        .filter(|(_, n)| *n == 0)
        .map(|(what, _)| what)
        .collect()
    }
}

/// The If-Match value that never matches: an ETag no object has.
const STALE_ETAG: &str = "00000000000000000000000000000000";

fn generate(seed: u64, ops: usize, prefix: &str) -> (Vec<Op>, Coverage) {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut keys: Vec<String> = Vec::new();
    // keys deleted and not written again: reads and deletes of them compare the 404s
    let mut gone: Vec<String> = Vec::new();
    let mut cov = Coverage::default();
    let mut out = Vec::new();
    let dirs = ["a/", "a/b/", "b/", ""];
    for n in 0..ops {
        let roll = rng.below(100);
        let op = if roll < 30 || keys.len() < 3 {
            // two writes in five overwrite a live key
            let existing = !keys.is_empty() && rng.below(5) < 2;
            let key = if existing {
                keys[rng.below(keys.len() as u64) as usize].clone()
            } else {
                format!("{prefix}{}k{n:05}.bin", dirs[rng.below(4) as usize])
            };
            let size = match rng.below(10) {
                0 => 0,
                1..=6 => rng.below(64 * 1024) as usize,
                7..=8 => rng.below(1024 * 1024) as usize,
                _ => 4 * 1024 * 1024 + rng.below(1024 * 1024) as usize,
            };
            // an empty If-Match is the key's current ETag when the write goes out
            let (inm, im) = match rng.below(6) {
                0 => (true, None),
                1 if existing => (false, Some(String::new())),
                2 if existing => (false, Some(STALE_ETAG.to_string())),
                _ => (false, None),
            };
            if existing {
                cov.overwrites += 1;
                if inm {
                    cov.if_none_match_existing += 1;
                }
                match im.as_deref() {
                    Some("") => cov.if_match_current += 1,
                    Some(_) => cov.if_match_stale += 1,
                    None => {}
                }
            }
            if !keys.contains(&key) {
                keys.push(key.clone());
            }
            gone.retain(|g| *g != key);
            Op::Put {
                key,
                size,
                seed: n as u64 * 7 + 1,
                if_none_match: inm,
                if_match: im,
            }
        } else if roll < 45 {
            // one read in five asks for a key deleted before
            let key = if !gone.is_empty() && rng.below(5) == 0 {
                cov.reads_of_missing += 1;
                gone[rng.below(gone.len() as u64) as usize].clone()
            } else {
                keys[rng.below(keys.len() as u64) as usize].clone()
            };
            Op::Get { key }
        } else if roll < 55 {
            let start = rng.below(1000);
            Op::Range {
                key: keys[rng.below(keys.len() as u64) as usize].clone(),
                start,
                end: if rng.below(2) == 0 {
                    Some(start + rng.below(100_000))
                } else {
                    None
                },
            }
        } else if roll < 65 {
            Op::Head {
                key: keys[rng.below(keys.len() as u64) as usize].clone(),
            }
        } else if roll < 78 {
            let d = dirs[rng.below(4) as usize];
            Op::List {
                prefix: format!("{prefix}{d}"),
                delimiter: if rng.below(2) == 0 {
                    Some("/".into())
                } else {
                    None
                },
                max_keys: [5, 50, 1000][rng.below(3) as usize],
            }
        } else if roll < 84 {
            let from = keys[rng.below(keys.len() as u64) as usize].clone();
            let to = format!("{prefix}copy/{n:05}.bin");
            keys.push(to.clone());
            Op::Copy { from, to }
        } else if roll < 92 {
            if !gone.is_empty() && rng.below(5) == 0 {
                cov.deletes_of_missing += 1;
                Op::Delete {
                    key: gone[rng.below(gone.len() as u64) as usize].clone(),
                }
            } else {
                let i = rng.below(keys.len() as u64) as usize;
                let key = keys.remove(i);
                gone.push(key.clone());
                Op::Delete { key }
            }
        } else if roll < 95 && keys.len() > 3 {
            let n_del = (1 + rng.below(3)) as usize;
            let mut ks = Vec::new();
            for _ in 0..n_del.min(keys.len() - 1) {
                let i = rng.below(keys.len() as u64) as usize;
                ks.push(keys.remove(i));
            }
            gone.extend(ks.iter().cloned());
            Op::DeleteMany { keys: ks }
        } else {
            let key = format!("{prefix}mp/{n:05}.bin");
            let abort = rng.below(4) == 0;
            if !abort {
                keys.push(key.clone());
            }
            Op::Multipart {
                key,
                parts: vec![
                    (5 * 1024 * 1024, n as u64),
                    (5 * 1024 * 1024 + 3, n as u64 + 1),
                    (rng.below(100_000) as usize + 1, n as u64 + 2),
                ],
                abort,
            }
        };
        out.push(op);
    }
    (out, cov)
}

pub struct DiffOpts {
    pub ops: usize,
    pub seed: u64,
    /// A reference that does not start fails the run (the nightly: TESTREVIEW27
    /// nightly_differential_needs_both_references); else it is skipped.
    pub require_references: bool,
}

pub async fn run(t: &Target, o: DiffOpts) -> Suite {
    let mut suite = Suite::new("differential");
    let bucket = format!("diff-{}", o.seed);
    let (refs, notes) = references(&t.http, &bucket).await;
    for n in &notes {
        if o.require_references {
            suite.add(&format!("reference: {n}"), Instant::now(), Err(n.clone()));
        } else {
            suite.skip(&format!("reference: {n}"), &format!("skipped: {n}"));
        }
    }
    if refs.is_empty() {
        suite
            .run_text("at least one reference server", || async {
                Err("none available (s3s-fs or minio)".to_string())
            })
            .await;
        return suite;
    }
    let prefix = format!("diff/{}/", o.seed);
    let (ops, coverage) = generate(o.seed, o.ops, &prefix);
    let missing = coverage.missing();
    suite.add(
        "the operations overwrite, write conditionally and touch missing keys",
        Instant::now(),
        if missing.is_empty() {
            Ok(format!("{coverage:?}"))
        } else {
            Err(format!("{} ops never did: {missing:?}", ops.len()))
        },
    );
    let mut mismatches: BTreeMap<(&'static str, &'static str), Vec<String>> = BTreeMap::new();
    let mut explained: BTreeMap<(&'static str, &'static str), u64> = BTreeMap::new();
    let mut by_kind: BTreeMap<&'static str, u64> = BTreeMap::new();
    let mut etags_ours: BTreeMap<String, String> = BTreeMap::new();
    let mut etags_ref: Vec<BTreeMap<String, String>> =
        refs.iter().map(|_| BTreeMap::new()).collect();
    let started = Instant::now();
    for (i, op) in ops.iter().enumerate() {
        *by_kind.entry(op.kind()).or_default() += 1;
        let ours = match apply(&t.http, &t.client, op, &etags_ours).await {
            Ok(a) => a,
            Err(e) => {
                mismatches
                    .entry(("ours", op.kind()))
                    .or_default()
                    .push(format!("#{i}: {e}"));
                continue;
            }
        };
        if let Op::Put { key, .. }
        | Op::Copy { to: key, .. }
        | Op::Multipart {
            key, abort: false, ..
        } = op
        {
            if ours.status == 200 {
                etags_ours.insert(key.clone(), ours.etag.clone());
            }
        }
        for (ri, r) in refs.iter().enumerate() {
            let theirs = match apply(&t.http, &r.client, op, &etags_ref[ri]).await {
                Ok(a) => a,
                Err(e) => {
                    mismatches
                        .entry((r.name, op.kind()))
                        .or_default()
                        .push(format!("#{i}: {e}"));
                    continue;
                }
            };
            if let Op::Put { key, .. }
            | Op::Copy { to: key, .. }
            | Op::Multipart {
                key, abort: false, ..
            } = op
            {
                if theirs.status == 200 {
                    etags_ref[ri].insert(key.clone(), theirs.etag.clone());
                }
            }
            let diff = compare(op, &ours, &theirs);
            if let Some(d) = diff {
                if KNOWN.iter().any(|(name, kind, field, _)| {
                    (*name == r.name || *name == "*")
                        && (*kind == op.kind() || *kind == "*")
                        && *field == d.0
                }) {
                    *explained.entry((r.name, op.kind())).or_default() += 1;
                } else {
                    mismatches
                        .entry((r.name, op.kind()))
                        .or_default()
                        .push(format!("#{i} {:?}: {}", short(op), d.1));
                }
            }
        }
    }
    let secs = started.elapsed().as_secs_f64();
    for (kind, n) in by_kind {
        let bad: Vec<String> = mismatches
            .iter()
            .filter(|((_, k), v)| *k == kind && !v.is_empty())
            .flat_map(|((r, _), v)| v.iter().take(3).map(move |m| format!("{r}: {m}")))
            .collect();
        let total_bad: usize = mismatches
            .iter()
            .filter(|((_, k), _)| *k == kind)
            .map(|(_, v)| v.len())
            .sum();
        let expl: u64 = explained
            .iter()
            .filter(|((_, k), _)| *k == kind)
            .map(|(_, v)| *v)
            .sum();
        suite
            .run_text(
                &format!(
                    "{kind}: {n} ops vs {}",
                    refs.iter().map(|r| r.name).collect::<Vec<_>>().join(", ")
                ),
                || async move {
                    if total_bad == 0 {
                        Ok(format!(
                            "no unexplained difference{}",
                            if expl > 0 {
                                format!(" ({expl} known)")
                            } else {
                                String::new()
                            }
                        ))
                    } else {
                        Err(format!("{total_bad} unexplained: {}", bad.join(" | ")))
                    }
                },
            )
            .await;
    }
    suite
        .run_text("summary", || async move {
            Ok(format!(
                "{} ops in {secs:.1} s against {} reference(s)",
                ops.len(),
                refs.len()
            ))
        })
        .await;
    suite
}

fn short(op: &Op) -> String {
    match op {
        Op::Put { key, size, .. } => format!("put {key} ({size} B)"),
        Op::Get { key } => format!("get {key}"),
        Op::Range { key, start, end } => format!("range {key} {start}-{end:?}"),
        Op::Head { key } => format!("head {key}"),
        Op::List {
            prefix,
            delimiter,
            max_keys,
        } => format!("list {prefix} d={delimiter:?} max={max_keys}"),
        Op::Copy { from, to } => format!("copy {from} -> {to}"),
        Op::Delete { key } => format!("delete {key}"),
        Op::DeleteMany { keys } => format!("delete {} keys", keys.len()),
        Op::Multipart { key, abort, .. } => format!("multipart {key} abort={abort}"),
    }
}

/// `None` when equal; else the differing field and a description.
fn compare(op: &Op, ours: &Answer, theirs: &Answer) -> Option<(&'static str, String)> {
    if ours.status != theirs.status {
        // 404 vs 204 on delete of a missing key are both "gone"
        if matches!(op, Op::Delete { .. })
            && [204, 404].contains(&ours.status)
            && [204, 404].contains(&theirs.status)
        {
            return None;
        }
        return Some((
            "status",
            format!(
                "status {} vs {} ({} / {})",
                ours.status, theirs.status, ours.code, theirs.code
            ),
        ));
    }
    if ours.status >= 300 {
        // the reference's code against ours, ours missing included (a reference without a body
        // says no code to compare)
        return (!theirs.code.is_empty() && ours.code != theirs.code).then(|| {
            (
                "error-code",
                format!("code {} vs {}", ours.code, theirs.code),
            )
        });
    }
    match op {
        Op::Get { .. } | Op::Range { .. } => {
            if ours.body_hash != theirs.body_hash || ours.length != theirs.length {
                return Some((
                    "bytes",
                    format!(
                        "body differs ({:?} vs {:?} bytes)",
                        ours.length, theirs.length
                    ),
                ));
            }
            if !ours.etag.is_empty() && !theirs.etag.is_empty() && ours.etag != theirs.etag {
                return Some(("etag", format!("etag {} vs {}", ours.etag, theirs.etag)));
            }
        }
        Op::Head { .. } => {
            if ours.length != theirs.length {
                return Some((
                    "length",
                    format!("length {:?} vs {:?}", ours.length, theirs.length),
                ));
            }
            if ours.etag != theirs.etag {
                return Some(("etag", format!("etag {} vs {}", ours.etag, theirs.etag)));
            }
        }
        Op::Put { .. } => {
            if ours.etag != theirs.etag {
                return Some(("etag", format!("etag {} vs {}", ours.etag, theirs.etag)));
            }
        }
        Op::Copy { .. } => {
            if !theirs.etag.is_empty() && ours.etag != theirs.etag {
                return Some((
                    "copy-etag",
                    format!("etag {} vs {}", ours.etag, theirs.etag),
                ));
            }
            if theirs.etag.is_empty() {
                return Some((
                    "copy-etag",
                    "no ETag in the reference's CopyObject body".into(),
                ));
            }
        }
        Op::Multipart { abort: false, .. } => {
            if ours.etag != theirs.etag {
                return Some((
                    "multipart-etag",
                    format!("etag {} vs {}", ours.etag, theirs.etag),
                ));
            }
        }
        Op::List { .. } => {
            if ours.listing != theirs.listing {
                return Some((
                    "listing",
                    format!(
                        "{} vs {} entries; first difference {:?}",
                        ours.listing.len(),
                        theirs.listing.len(),
                        ours.listing
                            .iter()
                            .zip(theirs.listing.iter())
                            .find(|(a, b)| a != b)
                            .map(|(a, b)| format!("{a} | {b}"))
                            .or_else(|| ours
                                .listing
                                .get(theirs.listing.len())
                                .cloned()
                                .or_else(|| theirs.listing.get(ours.listing.len()).cloned()))
                    ),
                ));
            }
            if ours.prefixes != theirs.prefixes {
                return Some((
                    "prefixes",
                    format!("{:?} vs {:?}", ours.prefixes, theirs.prefixes),
                ));
            }
            if ours.truncated != theirs.truncated {
                return Some((
                    "truncated",
                    format!("{:?} vs {:?}", ours.truncated, theirs.truncated),
                ));
            }
        }
        _ => {}
    }
    None
}

#[cfg(test)]
mod generate_tests {
    use super::*;

    /// TESTREVIEW27 differential.rs:422: every key a Put wrote was new, so nothing was ever
    /// overwritten, If-Match never ran and no missing key was compared.
    #[test]
    fn differential_overwrites_and_misses() {
        for seed in [1u64, 2, 3, 42] {
            let (ops, cov) = generate(seed, 400, "p/");
            assert_eq!(ops.len(), 400);
            assert!(cov.missing().is_empty(), "seed {seed}: {cov:?}");
            let stale = ops
                .iter()
                .any(|o| matches!(o, Op::Put { if_match: Some(e), .. } if e == STALE_ETAG));
            assert!(stale, "seed {seed}: no If-Match with a stale ETag");
        }
    }
}

#[cfg(test)]
mod known_tests {
    use super::*;

    /// TESTREVIEW27 differential.rs:591: a known difference excuses its own field of its own
    /// operation, not any difference of that operation; every entry names a field `compare`
    /// produces.
    #[test]
    fn known_differences_excuse_only_their_field() {
        const FIELDS: [&str; 10] = [
            "status",
            "error-code",
            "bytes",
            "etag",
            "length",
            "copy-etag",
            "multipart-etag",
            "listing",
            "prefixes",
            "truncated",
        ];
        for (name, kind, field, _) in KNOWN {
            assert!(
                FIELDS.contains(field),
                "{name} {kind}: {field} is no field compare names"
            );
        }
        // a 500 of ours on a DeleteObjects is never excused
        let ours = Answer {
            status: 500,
            code: "InternalError".into(),
            ..Default::default()
        };
        let theirs = Answer {
            status: 200,
            ..Default::default()
        };
        let op = Op::DeleteMany {
            keys: vec!["k".into()],
        };
        let d = compare(&op, &ours, &theirs).expect("a difference");
        let excused = KNOWN.iter().any(|(n, k, f, _)| {
            (*n == "s3s-fs" || *n == "*") && (*k == op.kind() || *k == "*") && *f == d.0
        });
        assert!(!excused, "{d:?}");
        // ours without a code where the reference names one is a difference
        let no_code = Answer {
            status: 404,
            ..Default::default()
        };
        let named = Answer {
            status: 404,
            code: "NoSuchKey".into(),
            ..Default::default()
        };
        let get = Op::Get { key: "k".into() };
        assert_eq!(
            compare(&get, &no_code, &named).map(|d| d.0),
            Some("error-code")
        );
    }
}
