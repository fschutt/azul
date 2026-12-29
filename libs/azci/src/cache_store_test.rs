//! `azci cache store` against a database on this machine: the fake of Turso (`libs/azci-cache/fake-cache.py`, SQLite behind the
//! pipeline API, a read token and a write token). The numbers printed here are the ones the fake counts: requests, statements,
//! rows written and rows read (the rows that came back plus every row of a table the plan scans).

use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
};

use super::*;
use crate::scratch::Scratch;
use crate::{
    cache::{blob_id, id_of, Meta, Output, Producer},
    cache_meta::{Event, MetaLog, Row},
    cache_trust::{create_sign_key, make_pool_list, sign_entry, Signing},
    https::{self, Call},
};
use azul_crypto::hash::HashRole;

const WRITE: &str = "write-token";
const READ: &str = "read-token";

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-store-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder)
}

/// The fake database: a child process that prints its address, killed when this is dropped.
struct Fake {
    child: Child,
    url: String,
    _folder: Scratch,
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn fake(name: &str) -> Fake {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../azci-cache/fake-cache.py");
    let held = folder(name);
    let db = held.join("cache.sqlite");
    let mut child = Command::new("python3")
        .args(["-B", "-I"])
        .arg(script)
        .arg(db)
        .stdout(Stdio::piped())
        .spawn()
        .expect("python3 is needed for the fake database");
    let mut url = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut url).unwrap();
    Fake { child, url: url.trim().to_string(), _folder: held }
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
    dir: Scratch,
    home: Scratch,
    signing: Signing,
    local: LocalStore,
}

fn machine(name: &str) -> Machine {
    let dir = folder(&format!("{name}-cache"));
    let home = folder(&format!("{name}-home"));
    let signing = create_sign_key(&home.join("sign").join("cache-sign.key")).unwrap();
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
    ecosystem: &'static str,
}

fn spec(name: &'static str) -> Spec {
    Spec { name, compile_ms: 10_000, size: 100_000, registry: true, verified: 1, ecosystem: "rust" }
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
            ecosystem: s.ecosystem.to_string(),
            action: String::new(),
            lane: String::new(),
        }
    }

    /// An entry kept here, signed by `signer` (this machine's key unless another is given).
    fn keep(&self, s: &Spec, signer: Option<&Signing>) -> Entry {
        let data = data_of(s.name.bytes().fold(0usize, |a, b| a.wrapping_mul(131).wrapping_add(usize::from(b))), s.size);
        self.keep_data(s, &data, signer)
    }

    /// Like `keep`, with the bytes of the file given (two entries of two machines can name one file).
    fn keep_data(&self, s: &Spec, data: &[u8], signer: Option<&Signing>) -> Entry {
        let data = data.to_vec();
        let unsigned = self.unsigned(s, &data);
        let entry = sign_entry(signer.unwrap_or(&self.signing), &unsigned.key, &unsigned).unwrap();
        self.local.put_blob(&blob_id(&data), &data).unwrap();
        self.local.put_entry(&entry.key, &entry).unwrap();
        entry
    }

    /// A run of one command of `cache_store` on a thread that must end within a minute (a command that does not end is a failure of its
    /// own, as the `--schema` that went on to send the cache folder was). `store` reads the folder of this machine; the others do not.
    fn run_verb(&self, verb: Verb, fake: &Fake, token: &str, extra: &[&str]) -> (Result<u8, String>, Vec<String>) {
        let mut args: Vec<String> = vec!["--url".into(), fake.url.clone(), "--token".into(), token.to_string()];
        if verb == Verb::Store {
            args.extend(["--from".to_string(), self.dir.display().to_string()]);
        }
        args.extend(extra.iter().map(|a| a.to_string()));
        run_ending(verb, args, &self.home, None)
    }

    fn run(&self, fake: &Fake, token: &str, extra: &[&str]) -> (Result<u8, String>, Vec<String>) {
        self.run_verb(Verb::Store, fake, token, extra)
    }

    fn ok(&self, fake: &Fake, token: &str, extra: &[&str]) -> Vec<String> {
        self.ok_verb(Verb::Store, fake, token, extra)
    }

    fn ok_verb(&self, verb: Verb, fake: &Fake, token: &str, extra: &[&str]) -> Vec<String> {
        let (result, lines) = self.run_verb(verb, fake, token, extra);
        assert!(result.is_ok(), "{} {extra:?}: {result:?}\n{}", verb.word(), lines.join("\n"));
        lines
    }
}

/// `run` on a thread of its own: the answer arrives within a minute, or the test fails (the thread is left behind). Standard input is empty.
fn run_ending(verb: Verb, args: Vec<String>, home: &Path, release: Option<VerifyKeys>) -> (Result<u8, String>, Vec<String>) {
    let home = home.display().to_string();
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let get = |name: &str| (name == "AZCI_MESH_HOME").then(|| home.clone());
        let mut lines = Vec::new();
        let result = run(verb, &args, &get, &mut |line| lines.push(line.to_string()), release.as_ref(), &mut || None);
        let _ = sender.send((result, lines));
    });
    receiver.recv_timeout(std::time::Duration::from_secs(60)).unwrap_or_else(|_| panic!("{} did not end within a minute", verb.word()))
}

fn has(lines: &[String], part: &str) -> bool {
    lines.iter().any(|l| l.contains(part))
}

fn prepared(name: &str) -> (Fake, Machine) {
    let (fake, machine) = (fake(name), machine(name));
    machine.ok_verb(Verb::InitSchema, &fake, WRITE, &[]);
    (fake, machine)
}

#[test]
fn the_schema_text_is_split_into_statements_and_runs_again_without_harm() {
    let statements = schema_statements(SCHEMA);
    assert!(statements.len() >= 15, "{}", statements.len());
    assert!(statements.iter().all(|s| !s.is_empty() && !s.contains("--") && !s.ends_with(';')));
    assert!(statements.iter().any(|s| s.starts_with("CREATE TABLE IF NOT EXISTS blob_chunks")));
    let (fake, machine) = prepared("schema");
    let again = machine.ok_verb(Verb::InitSchema, &fake, WRITE, &[]);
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
    Stored { key: key.to_string(), signer: "s".to_string(), crate_name: crate_name.to_string(), version: "1".to_string(), compile_ms, hit_ms: 10, bytes: 100_000, refs, hits: 0, inserted_at, doc_bytes: 1000, ecosystem: "rust".to_string() }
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
            Context { me: Some(&me), pool: $pool, least_verified: $least, max_file_bytes: MOST_FILE_BYTES, known: &known, pool_signers: false }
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
    let there = Known { there: [(me.key_id.clone(), good.key.clone())].into(), evicted: HashSet::new() };
    assert_eq!(decide(&good, &Context { me: Some(&me), pool: None, least_verified: 1, max_file_bytes: MOST_FILE_BYTES, known: &there, pool_signers: false }), Outcome::There);
    let evicted = Known { there: HashSet::new(), evicted: [(me.key_id.clone(), good.key.clone())].into() };
    assert!(matches!(decide(&good, &Context { me: Some(&me), pool: None, least_verified: 1, max_file_bytes: MOST_FILE_BYTES, known: &evicted, pool_signers: false }), Outcome::Refuse(_)));
    assert!(matches!(decide(&good, &Context { me: None, pool: None, least_verified: 1, max_file_bytes: MOST_FILE_BYTES, known: &known, pool_signers: false }), Outcome::Skip(_)));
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
    assert!(has(&lines, "send    memchr 1.0.0 (1 files, 97.7 KiB plain, 97.7 KiB stored)"));
    assert!(has(&lines, "send    serde 1.0.0"));
    assert!(has(&lines, "skip    secret_workspace_crate 1.0.0") && has(&lines, "never leaves this machine"));
    assert!(has(&lines, "skip    fresh 1.0.0") && has(&lines, "compiled again and equal 0 times"));
    assert!(has(&lines, "skip    foreign 1.0.0") && has(&lines, "not by the key of this machine"));
    assert!(has(&lines, "dry run: 2 entries (195.3 KiB plain, 195.3 KiB stored) would be sent, 0 are there, 3 are skipped, 0 refused"));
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
    m.ok_verb(Verb::SetCapacity, &fake, WRITE, &["10000000"]);
    fake.reset();
    let lines = m.ok(&fake, WRITE, &[]);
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
    m.ok_verb(Verb::SetCapacity, &fake, WRITE, &["100000000"]);
    m.ok(&fake, WRITE, &[]);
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
    m.ok_verb(Verb::SetCapacity, &fake, WRITE, &[capacity]);
    let lines = m.ok(&fake, WRITE, &[]);
    let evicting = m.ok_verb(Verb::Evict, &fake, WRITE, &[]);
    eprintln!("{}\n{}", lines.join("\n"), evicting.join("\n"));
    assert!(has(&lines, "sent 5 entries (2.9 MiB plain,"), "{lines:?}");
    let used: i64 = fake.db(WRITE).one("SELECT value FROM settings WHERE name = 'used_bytes'", vec![]).unwrap().first().unwrap().int();
    let chunks: i64 = fake.db(WRITE).one("SELECT SUM(LENGTH(data)) FROM blob_chunks", vec![]).unwrap().first().unwrap().int();
    let docs: i64 = fake.db(WRITE).one("SELECT SUM(LENGTH(doc)) FROM entries", vec![]).unwrap().first().unwrap().int();
    assert_eq!(used, chunks + docs, "the database reports the stored bytes (parts and documents) as used");
    assert!(used < 100_000 && used < plain_total as i64 / 20, "{used} stored for {plain_total} plain");
    assert!(has(&evicting, "no entry is evicted"), "{evicting:?}");
    assert_eq!(fake.count("evicted"), 0);
    assert_eq!(fake.count("entries"), 5);
    // the stats of this machine say both numbers
    let line = last_store_line(&m.dir).unwrap();
    eprintln!("{line}");
    assert!(line.contains("5 entries sent, 2.9 MiB plain stored as") && line.contains("stored bytes of 2.4 MiB") && line.contains("the capacity counts stored bytes"), "{line}");
    // stored bytes over ninety percent of the capacity: four files that do not compress, 575 000 bytes each (2.3 MB stored of 2.5 MB)
    for name in ["noise-a", "noise-b", "noise-c", "noise-d"] {
        m.keep(&Spec { size: 575_000, ..spec(name) }, None);
    }
    let dry = m.ok(&fake, READ, &["--dry"]);
    assert!(dry.iter().any(|l| l.contains("capacity counts stored bytes: the database held") && l.contains("plain)")), "{dry:?}");
    // the five crates of the pattern are named by a lock file, the noise is not: the noise goes first
    let lock = m.dir.join("Cargo.lock");
    let text: String = ["one", "two", "three", "four", "five"].iter().map(|n| format!("[[package]]\nname = \"{n}\"\nversion = \"1.0.0\"\n\n")).collect();
    fs::write(&lock, format!("version = 3\n\n{text}")).unwrap();
    let lock = lock.display().to_string();
    m.ok(&fake, WRITE, &["--lockfile", &lock]);
    let lines = m.ok_verb(Verb::Evict, &fake, WRITE, &[]);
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
    assert!(dry.iter().any(|l| l.contains("skip    heavy 1.0.0") && l.contains("libheavy.rlib of heavy 1.0.0 is 300000 plain bytes (0.3 MiB), at most 100000 for one file (lowered with --max-file-bytes)")), "{dry:?}");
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
    let now = crate::clock::now_s();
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
    m.ok_verb(Verb::SetCapacity, &fake, WRITE, &["520000"]);
    let lines = m.ok(&fake, WRITE, &["--lockfile", &lock]);
    assert!(has(&lines, "sent 5 entries"));
    let used: i64 = fake.db(WRITE).one("SELECT value FROM settings WHERE name = 'used_bytes'", vec![]).unwrap().first().unwrap().int();
    assert!(used * 100 / 520_000 > 90, "{used}");
    let refs = fake.db(WRITE).one("SELECT MIN(refs), MAX(refs) FROM entries", vec![]).unwrap();
    assert_eq!((refs.rows[0][0].int(), refs.rows[0][1].int()), (1, 1), "each crate is named by the one lock file");
    // the plan first
    let dry = m.ok_verb(Verb::Evict, &fake, WRITE, &["--dry"]);
    eprintln!("{}", dry.iter().filter(|l| l.contains("evict")).cloned().collect::<Vec<_>>().join("\n"));
    assert!(has(&dry, "evict   beta 1.0.0"), "beta saves the least for its size");
    assert_eq!(fake.count("entries"), 5, "a dry run evicts none");
    fake.reset();
    let lines = m.ok_verb(Verb::Evict, &fake, WRITE, &[]);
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
    let grown = m.ok_verb(Verb::SetCapacity, &fake, WRITE, &["5000000"]);
    assert!(has(&grown, "capacity epoch 2"));
    m.ok(&fake, WRITE, &[]);
    assert_eq!(fake.count("entries"), 5);
    assert_eq!(refused_count(&m.dir), 0);
}

fn setting(fake: &Fake, name: &str) -> String {
    let answer = fake.db(WRITE).one("SELECT value FROM settings WHERE name = ?1", vec![Arg::text(name)]).unwrap();
    answer.rows.first().map_or_else(String::new, |row| row[0].text())
}

#[test]
fn a_ceiling_is_a_setting_of_its_own_ecosystem_and_a_name_that_is_no_ecosystem_is_refused() {
    let (fake, m) = prepared("ceiling");
    let capacity = setting(&fake, "max_bytes");
    let first = m.ok_verb(Verb::SetCapacity, &fake, WRITE, &["700000", "--ecosystem", "go"]);
    assert!(has(&first, "capacity of go: 0 -> 700000 bytes"), "{first:?}");
    assert!(!has(&first, "capacity epoch"), "a first ceiling raises no epoch: {first:?}");
    assert_eq!(setting(&fake, "max_bytes.go"), "700000");
    assert_eq!(setting(&fake, "max_bytes"), capacity, "the capacity of the database is not the ceiling of an ecosystem");
    let raised = m.ok_verb(Verb::SetCapacity, &fake, WRITE, &["900000", "--ecosystem", "go"]);
    assert!(has(&raised, "capacity of go: 700000 -> 900000 bytes"), "{raised:?}");
    assert!(has(&raised, "capacity epoch 2"), "{raised:?}");
    assert_eq!(setting(&fake, "max_bytes.go"), "900000");
    for name in ["Go", "9go", "go-lang", "a-name-that-is-longer-than-sixteen"] {
        let (result, _) = m.run_verb(Verb::SetCapacity, &fake, WRITE, &["900000", "--ecosystem", name]);
        let why = result.unwrap_err();
        assert!(why.contains("--ecosystem") && why.contains("lower case"), "{name}: {why}");
    }
    assert_eq!(setting(&fake, "max_bytes.go"), "900000", "a refused name changes no setting");
}

#[test]
fn an_ecosystem_over_its_own_ceiling_loses_entries_of_its_own_and_the_others_stay() {
    let (fake, m) = prepared("evict-eco");
    for name in ["alpha", "beta", "gamma"] {
        m.keep(&spec(name), None);
    }
    for name in ["go-one", "go-two", "go-three"] {
        m.keep(&Spec { ecosystem: "go", ..spec(name) }, None);
    }
    let sent = m.ok(&fake, WRITE, &[]);
    assert!(has(&sent, "sent 6 entries"), "{sent:?}");
    let in_ecosystem = |name: &str| fake.db(WRITE).one("SELECT COUNT(*) FROM entries WHERE ecosystem = ?1", vec![Arg::text(name)]).unwrap().first().unwrap().int();
    assert_eq!((in_ecosystem("rust"), in_ecosystem("go")), (3, 3));
    // no capacity of the database and no ceiling: no entry is evicted, and the line says why
    let none = m.ok_verb(Verb::Evict, &fake, WRITE, &[]);
    assert!(has(&none, "no capacity is set"), "{none:?}");
    // a ceiling a little under what the three entries of go take (300000 bytes of files and their documents)
    m.ok_verb(Verb::SetCapacity, &fake, WRITE, &["320000", "--ecosystem", "go"]);
    let dry = m.ok_verb(Verb::Evict, &fake, WRITE, &["--dry"]);
    assert!(has(&dry, "eviction of go:") && has(&dry, "would go"), "{dry:?}");
    assert!(!has(&dry, "eviction of rust") && !has(&dry, "the database is at"), "only the ecosystem with a ceiling is looked at: {dry:?}");
    assert_eq!((in_ecosystem("rust"), in_ecosystem("go")), (3, 3), "a dry run evicts none");
    let lines = m.ok_verb(Verb::Evict, &fake, WRITE, &[]);
    assert!(has(&lines, "eviction of go:") && has(&lines, "1 entries of least value"), "{lines:?}");
    assert_eq!((in_ecosystem("rust"), in_ecosystem("go")), (3, 2), "one entry of go goes, the three of rust stay");
    let evicted = fake.db(WRITE).one("SELECT ecosystem, COUNT(*) FROM evicted GROUP BY ecosystem", vec![]).unwrap();
    assert_eq!(evicted.rows.len(), 1, "{:?}", evicted.rows.len());
    assert_eq!((evicted.rows[0][0].text(), evicted.rows[0][1].int()), ("go".to_string(), 1));
    assert_eq!(fake.count("blob_files"), 5, "the file of the evicted entry goes with it");
    let again = m.ok_verb(Verb::Evict, &fake, WRITE, &[]);
    assert!(has(&again, "eviction of go: at") && has(&again, "no entry is evicted"), "{again:?}");
}

#[test]
fn init_schema_adds_the_ecosystem_column_to_a_database_of_before_and_its_rows_read_rust() {
    let (fake, m) = (fake("older"), machine("older"));
    // the schema of before the word: every line that names the ecosystem is left out
    let older: String = SCHEMA.lines().filter(|l| !l.contains("ecosystem")).collect::<Vec<_>>().join("\n");
    for statement in schema_statements(&older) {
        fake.db(WRITE).one(&statement, vec![]).unwrap();
    }
    let columns = |table: &str| fake.db(WRITE).one(&format!("SELECT COUNT(*) FROM pragma_table_info('{table}') WHERE name = 'ecosystem'"), vec![]).unwrap().first().unwrap().int();
    assert_eq!((columns("entries"), columns("evicted")), (0, 0), "the database of before has no such column");
    fake.db(WRITE)
        .one(
            "INSERT INTO entries (namespace, key, signer, doc, crate, version, compile_ms, bytes, inserted_at) VALUES ('pool', 'k', 's', '{}', 'serde', '1.0.0', 900, 10, 7)",
            vec![],
        )
        .unwrap();
    let dry = m.ok_verb(Verb::InitSchema, &fake, WRITE, &["--dry"]);
    assert!(has(&dry, "the column ecosystem would be added to entries") && has(&dry, "the column ecosystem would be added to evicted"), "{dry:?}");
    assert_eq!((columns("entries"), columns("evicted")), (0, 0), "a dry run adds none");
    let lines = m.ok_verb(Verb::InitSchema, &fake, WRITE, &[]);
    assert!(has(&lines, "the column ecosystem is added to entries; its rows read rust"), "{lines:?}");
    assert!(has(&lines, "the column ecosystem is added to evicted; its rows read rust"), "{lines:?}");
    assert_eq!((columns("entries"), columns("evicted")), (1, 1));
    let row = fake.db(WRITE).one("SELECT ecosystem FROM entries WHERE key = 'k'", vec![]).unwrap();
    assert_eq!(row.first().unwrap().text(), "rust", "a row of before reads rust without a copy");
    let index = fake.db(WRITE).one("SELECT COUNT(*) FROM pragma_index_list('entries') WHERE name = 'entries_unit'", vec![]).unwrap();
    assert_eq!(index.first().unwrap().int(), 1, "the index over the ecosystem is made");
    // a second run finds the columns and adds none
    let again = m.ok_verb(Verb::InitSchema, &fake, WRITE, &[]);
    assert!(!has(&again, "is added to"), "{again:?}");
    assert_eq!((columns("entries"), columns("evicted")), (1, 1));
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
        let mut args: Vec<String> = vec!["--url".into(), fake.url.clone(), "--token".into(), WRITE.into(), path.display().to_string()];
        args.extend(extra.iter().map(|a| a.to_string()));
        run_ending(Verb::SetPoolList, args, &m.home, release.cloned())
    };
    // a build without the release key cannot check a list
    assert!(run_with(None, &[]).0.unwrap_err().contains("no release key in this build"));
    // another key's signature is refused before any row is written
    let other = Signing::generate().unwrap();
    assert!(run_with(Some(&other.verify_keys()), &[]).0.unwrap_err().contains("not signed by the release key"));
    assert_eq!(fake.count("pool_lists"), 0);
    let (result, lines) = run_with(Some(&release.verify_keys()), &["--quorum", "2"]);
    result.unwrap();
    assert!(has(&lines, "quorum: 2"));
    assert_eq!(fake.db(WRITE).one("SELECT value FROM settings WHERE name = 'quorum'", vec![]).unwrap().rows[0][0].text(), "2");
    assert!(has(&lines, "pool list: serial 3, 1 signers, signed by the release key"));
    let row = fake.db(WRITE).one("SELECT serial, text, sig FROM pool_lists", vec![]).unwrap();
    assert_eq!(row.rows[0][0].int(), 3);
    assert_eq!(row.rows[0][1].text(), text);
    assert_eq!(azul_crypto::vectors::decode_hex(&row.rows[0][2].text()).unwrap(), sig);
    // the same serial again is refused: a new list has a higher one
    assert!(run_with(Some(&release.verify_keys()), &[]).0.unwrap_err().contains("serial 3"));
}

/// A database that holds a pool list (serial 5, signed by a release key) naming the key of `m` and the key `member`; the release key.
fn with_pool_list(fake: &Fake, m: &Machine, member: &Signing, name: &str) -> VerifyKeys {
    let release = Signing::generate().unwrap();
    let dir = folder(name);
    let (text, sig) = make_pool_list(release.signing_keys(), 5, 100, &[m.signing.verify_keys(), member.verify_keys()]).unwrap();
    let path = dir.join("pool-list");
    fs::write(&path, &text).unwrap();
    fs::write(cache_trust::signature_path(&path), &sig).unwrap();
    let args: Vec<String> = vec!["--url".into(), fake.url.clone(), "--token".into(), WRITE.into(), path.display().to_string()];
    run_ending(Verb::SetPoolList, args, &m.home, Some(release.verify_keys())).0.unwrap();
    release.verify_keys()
}

fn store_with(fake: &Fake, m: &Machine, release: &VerifyKeys, extra: &[&str]) -> (Result<u8, String>, Vec<String>) {
    let mut args: Vec<String> = vec!["--url".into(), fake.url.clone(), "--token".into(), WRITE.into(), "--from".into(), m.dir.display().to_string()];
    args.extend(extra.iter().map(|a| a.to_string()));
    run_ending(Verb::Store, args, &m.home, Some(release.clone()))
}

#[test]
fn signer_pool_sends_the_entries_of_every_key_of_the_pool_list() {
    let (fake, m) = prepared("signer-pool");
    let member = Signing::generate().unwrap();
    let release = with_pool_list(&fake, &m, &member, "signer-pool-list");
    let theirs = m.keep(&spec("serde"), Some(&member));
    let mine = m.keep(&spec("rand"), None);
    // by default only the key of this machine is sent
    let (result, lines) = store_with(&fake, &m, &release, &["--dry"]);
    result.unwrap();
    assert!(has(&lines, "serde") && has(&lines, "skip") && has(&lines, "--signer pool sends the entries of every key of the pool list"), "{lines:?}");
    assert!(has(&lines, "dry run: 1 entries"), "{lines:?}");
    // with --signer pool both go, and the plan names the signer of each
    let (result, lines) = store_with(&fake, &m, &release, &["--signer", "pool", "--dry"]);
    result.unwrap();
    assert!(has(&lines, "dry run: 2 entries"), "{lines:?}");
    assert!(has(&lines, &format!("signed by {}", &member.key_id()[..8])), "{lines:?}");
    assert!(has(&lines, "pool list of the database: serial 5, 2 signers"), "{lines:?}");
    let (result, lines) = store_with(&fake, &m, &release, &["--signer", "pool"]);
    result.unwrap();
    assert!(has(&lines, "sent 2 entries"), "{lines:?}");
    let rows = fake.db(WRITE).one("SELECT key, signer FROM entries ORDER BY crate", vec![]).unwrap().rows;
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().any(|r| r[0].text() == theirs.key && r[1].text() == member.key_id()));
    assert!(rows.iter().any(|r| r[0].text() == mine.key && r[1].text() == m.signing.key_id()));
    // a second run finds both there
    let (result, lines) = store_with(&fake, &m, &release, &["--signer", "pool", "--dry"]);
    result.unwrap();
    assert!(has(&lines, "dry run: 0 entries") && has(&lines, "2 are there"), "{lines:?}");
    assert!(parse(Verb::Store, &["--signer".to_string(), "everyone".to_string()]).unwrap_err().contains("self (the key of this machine"));
}

#[test]
fn signer_pool_refuses_a_key_off_the_list_and_a_file_that_is_not_its_hash() {
    let (fake, m) = prepared("signer-pool-refuse");
    let member = Signing::generate().unwrap();
    let release = with_pool_list(&fake, &m, &member, "signer-pool-refuse-list");
    let rogue = Signing::generate().unwrap();
    m.keep(&spec("serde"), Some(&rogue));
    let damaged = m.keep(&spec("rand"), Some(&member));
    let blob = &damaged.outputs[0].blob;
    let hex = blob.split_once('-').unwrap().1;
    let path = m.dir.join(format!("v{}", crate::cache::FORMAT)).join("checked-blobs").join(&hex[..2]).join(blob);
    let mut bytes = fs::read(&path).unwrap();
    bytes[0] ^= 0xff;
    fs::write(&path, bytes).unwrap();
    let ok = m.keep(&spec("log"), Some(&member));
    let (result, lines) = store_with(&fake, &m, &release, &["--signer", "pool", "--dry"]);
    result.unwrap();
    assert!(has(&lines, "which is not in the pool list (serial 5)"), "{lines:?}");
    assert!(has(&lines, "does not match its hash"), "{lines:?}");
    assert!(has(&lines, "dry run: 1 entries") && has(&lines, "2 refused"), "{lines:?}");
    let (result, _) = store_with(&fake, &m, &release, &["--signer", "pool"]);
    result.unwrap();
    let rows = fake.db(WRITE).one("SELECT key FROM entries", vec![]).unwrap().rows;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0][0].text(), ok.key);
    // a signature that does not belong to the entry is refused with the key it claims
    let mut forged = m.keep(&spec("regex"), Some(&member));
    let mut stolen = m.keep(&spec("cfg-if"), Some(&rogue)).signer.unwrap();
    stolen.key_id = member.key_id().to_string();
    forged.signer = Some(stolen);
    m.local.put_entry(&forged.key, &forged).unwrap();
    let (_, lines) = store_with(&fake, &m, &release, &["--signer", "pool", "--dry"]);
    assert!(has(&lines, "the signature of the key") && has(&lines, "is no good"), "{lines:?}");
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
    let why = run(Verb::Store, &["--from".to_string(), m.dir.display().to_string()], &get, &mut |l| lines.push(l.to_string()), None, &mut || None).unwrap_err();
    assert!(why.contains("no address of the database"), "{why}");
    let why = run(Verb::Store, &["--url".to_string(), fake.url.clone(), "--from".to_string(), m.dir.display().to_string()], &get, &mut |l| lines.push(l.to_string()), None, &mut || None).unwrap_err();
    assert!(why.contains("no token"), "{why}");
    assert!(parse(Verb::Store, &["--nonsense".to_string()]).unwrap_err().contains("not a flag"));
    let (lots, _) = m.run_verb(Verb::SetCapacity, &fake, WRITE, &["lots"]);
    assert!(lots.unwrap_err().contains("no number"));
}

#[test]
fn a_token_of_a_dash_is_read_from_standard_input_one_line_for_each_database() {
    let mut o = parse(Verb::Evict, &["--token".to_string(), "-".to_string(), "--hits-token".to_string(), "-".to_string()]).unwrap();
    let mut lines = vec!["  first-fake-token  \n".to_string(), "second-fake-token\n".to_string()].into_iter();
    let notes = resolve_tokens(&mut o, &mut || lines.next()).unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!((o.token.as_deref().map(String::as_str), o.hits_token.as_deref().map(String::as_str)), (Some("first-fake-token"), Some("second-fake-token")));
    // a token on the command line is used as it is, the standard input stays unread, and a note names the flag
    let mut o = parse(Verb::Store, &["--token".to_string(), " fake-token ".to_string()]).unwrap();
    let notes = resolve_tokens(&mut o, &mut || panic!("the input is not read")).unwrap();
    assert_eq!(o.token.as_deref().map(String::as_str), Some("fake-token"));
    assert_eq!(notes, [literal_token_note("--token")]);
    assert!(notes[0].contains("--token TOKEN on the command line") && notes[0].contains("--token - reads the token from standard input") && !notes[0].contains("fake-token"));
    // both flags with a token of their own: one note for each, and neither note holds a token
    let mut o = parse(Verb::Evict, &["--token".to_string(), "fake-one".to_string(), "--hits-token".to_string(), "fake-two".to_string()]).unwrap();
    let notes = resolve_tokens(&mut o, &mut || panic!("the input is not read")).unwrap();
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert!(notes[1].contains("--hits-token TOKEN") && notes.iter().all(|n| !n.contains("fake-")), "{notes:?}");
    // no line, an empty line, a long line: errors that do not hold what was read
    let mut o = parse(Verb::Store, &["--token".to_string(), "-".to_string()]).unwrap();
    assert!(resolve_tokens(&mut o, &mut || None).unwrap_err().contains("there is none"));
    let mut o = parse(Verb::Store, &["--token".to_string(), "-".to_string()]).unwrap();
    assert!(resolve_tokens(&mut o, &mut || Some("  \n".to_string())).unwrap_err().contains("empty"));
    let mut o = parse(Verb::Store, &["--token".to_string(), "-".to_string()]).unwrap();
    assert!(resolve_tokens(&mut o, &mut || Some("x".repeat(MOST_TOKEN_BYTES + 1))).unwrap_err().contains("a token is shorter"));
    // a run with --token - reads the line the caller gives
    let (fake, m) = prepared("token-stdin");
    let args = vec!["--url".to_string(), fake.url.clone(), "--token".to_string(), "-".to_string(), "--from".to_string(), m.dir.display().to_string(), "--dry".to_string()];
    let get = |_: &str| None::<String>;
    let mut out = Vec::new();
    let mut input = vec![format!("{WRITE}\n")].into_iter();
    run(Verb::Store, &args, &get, &mut |l| out.push(l.to_string()), None, &mut || input.next()).unwrap();
    assert!(!out.iter().any(|l| l.contains(WRITE)));
}

#[test]
fn a_token_is_in_no_line_that_any_command_prints_whether_it_works_or_not() {
    let (fake, m) = populated("token-secret");
    let release = Signing::generate().unwrap();
    let dir = folder("token-secret-files");
    let (text, sig) = make_pool_list(release.signing_keys(), 5, 100, &[m.signing.verify_keys()]).unwrap();
    let pool = dir.join("pool-list");
    fs::write(&pool, &text).unwrap();
    fs::write(cache_trust::signature_path(&pool), &sig).unwrap();
    let pool = pool.display().to_string();
    let counters = self::fake("token-secret-counters");
    let keys = dir.join("keys");
    fs::write(&keys, format!("{}\n", "33-".to_string() + &"ab".repeat(48))).unwrap();
    let keys = keys.display().to_string();
    // the tokens of the fakes are the known ones; the wrong one and a closed address fail the commands
    let secret = "fake-secret-token-5d1c";
    let closed = "http://127.0.0.1:9";
    let all: Vec<(Verb, Vec<String>)> = vec![
        (Verb::InitSchema, vec![]),
        (Verb::SetCapacity, vec!["4000000".into()]),
        (Verb::SetPoolList, vec![pool.clone()]),
        (Verb::Store, vec!["--from".into(), m.dir.display().to_string()]),
        (Verb::Evict, vec![]),
        (Verb::RemoveEntries, vec!["--keys-file".into(), keys]),
    ];
    for (verb, extra) in &all {
        // success: the token of the fake, printed nowhere
        let mut args: Vec<String> = vec!["--url".into(), fake.url.clone(), "--token".into(), WRITE.into()];
        args.extend(extra.iter().cloned());
        let (result, lines) = run_ending(*verb, args, &m.home, Some(release.verify_keys()));
        assert!(result.is_ok(), "{}: {result:?} {lines:?}", verb.word());
        assert!(!lines.iter().any(|l| l.contains(WRITE)), "{}: {lines:?}", verb.word());
        // failure: a token the database refuses, and an address that does not answer
        for (url, token) in [(fake.url.as_str(), secret), (closed, secret)] {
            let mut args: Vec<String> = vec!["--url".into(), url.to_string(), "--token".into(), token.to_string()];
            args.extend(extra.iter().cloned());
            let (result, lines) = run_ending(*verb, args, &m.home, Some(release.verify_keys()));
            let why = result.unwrap_err();
            assert!(!why.contains(secret) && !lines.iter().any(|l| l.contains(secret)), "{}: {why} {lines:?}", verb.word());
        }
    }
    // the counter database: the same, for the command that reads two databases and for the one that makes the table
    let mut args: Vec<String> = vec!["--url".into(), fake.url.clone(), "--token".into(), WRITE.into(), "--hits-url".into(), counters.url.clone(), "--hits-token".into(), secret.into()];
    let (result, lines) = run_ending(Verb::Evict, args.clone(), &m.home, None);
    assert!(result.is_ok() && has(&lines, "hit counts are not read") && !lines.iter().any(|l| l.contains(secret)), "{lines:?}");
    args = vec!["--url".into(), counters.url.clone(), "--token".into(), secret.into()];
    let (result, lines) = run_ending(Verb::InitHits, args, &m.home, None);
    assert!(!result.unwrap_err().contains(secret) && !lines.iter().any(|l| l.contains(secret)));
}

/// A machine whose cache folder holds entries (one of them in three parts): what every command other than `store` must leave alone.
fn populated(name: &str) -> (Fake, Machine) {
    let (fake, m) = prepared(name);
    m.keep(&spec("serde"), None);
    m.keep(&Spec { size: 2 * PART_BYTES + 5, ..spec("syn") }, None);
    keep_pattern(&m, "tokio", PART_BYTES + 9);
    (fake, m)
}

/// No entry, file or measurement row is in the database.
fn no_entry_was_sent(fake: &Fake) {
    for table in ["entries", "entry_blobs", "blob_files", "blob_chunks", "meta_rows"] {
        assert_eq!(fake.count(table), 0, "{table}");
    }
}

#[test]
fn init_schema_with_a_populated_cache_folder_sends_no_entry_and_ends_at_once() {
    let (fake, m) = populated("init-schema-populated");
    // the cache folder holds many entries and a lot of bytes: a command that went on to send them would take far longer than this
    for n in 0..20 {
        m.keep(&Spec { size: 1_000_000, ..spec(Box::leak(format!("bulk{n}").into_boxed_str())) }, None);
    }
    fake.reset();
    let began = std::time::Instant::now();
    let lines = m.ok_verb(Verb::InitSchema, &fake, WRITE, &[]);
    assert!(began.elapsed().as_secs() < 20, "{:?}", began.elapsed());
    eprintln!("{}\n{}", lines.join("\n"), fake.counted());
    assert!(has(&lines, "schema: ") && has(&lines, "statements run") && !has(&lines, "sent "), "{lines:?}");
    assert!(fake.stats()["requests"].as_u64().unwrap() <= 6, "{}", fake.counted());
    no_entry_was_sent(&fake);
    // and again: the same
    m.ok_verb(Verb::InitSchema, &fake, WRITE, &[]);
    no_entry_was_sent(&fake);
}

#[test]
fn init_hits_makes_the_counter_table_once_and_sends_no_entry() {
    let (fake, m) = populated("init-hits-populated");
    let counters = self::fake("init-hits-counters");
    fake.reset();
    let lines = m.ok_verb(Verb::InitHits, &counters, WRITE, &[]);
    assert!(has(&lines, "counter schema: ") && has(&lines, "statements run"), "{lines:?}");
    let columns: Vec<String> = counters.db(WRITE).one("SELECT name FROM pragma_table_info('hits') ORDER BY cid", vec![]).unwrap().rows.iter().map(|r| r[0].text()).collect();
    assert_eq!(columns, ["day", "key", "n"]);
    counters.db(WRITE).run(&[Stmt::new("INSERT INTO hits (day, key, n) VALUES ('2026-12-16', 'k', 3)", vec![])]).unwrap();
    // a second run changes no row
    counters.reset();
    m.ok_verb(Verb::InitHits, &counters, WRITE, &[]);
    assert_eq!(counters.stats()["rows_written"], 0, "{}", counters.counted());
    assert_eq!(counters.count("hits"), 1);
    // the cache database was not asked, and the cache folder sent no entry
    assert_eq!(fake.stats()["requests"], 0);
    no_entry_was_sent(&fake);
    // a dry run says what it would run and asks no database
    let dry = m.run_verb(Verb::InitHits, &counters, WRITE, &["--dry"]).1;
    assert!(has(&dry, "would run"), "{dry:?}");
}

#[test]
fn set_capacity_with_a_populated_cache_folder_sends_no_entry() {
    let (fake, m) = populated("set-capacity-populated");
    let first = m.ok_verb(Verb::SetCapacity, &fake, WRITE, &["10000000"]);
    assert!(has(&first, "capacity: 0 -> 10000000 bytes") || has(&first, "capacity: "), "{first:?}");
    let raised = m.ok_verb(Verb::SetCapacity, &fake, WRITE, &["20000000"]);
    assert!(has(&raised, "capacity epoch 2"), "{raised:?}");
    no_entry_was_sent(&fake);
    // a dry run changes no setting
    m.ok_verb(Verb::SetCapacity, &fake, WRITE, &["30000000", "--dry"]);
    let max = fake.db(WRITE).one("SELECT value FROM settings WHERE name = 'max_bytes'", vec![]).unwrap().rows[0][0].text();
    assert_eq!(max, "20000000");
    // the number is a number, and at least one
    assert!(m.run_verb(Verb::SetCapacity, &fake, WRITE, &["lots"]).0.unwrap_err().contains("no number"));
    assert!(m.run_verb(Verb::SetCapacity, &fake, WRITE, &["0"]).0.unwrap_err().contains("at least one byte"));
    assert!(m.run_verb(Verb::SetCapacity, &fake, WRITE, &[]).0.unwrap_err().contains("words"));
}

#[test]
fn set_pool_list_with_a_populated_cache_folder_sends_no_entry() {
    let (fake, m) = populated("set-pool-list-populated");
    let release = Signing::generate().unwrap();
    let dir = folder("set-pool-list-files");
    let (text, sig) = make_pool_list(release.signing_keys(), 4, 100, &[m.signing.verify_keys()]).unwrap();
    let path = dir.join("pool-list");
    fs::write(&path, &text).unwrap();
    fs::write(cache_trust::signature_path(&path), &sig).unwrap();
    let args = vec!["--url".to_string(), fake.url.clone(), "--token".to_string(), WRITE.to_string(), path.display().to_string(), "--quorum".to_string(), "1".to_string()];
    let (result, lines) = run_ending(Verb::SetPoolList, args, &m.home, Some(release.verify_keys()));
    result.unwrap();
    assert!(has(&lines, "pool list: serial 4"), "{lines:?}");
    assert_eq!(fake.count("pool_lists"), 1);
    no_entry_was_sent(&fake);
    // the quorum is a small number
    let args = vec!["--url".to_string(), fake.url.clone(), "--token".to_string(), WRITE.to_string(), path.display().to_string(), "--quorum".to_string(), "0".to_string()];
    assert!(run_ending(Verb::SetPoolList, args, &m.home, Some(release.verify_keys())).0.unwrap_err().contains("--quorum is 1 to"));
}

#[test]
fn evict_with_a_populated_cache_folder_sends_no_entry() {
    let (fake, m) = populated("evict-populated");
    m.ok_verb(Verb::SetCapacity, &fake, WRITE, &["1000000"]);
    let lines = m.ok_verb(Verb::Evict, &fake, WRITE, &[]);
    assert!(has(&lines, "no entry is evicted"), "{lines:?}");
    assert!(has(&lines, "hit counts are not read"), "{lines:?}");
    no_entry_was_sent(&fake);
    let dry = m.ok_verb(Verb::Evict, &fake, READ, &["--dry"]);
    assert!(has(&dry, "no entry is evicted"), "{dry:?}");
    no_entry_was_sent(&fake);
}

#[test]
fn remove_entries_with_a_populated_cache_folder_sends_no_entry() {
    let (fake, m) = populated("remove-populated");
    let lines = m.ok_verb(Verb::RemoveEntries, &fake, WRITE, &["--signer", "abcdef01", "--day", "2026-01-01"]);
    assert!(has(&lines, "0 entries") && has(&lines, "no entry matches"), "{lines:?}");
    no_entry_was_sent(&fake);
}

/// The size the tables hold, by the SQL the commands use.
fn used_by_tables(fake: &Fake) -> i64 {
    fake.db(WRITE).one(&format!("SELECT {USED_SQL}"), vec![]).unwrap().rows[0][0].int()
}

fn used_by_setting(fake: &Fake) -> i64 {
    fake.db(WRITE).one("SELECT value FROM settings WHERE name = 'used_bytes'", vec![]).unwrap().rows[0][0].text().parse().unwrap()
}

#[test]
fn a_run_that_was_stopped_half_way_leaves_a_size_that_the_next_write_corrects() {
    let (fake, m) = prepared("used-recompute");
    m.keep(&spec("serde"), None);
    m.ok(&fake, WRITE, &[]);
    assert_eq!(used_by_setting(&fake), used_by_tables(&fake));
    // a store that was killed: its files are in the database, no entry names them, and the size setting says what it said at its start
    let db = fake.db(WRITE);
    db.run(&[
        Stmt::new("INSERT INTO blob_chunks (id, seq, parts, encoding, plain, data) VALUES ('33-loose', 0, 1, 'identity', 4, x'01020304')", vec![]),
        Stmt::new("INSERT INTO blob_files (id, size, stored, parts) VALUES ('33-loose', 4, 4, 1)", vec![]),
        Stmt::new("UPDATE settings SET value = '14' WHERE name = 'used_bytes'", vec![]),
    ])
    .unwrap();
    assert_eq!(used_by_setting(&fake), 14);
    assert_ne!(used_by_tables(&fake), 14);
    // any run that writes records the sum of the tables, whatever the setting said: here a run that sends no entry at all
    m.ok_verb(Verb::SetCapacity, &fake, WRITE, &["10000000"]);
    assert_eq!(used_by_setting(&fake), used_by_tables(&fake));
    // and the plain run that sends none (the entry is there)
    db.run(&[Stmt::new("UPDATE settings SET value = '15' WHERE name = 'used_bytes'", vec![])]).unwrap();
    let lines = m.ok(&fake, WRITE, &[]);
    assert!(has(&lines, "sent 0 entries"), "{lines:?}");
    assert_eq!(used_by_setting(&fake), used_by_tables(&fake));
    // a store that sends many entries writes the size on the way, so that a kill part of the way leaves the size of what was sent
    for n in 0..(RECORD_USED_EVERY + 3) {
        m.keep(&Spec { size: 3_000, ..spec(Box::leak(format!("many{n}").into_boxed_str())) }, None);
    }
    fake.reset();
    m.ok(&fake, WRITE, &[]);
    assert_eq!(used_by_setting(&fake), used_by_tables(&fake));
}

/// Two machines send entries; one file is named by an entry of each, so that removing the entries of the first leaves that file.
fn two_signers(name: &str) -> (Fake, Machine, Machine, Vec<Entry>, Vec<Entry>) {
    let (fake, a) = prepared(name);
    let b = machine(&format!("{name}-b"));
    let shared = data_of(7, 150_000);
    let doomed = vec![a.keep(&spec("doomed1"), None), a.keep_data(&spec("doomed2"), &shared, None)];
    let kept = vec![b.keep_data(&spec("kept1"), &shared, None), b.keep(&spec("kept2"), None)];
    assert!(a.ok(&fake, WRITE, &[]).iter().any(|l| l.contains("sent 2 entries")));
    assert!(b.ok(&fake, WRITE, &[]).iter().any(|l| l.contains("sent 2 entries")));
    (fake, a, b, doomed, kept)
}

fn day_of_insert(fake: &Fake, signer: &str) -> String {
    let at = fake.db(WRITE).one("SELECT MIN(inserted_at) FROM entries WHERE signer = ?1", vec![Arg::text(signer)]).unwrap().rows[0][0].int();
    cache_meta::day_of(at as u64)
}

#[test]
fn remove_entries_by_signer_and_day_lists_first_and_keeps_a_file_that_another_entry_names() {
    let (fake, a, _b, doomed, kept) = two_signers("remove-signer");
    let signer = doomed[0].signer.as_ref().unwrap().key_id.clone();
    let day = day_of_insert(&fake, &signer);
    assert_eq!((fake.count("entries"), fake.count("blob_files"), fake.count("entry_blobs")), (4, 3, 4));
    // a file that no entry names, and a size that is wrong: what a store that was stopped leaves
    fake.db(WRITE)
        .run(&[
            Stmt::new("INSERT INTO blob_chunks (id, seq, parts, encoding, plain, data) VALUES ('33-loose', 0, 1, 'identity', 4, x'01020304')", vec![]),
            Stmt::new("INSERT INTO blob_files (id, size, stored, parts) VALUES ('33-loose', 4, 4, 1)", vec![]),
            Stmt::new("UPDATE settings SET value = '7' WHERE name = 'used_bytes'", vec![]),
        ])
        .unwrap();
    let selector = ["--signer", signer.as_str(), "--day", day.as_str()];
    // the dry run, with a token that cannot write: what would go, and no row is written
    fake.reset();
    let mut dry_args = selector.to_vec();
    dry_args.push("--dry");
    let dry = a.ok_verb(Verb::RemoveEntries, &fake, READ, &dry_args);
    eprintln!("{}", dry.join("\n"));
    assert!(has(&dry, "2 entries"), "{dry:?}");
    assert!(has(&dry, "1 files that no other entry names") && has(&dry, "1 files stay because a kept entry names them"), "{dry:?}");
    assert!(has(&dry, "1 loose files") && has(&dry, "would go"), "{dry:?}");
    assert!(has(&dry, "remove  doomed1 1.0.0") && has(&dry, "remove  doomed2 1.0.0"), "{dry:?}");
    assert!(has(&dry, "dry run: no row is written"), "{dry:?}");
    assert_eq!(fake.stats()["rows_written"], 0, "{}", fake.counted());
    assert_eq!((fake.count("entries"), fake.count("blob_files"), fake.count("evicted")), (4, 4, 0));
    // the real run needs a token that may write
    assert!(a.run_verb(Verb::RemoveEntries, &fake, READ, &selector).0.is_err());
    assert_eq!(fake.count("entries"), 4);
    let lines = a.ok_verb(Verb::RemoveEntries, &fake, WRITE, &selector);
    eprintln!("{}", lines.join("\n"));
    assert!(has(&lines, "removed 2 entries"), "{lines:?}");
    assert!(has(&lines, "used_bytes: the setting said"), "{lines:?}");
    // the entries of the other signer stay with their files; the file the removed entry shared with a kept one stays; the rest is gone
    let left: Vec<String> = fake.db(WRITE).one("SELECT crate FROM entries ORDER BY crate", vec![]).unwrap().rows.iter().map(|r| r[0].text()).collect();
    assert_eq!(left, ["kept1", "kept2"]);
    let files: Vec<String> = fake.db(WRITE).one("SELECT id FROM blob_files ORDER BY id", vec![]).unwrap().rows.iter().map(|r| r[0].text()).collect();
    let mut wanted: Vec<String> = kept.iter().map(|e| e.outputs[0].blob.clone()).collect();
    wanted.sort();
    assert_eq!(files, wanted, "the shared file and the file of the kept entry are left, the loose file and the file of the removed entry are not");
    assert_eq!(fake.count("blob_chunks"), 2);
    assert_eq!(fake.count("entry_blobs"), 2);
    // each removed entry is written to `evicted`, with a reason
    let evicted = fake.db(WRITE).one("SELECT key, signer, reason FROM evicted ORDER BY crate", vec![]).unwrap();
    assert_eq!(evicted.rows.len(), 2);
    assert!(evicted.rows.iter().all(|r| r[1].text() == signer && r[2].text().contains("remove-entries")), "{:?}", evicted.rows.iter().map(|r| r[2].text()).collect::<Vec<_>>());
    // the size is the sum of the tables
    assert_eq!(used_by_setting(&fake), used_by_tables(&fake));
    // a second run finds none
    let again = a.ok_verb(Verb::RemoveEntries, &fake, WRITE, &selector);
    assert!(has(&again, "no entry matches"), "{again:?}");
    // the entries are not sent again from the cache folder of the first machine at this capacity epoch? they were removed, not evicted by value:
    // they are in `evicted`, so a store keeps them away until the capacity grows
    let store = a.ok(&fake, WRITE, &[]);
    assert!(has(&store, "sent 0 entries"), "{store:?}");
}

#[test]
fn remove_entries_by_a_file_of_keys_and_the_selectors_that_are_refused() {
    let (fake, a, _b, doomed, kept) = two_signers("remove-keys");
    let dir = folder("remove-keys-files");
    let list = dir.join("keys-of-entries");
    fs::write(&list, format!("# one entry of the second machine\n\n{}\n{}\n", kept[1].key, kept[1].key)).unwrap();
    let path = list.display().to_string();
    let dry = a.ok_verb(Verb::RemoveEntries, &fake, READ, &["--keys-file", &path, "--dry"]);
    assert!(has(&dry, "1 keys of a file") && has(&dry, "1 entries"), "{dry:?}");
    assert_eq!(fake.count("entries"), 4);
    a.ok_verb(Verb::RemoveEntries, &fake, WRITE, &["--keys-file", &path]);
    let left: Vec<String> = fake.db(WRITE).one("SELECT crate FROM entries ORDER BY crate", vec![]).unwrap().rows.iter().map(|r| r[0].text()).collect();
    assert_eq!(left, ["doomed1", "doomed2", "kept1"]);
    assert_eq!(used_by_setting(&fake), used_by_tables(&fake));
    // refused: no selector, half a selector, a day that is none, a key that is none, an empty file, a signer that is no key id
    let why = |extra: &[&str]| a.run_verb(Verb::RemoveEntries, &fake, WRITE, extra).0.unwrap_err();
    assert!(why(&[]).contains("names what to take out"));
    assert!(why(&["--signer", "abcd"]).contains("go together"));
    assert!(why(&["--day", "2026-12-10"]).contains("go together"));
    let signer = doomed[0].signer.as_ref().unwrap().key_id.clone();
    assert!(why(&["--signer", &signer, "--day", "2026-02-31"]).contains("YYYY-MM-DD"));
    assert!(why(&["--signer", &signer, "--day", "yesterday"]).contains("YYYY-MM-DD"));
    assert!(why(&["--signer", "zz", "--day", "2026-12-10"]).contains("hexadecimal"));
    let bad = dir.join("bad-keys");
    fs::write(&bad, "not-a-key\n").unwrap();
    assert!(why(&["--keys-file", &bad.display().to_string()]).contains("is no key of an entry"));
    let empty = dir.join("no-keys");
    fs::write(&empty, "\n# only a comment\n").unwrap();
    assert!(why(&["--keys-file", &empty.display().to_string()]).contains("0 keys"));
    assert!(why(&["--keys-file", &dir.join("missing-keys").display().to_string()]).contains("missing-keys"));
    assert_eq!(fake.count("entries"), 3, "a refused run removes no entry");
}

#[test]
fn a_day_is_the_second_it_begins_and_a_day_that_does_not_exist_is_refused() {
    assert_eq!(day_start("1970-01-01").unwrap(), 0);
    assert_eq!(day_start("1970-01-02").unwrap(), 86_400);
    assert_eq!(day_start("2000-03-01").unwrap(), 951_868_800);
    assert_eq!(day_start("2024-02-29").unwrap(), 1_709_164_800);
    for day in ["2026-12-16", "2026-01-01", "2024-02-29", "2100-12-31", "2001-09-09"] {
        assert_eq!(cache_meta::day_of(day_start(day).unwrap()), day);
    }
    for bad in ["2026-02-31", "2023-02-29", "2026-13-01", "2026-00-10", "26-12-10", "2026-1-10", "2026/12/10", "", "1969-12-31", "2026-12-32"] {
        assert!(day_start(bad).unwrap_err().contains("YYYY-MM-DD"), "{bad}");
    }
}

/// The hit counts of the Worker (a second database, the table `hits`) change which entry goes first.
#[test]
fn the_hits_of_the_counter_database_keep_an_entry_that_the_saved_time_alone_would_evict() {
    let (fake, m) = prepared("hits-evict");
    let counters = self::fake("hits-evict-counters");
    m.ok_verb(Verb::InitHits, &counters, WRITE, &[]);
    let names = ["alpha", "beta", "gamma", "delta", "epsilon"];
    let compile = [10_000, 2_000, 20_000, 5_000, 8_000];
    let mut keys = Vec::new();
    for (name, ms) in names.iter().zip(compile) {
        keys.push(m.keep(&Spec { compile_ms: ms, ..spec(*name) }, None).key);
    }
    let lock = m.dir.join("Cargo.lock");
    let text: String = names.iter().map(|n| format!("[[package]]\nname = \"{n}\"\nversion = \"1.0.0\"\n\n")).collect();
    fs::write(&lock, format!("version = 3\n\n{text}")).unwrap();
    m.ok_verb(Verb::SetCapacity, &fake, WRITE, &["520000"]);
    m.ok(&fake, WRITE, &["--lockfile", &lock.display().to_string()]);
    // beta saves the least for its size; the Worker counted many hits of beta this week, and some of delta three months ago
    let today = cache_meta::day_of(crate::clock::now_s());
    let old = cache_meta::day_of(crate::clock::now_s() - 100 * 86_400);
    counters
        .db(WRITE)
        .run(&[
            Stmt::new("INSERT INTO hits (day, key, n) VALUES (?1, ?2, 1000)", vec![Arg::text(&today), Arg::text(&keys[1])]),
            Stmt::new("INSERT INTO hits (day, key, n) VALUES (?1, ?2, 100000)", vec![Arg::text(&old), Arg::text(&keys[3])]),
        ])
        .unwrap();
    let (url, token) = (counters.url.clone(), WRITE.to_string());
    let dry = m.ok_verb(Verb::Evict, &fake, WRITE, &["--hits-url", &url, "--hits-token", &token, "--dry"]);
    eprintln!("{}", dry.iter().filter(|l| l.contains("hit") || l.contains("evict")).cloned().collect::<Vec<_>>().join("\n"));
    assert!(has(&dry, "hit counts: 1 entries asked for in the last 90 days"), "the hits of a hundred days ago are not counted: {dry:?}");
    assert!(!has(&dry, "evict   beta"), "{dry:?}");
    assert!(has(&dry, "evict   delta 1.0.0"), "{dry:?}");
    let lines = m.ok_verb(Verb::Evict, &fake, WRITE, &["--hits-url", &url, "--hits-token", &token]);
    assert!(has(&lines, "hit counts: 1 entries"), "{lines:?}");
    let left: Vec<String> = fake.db(WRITE).one("SELECT crate FROM entries ORDER BY crate", vec![]).unwrap().rows.iter().map(|r| r[0].text()).collect();
    assert!(left.contains(&"beta".to_string()) && !left.contains(&"delta".to_string()), "{left:?}");
    assert_eq!(used_by_setting(&fake), used_by_tables(&fake));
    // the hits are read, never written: the counter database holds the two rows it had
    assert_eq!(counters.count("hits"), 2);
    // a counter database that cannot be read does not stop the eviction: one line says why the entries are ranked without it
    let wrong = m.ok_verb(Verb::Evict, &fake, WRITE, &["--hits-url", &url, "--hits-token", "wrong-token", "--dry"]);
    assert!(has(&wrong, "hit counts are not read") && has(&wrong, "refused the token"), "{wrong:?}");
    assert!(!wrong.iter().any(|l| l.contains("wrong-token")));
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
#[cfg_attr(not(feature = "real-node-tests"), ignore = "needs node: cargo test -p azlin-azci --features real-node-tests the_real_worker")]
fn the_real_worker_code_serves_what_cache_store_wrote_to_a_reader_that_judges_it() {
    use crate::{
        cache::ChainStore,
        cache_http::{HttpStore, Remote},
    };
    let (fake, m) = prepared("worker");
    let small = m.keep(&spec("serde"), None);
    let big = m.keep(&Spec { size: 2 * PART_BYTES + 99, ..spec("syn") }, None);
    let packed = keep_pattern(&m, "tokio", 2 * PART_BYTES + 99);
    m.ok_verb(Verb::SetCapacity, &fake, WRITE, &["100000000"]);
    m.ok(&fake, WRITE, &[]);
    let worker = worker_of(&fake, 0);
    let reader = |name: &str, url: &str, seconds: u64, strict: bool| {
        let dir = folder(&format!("worker-{name}-cache"));
        let keep1 = folder(&format!("worker-{name}-here"));
        let local = LocalStore::open(&keep1, 1 << 40).unwrap();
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
