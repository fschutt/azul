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

/// The crates' source trees the gate reads, by path from `iso/crates/`. azlin-pair is not among them: the app
/// on the phone links it, so it depends on no crate of ours and has no unit types; all its times are seconds. Neither is
/// `libs/cluster-map`, the signed map, for the same reason: the apps read the map with it.
const SCANNED: &[&str] = &[
    "azlin-proto/src",
    "azlin-tax/src",
    "azlin-token/src",
    "azinit/src",
    "azctl/src",
];

/// The files not converted to `azlin_proto::units` yet, each with the raw sizes, spans and time
/// stamps its public API still holds (RF8 goes on through them). A count only goes down; a file
/// at 0 leaves the list.
const NOT_CONVERTED: &[(&str, usize)] = &[
    ("azctl/src/ctl/alerts.rs", 11),
    ("azctl/src/ctl/api_golive.rs", 1),
    ("azctl/src/ctl/archive.rs", 23),
    ("azctl/src/ctl/audit.rs", 5),
    ("azctl/src/ctl/authority.rs", 4),
    ("azctl/src/ctl/backup.rs", 7),
    ("azctl/src/ctl/cash.rs", 7),
    ("azctl/src/ctl/cert.rs", 5),
    ("azctl/src/ctl/control.rs", 2),
    ("azctl/src/ctl/dev.rs", 5),
    ("azctl/src/ctl/devenv.rs", 5),
    ("azctl/src/ctl/devsim.rs", 12),
    ("azctl/src/ctl/disklife.rs", 2),
    ("azctl/src/ctl/drill.rs", 12),
    ("azctl/src/ctl/drives.rs", 2),
    ("azctl/src/ctl/finance.rs", 3),
    ("azctl/src/ctl/fleet.rs", 4),
    ("azctl/src/ctl/golive.rs", 3),
    ("azctl/src/ctl/image.rs", 9),
    ("azctl/src/ctl/incident.rs", 22),
    ("azctl/src/ctl/locate.rs", 3),
    ("azctl/src/ctl/map.rs", 6),
    ("azctl/src/ctl/mapedit.rs", 6),
    ("azctl/src/ctl/net.rs", 4),
    ("azctl/src/ctl/netops.rs", 2),
    ("azctl/src/ctl/node_logs.rs", 1),
    ("azctl/src/ctl/offsite.rs", 4),
    ("azctl/src/ctl/ops.rs", 37),
    ("azctl/src/ctl/overflow.rs", 4),
    ("azctl/src/ctl/payments.rs", 5),
    ("azctl/src/ctl/paysetup.rs", 2),
    ("azctl/src/ctl/prices.rs", 7),
    ("azctl/src/ctl/profiles.rs", 3),
    ("azctl/src/ctl/rebalance.rs", 10),
    ("azctl/src/ctl/release.rs", 2),
    ("azctl/src/ctl/schema.rs", 2),
    ("azctl/src/ctl/secrets.rs", 7),
    ("azctl/src/ctl/speed.rs", 14),
    ("azctl/src/ctl/stack.rs", 3),
    ("azctl/src/ctl/testing/acme_mock.rs", 2),
    ("azctl/src/ctl/testing/load.rs", 3),
    ("azctl/src/ctl/testing/soak.rs", 3),
    ("azctl/src/ctl/testing/store_view.rs", 4),
    ("azctl/src/ctl/verify.rs", 1),
    ("azctl/src/localstack.rs", 3),
    ("azinit/src/init/firewall.rs", 3),
    ("azinit/src/init/logship.rs", 4),
    ("azinit/src/init/vlan.rs", 5),
    ("azinit/src/s3d/admin.rs", 6),
    ("azinit/src/s3d/burnin.rs", 4),
    ("azinit/src/s3d/coldexport.rs", 3),
    ("azinit/src/s3d/control.rs", 6),
    ("azinit/src/s3d/disklife.rs", 6),
    ("azinit/src/s3d/disks.rs", 2),
    ("azinit/src/s3d/health.rs", 2),
    ("azinit/src/s3d/leader_jobs.rs", 4),
    ("azinit/src/s3d/map.rs", 2),
    ("azinit/src/s3d/meta/db.rs", 11),
    ("azinit/src/s3d/mod.rs", 4),
    ("azinit/src/s3d/node_token.rs", 2),
    ("azinit/src/s3d/offsite.rs", 13),
    ("azinit/src/s3d/offsite_audit.rs", 2),
    ("azinit/src/s3d/pg/compact.rs", 8),
    ("azinit/src/s3d/pg/heal.rs", 4),
    ("azinit/src/s3d/pg/mod.rs", 8),
    ("azinit/src/s3d/pg/overlay.rs", 1),
    ("azinit/src/s3d/pg/scrub.rs", 7),
    ("azinit/src/s3d/placed.rs", 5),
    ("azinit/src/s3d/repair.rs", 5),
    ("azinit/src/s3d/s3/auth.rs", 7),
    ("azinit/src/s3d/s3/limits.rs", 2),
    ("azinit/src/s3d/s3/mod.rs", 5),
    ("azinit/src/s3d/status.rs", 6),
    ("azinit/src/s3d/store/mod.rs", 4),
    ("azinit/src/s3d/store/shard/index.rs", 2),
    ("azinit/src/s3d/store/shard/mod.rs", 2),
    ("azinit/src/s3d/tls.rs", 6),
    ("azinit/src/s3d/tls_node.rs", 4),
    ("azinit/src/s3d/turso_export.rs", 2),
    ("azinit/src/util/dns.rs", 5),
    ("azinit/src/util/logging.rs", 1),
    ("azinit/src/util/logrec.rs", 1),
    ("azinit/src/util/mod.rs", 2),
    ("azinit/src/util/sys_raw.rs", 2),
    ("azlin-proto/src/acme/node.rs", 5),
    ("azlin-proto/src/acme/order.rs", 2),
    ("azlin-proto/src/admin_token.rs", 7),
    ("azlin-proto/src/alerts.rs", 47),
    ("azlin-proto/src/announce.rs", 2),
    ("azlin-proto/src/approval.rs", 1),
    ("azlin-proto/src/backup.rs", 5),
    ("azlin-proto/src/control.rs", 43),
    ("azlin-proto/src/creds.rs", 7),
    ("azlin-proto/src/ct.rs", 3),
    ("azlin-proto/src/disklife/burnin.rs", 7),
    ("azlin-proto/src/disklife/health.rs", 1),
    ("azlin-proto/src/disklife/mod.rs", 3),
    ("azlin-proto/src/disklife/monitor.rs", 4),
    ("azlin-proto/src/image.rs", 2),
    ("azlin-proto/src/inventory.rs", 10),
    ("azlin-proto/src/ladder.rs", 2),
    ("azlin-proto/src/master.rs", 13),
    ("azlin-proto/src/needle.rs", 5),
    ("azlin-proto/src/netops.rs", 2),
    ("azlin-proto/src/node_toml.rs", 2),
    ("azlin-proto/src/pghealth.rs", 7),
    ("azlin-proto/src/placement/diff.rs", 3),
    ("azlin-proto/src/placement/liveness.rs", 4),
    ("azlin-proto/src/prices.rs", 29),
    ("azlin-proto/src/private/rows.rs", 2), // ARCH31-4P U1.3: moved from rowsig.rs, `family_revoke(revoked_at)` and `mac_revoked_families(revoked_at)`
    ("azlin-proto/src/private/stmts.rs", 1), // ARCH31-4P U1.3: moved from stmts.rs
    ("azlin-proto/src/raft.rs", 5),
    ("azlin-proto/src/rowsig.rs", 16), // X-TESTFIX-REST-5: +1 `update_node_with(now)`, a sibling of `update_node(now)`; ARCH31-4P U1.3: -2, the two that moved to private/rows.rs
    ("azlin-proto/src/rpc.rs", 2),
    ("azlin-proto/src/s3req.rs", 18),
    ("azlin-proto/src/stmts.rs", 1),
    ("azlin-proto/src/usage.rs", 2),
    ("azlin-proto/src/watcher.rs", 13),
    ("azlin-tax/src/day.rs", 2),
    ("azlin-tax/src/deadlines.rs", 1),
    ("azlin-token/src/archive.rs", 11),
    ("azlin-token/src/ban.rs", 5), // EDGE2-1: `ban_drive(now)` takes the clock it was read on
    ("azlin-token/src/blind.rs", 4),
    ("azlin-token/src/drives.rs", 32), // X-TESTFIX-REST-5: +1 `signup_response_tx(now)`; EDGE2-1: -1 `revocation(at)` takes a typed clock
    ("azlin-token/src/idempotent.rs", 3), // X-TESTFIX-REST-5: +1 `commit_why(now)`
    ("azlin-token/src/lib.rs", 12),    // X-TESTFIX-REST-5: +1 `schema_problems(now)`
    ("azlin-token/src/payments.rs", 15),
    ("azlin-token/src/policy.rs", 3),
    ("azlin-token/src/pool.rs", 5),
    ("azlin-token/src/providers/mod.rs", 7),
    ("azlin-token/src/providers/routes.rs", 8),
    ("azlin-token/src/recovery.rs", 12),
    ("azlin-token/src/renew.rs", 4),
    ("azlin-token/src/shares.rs", 5), // EDGE2-1: `received_share_revocations(now)` takes the clock it was read on
    ("azlin-token/src/tax.rs", 6),
    ("azlin-token/src/tiers.rs", 9), // X-TESTFIX-REST-5: +1 `fills(now)`
    ("azlin-token/src/upkeep.rs", 8),
];

/// The raw units left, all files together: the sum of [`NOT_CONVERTED`]. It only goes down (the
/// list "only shrinks", pinned: TESTREVIEW27 found four files added to it in one commit).
///
/// 909 to 911 on 2026-11-11 (X-TESTFIX-REST-5): the first recorded run of this gate since round 30
/// began found the counts behind the code. Round 30's lanes (written blind, the gate not run between
/// them) added six `now`/`confirmed_at: i64` parameters to files that carry that convention (the
/// rows marked above: azctl's drives.rs, azlin-proto's rowsig.rs, azlin-token's drives, idempotent,
/// lib and tiers: the Worker's own clock), so each is converted with its file; the same pass typed
/// or renamed four away (trial.rs `daily_item`, raft's `Room.bytes`, overflow.rs `DrillRow.bytes`,
/// verify.rs `AuditRow.size`, a count that was named a size) and lowered archive.rs by 3 and pool.rs
/// by 1, which the lanes had converted without lowering the count.
///
/// 911 to 910 on 2026-11-12 (X-TESTFIX-REST-5): azctl's `grace_end(confirmed_at)` takes a
/// `UnixSecs<OperatorClock>`.
///
/// 910 to 907 on 2026-11-12 (B30-FIXBACK-MONEY4, EDGE2-1): the revocation writers of the token server
/// and azctl's name the clock they stamp from - `drives::revocation`, `ban_drive` and
/// `received_share_revocations` take a `UnixSecs<C>` instead of a raw `now`, so the operator's path
/// no longer types its second as the Worker's.
///
/// 889 to 879 on 2026-12-29: the map of the storage cluster and its signature went from azlin-proto into a crate of their own,
/// `libs/cluster-map`, and ten raw time stamps with them.
///
/// 879 to 878 on 2026-12-30: the daily export of a node (azinit's `turso_export::export_to`) takes a `UnixSecs<NodeClock>`.
const LEFT: usize = 878;

/// The ratchet's cap: [`LEFT`] must EQUAL it, never sit below it (X-DELTA-INTEGRITY3-16). The cap was
/// `LEFT <= 915` from 2026-11-04 on, while the count fell to 910 and then to 907: a cap above the count
/// is room, and five (then eight) raw units could have been added, a row up and `LEFT` up, with no edit
/// of that line. Equal, every move of `LEFT` - a lowering as much as a raise - is an edit of this line
/// too, and a raise is a number going UP on a line that says it never does. 915 to 907 on 2026-11-12,
/// the count then (the table's own, read by `rf8_the_files_left_to_convert_each_hold_exactly_their_count`).
const LEFT_CAP: usize = 878;

/// Whether the ratchet `name` is tight: its count EQUALS its cap. A cap above the count is room for
/// a raise to hide in; a count above the cap is the raise itself (X-DELTA-INTEGRITY3-16).
fn tight(name: &str, count: usize, cap: usize) -> Result<(), String> {
    match count.cmp(&cap) {
        std::cmp::Ordering::Equal => Ok(()),
        std::cmp::Ordering::Less => Err(format!(
            "{name} is {count} and its cap {cap}: the cap is {} above the count - lower {name}_CAP \
             with {name}, a ratchet only goes down and has no room",
            cap - count
        )),
        std::cmp::Ordering::Greater => Err(format!(
            "{name} is {count}, {} above its cap {cap}: the raw units left only go down",
            count - cap
        )),
    }
}

/// The negative control of the caps: the known-bad shapes fail. The cap that stood from 2026-11-04
/// (915 over a count that had fallen to 910, then 907) is room and fails; so does a raise over the
/// cap; the tight pair is the only one that passes.
#[test]
fn rf8_a_cap_above_the_count_is_refused_and_so_is_a_count_above_the_cap() {
    assert_eq!(tight("LEFT", 907, 907), Ok(()));
    let room = tight("LEFT", 907, 915).expect_err("a cap eight above the count");
    assert!(room.contains("8 above the count"), "{room}");
    let raised = tight("LEFT", 908, 907).expect_err("a count one above the cap");
    assert!(raised.contains("1 above its cap"), "{raised}");
}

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

/// The suffixes of the names of spans the legacy list misses (AR6 G1): a stamp's `_since` and
/// `_until`, an `_age`, `_ttl`, `_timeout`, `_interval`, `_deadline`, `_window`, `_quiet`.
const SPAN_SUFFIXES: [&str; 10] = [
    "_since",
    "_until",
    "_ago",
    "_age",
    "_ttl",
    "_timeout",
    "_interval",
    "_deadline",
    "_window",
    "_quiet",
];
/// The same as whole names, and the names a cap or a quota goes by without saying its unit (P1-TS3:
/// `cap: u64` in bytes, `quota: i64`, `ttl: i64` were all invisible to the legacy gate).
const SPAN_NAMES: [&str; 13] = [
    "since", "until", "ago", "age", "ttl", "timeout", "interval", "deadline", "window", "quiet",
    "cap", "caps", "quota",
];

fn says_a_span(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    SPAN_NAMES.contains(&n.as_str()) || SPAN_SUFFIXES.iter().any(|s| n.ends_with(s))
}

/// Whether a type is only raw numbers in wrappers: `&mut u64`, `Option<&u64>`, `Vec<i64>`,
/// `[u64; 4]`, `(i64, i64)` (the legacy `raw_type` reads `u64`, `&u64` and `Option<u64>`).
fn raw_wide(ty: &[Tok]) -> bool {
    let mut seen = false;
    for t in ty {
        match t {
            Tok::Ident(w) if RAW.contains(&w.as_str()) => seen = true,
            Tok::Ident(w) if matches!(w.as_str(), "mut" | "Option" | "Vec") => {}
            Tok::Ident(w) if w.chars().all(|c| c.is_ascii_digit()) => {}
            Tok::Punct('&' | '(' | ')' | ',' | '[' | ']' | ';' | '<' | '>') => {}
            _ => return false,
        }
    }
    seen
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
    scan(src, LEGACY)
}

/// What a scan reads: the legacy gate reads public items by the suffix and whole-name lists, over
/// the plain raw types; the wider one (AR6 G1, P1-TS3) also reads private items (fns, fields,
/// constants, trait methods), the span names of [`SPAN_NAMES`] and [`SPAN_SUFFIXES`], and the raw
/// types in a reference, an `Option`, a `Vec`, an array or a tuple.
#[derive(Clone, Copy)]
struct Mode {
    private: bool,
    wide: bool,
}

const LEGACY: Mode = Mode {
    private: false,
    wide: false,
};
const WIDER: Mode = Mode {
    private: true,
    wide: true,
};

/// Whether `name` says a unit in `mode`.
fn says(mode: Mode, name: &str) -> bool {
    says_a_unit(name) || (mode.wide && says_a_span(name))
}

/// Whether the type `ty` (its tokens) is a raw number in `mode`.
fn raw(mode: Mode, ty: &[Tok]) -> bool {
    if mode.wide {
        raw_wide(ty)
    } else {
        raw_type(&text(ty))
    }
}

/// `t` with a `pub` before each item that has none: a `fn`, `const` or `static` (modifiers
/// included) that starts an item, and the fields of a `struct` body. The scan of private items is
/// the scan of public ones over this.
fn privatize(spans: Vec<(Tok, std::ops::Range<usize>)>) -> Vec<(Tok, std::ops::Range<usize>)> {
    let mut out: Vec<(Tok, std::ops::Range<usize>)> =
        Vec::with_capacity(spans.len() + spans.len() / 8);
    // one entry per open brace: true for a struct's body
    let mut braces: Vec<bool> = Vec::new();
    let mut pending_struct = false;
    let mut field_start = false;
    let mut i = 0usize;
    while i < spans.len() {
        let (tok, range) = &spans[i];
        let next = spans.get(i + 1).map(|(t, _)| t);
        let in_struct = braces.last() == Some(&true);
        // a field of a struct body starts here
        if in_struct && field_start {
            match tok {
                Tok::Punct('#') => {
                    // an attribute: copy it through its `]`
                    let mut depth = 0i32;
                    while i < spans.len() {
                        out.push(spans[i].clone());
                        if spans[i].0.is_punct('[') {
                            depth += 1;
                        } else if spans[i].0.is_punct(']') {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        i += 1;
                    }
                    i += 1;
                    continue;
                }
                Tok::Ident(w) if w == "pub" => field_start = false,
                Tok::Ident(_) if next.is_some_and(|n| n.is_punct(':')) => {
                    out.push((Tok::Ident("pub".to_string()), range.start..range.start));
                    field_start = false;
                }
                _ => field_start = false,
            }
        }
        // an item: modifiers back from `fn` / `const` / `static`, then a visibility before them
        let item = match tok {
            Tok::Ident(w) if w == "fn" => matches!(next, Some(Tok::Ident(_))),
            Tok::Ident(w) if w == "const" => {
                matches!(next, Some(Tok::Ident(n)) if n != "fn" && n != "unsafe" && n != "async" && n != "extern")
                    && spans.get(i + 2).is_some_and(|(t, _)| t.is_punct(':'))
            }
            Tok::Ident(w) if w == "static" => true,
            _ => false,
        };
        if item {
            let modifier = |t: &Tok| {
                matches!(t, Tok::Str(_))
                    || matches!(t, Tok::Ident(m) if matches!(m.as_str(), "async" | "unsafe" | "const" | "extern"))
            };
            let mut k = out.len();
            while k > 0 && modifier(&out[k - 1].0) {
                k -= 1;
            }
            let before = k.checked_sub(1).map(|b| &out[b].0);
            let starts_item = match before {
                None => true,
                Some(Tok::Punct(';' | '}' | '{' | ']')) => true,
                Some(Tok::Ident(v)) if v == "pub" => false,
                Some(Tok::Punct(')')) => false,
                _ => false,
            };
            if starts_item {
                let at = out.get(k).map_or(range.start, |(_, r)| r.start);
                out.insert(k, (Tok::Ident("pub".to_string()), at..at));
            }
        }
        // struct bodies and the braces around them
        match tok {
            Tok::Ident(w) if w == "struct" => pending_struct = true,
            Tok::Punct('(') | Tok::Punct(';') => pending_struct = false,
            Tok::Punct('{') => {
                braces.push(pending_struct);
                field_start = pending_struct;
                pending_struct = false;
            }
            Tok::Punct('}') => {
                braces.pop();
                field_start = false;
            }
            Tok::Punct(',') if in_struct => field_start = true,
            _ => {}
        }
        out.push((tok.clone(), range.clone()));
        i += 1;
    }
    out
}

fn scan(src: &str, mode: Mode) -> Vec<RawUnit> {
    let (spans, _) = lex_spans(src);
    let spans = if mode.private {
        privatize(spans)
    } else {
        spans
    };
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
                if says(mode, n) && raw(mode, &p[colon + 1..]) {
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
                if says(mode, &name) && raw(mode, &t[k + 2..end]) {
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
                if says(mode, name) && raw(mode, &t[j + 2..end]) {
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
const ROOTS: [Root; 5] = [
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
    let mut found = Vec::new();
    for f in &files {
        let raw = found_in(&f.text);
        if raw.len() > allowed(&rel(f)) {
            found.extend(raw.iter().map(|r| {
                format!(
                    "{}:{}: {} (allowed {})",
                    rel(f),
                    r.line,
                    r.what,
                    allowed(&rel(f))
                )
            }));
        }
    }
    assert!(
        found.is_empty(),
        "raw sizes, spans or time stamps in a public API past the file's count (use \
         azlin_proto::units):\n{}",
        found.join("\n")
    );
}

/// More than 250 files are converted. Its own test: as the first assert of the gate it failed
/// before any file was read, and hid 63 raw units in files counted converted (TESTROUND29).
#[test]
fn rf8_more_than_250_files_are_converted() {
    let files = gate::files(&ROOTS);
    let converted = files
        .iter()
        .filter(|f| allowed(f.rel.trim_start_matches("iso/crates/")) == 0)
        .count();
    assert!(converted > 250, "{converted} converted files");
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
    assert_eq!(
        total, LEFT,
        "LEFT is the sum of the counts; it only goes down"
    );
    if let Err(why) = tight("LEFT", LEFT, LEFT_CAP) {
        panic!("{why}");
    }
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
    assert!(
        found.iter().any(|f| f == "3: fn lag_secs(now: i64)"),
        "{found:?}"
    );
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

// ---- AR6 G1 / P1-TS3: the wider gate --------------------------------------------------------------
//
// The gate above reads PUBLIC items whose NAME ends in a unit's suffix or is a unit's word, over the
// plain raw types: `read_regular(path, cap: u64)`, `quota_left(quota: i64, caps: i64)`,
// `take_lease(name, ttl: i64)`, every private `const *_LEASE_SECS: i64` and a field of `&mut u64`
// passed it (REVIEW28 P1: it guards a naming convention, not the unit). This one reads every item,
// private ones and trait methods included, under the span names of `SPAN_NAMES` and
// `SPAN_SUFFIXES` too, over the raw numbers in a reference, an `Option`, a `Vec`, an array or a
// tuple. What it finds that the gate above does not is its own debt, per file, in
// `units_wider_baseline.rs`: it only goes down, and a new one anywhere fails here (`RF8_BASELINES=1`
// prints the table).

#[path = "units_wider_baseline.rs"]
mod wider;

/// The wider ratchet's cap, equal to `wider::WIDER_LEFT` for the reasons of [`LEFT_CAP`]
/// (X-DELTA-INTEGRITY3-16): 573 until 2026-12-30, when the purge window of a dev build became a `Secs`, 574 and before that 575 on 2026-12-29, 589 on 2026-12-22, 590 on 2026-11-14 (591 earlier that day, 592 on 2026-11-12), the cap and the count the same
/// since 6cf5cd289.
const WIDER_LEFT_CAP: usize = 571;

fn wider_allowed(rel: &str) -> usize {
    wider::WIDER_NOT_CONVERTED
        .iter()
        .find(|(f, _)| *f == rel)
        .map_or(0, |(_, n)| *n)
}

/// The wider gate can fail: each shape the legacy one cannot see, in a made-up module, and nothing
/// in its typed twin.
#[test]
fn rf8_the_wider_gate_finds_private_items_other_names_and_wider_types() {
    let bad = "fn read_regular(path: &str, cap: u64) -> u8 { 0 }\n\
               fn quota_left(quota: i64, caps: i64) -> i64 { 0 }\n\
               fn take_lease(name: &str, ttl: i64) {}\n\
               const SOME_LEASE_SECS: i64 = 30;\n\
               struct S {\n    last_seen_ago: u64,\n    window: Option<&u64>,\n    pub stamp: (i64, i64),\n    since: &mut u64,\n}\n\
               trait T { fn age(&self) -> u64; }\n";
    let legacy = scan(bad, LEGACY);
    assert!(
        legacy.is_empty(),
        "the legacy gate sees none of it: {}",
        legacy.len()
    );
    let wider = scan(bad, WIDER);
    let names: Vec<String> = wider.iter().map(|r| r.what.clone()).collect();
    assert_eq!(wider.len(), 9, "{names:?}");
    for want in [
        "fn read_regular(cap: u64)",
        "fn quota_left(quota: i64)",
        "fn quota_left(caps: i64)",
        "fn take_lease(ttl: i64)",
        "const SOME_LEASE_SECS: i64",
        "last_seen_ago: u64",
        "window: Option<&u64>",
        "since: &mutu64",
        "fn age -> u64",
    ] {
        assert!(names.iter().any(|n| n == want), "{want} not in {names:?}");
    }
    let good = "fn read_regular(path: &str, cap: ByteSize) -> u8 { 0 }\n\
                fn quota_left(quota: ByteSize, caps: ByteSize) -> ByteSize { ByteSize::ZERO }\n\
                fn take_lease(name: &str, ttl: Secs) {}\n\
                const SOME_LEASE_SECS: Secs = Secs::new(30);\n\
                struct S {\n    last_seen_ago: Secs,\n    window: Option<Secs>,\n    stamp: (UnixSecs, UnixSecs),\n    count: u64,\n}\n\
                trait T { fn age(&self) -> Secs; fn len(&self) -> u64; }\n\
                fn map(f: fn(u64) -> u64, window: ByteSize) {}\n\
                #[cfg(test)]\nmod tests { fn t(ttl: i64) {} }\n";
    assert_eq!(
        scan(&gate::code(good), WIDER).len(),
        0,
        "{:?}",
        scan(&gate::code(good), WIDER)
            .iter()
            .map(|r| r.what.clone())
            .collect::<Vec<_>>()
    );
}

/// The wider gate's counts: every file holds as many of the extra raw units as `WIDER_NOT_CONVERTED`
/// says (none when it is not listed), and the counts add up to `WIDER_LEFT`, which only goes down.
#[test]
fn rf8_the_wider_gate_holds_its_counts() {
    let files = gate::files(&ROOTS);
    let mut got: std::collections::BTreeMap<String, usize> = Default::default();
    for f in &files {
        let rel = f.rel.trim_start_matches("iso/crates/").to_string();
        let extra = scan(&f.text, WIDER)
            .len()
            .saturating_sub(scan(&f.text, LEGACY).len());
        if extra > 0 {
            got.insert(rel, extra);
        }
    }
    if std::env::var_os("RF8_BASELINES").is_some() {
        println!("pub const WIDER_NOT_CONVERTED: &[(&str, usize)] = &[");
        for (rel, n) in &got {
            println!("    ({rel:?}, {n}),");
        }
        println!(
            "];\npub const WIDER_LEFT: usize = {};",
            got.values().sum::<usize>()
        );
    }
    let mut off = Vec::new();
    for (rel, n) in &got {
        if *n != wider_allowed(rel) {
            off.push(format!("{rel}: holds {n}, listed {}", wider_allowed(rel)));
        }
    }
    for (rel, n) in wider::WIDER_NOT_CONVERTED {
        if !got.contains_key(*rel) {
            off.push(format!("{rel}: listed {n}, holds none"));
        }
    }
    assert!(
        off.is_empty(),
        "raw sizes, spans or time stamps past a file's wider count (use azlin_proto::units; a file that converted some lowers its count):\n{}",
        off.join("\n")
    );
    let total: usize = wider::WIDER_NOT_CONVERTED.iter().map(|(_, n)| n).sum();
    assert_eq!(
        total,
        wider::WIDER_LEFT,
        "WIDER_LEFT is the sum of the counts; it only goes down"
    );
    // 576 after round 30's first count; 593 on 2026-11-11 (X-TESTFIX-REST-5): the lanes after it
    // added 18 raw `now`/`at`/`bytes` items to private functions and fields (the rows marked in
    // units_wider_baseline.rs), one moved to the public-names gate, and four of the first run's items
    // were typed or renamed away in that pass (github.rs, providers.rs, the shard store); 592 on
    // 2026-11-12 (X-TESTFIX-REST-5): azctl's payments.rs `KEY_DAYS` is a `Days`; 591 on 2026-11-14
    // (B30-GATEFIX): azinit's control.rs `Unsealed::age` returns an `Option<Secs>` (c8523ca60, D11),
    // one raw unit fewer in that file; 590 on 2026-11-14 (ARCH31-4R U4a): azinit's repair.rs holds one raw stamp fewer, the leader's restore loop
    // that replaced the sweep (5 listed, 4 held). The cap is the count, as `LEFT_CAP` is `LEFT`
    // (X-DELTA-INTEGRITY3-16): a lowering edits it as well.
    if let Err(why) = tight("WIDER_LEFT", wider::WIDER_LEFT, WIDER_LEFT_CAP) {
        panic!("{why}");
    }
}
