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
use crate::pins::gate::{self, Allow, Code, Needle, Root};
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
/// The files the admin port's requests are read in.
const BOUNDARY: [&str; 3] = [
    "iso/crates/azinit/src/s3d/status.rs",
    "iso/crates/azinit/src/s3d/netops.rs",
    "iso/crates/azinit/src/s3d/admin.rs",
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

/// One arm of the admin router, `("GET", "/admin/events") => ..`: its method, its path and the
/// tokens of its body (a block, or an expression up to the arm's `,`).
struct Arm {
    method: String,
    path: String,
    body: Vec<(Tok, usize)>,
}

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
        // the body: a block to its closing brace, else an expression to the arm's comma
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
        out.push(Arm {
            method: method.clone(),
            path: path.clone(),
            body: t.get(from..k).unwrap_or_default().to_vec(),
        });
        i = k.max(i + 1);
    }
    out
}

/// A `GET` arm that takes: a call of `take_*` (`take_events`, `take_status_events`, `take_window`),
/// of `drain`, or of `.swap(` (`AtomicX::swap` resets what it reads). A look at the admin port
/// must leave the node as it found it (REVIEW28 B2-5: `GET /admin/events` emptied the buffer the
/// heartbeat reports from).
fn get_arm_takes(code: &str) -> Vec<usize> {
    let mut out = Vec::new();
    for arm in route_arms(code) {
        if arm.method != "GET" {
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
/// `cold-export`, `offsite/repair`, `offsite/locate`, `disks/evacuate`, both `admin-token` bodies)
/// and the vSwitch are typed; what is left is listed with its reason and only goes down.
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
    let allows = [
        Allow::exactly(
            "iso/crates/azinit/src/s3d/status.rs",
            "a request body read by hand",
            3,
            "RF27 follow-up: image_push's head, allow_downgrade and master_keys are not among the eight; a typed request each",
        ),
        Allow::exactly(
            "iso/crates/azinit/src/s3d/netops.rs",
            "a request body read by hand",
            1,
            "RF27 follow-up: set_firewall's body goes through firewall_change(&Value); a FirewallRequest type",
        ),
    ];
    let wrong = gate::judge(&found, &allows);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// RF27: a `GET` arm of the admin router takes nothing out of the node.
#[test]
fn boundary_a_get_arm_takes_nothing() {
    let planted = |arm: &str| format!("match (method.as_str(), path) {{ {arm} _ => {{}} }}");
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
        ],
        &[
            planted(
                r#"("GET", "/admin/events") => { let ev = crate::util::logging::peek_events(); reply(ev) }"#,
            ),
            planted(
                r#"("POST", "/admin/gc") => { node.gc.wake.notify_one(); let e = take_events(); }"#,
            ),
            planted(r#"("GET", "/admin/z") => reply(node.counts.swap_remove(0)),"#),
        ],
    )];
    gate::self_test(&needles);
    let files = boundary_files();
    assert_eq!(
        files.len(),
        BOUNDARY.len(),
        "the gate reads all of {BOUNDARY:?}"
    );
    let arms: usize = files.iter().map(|f| route_arms(&f.text).len()).sum();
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
            route_arms(&f.text)
                .into_iter()
                .filter(|a| a.method == "GET")
                .map(|a| a.path)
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
/// outside the table in admin_doc.rs: azctl's callers, the harness's scenarios and the router's own
/// arms. Each of them is checked against the table below, and the count only goes down; whoever
/// moves a caller onto `Route` lowers it in the same commit. Measured at the start of round 30 (a
/// scan of every non-test source for the string tokens, 160); the gate reads at most this many.
const ADMIN_PATHS_WRITTEN_OUT: usize = 160;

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

/// RF27 step 4: the router answers exactly the table. Every `("METHOD", "/admin/...")` arm of the
/// node's two routers (status.rs `route`, the placement groups' `handle`) is a route of
/// `admin_doc::Route`, and every route of the table but the image push (read before the match, by
/// its path) has an arm: a route added to one and not the other fails here, not in a run.
#[test]
fn boundary_the_router_answers_exactly_the_route_table() {
    let files = gate::files(&AZINIT);
    let read = |rel: &str| -> &Code {
        let Some(file) = files.iter().find(|f| f.rel == rel) else {
            panic!("{rel} is compiled, so the gate reads it");
        };
        file
    };
    let mut answered: BTreeSet<(String, String)> = BTreeSet::new();
    for rel in [STATUS, PG_ADMIN] {
        for arm in route_arms(&read(rel).text) {
            answered.insert((arm.method, arm.path));
        }
    }
    let table: BTreeSet<(String, String)> = Route::ALL
        .iter()
        .filter(|r| **r != Route::Image)
        .map(|r| (r.method().to_string(), r.path().to_string()))
        .collect();
    let only_in_code: Vec<_> = answered.difference(&table).collect();
    let only_in_table: Vec<_> = table.difference(&answered).collect();
    assert!(
        only_in_code.is_empty() && only_in_table.is_empty(),
        "arms of the router that are no route: {only_in_code:?}; routes of the table with no arm: {only_in_table:?}"
    );
    // the image push is read before the match, by its method and path
    let image_read = tokens(&read(STATUS).text)
        .iter()
        .any(|(t, _)| matches!(t, Tok::Str(p) if p == Route::Image.path()));
    assert!(
        image_read,
        "{STATUS} reads {} before its match",
        Route::Image.path()
    );
}
