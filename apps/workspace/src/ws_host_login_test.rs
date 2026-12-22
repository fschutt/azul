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
    assert!(ws.notice.is_none(), "no sentence says who signed in: {:?}", ws.notice);
    // the next start of the same device remembers the sign-in
    let (services, _gate, _person, _timer) = counted();
    assert!(!Ws::open(dir.path().to_path_buf(), services).login.shown());
    // signed out, the next start shows the screen: the file says there is an account, Log in opens it
    account::forget(dir.path()).expect("signed out");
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

#[test]
fn a_remembered_start_opens_signed_in_and_asks_the_keyring_nothing() {
    let dir = TempDir::new("login-start-remembered");
    let now = azul_appkit::update::unix_now();
    let (made, session) = account::create_with_session_now(
        &azworkspace_core::key_store::MemoryKeyStore::new(),
        now,
        account::SESSION_MAX_SECONDS,
    )
    .expect("an account");
    account::save_file(dir.path(), &made.file, &Limits::default()).expect("saved");
    account::save_session(dir.path(), &session, &Limits::default()).expect("remembered");
    let (services, gate, person, timer) = counted();
    let ws = Ws::open(dir.path().to_path_buf(), services);
    assert!(!ws.login.shown(), "the device remembers the sign-in: the workspace opens");
    assert_eq!(ws.login.step, Step::Remembered);
    assert_eq!(ws.login.session_expires_at, Some(session.expires_at));
    assert_eq!(ws.login.signed_in_id(), Some(made.key_id.as_str()));
    assert_eq!(person.inner().operations(), 0, "the keyring of the person was not asked");
    assert_eq!(timer.inner().operations(), 0, "the keyring of the timer was not asked");
    assert_eq!((gate.refused(), gate.admitted()), (0, 0), "nothing reached the gate");
    assert!(!gate.is_open());
}

#[test]
fn sign_out_closes_the_gate_forgets_the_sign_in_and_the_next_start_shows_the_login() {
    let dir = TempDir::new("login-sign-out-window");
    let now = azul_appkit::update::unix_now();
    let (services, gate, _person, _timer) = counted();
    let mut ws = Ws::open(dir.path().to_path_buf(), services);
    press(&mut ws, Act::Login(LoginAct::Create));
    assert!(gate.is_open(), "sign-in opened the keyring gate");
    let file = account::load_file(dir.path()).expect("read");
    assert!(account::remembered_now(dir.path(), file.as_ref(), now).is_some(), "a sign-in is remembered");
    press(&mut ws, Act::Login(LoginAct::SignOut));
    assert!(!gate.is_open(), "sign-out closed the keyring gate");
    assert!(ws.login.shown(), "the screen is back");
    assert!(account::remembered_now(dir.path(), file.as_ref(), now).is_none(), "the device forgot the sign-in");
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-login-signed-out"));
    assert!(account::path_in(dir.path()).exists(), "the account stays: only the sign-in is forgotten");
    let (services, _gate, _person, _timer) = counted();
    assert!(Ws::open(dir.path().to_path_buf(), services).login.shown(), "the next start shows the login");
}

/// The system says that the app was away for more than five seconds (`crate::on_away`): the window asks for the sign-in, a save that
/// runs is finished and the change after it is saved too, and what a server does goes on: nobody is asked twice.
#[test]
fn a_long_suspension_signs_out_once_and_loses_no_save() {
    let dir = TempDir::new("login-suspended");
    let (services, gate, _person, _timer) = counted();
    let mut ws = Ws::open(dir.path().to_path_buf(), services);
    assert!(!ws.suspended(), "nobody is signed in: there is nothing to do");
    press(&mut ws, Act::Login(LoginAct::Create));
    ws.workspace.name = "one".to_string();
    let running = ws.take_save().expect("a save");
    ws.workspace.name = "two".to_string();
    assert!(ws.take_save().is_none(), "the first one runs");
    ws.vm.sending = true;

    assert!(ws.suspended());
    assert!(ws.login.shown() && !gate.is_open(), "the window asks for the sign-in");
    let file = account::load_file(dir.path()).expect("read");
    assert!(account::remembered_now(dir.path(), file.as_ref(), azul_appkit::update::unix_now()).is_none(), "the next start asks too");
    assert!(ws.vm.sending, "an order on its way is still known: none is sent twice");
    assert!(!ws.suspended(), "the app is back, and the same absence is told once more: its work is done");

    let saved = crate::ws_jobs::run(running, &Limits::default());
    let next = crate::ws_jobs::apply(&mut ws, saved);
    assert!(next.save, "the change since then is saved behind the login screen");
    let saved = crate::ws_jobs::run(ws.take_save().expect("the second save"), &Limits::default());
    crate::ws_jobs::apply(&mut ws, saved);
    assert_eq!(azworkspace_core::admin_model::load(dir.path(), &Limits::default()).expect("read").workspace.name, "two");
}

/// A manager of a real start on `dir`, on the section `section` (or the install, opened from the Overview).
fn manager(dir: &TempDir, section: crate::ws_nav::Section) -> crate::Manager {
    let mut m = crate::Manager::for_test(dir.path().join("config.json"), azul_appkit::azlin_config::AzlinConfig::parse("{}").0.updates);
    let (services, _gate, _person, _timer) = counted();
    m.ws = Ws::open(dir.path().to_path_buf(), services);
    m.ws.open_section(section);
    m
}

#[test]
fn every_page_is_behind_the_one_gate_of_the_login() {
    let _english = crate::l10n::in_english();
    use crate::{shows, Shows};
    for section in crate::ws_nav::Section::all() {
        for install_open in [false, true] {
            let dir = TempDir::new("login-gate");
            let mut m = manager(&dir, section);
            m.install_open = install_open;
            assert_eq!(shows(&m), Shows::Login, "{} waits for the login", section.name());
            press(&mut m.ws, Act::Login(LoginAct::Create));
            assert_eq!(shows(&m), Shows::Frame, "signed in, {} is shown in the frame", section.name());
            press(&mut m.ws, Act::Login(LoginAct::SignOut));
            assert_eq!(shows(&m), Shows::Login, "signed out, {} is behind the login again", section.name());
        }
    }
}

#[test]
fn a_sample_window_shows_its_frame_with_no_login() {
    let _english = crate::l10n::in_english();
    use crate::{shows, Shows};
    let m = crate::Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), azul_appkit::azlin_config::AzlinConfig::parse("{}").0.updates);
    assert_eq!(shows(&m), Shows::Frame);
}

#[test]
fn the_sidebar_names_the_account_and_offers_sign_out_after_a_sign_in() {
    let _english = crate::l10n::in_english();
    let dir = TempDir::new("login-settings");
    let mut m = manager(&dir, crate::ws_nav::Section::Overview);
    assert!(crate::ws_frame::user(&m.ws).is_empty(), "nobody signed in: the sidebar has no user area");
    press(&mut m.ws, Act::Login(LoginAct::Create));
    let user = crate::ws_frame::user(&m.ws);
    let id = m.ws.login.signed_in_id().map(azworkspace_core::account::short_id);
    assert!(!user.label.is_empty());
    assert_eq!(Some(user.label.clone()), id, "the label is the short id of the key, not a sentence");
    assert_eq!((user.settings.as_str(), user.sign_out.as_str()), ("Settings", "Sign out"));
    assert_eq!(crate::ws_frame::sidebar_plan(&m.ws, &m.ws.lines()).user, user);
    // Settings > Services no longer holds the account: it is in the sidebar on every page
    m.ws.open_section(crate::ws_nav::Section::Settings);
    m.ws.tab = 1;
    assert_eq!(m.ws.view(), crate::ws_nav::View::Services);
    let app = azul::prelude::RefAny::new(());
    let page = crate::ws_settings::page(&m, &app);
    assert!(!crate::has_id(&page, "workspace-account") && !crate::has_id(&page, "workspace-account-sign-out"));
}
