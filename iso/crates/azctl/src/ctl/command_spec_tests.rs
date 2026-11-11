//! The command table against the clap tree it describes, and the gate it stands for (ARCH28 RF26;
//! REVIEW28 C1-10, C1-TS7, C2-1).

use std::collections::{BTreeMap, BTreeSet};

use clap::CommandFactory;

use super::*;
use crate::ctx::Io;

/// Every path of the clap tree that runs something, with whether it takes `--dry-run`. A command
/// with subcommands runs too when it needs none (`build`, `repair`, `reports`, `pair`,
/// `approvers`).
fn clap_leaves() -> Vec<(String, bool)> {
    fn walk(cmd: &clap::Command, path: &str, out: &mut Vec<(String, bool)>) {
        let subs: Vec<&clap::Command> = cmd
            .get_subcommands()
            .filter(|c| c.get_name() != "help")
            .collect();
        let runs = subs.is_empty() || (!path.is_empty() && !cmd.is_subcommand_required_set());
        if runs {
            let dry = cmd
                .get_arguments()
                .any(|a| a.get_id().as_str() == "dry_run");
            out.push((path.to_string(), dry));
        }
        for s in subs {
            let p = if path.is_empty() {
                s.get_name().to_string()
            } else {
                format!("{path} {}", s.get_name())
            };
            walk(s, &p, out);
        }
    }
    let mut out = Vec::new();
    walk(&crate::ctl::Cli::command(), "", &mut out);
    out
}

/// C1-10, C1-TS7: every command of the clap tree has a row, and every row names a command (or a
/// typed action). The text window over `mod.rs` that stood for this checked seven arms by name
/// and passed after a variable was renamed.
#[test]
fn every_leaf_command_has_a_spec() {
    let leaves = clap_leaves();
    let paths: BTreeSet<&str> = leaves.iter().map(|(p, _)| p.as_str()).collect();
    let rows: BTreeSet<&str> = COMMANDS.iter().map(|c| c.path).collect();
    let missing: Vec<&&str> = paths.difference(&rows).collect();
    let extra: Vec<&&str> = rows.difference(&paths).collect();
    assert!(
        missing.is_empty(),
        "commands with no row in COMMANDS (ctl/command_spec.rs): {missing:?}"
    );
    assert!(extra.is_empty(), "rows that name no command: {extra:?}");
    assert_eq!(rows.len(), COMMANDS.len(), "a command has two rows");
}

/// The typed-only actions are not commands of the clap tree and do not repeat a row. They are rows
/// of every effect now (OPS-CMD-21): a typed read and a typed change of this computer name a row
/// too, so the driver, live and the lease follow from the table and not from a class the function
/// declares for itself.
#[test]
fn the_typed_only_actions_are_no_commands_and_no_repeats() {
    let paths: BTreeSet<String> = clap_leaves().into_iter().map(|(p, _)| p).collect();
    let mut seen = BTreeSet::new();
    for t in TYPED {
        assert!(
            !paths.contains(t.path),
            "{} is a command: its row is in COMMANDS",
            t.path
        );
        assert!(seen.insert(t.path), "{} twice", t.path);
    }
    // all five effects are there, and the ones that only read hold no lease
    assert!(TYPED.iter().any(|t| t.effect == Effect::Read));
    assert!(TYPED.iter().any(|t| t.effect == Effect::Local));
    assert!(TYPED.iter().any(|t| t.effect.changes()));
}

/// C1-10: a command that changes something outside this computer asks in live, and one that does
/// not never does. `bucket delete`, `node add`, `secrets add-recipient` and `site create` had no
/// guard; they have one by their row.
#[test]
fn what_changes_something_asks_in_live_and_what_does_not_never_does() {
    for c in COMMANDS.iter().chain(TYPED) {
        if c.effect.changes() {
            assert_ne!(
                c.live,
                Live::Never,
                "{}: it changes the environment and live asks nothing",
                c.path
            );
        } else {
            assert_eq!(
                c.live,
                Live::Never,
                "{}: it changes nothing of the environment and live asks",
                c.path
            );
            assert_eq!(c.lease, None, "{}: a read holds no lease", c.path);
        }
    }
    // the ones that ask without an audit row first are the two that bootstrap an environment, the
    // restore of a database, whose row comes after it (X-DELTA-OPS-CMD-7), the edit of the shared
    // store and the two probes that make a test bucket (X-DELTA-OPS-CMD-21)
    let asks: Vec<&str> = COMMANDS
        .iter()
        .filter(|c| c.live == Live::Ask)
        .map(|c| c.path)
        .collect();
    assert_eq!(
        asks,
        [
            "schema apply",
            "speed",
            "selftest",
            "secrets edit",
            "secrets set",
            "backup restore"
        ]
    );
}

/// The arms that ask by themselves are named, and are few: a new command is central by default.
#[test]
fn the_commands_that_ask_in_their_own_arm_are_listed() {
    let arms: Vec<&str> = COMMANDS
        .iter()
        .filter(|c| c.live == Live::Arm)
        .map(|c| c.path)
        .collect();
    assert_eq!(
        arms,
        [
            "key create",
            "creds",
            "node-config",
            "disk compact",
            "prices rates",
            "finance yearend",
            "cert setup",
            "image gc"
        ]
    );
}

/// A row says it answers an action document exactly when the command takes `--dry-run`: the plan
/// is the dry run, and a command without one has nothing to plan.
#[test]
fn a_plan_row_takes_dry_run_and_every_dry_run_command_is_a_plan_row() {
    let flags: BTreeMap<String, bool> = clap_leaves().into_iter().collect();
    for c in COMMANDS {
        let takes = flags.get(c.path).copied().unwrap_or(false);
        assert_eq!(
            c.doc == DocKind::Action,
            takes,
            "{}: the row says {:?}, the command {} --dry-run",
            c.path,
            c.doc,
            if takes { "takes" } else { "does not take" }
        );
    }
}

/// Commands that destroy something or spend money and have no `--dry-run` yet: each is a debt of
/// the rule that every paid or destructive command shows its plan first (AZCTL-JSON.md). The list
/// only shrinks.
const NO_PLAN: &[&str] = &[
    "backup restore",
    "bucket delete",
    "bucket sweep",
    "image gc",
    "voucher issue",
];

/// "Every paid or destructive command takes `--dry-run`": the ones that do not are the debt list.
#[test]
fn a_destructive_or_money_command_has_a_plan_or_is_on_the_debt_list() {
    for c in COMMANDS {
        let owes = matches!(c.effect, Effect::Destructive | Effect::Money)
            && c.doc == DocKind::Plain
            && !c.path.starts_with("dev ")
            && !c.path.starts_with("test ");
        assert_eq!(
            owes,
            NO_PLAN.contains(&c.path),
            "{}: it {} a plan and is {} the debt list",
            c.path,
            if owes { "has no" } else { "has" },
            if owes { "not on" } else { "on" }
        );
    }
    for p in NO_PLAN {
        assert!(spec_of(p).is_some(), "{p}: on the debt list, in no row");
    }
}

// ---- the gate ----------------------------------------------------------------------------------

fn spec(path: &str) -> &'static CommandSpec {
    spec_of(path).unwrap_or_else(|| panic!("no row {path}"))
}

/// Nothing is asked of a read, a plan, a change of this computer, or an environment that is not
/// live; and nothing is written to a database for them (none is configured here).
#[tokio::test]
async fn nothing_is_asked_of_a_read_a_plan_or_an_environment_that_is_not_live() {
    let cfg = CtlConfig::default();
    let change = spec("bucket delete");
    let passed = [
        admit(&cfg, "live", change, false, true)
            .await
            .expect("a plan in live asks nothing"),
        admit(&cfg, "trial", change, false, false)
            .await
            .expect("the trial environment asks nothing"),
        admit(&cfg, "live", spec("status"), false, false)
            .await
            .expect("a read in live asks nothing"),
        admit(&cfg, "live", spec("config set"), false, false)
            .await
            .expect("a change of this computer asks nothing"),
    ];
    assert_eq!(passed.len(), 4);
}

/// C1-10, C2-1: a change in live whose audit row cannot be written does not run. No control
/// database is configured for live in this run, so the row cannot be written, and `--yes` has
/// answered the question: only the trail stops it.
#[tokio::test]
async fn a_live_change_whose_audit_row_cannot_be_written_is_refused_before_it_runs() {
    let cfg = CtlConfig::default();
    for command in [
        "bucket delete",
        "secrets add-recipient",
        "node add",
        "site create",
    ] {
        let e = admit(&cfg, "live", spec(command), true, false)
            .await
            .expect_err(command);
        assert!(
            matches!(out::kind_of(&e), out::NOT_CONFIGURED | out::REFUSED),
            "{command}: {e:#}"
        );
    }
}

/// Under `--json` nobody answers: a change in live without `--yes` is `needs_confirmation`, before
/// any database is looked at.
#[tokio::test]
async fn a_live_change_without_yes_under_json_needs_confirmation() {
    let (_run, _entered) = crate::ctx::begin(Io::new(std::io::sink(), std::io::sink()));
    out::set_json(true);
    let e = admit(
        &CtlConfig::default(),
        "live",
        spec("bucket delete"),
        false,
        false,
    )
    .await
    .expect_err("nobody can answer");
    assert_eq!(out::kind_of(&e), out::NEEDS_CONFIRMATION, "{e:#}");
}

/// A typed call takes its gate from the table (C2-1): an action with no row does not run, and a
/// live change needs its audit row.
#[tokio::test]
async fn a_typed_call_takes_its_gate_from_the_table() {
    let cfg = CtlConfig::default();
    let e = admit_typed(&cfg, "live", "golive launch-everything", false)
        .await
        .expect_err("no row");
    assert_eq!(out::kind_of(&e), out::REFUSED, "{e:#}");
    // the window showed the plan and the person confirmed: no question, but the trail
    let e = admit_typed(&cfg, "live", "golive worker deploy", false)
        .await
        .expect_err("no database for live here");
    assert!(
        matches!(out::kind_of(&e), out::NOT_CONFIGURED | out::REFUSED),
        "{e:#}"
    );
    // its plan writes nothing
    let _plan = admit_typed(&cfg, "live", "golive worker deploy", true)
        .await
        .expect("a plan");
}

/// An arm that still guards itself does not ask again once the table's gate was passed for the
/// same environment; another environment is asked.
#[test]
fn an_arm_that_guards_itself_does_not_ask_twice() {
    let (_run, _entered) = crate::ctx::begin(Io::new(std::io::sink(), std::io::sink()));
    assert!(!was_admitted("live"));
    note_admitted("live");
    assert!(was_admitted("live"));
    assert!(
        !was_admitted("trial"),
        "another environment is another gate"
    );
}

/// `--dry-run` of the leaf, whatever the depth of the command.
#[test]
fn a_plan_is_read_from_the_dry_run_flag_of_the_leaf() {
    let cmd = crate::ctl::Cli::command();
    let with = cmd
        .clone()
        .try_get_matches_from(["azctl", "lb", "sync", "--dry-run"])
        .expect("parses");
    assert!(plan_asked(&with));
    let without = cmd
        .try_get_matches_from(["azctl", "lb", "sync"])
        .expect("parses");
    assert!(!plan_asked(&without));
}

// ---- the typed calls (REVIEW28 C2-1, X-DELTA-OPS-CMD-21) --------------------------------------------

/// The call a typed function of `api.rs` / `api_golive.rs` makes: the one, which names a row.
const CALL: &str = "call";

/// Functions that take an `io` and delegate to a sibling that calls.
const DELEGATES: [&str; 1] = ["approver_remove"];

/// What the functions of one typed source say: per function, the row it names (the string literal
/// in the third argument of `call(io, env, "<row>", ..)`), the strings of the helpers that choose
/// the row (`approver_edit_action`), and the identifiers the function calls.
struct Typed {
    /// `(file, function, the row literal)`.
    calls: Vec<(String, String, String)>,
    /// The rows the approver helpers return.
    helper_rows: BTreeSet<String>,
    /// The functions the scan saw that make a typed call.
    functions: usize,
    /// Per function that makes a typed call: its row (none when a helper chooses it) and the
    /// library functions it calls as `super::<path>(..)`.
    callees: Vec<(String, Option<String>, BTreeSet<String>)>,
}

/// Reads the typed sources as the lexer sees them, not as text, and checks the shape every typed
/// function has: only `call` reaches the unaudited call (once), no other function reaches it, a
/// function makes at most one typed call, and one that takes an `Io` calls, begins its run itself
/// (pairing a phone, the local report) or delegates to a sibling that calls.
fn scan_typed(sources: &[(&str, &str)]) -> Typed {
    use azlin_proto::pins::source::{items, lex, without_tests, Tok};

    let mut seen = Typed {
        calls: Vec::new(),
        helper_rows: BTreeSet::new(),
        functions: 0,
        callees: Vec::new(),
    };
    for (file, src) in sources {
        let toks = without_tests(&lex(src));
        for item in items(&toks) {
            let t = &item.toks;
            let calls = |name: &str| {
                t.windows(2)
                    .filter(|w| w[0].is_ident(name) && w[1].is_punct('('))
                    .count()
            };
            let at = format!("{file}: {}", item.name);
            // `call`, and only it, calls the unaudited one
            if item.name == CALL {
                assert_eq!(calls("call_unaudited"), 1, "{at}");
                continue;
            }
            assert_eq!(calls("call_unaudited"), 0, "{at} calls the unaudited call");
            let own = calls(CALL);
            assert!(own <= 1, "{at} makes {own} typed calls");
            let takes_io = t
                .windows(3)
                .any(|w| w[0].is_ident("io") && w[1].is_punct(':') && w[2].is_ident("Io"));
            let begins = t.windows(4).any(|w| {
                w[0].is_ident("begin")
                    && w[1].is_punct('(')
                    && w[2].is_ident("io")
                    && w[3].is_punct(')')
            });
            if takes_io {
                assert!(
                    own == 1 || begins || DELEGATES.contains(&item.name.as_str()),
                    "{at} takes an Io and makes no typed call"
                );
            }
            seen.functions += own;
            // `call(io, env, "<row>", ..)`: the row is the third argument
            let mut row = None;
            for w in t.windows(8) {
                if w[0].is_ident(CALL) && w[1].is_punct('(') {
                    if let Tok::Str(a) = &w[6] {
                        row = Some(a.clone());
                        seen.calls
                            .push((file.to_string(), item.name.clone(), a.clone()));
                    }
                }
            }
            if own == 1 {
                // the library functions it calls: `super::<module>::<function>(`
                let mut callees = BTreeSet::new();
                let mut i = 0;
                while i < t.len() {
                    if !t[i].is_ident("super") {
                        i += 1;
                        continue;
                    }
                    let (mut path, mut j) = (Vec::new(), i + 1);
                    while j + 2 < t.len() && t[j].is_punct(':') && t[j + 1].is_punct(':') {
                        match t[j + 2].ident() {
                            Some(name) => path.push(name.to_string()),
                            None => break,
                        }
                        j += 3;
                    }
                    if !path.is_empty() && t.get(j).is_some_and(|x| x.is_punct('(')) {
                        callees.insert(path.join("::"));
                    }
                    i = j.max(i + 1);
                }
                seen.callees.push((item.name.clone(), row, callees));
            }
            // the rows the approver helpers return
            if item.name.starts_with("approver_") && item.name.ends_with("_action") {
                seen.helper_rows.extend(item.strings().map(str::to_string));
            }
        }
    }
    seen
}

/// C2-1, OPS-CMD-21: a typed function that changes something wrote no audit row in live, where the
/// command line writes one first (`map apply`, a worker Deploy, a Restore from the window left
/// none); and 30 of them declared "local" for themselves at a call that passed nothing. Now every
/// typed function makes the one `call` and names a row of the table (a command's, or a typed-only
/// one), whatever it does: the row says what it does. The unaudited call is reached through `call`
/// and nowhere else, so a new function cannot compile its way around the question, and a typed-only
/// row nobody calls is a row left behind.
#[test]
fn every_typed_function_names_a_row_of_the_table() {
    let seen = scan_typed(&[
        ("api.rs", include_str!("api.rs")),
        ("api_golive.rs", include_str!("api_golive.rs")),
    ]);
    assert!(
        seen.functions > 70,
        "the scan saw only {} typed calls",
        seen.functions
    );
    let mut rows: BTreeSet<&str> = seen.calls.iter().map(|c| c.2.as_str()).collect();
    rows.extend(seen.helper_rows.iter().map(String::as_str));
    assert!(rows.len() > 60, "the scan saw only {rows:?}");
    for row in &rows {
        assert!(
            spec_of(row).is_some(),
            "`call` names `{row}`: no row of the command table has that path"
        );
    }
    // a typed-only row is used by a call
    for t in TYPED {
        assert!(
            rows.contains(t.path),
            "the typed-only row `{}` is named by no `call`",
            t.path
        );
    }
    // the rows of the approver helpers are changes
    for a in &seen.helper_rows {
        assert!(
            spec_of(a).is_some_and(|s| s.effect.changes()),
            "the approver helper names `{a}`: no changing row"
        );
    }
}

/// The library functions a typed function of a read or a local row may share with a changing one:
/// they only read (a database handle, the newest export on this computer, an error value).
const SHARED_READ_HELPERS: [&str; 5] = [
    "backup::newest_here",
    "ctl_for",
    "env::Env::of",
    "ops_for",
    "out::err",
];

/// The library functions that a typed function of a read or a local row calls and a typed function
/// of a changing row calls as well, except the shared read helpers: a changing function behind a row
/// that says it changes nothing (the 30 `call_local` sites declared their own class, and
/// `golive_cash_key` made a key in the shared store). A row chosen by a helper is a change.
fn misfiled(seen: &Typed) -> Vec<String> {
    let changes = |row: &Option<String>| {
        row.as_deref()
            .and_then(spec_of)
            .is_none_or(|spec| spec.effect.changes())
    };
    let mut wrong = Vec::new();
    for (changer, row, callees) in seen.callees.iter().filter(|c| changes(&c.1)) {
        let _ = row;
        for (light, light_row, light_callees) in seen.callees.iter().filter(|c| !changes(&c.1)) {
            for shared in callees.intersection(light_callees) {
                if !SHARED_READ_HELPERS.contains(&shared.as_str()) {
                    wrong.push(format!(
                        "`{shared}` is called by `{changer}` (a change) and by `{light}` (row {light_row:?}): a changing library function behind a row that says it changes nothing, or a read helper to list in SHARED_READ_HELPERS"
                    ));
                }
            }
        }
    }
    wrong
}

/// X-DELTA-OPS-CMD-21: the class of a typed call is the row's, and the row is checked against what
/// the function does. No function of a read or a local row calls a library function that a changing
/// row's function calls too, but the shared read helpers; the gate is derived from the sources, so
/// a new function behind a wrong row is found without a list of changing functions to keep.
#[test]
fn x_delta_ops_cmd_21_a_read_or_local_typed_call_calls_no_function_a_changing_one_calls() {
    let seen = scan_typed(&[
        ("api.rs", include_str!("api.rs")),
        ("api_golive.rs", include_str!("api_golive.rs")),
    ]);
    assert!(
        seen.callees.len() > 70,
        "the scan saw only {} functions",
        seen.callees.len()
    );
    let wrong = misfiled(&seen);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // the helpers are called by both kinds today: a stale entry would let a changer through
    for helper in SHARED_READ_HELPERS {
        let by = |changing: bool| {
            seen.callees.iter().any(|(_, row, callees)| {
                let is_change = row
                    .as_deref()
                    .and_then(spec_of)
                    .is_none_or(|spec| spec.effect.changes());
                is_change == changing && callees.contains(helper)
            })
        };
        assert!(
            by(true) && by(false),
            "`{helper}` is not shared by a changing and a light function any more: delete it from SHARED_READ_HELPERS"
        );
    }
}

/// The gate's own proof (a planted violation): a function of a read row that calls the library
/// function a changing row's function calls is found, and a shared read helper is not.
#[test]
fn x_delta_ops_cmd_21_the_misfiled_gate_finds_a_planted_change_behind_a_read_row() {
    let src = "\
        pub fn status(io: Io, env: Option<&str>) -> R { call(io, env, \"status\", false, |c, e, _| async move { let ctl = super::ctl_for(&c, &e).await?; super::alerts::silence_add(&ctl).await }) }\n\
        pub fn silence_add(io: Io, env: Option<&str>) -> R { call(io, env, \"alerts silence add\", false, |c, e, _| async move { let ctl = super::ctl_for(&c, &e).await?; super::alerts::silence_add(&ctl).await }) }\n\
        fn call() { call_unaudited(a) }\n";
    let seen = scan_typed(&[("x.rs", src)]);
    let wrong = misfiled(&seen);
    assert_eq!(wrong.len(), 1, "{wrong:?}");
    assert!(
        wrong[0].contains("alerts::silence_add") && wrong[0].contains("`status`"),
        "{wrong:?}"
    );
    // the same function behind its own row is fine
    let honest = src.replace("\"status\"", "\"alerts silence add\"");
    assert!(misfiled(&scan_typed(&[("x.rs", &honest)])).is_empty());
}

/// OPS-CMD-21, the scanner's own proof: a function that calls the unaudited call, makes two typed
/// calls, or takes an `Io` and calls nothing is refused, and a well-formed one is read.
#[test]
fn ops_cmd_21_the_typed_scanner_refuses_a_function_that_skips_the_one_call() {
    let ok =
        "pub fn status(io: Io, env: Option<&str>) -> R { call(io, env, \"status\", false, f) }\n\
              fn call() { call_unaudited(a) }\n";
    let seen = scan_typed(&[("x.rs", ok)]);
    assert_eq!(
        seen.calls,
        [(
            "x.rs".to_string(),
            "status".to_string(),
            "status".to_string()
        )]
    );
    for (bad, why) in [
        (
            "pub fn a(io: Io) -> R { call_unaudited(io, f) }\nfn call() { call_unaudited(a) }\n",
            "calls the unaudited call",
        ),
        (
            "pub fn a(io: Io) -> R { call(io, None, \"status\", false, f); call(io, None, \"status\", false, g) }\nfn call() { call_unaudited(a) }\n",
            "makes 2 typed calls",
        ),
        (
            "pub fn a(io: Io) -> R { other(io) }\nfn call() { call_unaudited(a) }\n",
            "makes no typed call",
        ),
    ] {
        let caught = std::panic::catch_unwind(|| {
            scan_typed(&[("x.rs", bad)]);
        });
        let payload = caught
            .err()
            .unwrap_or_else(|| panic!("the scanner accepted a function that {why}"));
        let said = payload.downcast_ref::<String>().cloned().unwrap_or_default();
        assert!(said.contains(why), "{why}: {said}");
    }
}

/// X-DELTA-OPS-CMD-7: `backup restore` is asked in live and writes no audit row first: its row is
/// written after the restore, on the trail the restore brought back (`backup::restore_recorded`).
/// Written first it was the first row of an empty trail, a database without tables could not take
/// it, and the restored row of the same id replaced it.
#[test]
fn x_delta_ops_cmd_7_the_restore_asks_and_writes_its_audit_row_after_the_restore() {
    let row = spec_of("backup restore").expect("the row");
    assert_eq!(row.effect, Effect::Destructive);
    assert_eq!(
        row.live,
        Live::Ask,
        "an audit row before the restore is overwritten by it, and a new database cannot take one"
    );
    assert_eq!(row.lease, Some("restore"));
}

/// OPS-CMD-21: what a typed call does comes from its ROW, not from a class the function declares:
/// the driver drops a read and nothing else when a run is stopped, and a plan is a read. A call with
/// no row is a change (refused inside, and not dropped on the way).
#[test]
fn ops_cmd_21_a_typed_call_takes_its_effect_from_the_row() {
    for (action, effect) in [
        ("status", Effect::Read),
        ("setup status", Effect::Read),
        ("config set", Effect::Local),
        ("golive save-media", Effect::Local),
        ("profile register", Effect::Change),
        ("setup turso-create", Effect::Change),
        ("golive cash-key", Effect::Change),
        ("node provision", Effect::Destructive),
        ("payments refund", Effect::Money),
        ("golive launch-everything", Effect::Change),
    ] {
        assert_eq!(effect_of(action, false), effect, "{action}");
        if spec_of(action).is_some() {
            assert_eq!(
                effect_of(action, true),
                Effect::Read,
                "{action}: a plan reads"
            );
        } else {
            assert_eq!(effect_of(action, true), Effect::Change, "{action}: no row");
        }
    }
    // the rows that used to be `call_local` and are not local at all
    for action in ["setup turso-create", "golive cash-key"] {
        let row = spec(action);
        assert!(row.effect.changes(), "{action} changes the environment");
        assert!(
            !row.effect.droppable(),
            "{action} is never dropped by a Stop"
        );
    }
}

// ---- X-DELTA-OPS-CMD-21: the rows say what the commands do ---------------------------------------------

/// `speed` and `selftest` make a test bucket (a control-database row) and issue a read-write
/// credential, and they were `read` rows: in live they asked nothing and wrote nothing. They are
/// changes now, asked in live, and (as changes) not dropped by a Stop at an await.
#[test]
fn x_delta_ops_cmd_21_speed_and_selftest_are_changes_that_live_asks_for() {
    for command in ["speed", "selftest"] {
        let row = spec(command);
        assert_eq!(row.effect, Effect::Change, "{command}");
        assert_eq!(row.live, Live::Ask, "{command}");
    }
    assert_eq!(spec("secrets edit").effect, Effect::Change);
    assert_eq!(spec("secrets edit").live, Live::Ask);
}

/// The CLI's gate with the arguments a person typed: `args` after the program name, `env` as
/// `--env` gave it, in a run whose configuration is in a folder of its own.
async fn gate_of(args: &[&str], env: Option<&str>, yes: bool) -> anyhow::Result<()> {
    let dir = tempfile::tempdir().unwrap();
    // a debug build refuses live's secrets in the test keychain file unless it has a passphrase
    // of its own (`keychain::backend_for`): the run is given one, as api_tests' runs are
    let (_run, _entered) = crate::ctx::begin(
        Io::new(std::io::sink(), std::io::sink())
            .with_var("AZLIN_CONFIG_DIR", dir.path().join("config"))
            .with_var("AZLIN_KEYCHAIN", "file")
            .with_var("AZLIN_KEYCHAIN_PASSPHRASE", "a passphrase of the test"),
    );
    out::set_json(true);
    let mut argv = vec!["azctl"];
    argv.extend(args);
    let matches = crate::ctl::Cli::command()
        .try_get_matches_from(argv)
        .expect("parses");
    admit_cli(&matches, &env.map(str::to_string), yes).await
}

/// X-DELTA-OPS-CMD-21: `secrets set live/token-server.control_token X` under the default
/// environment (trial) asked nothing and wrote no row, and `secrets edit live/..` re-encrypted and
/// pushed with no gate: the environment came from `--env` and the path from the argument. The
/// folder of the path is the environment now: live asks (nobody can answer under --json), `--yes`
/// answers it, a `--env` that names another environment is refused, a spelling that is no
/// environment is refused (`Live/` is the live folder on a case-insensitive disk), and a trial
/// secret under the default environment asks nothing.
#[tokio::test]
async fn x_delta_ops_cmd_21_a_secret_path_decides_the_environment_of_its_gate() {
    for (command, path) in [
        ("set", "live/token-server.control_token"),
        ("edit", "live/token-server"),
    ] {
        let args: Vec<&str> = if command == "set" {
            vec!["secrets", "set", path, "x"]
        } else {
            vec!["secrets", "edit", path]
        };
        let e = gate_of(&args, None, false)
            .await
            .expect_err("a live secret under the default environment asks");
        assert_eq!(
            out::kind_of(&e),
            out::NEEDS_CONFIRMATION,
            "{command}: {e:#}"
        );
        gate_of(&args, None, true)
            .await
            .unwrap_or_else(|e| panic!("{command}: --yes answers the question: {e:#}"));
        gate_of(&args, Some("live"), true)
            .await
            .unwrap_or_else(|e| panic!("{command}: --env live agrees with the path: {e:#}"));
        let e = gate_of(&args, Some("trial"), true)
            .await
            .expect_err("--env trial against a live path");
        assert_eq!(out::kind_of(&e), out::USAGE, "{command}: {e:#}");
        assert!(
            format!("{e:#}").contains("live") && format!("{e:#}").contains("--env"),
            "{command}: {e:#}"
        );
    }
    let e = gate_of(
        &["secrets", "set", "Live/token-server.control_token", "x"],
        None,
        true,
    )
    .await
    .expect_err("a spelling of live that is no environment");
    assert_eq!(out::kind_of(&e), out::USAGE, "{e:#}");
    gate_of(
        &["secrets", "set", "trial/cloudflare.token", "x"],
        None,
        false,
    )
    .await
    .expect("a trial secret under the default environment asks nothing");
    // a path with no folder keeps the environment of `--env`
    let e = gate_of(
        &["secrets", "set", "cloudflare.token", "x"],
        Some("live"),
        false,
    )
    .await
    .expect_err("--env live asks");
    assert_eq!(out::kind_of(&e), out::NEEDS_CONFIRMATION, "{e:#}");
}

/// X-DELTA-OPS-CMD-21: `speed` and `selftest` in live ask (the GUI's Network and Self-test pages run
/// them as fetches: in live they need the page's own confirmation and `--yes` now).
#[tokio::test]
async fn x_delta_ops_cmd_21_speed_and_selftest_ask_in_live_and_nothing_elsewhere() {
    for command in ["speed", "selftest"] {
        let e = gate_of(&[command], Some("live"), false)
            .await
            .expect_err("live asks");
        assert_eq!(
            out::kind_of(&e),
            out::NEEDS_CONFIRMATION,
            "{command}: {e:#}"
        );
        gate_of(&[command], Some("trial"), false)
            .await
            .unwrap_or_else(|e| panic!("{command} in trial asks nothing: {e:#}"));
    }
}

// ---- the arms that still guard themselves ----------------------------------------------------------

use azlin_proto::pins::gate::{Allow, Gate, Needle, Root};

const ARM_GUARD: &str = "live_guard(&cfg";
const ARM_GUARD_UNLESS: &str = "live_guard_unless(&cfg";

const STILL_GUARDS: &str = "an arm of `run()` that asked by itself before the table did; the table asks first now (`admit_cli`) and this call finds the run admitted. Delete it with the arm's row checked against its form (a `Live::Arm` row, `backup restore --into-env` and the arms that branch before the guard keep theirs) and lower this count";

/// RF26: the table asks in live before an arm runs, so a new arm does not ask by itself. The arms
/// that still do are counted and only fall; the ones whose row is `Live::Arm` (they decide by their
/// arguments), `backup restore --into-env` (it guards another environment than `--env`) and the
/// arms that return before their guard stay.
#[test]
fn no_new_arm_guards_itself_by_hand() {
    Gate {
        name: "live_guard in an arm",
        roots: &[Root {
            dir: "iso/crates/azctl/src",
            min_files: 100,
        }],
        needles: vec![
            Needle::text(
                ARM_GUARD,
                &["            live_guard(&cfg, &e, yes).await?;"],
                &["async fn live_guard(cfg: &CtlConfig, env: &str, yes: bool)"],
            ),
            Needle::text(
                ARM_GUARD_UNLESS,
                &["            live_guard_unless(&cfg, dry_run, &e, yes).await?;"],
                &["async fn live_guard_unless(cfg: &CtlConfig, dry_run: bool)"],
            ),
        ],
        allows: &[
            // 14: `backup restore --into-env` no longer guards itself by hand (it asks, and writes its
            // audit row after the restore: X-DELTA-OPS-CMD-7), 15 before
            Allow::exactly(
                "iso/crates/azctl/src/ctl/mod.rs",
                ARM_GUARD,
                14,
                STILL_GUARDS,
            ),
            Allow::exactly(
                "iso/crates/azctl/src/ctl/mod.rs",
                ARM_GUARD_UNLESS,
                73,
                STILL_GUARDS,
            ),
        ],
    }
    .run();
}
