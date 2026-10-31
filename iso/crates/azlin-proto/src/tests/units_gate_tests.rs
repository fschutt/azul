//! ARCH27 RF8 acceptance (class K8): in a module converted to the unit types, no public
//! signature or field holds a size or a span as a raw number. A name that says its unit
//! (`*_bytes`, `*_size`, `*_secs`, `*_ms`, `*_millis`, `*_days`, or the unit alone) and a raw
//! integer type is the bug's shape: the next caller passes another unit, or another clock.
//!
//! The gate reads every Rust file of the crates in [`SCANNED`] (not their tests). A file is
//! converted unless [`NOT_CONVERTED`] names it, and a converted file holds no raw unit in its
//! public API: a new one anywhere fails here. [`NOT_CONVERTED`] is the RF8 work left; it only
//! shrinks (a file that holds no raw unit any more must leave it, or the gate fails), and no
//! file joins it. The bypass list for converted files is empty and stays so.

/// The crates' source trees the gate reads, by path from `iso/crates/`.
const SCANNED: &[&str] = &[
    "azlin-proto/src",
    "azlin-tax/src",
    "azlin-token/src",
    "azinit/src",
    "azctl/src",
    "azlin-client/src",
    "azlin-pair/src",
];

/// The files not converted to `azlin_proto::units` yet: each still holds a raw size or span in
/// its public API (RF8 goes on through them).
const NOT_CONVERTED: &[&str] = &[
    "azctl/src/ctl/api_golive.rs",
    "azctl/src/ctl/archive.rs",
    "azctl/src/ctl/audit.rs",
    "azctl/src/ctl/backup.rs",
    "azctl/src/ctl/bookkeeping.rs",
    "azctl/src/ctl/canary.rs",
    "azctl/src/ctl/config.rs",
    "azctl/src/ctl/control.rs",
    "azctl/src/ctl/dev.rs",
    "azctl/src/ctl/devenv.rs",
    "azctl/src/ctl/devsim.rs",
    "azctl/src/ctl/disklife.rs",
    "azctl/src/ctl/drill.rs",
    "azctl/src/ctl/fleet.rs",
    "azctl/src/ctl/golive.rs",
    "azctl/src/ctl/health.rs",
    "azctl/src/ctl/image.rs",
    "azctl/src/ctl/incident.rs",
    "azctl/src/ctl/locate.rs",
    "azctl/src/ctl/map.rs",
    "azctl/src/ctl/mapedit.rs",
    "azctl/src/ctl/net.rs",
    "azctl/src/ctl/node_logs.rs",
    "azctl/src/ctl/ops.rs",
    "azctl/src/ctl/overflow.rs",
    "azctl/src/ctl/payments.rs",
    "azctl/src/ctl/prices.rs",
    "azctl/src/ctl/rebalance.rs",
    "azctl/src/ctl/sites.rs",
    "azctl/src/ctl/speed.rs",
    "azctl/src/ctl/testing/acme_mock.rs",
    "azctl/src/ctl/testing/chaos.rs",
    "azctl/src/ctl/testing/invariants.rs",
    "azctl/src/ctl/testing/load.rs",
    "azctl/src/ctl/testing/mod.rs",
    "azctl/src/ctl/testing/soak.rs",
    "azctl/src/ctl/testing/store_view.rs",
    "azctl/src/ctl/verify.rs",
    "azctl/src/localstack.rs",
    "azctl/src/proxy.rs",
    "azctl/src/token_native.rs",
    "azinit/src/init/net.rs",
    "azinit/src/init/parse.rs",
    "azinit/src/init/sys.rs",
    "azinit/src/s3d/burnin.rs",
    "azinit/src/s3d/coldexport.rs",
    "azinit/src/s3d/compaction.rs",
    "azinit/src/s3d/control.rs",
    "azinit/src/s3d/datapath.rs",
    "azinit/src/s3d/disklife.rs",
    "azinit/src/s3d/disks.rs",
    "azinit/src/s3d/ec.rs",
    "azinit/src/s3d/ingest.rs",
    "azinit/src/s3d/memory/budget.rs",
    "azinit/src/s3d/memory/cache.rs",
    "azinit/src/s3d/meta/db.rs",
    "azinit/src/s3d/mod.rs",
    "azinit/src/s3d/offsite_audit.rs",
    "azinit/src/s3d/pg/budget.rs",
    "azinit/src/s3d/pg/heal.rs",
    "azinit/src/s3d/pg/stray.rs",
    "azinit/src/s3d/placed.rs",
    "azinit/src/s3d/s3/errors.rs",
    "azinit/src/s3d/s3/limits.rs",
    "azinit/src/s3d/status.rs",
    "azinit/src/s3d/store/faults.rs",
    "azinit/src/s3d/store/mod.rs",
    "azinit/src/s3d/store/shard/index.rs",
    "azinit/src/s3d/store/shard/mod.rs",
    "azinit/src/s3d/store/shard/reader.rs",
    "azinit/src/s3d/store/writer.rs",
    "azinit/src/s3d/turso_export.rs",
    "azinit/src/util/dns.rs",
    "azinit/src/util/logrec.rs",
    "azinit/src/util/mod.rs",
    "azinit/src/util/sys_raw.rs",
    "azlin-client/src/lib.rs",
    "azlin-pair/src/lib.rs",
    "azlin-proto/src/alerts.rs",
    "azlin-proto/src/backup.rs",
    "azlin-proto/src/control.rs",
    "azlin-proto/src/disklife/burnin.rs",
    "azlin-proto/src/disklife/mod.rs",
    "azlin-proto/src/disklife/monitor.rs",
    "azlin-proto/src/image.rs",
    "azlin-proto/src/inventory.rs",
    "azlin-proto/src/ladder.rs",
    "azlin-proto/src/needle.rs",
    "azlin-proto/src/node_toml.rs",
    "azlin-proto/src/paging.rs",
    "azlin-proto/src/pghealth.rs",
    "azlin-proto/src/placement/diff.rs",
    "azlin-proto/src/prices.rs",
    "azlin-proto/src/raft.rs",
    "azlin-proto/src/s3req.rs",
    "azlin-proto/src/share.rs",
    "azlin-proto/src/time.rs",
    "azlin-proto/src/watcher.rs",
    "azlin-tax/src/day.rs",
    "azlin-token/src/archive.rs",
    "azlin-token/src/drives.rs",
    "azlin-token/src/payments.rs",
    "azlin-token/src/upkeep.rs",
];

/// Signatures a converted file keeps raw, each with its reason. Empty: the gate's bypass count
/// is 0 (ARCH27 RF8 acceptance).
const BYPASS: &[(&str, &str)] = &[];

const SUFFIXES: [&str; 6] = ["_bytes", "_size", "_secs", "_ms", "_millis", "_days"];
const WHOLE: [&str; 6] = ["bytes", "size", "secs", "ms", "millis", "days"];
const RAW: [&str; 14] = [
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize", "f32",
    "f64",
];

fn says_a_unit(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    WHOLE.contains(&n.as_str()) || SUFFIXES.iter().any(|s| n.ends_with(s))
}

/// Whether a type as written is a raw number: `u64`, `&u64`, `Option<i64>`.
fn raw_type(ty: &str) -> bool {
    let t = ty.trim().trim_start_matches('&').trim();
    let t = t
        .strip_prefix("Option<")
        .and_then(|r| r.strip_suffix('>'))
        .unwrap_or(t)
        .trim();
    RAW.contains(&t)
}

/// The source without its test modules: what `#[cfg(test)]` starts is cut to the file's end
/// (test modules sit at the bottom, or in files of their own).
fn without_tests(src: &str) -> &str {
    src.find("#[cfg(test)]").map_or(src, |i| &src[..i])
}

/// The text up to the bracket that closes the one just before `s` (`open`/`close`); all of `s`
/// when none does.
fn until_close(s: &str, open: char, close: char) -> &str {
    let mut depth = 1usize;
    for (i, c) in s.char_indices() {
        if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                return &s[..i];
            }
        }
    }
    s
}

/// Splits a parameter list at its top-level commas.
fn top_level(list: &str) -> Vec<&str> {
    let (mut out, mut depth, mut start) = (Vec::new(), 0i32, 0usize);
    for (i, c) in list.char_indices() {
        match c {
            '(' | '<' | '[' => depth += 1,
            ')' | '>' | ']' => depth -= 1,
            ',' if depth == 0 => {
                out.push(&list[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&list[start..]);
    out
}

/// Every raw unit in `src`'s public signatures and fields, as `line: what`.
fn raw_units(src: &str) -> Vec<String> {
    let src = without_tests(src);
    let line_of = |at: usize| src[..at].matches('\n').count() + 1;
    let mut out = Vec::new();
    let mut at = 0usize;
    while let Some(i) = src[at..].find("pub") {
        let start = at + i;
        at = start + 3;
        // `pub` as a word
        if start > 0
            && src[..start]
                .chars()
                .last()
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
        {
            continue;
        }
        let mut rest = &src[start + 3..];
        if rest.starts_with('(') {
            rest = rest.split_once(')').map_or("", |(_, r)| r);
        }
        let rest = rest.trim_start();
        let mut words = rest;
        for kw in ["const ", "async ", "unsafe ", "extern \"C\" "] {
            words = words.strip_prefix(kw).unwrap_or(words).trim_start();
        }
        if let Some(sig) = words.strip_prefix("fn ") {
            let name: String = sig
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            let Some(open) = sig.find('(') else { continue };
            let params = until_close(&sig[open + 1..], '(', ')');
            for p in top_level(params) {
                if let Some((n, ty)) = p.split_once(':') {
                    let n = n.trim().trim_start_matches("mut ").trim();
                    if says_a_unit(n) && raw_type(ty) {
                        out.push(format!("{}: fn {name}({})", line_of(start), p.trim()));
                    }
                }
            }
            let after = sig.get(open + 1 + params.len() + 1..).unwrap_or("");
            let ret = after.trim_start().strip_prefix("->").map(|r| {
                let r = r.split(['{', ';']).next().unwrap_or("");
                r.split(" where").next().unwrap_or("")
            });
            if let Some(ret) = ret {
                if says_a_unit(&name) && raw_type(ret) {
                    out.push(format!("{}: fn {name} -> {}", line_of(start), ret.trim()));
                }
            }
            continue;
        }
        // a field: `pub name: Type,`
        let name: String = words
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        let Some(ty) = words[name.len()..].trim_start().strip_prefix(':') else {
            continue;
        };
        if ty.starts_with(':') {
            continue; // a path (`pub use a::b`)
        }
        let ty = ty.split([',', '\n', '}']).next().unwrap_or("");
        if says_a_unit(&name) && raw_type(ty) {
            out.push(format!("{}: {name}: {}", line_of(start), ty.trim()));
        }
    }
    out
}

fn crates_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn read(rel: &str) -> String {
    let path = crates_dir().join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Whether `rel` is a test file: the gate reads what ships.
fn test_file(rel: &str) -> bool {
    rel.contains("/tests/")
        || rel.contains("/review27/")
        || rel.ends_with("_tests.rs")
        || rel.ends_with("/tests.rs")
}

/// Every Rust file under `dir` (by path from `iso/crates/`) but test files, in order.
fn rust_files(dir: &str, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(crates_dir().join(dir)) else {
        return;
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    names.sort();
    for name in names {
        let rel = format!("{dir}/{name}");
        if crates_dir().join(&rel).is_dir() {
            rust_files(&rel, out);
        } else if name.ends_with(".rs") && !test_file(&rel) {
            out.push(rel);
        }
    }
}

/// The gate itself: every converted file is read, and none holds a raw unit in a public
/// signature or field.
#[test]
fn rf8_no_converted_module_holds_a_raw_size_or_span_in_its_public_api() {
    assert!(BYPASS.is_empty(), "the bypass count is 0: {BYPASS:?}");
    let mut files = Vec::new();
    for dir in SCANNED {
        rust_files(dir, &mut files);
    }
    assert!(
        files.iter().any(|f| f == "azlin-proto/src/units.rs")
            && files.iter().any(|f| f == "azinit/src/s3d/offsite.rs"),
        "the gate reads the crates: {} files",
        files.len()
    );
    let converted: Vec<&String> = files
        .iter()
        .filter(|f| !NOT_CONVERTED.contains(&f.as_str()))
        .collect();
    assert!(converted.len() > 250, "{} converted files", converted.len());
    let mut found = Vec::new();
    for rel in converted {
        let src = read(rel);
        found.extend(raw_units(&src).into_iter().map(|f| format!("{rel}:{f}")));
    }
    assert!(
        found.is_empty(),
        "raw sizes or spans in the public API of a converted file (use azlin_proto::units):\n{}",
        found.join("\n")
    );
}

/// The files left to convert each still hold a raw unit: one that holds none any more
/// (converted, or gone) leaves the list, so the list only shrinks.
#[test]
fn rf8_the_files_left_to_convert_each_still_hold_a_raw_unit() {
    let stale: Vec<&&str> = NOT_CONVERTED
        .iter()
        .filter(
            |rel| match std::fs::read_to_string(crates_dir().join(rel)) {
                Ok(src) => raw_units(&src).is_empty(),
                Err(_) => true,
            },
        )
        .collect();
    assert!(
        stale.is_empty(),
        "converted (or gone): take them off NOT_CONVERTED: {stale:?}"
    );
}

/// The gate finds what it is there to find: each shape of the bug in a made-up module, and
/// nothing in its typed twin or in a test module.
#[test]
fn rf8_the_gate_finds_a_raw_size_a_raw_span_and_a_raw_field() {
    let bad = "pub fn get(path: &str, max_bytes: usize) -> u8 {}\n\
               pub async fn put(size: u64) {}\n\
               pub(crate) fn lag_secs(now: i64) -> i64 { 0 }\n\
               pub struct S {\n    pub timeout_ms: Option<u64>,\n    pub retention_days: i64,\n}\n";
    let found = raw_units(bad);
    assert_eq!(found.len(), 5, "{found:?}");
    assert!(found[0].starts_with("1: fn get(max_bytes"), "{found:?}");
    assert!(
        found.iter().any(|f| f.contains("fn lag_secs -> i64")),
        "{found:?}"
    );
    assert!(
        found.iter().any(|f| f.contains("timeout_ms: Option<u64>")),
        "{found:?}"
    );
    let good = "pub fn get(path: &str, max: ByteSize) -> u8 {}\n\
                pub async fn put(size: ByteSize) {}\n\
                pub fn lag(now: UnixSecs) -> Secs { Secs::ZERO }\n\
                pub fn count(n: u64) -> u64 { n }\n\
                pub use std::time::Duration;\n\
                #[cfg(test)]\nmod tests { pub fn t(size: u64) {} }\n";
    assert_eq!(raw_units(good), Vec::<String>::new());
}
