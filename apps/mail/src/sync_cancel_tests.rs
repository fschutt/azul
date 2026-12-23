//! Cancel on Send / Receive: the window is free at once, the status bar says it stopped, and the
//! stopped sync's late reports (it writes what it has, then says so) never touch the Send /
//! Receive that runs after it.

use azul::task::ThreadId;

use crate::SyncState;

fn running(id: usize) -> SyncState {
    SyncState::Running {
        thread: ThreadId { id },
        status: String::new(),
        percent: 0.0,
    }
}

#[test]
fn cancel_frees_send_receive_at_once() {
    let _words = crate::l10n::in_english();
    let mut state = running(7);
    let stopped = state.cancel();
    assert!(stopped.is_some_and(|t| t.id == 7), "the running thread is the one to stop");
    assert!(
        !matches!(state, SyncState::Running { .. }),
        "Send / Receive must not wait for the stopped thread's last word"
    );
    assert!(state.cancel().is_none(), "nothing runs any more");
}

#[test]
fn a_stopped_syncs_last_report_does_not_touch_the_next_one() {
    let _words = crate::l10n::in_english();
    let mut state = running(7);
    state.cancel();
    assert!(!state.runs_on(ThreadId { id: 7 }), "the stopped sync is no longer the window's");
    let next = running(8);
    assert!(!next.runs_on(ThreadId { id: 7 }), "the stopped sync's late report");
    assert!(next.runs_on(ThreadId { id: 8 }));
}

#[test]
fn a_stopped_send_receive_says_so_in_the_status_bar() {
    let _words = crate::l10n::in_english();
    let mut state = running(7);
    state.cancel();
    let (line, _) = crate::ui_main::sync_line(&state, false, || {
        String::from("All folders are up to date.")
    });
    assert_eq!(
        line,
        azul_appkit::l10n::t("azmail-send-receive-stopped"),
        "a stopped Send / Receive is no up-to-date one: the folders hold only what arrived"
    );
}

#[test]
fn a_send_receive_waiting_for_the_keyring_says_what_it_waits_for() {
    let _words = crate::l10n::in_english();
    let waiting = SyncState::Waiting(azul_appkit::l10n::t("azmail-reading-password"));
    let (line, _) = crate::ui_main::sync_line(&waiting, false, || {
        String::from("All folders are up to date.")
    });
    assert_eq!(line, azul_appkit::l10n::t("azmail-reading-password"));
}

#[test]
fn the_sync_line_says_the_passwords_are_not_fetched_until_the_keychain_was_asked() {
    let _words = crate::l10n::in_english();
    use crate::ui_main::keys_hint_due;
    assert!(keys_hint_due(&SyncState::Idle, true, true), "the start asked nothing: the line says so");
    assert!(keys_hint_due(&SyncState::Done(String::from("done")), true, true));
    assert!(!keys_hint_due(&SyncState::Idle, true, false), "the keychain was asked: the usual line");
    assert!(!keys_hint_due(&SyncState::Idle, false, true), "no account, nothing to fetch");
    assert!(!keys_hint_due(&SyncState::Failed(String::from("no")), true, true), "a failure keeps its own words");
    assert!(!keys_hint_due(&running(3), true, true), "a run that goes on says its step");
    assert_eq!(
        azul_appkit::l10n::t("azmail-status-keys-waiting"),
        "Passwords not fetched yet. Press Send / Receive."
    );
}

#[test]
fn the_footer_has_the_sync_only_while_it_has_something_to_say() {
    use crate::ui_main::sync_speaks;
    assert!(!sync_speaks(&SyncState::Idle, false), "up to date: no bar at the foot");
    assert!(!sync_speaks(&SyncState::Done(String::from("done")), false), "a finished run that came to its end");
    assert!(sync_speaks(&running(3), false), "a run says its step");
    assert!(sync_speaks(&SyncState::Waiting(String::from("keyring")), false), "a run that waits for the keychain");
    assert!(sync_speaks(&SyncState::Stopped(String::from("stopped")), false), "a stopped run is no up-to-date one");
    assert!(sync_speaks(&SyncState::Failed(String::from("no")), false), "a failure says so");
    let partly = SyncState::Partly { text: String::from("no draft was filed"), problem: String::from("no draft was filed") };
    assert!(sync_speaks(&partly, false), "a run that did not do all of it");
    assert!(sync_speaks(&SyncState::Idle, true), "the passwords were not fetched yet");
}

/// The sample account has no password: "Passwords not fetched yet" stood in every picture of the site.
#[test]
fn the_sample_account_waits_for_no_password() {
    use crate::testutil::{MailFolder, TempDir};
    let dir = TempDir::new("azmail-sample-hint");
    let sample = crate::sample::sample_account();
    let own = crate::account::Account { id: "ben@example.com".into(), email: "ben@example.com".into(), ..sample.clone() };
    assert!(!crate::keys_waiting(&crate::test_app(dir.folder(), vec![sample.clone()])));
    assert!(crate::keys_waiting(&crate::test_app(dir.folder(), vec![sample, own])), "a person's own account beside it does");
}
