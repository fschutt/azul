//! ARCH27 RF12 (error kind lists): azctl's error kinds are one table ([`KINDS`]); the doc's table
//! is checked against it, and every kind azctl gives is one of it.

use std::path::Path;

use super::*;

/// The kinds AZCTL-JSON.md's "Error kinds" table lists, in order: the first column of the rows
/// between that heading and the next.
fn doc_kinds(doc: &str) -> Vec<String> {
    let mut rows = Vec::new();
    let mut inside = false;
    for line in doc.lines() {
        if line.starts_with("## ") {
            inside = line.trim() == "## Error kinds";
            continue;
        }
        if !inside {
            continue;
        }
        if let Some((kind, _)) = line.strip_prefix("| `").and_then(|r| r.split_once('`')) {
            rows.push(kind.to_string());
        }
    }
    rows
}

/// The pin (ARCH27 RF12): AZCTL-JSON.md's "Error kinds" are [`KINDS`], in their order. The doc's
/// other columns are words for people, so the test prints the rows to add or remove; nothing
/// writes them.
#[test]
fn rf12_pin_error_kinds() {
    // UPDATE_PINS where CI runs fails here too
    azlin_proto::pins::updating();
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/AZCTL-JSON.md");
    let doc = std::fs::read_to_string(&path).unwrap();
    let listed = doc_kinds(&doc);
    let kinds: Vec<String> = KINDS.iter().map(|k| k.to_string()).collect();
    assert!(kinds.len() >= 9, "{kinds:?}");
    let add: Vec<String> = kinds
        .iter()
        .filter(|k| !listed.contains(k))
        .map(|k| format!("| `{k}` | (what it means) | (what the GUI says) |"))
        .collect();
    let remove: Vec<&String> = listed.iter().filter(|k| !kinds.contains(k)).collect();
    assert!(
        listed == kinds,
        "{}'s \"Error kinds\" are not azctl's (out.rs KINDS {kinds:?}; the doc {listed:?}). Add\n{}\nremove {remove:?}, in KINDS's order",
        path.display(),
        add.join("\n")
    );
}

/// The doc's table is read row by row, only under its heading; an empty or a wrong one fails.
#[test]
fn rf12_the_doc_s_error_kinds_are_read_from_their_table_only() {
    let doc = "## Before\n| `x` | no |\n## Error kinds\n\n| kind | meaning |\n|---|---|\n| `usage` | a |\n| `failed` | b |\n## After\n| `y` | no |\n";
    assert_eq!(
        doc_kinds(doc),
        vec!["usage".to_string(), "failed".to_string()]
    );
    assert!(doc_kinds("## Error kinds\n").is_empty());
}

/// Every kind is a document's kind as given, and [`classify`] gives only kinds of [`KINDS`].
#[test]
fn rf12_every_error_kind_azctl_gives_is_one_of_kinds() {
    for k in KINDS {
        assert_eq!(classify(&err(k, "x")).kind, k);
    }
    let others = [
        anyhow::anyhow!("plain"),
        anyhow::Error::new(super::super::schema::Mismatch("m".into())),
        anyhow::Error::new(super::super::schema::NotSetUp("n".into())),
        anyhow::Error::new(azlin_proto::hrana::HranaError::Http(401, "no".into())),
        anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::ConnectionRefused)),
    ];
    for e in &others {
        let kind = classify(e).kind;
        assert!(KINDS.contains(&kind), "{kind} is no kind of KINDS");
    }
    let mut unique = KINDS.to_vec();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), KINDS.len(), "two kinds share a name");
}

// ---- REVIEW28 C6-6: a run's warnings are printed, and "done" is not claimed for a partial run ----

/// A run begun on its own, so a mark on it reaches no other test.
fn own_run() -> (std::sync::Arc<crate::ctx::Run>, crate::ctx::Entered) {
    crate::ctx::begin(crate::Io::new(std::io::sink(), std::io::sink()))
}

/// C6-6: the text of a run was its done line only; the warnings it raised (a partial delete's
/// "key(s) the nodes did not delete", a cash checkout that is not approved, a test message no
/// channel took) existed only in `--json`. They follow the line now, and a plan prints them as it did.
#[test]
fn c6_6_a_run_prints_the_warnings_it_raised_after_its_line() {
    let mut a = Action::new("drives delete-objects", false, "Delete 3 objects of d1");
    a.warnings
        .push("2 key(s) the nodes did not delete".to_string());
    a.warnings.push("the manifest stays".to_string());
    a.finish(json!({ "deleted": 1, "failed": 2 }));
    let text = run_text(&a, done_line);
    assert!(text.starts_with("Delete 3 objects of d1: done\n"), "{text}");
    assert!(
        text.contains("  warning: 2 key(s) the nodes did not delete\n"),
        "C6-6: the warning is not in the text: {text}"
    );
    assert!(text.ends_with("  warning: the manifest stays\n"), "{text}");

    // no warning: the line as the command made it, byte for byte (an empty one stays empty)
    let plain = Action::new("x", false, "Y");
    assert_eq!(run_text(&plain, done_line), "Y: done\n");
    assert_eq!(run_text(&plain, |_| String::new()), "");
    // a line without its newline gets one before the warnings
    let mut w = Action::new("x", false, "Y");
    w.warnings.push("careful".into());
    assert_eq!(
        run_text(&w, |_| "line".to_string()),
        "line\n  warning: careful\n"
    );

    // the plan is the action's own text
    let mut plan = Action::new("x", true, "Y");
    plan.warnings.push("careful".into());
    assert_eq!(run_text(&plan, done_line), plan.text());
}

/// C6-6, RF34: a command that finished but not whole says so - in its document, in its line, and in
/// the run's exit code; a whole one changes nothing.
#[test]
fn c6_6_a_degraded_run_is_not_done_and_exits_1() {
    {
        let (_run, _entered) = own_run();
        assert!(!degraded());
        assert_eq!(exit_for(0), 0);
        let whole = Action::new("x", false, "Y");
        assert!(!whole.degraded);
        assert!(
            serde_json::to_value(&whole)
                .unwrap()
                .get("degraded")
                .is_none(),
            "a whole run's document has no such field"
        );
        assert!(!degraded(), "building an action marks nothing");
    }
    let (_run, _entered) = own_run();
    let part = Action::new("x", false, "Y").degraded();
    assert!(part.degraded);
    assert!(degraded(), "the run is marked");
    assert_eq!(exit_for(0), 1, "C6-6: a partial run exits 0");
    assert_eq!(exit_for(2), 2, "an exit code of the command stays");
    let text = done_line(&part);
    assert!(text.contains("done in part"), "{text}");
    assert!(!text.contains(": done\n"), "{text}");
    assert_eq!(serde_json::to_value(&part).unwrap()["degraded"], true);
}

/// X-AR3-NA4: "the credentials were refused" is the database layer's word for a 401 and a 403,
/// asked of the error; azctl matches no status number itself. Any other answer of the front, and a
/// failure to connect, keep the kinds they had.
#[test]
fn x_ar3_na4_only_a_401_or_403_of_the_database_is_denied() {
    use azlin_proto::hrana::HranaError;
    for (code, kind) in [
        (401, DENIED),
        (403, DENIED),
        (404, FAILED),
        (409, FAILED),
        (429, FAILED),
        (502, FAILED),
    ] {
        let e = anyhow::Error::new(HranaError::Http(code, "x".into()));
        assert_eq!(classify(&e).kind, kind, "{code}");
    }
    assert!(HranaError::Http(401, String::new()).refused_credentials());
    assert!(HranaError::Http(403, String::new()).refused_credentials());
    assert!(!HranaError::Http(404, String::new()).refused_credentials());
    assert!(!HranaError::Transport(String::new()).refused_credentials());
    let down = anyhow::Error::new(HranaError::Transport("connection refused".into()));
    assert_eq!(classify(&down).kind, UNREACHABLE);
}
