//! `azci cache store` against a database on this machine: the fake of Turso (`libs/azci-cache/fake-cache.py`, SQLite behind the
//! pipeline API, a read token and a write token). The numbers printed here are the ones the fake counts: requests, statements,
//! rows written and rows read (the rows that came back plus every row of a table the plan scans).

use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
};

use super::*;
use crate::{
    cache::{blob_id, id_of, Meta, Output, Producer},
    cache_meta::{Event, MetaLog, Row},
    cache_trust::{create_node_key, make_pool_list, sign_entry, Signing},
    https::{self, Call},
};
use azul_crypto::hash::HashRole;

const WRITE: &str = "write-token";
const READ: &str = "read-token";

fn folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-store-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    folder
}

/// The fake database: a child process that prints its address, killed when this is dropped.
struct Fake {
    child: Child,
    url: String,
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn fake(name: &str) -> Fake {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../azci-cache/fake-cache.py");
    let db = folder(name).join("cache.sqlite");
    let mut child = Command::new("python3")
        .args(["-B", "-I"])
        .arg(script)
        .arg(db)
        .stdout(Stdio::piped())
        .spawn()
        .expect("python3 is needed for the fake database");
    let mut url = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut url).unwrap();
    Fake { child, url: url.trim().to_string() }
}

impl Fake {
    fn db(&self, token: &str) -> Db {
        Db::new(&self.url, token).unwrap()
    }

    fn stats(&self) -> Value {
        let url = format!("{}/__stats", self.url);
        let call = Call { method: "GET", url: &url, headers: &[], body: None, seconds: 10, most: 1 << 20, redirects: 0 };
        serde_json::from_slice(&https::send(&call).unwrap().body).unwrap()
    }

    fn reset(&self) {
        let url = format!("{}/__reset", self.url);
        let call = Call { method: "POST", url: &url, headers: &[], body: Some(b"{}"), seconds: 10, most: 1 << 20, redirects: 0 };
        https::send(&call).unwrap();
    }

    fn count(&self, table: &str) -> i64 {
        self.db(WRITE).one(&format!("SELECT COUNT(*) FROM {table}"), vec![]).unwrap().first().unwrap().int()
    }

    /// What the fake counted since the last reset: "requests R, statements S, rows written W, rows read D, scans N".
    fn counted(&self) -> String {
        let s = self.stats();
        format!(
            "{} requests, {} statements, {} rows written, {} rows read, {} statements scan a table",
            s["requests"], s["statements"], s["rows_written"], s["rows_read"], s["scans"].as_array().map_or(0, Vec::len)
        )
    }
}

struct Machine {
    dir: PathBuf,
    home: PathBuf,
    signing: Signing,
    local: LocalStore,
}

fn machine(name: &str) -> Machine {
    let dir = folder(&format!("{name}-cache"));
    let home = folder(&format!("{name}-home"));
    let signing = create_node_key(&home.join("node.key")).unwrap();
    let local = LocalStore::open(&dir, 1 << 40).unwrap();
    Machine { dir, home, signing, local }
}

/// Bytes that do not compress (a generator seeded by `seed`): files that are stored as they are, so plain and stored sizes are the same.
fn data_of(seed: usize, size: usize) -> Vec<u8> {
    let mut x = (seed as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..size)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect()
}

/// Bytes that compress very well (a short pattern repeated).
fn pattern_of(seed: usize, size: usize) -> Vec<u8> {
    (0..size).map(|i| ((i * 31 + (seed % 251) * 7) % 251) as u8).collect()
}

struct Spec {
    name: &'static str,
    compile_ms: u64,
    size: usize,
    registry: bool,
    verified: u32,
}

fn spec(name: &'static str) -> Spec {
    Spec { name, compile_ms: 10_000, size: 100_000, registry: true, verified: 1 }
}

impl Machine {
    fn unsigned(&self, s: &Spec, data: &[u8]) -> Entry {
        let key = id_of(HashRole::Id, &[s.name.as_bytes()]);
        Entry {
            key,
            crate_name: s.name.to_string(),
            version: "1.0.0".to_string(),
            target: "x86_64-unknown-linux-gnu".to_string(),
            toolchain: String::new(),
            meta: Meta { registry: s.registry, ..Meta::default() },
            signer: None,
            scope: POOL_SCOPE.to_string(),
            producer: Producer { azci: "test".to_string(), rustc: "rustc 1.100.1".to_string(), os: "linux".to_string(), arch: "x86_64".to_string(), node: String::new(), at_s: 7 },
            outputs: vec![Output { name: format!("lib{}.rlib", s.name), blob: blob_id(data), size: data.len() as u64 }],
            stderr: String::new(),
            compile_ms: s.compile_ms,
            verified: s.verified,
            bad: false,
        }
    }

    /// An entry kept here, signed by `signer` (this machine's key unless another is given).
    fn keep(&self, s: &Spec, signer: Option<&Signing>) -> Entry {
        let data = data_of(s.name.bytes().fold(0usize, |a, b| a.wrapping_mul(131).wrapping_add(usize::from(b))), s.size);
        let unsigned = self.unsigned(s, &data);
        let entry = sign_entry(signer.unwrap_or(&self.signing), &unsigned.key, &unsigned).unwrap();
        self.local.put_blob(&blob_id(&data), &data).unwrap();
        self.local.put_entry(&entry.key, &entry).unwrap();
        entry
    }

    fn run(&self, fake: &Fake, token: &str, extra: &[&str]) -> (Result<u8, String>, Vec<String>) {
        let mut args: Vec<String> = vec!["--url".into(), fake.url.clone(), "--from".into(), self.dir.display().to_string()];
        args.extend(extra.iter().map(|a| a.to_string()));
        let home = self.home.display().to_string();
        let token = token.to_string();
        let get = move |name: &str| match name {
            "AZCI_MESH_HOME" => Some(home.clone()),
            "AZCI_CACHE_TOKEN" => Some(token.clone()),
            _ => None,
        };
        let mut lines = Vec::new();
        let result = run(&args, &get, &mut |line| lines.push(line.to_string()), None);
        (result, lines)
    }

    fn ok(&self, fake: &Fake, token: &str, extra: &[&str]) -> Vec<String> {
        let (result, lines) = self.run(fake, token, extra);
        assert!(result.is_ok(), "{result:?}\n{}", lines.join("\n"));
        lines
    }
}

fn has(lines: &[String], part: &str) -> bool {
    lines.iter().any(|l| l.contains(part))
}

fn prepared(name: &str) -> (Fake, Machine) {
    let (fake, machine) = (fake(name), machine(name));
    machine.ok(&fake, WRITE, &["--schema"]);
    (fake, machine)
}

#[test]
fn the_schema_text_is_split_into_statements_and_runs_again_without_harm() {
    let statements = schema_statements(SCHEMA);
    assert!(statements.len() >= 15, "{}", statements.len());
    assert!(statements.iter().all(|s| !s.is_empty() && !s.contains("--") && !s.ends_with(';')));
    assert!(statements.iter().any(|s| s.starts_with("CREATE TABLE IF NOT EXISTS blob_chunks")));
    let (fake, machine) = prepared("schema");
    let again = machine.ok(&fake, WRITE, &["--schema"]);
    assert!(has(&again, "statements run"));
    assert_eq!(fake.count("settings"), 6, "format, capacity_epoch, quorum, cutoff, max_bytes, used_bytes");
    for table in ["entries", "entry_blobs", "blob_files", "blob_chunks", "meta_rows", "evicted", "pool_lists"] {
        assert_eq!(fake.count(table), 0, "{table}");
    }
}

#[test]
fn the_values_and_the_calculated_time_of_a_hit() {
    assert_eq!(hit_ms_of(0), 1);
    assert_eq!(hit_ms_of(100_000), 10);
    assert_eq!(hit_ms_of(10_000_000), 1000);
    // a crate that saves more time for each byte and is named by more lock files is worth more
    assert!(value_of_entry(10_000, 10, 100_000, 1) > value_of_entry(5_000, 10, 100_000, 1));
    assert!(value_of_entry(10_000, 10, 100_000, 3) > value_of_entry(10_000, 10, 100_000, 1));
    assert_eq!(value_of_entry(10_000, 10, 100_000, 0), 0, "no lock file names it");
    assert_eq!(value_of_entry(5, 10, 100_000, 3), 0, "a hit that takes longer than the compile saves nothing");
    assert_eq!(value_of_entry(10_000, 10, 0, 1), 9_990_000, "a size of 0 does not divide by zero");
}

fn stored(key: &str, crate_name: &str, compile_ms: u64, refs: u64, inserted_at: u64) -> Stored {
    Stored { key: key.to_string(), signer: "s".to_string(), crate_name: crate_name.to_string(), version: "1".to_string(), compile_ms, hit_ms: 10, bytes: 100_000, refs, inserted_at, doc_bytes: 1000 }
}

#[test]
fn the_eviction_takes_the_least_value_first_the_oldest_on_a_tie_and_stops_at_the_target() {
    let rows = vec![stored("a", "a", 10_000, 1, 5), stored("b", "b", 100, 1, 6), stored("c", "c", 10_000, 0, 9), stored("d", "d", 10_000, 0, 3), stored("e", "e", 5_000, 1, 1)];
    let key = |k: &str| (k.to_string(), "s".to_string());
    let mut blobs_of = HashMap::new();
    for (k, list) in [("a", vec!["x"]), ("b", vec!["x", "y"]), ("c", vec!["z"]), ("d", vec!["w"]), ("e", vec!["v"])] {
        blobs_of.insert(key(k), list.into_iter().map(str::to_string).collect::<Vec<_>>());
    }
    let size: HashMap<String, u64> = ["x", "y", "z", "w", "v"].iter().map(|b| (b.to_string(), 99_000)).collect();
    // from 500 KB to 300 KB: b saves less than a hit takes and d is named by no lock file (value 0, d is older), so d and b go
    let plan = plan_eviction(&rows, &blobs_of, &size, 500_000, 300_000);
    let order: Vec<&str> = plan.entries.iter().map(|&i| rows[i].key.as_str()).collect();
    assert_eq!(order, ["d", "b"]);
    assert_eq!(plan.freed, 2 * 1000 + 99_000 * 2, "the file x is shared with a, so it stays; w and y go");
    assert_eq!(plan.orphans, ["w", "y"]);
    // a plan that is already under the target takes none
    assert!(plan_eviction(&rows, &blobs_of, &size, 100, 300_000).entries.is_empty());
    // the shared file goes with its last entry
    let all = plan_eviction(&rows, &blobs_of, &size, 500_000, 0);
    assert_eq!(all.entries.len(), 5);
    assert!(all.orphans.contains(&"x".to_string()) && all.orphans.len() == 5);
}

#[test]
fn every_entry_that_must_not_go_has_a_reason_that_says_why() {
    let m = machine("decide");
    let other = Signing::generate().unwrap();
    let me = Me { key_id: m.signing.key_id().to_string(), keys: m.signing.verify_keys() };
    let known = Known::default();
    macro_rules! ctx {
        ($pool:expr, $least:expr) => {
            Context { me: Some(&me), pool: $pool, least_verified: $least, max_file_bytes: MOST_FILE_BYTES, known: &known }
        };
    }
    let good = m.keep(&spec("good"), None);
    assert_eq!(decide(&good, &ctx!(None, 1)), Outcome::Send);
    let reason = |entry: &Entry, c: &Context| match decide(entry, c) {
        Outcome::Skip(why) | Outcome::Refuse(why) => why,
        other => format!("{other:?}"),
    };
    let private = m.keep(&Spec { registry: false, ..spec("private") }, None);
    assert!(reason(&private, &ctx!(None, 1)).contains("never leaves this machine"));
    let unverified = m.keep(&Spec { verified: 0, ..spec("unverified") }, None);
    assert!(reason(&unverified, &ctx!(None, 1)).contains("compiled again and equal 0 times"));
    assert_eq!(decide(&unverified, &ctx!(None, 0)), Outcome::Send);
    let foreign = m.keep(&spec("foreign"), Some(&other));
    assert!(reason(&foreign, &ctx!(None, 1)).contains("not by the key of this machine"));
    let mut unsigned = good.clone();
    unsigned.signer = None;
    assert!(reason(&unsigned, &ctx!(None, 1)).contains("no signature"));
    let mut forged = good.clone();
    forged.compile_ms += 1;
    assert!(reason(&forged, &ctx!(None, 1)).contains("the signature is no good"));
    let mut bad = good.clone();
    bad.bad = true;
    assert!(reason(&bad, &ctx!(None, 1)).contains("marked bad"));
    let mut team = good.clone();
    team.scope = "team".to_string();
    assert!(reason(&team, &ctx!(None, 1)).contains("not pool"));
    let mut many = good.clone();
    many.outputs = (0..=MOST_OUTPUTS).map(|n| Output { name: format!("f{n}"), blob: blob_id(&[n as u8]), size: 1 }).collect();
    let signed = sign_entry(&m.signing, &many.key, &many).unwrap();
    assert!(reason(&signed, &ctx!(None, 1)).contains("over the limits"));
    // the key of this machine must be in the pool list, or readers refuse the entry
    let pool = Pool::new(1, 1, &[other.verify_keys()]);
    assert!(reason(&good, &ctx!(Some(&pool), 1)).contains("not in the pool list"));
    let pool = Pool::new(1, 1, &[m.signing.verify_keys()]);
    assert_eq!(decide(&good, &ctx!(Some(&pool), 1)), Outcome::Send);
    // what the database knows
    let there = Known { there: [good.key.clone()].into(), evicted: HashSet::new() };
    assert_eq!(decide(&good, &Context { me: Some(&me), pool: None, least_verified: 1, max_file_bytes: MOST_FILE_BYTES, known: &there }), Outcome::There);
    let evicted = Known { there: HashSet::new(), evicted: [good.key.clone()].into() };
    assert!(matches!(decide(&good, &Context { me: Some(&me), pool: None, least_verified: 1, max_file_bytes: MOST_FILE_BYTES, known: &evicted }), Outcome::Refuse(_)));
    assert!(matches!(decide(&good, &Context { me: None, pool: None, least_verified: 1, max_file_bytes: MOST_FILE_BYTES, known: &known }), Outcome::Skip(_)));
}

#[test]
fn a_dry_run_says_what_goes_and_why_the_rest_stays_and_writes_no_row() {
    let (fake, m) = prepared("dry");
    m.keep(&spec("serde"), None);
    m.keep(&spec("memchr"), None);
    m.keep(&Spec { registry: false, ..spec("secret_workspace_crate") }, None);
    m.keep(&Spec { verified: 0, ..spec("fresh") }, None);
    m.keep(&spec("foreign"), Some(&Signing::generate().unwrap()));
    fake.reset();
    let lines = m.ok(&fake, READ, &["--dry"]);
    eprintln!("{}", lines.join("\n"));
    assert!(has(&lines, "send    memchr 1.0.0 (1 files, 97.7 KB plain, 97.7 KB stored)"));
    assert!(has(&lines, "send    serde 1.0.0"));
    assert!(has(&lines, "skip    secret_workspace_crate 1.0.0") && has(&lines, "never leaves this machine"));
    assert!(has(&lines, "skip    fresh 1.0.0") && has(&lines, "compiled again and equal 0 times"));
    assert!(has(&lines, "skip    foreign 1.0.0") && has(&lines, "not by the key of this machine"));
    assert!(has(&lines, "dry run: 2 entries (195.3 KB plain, 195.3 KB stored) would be sent, 0 are there, 3 are skipped, 0 refused"));
    let stats = fake.stats();
    assert_eq!(stats["rows_written"], 0);
    assert_eq!(fake.count("entries"), 0);
    // with the read token the plan is made, and a write is refused by the database itself
    let why = fake.db(READ).one("INSERT INTO settings (name, value) VALUES ('x', 'y')", vec![]).unwrap_err();
    assert!(why.contains("readonly"), "{why}");
    // the json form lists every entry with its reason
    let json = m.ok(&fake, READ, &["--dry", "--json"]);
    let list: Value = serde_json::from_str(json.iter().find(|l| l.starts_with('[')).unwrap()).unwrap();
    assert_eq!(list.as_array().unwrap().len(), 5);
    assert!(list.as_array().unwrap().iter().all(|e| e["action"] == "send" || e["reason"].as_str().unwrap().len() > 10));
}

#[test]
fn a_run_sends_the_files_before_the_entry_and_a_second_run_sends_none() {
    let (fake, m) = prepared("send");
    let big = Spec { size: 2 * PART_BYTES + PART_BYTES / 2, ..spec("big") };
    let big_entry = m.keep(&big, None);
    m.keep(&spec("small"), None);
    fake.reset();
    let lines = m.ok(&fake, WRITE, &["--max-bytes", "10000000"]);
    eprintln!("{}", lines.join("\n"));
    assert!(has(&lines, "sent 2 entries"));
    assert_eq!((fake.count("entries"), fake.count("blob_files"), fake.count("blob_chunks"), fake.count("entry_blobs")), (2, 2, 4, 2));
    // the parts of the big file are 1 MiB, 1 MiB and the rest, and the row of the file says how many
    let parts = fake.db(WRITE).one("SELECT parts, size FROM blob_files WHERE id = ?1", vec![Arg::text(&big_entry.outputs[0].blob)]).unwrap();
    assert_eq!((parts.rows[0][0].int(), parts.rows[0][1].int()), (3, big_entry.outputs[0].size as i64));
    let sizes = fake.db(WRITE).one("SELECT LENGTH(data) FROM blob_chunks WHERE id = ?1 ORDER BY seq", vec![Arg::text(&big_entry.outputs[0].blob)]).unwrap();
    assert_eq!(sizes.rows.iter().map(|r| r[0].int()).collect::<Vec<_>>(), [1 << 20, 1 << 20, (PART_BYTES / 2) as i64]);
    eprintln!("insert of 2 entries (3 and 1 parts): {}", fake.counted());
    // the doc in the database is the signed entry, as a reader parses it
    let doc = fake.db(WRITE).one("SELECT doc FROM entries WHERE key = ?1", vec![Arg::text(&big_entry.key)]).unwrap().first().unwrap().text();
    assert_eq!(Entry::parse(&doc).unwrap(), big_entry);
    // the second run: both are there, and only the size of the database is written
    fake.reset();
    let dry = m.ok(&fake, READ, &["--dry"]);
    assert!(has(&dry, "0 would be sent") || has(&dry, "dry run: 0 entries"));
    assert!(has(&dry, "2 are there"));
    eprintln!("a dry run of 2 entries that are there: {}", fake.counted());
    fake.reset();
    let again = m.ok(&fake, WRITE, &[]);
    assert!(has(&again, "sent 0 entries"));
    eprintln!("a run that has nothing new (2 entries there): {}", fake.counted());
    assert_eq!(fake.stats()["rows_written"], 1, "only used_bytes is written");
    assert_eq!(fake.stats()["scans"].as_array().unwrap().len(), 2, "the settings are read whole, and the size of the database is summed");
    assert_eq!((fake.count("entries"), fake.count("blob_chunks")), (2, 4));
}

#[test]
fn a_file_that_compresses_is_stored_zstd_by_part_and_the_capacity_counts_the_stored_bytes() {
    let (fake, m) = prepared("zstd");
    let size = 2 * PART_BYTES + PART_BYTES / 2;
    // a pattern that compresses, and noise that does not: both in one entry set
    let pattern = pattern_of(7, size);
    let spec_p = Spec { size, ..spec("pattern") };
    let unsigned = m.unsigned(&spec_p, &pattern);
    let entry = sign_entry(&m.signing, &unsigned.key, &unsigned).unwrap();
    m.local.put_blob(&blob_id(&pattern), &pattern).unwrap();
    m.local.put_entry(&entry.key, &entry).unwrap();
    let noise = m.keep(&Spec { size: PART_BYTES + 5, ..spec("noise") }, None);
    let dry = m.ok(&fake, READ, &["--dry"]);
    eprintln!("{}", dry.join("\n"));
    assert!(dry.iter().any(|l| l.contains("send    pattern 1.0.0") && l.contains(" plain, ") && l.contains(" stored)")), "{dry:?}");
    m.ok(&fake, WRITE, &["--max-bytes", "100000000"]);
    let rows = fake.db(WRITE).one("SELECT seq, parts, encoding, plain, LENGTH(data) FROM blob_chunks WHERE id = ?1 ORDER BY seq", vec![Arg::text(&entry.outputs[0].blob)]).unwrap();
    assert_eq!(rows.rows.len(), 3);
    assert_eq!(rows.rows.iter().map(|r| r[2].text()).collect::<Vec<_>>(), ["zstd", "zstd", "zstd"]);
    assert_eq!(rows.rows.iter().map(|r| r[3].int()).collect::<Vec<_>>(), [1 << 20, 1 << 20, (PART_BYTES / 2) as i64]);
    assert!(rows.rows.iter().all(|r| r[4].int() < 4000), "a 251-byte pattern is a few hundred bytes a part: {:?}", rows.rows.iter().map(|r| r[4].int()).collect::<Vec<_>>());
    let file = fake.db(WRITE).one("SELECT size, stored, parts FROM blob_files WHERE id = ?1", vec![Arg::text(&entry.outputs[0].blob)]).unwrap();
    let stored: i64 = rows.rows.iter().map(|r| r[4].int()).sum();
    assert_eq!((file.rows[0][0].int(), file.rows[0][1].int(), file.rows[0][2].int()), (size as i64, stored, 3));
    // the noise stays as it is
    let noise_rows = fake.db(WRITE).one("SELECT encoding, plain, LENGTH(data) FROM blob_chunks WHERE id = ?1 ORDER BY seq", vec![Arg::text(&noise.outputs[0].blob)]).unwrap();
    assert_eq!(noise_rows.rows.iter().map(|r| (r[0].text(), r[1].int(), r[2].int())).collect::<Vec<_>>(), [("identity".to_string(), 1 << 20, 1 << 20), ("identity".to_string(), 5, 5)]);
    // the capacity counts what is stored: less than the plain bytes by far
    let used: i64 = fake.db(WRITE).one("SELECT value FROM settings WHERE name = 'used_bytes'", vec![]).unwrap().first().unwrap().int();
    assert!(used < (PART_BYTES + 5) as i64 + 50_000 && used >= (PART_BYTES + 5) as i64, "{used}");
    // every part decodes alone to the plain bytes that the id of the file names
    let mut plain = Vec::new();
    for seq in 0..3 {
        let part = fake.db(WRITE).one("SELECT data, plain FROM blob_chunks WHERE id = ?1 AND seq = ?2", vec![Arg::text(&entry.outputs[0].blob), Arg::Int(seq)]).unwrap();
        let Cell::Blob(stored) = &part.rows[0][0] else { panic!("a part is a blob: {:?}", part.rows[0][0]) };
        plain.extend(cache_encoding::decode("zstd", stored, part.rows[0][1].int() as usize).unwrap());
    }
    assert_eq!(plain, pattern);
    assert_eq!(blob_id(&plain), entry.outputs[0].blob);
    let again = m.ok(&fake, WRITE, &[]);
    assert!(has(&again, "sent 0 entries"));
}

/// A kept entry whose file is the pattern (it compresses to a few hundred bytes).
fn keep_pattern(m: &Machine, name: &'static str, size: usize) -> Entry {
    let data = pattern_of(name.len(), size);
    let unsigned = m.unsigned(&Spec { size, ..spec(name) }, &data);
    let entry = sign_entry(&m.signing, &unsigned.key, &unsigned).unwrap();
    m.local.put_blob(&blob_id(&data), &data).unwrap();
    m.local.put_entry(&entry.key, &entry).unwrap();
    entry
}

#[test]
fn the_capacity_counts_stored_bytes_so_plain_bytes_over_it_start_no_eviction_and_stored_bytes_over_it_do() {
    // scaled down from the real capacity: 2 500 000 for 2.5 GB. Plain bytes over the capacity that store far smaller: no eviction.
    let (fake, m) = prepared("stored-capacity");
    let capacity = "2500000";
    for name in ["one", "two", "three", "four", "five"] {
        keep_pattern(&m, name, 600_000);
    }
    let plain_total = 5 * 600_000;
    assert!(plain_total > 2_500_000, "the plain bytes are over the capacity");
    let lines = m.ok(&fake, WRITE, &["--max-bytes", capacity, "--evict"]);
    eprintln!("{}", lines.join("\n"));
    assert!(has(&lines, "sent 5 entries (2.9 MB plain,"), "{lines:?}");
    let used: i64 = fake.db(WRITE).one("SELECT value FROM settings WHERE name = 'used_bytes'", vec![]).unwrap().first().unwrap().int();
    let chunks: i64 = fake.db(WRITE).one("SELECT SUM(LENGTH(data)) FROM blob_chunks", vec![]).unwrap().first().unwrap().int();
    let docs: i64 = fake.db(WRITE).one("SELECT SUM(LENGTH(doc)) FROM entries", vec![]).unwrap().first().unwrap().int();
    assert_eq!(used, chunks + docs, "the database reports the stored bytes (parts and documents) as used");
    assert!(used < 100_000 && used < plain_total as i64 / 20, "{used} stored for {plain_total} plain");
    assert!(has(&lines, "no entry is evicted"), "{lines:?}");
    assert_eq!(fake.count("evicted"), 0);
    assert_eq!(fake.count("entries"), 5);
    // the stats of this machine say both numbers
    let line = last_store_line(&m.dir).unwrap();
    eprintln!("{line}");
    assert!(line.contains("5 entries sent, 2.9 MB plain stored as") && line.contains("stored bytes of 2.4 MB") && line.contains("the capacity counts stored bytes"), "{line}");
    // stored bytes over ninety percent of the capacity: four files that do not compress, 575 000 bytes each (2.3 MB stored of 2.5 MB)
    for name in ["noise-a", "noise-b", "noise-c", "noise-d"] {
        m.keep(&Spec { size: 575_000, ..spec(name) }, None);
    }
    let dry = m.ok(&fake, READ, &["--dry", "--evict"]);
    assert!(dry.iter().any(|l| l.contains("capacity counts stored bytes: the database held") && l.contains("plain)")), "{dry:?}");
    // the five crates of the pattern are named by a lock file, the noise is not: the noise goes first
    let lock = m.dir.join("Cargo.lock");
    let text: String = ["one", "two", "three", "four", "five"].iter().map(|n| format!("[[package]]\nname = \"{n}\"\nversion = \"1.0.0\"\n\n")).collect();
    fs::write(&lock, format!("version = 3\n\n{text}")).unwrap();
    let lock = lock.display().to_string();
    let lines = m.ok(&fake, WRITE, &["--evict", "--lockfile", &lock]);
    eprintln!("{}", lines.join("\n"));
    let used: i64 = fake.db(WRITE).one("SELECT value FROM settings WHERE name = 'used_bytes'", vec![]).unwrap().first().unwrap().int();
    assert!(has(&lines, "eviction: 9"), "stored bytes are over 90 percent: {lines:?}");
    assert!(has(&lines, "1 entries of least value"), "{lines:?}");
    assert_eq!(fake.count("evicted"), 1);
    assert!(used * 100 / 2_500_000 <= 80, "{used}");
    let left: Vec<String> = fake.db(WRITE).one("SELECT crate FROM entries ORDER BY crate", vec![]).unwrap().rows.iter().map(|r| r[0].text()).collect();
    eprintln!("left after the eviction: {left:?}");
    assert_eq!(left.len(), 8);
    assert!(["one", "two", "three", "four", "five"].iter().all(|n| left.contains(&n.to_string())), "{left:?}");
}

#[test]
fn a_file_over_the_cap_is_named_with_its_crate_and_size_and_not_sent() {
    let (fake, m) = prepared("cap");
    m.keep(&Spec { size: 300_000, ..spec("heavy") }, None);
    m.keep(&Spec { size: 1000, ..spec("light") }, None);
    // a cap of 100 000 plain bytes for one file, lowered with the setting
    let dry = m.ok(&fake, READ, &["--dry", "--max-file-bytes", "100000"]);
    eprintln!("{}", dry.join("\n"));
    assert!(dry.iter().any(|l| l.contains("skip    heavy 1.0.0") && l.contains("libheavy.rlib of heavy 1.0.0 is 300000 plain bytes (0.3 MB), at most 100000 for one file (lowered with --max-file-bytes)")), "{dry:?}");
    assert!(has(&dry, "send    light 1.0.0"));
    // without the setting the cap is a gigabyte and the file goes
    let dry = m.ok(&fake, READ, &["--dry"]);
    assert!(has(&dry, "send    heavy 1.0.0"), "{dry:?}");
    // a cap a reader would not read is refused
    let (result, _) = m.run(&fake, READ, &["--dry", "--max-file-bytes", "2000000000"]);
    assert!(result.unwrap_err().contains("--max-file-bytes 2000000000: from 1 to 1073741824"));
    let (result, _) = m.run(&fake, READ, &["--dry", "--max-file-bytes", "0"]);
    assert!(result.is_err());
}

#[test]
fn a_hit_of_the_worker_reads_one_row_of_entries_and_one_row_for_each_part() {
    let (fake, m) = prepared("hit");
    let entry = m.keep(&Spec { size: PART_BYTES + 10, ..spec("hit") }, None);
    m.ok(&fake, WRITE, &[]);
    fake.reset();
    // the statements the Worker sends for one hit, the same text as in worker.mjs
    let db = fake.db(READ);
    db.one("SELECT doc FROM entries WHERE namespace = 'pool' AND key = ?1 ORDER BY signer", vec![Arg::text(&entry.key)]).unwrap();
    for seq in 0..2 {
        db.one(
            "SELECT data, parts, encoding, plain FROM blob_chunks WHERE id = ?1 AND seq = ?2",
            vec![Arg::text(&entry.outputs[0].blob), Arg::Int(seq)],
        )
        .unwrap();
    }
    db.one("SELECT name, value FROM settings WHERE name IN ('used_bytes', 'max_bytes')", vec![]).unwrap();
    let s = fake.stats();
    eprintln!("one hit of a file in 2 parts (1 entries request, 2 part requests, the fill once a minute): {}", fake.counted());
    assert!(s["scans"].as_array().unwrap().is_empty(), "every statement of a hit uses an index: {s}");
    assert_eq!(s["rows_written"], 0);
}

#[test]
fn only_the_measurement_rows_of_registry_crates_leave_and_no_private_name_is_in_the_database() {
    let (fake, m) = prepared("rows");
    m.keep(&spec("serde"), None);
    m.keep(&Spec { registry: false, ..spec("secret_workspace_crate") }, None);
    let log = MetaLog::open(&m.dir, POOL_SCOPE);
    let now = cache::now_s();
    for (name, registry) in [("serde", true), ("secret_workspace_crate", false)] {
        let row = Row {
            event: Event::Compile,
            at_s: now,
            crate_name: name.to_string(),
            version: "1.0.0".to_string(),
            key: id_of(HashRole::Id, &[name.as_bytes()]),
            kept: true,
            compile_ms: 900,
            hit_ms: 0,
            from: "local".to_string(),
            out_bytes: 10,
            stderr_bytes: 0,
            rustc: "rustc 1.100.1".to_string(),
            target: "x86_64-unknown-linux-gnu".to_string(),
            azci: "test".to_string(),
            meta: Meta { registry, ..Meta::default() },
        };
        assert!(log.append(&row).unwrap());
    }
    let lines = m.ok(&fake, WRITE, &[]);
    assert!(has(&lines, "and 1 measurement rows"), "{lines:?}");
    assert_eq!(fake.count("meta_rows"), 1);
    // run again: the same row is not stored twice
    m.ok(&fake, WRITE, &[]);
    assert_eq!(fake.count("meta_rows"), 1);
    for table in ["entries", "meta_rows", "blob_files", "evicted"] {
        let hits = fake.db(WRITE).one(&format!("SELECT COUNT(*) FROM {table} WHERE {} LIKE '%secret_workspace%'", if table == "meta_rows" { "line" } else if table == "blob_files" { "id" } else { "crate" }), vec![]).unwrap();
        assert_eq!(hits.first().unwrap().int(), 0, "{table}");
    }
}

#[test]
fn over_ninety_percent_the_entries_of_least_value_go_to_eighty_and_come_back_only_when_the_capacity_grows() {
    let (fake, m) = prepared("evict");
    let names = ["alpha", "beta", "gamma", "delta", "epsilon"];
    let compile = [10_000, 100, 20_000, 5_000, 8_000];
    for (name, ms) in names.iter().zip(compile) {
        m.keep(&Spec { compile_ms: ms, ..spec(*name) }, None);
    }
    let lock = m.dir.join("Cargo.lock");
    let text: String = names.iter().map(|n| format!("[[package]]\nname = \"{n}\"\nversion = \"1.0.0\"\n\n")).collect();
    fs::write(&lock, format!("version = 3\n\n{text}")).unwrap();
    let lock = lock.display().to_string();
    // a capacity a little under what the five entries take
    let lines = m.ok(&fake, WRITE, &["--lockfile", &lock, "--max-bytes", "520000"]);
    assert!(has(&lines, "sent 5 entries"));
    let used: i64 = fake.db(WRITE).one("SELECT value FROM settings WHERE name = 'used_bytes'", vec![]).unwrap().first().unwrap().int();
    assert!(used * 100 / 520_000 > 90, "{used}");
    let refs = fake.db(WRITE).one("SELECT MIN(refs), MAX(refs) FROM entries", vec![]).unwrap();
    assert_eq!((refs.rows[0][0].int(), refs.rows[0][1].int()), (1, 1), "each crate is named by the one lock file");
    // the plan first
    let dry = m.ok(&fake, WRITE, &["--dry", "--evict"]);
    eprintln!("{}", dry.iter().filter(|l| l.contains("evict")).cloned().collect::<Vec<_>>().join("\n"));
    assert!(has(&dry, "evict   beta 1.0.0"), "beta saves the least for its size");
    assert_eq!(fake.count("entries"), 5, "a dry run evicts none");
    fake.reset();
    let lines = m.ok(&fake, WRITE, &["--evict"]);
    eprintln!("{}", lines.join("\n"));
    eprintln!("eviction of one entry with its file: {}", fake.counted());
    let left: Vec<String> = fake.db(WRITE).one("SELECT crate FROM entries ORDER BY crate", vec![]).unwrap().rows.iter().map(|r| r[0].text()).collect();
    assert!(!left.contains(&"beta".to_string()), "{left:?}");
    assert!(left.contains(&"gamma".to_string()), "the entry that saves the most stays: {left:?}");
    let used: i64 = fake.db(WRITE).one("SELECT value FROM settings WHERE name = 'used_bytes'", vec![]).unwrap().first().unwrap().int();
    assert!(used * 100 / 520_000 <= 80, "{used}");
    assert_eq!(fake.count("evicted") as usize, 5 - left.len());
    assert_eq!(fake.count("blob_files") as usize, left.len(), "the files of an evicted entry go with it");
    assert_eq!(fake.count("blob_chunks") as usize, left.len());
    // the same entries are held back at this capacity, and said so
    let again = m.ok(&fake, WRITE, &[]);
    assert!(has(&again, "sent 0 entries"));
    assert_eq!(refused_count(&m.dir), 5 - left.len());
    assert!(refused_lines(&m.dir)[0].contains("beta 1.0.0") || refused_lines(&m.dir).iter().any(|l| l.starts_with("beta 1.0.0")));
    assert!(pressure_note(&m.dir).contains("refused"));
    // a larger capacity raises the epoch and they are sent again
    let grown = m.ok(&fake, WRITE, &["--max-bytes", "5000000"]);
    assert!(has(&grown, "capacity epoch 2"));
    assert_eq!(fake.count("entries"), 5);
    assert_eq!(refused_count(&m.dir), 0);
}

fn pressure_note(dir: &Path) -> String {
    crate::cache_http::pressure_line("cache.test", 91, refused_count(dir).max(1))
}

#[test]
fn a_pool_list_is_checked_with_the_release_key_and_a_lower_serial_is_refused() {
    let (fake, m) = prepared("pool-list");
    let release = Signing::generate().unwrap();
    let dir = folder("pool-list-files");
    let (text, sig) = make_pool_list(release.signing_keys(), 3, 100, &[m.signing.verify_keys()]).unwrap();
    let path = dir.join("pool-list");
    fs::write(&path, &text).unwrap();
    fs::write(cache_trust::signature_path(&path), &sig).unwrap();
    let run_with = |release: Option<&VerifyKeys>, extra: &[&str]| {
        let mut args: Vec<String> = vec!["--url".into(), fake.url.clone(), "--from".into(), m.dir.display().to_string(), "--pool-list".into(), path.display().to_string()];
        args.extend(extra.iter().map(|a| a.to_string()));
        let home = m.home.display().to_string();
        let get = move |name: &str| match name {
            "AZCI_MESH_HOME" => Some(home.clone()),
            "AZCI_CACHE_TOKEN" => Some(WRITE.to_string()),
            _ => None,
        };
        let mut lines = Vec::new();
        let result = run(&args, &get, &mut |l| lines.push(l.to_string()), release);
        (result, lines)
    };
    // a build without the release key cannot check a list
    assert!(run_with(None, &[]).0.unwrap_err().contains("no release key in this build"));
    // another key's signature is refused before any row is written
    let other = Signing::generate().unwrap();
    assert!(run_with(Some(&other.verify_keys()), &[]).0.unwrap_err().contains("not signed by the release key"));
    assert_eq!(fake.count("pool_lists"), 0);
    let (result, lines) = run_with(Some(&release.verify_keys()), &[]);
    result.unwrap();
    assert!(has(&lines, "pool list: serial 3, 1 signers, signed by the release key"));
    let row = fake.db(WRITE).one("SELECT serial, text, sig FROM pool_lists", vec![]).unwrap();
    assert_eq!(row.rows[0][0].int(), 3);
    assert_eq!(row.rows[0][1].text(), text);
    assert_eq!(azul_crypto::vectors::decode_hex(&row.rows[0][2].text()).unwrap(), sig);
    // the same serial again is refused: a new list has a higher one
    assert!(run_with(Some(&release.verify_keys()), &[]).0.unwrap_err().contains("serial 3"));
}

#[test]
fn a_wrong_token_and_missing_settings_are_errors_that_never_print_the_token() {
    let (fake, m) = prepared("tokens");
    m.keep(&spec("serde"), None);
    let (result, lines) = m.run(&fake, "not-the-token-3f9a", &[]);
    let why = result.unwrap_err();
    assert!(why.contains("refused the token") && !why.contains("not-the-token-3f9a"), "{why}");
    assert!(lines.iter().all(|l| !l.contains("not-the-token-3f9a")));
    // no address, no token
    let get = |_: &str| None::<String>;
    let mut lines = Vec::new();
    let why = run(&["--from".to_string(), m.dir.display().to_string()], &get, &mut |l| lines.push(l.to_string()), None).unwrap_err();
    assert!(why.contains("no address of the database"), "{why}");
    let why = run(&["--url".to_string(), fake.url.clone(), "--from".to_string(), m.dir.display().to_string()], &get, &mut |l| lines.push(l.to_string()), None).unwrap_err();
    assert!(why.contains("no token"), "{why}");
    // the token one way only, and a file of tokens is read to its first line
    let tokens = folder("tokens-files");
    fs::write(tokens.join("t"), format!("{WRITE}\nsecond line\n")).unwrap();
    let o = parse(&["--token-file".to_string(), tokens.join("t").display().to_string()]).unwrap();
    assert_eq!(&**token_of(&o, &|_: &str| None::<String>).unwrap().unwrap(), WRITE);
    let both = |name: &str| (name == "AZCI_CACHE_TOKEN").then(|| "x".to_string());
    assert!(token_of(&o, &both).unwrap_err().contains("one way only"));
    assert!(parse(&["--nonsense".to_string()]).unwrap_err().contains("not a flag"));
    assert!(parse(&["--max-bytes".to_string(), "lots".to_string()]).unwrap_err().contains("no number"));
}

/// The Worker of cache.azlin.io (`worker.mjs`, run by Node), over the fake database.
struct WorkerProcess {
    child: Child,
    url: String,
}

impl Drop for WorkerProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn worker_of(fake: &Fake, delay_ms: u64) -> WorkerProcess {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../azci-cache/serve.mjs");
    let mut child = Command::new("node")
        .arg(script)
        .env("TURSO_READ_URL", &fake.url)
        .env("TURSO_READ_TOKEN", READ)
        .env("DELAY_MS", delay_ms.to_string())
        .stdout(Stdio::piped())
        .spawn()
        .expect("node is needed to run the Worker");
    let mut url = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut url).unwrap();
    WorkerProcess { child, url: url.trim().to_string() }
}

#[test]
#[ignore = "needs node: cargo test -- --ignored the_real_worker"]
fn the_real_worker_code_serves_what_cache_store_wrote_to_a_reader_that_judges_it() {
    use crate::{
        cache::ChainStore,
        cache_http::{HttpStore, Remote},
    };
    let (fake, m) = prepared("worker");
    let small = m.keep(&spec("serde"), None);
    let big = m.keep(&Spec { size: 2 * PART_BYTES + 99, ..spec("syn") }, None);
    let packed = keep_pattern(&m, "tokio", 2 * PART_BYTES + 99);
    m.ok(&fake, WRITE, &["--max-bytes", "100000000"]);
    let worker = worker_of(&fake, 0);
    let reader = |name: &str, url: &str, seconds: u64, strict: bool| {
        let dir = folder(&format!("worker-{name}-cache"));
        let local = LocalStore::open(&folder(&format!("worker-{name}-here")), 1 << 40).unwrap();
        let pool = Pool::new(1, 1, &[m.signing.verify_keys()]);
        let store = HttpStore::new(Remote { url: url.to_string(), seconds }, &dir, strict, None, false);
        (ChainStore::new(local, vec![Box::new(store)], strict).with_trust(cache_trust::Trust::new(1, None, Ok(pool))), dir)
    };
    fake.reset();
    let (chain, _) = reader("hit", &worker.url, 5, true);
    let found = chain.find(&small.key, POOL_SCOPE).unwrap().unwrap();
    assert_eq!((found.class, found.entry.crate_name.as_str()), ("pool", "serde"));
    eprintln!("the Worker, one hit of a crate with 1 file of 1 part (the fill is read once a minute): {}", fake.counted());
    fake.reset();
    let found = chain.find(&big.key, POOL_SCOPE).unwrap().unwrap();
    assert_eq!(found.blobs[0].len() as u64, big.outputs[0].size);
    eprintln!("the Worker, one hit of a crate with 1 file of 3 parts: {}", fake.counted());
    // a file stored zstd per part: the Worker serves the stored bytes as they are, the reader decodes them and judges the plain file
    let found = chain.find(&packed.key, POOL_SCOPE).unwrap().unwrap();
    assert_eq!(found.blobs[0].len() as u64, packed.outputs[0].size);
    assert_eq!(blob_id(&found.blobs[0]), packed.outputs[0].blob);
    let stored: i64 = fake.db(WRITE).one("SELECT stored FROM blob_files WHERE id = ?1", vec![Arg::text(&packed.outputs[0].blob)]).unwrap().first().unwrap().int();
    eprintln!("the Worker, a file of {} plain bytes stored as {stored} bytes (zstd per part) arrived and was judged on its plain bytes", packed.outputs[0].size);
    assert!(stored < 5000);
    // the answer carries the fill, and the host says what it holds
    let url = format!("{}/", worker.url);
    let page = https::send(&Call { method: "GET", url: &url, headers: &[], body: None, seconds: 5, most: 1 << 20, redirects: 0 }).unwrap();
    assert_eq!(page.status, 200);
    assert!(String::from_utf8_lossy(&page.body).contains("syn"));
    assert!(page.header("x-azci-cache-fill").is_some());
    // a Worker that answers after 3 s, a reader that waits 1 s
    let slow = worker_of(&fake, 3000);
    let (chain, dir) = reader("slow", &slow.url, 1, false);
    let started = std::time::Instant::now();
    assert!(chain.find(&small.key, POOL_SCOPE).unwrap().is_none());
    eprintln!("the Worker 3 s late, timeout 1 s: the lookup took {} ms and the crate is compiled; marker {}", started.elapsed().as_millis(), dir.join("remote-down").exists());
    assert!(started.elapsed().as_millis() < 2500);
}
