//! The login screen inside the window: the start asks the keyring nothing, a press opens the gate and signs in.

use std::path::PathBuf;

use azul_storage::{
    keyring::{CountingKeyring, GatedKeyring, KeyringGate},
    testing::TempDir,
};
use azworkspace_core::{account, admin_model::Workspace, limits::Limits};

use super::*;
use crate::{
    ws::Services,
    ws_actions::{reduce as reduce_act, Act},
    ws_e2e::press,
    ws_login::Step,
};

/// The services of a real run over a keyring that counts what it is asked, behind a closed gate: the keyring of the
/// person's actions opens the gate at its first operation, the one of the timer never does.
fn counted() -> (Services, KeyringGate, Arc<GatedKeyring<CountingKeyring>>, Arc<GatedKeyring<CountingKeyring>>) {
    let gate = KeyringGate::closed();
    let person = Arc::new(GatedKeyring::new(CountingKeyring::new(), gate.clone()).opening_for("a workspace action"));
    let timer = Arc::new(GatedKeyring::new(CountingKeyring::new(), gate.clone()));
    let mut services = Services::sample();
    services.keyring = person.clone();
    services.timer_keyring = timer.clone();
    services.gate = gate.clone();
    // a run that looks at the real world: the start path of a user's window
    services.sample_dns = None;
    (services, gate, person, timer)
}

#[test]
fn the_start_of_a_real_run_shows_the_login_and_asks_the_keyring_nothing() {
    let dir = TempDir::new("login-start-quiet");
    let (services, gate, person, timer) = counted();
    let ws = Ws::open(dir.path().to_path_buf(), services);
    assert!(ws.login.shown(), "a real run starts on the login screen");
    assert_eq!(ws.login.step, Step::Idle);
    assert_eq!(person.inner().operations(), 0, "the keyring of the person was not asked");
    assert_eq!(timer.inner().operations(), 0, "the keyring of the timer was not asked");
    assert_eq!((gate.refused(), gate.admitted()), (0, 0), "nothing reached the gate, not even to be turned away");
    assert!(!gate.is_open());
}

#[test]
fn the_start_with_an_account_reads_the_file_and_still_asks_the_keyring_nothing() {
    let dir = TempDir::new("login-start-returning");
    let store = azworkspace_core::key_store::MemoryKeyStore::new();
    let made = account::create_now(&store, 1_800_000_000).expect("an account");
    account::save_file(dir.path(), &made.file, &Limits::default()).expect("saved");
    let (services, gate, person, _timer) = counted();
    let ws = Ws::open(dir.path().to_path_buf(), services);
    assert_eq!(ws.login.file.as_ref().map(|f| f.key_id().to_string()), Some(made.key_id));
    assert_eq!(ws.login.leads(), crate::ws_login::Doing::LogIn);
    assert_eq!(person.inner().operations(), 0);
    assert_eq!((gate.refused(), gate.admitted()), (0, 0));
}

#[test]
fn create_new_account_opens_the_gate_keeps_the_key_and_signs_in() {
    let dir = TempDir::new("login-create");
    let (services, gate, person, timer) = counted();
    let mut ws = Ws::open(dir.path().to_path_buf(), services);
    press(&mut ws, Act::Login(LoginAct::Create));
    assert_eq!(gate.opened_by(), Some("create an account"), "the press opened the gate, before any operation");
    assert!(person.inner().names().contains(&account::ACCOUNT_KEY_NAME.to_string()));
    assert_eq!(timer.inner().operations(), 0);
    let signed = ws.login.account().expect("signed in").clone();
    assert!(!ws.login.shown());
    assert_eq!(account::load_file(dir.path()).expect("read").map(|f| f.public.key_id), Some(signed.key_id.clone()));
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-login-signed-in"));
    // the next start of the same device: the file says there is an account, Log in opens it
    let (mut services, _gate, _person, _timer) = counted();
    services.keyring = ws.services.keyring.clone();
    let mut next = Ws::open(dir.path().to_path_buf(), services);
    assert!(next.login.shown());
    press(&mut next, Act::Login(LoginAct::LogIn));
    assert_eq!(next.login.account().map(|a| a.key_id.clone()), Some(signed.key_id));
}

#[test]
fn a_press_that_is_refused_keeps_the_screen_with_the_reason() {
    let dir = TempDir::new("login-no-key");
    let (services, _gate, _person, _timer) = counted();
    let mut ws = Ws::open(dir.path().to_path_buf(), services);
    press(&mut ws, Act::Login(LoginAct::LogIn));
    assert!(ws.login.shown());
    assert!(matches!(&ws.login.step, Step::Refused(words) if words.key == "azworkspace-login-no-key"));
}

#[test]
fn a_press_starts_one_job_named_login_and_the_window_waits_for_it() {
    let dir = TempDir::new("login-job");
    let (services, _gate, _person, _timer) = counted();
    let mut ws = Ws::open(dir.path().to_path_buf(), services);
    let effects = reduce_act(&mut ws, Act::Login(LoginAct::Create));
    let jobs: Vec<&str> = effects.iter().filter_map(|e| if let crate::ws_actions::Effect::Job(job) = e { Some(job.name()) } else { None }).collect();
    assert_eq!(jobs, vec!["login"]);
    assert_eq!(ws.running, 1);
    assert!(reduce_act(&mut ws, Act::Login(LoginAct::LogIn)).is_empty(), "a second press waits for the first");
}

#[test]
fn a_sample_window_is_signed_in_from_the_start() {
    let ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None);
    assert!(!ws.login.shown());
}
