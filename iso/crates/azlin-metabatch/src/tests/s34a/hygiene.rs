//! S34A-20: the hygiene test of the crate (W1 common rules, rule 7): the pure logic of the batcher and of the replica
//! rule has no panic, no lenient default, no hash iteration order, no clock, no I/O, no randomness, and no raw integer
//! named for a unit in its code.
//!
//! The crate's own mirror of the gates of `azlin-proto` (`units_gate_tests`, `ar3_*`), which do not scan a new crate until
//! an integration unit lists it. It reads every compiled file of the crate (lane W1-S34b's too), with the comments and the
//! test modules blanked by the lexer. A site that must stay says why on its own line (`// gate:<needle> allow: <why>`,
//! the kit's annotation); a `// collapse-ok:` comment is the older word for it, and this lane's files take none.

use azlin_proto::pins::gate::kit::{Debt, Gate};
use azlin_proto::pins::gate::{files, Needle, Root};

const ROOT: Root = Root {
    dir: "iso/crates/azlin-metabatch/src",
    min_files: 10,
};

const UNIT_SUFFIXES: [&str; 7] = ["_bytes", "_size", "_secs", "_ms", "_millis", "_days", "_at"];
const UNIT_NAMES: [&str; 8] = ["bytes", "size", "secs", "ms", "millis", "days", "at", "now"];
const RAW_NUMBERS: [&str; 14] = [
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize", "f32",
    "f64",
];

fn says_a_unit(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    UNIT_NAMES.contains(&name.as_str()) || UNIT_SUFFIXES.iter().any(|s| name.ends_with(s))
}

/// Whether a type is a raw number: `u64`, `&u64`, `&mut i64`, `Option<u32>`.
fn is_raw_number(ty: &str) -> bool {
    let ty: String = ty.chars().filter(|c| !c.is_whitespace()).collect();
    let ty = ty.trim_start_matches('&').trim_start_matches("mut");
    let ty = ty
        .strip_prefix("Option<")
        .and_then(|inner| inner.strip_suffix('>'))
        .unwrap_or(ty);
    RAW_NUMBERS.contains(&ty)
}

/// The raw numbers named for a unit on one line of code: `name: u64` (a field, a parameter, a constant) and
/// `fn name(..) -> u64`. The units gate of `azlin-proto` reads tokens; this reads lines, and it reads private items too.
fn raw_units_on(line: &str) -> usize {
    let mut found = 0;
    let chars: Vec<char> = line.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        if *c != ':' {
            continue;
        }
        let before = i.checked_sub(1).and_then(|j| chars.get(j)).copied();
        let after = chars.get(i + 1).copied();
        if before == Some(':') || after == Some(':') {
            continue; // a path, not a type ascription
        }
        let head: String = chars[..i].iter().collect();
        let name: String = head
            .trim_end()
            .chars()
            .rev()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect::<Vec<char>>()
            .into_iter()
            .rev()
            .collect();
        let ty: String = chars[i + 1..]
            .iter()
            .take_while(|c| !matches!(c, ',' | ')' | '=' | '{' | '}' | ';'))
            .collect();
        if !name.is_empty() && says_a_unit(&name) && is_raw_number(ty.trim()) {
            found += 1;
        }
    }
    if let Some(at) = line.find("fn ") {
        let rest = &line[at + 3..];
        let name: String = rest
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        if let Some(arrow) = rest.find("->") {
            let ty: String = rest[arrow + 2..]
                .chars()
                .take_while(|c| !matches!(c, '{' | ';'))
                .collect();
            let ty = ty.split(" where").next().unwrap_or("");
            if says_a_unit(&name) && is_raw_number(ty.trim()) {
                found += 1;
            }
        }
    }
    found
}

/// The needles of the gate, each with a planted case it must find and a clean case it must not.
fn needles() -> Vec<Needle> {
    vec![
        Needle::text(
            ".unwrap()",
            &["let v = x.unwrap();"],
            &["let v = x.unwrap_or(1);"],
        ),
        Needle::text(
            ".expect(",
            &["let v = x.expect(\"no\");"],
            &["let v = x.expected();"],
        ),
        Needle::text("panic!", &["panic!(\"no\");"], &["let panicked = 1;"]),
        Needle::text(
            "unreachable!",
            &["unreachable!();"],
            &["let reachable = 1;"],
        ),
        Needle::text("todo!", &["todo!();"], &["let todos = 1;"]),
        Needle::text(
            "unimplemented!",
            &["unimplemented!();"],
            &["let implemented = 1;"],
        ),
        Needle::text(
            "unwrap_or_default",
            &["let v = x.unwrap_or_default();"],
            &["let v = x.unwrap_or(1);"],
        ),
        Needle::text("let _ =", &["let _ = f();"], &["let _n = f();"]),
        Needle::text(".ok()", &["let v = r.ok();"], &["let v = r.is_ok();"]),
        Needle::text(
            "map_or(0",
            &["let v = x.map_or(0, f);"],
            &["let v = x.map_or(1, f);"],
        ),
        Needle::text(
            "HashMap",
            &["let m: HashMap<u8, u8> = HashMap::new();"],
            &["let m: BTreeMap<u8, u8> = BTreeMap::new();"],
        ),
        Needle::text(
            "HashSet",
            &["let s: HashSet<u8> = HashSet::new();"],
            &["let s: BTreeSet<u8> = BTreeSet::new();"],
        ),
        Needle::text(
            "SystemTime",
            &["let t = SystemTime::now();"],
            &["let t = system_time_of(x);"],
        ),
        Needle::text(
            "Instant::now",
            &["let t = Instant::now();"],
            &["let t = start.elapsed();"],
        ),
        Needle::text(
            "std::time",
            &["use std::time::Duration;"],
            &["use std::fmt::Debug;"],
        ),
        Needle::text("std::fs", &["use std::fs;"], &["use std::fmt;"]),
        Needle::text(
            "std::net",
            &["use std::net::IpAddr;"],
            &["use std::num::NonZeroU8;"],
        ),
        Needle::text("tokio", &["use tokio::sync::mpsc;"], &["let token = 1;"]),
        Needle::text(
            "rusqlite",
            &["use rusqlite::Connection;"],
            &["let sqlite = 1;"],
        ),
        Needle::text(
            "getrandom",
            &["getrandom::getrandom(&mut b);"],
            &["let random = 1;"],
        ),
        Needle::text(
            "rand::",
            &["let x = rand::random::<u8>();"],
            &["let operand = 1;"],
        ),
        Needle::line(
            "a raw integer named for a unit",
            raw_units_on,
            &[
                "pub wait_ms: u64,",
                "pub fn since(timeout_secs: i64) {}",
                "pub const LIMIT_BYTES: u64 = 10;",
                "pub fn total_bytes(&self) -> u64 {",
                "pub struct S { size: usize }",
            ],
            &[
                "pub wait: Millis,",
                "pub fn since(timeout: Secs) {}",
                "pub const LIMIT: ByteSize = ByteSize::mib(1);",
                "pub fn total(&self) -> ByteSize {",
                "pub count: u32,",
                "let waited = now.since(at);",
            ],
        ),
    ]
}

#[test]
fn s34a_20_hygiene() {
    Gate {
        name: "azlin-metabatch hygiene (no panic, no lenient default, no hash order, no clock, no I/O, no randomness, no raw unit)",
        roots: &[ROOT],
        needles: needles(),
        allows: &[],
        debt: Debt::None,
    }
    .run();
}

/// The files of this lane take no exception of the older kind (`// collapse-ok: <why>`), which the rules ask a hygiene
/// test to count.
#[test]
fn s34a_20_this_lane_takes_no_collapse_exception() {
    let mine = ["lib.rs", "batcher.rs", "queue.rs", "replica.rs", "stats.rs"];
    let all = files(&[ROOT]);
    let seen = all
        .iter()
        .filter(|f| {
            mine.iter()
                .any(|m| f.rel.ends_with(&format!("azlin-metabatch/src/{m}")))
        })
        .count();
    assert_eq!(
        seen,
        mine.len(),
        "the lane's five files are all compiled files of the crate"
    );
    for f in all.iter().filter(|f| {
        mine.iter()
            .any(|m| f.rel.ends_with(&format!("azlin-metabatch/src/{m}")))
    }) {
        assert!(
            !f.source.contains("collapse-ok:"),
            "{} takes an exception",
            f.rel
        );
    }
}

/// The scanner of raw units finds what it should in this crate's own style of code (the needle's planted and clean cases
/// are run by the gate; these are the harder lines).
#[test]
fn s34a_20_the_raw_unit_scanner_reads_signatures() {
    assert_eq!(raw_units_on("pub fn x(a_ms: u64, b_bytes: usize) {}"), 2);
    assert_eq!(
        raw_units_on("fn total_bytes(&self) -> Option<u64> where T: Copy {"),
        1
    );
    assert_eq!(
        raw_units_on("fn total_bytes(&self) -> ByteSize where T: Copy {"),
        0
    );
    assert_eq!(
        raw_units_on("fn total_bytes(&self) -> u64 where T: Copy {"),
        1
    );
    assert_eq!(
        raw_units_on("let x: BTreeMap<u8, u8> = BTreeMap::new();"),
        0
    );
    assert_eq!(raw_units_on("pub now: u64,"), 1);
    assert_eq!(raw_units_on("pub now: MonoTime,"), 0);
    assert_eq!(raw_units_on("use std::collections::BTreeMap;"), 0);
}
