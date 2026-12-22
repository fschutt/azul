//! The gates of the node's boundary code (ARCH28 RF27, RF30 4d / AR3-7), which read the source as
//! `pins::gate` reads it: comments and test items blanked by the lexer, each rule a needle with its
//! own planted and clean case, today's violations allowances with a count that only goes down.
//!
//! - AR3-7 `ar3_7_no_warn_once_flag`: the heartbeat's secondary statements are a table with a
//!   per-spell count (`SignalHealth`), not seven loop-local flags that say a failure once per
//!   process lifetime.
//! - RF27 `boundary_*`: the admin port's requests are typed (`azlin_proto::admin_doc`), a body that
//!   does not parse is a 400 and never "the defaults", and a `GET` arm reads: it takes nothing out of
//!   the node's buffers.

use std::collections::BTreeSet;

use crate::admin_doc::Route;
use crate::pins::gate::{self, Code, Needle, Root};
use crate::pins::source::{self, Tok};

/// The node's crate: the code the boundary lives in.
const AZINIT: [Root; 1] = [Root {
    dir: "iso/crates/azinit/src",
    min_files: 100,
}];

/// The heartbeat and the admin port.
const STATUS: &str = "iso/crates/azinit/src/s3d/status.rs";
/// The placement groups' admin routes.
const PG_ADMIN: &str = "iso/crates/azinit/src/s3d/pg/admin.rs";
/// The table of routes: the one file that writes the paths out.
const ROUTE_TABLE: &str = "iso/crates/azlin-proto/src/admin_doc.rs";
/// The files the admin port's requests are read in. `node_token.rs` is the ninth: `POST
/// /admin/control-token` was a `serde_json::Value` there, read with `unwrap_or_default`, and the gate
/// listed three files (X-DELTA-NODE-DATA-18).
const BOUNDARY: [&str; 4] = [
    "iso/crates/azinit/src/s3d/status.rs",
    "iso/crates/azinit/src/s3d/netops.rs",
    "iso/crates/azinit/src/s3d/admin.rs",
    "iso/crates/azinit/src/s3d/node_token.rs",
];
/// The files a request body of the admin API is parsed in: the boundary's, and the disks' and the
/// placement groups' routes (`disklife.rs`, `pg/admin.rs`, `pg/compact.rs`), which read typed bodies
/// too.
const BODY_FILES: [&str; 7] = [
    "iso/crates/azinit/src/s3d/status.rs",
    "iso/crates/azinit/src/s3d/netops.rs",
    "iso/crates/azinit/src/s3d/admin.rs",
    "iso/crates/azinit/src/s3d/node_token.rs",
    "iso/crates/azinit/src/s3d/disklife.rs",
    "iso/crates/azinit/src/s3d/pg/admin.rs",
    "iso/crates/azinit/src/s3d/pg/compact.rs",
];

/// The tokens of a file's code with their line numbers.
fn tokens(code: &str) -> Vec<(Tok, usize)> {
    let (spans, _) = source::lex_spans(code);
    let mut line = 1usize;
    let mut at = 0usize;
    spans
        .into_iter()
        .map(|(t, r)| {
            line += code
                .get(at..r.start)
                .unwrap_or_default()
                .matches('\n')
                .count();
            at = r.start;
            (t, line)
        })
        .collect()
}

/// AR3-7: `x_warned = true` in status.rs is a failure told once per process and then forgotten (the
/// watcher saw no condition and nobody a cause). A failing signal is counted per spell and told at
/// its third beat in a row (`SignalHealth` in status.rs): no flag of that shape comes back.
#[test]
fn ar3_7_no_warn_once_flag() {
    let needles = vec![Needle::text(
        "_warned = true",
        &[
            "token_column_warned = true;",
            "    pg_column_warned = true; // once",
        ],
        &[
            "let told = true;",
            "spell.told = true;",
            "warned_count = 3;",
            "let unwarned = false;",
        ],
    )];
    gate::self_test(&needles);
    let files = gate::files(&AZINIT);
    let Some(status) = files.iter().find(|f| f.rel == STATUS) else {
        panic!("{STATUS} is compiled, so the gate reads it");
    };
    let found = gate::hits(std::slice::from_ref(status), &needles);
    assert!(
        found.is_empty(),
        "a once-per-process flag in the heartbeat (a failing signal is a spell of SignalHealth): {found:#?}"
    );
}

// ---- RF27: the admin boundary -----------------------------------------------------------------------

/// A request body read by hand: `from_slice` into a `serde_json::Value` (an annotation before it, a
/// turbofish at it) or `from_slice(..).unwrap_or_default()` - the body was whatever the caller sent,
/// and a key that was not there, was of another type or did not parse was "the defaults" (`{"bucket":
/// 5}` was the bucket "", an absent `vswitch` was "remove the vSwitch"). The request types of
/// `azlin_proto::admin_doc` are read with `status::request`; one line of the statement is enough to
/// find it, as the statement is what a hand parse is.
fn hand_parse(code: &str) -> Vec<usize> {
    let t = tokens(code);
    let mut out = Vec::new();
    for (i, (tok, line)) in t.iter().enumerate() {
        if !tok.is_ident("from_slice") {
            continue;
        }
        let (start, end) = statement_bounds(&t, i);
        let statement = t.get(start..end).unwrap_or_default();
        let into_value = statement.iter().any(|(x, _)| x.is_ident("Value"));
        let defaults = t
            .get(i..end)
            .unwrap_or_default()
            .iter()
            .any(|(x, _)| x.is_ident("unwrap_or_default"));
        if into_value || defaults {
            out.push(*line);
        }
    }
    out
}

/// A request body handed to `serde_json::from_slice` as it is - `from_slice(body)`, `from_slice(&body)`,
/// `from_slice::<T>(body)`: serde reads a struct from an array too (field by field, in order), so a
/// body read this way is any JSON shape that fits the fields: `[null]` was `{"vswitch": null}` and
/// removed the vSwitch (X-DELTA-NODE-DATA-17). `azlin_proto::admin_doc::parse_object` reads a body
/// as a JSON object and is the reader of every route. A file (`from_slice(&bytes)`) is not a body.
fn bare_body_parse(code: &str) -> Vec<usize> {
    let t = tokens(code);
    let mut out = Vec::new();
    for (i, (tok, line)) in t.iter().enumerate() {
        if !tok.is_ident("from_slice") {
            continue;
        }
        let mut j = i + 1;
        // an optional turbofish `::<T>`, to its matching `>`
        let colons = t.get(j).is_some_and(|(x, _)| x.is_punct(':'))
            && t.get(j + 1).is_some_and(|(x, _)| x.is_punct(':'))
            && t.get(j + 2).is_some_and(|(x, _)| x.is_punct('<'));
        if colons {
            let mut depth = 0i32;
            j += 2;
            while let Some((x, _)) = t.get(j) {
                if x.is_punct('<') {
                    depth += 1;
                } else if x.is_punct('>') {
                    depth -= 1;
                    if depth == 0 {
                        j += 1;
                        break;
                    }
                }
                j += 1;
            }
        }
        if !t.get(j).is_some_and(|(x, _)| x.is_punct('(')) {
            continue;
        }
        j += 1;
        if t.get(j).is_some_and(|(x, _)| x.is_punct('&')) {
            j += 1;
        }
        let body = t.get(j).is_some_and(|(x, _)| x.is_ident("body"));
        if body && t.get(j + 1).is_some_and(|(x, _)| x.is_punct(')')) {
            out.push(*line);
        }
    }
    out
}

/// The statement around token `i`: from after the `;` or the opening bracket before it that is not
/// inside a pair of brackets of its own, to the `;` or the closing bracket after it that is not.
/// A tail expression ends at its block's `}`, not at the next statement's `;`.
fn statement_bounds(t: &[(Tok, usize)], i: usize) -> (usize, usize) {
    let mut depth = 0i32;
    let mut start = 0;
    for j in (0..i).rev() {
        match t.get(j).map(|(x, _)| x) {
            Some(Tok::Punct(')' | ']' | '}')) => depth += 1,
            Some(Tok::Punct('(' | '[' | '{')) => {
                if depth == 0 {
                    start = j + 1;
                    break;
                }
                depth -= 1;
            }
            Some(Tok::Punct(';')) if depth == 0 => {
                start = j + 1;
                break;
            }
            _ => {}
        }
    }
    let mut depth = 0i32;
    let mut end = t.len();
    for j in i..t.len() {
        match t.get(j).map(|(x, _)| x) {
            Some(Tok::Punct('(' | '[' | '{')) => depth += 1,
            Some(Tok::Punct(')' | ']' | '}')) => {
                if depth == 0 {
                    end = j;
                    break;
                }
                depth -= 1;
            }
            Some(Tok::Punct(';')) if depth == 0 => {
                end = j;
                break;
            }
            _ => {}
        }
    }
    (start, end)
}

/// One arm of an admin router: the routes it answers as (method, path), its pattern's tokens and
/// the tokens of its body (a block, or an expression up to the arm's `,`).
struct Arm {
    routes: Vec<(String, String)>,
    pattern: Vec<(Tok, usize)>,
    body: Vec<(Tok, usize)>,
}

/// The arms of a router that names its routes by strings, `("GET", "/admin/events") => ..` (the
/// placement groups' `handle`).
fn route_arms(code: &str) -> Vec<Arm> {
    let t = tokens(code);
    let mut out = Vec::new();
    let mut i = 0;
    while i + 4 < t.len() {
        let pattern = t[i].0.is_punct('(')
            && matches!(&t[i + 1].0, Tok::Str(m) if matches!(m.as_str(), "GET" | "POST" | "PUT" | "DELETE"))
            && t[i + 2].0.is_punct(',')
            && matches!(&t[i + 3].0, Tok::Str(_))
            && t[i + 4].0.is_punct(')');
        if !pattern {
            i += 1;
            continue;
        }
        let (Tok::Str(method), Tok::Str(path)) = (&t[i + 1].0, &t[i + 3].0) else {
            i += 1;
            continue;
        };
        // the `=>` after the pattern (a guard may come between), at the pattern's depth
        let mut j = i + 5;
        let mut depth = 0i32;
        let mut arrow = None;
        while j + 1 < t.len() {
            match &t[j].0 {
                Tok::Punct('(' | '[' | '{') => depth += 1,
                Tok::Punct(')' | ']' | '}') => {
                    depth -= 1;
                    if depth < 0 {
                        break;
                    }
                }
                Tok::Punct('=') if depth == 0 && t[j + 1].0.is_punct('>') => {
                    arrow = Some(j + 2);
                    break;
                }
                Tok::Punct(';') if depth == 0 => break,
                _ => {}
            }
            j += 1;
        }
        let Some(from) = arrow else {
            i += 1;
            continue;
        };
        let k = body_end(&t, from);
        out.push(Arm {
            routes: vec![(method.clone(), path.clone())],
            pattern: t.get(i..from).unwrap_or_default().to_vec(),
            body: t.get(from..k).unwrap_or_default().to_vec(),
        });
        i = k.max(i + 1);
    }
    out
}

/// Where the body of the arm that starts at `from` ends: a block at its closing brace, else an
/// expression at the arm's comma (which is not part of it).
fn body_end(t: &[(Tok, usize)], from: usize) -> usize {
    let mut k = from;
    let mut depth = 0i32;
    let block = t.get(from).is_some_and(|(x, _)| x.is_punct('{'));
    while k < t.len() {
        match &t[k].0 {
            Tok::Punct('(' | '[' | '{') => depth += 1,
            Tok::Punct(')' | ']' | '}') => {
                depth -= 1;
                if depth == 0 && block {
                    k += 1;
                    break;
                }
                if depth < 0 {
                    break;
                }
            }
            Tok::Punct(',') if depth == 0 && !block => break,
            _ => {}
        }
        k += 1;
    }
    k.min(t.len())
}

/// The arms of the node's exhaustive router: the `match` of `fn dispatch` (status.rs), whose
/// patterns name the routes of the table, `Some(Route::Events)` or `Some(Route::PgStatus |
/// Route::PgCheck)`, and take `None` for a path the table does not know.
fn dispatch_arms(code: &str) -> Vec<Arm> {
    let t = tokens(code);
    let Some(f) = t
        .windows(2)
        .position(|w| w[0].0.is_ident("fn") && w[1].0.is_ident("dispatch"))
    else {
        return Vec::new();
    };
    let Some(m) = (f..t.len()).find(|&i| t[i].0.is_ident("match")) else {
        return Vec::new();
    };
    let Some(open) = (m..t.len()).find(|&i| t[i].0.is_punct('{')) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut i = open + 1;
    while i < t.len() && !t[i].0.is_punct('}') {
        // the pattern, and a guard after it, up to the `=>` at depth 0
        let mut j = i;
        let mut depth = 0i32;
        let mut arrow = None;
        while j + 1 < t.len() {
            match &t[j].0 {
                Tok::Punct('(' | '[' | '{') => depth += 1,
                Tok::Punct(')' | ']' | '}') => {
                    depth -= 1;
                    if depth < 0 {
                        break;
                    }
                }
                Tok::Punct('=') if depth == 0 && t[j + 1].0.is_punct('>') => {
                    arrow = Some(j);
                    break;
                }
                _ => {}
            }
            j += 1;
        }
        let Some(arrow) = arrow else { break };
        let pattern: Vec<(Tok, usize)> = t.get(i..arrow).unwrap_or_default().to_vec();
        let from = arrow + 2;
        let k = body_end(&t, from);
        let routes = pattern
            .windows(4)
            .filter_map(|w| {
                let route_path = matches!(
                    (&w[0].0, &w[1].0, &w[2].0),
                    (Tok::Ident(r), Tok::Punct(':'), Tok::Punct(':')) if r == "Route"
                );
                let Tok::Ident(name) = &w[3].0 else {
                    return None;
                };
                if !route_path {
                    return None;
                }
                Route::ALL
                    .iter()
                    .find(|r| format!("{r:?}") == *name)
                    .map(|r| (r.method().to_string(), r.path().to_string()))
            })
            .collect();
        out.push(Arm {
            routes,
            pattern,
            body: t.get(from..k).unwrap_or_default().to_vec(),
        });
        i = k;
        if t.get(i).is_some_and(|(x, _)| x.is_punct(',')) {
            i += 1;
        }
    }
    out
}

/// An arm of `fn dispatch` that is a wildcard: `_ =>`, `Some(_) =>`, or a binding that takes
/// whatever is left (`other =>`). The match over the table names every route and has none, or a
/// route added to the table would not fail to compile.
fn dispatch_wildcards(code: &str) -> Vec<usize> {
    dispatch_arms(code)
        .into_iter()
        .filter(|a| {
            a.pattern.iter().any(|(t, _)| t.is_ident("_"))
                || (a.routes.is_empty() && !a.pattern.iter().any(|(t, _)| t.is_ident("None")))
        })
        .map(|a| a.pattern.first().map_or(0, |(_, line)| *line))
        .collect()
}

/// A `GET` arm that takes: a call of `take_*` (`take_events`, `take_status_events`, `take_window`),
/// of `drain`, or of `.swap(` (`AtomicX::swap` resets what it reads). A look at the admin port
/// must leave the node as it found it (REVIEW28 B2-5: `GET /admin/events` emptied the buffer the
/// heartbeat reports from).
fn get_arm_takes(code: &str) -> Vec<usize> {
    let mut out = Vec::new();
    for arm in route_arms(code).into_iter().chain(dispatch_arms(code)) {
        if !arm.routes.iter().any(|(method, _)| method == "GET") {
            continue;
        }
        let b = &arm.body;
        for (n, (tok, line)) in b.iter().enumerate() {
            let called = b.get(n + 1).is_some_and(|(x, _)| x.is_punct('('));
            let takes = match tok {
                Tok::Ident(name) => called && (name.starts_with("take_") || name == "drain"),
                _ => false,
            };
            let swaps = tok.is_ident("swap")
                && called
                && n > 0
                && b.get(n - 1).is_some_and(|(x, _)| x.is_punct('.'));
            if takes || swaps {
                out.push(*line);
            }
        }
    }
    out
}

fn boundary_files() -> Vec<Code> {
    gate::files(&AZINIT)
        .into_iter()
        .filter(|f| BOUNDARY.contains(&f.rel.as_str()))
        .collect()
}

/// RF27: the admin port's requests are the types of `azlin_proto::admin_doc`. A request body parsed
/// by hand into a `serde_json::Value`, or with its failure turned into the defaults, is a request the
/// caller can make mean anything. The eight bodies of the audit (`purge-moved`, `purge-archived`,
/// `cold-export`, `offsite/repair`, `offsite/locate`, `disks/evacuate`, both `admin-token` bodies),
/// the vSwitch, the firewall, the downgrade permission, the master keys and the line of an image push
/// are typed: no allowance is left, and a new hand parse in these files fails here.
#[test]
fn boundary_no_request_body_is_read_by_hand() {
    let needles = vec![Needle::spanning(
        "a request body read by hand",
        hand_parse,
        &[
            "let v: serde_json::Value = serde_json::from_slice(body).map_err(bad)?;".to_string(),
            "let v = serde_json::from_slice::<serde_json::Value>(&body).unwrap_or_default();"
                .to_string(),
            "let n = serde_json::from_slice::<Req>(&body).unwrap_or_default();".to_string(),
        ],
        &[
            "let r: PurgeMovedRequest = serde_json::from_slice(body).map_err(bad)?;".to_string(),
            "let s = serde_json::from_slice::<NetStatus>(&b).map_err(|e| e.to_string());"
                .to_string(),
        ],
    )];
    gate::self_test(&needles);
    let files = boundary_files();
    assert_eq!(
        files.len(),
        BOUNDARY.len(),
        "the gate reads all of {BOUNDARY:?}"
    );
    let found = gate::hits(&files, &needles);
    // none is left: every POST body of the admin port is a type of azlin_proto::admin_doc
    let wrong = gate::judge(&found, &[]);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// X-DELTA-NODE-DATA-17: no request body of the admin API is read with a bare `serde_json::from_slice`.
/// serde reads a derived struct from an ARRAY too, positionally, so `POST /admin/vswitch` with `[null]`
/// removed the vSwitch (the explicit-null rule of `Patch` held for the object form only), `[true]` was
/// `/admin/firewall`'s `enabled` and `["d-x", true]` a bucket and `early`. Every body is read through
/// `azlin_proto::admin_doc::parse_object`, which takes a JSON object and nothing else; a new route
/// that reads its body with `from_slice(body)` fails here.
#[test]
fn boundary_every_body_is_read_as_an_object() {
    let needles = vec![Needle::spanning(
        "a request body read as any JSON shape",
        bare_body_parse,
        &[
            "let r: Req = serde_json::from_slice(body).map_err(bad)?;".to_string(),
            "let r = serde_json::from_slice(&body);".to_string(),
            "let r = serde_json::from_slice::<Req>(&body).ok();".to_string(),
            "let r = serde_json::from_slice::<a::b::Req<C>>(body);".to_string(),
        ],
        &[
            "let r: Req = azlin_proto::admin_doc::parse_object(body).map_err(bad)?;".to_string(),
            "let s = serde_json::from_slice::<NetStatus>(&bytes).map_err(|e| e.to_string());"
                .to_string(),
            "let h = serde_json::from_slice(&b).unwrap_or_else(|e| fallback(e));".to_string(),
            "let r = serde_json::from_slice(body_of_file);".to_string(),
        ],
    )];
    gate::self_test(&needles);
    let files: Vec<Code> = gate::files(&AZINIT)
        .into_iter()
        .filter(|f| BODY_FILES.contains(&f.rel.as_str()))
        .collect();
    assert_eq!(
        files.len(),
        BODY_FILES.len(),
        "the gate reads all of {BODY_FILES:?}"
    );
    let found = gate::hits(&files, &needles);
    let wrong = gate::judge(&found, &[]);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// RF27: a `GET` arm of the admin router takes nothing out of the node. The node's router names its
/// routes as `Some(Route::Events)` and takes the method from the table; the placement groups'
/// still match `("GET", "/admin/pg/status")`; both are read.
#[test]
fn boundary_a_get_arm_takes_nothing() {
    let planted = |arm: &str| format!("match (method.as_str(), path) {{ {arm} _ => {{}} }}");
    let in_dispatch = |arm: &str| {
        format!(
            "async fn dispatch(which: Option<Route>) {{ match which {{ {arm} None => {{}} }} }}"
        )
    };
    let needles = vec![Needle::spanning(
        "a GET arm that takes",
        get_arm_takes,
        &[
            planted(
                r#"("GET", "/admin/events") => { let ev = crate::util::logging::take_events(); reply(ev) }"#,
            ),
            planted(r#"("GET", "/admin/stats") => reply(node.stats.take_window()),"#),
            planted(r#"("GET", "/admin/x") => { node.queue.drain(..); }"#),
            planted(r#"("GET", "/admin/y") => { node.flag.swap(false, Ordering::Relaxed); }"#),
            in_dispatch(
                r#"Some(Route::Events) => { let ev = crate::util::logging::take_events(); reply(ev) }"#,
            ),
            in_dispatch(r#"Some(Route::Logs) => reply(node.stats.take_window()),"#),
            in_dispatch(r#"Some(Route::Status) => { node.flag.swap(false, Ordering::Relaxed); }"#),
            in_dispatch(
                r#"Some(Route::PgStatus | Route::PgCheck) => { node.queue.drain(..); reply(a) }"#,
            ),
        ],
        &[
            planted(
                r#"("GET", "/admin/events") => { let ev = crate::util::logging::peek_events(); reply(ev) }"#,
            ),
            planted(
                r#"("POST", "/admin/gc") => { node.gc.wake.notify_one(); let e = take_events(); }"#,
            ),
            planted(r#"("GET", "/admin/z") => reply(node.counts.swap_remove(0)),"#),
            in_dispatch(
                r#"Some(Route::Events) => { let ev = crate::util::logging::peek_events(); reply(ev) }"#,
            ),
            in_dispatch(r#"Some(Route::Drain) => { node.queue.drain(..); reply(a) }"#),
            in_dispatch(r#"Some(Route::Offsite) => reply(node.counts.swap_remove(0)),"#),
        ],
    )];
    gate::self_test(&needles);
    let files = boundary_files();
    assert_eq!(
        files.len(),
        BOUNDARY.len(),
        "the gate reads all of {BOUNDARY:?}"
    );
    let arms: usize = files
        .iter()
        .map(|f| route_arms(&f.text).len() + dispatch_arms(&f.text).len())
        .sum();
    assert!(
        arms >= 20,
        "the gate found only {arms} route arms: the router changed shape and the gate no longer reads it"
    );
    let found = gate::hits(&files, &needles);
    assert!(
        found.is_empty(),
        "a GET reads (REVIEW28 B2-5); use a peek: {found:#?}"
    );
    // the arms of the router the gate reads include the GETs it is about
    let status = files.iter().find(|f| f.rel == STATUS);
    let gets: Vec<String> = status
        .map(|f| {
            dispatch_arms(&f.text)
                .into_iter()
                .flat_map(|a| a.routes)
                .filter(|(method, _)| method == "GET")
                .map(|(_, path)| path)
                .collect()
        })
        .unwrap_or_default();
    assert!(
        gets.iter().any(|p| p == "/admin/events"),
        "the GET arms the gate read: {gets:?}"
    );
}

// ---- RF27 step 4: route literals ----------------------------------------------------------------------

/// Every crate of the backend, production code (as the AR3 gates read it).
const ALL: [Root; 1] = [Root {
    dir: "iso/crates",
    min_files: 300,
}];

/// The paths written out in code as strings that start with `/admin/`, and how many of them stand
/// outside the table in admin_doc.rs: azctl's callers, the harness's scenarios and the placement
/// groups' router. Each of them is checked against the table below, and the count only goes down;
/// whoever moves a caller onto `Route` lowers it in the same commit. Measured at the start of round
/// 30 (a scan of every non-test source for the string tokens, 160); the node's router names its
/// routes as `Route` variants since (status.rs held 36 of them), 124. The commands written after
/// that raised it to 125, and eight callers (allow-downgrade, drain and undrain twice each,
/// purge-moved, control-token, offsite restore) name their route as `Route::X.path()` now: 117.
const ADMIN_PATHS_WRITTEN_OUT: usize = 117;

/// The first word of a string that starts with a route's path: the path of a message such as
/// `"/admin/status: {e}"`.
fn path_of(literal: &str) -> &str {
    literal
        .split(|c: char| c.is_whitespace() || c == ':' || c == '{' || c == '?')
        .next()
        .unwrap_or(literal)
}

/// The lines of the string literals of `code` that start with `/admin/`, for which `keep` says yes.
fn admin_strings(code: &str, keep: impl Fn(&str) -> bool) -> Vec<usize> {
    tokens(code)
        .into_iter()
        .filter_map(|(tok, line)| match tok {
            Tok::Str(text) if text.starts_with(Route::PREFIX) && keep(&text) => Some(line),
            _ => None,
        })
        .collect()
}

fn is_a_route_path(literal: &str) -> bool {
    let word = path_of(literal);
    word == Route::PREFIX.trim_end_matches('/')
        || Route::ALL.iter().any(|r| r.path() == word)
        || literal == Route::PREFIX
        || literal == Route::PG_PREFIX
}

/// RF27 step 4 (REVIEW28 X-AR4-6): a path that is written out is a route of the table. A typo in one
/// (`/admin/offsite/repiar`) is a 404 that a run finds, and a route that is renamed in the node leaves
/// its callers asking for nothing; the table in admin_doc.rs is what both sides name, and this gate
/// reads every path in the code against it. (The prefixes the router matches on are
/// `Route::PREFIX` and `Route::PG_PREFIX`.)
#[test]
fn boundary_an_admin_path_in_the_code_is_a_route_of_the_table() {
    let wrong = |code: &str| admin_strings(code, |t| !is_a_route_path(t));
    let written = |code: &str| admin_strings(code, |_| true);
    let needles = vec![
        Needle::spanning(
            "an admin path that is no route",
            wrong,
            &[r#"let url = "/admin/staus";"#.to_string()],
            &[
                r#"let url = "/admin/status";"#.to_string(),
                r#"let said = format!("/admin/status: {e}");"#.to_string(),
                r#"let other = "/health";"#.to_string(),
            ],
        ),
        Needle::spanning(
            "an admin path written out",
            written,
            &[r#"let url = "/admin/status";"#.to_string()],
            &[r#"let url = azlin_proto::admin_doc::Route::Status.path();"#.to_string()],
        ),
    ];
    gate::self_test(&needles);
    let files: Vec<Code> = gate::files(&ALL)
        .into_iter()
        .filter(|f| f.rel != ROUTE_TABLE)
        .collect();
    let found = gate::hits(&files, &needles);
    let no_route: Vec<&gate::Hit> = found
        .iter()
        .filter(|h| h.needle == "an admin path that is no route")
        .collect();
    assert!(
        no_route.is_empty(),
        "a path that is no route of admin_doc::Route: {no_route:#?}"
    );
    let written_out = found
        .iter()
        .filter(|h| h.needle == "an admin path written out")
        .count();
    assert!(
        written_out <= ADMIN_PATHS_WRITTEN_OUT,
        "{written_out} admin paths are written out, {ADMIN_PATHS_WRITTEN_OUT} at the start of round 30 and \
         the count only goes down: name a route as `Route::X.path()`"
    );
}

/// RF27 steps 4 and 8: the router answers exactly the table. The node's router is a match over
/// `Option<Route>` with an arm for every route of the table and none for a wildcard, so a route
/// added to the table does not compile until it has its arm (`dispatch_arms` reads them, the compiler
/// checks them); the placement groups' `handle` still names its routes by strings, and each of them
/// is a route of the table too. A route in one and not the other fails here, not in a run.
#[test]
fn boundary_the_router_answers_exactly_the_route_table() {
    let planted = |arms: &str| {
        format!("async fn dispatch(which: Option<Route>) {{ match which {{ {arms} }} }}")
    };
    let wildcard = Needle::spanning(
        "a wildcard arm in the router",
        dispatch_wildcards,
        &[
            planted("Some(Route::Status) => {}, _ => {}"),
            planted("Some(Route::Status) => {}, other => {}"),
            planted("Some(Route::Status) => {}, Some(_) => {}, None => {}"),
        ],
        &[
            planted("Some(Route::Status) => {}, None => {}"),
            planted("Some(Route::Fault) if hooks() => {}, Some(Route::Fault) | None => {}"),
            planted("Some(Route::Status) => { match x { _ => {} } }, None => {}"),
        ],
    );
    gate::self_test(std::slice::from_ref(&wildcard));
    let files = gate::files(&AZINIT);
    let read = |rel: &str| -> &Code {
        let Some(file) = files.iter().find(|f| f.rel == rel) else {
            panic!("{rel} is compiled, so the gate reads it");
        };
        file
    };
    let mut answered: BTreeSet<(String, String)> = BTreeSet::new();
    let node_arms = dispatch_arms(&read(STATUS).text);
    assert!(
        node_arms.len() >= 30,
        "the gate found {} arms of the node's router: it changed shape and the gate no longer reads it",
        node_arms.len()
    );
    for arm in node_arms {
        answered.extend(arm.routes);
    }
    for arm in route_arms(&read(PG_ADMIN).text) {
        answered.extend(arm.routes);
    }
    let table: BTreeSet<(String, String)> = Route::ALL
        .iter()
        .map(|r| (r.method().to_string(), r.path().to_string()))
        .collect();
    let only_in_code: Vec<_> = answered.difference(&table).collect();
    let only_in_table: Vec<_> = table.difference(&answered).collect();
    assert!(
        only_in_code.is_empty() && only_in_table.is_empty(),
        "arms of the router that are no route: {only_in_code:?}; routes of the table with no arm: {only_in_table:?}"
    );
    let found = gate::hits(
        std::slice::from_ref(read(STATUS)),
        std::slice::from_ref(&wildcard),
    );
    assert!(
        found.is_empty(),
        "the node's router has an arm for whatever is left, so a route added to the table is not a compile error: {found:#?}"
    );
}
