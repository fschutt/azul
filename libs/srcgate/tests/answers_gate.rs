//! Gates: what a job of an app came to is heard.
//!
//! A "Save as" has three ends - saved, cancelled, failed - and an app hears which.
//! `FileDialog::save_bytes` answers `false` for a person who closed the dialog and for a disk that is full. Eleven places told a person
//! who had cancelled that something was not saved, or said nothing when the file was not there. The apps ask through
//! `azul_appkit::share::save_as`, whose answer is a `CopyAnswer`; this gate keeps the call out of them.
//!
//! AzWorkspace counts the jobs that its window waits for (`Ws::running`): one too many and every button stays grey, one too few and the
//! window closes over work that runs. Eight places counted by hand, each with a correction for the others. `ws_claims.rs` counts now,
//! with a claim that ends with its thread; this gate keeps the hands off.
//!
//! Comments, strings and test items are not read.

use azul_srcgate::{idents, Allow, Budget, Gate, Located, Orphans, Root, Rule};

const ROOTS: &[Root] = &[
    Root { dir: "apps", min_files: 150 },
    Root { dir: "libs", min_files: 250 },
];

fn rules() -> Vec<Rule> {
    vec![Rule::new(
        "save-bytes",
        |t| idents(t, "save_bytes"),
        &[
            "if FileDialog::save_bytes(name, mime, bytes) { said(); }",
            "let saved = azul::dialog::FileDialog::save_bytes(name, mime, bytes);",
            "let save = FileDialog::save_bytes;",
        ],
        &[
            "azul_appkit::share::save_as(app, name, mime, bytes, |app, info, answer| Update::DoNothing);",
            "// FileDialog::save_bytes(name, mime, bytes)",
            "let op = \"save_bytes\";",
        ],
    )]
}

#[test]
fn no_app_saves_a_file_without_hearing_what_came_of_it() {
    Gate {
        name: "no app calls `FileDialog::save_bytes`: `azul_appkit::share::save_as` tells saved, cancelled and failed apart",
        roots: ROOTS,
        rules: rules(),
        budget: Budget(&[]),
        orphans: Orphans::Ignore,
    }
    .run();
}

/// Every write of `X.running` for a workspace `X`: an assignment, a sum, a `&mut`. A flag of the same name (`= true`, `= !broken`) is
/// none, and neither is a comparison.
fn counted_by_hand(t: &[Located]) -> Vec<usize> {
    let is = |at: Option<usize>, c: char| at.and_then(|at| t.get(at)).is_some_and(|x| x.tok.is_punct(c));
    let named = |at: Option<usize>, names: &[&str]| at.and_then(|at| t.get(at)).is_some_and(|x| names.iter().any(|name| x.tok.is_ident(name)));
    let mut lines = Vec::new();
    for (i, x) in t.iter().enumerate() {
        let of_a_workspace = x.tok.is_ident("running") && is(i.checked_sub(1), '.') && named(i.checked_sub(2), &["ws", "self", "next"]);
        if !of_a_workspace {
            continue;
        }
        let sum = (is(Some(i + 1), '+') || is(Some(i + 1), '-')) && is(Some(i + 2), '=');
        let set = is(Some(i + 1), '=') && !is(Some(i + 2), '=') && !is(Some(i + 2), '>');
        let flag = named(Some(i + 2), &["true", "false"]) || is(Some(i + 2), '!');
        let lent = named(i.checked_sub(3), &["mut"]) && is(i.checked_sub(4), '&');
        if sum || (set && !flag) || lent {
            lines.push(x.line);
        }
    }
    lines
}

const COUNTED: &[Allow] = &[
    Allow::exactly(
        "apps/workspace/src/ws_claims.rs",
        "running",
        6,
        "the claims themselves: one more, one less, the count before and after an answer, the count of the claims, a workspace that takes over",
    ),
    Allow::exactly("apps/workspace/src/ws_e2e_fleet.rs", "running", 1, "a picture of the page while an update runs: no job is behind it"),
];

#[test]
fn only_the_claims_count_what_the_window_waits_for() {
    Gate {
        name: "AzWorkspace: nobody but `ws_claims.rs` writes `Ws::running`: `waits_for`, `waits_for_all`, `one_less`, `uncounted`, `recount`",
        roots: &[Root { dir: "apps/workspace/src", min_files: 60 }],
        rules: vec![Rule::new(
            "running",
            counted_by_hand,
            &[
                "ws.running += 1;",
                "ws.running -= 1;",
                "m.ws.running = ws.running.saturating_sub(1);",
                "self.running = before;",
                "let was = std::mem::replace(&mut ws.running, 0);",
            ],
            &[
                "if ws.running == 0 { free(); }",
                "let busy = ws.running > 0;",
                "self.running = false;",
                "self.running = !broken;",
                "ui.running.insert(host);",
                "match on { _ if ws.running => 1, _ => 2 };",
                "// ws.running += 1;",
            ],
        )],
        budget: Budget(COUNTED),
        orphans: Orphans::Ignore,
    }
    .run();
}
