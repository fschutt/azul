//! The per-query cost of the gate (DESIGN 7, 5.8): normalize, look up, bind. Ignored by default; the ticket runs it with
//! `cargo test --release -p azlin-azproxy sqlgate::bench -- --ignored --nocapture` and keeps the lines it prints.

use std::{hint::black_box, time::Instant};

use super::{
    allowlist::{statement_id, Allowlist, Entry, TextCache, DEFAULT_TEXT_CACHE},
    normalize::{normalize, Dialect, Limits, Value},
};

const KEY: &[u8] = b"the bench key of the site 32 by";

/// The statements of the old site that are sent most (SURVEY 1.2), with the values PDO's emulated prepares paste in.
const QUERIES: [(&str, &str); 4] = [
    ("SELECT COUNT(user_id) AS total FROM logged_in_users WHERE hash = ?", "SELECT COUNT(user_id) AS total FROM logged_in_users WHERE hash = 'b706a87cfbf9337141fb034938a84035eb09af98'"),
    ("SELECT * FROM users INNER JOIN logged_in_users ON users.id = logged_in_users.user_id WHERE logged_in_users.hash = ? LIMIT 1;", "SELECT * FROM users INNER JOIN logged_in_users ON users.id = logged_in_users.user_id WHERE logged_in_users.hash = 'b706a87cfbf9337141fb034938a84035eb09af98' LIMIT 1;"),
    ("SELECT string_id, string FROM translation_de WHERE page_id = 'GLOBAL'", "SELECT string_id, string FROM translation_de WHERE page_id = 'GLOBAL'"),
    ("SELECT * FROM pages WHERE path_relative_root = ?", "SELECT * FROM pages WHERE path_relative_root = 'index.php'"),
];

fn per_op(label: &str, rounds: u32, mut op: impl FnMut()) {
    for _ in 0..rounds / 10 {
        op();
    }
    let start = Instant::now();
    for _ in 0..rounds {
        op();
    }
    let nanos = start.elapsed().as_nanos() / u128::from(rounds);
    println!("BENCH {label}: {nanos} ns per query ({rounds} rounds)");
}

#[test]
#[cfg_attr(not(feature = "real-bench"), ignore = "a measurement: cargo test -r --features real-bench")]
fn bench_the_gate_per_query() {
    let mut list = Allowlist::new(true, 0);
    for (n, (source, _)) in QUERIES.iter().enumerate() {
        let normalized = normalize(source, Dialect::default(), Limits::default()).unwrap();
        list.insert(Entry::from_source(&normalized, &format!("q{n}"), "main", "bench", KEY).unwrap()).unwrap();
    }
    let calls: Vec<String> = list.entries().iter().map(|entry| entry.call_text().replace('?', "'b706a87cfbf9337141fb034938a84035eb09af98'")).collect();
    let claims = |_: &str| -> Option<Value> { None };
    let rounds = 200_000;
    let mut at = 0usize;
    per_op("normalize only (text of an emulated prepare)", rounds, || {
        at = (at + 1) % QUERIES.len();
        black_box(normalize(black_box(QUERIES[at].1), Dialect::default(), Limits::default()).unwrap());
    });
    per_op("normalize + lookup + bind (text mode)", rounds, || {
        at = (at + 1) % QUERIES.len();
        black_box(list.check_text(black_box(QUERIES[at].1), Dialect::default(), Limits::default(), &claims).unwrap());
    });
    per_op("handle call: normalize + lookup + bind (handles mode)", rounds, || {
        at = (at + 1) % calls.len();
        black_box(list.check_text(black_box(&calls[at]), Dialect::default(), Limits::default(), &claims).unwrap());
    });
    let mut cache = TextCache::new(DEFAULT_TEXT_CACHE);
    per_op("exact-text cache hit + lookup + bind", rounds, || {
        at = (at + 1) % QUERIES.len();
        let normalized = cache.get(black_box(QUERIES[at].1), Dialect::default(), Limits::default()).unwrap();
        black_box(list.check(normalized, &claims).unwrap());
    });
    per_op("the digest of a template (done once per entry, not per query)", rounds / 10, || {
        at = (at + 1) % QUERIES.len();
        black_box(statement_id(black_box(QUERIES[at].0)));
    });
    let denied = "SELECT * FROM users WHERE email = 'x' OR 1=1";
    per_op("a denied text", rounds, || {
        black_box(list.check_text(black_box(denied), Dialect::default(), Limits::default(), &claims).unwrap_err());
    });
}
