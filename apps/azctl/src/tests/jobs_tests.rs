//! The job book without a window: what two jobs may not do at once, what stopping and quitting
//! ask, how a stopped job ended (REVIEW28 A1-1 to A1-4, A1-19, X-AR4-31; ARCH28 RF31).

use std::time::{Duration, Instant};

use super::*;
use crate::{
    actions::{ActionKind, ActionRequest},
    recovery::RecoveryStep,
    runner::{gives_up, Answer},
};

fn words(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

fn submit(label: &str) -> Purpose {
    Purpose::Submit {
        label: label.to_string(),
    }
}

fn run_of(kind: ActionKind, args: &[&str]) -> Purpose {
    Purpose::Run(ActionRequest {
        kind,
        args: words(args),
    })
}

fn plan_of(kind: ActionKind, args: &[&str]) -> Purpose {
    Purpose::Plan(ActionRequest {
        kind,
        args: words(args),
    })
}

/// A job in the book.
fn entry(
    id: u64,
    purpose: &Purpose,
    args: &[&str],
    env: &str,
    label: &str,
    stopping: bool,
) -> Entry {
    Entry {
        id,
        effect: purpose.effect(),
        flight: flight_of(purpose, &words(args), Some(env)),
        label: label.to_string(),
        stopping,
    }
}

/// A1-2 and A1-19: a job is a read or a change, and every purpose says which.
#[test]
fn every_purpose_says_whether_it_changes_something() {
    let fetch = Purpose::Fetch {
        key: "status".to_string(),
    };
    assert_eq!(fetch.effect(), Effect::Read);
    assert_eq!(Purpose::Follow.effect(), Effect::Read);
    assert_eq!(
        plan_of(ActionKind::BlockOrder, &["block", "order"]).effect(),
        Effect::Read
    );
    assert_eq!(
        run_of(ActionKind::BlockOrder, &["block", "order"]).effect(),
        Effect::Change
    );
    assert_eq!(submit("reports add").effect(), Effect::Change);
    assert!(!fetch.changes());
    assert!(submit("reports add").changes());
}

/// The gate of the work order: `Purpose::effect` is a `match` over every variant and no
/// wildcard stands in for one, so a new purpose does not compile until it says whether it
/// changes anything. The text of the function (its comments left out) is looked at, not the file.
#[test]
fn the_effect_of_a_purpose_is_matched_without_a_wildcard() {
    let source = include_str!("../jobs.rs");
    let start = source
        .find("pub fn effect(&self)")
        .expect("Purpose::effect");
    let body: String = source[start..]
        .lines()
        .take_while(|l| !l.starts_with("    }"))
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(body.contains("Purpose::Fetch"), "{body}");
    assert!(body.contains("Purpose::Run"), "{body}");
    assert!(
        !body.contains("_ =>"),
        "a wildcard stands for a purpose: {body}"
    );
    assert!(!body.contains("else"), "{body}");
}

/// A1-3 and X-AR4-31: the Cloudflare form's saves, the Payments rows' and the Setup page's all write
/// the secrets store; a second write while one is in flight waits instead of reading the file
/// the first is about to replace (a lost update). Red on the old code: no admission existed.
#[test]
fn a_second_change_on_one_secrets_file_waits() {
    // the Cloudflare form's three saves, as three jobs of one flight (A1-3)
    let first = submit("golive secret-set");
    let first_args = ["golive", "secret-set", "cloudflare.token"];
    let book = JobBook::new(vec![entry(
        1,
        &first,
        &first_args,
        "trial",
        "Store a secret",
        false,
    )]);
    for (purpose, args) in [
        (
            submit("golive secret-set"),
            &["golive", "secret-set", "cloudflare.zone_id"][..],
        ),
        (
            submit("golive secrets-set"),
            &["golive", "secrets-set", "cloudflare"][..],
        ),
        (submit("setup secrets-set"), &["setup", "secrets-set"][..]),
        (
            submit("setup secret-set"),
            &["setup", "secret-set", "--key", "token-server.x"][..],
        ),
    ] {
        let flight = flight_of(&purpose, &words(args), Some("trial"));
        assert_eq!(
            book.admit(flight.as_ref()),
            Admit::Busy("Store a secret".to_string()),
            "{args:?} writes the same store"
        );
    }
    // another environment has its own store
    let live = flight_of(
        &submit("golive secret-set"),
        &words(&first_args),
        Some("live"),
    );
    assert_eq!(book.admit(live.as_ref()), Admit::Go);
    // a read goes whatever runs
    assert_eq!(book.admit(None), Admit::Go);
    // once it ended, the next one goes
    assert_eq!(
        JobBook::default().admit(flight_of(&first, &words(&first_args), Some("trial")).as_ref()),
        Admit::Go
    );
}

/// A stopping change still holds its flight: it is doing its step (A1-2), so the same action is
/// neither planned nor run again (A1-19).
/// A1-19 and A1-2: nothing marked a paid action as running (a second Plan and Confirm ordered
/// twice) and a stopped change left the window while its command went on.
#[test]
fn a_change_in_flight_holds_its_flight_while_it_stops_and_its_plan_waits() {
    let order = run_of(ActionKind::BlockOrder, &["block", "order", "--count", "2"]);
    let args = ["block", "order", "--count", "2", "--yes"];
    let book = JobBook::new(vec![entry(7, &order, &args, "live", "Order servers", true)]);
    // the plan of the same action waits, whatever its form says
    let plan = plan_of(ActionKind::BlockOrder, &["block", "order", "--count", "1"]);
    let plan_flight = flight_of(
        &plan,
        &words(&["block", "order", "--count", "1", "--dry-run"]),
        Some("live"),
    );
    assert_eq!(
        book.admit(plan_flight.as_ref()),
        Admit::Busy("Order servers".to_string())
    );
    // so does the run
    let again = flight_of(&order, &words(&args), Some("live"));
    assert_eq!(
        book.admit(again.as_ref()),
        Admit::Busy("Order servers".to_string())
    );
    // another environment, another command, another server: not the same thing
    let trial = flight_of(&order, &words(&args), Some("trial"));
    assert_eq!(book.admit(trial.as_ref()), Admit::Go);
    let other = flight_of(
        &submit("repair now"),
        &words(&["repair", "now"]),
        Some("live"),
    );
    assert_eq!(book.admit(other.as_ref()), Admit::Go);
    // a plan in flight holds nothing: only a change does
    let planning = JobBook::new(vec![entry(
        8,
        &plan,
        &["block", "order", "--dry-run"],
        "live",
        "Planning",
        false,
    )]);
    assert_eq!(planning.admit(again.as_ref()), Admit::Go);
}

/// X-AR4-31: which commands are "the same thing" (one flight): by server, by draft, by call.
#[test]
fn a_node_is_one_thing_by_its_server_and_the_map_draft_is_one_thing_per_environment() {
    let provision = |server: &str| {
        flight_of_words(
            &words(&["node", "provision", server, "--block", "b1", "--slot", "1"]),
            Some("trial"),
        )
    };
    assert_eq!(provision("srv1"), provision("srv1"));
    assert_ne!(
        provision("srv1"),
        provision("srv2"),
        "two servers provision side by side"
    );
    let map = |args: &[&str], env: &str| flight_of_words(&words(args), Some(env));
    let apply = map(&["map", "apply", "--draft-hash", "h", "--yes"], "trial");
    assert_eq!(
        apply,
        map(&["server", "drain", "3", "--dry-run"], "trial"),
        "a step on the draft waits for the publish"
    );
    assert_eq!(apply, map(&["disk", "replace", "SN1"], "trial"));
    assert_ne!(apply, map(&["map", "apply", "--yes"], "live"));
    // a go-live call is one thing per call, whatever it was given
    assert_eq!(
        flight_of_words(
            &words(&["golive", "worker-deploy", "watcher", "/a", "--yes"]),
            Some("trial")
        ),
        flight_of_words(
            &words(&["golive", "worker-deploy", "token-server", "/b", "--dry-run"]),
            Some("trial")
        ),
    );
    assert_ne!(
        flight_of_words(
            &words(&["golive", "worker-deploy", "watcher"]),
            Some("trial")
        ),
        flight_of_words(&words(&["golive", "worker-push", "watcher"]), Some("trial")),
    );
}

#[test]
fn a_fetch_and_a_stream_have_no_flight() {
    let args = words(&["status"]);
    assert_eq!(
        flight_of(
            &Purpose::Fetch {
                key: "status".into()
            },
            &args,
            Some("dev")
        ),
        None
    );
    assert_eq!(
        flight_of(&Purpose::Follow, &words(&["logs", "--follow"]), Some("dev")),
        None
    );
    assert!(flight_of(
        &submit("config set"),
        &words(&["config", "set", "k", "v"]),
        None
    )
    .is_some());
}

/// A1-2: Cancel and Escape dropped a confirmed multi-step run at whatever step it was on, with no
/// question; a change now asks, a read stops at once.
#[test]
fn a_change_asks_before_it_stops() {
    let fetch = Purpose::Fetch {
        key: "speed".into(),
    };
    let order = run_of(ActionKind::BlockOrder, &["block", "order"]);
    let book = JobBook::new(vec![
        entry(1, &fetch, &["speed"], "dev", "Speed", false),
        entry(
            2,
            &order,
            &["block", "order", "--yes"],
            "dev",
            "Order servers",
            false,
        ),
        entry(
            3,
            &submit("map apply"),
            &["map", "apply", "--yes"],
            "dev",
            "Publish the map",
            true,
        ),
    ]);
    assert_eq!(book.stop(1), Stop::Now, "a read is dropped at once");
    assert_eq!(
        book.stop(2),
        Stop::Ask,
        "a change may be halfway: ask first"
    );
    assert_eq!(
        book.stop(3),
        Stop::Now,
        "asked and answered already: the flag is set again, harmlessly"
    );
    assert_eq!(book.stop(99), Stop::Now, "a job the book does not know");
}

/// A1-2: after five seconds the window forgot a run whose blocking step had not returned, and
/// let the same action start again beside it; a change is waited for, only a read is let go.
#[test]
fn a_stopping_change_is_never_given_up() {
    // the book's answer for a change, and for a read
    assert_eq!(grace_of(Effect::Change), None);
    assert_eq!(grace_of(Effect::Read), Some(CANCEL_GRACE));
    let long_ago = Instant::now()
        .checked_sub(Duration::from_secs(3_600))
        .expect("an hour ago");
    // an hour after its stop a change is still waited for ...
    assert!(!gives_up(Some(long_ago), grace_of(Effect::Change)));
    // ... a read is let go after the grace
    assert!(gives_up(Some(long_ago), grace_of(Effect::Read)));
    assert!(!gives_up(Some(Instant::now()), grace_of(Effect::Read)));
    assert!(
        !gives_up(None, grace_of(Effect::Read)),
        "never asked to stop"
    );
    // and while it waits it holds the quit and its flight
    let book = JobBook::new(vec![entry(
        4,
        &submit("map apply"),
        &["map", "apply", "--yes"],
        "live",
        "Publish the map",
        true,
    )]);
    assert_eq!(
        book.quit_gate(false),
        Some(QuitReason::Running("Publish the map".to_string()))
    );
}

fn done(
    cancelled: bool,
    exit: Option<i32>,
    answer: Option<Result<Answer, azctl::api::Failure>>,
) -> JobDone {
    JobDone {
        cancelled,
        exit,
        answer,
        ..JobDone::default()
    }
}

fn ordered() -> Answer {
    let mut order = azctl::api::Action::new("block order", false, "ordered");
    order.finish(serde_json::json!({}));
    Answer::Action(order)
}

fn cancelled_failure() -> azctl::api::Failure {
    azctl::api::Failure {
        kind: azctl::api::CANCELLED_KIND.to_string(),
        message: "cancelled".to_string(),
        ..azctl::api::Failure::default()
    }
}

/// A1-4: `finish_job` returned on a cancel before it read the exit code and the answer of a
/// command that had ended: an order that went through showed as "Cancelled" and was ordered
/// twice. One decision now, tested here.
#[test]
fn a_cancelled_job_that_ended_is_finished() {
    // an order that went through before the cancel reached it has ordered (A1-4)
    let late = done(true, Some(0), Some(Ok(ordered())));
    assert_eq!(Ending::of(&late, Effect::Change), Ending::StoppedButDone);
    assert!(Ending::of(&late, Effect::Change).has_answer());
    // its failure of its own is its failure, not the stop's
    let failed = azctl::api::Failure {
        kind: azctl::api::kinds::UNREACHABLE.to_string(),
        ..Default::default()
    };
    assert_eq!(
        Ending::of(&done(true, Some(1), Some(Err(failed))), Effect::Change),
        Ending::StoppedButDone
    );
    // the stop's own end: the library's cancelled failure, exit 130
    let stopped = done(true, Some(azctl::CANCELLED), Some(Err(cancelled_failure())));
    assert_eq!(
        Ending::of(&stopped, Effect::Change),
        Ending::Stopped {
            may_have_run_in_part: true
        }
    );
    assert_eq!(
        Ending::of(&stopped, Effect::Read),
        Ending::Stopped {
            may_have_run_in_part: false
        }
    );
    assert!(!Ending::of(&stopped, Effect::Change).has_answer());
    // left behind (no exit, no answer) is stopped, not done
    assert_eq!(
        Ending::of(&done(true, None, None), Effect::Change),
        Ending::Stopped {
            may_have_run_in_part: true
        }
    );
    // a command line: its own exit code says it ended; the cancel's code says it was stopped
    assert_eq!(
        Ending::of(&done(true, Some(0), None), Effect::Change),
        Ending::StoppedButDone
    );
    assert_eq!(
        Ending::of(&done(true, Some(1), None), Effect::Change),
        Ending::StoppedButDone
    );
    assert_eq!(
        Ending::of(&done(true, Some(azctl::CANCELLED), None), Effect::Change),
        Ending::Stopped {
            may_have_run_in_part: true
        }
    );
    // nobody asked to stop it
    assert_eq!(
        Ending::of(&done(false, Some(0), None), Effect::Change),
        Ending::Finished
    );
    assert_eq!(
        Ending::of(&done(false, None, None), Effect::Read),
        Ending::Finished
    );
}

/// A secrets identity that was made before the cancel reached the run keeps its key: the
/// answer is read as any finished job's, so the recovery step opens (A1-1, A1-4).
/// A1-1 and A1-4: the answer of a `secrets init` that ended before the cancel reached it still
/// opens the recovery step: the key is handed out once and nowhere else.
#[test]
fn a_late_cancel_keeps_the_recovery_key() {
    let init = Answer::SecretsInit(azctl::api::SecretsInit {
        public_key: "age1recipient".to_string(),
        repo: "/x".to_string(),
        recovery: Some(azctl::api::RecoveryKey::new("AGE-SECRET-KEY-1QQQ")),
    });
    let late = done(true, Some(0), Some(Ok(init)));
    assert!(Ending::of(&late, Effect::Change).has_answer());
    let step = RecoveryStep::of_answer(late.answer.as_ref()).expect("the key is still handed over");
    assert_eq!(step.public_key, "age1recipient");
}

/// A1-1: the window can be closed or quit with the recovery key's step open or a change in flight;
/// the gate names what quitting would lose (the close guard asks on it).
#[test]
fn the_quit_gate_counts_changes_the_confirm_and_the_recovery_step() {
    let fetch = Purpose::Fetch {
        key: "dev-quick".into(),
    };
    let plan = plan_of(ActionKind::BlockOrder, &["block", "order"]);
    let reads = JobBook::new(vec![
        entry(
            1,
            &fetch,
            &["dev", "status", "--quick"],
            "dev",
            "Status",
            false,
        ),
        entry(
            2,
            &plan,
            &["block", "order", "--dry-run"],
            "dev",
            "Planning",
            false,
        ),
        entry(
            3,
            &Purpose::Follow,
            &["logs", "--follow"],
            "dev",
            "Follow",
            false,
        ),
    ]);
    // the 5 s status poll, a plan and a stream lose nothing when the window goes
    assert_eq!(reads.quit_gate(false), None);
    // a change does: running, and still stopping
    let order = run_of(ActionKind::BlockOrder, &["block", "order"]);
    let mut entries = vec![
        entry(
            4,
            &order,
            &["block", "order", "--yes"],
            "dev",
            "Order servers",
            false,
        ),
        entry(
            5,
            &submit("reports add"),
            &["reports", "add"],
            "dev",
            "Add a report",
            false,
        ),
    ];
    let book = JobBook::new(entries.clone());
    assert_eq!(
        book.quit_gate(false),
        Some(QuitReason::Running("Add a report".to_string())),
        "the newest change is named"
    );
    entries[1].stopping = true;
    assert_eq!(
        JobBook::new(entries[1..].to_vec()).quit_gate(false),
        Some(QuitReason::Running("Add a report".to_string())),
        "a change asked to stop is not gone until it ends"
    );
    // the recovery key's step comes first: nothing else holds that key
    assert_eq!(book.quit_gate(true), Some(QuitReason::RecoveryKey));
    assert_eq!(
        JobBook::default().quit_gate(true),
        Some(QuitReason::RecoveryKey)
    );
    assert_eq!(JobBook::default().quit_gate(false), None);
    // a plan waiting in the confirm is not a cost: nothing was done in its name, so Escape
    // declines it and a close drops it (the gate has no input for it)
    assert_eq!(
        escape_does(false, false, true, None),
        EscapeDoes::DeclinePlan
    );
}

/// A1-1 and A1-2: one Escape never both closes a question and stops a job.
#[test]
fn escape_closes_the_open_question_before_it_can_stop_a_job() {
    // the quit question over everything: Escape keeps the window open, stops no job
    assert_eq!(escape_does(true, true, true, Some(9)), EscapeDoes::KeepOpen);
    assert_eq!(
        escape_does(false, true, true, Some(9)),
        EscapeDoes::KeepRunning
    );
    assert_eq!(
        escape_does(false, false, true, Some(9)),
        EscapeDoes::DeclinePlan
    );
    assert_eq!(
        escape_does(false, false, false, Some(9)),
        EscapeDoes::AskStop(9)
    );
    assert_eq!(escape_does(false, false, false, None), EscapeDoes::Nothing);
}

/// A1-3 and A1-16: the text a job took stays in its form until the job reports; a success empties
/// it, a failure keeps it, and a report of a job that took nothing empties nothing.
#[test]
fn a1_16_what_a_job_took_is_emptied_by_a_success_and_kept_by_a_failure() {
    let mut held = Held::default();
    let taken = || {
        vec![
            Taken::Golive(GField::CfToken),
            Taken::Form(Field::SignPassphrase),
        ]
    };
    held.took(1, taken());
    held.took(2, taken());
    held.took(3, Vec::new());
    assert!(
        held.reported(1, false).is_empty(),
        "a failed run keeps the text to correct"
    );
    assert_eq!(
        held.reported(2, true),
        taken(),
        "a run that worked has used it"
    );
    assert!(held.reported(2, true).is_empty(), "reported once");
    assert!(
        held.reported(3, true).is_empty(),
        "nothing taken, nothing to empty"
    );
    assert!(held.reported(9, true).is_empty(), "a job nobody knows");
}
