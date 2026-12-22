//! What the window's clock decides.

use super::*;

fn account(id: &str, has_secret: bool) -> Candidate<'_> {
    Candidate { id, has_secret }
}

#[test]
fn marks_are_set_on_the_server_a_few_seconds_after_the_last_one_in_one_go() {
    let start = Instant::now();
    let mut clock = Clock::new(start, false);
    let accounts = [account("ada@example.org", true)];
    clock.marked(start, "ada@example.org", "inbox");
    clock.marked(start + Wait::from_secs(4), "ada@example.org", "inbox");
    // The second mark moved the due time: nothing at 7 s, the push at 10 s.
    assert_eq!(clock.plan(start + Wait::from_secs(7), false, &accounts), Tick::Nothing);
    assert_eq!(
        clock.plan(start + Wait::from_secs(10), false, &accounts),
        Tick::PushMarks {
            account: String::from("ada@example.org"),
            folder: String::from("inbox")
        },
        "one push for both marks"
    );
    assert_eq!(clock.plan(start + Wait::from_secs(12), false, &accounts), Tick::Nothing);
}

#[test]
fn every_folder_with_marks_gets_its_own_push() {
    let start = Instant::now();
    let mut clock = Clock::new(start, false);
    let accounts = [account("a", true), account("b", true)];
    clock.marked(start, "a", "inbox");
    clock.marked(start, "b", "work");
    let due = start + MARKS_DELAY;
    assert_eq!(
        clock.plan(due, false, &accounts),
        Tick::PushMarks {
            account: String::from("a"),
            folder: String::from("inbox")
        }
    );
    assert_eq!(
        clock.plan(due, false, &accounts),
        Tick::PushMarks {
            account: String::from("b"),
            folder: String::from("work")
        }
    );
    assert_eq!(clock.plan(due, false, &accounts), Tick::Nothing);
}

#[test]
fn nothing_starts_while_a_sync_or_a_command_runs() {
    let start = Instant::now();
    let mut clock = Clock::new(start, true);
    let accounts = [account("a", true)];
    clock.marked(start, "a", "inbox");
    let late = start + Wait::from_secs(60);
    assert_eq!(clock.plan(late, true, &accounts), Tick::Nothing, "a sync runs");
    clock.started(start);
    assert_eq!(clock.plan(late, false, &accounts), Tick::Nothing, "a command runs");
    clock.finished();
    assert!(matches!(clock.plan(late, false, &accounts), Tick::PushMarks { .. }));
}

#[test]
fn send_receive_runs_by_itself_soon_after_the_start_and_then_every_few_minutes() {
    let start = Instant::now();
    let mut clock = Clock::new(start, true);
    let accounts = [account("a", true)];
    assert_eq!(clock.plan(start + Wait::from_secs(1), false, &accounts), Tick::Nothing);
    let first = start + Wait::from_secs(3);
    assert_eq!(
        clock.plan(first, false, &accounts),
        Tick::SendReceive {
            account: String::from("a")
        }
    );
    assert_eq!(clock.plan(first + Wait::from_secs(60), false, &accounts), Tick::Nothing);
    assert_eq!(
        clock.plan(first + AUTO_INTERVAL, false, &accounts),
        Tick::SendReceive {
            account: String::from("a")
        }
    );
}

#[test]
fn a_look_in_the_background_asks_every_account_once_whatever_the_clock_says() {
    let start = Instant::now();
    let accounts = [account("ada", true), account("bob", true)];
    let mut clock = Clock::new(start, true);
    clock.next_auto = start + AUTO_INTERVAL;
    clock.look_now(["ada", "bob"]);
    clock.look_now(["ada", "bob"]);
    let mut asked = Vec::new();
    while let Tick::SendReceive { account } = clock.plan(start, false, &accounts) {
        asked.push(account);
    }
    assert_eq!(asked, ["ada", "bob"]);

    let mut still = Clock::new(start, false);
    still.look_now(["ada"]);
    assert_eq!(still.plan(start, false, &accounts), Tick::Nothing, "a test or a picture run asks no server");
}

#[test]
fn a_clock_that_is_switched_off_never_runs_send_receive() {
    let start = Instant::now();
    let mut clock = Clock::new(start, false);
    let accounts = [account("a", true)];
    assert_eq!(
        clock.plan(start + Wait::from_secs(3600), false, &accounts),
        Tick::Nothing
    );
}

#[test]
fn the_accounts_take_turns_and_each_gets_its_share_of_the_interval() {
    let start = Instant::now();
    let mut clock = Clock::new(start, true);
    let accounts = [account("a", true), account("b", true)];
    let mut now = start + Wait::from_secs(3);
    let mut order = Vec::new();
    for _ in 0..4 {
        if let Tick::SendReceive { account } = clock.plan(now, false, &accounts) {
            order.push(account);
        }
        now += AUTO_INTERVAL / 2;
    }
    assert_eq!(order, ["a", "b", "a", "b"]);
}

#[test]
fn an_account_without_its_secret_is_asked_once_per_run() {
    let start = Instant::now();
    let mut clock = Clock::new(start, true);
    let accounts = [account("locked", false)];
    let first = start + Wait::from_secs(3);
    assert_eq!(
        clock.plan(first, false, &accounts),
        Tick::SendReceive {
            account: String::from("locked")
        },
        "the keyring is read once"
    );
    assert_eq!(
        clock.plan(first + AUTO_INTERVAL * 2, false, &accounts),
        Tick::Nothing,
        "and not again every five minutes when it said no"
    );
    // Once the secret is in memory the account is synced again.
    let accounts = [account("locked", true)];
    assert!(matches!(
        clock.plan(first + AUTO_INTERVAL * 4, false, &accounts),
        Tick::SendReceive { .. }
    ));
}

#[test]
fn no_account_no_send_receive() {
    let start = Instant::now();
    let mut clock = Clock::new(start, true);
    assert_eq!(clock.plan(start + Wait::from_secs(3600), false, &[]), Tick::Nothing);
}

/// A command whose thread never answers (a hung connection, a thread that is gone) is given up after
/// the limit, so that Send / Receive and the marks go again.
#[test]
fn a_command_that_never_answers_is_given_up_after_the_limit() {
    let start = Instant::now();
    let mut clock = Clock::new(start, true);
    let accounts = [account("a", true)];
    clock.started(start);
    let just_before = start + COMMAND_LIMIT - Wait::from_secs(1);
    assert_eq!(clock.plan(just_before, false, &accounts), Tick::Nothing, "still waited for");
    assert!(
        matches!(clock.plan(start + COMMAND_LIMIT, false, &accounts), Tick::SendReceive { .. }),
        "given up: the clock goes on"
    );
    // A late answer of the given-up command takes nothing else's place.
    clock.finished();
    clock.finished();
    assert!(matches!(clock.plan(start + COMMAND_LIMIT * 3, false, &accounts), Tick::SendReceive { .. }));
}

#[test]
fn a_change_the_watch_saw_is_brought_up_to_date_once_when_nothing_else_runs() {
    let start = Instant::now();
    let mut clock = Clock::new(start, false);
    let accounts = [account("a", true)];
    clock.folder_changed("a", "inbox");
    clock.folder_changed("a", "inbox");
    clock.folder_changed("a", "work");
    clock.started(start);
    assert_eq!(clock.plan(start, false, &accounts), Tick::Nothing, "a command runs");
    clock.finished();
    assert_eq!(
        clock.plan(start, false, &accounts),
        Tick::Refresh {
            account: String::from("a"),
            folder: String::from("inbox")
        },
        "three changes of two folders, two refreshes"
    );
    assert!(matches!(clock.plan(start, false, &accounts), Tick::Refresh { .. }));
    assert_eq!(clock.plan(start, false, &accounts), Tick::Nothing);
    // Marks first: what the user did goes before what the server did.
    clock.marked(start, "a", "inbox");
    clock.folder_changed("a", "inbox");
    assert!(matches!(clock.plan(start + MARKS_DELAY, false, &accounts), Tick::PushMarks { .. }));
    assert!(matches!(clock.plan(start + MARKS_DELAY, false, &accounts), Tick::Refresh { .. }));
}

#[test]
fn a_send_that_waits_for_the_keyring_runs_send_receive_even_where_nothing_runs_by_itself() {
    let start = Instant::now();
    let mut clock = Clock::new(start, false);
    clock.want("ada@example.org");
    clock.want("ada@example.org");
    assert_eq!(clock.plan(start, true, &[]), Tick::Nothing, "a Send/Receive runs already");
    assert_eq!(
        clock.plan(start, false, &[]),
        Tick::SendReceive {
            account: String::from("ada@example.org")
        }
    );
    assert_eq!(clock.plan(start, false, &[]), Tick::Nothing, "asked for once");
}
