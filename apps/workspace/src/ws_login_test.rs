//! The login screen without a window: the buttons, the work, the answers.

use azul_storage::testing::TempDir;
use azworkspace_core::{
    account::{create_now, load_file, remember, remembered, ACCOUNT_KEY_NAME},
    key_store::MemoryKeyStore,
};

use super::*;
use crate::screen::Stage;

const NOW: u64 = 1_800_000_000;

fn required() -> LoginUi {
    LoginUi { required: true, ..LoginUi::default() }
}

fn job(doing: Doing, file: Option<AccountFile>, store: Arc<dyn KeyStore>, dir: &TempDir) -> Job {
    Job { doing, file, store, dir: dir.path().to_path_buf(), now: NOW }
}

#[test]
fn a_sample_run_starts_signed_in_and_a_real_start_on_the_screen() {
    assert!(!LoginUi::default().shown());
    let dir = TempDir::new("login-start");
    let st = LoginUi::at_start(dir.path(), false);
    assert!(st.shown());
    assert_eq!(st.step, Step::Idle);
    assert_eq!(st.leads(), Doing::Create, "no account file: Create new account leads");
    assert_eq!(st.route, Route::Keyring);
    assert_eq!(LoginUi::at_start(dir.path(), true).route, Route::Keystore);
}

#[test]
fn a_start_with_an_account_file_leads_with_log_in() {
    let dir = TempDir::new("login-returning");
    let store = MemoryKeyStore::new();
    let made = create_now(&store, NOW).expect("an account");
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
    assert!(cmds.iter().any(|cmd| matches!(cmd, Cmd::Out(Out::Job { doing: Doing::Create, file: None }))));
    assert!(update(&mut st, &stage.facts(), LoginAct::LogIn).is_empty(), "one press at a time");
}

#[test]
fn create_then_log_in_through_the_work_writes_the_file_once() {
    let dir = TempDir::new("login-run");
    let store: Arc<dyn KeyStore> = Arc::new(MemoryKeyStore::new());
    let mut st = required();
    let made = run(job(Doing::Create, None, store.clone(), &dir), &Limits::default());
    let _ = apply(&mut st, made);
    let account = st.account().expect("signed in").clone();
    assert!(!st.shown());
    assert_eq!(load_file(dir.path()).expect("read"), Some(account.file.clone()));
    // the next start: the file is read, Log in leads, and the key of the store opens it
    let mut st = LoginUi::at_start(dir.path(), false);
    let again = run(job(Doing::LogIn, st.file.clone(), store, &dir), &Limits::default());
    let cmds = apply(&mut st, again);
    assert_eq!(st.account().map(|a| a.key_id.clone()), Some(account.key_id));
    assert!(matches!(cmds.first(), Some(Cmd::Notice(Some(words))) if words.key == "azworkspace-login-signed-in"));
}

#[test]
fn a_refusal_is_shown_and_the_buttons_come_back() {
    let dir = TempDir::new("login-refused");
    let store: Arc<dyn KeyStore> = Arc::new(MemoryKeyStore::new());
    let mut st = required();
    let stage = Stage::new("anna@example.org");
    let _ = update(&mut st, &stage.facts(), LoginAct::LogIn);
    let _ = apply(&mut st, run(job(Doing::LogIn, None, store.clone(), &dir), &Limits::default()));
    assert_eq!(st.step, Step::Refused(Words::new("azworkspace-login-no-key")));
    assert!(st.shown());
    // a second Create on a device that has an account is refused, and the first key stays
    let _ = apply(&mut st, run(job(Doing::Create, None, store.clone(), &dir), &Limits::default()));
    assert!(st.account().is_some());
    let mut st = required();
    let _ = apply(&mut st, run(job(Doing::Create, None, store.clone(), &dir), &Limits::default()));
    assert_eq!(st.step, Step::Refused(Words::new("azworkspace-login-exists")));
    assert!(store.get(ACCOUNT_KEY_NAME).expect("asked").is_some());
    assert_eq!(update(&mut st, &stage.facts(), LoginAct::LogIn).len(), 2, "after a refusal a press works again");
}

#[test]
fn the_words_of_the_buttons_follow_the_route() {
    assert_eq!(label(Doing::LogIn, Route::Keyring), "azworkspace-login-log-in");
    assert_eq!(label(Doing::LogIn, Route::Passkey), "azworkspace-login-passkey");
    assert_eq!(label(Doing::Create, Route::Passkey), "azworkspace-login-create");
    assert_eq!(where_words(KeyPlace::Keystore), "azworkspace-login-where-keystore");
    assert_eq!(working_words(Doing::LogIn), "azworkspace-login-working-log-in");
}

#[test]
fn the_place_of_the_key_follows_the_family_of_the_platform() {
    assert_eq!(KeyPlace::of(Route::Keyring, true), KeyPlace::Keychain, "a Mac");
    assert_eq!(KeyPlace::of(Route::Keyring, false), KeyPlace::Keyring, "Linux, Windows");
    assert_eq!(KeyPlace::of(Route::Keystore, true), KeyPlace::Keystore);
    assert_eq!(KeyPlace::of(Route::Keystore, false), KeyPlace::Keystore);
    assert_eq!(KeyPlace::of(Route::Passkey, false), KeyPlace::Passkey);
    // the form of the window decides, not the device the run started on
    let st = required();
    assert_eq!(st.route_on(true), Route::Keystore);
    assert_eq!(st.route_on(false), Route::Keyring);
    let web = LoginUi { route: Route::Passkey, ..required() };
    assert_eq!(web.route_on(true), Route::Passkey);
}

#[test]
fn a_sign_in_is_remembered_and_the_next_start_opens_signed_in() {
    let dir = TempDir::new("login-remember");
    let store: Arc<dyn KeyStore> = Arc::new(MemoryKeyStore::new());
    let answer = run(job(Doing::Create, None, store, &dir), &Limits::default());
    let account = answer.result.expect("signed in");
    let file = load_file(dir.path()).expect("read");
    assert!(remembered(dir.path(), file.as_ref()), "the sign-in is remembered");
    let next = LoginUi::at_start(dir.path(), false);
    assert_eq!(next.step, Step::Remembered);
    assert!(!next.shown(), "the next start opens signed in");
    assert_eq!(next.signed_in_id(), Some(account.key_id.as_str()));
    assert!(next.account().is_none(), "no key was proven in this run");
}

#[test]
fn sign_out_shows_the_screen_again_and_asks_the_host_to_forget() {
    let dir = TempDir::new("login-sign-out");
    let store = MemoryKeyStore::new();
    let made = create_now(&store, NOW).expect("an account");
    azworkspace_core::account::save_file(dir.path(), &made.file, &Limits::default()).expect("saved");
    remember(dir.path(), &made.key_id, NOW, &Limits::default()).expect("remembered");
    let mut st = LoginUi::at_start(dir.path(), false);
    let stage = Stage::new("anna@example.org");
    let cmds = update(&mut st, &stage.facts(), LoginAct::SignOut);
    assert!(cmds.iter().any(|c| matches!(c, Cmd::Out(Out::SignOut))));
    assert!(st.shown());
    assert_eq!(st.step, Step::Idle);
    assert_eq!(st.leads(), Doing::LogIn, "the account is still known: Log in leads");
    assert!(update(&mut st, &stage.facts(), LoginAct::SignOut).is_empty(), "signed out already: nothing to do");
    let mut sample = LoginUi::default();
    assert!(update(&mut sample, &stage.facts(), LoginAct::SignOut).is_empty(), "a sample run has no login");
}
