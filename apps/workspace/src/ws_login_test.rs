//! The login screen without a window: the buttons, the work, the answers.

use azul_storage::{keyring::MemoryKeyring, testing::TempDir};
use azworkspace_core::{
    account::{create_now, load_file, ACCOUNT_KEY_NAME},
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
    Job { doing, file, quiet: keyring.clone(), question: Question::NotNeeded, keyring, entry: ACCOUNT_KEY_NAME.to_string(), pause: Duration::ZERO, home: home.clone(), dir: home, now: NOW, any_account: false, is_first: true, recover: None, copy: None, going: Vec::new(), stop: Stop::default() }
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
        (KeyringError::NotAsked, "azworkspace-login-not-asked"),
        (KeyringError::Unavailable, "azworkspace-login-not-read"),
        (KeyringError::Failed("error -1".to_string()), "azworkspace-login-not-read"),
    ];
    let mut codes = std::collections::BTreeSet::new();
    for (error, words) in all {
        let read = Refusal::of(error.clone(), Doing::LogIn);
        assert_eq!(read.words().key, words, "{error:?}");
        assert!(codes.insert(read.code()), "{error:?} has a line of its own: {}", read.code());
        let kept = Refusal::of(error.clone(), Doing::Create);
        assert_eq!(kept.words().key, if words.starts_with("azworkspace-login-not-") { "azworkspace-login-not-kept" } else { words }, "{error:?}");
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
    assert_eq!(Route::of(true, false), Route::Keystore);
    assert_eq!(Route::of(false, false), Route::Keyring);
    assert_eq!(Route::of(true, true), Route::Passkey);
}

/// Closed and started again: the screen, whatever the start before did. No file of the folder has the key or a sign-in.
#[test]
fn no_file_keeps_a_sign_in_over_a_restart() {
    let dir = TempDir::new("login-no-file");
    let store: Arc<dyn KeyringStore> = Arc::new(MemoryKeyring::new());
    let _signed = came(job(Doing::Create, None, store.clone(), &dir)).expect("signed in");
    let next = LoginUi::at_start(dir.path(), false);
    assert!(next.shown() && next.signed_in_id().is_none() && next.leads() == Doing::LogIn);
    let key = store.get(ACCOUNT_KEY_NAME).unwrap().expect("the key");
    for file in std::fs::read_dir(dir.path()).unwrap().flatten().filter(|file| file.path().is_file()) {
        assert!(!String::from_utf8_lossy(&std::fs::read(file.path()).unwrap()).contains(&key), "{}", file.path().display());
        assert_ne!(file.file_name(), "signed-in.json");
    }
}

/// The key lies in the keyring so that this program reads it in silence: it asks the person itself, and only a yes signs in.
#[test]
fn a_key_that_is_read_in_silence_signs_nobody_in() {
    use azul::biometric::BiometricResult;
    use crate::ws_person::SystemCheck;
    let dir = TempDir::new("login-silent");
    let store: Arc<dyn KeyringStore> = Arc::new(MemoryKeyring::new());
    let file = came(job(Doing::Create, None, store.clone(), &dir)).expect("an account").account.file;
    let log_in = |question| run(Job { question, ..job(Doing::LogIn, Some(file.clone()), store.clone(), &dir) }, &Limits::default());
    assert!(matches!(log_in(Question::NotYet).came, Came::HasToAsk(Guard::Nobody)));
    let answers = [
        (BiometricResult::Authenticated, None),
        (BiometricResult::FellBackToPasscode, None),
        (BiometricResult::Cancelled, Some(Refusal::Closed)),
        (BiometricResult::Failed, Some(Refusal::WrongPassword)),
        (BiometricResult::Error, Some(Refusal::NotAsked)),
        (BiometricResult::LockedOut, Some(Refusal::WrongPassword)),
    ];
    for (says, expected) in answers {
        let system = Arc::new(SystemCheck::default());
        let question = SystemCheck::question(Some(&system), &Guard::Nobody).expect("a dialog");
        system.answered(says);
        let refusal = match log_in(question).came {
            Came::SignedIn(_) => None,
            Came::Refused(refusal) => Some(refusal),
            other @ (Came::HasToAsk(_) | Came::Stopped) => panic!("{says:?}: {other:?}"),
        };
        assert_eq!(refusal, expected, "{says:?}");
    }
    // a computer without a password: he comes in, and hears that everybody does
    let system = Arc::new(SystemCheck::default());
    let question = SystemCheck::question(Some(&system), &Guard::Nobody).expect("a dialog");
    system.answered(BiometricResult::Unavailable);
    let answer = log_in(question);
    assert!(matches!(answer.came, Came::SignedIn(_)) && answer.said == Some(Words::new(NOBODY_ASKED)));
    // a window without a dialog lets nobody in
    assert_eq!(SystemCheck::question(None, &Guard::Nobody).err(), Some(Refusal::NotAsked));
}

#[test]
fn sign_out_shows_the_screen_again_and_asks_the_host_to_forget() {
    let dir = TempDir::new("login-sign-out");
    let made = create_now(&MemoryKeyStore::new(), NOW).expect("an account");
    account::save_file(dir.path(), &made.file, &Limits::default()).expect("saved");
    let mut st = LoginUi { step: Step::SignedIn(made), ..LoginUi::at_start(dir.path(), false) };
    assert!(!st.shown());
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
