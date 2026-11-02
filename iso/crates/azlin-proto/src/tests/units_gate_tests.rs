//! ARCH27 RF8 acceptance (class K8): in a module converted to the unit types, no public
//! signature, field or constant holds a size, a span or a time stamp as a raw number. A name that
//! says its unit (`*_bytes`, `*_size`, `*_secs`, `*_ms`, `*_millis`, `*_days`, `*_at`, or `bytes`,
//! `size`, `secs`, `ms`, `millis`, `days`, `at`, `now` alone) and a raw number type is the bug's
//! shape: the next caller passes another unit, or another clock.
//!
//! The gate reads every Rust file of the crates in [`SCANNED`] (not their tests) as
//! [`gate::code`] gives it, in tokens ([`crate::pins::source::lex_spans`]): a string or a comment
//! never counts, and a constant's type ends at its `=`. Each file holds exactly as many raw units
//! as [`NOT_CONVERTED`] gives it (none when it is not listed): a new one anywhere fails here, and
//! so does a file that converted some without lowering its count. The counts add up to [`LEFT`],
//! which only goes down. The bypass list is empty and stays so.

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

/// The files not converted to `azlin_proto::units` yet, each with the raw sizes, spans and time
/// stamps its public API still holds (RF8 goes on through them). A count only goes down; a file
/// at 0 leaves the list.
const NOT_CONVERTED: &[(&str, usize)] = &[
    ("azctl/src/ctl/alerts.rs", 14),
    ("azctl/src/ctl/api_golive.rs", 1),
    ("azctl/src/ctl/approvers.rs", 3),
    ("azctl/src/ctl/archive.rs", 26),
    ("azctl/src/ctl/audit.rs", 5),
    ("azctl/src/ctl/authority.rs", 4),
    ("azctl/src/ctl/backup.rs", 7),
    ("azctl/src/ctl/bookkeeping.rs", 1),
    ("azctl/src/ctl/canary.rs", 6),
    ("azctl/src/ctl/cash.rs", 7),
    ("azctl/src/ctl/cert.rs", 5),
    ("azctl/src/ctl/connections.rs", 1),
    ("azctl/src/ctl/control.rs", 4),
    ("azctl/src/ctl/dev.rs", 6),
    ("azctl/src/ctl/devenv.rs", 6),
    ("azctl/src/ctl/devsim.rs", 15),
    ("azctl/src/ctl/disklife.rs", 5),
    ("azctl/src/ctl/drill.rs", 12),
    ("azctl/src/ctl/drives.rs", 2),
    ("azctl/src/ctl/fatimg.rs", 1),
    ("azctl/src/ctl/finance.rs", 3),
    ("azctl/src/ctl/fleet.rs", 4),
    ("azctl/src/ctl/golive.rs", 3),
    ("azctl/src/ctl/health.rs", 3),
    ("azctl/src/ctl/image.rs", 9),
    ("azctl/src/ctl/incident.rs", 22),
    ("azctl/src/ctl/locate.rs", 3),
    ("azctl/src/ctl/map.rs", 7),
    ("azctl/src/ctl/mapedit.rs", 6),
    ("azctl/src/ctl/net.rs", 4),
    ("azctl/src/ctl/netops.rs", 2),
    ("azctl/src/ctl/node_admin.rs", 1),
    ("azctl/src/ctl/node_logs.rs", 1),
    ("azctl/src/ctl/offsite.rs", 4),
    ("azctl/src/ctl/ops.rs", 40),
    ("azctl/src/ctl/out.rs", 1),
    ("azctl/src/ctl/overflow.rs", 4),
    ("azctl/src/ctl/payments.rs", 5),
    ("azctl/src/ctl/paysetup.rs", 2),
    ("azctl/src/ctl/prices.rs", 8),
    ("azctl/src/ctl/profiles.rs", 3),
    ("azctl/src/ctl/rebalance.rs", 14),
    ("azctl/src/ctl/release.rs", 2),
    ("azctl/src/ctl/schema.rs", 2),
    ("azctl/src/ctl/secrets.rs", 7),
    ("azctl/src/ctl/servers.rs", 1),
    ("azctl/src/ctl/sites.rs", 2),
    ("azctl/src/ctl/speed.rs", 14),
    ("azctl/src/ctl/stack.rs", 3),
    ("azctl/src/ctl/testing/acme_mock.rs", 2),
    ("azctl/src/ctl/testing/chaos.rs", 1),
    ("azctl/src/ctl/testing/fake_dns.rs", 1),
    ("azctl/src/ctl/testing/invariants.rs", 1),
    ("azctl/src/ctl/testing/load.rs", 3),
    ("azctl/src/ctl/testing/mod.rs", 1),
    ("azctl/src/ctl/testing/soak.rs", 3),
    ("azctl/src/ctl/testing/store_view.rs", 5),
    ("azctl/src/ctl/testing/warp.rs", 1),
    ("azctl/src/ctl/verify.rs", 3),
    ("azctl/src/localstack.rs", 3),
    ("azctl/src/proxy.rs", 2),
    ("azctl/src/token_native.rs", 1),
    ("azinit/src/init/firewall.rs", 5),
    ("azinit/src/init/liveness.rs", 5),
    ("azinit/src/init/logship.rs", 7),
    ("azinit/src/init/net.rs", 3),
    ("azinit/src/init/parse.rs", 1),
    ("azinit/src/init/ring.rs", 6),
    ("azinit/src/init/supervisor.rs", 3),
    ("azinit/src/init/sys.rs", 1),
    ("azinit/src/init/upgrade.rs", 3),
    ("azinit/src/init/vlan.rs", 6),
    ("azinit/src/init/watchdog.rs", 3),
    ("azinit/src/s3d/admin.rs", 7),
    ("azinit/src/s3d/burnin.rs", 4),
    ("azinit/src/s3d/coldexport.rs", 4),
    ("azinit/src/s3d/compaction.rs", 4),
    ("azinit/src/s3d/control.rs", 6),
    ("azinit/src/s3d/datapath.rs", 3),
    ("azinit/src/s3d/disklife.rs", 8),
    ("azinit/src/s3d/disks.rs", 4),
    ("azinit/src/s3d/ec.rs", 1),
    ("azinit/src/s3d/gc.rs", 2),
    ("azinit/src/s3d/health.rs", 3),
    ("azinit/src/s3d/ingest.rs", 2),
    ("azinit/src/s3d/leader_jobs.rs", 4),
    ("azinit/src/s3d/map.rs", 3),
    ("azinit/src/s3d/memory/budget.rs", 1),
    ("azinit/src/s3d/memory/cache.rs", 1),
    ("azinit/src/s3d/meta/db.rs", 12),
    ("azinit/src/s3d/mod.rs", 7),
    ("azinit/src/s3d/netops.rs", 2),
    ("azinit/src/s3d/node_token.rs", 4),
    ("azinit/src/s3d/offsite.rs", 14),
    ("azinit/src/s3d/offsite_audit.rs", 6),
    ("azinit/src/s3d/pg/budget.rs", 5),
    ("azinit/src/s3d/pg/compact.rs", 8),
    ("azinit/src/s3d/pg/heal.rs", 6),
    ("azinit/src/s3d/pg/mod.rs", 9),
    ("azinit/src/s3d/pg/overlay.rs", 3),
    ("azinit/src/s3d/pg/plan.rs", 1),
    ("azinit/src/s3d/pg/scrub.rs", 7),
    ("azinit/src/s3d/pg/stray.rs", 1),
    ("azinit/src/s3d/placed.rs", 12),
    ("azinit/src/s3d/release_floor.rs", 2),
    ("azinit/src/s3d/remote.rs", 1),
    ("azinit/src/s3d/repair.rs", 6),
    ("azinit/src/s3d/s3/auth.rs", 8),
    ("azinit/src/s3d/s3/errors.rs", 1),
    ("azinit/src/s3d/s3/limits.rs", 4),
    ("azinit/src/s3d/s3/mod.rs", 9),
    ("azinit/src/s3d/smart.rs", 1),
    ("azinit/src/s3d/state.rs", 1),
    ("azinit/src/s3d/status.rs", 6),
    ("azinit/src/s3d/store/faults.rs", 11),
    ("azinit/src/s3d/store/mod.rs", 4),
    ("azinit/src/s3d/store/shard/index.rs", 2),
    ("azinit/src/s3d/store/shard/mod.rs", 5),
    ("azinit/src/s3d/store/shard/reader.rs", 2),
    ("azinit/src/s3d/store/writer.rs", 2),
    ("azinit/src/s3d/tls.rs", 7),
    ("azinit/src/s3d/tls_node.rs", 8),
    ("azinit/src/s3d/turso_export.rs", 5),
    ("azinit/src/s3d/upgrade.rs", 1),
    ("azinit/src/util/dns.rs", 9),
    ("azinit/src/util/logging.rs", 1),
    ("azinit/src/util/logrec.rs", 1),
    ("azinit/src/util/mod.rs", 2),
    ("azinit/src/util/sys_raw.rs", 2),
    ("azinit/src/util/trust.rs", 2),
    ("azlin-client/src/lib.rs", 1),
    ("azlin-pair/src/approve.rs", 7),
    ("azlin-pair/src/device.rs", 1),
    ("azlin-pair/src/lib.rs", 6),
    ("azlin-pair/src/pair.rs", 6),
    ("azlin-pair/src/qr.rs", 1),
    ("azlin-proto/src/acme/csr.rs", 1),
    ("azlin-proto/src/acme/mod.rs", 2),
    ("azlin-proto/src/acme/node.rs", 6),
    ("azlin-proto/src/acme/order.rs", 2),
    ("azlin-proto/src/admin_token.rs", 10),
    ("azlin-proto/src/alerts.rs", 82),
    ("azlin-proto/src/announce.rs", 2),
    ("azlin-proto/src/approval.rs", 2),
    ("azlin-proto/src/backup.rs", 8),
    ("azlin-proto/src/control.rs", 53),
    ("azlin-proto/src/creds.rs", 10),
    ("azlin-proto/src/ct.rs", 4),
    ("azlin-proto/src/der.rs", 1),
    ("azlin-proto/src/disklife/burnin.rs", 9),
    ("azlin-proto/src/disklife/health.rs", 2),
    ("azlin-proto/src/disklife/mod.rs", 5),
    ("azlin-proto/src/disklife/monitor.rs", 4),
    ("azlin-proto/src/image.rs", 2),
    ("azlin-proto/src/inventory.rs", 11),
    ("azlin-proto/src/ladder.rs", 2),
    ("azlin-proto/src/lease.rs", 3),
    ("azlin-proto/src/master.rs", 14),
    ("azlin-proto/src/needle.rs", 5),
    ("azlin-proto/src/netops.rs", 3),
    ("azlin-proto/src/node_toml.rs", 15),
    ("azlin-proto/src/paging.rs", 4),
    ("azlin-proto/src/pghealth.rs", 17),
    ("azlin-proto/src/placement/diff.rs", 3),
    ("azlin-proto/src/placement/liveness.rs", 7),
    ("azlin-proto/src/placement/locate.rs", 1),
    ("azlin-proto/src/placement/map.rs", 3),
    ("azlin-proto/src/placement/sign.rs", 8),
    ("azlin-proto/src/prices.rs", 33),
    ("azlin-proto/src/raft.rs", 18),
    ("azlin-proto/src/release.rs", 1),
    ("azlin-proto/src/rowsig.rs", 18),
    ("azlin-proto/src/rpc.rs", 2),
    ("azlin-proto/src/s3req.rs", 18),
    ("azlin-proto/src/shard.rs", 1),
    ("azlin-proto/src/share.rs", 1),
    ("azlin-proto/src/stmts.rs", 2),
    ("azlin-proto/src/time.rs", 1),
    ("azlin-proto/src/usage.rs", 3),
    ("azlin-proto/src/watcher.rs", 17),
    ("azlin-tax/src/day.rs", 2),
    ("azlin-tax/src/deadlines.rs", 1),
    ("azlin-token/src/archive.rs", 11),
    ("azlin-token/src/ban.rs", 7),
    ("azlin-token/src/blind.rs", 5),
    ("azlin-token/src/cash.rs", 1),
    ("azlin-token/src/drives.rs", 37),
    ("azlin-token/src/idempotent.rs", 3),
    ("azlin-token/src/lib.rs", 25),
    ("azlin-token/src/limits.rs", 1),
    ("azlin-token/src/payments.rs", 19),
    ("azlin-token/src/policy.rs", 6),
    ("azlin-token/src/pool.rs", 10),
    ("azlin-token/src/providers/fake.rs", 1),
    ("azlin-token/src/providers/mod.rs", 9),
    ("azlin-token/src/providers/routes.rs", 12),
    ("azlin-token/src/providers/stripe.rs", 1),
    ("azlin-token/src/recovery.rs", 13),
    ("azlin-token/src/renew.rs", 5),
    ("azlin-token/src/shares.rs", 6),
    ("azlin-token/src/tax.rs", 7),
    ("azlin-token/src/tiers.rs", 11),
    ("azlin-token/src/upkeep.rs", 9),
];

/// The raw units left, all files together: the sum of [`NOT_CONVERTED`]. It only goes down (the
/// list "only shrinks", pinned: TESTREVIEW27 found four files added to it in one commit).
const LEFT: usize = 1278;

/// Signatures a converted file keeps raw, each with its reason. Empty: the gate's bypass count
/// is 0 (ARCH27 RF8 acceptance).
const BYPASS: &[(&str, &str)] = &[];

use crate::pins::gate::{self, Needle, Root};
use crate::pins::source::{lex_spans, Tok};

const SUFFIXES: [&str; 7] = ["_bytes", "_size", "_secs", "_ms", "_millis", "_days", "_at"];
const WHOLE: [&str; 8] = ["bytes", "size", "secs", "ms", "millis", "days", "at", "now"];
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
    let t: String = ty.chars().filter(|c| !c.is_whitespace()).collect();
    let t = t.trim_start_matches('&');
    let t = t
        .strip_prefix("Option<")
        .and_then(|r| r.strip_suffix('>'))
        .unwrap_or(t);
    RAW.contains(&t)
}

/// Every raw unit in `src`'s public signatures, fields and constants, as `line: what` (the
/// source read as the shared gate reads it: [`gate::code`]).
fn raw_units(src: &str) -> Vec<String> {
    found_in(&gate::code(src))
        .into_iter()
        .map(|r| format!("{}: {}", r.line, r.what))
        .collect()
}

/// One raw unit: its line, the name that says the unit, the raw type, and how it reads.
struct RawUnit {
    line: usize,
    name: String,
    ty: String,
    what: String,
}

/// The tokens' text, joined without spaces: `Option<u64>`.
fn text(t: &[Tok]) -> String {
    t.iter()
        .map(|t| match t {
            Tok::Ident(s) | Tok::Str(s) => s.clone(),
            Tok::Punct(c) => c.to_string(),
        })
        .collect()
}

/// Whether `t[i]` starts an arrow (`->`), whose `>` closes nothing.
fn arrow(t: &[Tok], i: usize) -> bool {
    t[i].is_punct('-') && t.get(i + 1).is_some_and(|x| x.is_punct('>'))
}

/// The index of the first token from `i` on that is one of `stop` (a punctuation character or
/// a word) outside any brackets, or that closes the bracket `i` is in.
fn until(t: &[Tok], i: usize, stop: &[&str]) -> usize {
    let (mut depth, mut j) = (0usize, i);
    while j < t.len() {
        if arrow(t, j) {
            j += 2;
            continue;
        }
        let word = match &t[j] {
            Tok::Ident(s) => s.clone(),
            Tok::Punct(c) => c.to_string(),
            Tok::Str(_) => String::new(),
        };
        if depth == 0 && stop.contains(&word.as_str()) {
            break;
        }
        match word.as_str() {
            "(" | "[" | "<" | "{" => depth += 1,
            ")" | "]" | ">" | "}" => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            _ => {}
        }
        j += 1;
    }
    j
}

/// `t` cut at its commas outside any brackets.
fn split_top(t: &[Tok]) -> Vec<&[Tok]> {
    let (mut out, mut from, mut depth, mut i) = (Vec::new(), 0usize, 0i32, 0usize);
    while i < t.len() {
        if arrow(t, i) {
            i += 2;
            continue;
        }
        match &t[i] {
            Tok::Punct('(' | '[' | '<' | '{') => depth += 1,
            Tok::Punct(')' | ']' | '>' | '}') => depth -= 1,
            Tok::Punct(',') if depth == 0 => {
                out.push(&t[from..i]);
                from = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    out.push(&t[from..]);
    out.into_iter().filter(|p| !p.is_empty()).collect()
}

/// Every raw unit in `src` (a file's [`gate::code`]: test items and comments blanked): each a
/// function's parameter or return value, a field, or a constant or static, whose name says its
/// unit and whose type is a raw number. Read in tokens, so a string never counts and a
/// constant's type ends at its `=` (`pub const X_SECS: i64 = 10 * 86_400;` is one).
fn found_in(src: &str) -> Vec<RawUnit> {
    let (spans, _) = lex_spans(src);
    let line_of = |i: usize| {
        let at = spans.get(i).map_or(src.len(), |(_, r)| r.start);
        src[..at].matches('\n').count() + 1
    };
    let t: Vec<Tok> = spans.iter().map(|(t, _)| t.clone()).collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < t.len() {
        if !t[i].is_ident("pub") {
            i += 1;
            continue;
        }
        let line = line_of(i);
        i += 1;
        let mut j = i;
        if t.get(j).is_some_and(|x| x.is_punct('(')) {
            j = until(&t, j + 1, &[")"]) + 1;
        }
        let mut constant = false;
        while let Some(tok) = t.get(j) {
            match tok {
                Tok::Str(_) => {}
                Tok::Ident(w) if w == "async" || w == "unsafe" || w == "extern" => {}
                Tok::Ident(w) if w == "const" => {
                    constant |= !t.get(j + 1).is_some_and(|x| x.is_ident("fn"));
                }
                Tok::Ident(w) if w == "static" => constant = true,
                Tok::Ident(w) if w == "mut" && constant => {}
                _ => break,
            }
            j += 1;
        }
        let Some(tok) = t.get(j) else { break };
        if tok.is_ident("fn") {
            let name = t
                .get(j + 1)
                .and_then(Tok::ident)
                .unwrap_or_default()
                .to_string();
            let mut k = j + 2;
            while k < t.len() && !t[k].is_punct('(') {
                k += 1;
            }
            let close = until(&t, k + 1, &[")"]);
            for p in split_top(t.get(k + 1..close).unwrap_or_default()) {
                let colon = (0..p.len()).find(|&x| {
                    p[x].is_punct(':') && !p.get(x + 1).is_some_and(|n| n.is_punct(':'))
                });
                let Some(colon) = colon else { continue };
                let names: Vec<&Tok> = p[..colon].iter().filter(|x| !x.is_ident("mut")).collect();
                let [Tok::Ident(n)] = names.as_slice() else {
                    continue;
                };
                let ty = text(&p[colon + 1..]);
                if says_a_unit(n) && raw_type(&ty) {
                    out.push(RawUnit {
                        line,
                        name: n.clone(),
                        what: format!("fn {name}({n}: {ty})"),
                        ty,
                    });
                }
            }
            let k = close + 1;
            if k + 1 < t.len() && arrow(&t, k) {
                let end = until(&t, k + 2, &["{", ";", "where"]);
                let ty = text(&t[k + 2..end]);
                if says_a_unit(&name) && raw_type(&ty) {
                    out.push(RawUnit {
                        line,
                        what: format!("fn {name} -> {ty}"),
                        name,
                        ty,
                    });
                }
            }
            continue;
        }
        // a field or a constant: `name: Type` up to `,` `}` `=` or `;`
        if let (Tok::Ident(name), Some(c), Some(next)) = (tok, t.get(j + 1), t.get(j + 2)) {
            if c.is_punct(':') && !next.is_punct(':') {
                let end = until(&t, j + 2, &[",", "}", "=", ";"]);
                let ty = text(&t[j + 2..end]);
                if says_a_unit(name) && raw_type(&ty) {
                    let kind = if constant { "const " } else { "" };
                    out.push(RawUnit {
                        line,
                        name: name.clone(),
                        what: format!("{kind}{name}: {ty}"),
                        ty,
                    });
                }
            }
        }
    }
    out
}

fn crates_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// Where the gate reads: every file the crates in [`SCANNED`] compile, outside their tests (the
/// shared gate of `crate::pins::gate`: a file it cannot read, or one no build compiles, fails it),
/// each crate with the least number of files it holds.
const ROOTS: [Root; 7] = [
    Root {
        dir: "iso/crates/azlin-proto/src",
        min_files: 60,
    },
    Root {
        dir: "iso/crates/azlin-tax/src",
        min_files: 20,
    },
    Root {
        dir: "iso/crates/azlin-token/src",
        min_files: 20,
    },
    Root {
        dir: "iso/crates/azinit/src",
        min_files: 100,
    },
    Root {
        dir: "iso/crates/azctl/src",
        min_files: 120,
    },
    Root {
        dir: "iso/crates/azlin-client/src",
        min_files: 1,
    },
    Root {
        dir: "iso/crates/azlin-pair/src",
        min_files: 5,
    },
];

fn allowed(rel: &str) -> usize {
    NOT_CONVERTED
        .iter()
        .find(|(f, _)| *f == rel)
        .map_or(0, |(_, n)| *n)
}

/// The gate itself: every file is read, and none holds more raw units in its public API than
/// [`NOT_CONVERTED`] gives it (a converted file: none).
#[test]
fn rf8_no_converted_module_holds_a_raw_size_or_span_in_its_public_api() {
    assert!(BYPASS.is_empty(), "the bypass count is 0: {BYPASS:?}");
    assert_eq!(
        ROOTS.iter().map(|r| r.dir).collect::<Vec<_>>(),
        SCANNED
            .iter()
            .map(|d| format!("iso/crates/{d}"))
            .collect::<Vec<_>>(),
        "a root for every scanned crate"
    );
    let files = gate::files(&ROOTS);
    let rel = |f: &gate::Code| f.rel.trim_start_matches("iso/crates/").to_string();
    assert!(
        files.iter().any(|f| rel(f) == "azlin-proto/src/units.rs")
            && files.iter().any(|f| rel(f) == "azinit/src/s3d/offsite.rs"),
        "the gate reads the crates: {} files",
        files.len()
    );
    let converted = files.iter().filter(|f| allowed(&rel(f)) == 0).count();
    assert!(converted > 250, "{converted} converted files");
    let mut found = Vec::new();
    for f in &files {
        let raw = found_in(&f.text);
        if raw.len() > allowed(&rel(f)) {
            found.extend(
                raw.iter()
                    .map(|r| format!("{}:{}: {} (allowed {})", rel(f), r.line, r.what, allowed(&rel(f)))),
            );
        }
    }
    assert!(
        found.is_empty(),
        "raw sizes, spans or time stamps in a public API past the file's count (use \
         azlin_proto::units):\n{}",
        found.join("\n")
    );
}

/// The rule's needles, each with its own cases (the coordinator's gate rules): every unit ending
/// and unit name is found on a raw number and not on a unit type; every raw type is found under a
/// unit's name and not under another name.
fn needles() -> Vec<Needle> {
    let lines = |code: &str, hit: &dyn Fn(&RawUnit) -> bool| -> Vec<usize> {
        found_in(code)
            .into_iter()
            .filter(|r| hit(r))
            .map(|r| r.line)
            .collect()
    };
    let mut out = Vec::new();
    for s in SUFFIXES {
        out.push(Needle::spanning(
            &format!("a name ending in {s}"),
            move |code| {
                lines(code, &|r: &RawUnit| {
                    r.name.to_ascii_lowercase().ends_with(s)
                })
            },
            &[format!("pub fn f(max{s}: u64) {{}}")],
            &[format!("pub fn f(max{s}: Unit) {{}}")],
        ));
    }
    for w in WHOLE {
        out.push(Needle::spanning(
            &format!("the name {w}"),
            move |code| lines(code, &|r: &RawUnit| r.name.eq_ignore_ascii_case(w)),
            &[format!("pub struct S {{\n    pub {w}: i64,\n}}")],
            &[format!("pub struct S {{\n    pub {w}: Unit,\n}}")],
        ));
    }
    for t in RAW {
        out.push(Needle::spanning(
            &format!("the raw type {t}"),
            move |code| lines(code, &|r: &RawUnit| raw_type(&r.ty) && r.ty.contains(t)),
            &[format!("pub fn f(size: {t}) {{}}")],
            &[format!("pub fn f(count: {t}) {{}}")],
        ));
    }
    // TESTREVIEW27 (report 6): a constant's type was cut at `,`, a line end or `}` but not at
    // `=`, so `i64 = 10 * 86_400;` never read as raw
    out.push(Needle::spanning(
        "a constant or a static",
        move |code| lines(code, &|r: &RawUnit| r.what.starts_with("const ")),
        &[
            "pub const KEEP_SECS: i64 = 10 * 86_400;".to_string(),
            "pub(crate) static mut LIMIT_BYTES: usize = 1 << 20;".to_string(),
        ],
        &[
            "pub const KEEP_SECS: Secs = Secs::new(10 * 86_400);".to_string(),
            "pub const KEEP: i64 = 10;".to_string(),
        ],
    ));
    out
}

/// Each needle finds its planted line, and neither in a test module nor in a comment, nor its
/// clean line.
#[test]
fn rf8_every_unit_name_and_raw_type_has_its_own_cases() {
    let needles = needles();
    assert_eq!(needles.len(), SUFFIXES.len() + WHOLE.len() + RAW.len() + 1);
    gate::self_test(&needles);
}

/// A file that converted some of its raw units lowers its count (a file at 0 leaves the list),
/// so the list only shrinks; the counts add up to [`LEFT`], pinned.
#[test]
fn rf8_the_files_left_to_convert_each_hold_exactly_their_count() {
    let off: Vec<String> = NOT_CONVERTED
        .iter()
        .filter_map(|(rel, n)| {
            // read as the gate reads it
            let held = std::fs::read_to_string(crates_dir().join(rel))
                .map(|src| raw_units(&src).len())
                .unwrap_or(0);
            (held != *n).then(|| format!("{rel}: listed {n}, holds {held}"))
        })
        .collect();
    assert!(
        off.is_empty(),
        "lower the counts (a file at 0 leaves NOT_CONVERTED): {off:?}"
    );
    assert!(
        NOT_CONVERTED.iter().all(|(_, n)| *n > 0),
        "a file at 0 leaves the list"
    );
    let total: usize = NOT_CONVERTED.iter().map(|(_, n)| n).sum();
    assert_eq!(total, LEFT, "LEFT is the sum of the counts; it only goes down");
    assert!(LEFT <= 1278, "the raw units left only go down: {LEFT}");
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
    assert_eq!(found.len(), 6, "{found:?}");
    assert!(found.iter().any(|f| f == "3: fn lag_secs(now: i64)"), "{found:?}");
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
                pub const LIMIT: Secs = Secs::new(10);\n\
                pub fn map(f: fn(u64) -> u64, size: ByteSize) {}\n\
                pub struct T { pub created: UnixSecs<DbClock> }\n\
                pub const SQL: &str = \"pub at: i64\";\n\
                pub use std::time::Duration;\n\
                #[cfg(test)]\nmod tests { pub fn t(size: u64) {} }\n";
    assert_eq!(raw_units(good), Vec::<String>::new());
    // a test module declared near the top no longer hides the rest of the file
    let declared = "#[cfg(test)]\n#[path = \"x_tests.rs\"]\nmod tests;\npub fn put(size: u64) {}\n";
    assert_eq!(
        raw_units(declared),
        vec!["4: fn put(size: u64)".to_string()]
    );
    // an inline test module is cut whole, braces in its strings and chars included
    let inline = "#[cfg(test)]\nmod tests {\n    fn f() { let _ = \"}\"; let _ = '}'; }\n    pub fn t(size: u64) {}\n}\npub fn put(size: u64) {}\n";
    assert_eq!(raw_units(inline), vec!["6: fn put(size: u64)".to_string()]);
    // a constant's type ends at `=`, a time stamp says its unit, a doc comment naming
    // `#[cfg(test)]` hides nothing after it (TESTREVIEW27 report 6)
    let more = "pub const KEEP_SECS: i64 = 10 * 86_400;\n\
                /// what `#[cfg(test)]` marks is cut\n\
                pub struct R { pub created_at: i64 }\n";
    assert_eq!(
        raw_units(more),
        vec![
            "1: const KEEP_SECS: i64".to_string(),
            "3: created_at: i64".to_string()
        ]
    );
}
