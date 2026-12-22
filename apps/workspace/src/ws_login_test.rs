//! The login screen without a window: the buttons, the work, the answers.

use azul_storage::{keyring::MemoryKeyring, testing::TempDir};
use azworkspace_core::{
    account::{create_with_session_now, load_file, remembered_now, save_session, ACCOUNT_KEY_NAME, SESSION_MAX_SECONDS},
    key_store::MemoryKeyStore,
};

use super::*;
use crate::screen::Stage;

const NOW: u64 = 1_800_000_000;

fn required() -> LoginUi {
    LoginUi { required: true, ..LoginUi::default() }
}

fn job(doing: Doing, file: Option<AccountFile>, keyring: Arc<dyn KeyringStore>, dir: &TempDir) -> Job {
    let home = dir.path().to_path_buf();
    Job { doing, file, quiet: keyring.clone(), asking: Asking::User, keyring, entry: ACCOUNT_KEY_NAME.to_string(), pause: Duration::ZERO, home: home.clone(), dir: home, now: NOW, any_account: false, is_first: true, recover: None, copy: None, going: Vec::new(), stop: Stop::default() }
}

/// Who signed in by `job`, or why nobody did.
fn came(job: Job) -> Result<SignedIn, Refusal> {
    match run(job, &Limits::default()).came {
        Came::SignedIn(signed) => Ok(*signed),
        Came::Refused(refusal) => Err(refusal),
        other @ (Came::HasToAsk(_) | Came::Stopped) => panic!("{other:?}"),
    }
}

/// Every answer of the keyring has an end of its own on the page, and a sentence of ours; the log says which one it was.
#[test]
fn each_answer_of_the_keyring_is_a_reason_of_its_own() {
    let _english = crate::l10n::in_english();
    let all = [
        (KeyringError::Closed, "azworkspace-login-closed"),
        (KeyringError::WrongPassword, "azworkspace-login-wrong-password"),
        (KeyringError::LockedOut, "azworkspace-login-locked-out"),
        (KeyringError::Denied, "azworkspace-login-not-read"),
        (KeyringError::NotAsked, "azworkspace-login-not-read"),
        (KeyringError::Unavailable, "azworkspace-login-not-read"),
        (KeyringError::Failed("error -1".to_string()), "azworkspace-login-not-read"),
    ];
    let mut codes = std::collections::BTreeSet::new();
    for (error, words) in all {
        let read = Refusal::of(error.clone(), Doing::LogIn);
        assert_eq!(read.words().key, words, "{error:?}");
        assert!(codes.insert(read.code()), "{error:?} has a line of its own: {}", read.code());
        let kept = Refusal::of(error.clone(), Doing::Create);
        assert_eq!(kept.words().key, if words == "azworkspace-login-not-read" { "azworkspace-login-not-kept" } else { words }, "{error:?}");
        assert!(!crate::ws_look::say(&read.words()).contains("azworkspace-") && !crate::ws_look::say(&kept.words()).contains("azworkspace-"));
    }
}

#[test]
fn a_sample_run_starts_signed_in_and_a_real_start_on_the_screen() {
    assert!(!LoginUi::default().shown());
    let dir = TempDir::new("login-start");
    let st = LoginUi::at_start(dir.path(), false);
    assert!(st.shown());
    assert_eq!(st.step, Step::Idle);
    assert_eq!(st.leads(), Doing::Create, "no account file: it leads to a new one");
    assert_eq!(st.route, Route::Keyring);
    assert_eq!(LoginUi::at_start(dir.path(), true).route, Route::Keystore);
}

#[test]
fn a_start_with_an_account_file_leads_with_log_in() {
    let dir = TempDir::new("login-returning");
    let store = MemoryKeyStore::new();
    let made = azworkspace_core::account::create_now(&store, NOW).expect("an account");
    account::save_file(dir.path(), &made.file, &Limits::default()).expect("saved");
    let st = LoginUi::at_start(dir.path(), false);
    assert_eq!(st.file.as_ref().map(AccountFile::key_id), Some(made.key_id.as_str()));
    assert_eq!(st.leads(), Doing::LogIn);
}

#[test]
fn a_press_asks_the_host_for_the_work_and_a_second_press_waits() {
    let stage = Stage::new("anna@example.org");
    let mut st = required();
    let cmds = update(&mut st, &stage.facts(), LoginAct::Create);
    assert_eq!(st.step, Step::Working(Doing::Create));
    assert!(cmds.iter().any(|cmd| matches!(cmd, Cmd::Out(Out::Job { doing: Doing::Create, file: None, is_sure: false }))));
    assert!(update(&mut st, &stage.facts(), LoginAct::LogIn).is_empty(), "one press at a time");
}

#[test]
fn create_then_log_in_through_the_work_writes_the_file_once() {
    let dir = TempDir::new("login-run");
    let store: Arc<dyn KeyringStore> = Arc::new(MemoryKeyring::new());
    let mut st = required();
    let _ = apply(&mut st, came(job(Doing::Create, None, store.clone(), &dir)));
    let account = st.account().expect("signed in").clone();
    assert!(!st.shown());
    assert_eq!(load_file(dir.path()), Some(account.file.clone()));
    // the next start: the file is read, Log in leads, and the key of the store opens it
    let mut st = LoginUi::at_start(dir.path(), false);
    let again = came(job(Doing::LogIn, st.file.clone(), store, &dir));
    let cmds = apply(&mut st, again);
    assert_eq!(st.account().map(|a| a.key_id.clone()), Some(account.key_id.clone()));
    assert!(cmds.is_empty(), "no sentence says who signed in");
    assert_eq!(st.account_label(), Some(azworkspace_core::account::short_id(&account.key_id)), "the label for the place that names the user");
    assert_eq!(required().account_label(), None, "nobody signed in: no label");
}

#[test]
fn a_refusal_is_shown_and_the_buttons_come_back() {
    let dir = TempDir::new("login-refused");
    let store: Arc<dyn KeyringStore> = Arc::new(MemoryKeyring::new());
    let mut st = required();
    let stage = Stage::new("anna@example.org");
    let _ = update(&mut st, &stage.facts(), LoginAct::LogIn);
    let _ = apply(&mut st, came(job(Doing::LogIn, None, store.clone(), &dir)));
    assert_eq!(st.step, Step::Refused(Refusal::NoAccount));
    assert!(st.shown());
    // a second Create on a device that has an account is refused, and the first key stays
    let _ = apply(&mut st, came(job(Doing::Create, None, store.clone(), &dir)));
    assert!(st.account().is_some());
    let mut st = required();
    let _ = apply(&mut st, came(job(Doing::Create, None, store.clone(), &dir)));
    assert_eq!(st.step, Step::Refused(Refusal::Exists));
    assert!(store.get(ACCOUNT_KEY_NAME).expect("asked").is_some());
    assert_eq!(update(&mut st, &stage.facts(), LoginAct::LogIn).len(), 2, "after a refusal a press works again");
}

#[test]
fn the_buttons_say_the_same_on_every_route() {
    let _english = crate::l10n::in_english();
    assert_eq!(azul_appkit::l10n::t(label(Doing::Create)), "Create new account");
    assert_eq!(azul_appkit::l10n::t(label(Doing::LogIn)), "Log in");
}

#[test]
fn the_route_follows_the_form_of_the_window() {
    // the form of the window decides, not the device the run started on
    let st = required();
    assert_eq!(st.route_on(true), Route::Keystore);
    assert_eq!(st.route_on(false), Route::Keyring);
    let web = LoginUi { route: Route::Passkey, ..required() };
    assert_eq!(web.route_on(true), Route::Passkey);
}

#[test]
fn a_sign_in_is_remembered_and_the_next_start_opens_signed_in_until_expiry() {
    let dir = TempDir::new("login-remember");
    let store: Arc<dyn KeyringStore> = Arc::new(MemoryKeyring::new());
    let SignedIn { account, expires_at, .. } = came(job(Doing::Create, None, store, &dir)).expect("signed in");
    assert_eq!(expires_at, NOW + SESSION_MAX_SECONDS);
    let file = load_file(dir.path());
    assert_eq!(remembered_now(dir.path(), file.as_ref(), NOW), Some(expires_at), "the sign-in is remembered");
    let next = LoginUi::at_start_at(dir.path(), false, NOW);
    assert_eq!(next.step, Step::Remembered);
    assert_eq!(next.session_expires_at, Some(expires_at));
    assert!(!next.shown(), "the next start opens signed in");
    assert_eq!(next.signed_in_id(), Some(account.key_id.as_str()));
    assert!(next.account().is_none(), "no key was proven in this run");
    // Once expired, a fresh start rejects and deletes the marker and shows the login screen.
    let expired = LoginUi::at_start_at(dir.path(), false, expires_at);
    assert!(expired.shown());
    assert_eq!(expired.step, Step::Idle);
    assert_eq!(expired.session_expires_at, None);
    assert!(!dir.path().join(account::SIGNED_IN_FILE).exists());
}

#[test]
fn the_end_of_a_session_forgets_the_marker_and_shows_the_login_screen() {
    let dir = TempDir::new("login-expire");
    let store: Arc<dyn KeyringStore> = Arc::new(MemoryKeyring::new());
    let SignedIn { expires_at, .. } = came(job(Doing::Create, None, store, &dir)).expect("signed in");
    let mut st = LoginUi::at_start_at(dir.path(), false, NOW);
    let ran = Duration::from_secs(10);
    assert_eq!(st.pass_time(dir.path(), expires_at - 1, ran), Session::Runs);
    assert!(!st.shown());
    assert_eq!(st.pass_time(dir.path(), expires_at, ran), Session::Ended);
    assert!(st.shown());
    assert_eq!(st.session_expires_at, None);
    assert_eq!(st.step, Step::Refused(Refusal::Expired));
    assert!(!dir.path().join(account::SIGNED_IN_FILE).exists());
}

/// The clock was five hours ahead at the sign-in and is right again now.
#[test]
fn a_clock_that_is_set_back_does_not_make_the_session_longer() {
    let dir = TempDir::new("login-clock");
    let store: Arc<dyn KeyringStore> = Arc::new(MemoryKeyring::new());
    let SignedIn { expires_at, .. } = came(job(Doing::Create, None, store, &dir)).expect("signed in");
    let mut st = LoginUi::at_start_at(dir.path(), false, NOW);
    let (hour, start) = (3600, Duration::from_secs(60));
    let signed_in = expires_at - 8 * hour;
    assert_eq!(st.pass_time(dir.path(), signed_in, start), Session::Runs);
    let right = |after: u64| signed_in - 5 * hour + after;
    assert!(dir.path().join(account::SIGNED_IN_FILE).exists());
    assert_eq!(st.pass_time(dir.path(), right(7 * hour), start + Duration::from_secs(7 * hour)), Session::Runs);
    assert!(!dir.path().join(account::SIGNED_IN_FILE).exists(), "the next start would take the time of day for the truth");
    assert_eq!(st.pass_time(dir.path(), right(8 * hour), start + Duration::from_secs(8 * hour)), Session::Ended, "whatever the clock says");
    assert!(st.shown() && !dir.path().join(account::SIGNED_IN_FILE).exists());
    assert_eq!(st.pass_time(dir.path(), right(8 * hour), start), Session::None);

    // set back before the first look, while the system still asked for the key
    let mut st = LoginUi { required: true, step: Step::Remembered, session_expires_at: Some(expires_at), ..LoginUi::default() };
    assert_eq!(st.pass_time(dir.path(), right(0), start), Session::Runs);
    assert_eq!(st.pass_time(dir.path(), right(8 * hour), start + Duration::from_secs(8 * hour)), Session::Ended, "never longer than the most");
}

#[test]
fn sign_out_shows_the_screen_again_and_asks_the_host_to_forget() {
    let dir = TempDir::new("login-sign-out");
    let store = MemoryKeyStore::new();
    let (made, session) = create_with_session_now(&store, NOW, SESSION_MAX_SECONDS).expect("an account");
    azworkspace_core::account::save_file(dir.path(), &made.file, &Limits::default()).expect("saved");
    save_session(dir.path(), &session, &Limits::default()).expect("remembered");
    let mut st = LoginUi::at_start_at(dir.path(), false, NOW);
    let stage = Stage::new("anna@example.org");
    let cmds = update(&mut st, &stage.facts(), LoginAct::SignOut);
    assert!(cmds.iter().any(|c| matches!(c, Cmd::Out(Out::SignOut))));
    assert!(st.shown());
    assert_eq!(st.step, Step::Idle);
    assert_eq!(st.session_expires_at, None);
    assert_eq!(st.leads(), Doing::LogIn, "the account is still known: Log in leads");
    assert!(update(&mut st, &stage.facts(), LoginAct::SignOut).is_empty(), "signed out already: nothing to do");
    let mut sample = LoginUi::default();
    assert!(update(&mut sample, &stage.facts(), LoginAct::SignOut).is_empty(), "a sample run has no login");
}
