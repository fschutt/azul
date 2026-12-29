//! The login screen inside the window: the start asks the keyring nothing, and the gate opens when somebody signed in.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use azul_storage::{
    keyring::{CountingKeyring, GatedKeyring, KeyringGate, KeyringStore},
    testing::TempDir,
};
use azworkspace_core::{account, admin_model::Workspace, limits::Limits};

use super::*;
use crate::{
    ws::{Maker, Services},
    ws_actions::{reduce as reduce_act, Act},
    ws_e2e::press,
    ws_keystore::{OfAccount, Owner},
    ws_lock::{Locked, Why},
    ws_login::{Refusal, Step},
};

/// The services of a real run over two keyrings that count what they are asked, behind a closed gate: the one of what the person does, and
/// the one of the timer.
fn counted() -> (Services, KeyringGate, Arc<CountingKeyring>, Arc<CountingKeyring>) {
    let (person, timer) = (Arc::new(CountingKeyring::new()), Arc::new(CountingKeyring::new()));
    let services = over(person.clone(), timer.clone());
    let gate = services.gate.clone();
    (services, gate, person, timer)
}

/// The same over these two keyrings.
fn over(person: Arc<dyn KeyringStore>, timer: Arc<dyn KeyringStore>) -> Services {
    let system = crate::ws_mac_test::somebody();
    let maker: Maker = Arc::new(move |gate, _dir, owner| {
        let behind = |keyring: &Arc<dyn KeyringStore>| -> Arc<dyn KeyringStore> { Arc::new(GatedKeyring::new(keyring.clone(), gate.clone()).of_this_session()) };
        let (asking, quiet) = (behind(&person), behind(&timer));
        let mut services = Services::sample();
        services.keyring = OfAccount::new(asking, quiet.clone(), owner);
        services.timer_keyring = OfAccount::new(quiet.clone(), quiet, owner);
        services.gate = gate.clone();
        services.secrets.system = Some(system.clone());
        // a run that looks at the real world: the start path of a user's window
        services.sample_dns = None;
        services
    });
    Services { maker: Some(maker.clone()), ..maker(&KeyringGate::closed(), Path::new(""), &Owner::not_yet()) }
}

#[test]
fn the_start_of_a_real_run_shows_the_login_and_asks_the_keyring_nothing() {
    let dir = TempDir::new("login-start-quiet");
    let (services, gate, person, timer) = counted();
    let ws = Ws::open(dir.path().to_path_buf(), services);
    assert!(ws.login.shown(), "a real run starts on the login screen");
    assert_eq!(ws.login.step, Step::Idle);
    assert_eq!(person.operations(), 0, "the keyring of the person was not asked");
    assert_eq!(timer.operations(), 0, "the keyring of the timer was not asked");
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
    assert_eq!(person.operations(), 0);
    assert_eq!((gate.refused(), gate.admitted()), (0, 0));
}

#[test]
fn create_new_account_keeps_the_key_signs_in_and_opens_the_gate() {
    let dir = TempDir::new("login-create");
    let (services, gate, person, timer) = counted();
    let mut ws = Ws::open(dir.path().to_path_buf(), services);
    press(&mut ws, Act::Login(LoginAct::Create));
    assert_eq!(gate.opened_by(), Some("create an account"));
    assert!(person.names().contains(&account::ACCOUNT_KEY_NAME.to_string()));
    assert!(!timer.names().contains(&account::ACCOUNT_KEY_NAME.to_string()), "the quiet one writes nothing");
    let signed = ws.login.account().expect("signed in").clone();
    assert!(!ws.login.shown());
    assert_eq!(account::load_file(dir.path()).map(|f| f.public.key_id), Some(signed.key_id.clone()));
    assert!(ws.notice.is_none(), "no sentence says who signed in: {:?}", ws.notice);
    // the next start shows the screen: the file says there is an account, Log in opens it
    let mut next = Ws::open(dir.path().to_path_buf(), over(person, timer));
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
    assert!(matches!(&ws.login.step, Step::Refused(Refusal::NoAccount)));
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
fn sign_out_closes_the_gate_and_the_next_start_shows_the_login() {
    let dir = TempDir::new("login-sign-out-window");
    let (services, gate, _person, _timer) = counted();
    let mut ws = Ws::open(dir.path().to_path_buf(), services);
    press(&mut ws, Act::Login(LoginAct::Create));
    assert!(gate.is_open(), "sign-in opened the keyring gate");
    crate::ws_waiting::add(&mut ws, crate::wish::Wish::Deploy("/home/anna/blog".to_string()));
    press(&mut ws, Act::Login(LoginAct::SignOut));
    assert_eq!(ws.waiting, [], "a folder of this person does not open for the next one");
    assert!(!gate.is_open(), "sign-out closed the keyring gate");
    assert!(ws.login.shown(), "the screen is back");
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-login-signed-out"));
    assert!(account::path_in(dir.path()).exists(), "the account stays");
    let (services, _gate, _person, _timer) = counted();
    assert!(Ws::open(dir.path().to_path_buf(), services).login.shown(), "the next start shows the login");
}

/// The person was away for more than five seconds (`crate::on_away`): the window asks for the sign-in, a save that runs is finished and the change after it is saved too, and what a server does goes on: nobody is asked twice.
#[test]
fn a_long_absence_signs_out_once_and_loses_no_save() {
    let dir = TempDir::new("login-suspended");
    let (services, gate, _person, _timer) = counted();
    let mut ws = Ws::open(dir.path().to_path_buf(), services);
    assert!(ws.person_left(Why::Suspended) == Locked::AsBefore, "nobody is signed in: there is nothing to do");
    press(&mut ws, Act::Login(LoginAct::Create));
    ws.workspace.name = "one".to_string();
    let running = ws.take_save().expect("a save");
    ws.workspace.name = "two".to_string();
    assert!(ws.take_save().is_none(), "the first one runs");
    ws.vm.ending = Some(3);

    assert!(ws.person_left(Why::Away) == Locked::Now);
    assert!(ws.login.shown() && !gate.is_open(), "the window asks for the sign-in");
    assert_eq!(ws.vm.ending, Some(3), "a delete on its way is still known: none is sent twice");
    assert!(ws.person_left(Why::Away) == Locked::AsBefore && ws.person_left(Why::Suspended) == Locked::AsBefore, "the app is back, and the same absence is told once more: its work is done");

    let saved = crate::ws_jobs::run(running, &Limits::default());
    let next = crate::ws_jobs::apply(&mut ws, saved);
    assert!(next.save, "the change since then is saved behind the login screen");
    let saved = crate::ws_jobs::run(ws.take_save().expect("the second save"), &Limits::default());
    crate::ws_jobs::apply(&mut ws, saved);
    assert_eq!(azworkspace_core::admin_model::load(dir.path(), &Limits::default()).expect("read").workspace.name, "two");
}

/// The folder of an owner, signed in, and the services with the key of the account.
fn owner_of(dir: &TempDir) -> Services {
    let (services, _gate, _person, _timer) = counted();
    let mut ws = Ws::open(dir.path().to_path_buf(), services);
    press(&mut ws, Act::Login(LoginAct::Create));
    ws.workspace.add_domain("example.org", &Limits::default()).unwrap();
    azworkspace_core::admin_model::save(dir.path(), &ws.workspace, &Limits::default()).unwrap();
    ws.services
}

/// Everything of the folder can be copied, the key cannot: whoever starts on a copy sees nothing and changes nothing.
#[test]
fn a_copy_of_the_folder_lets_nobody_in() {
    let dir = TempDir::new("login-copy");
    let _with_key = owner_of(&dir);
    let (services, _gate, person, _timer) = counted();
    let mut ws = Ws::open(dir.path().to_path_buf(), services);
    assert!(ws.login.shown() && ws.actor_role().is_none());
    assert_eq!(person.operations(), 0, "a start asks for no key");
    let before = ws.workspace.clone();
    ws.drafts.person_local = "anna".to_string();
    assert!(reduce_act(&mut ws, Act::AddPerson).is_empty() && reduce_act(&mut ws, Act::AddServerSheet).is_empty());
    assert_eq!(ws.workspace, before);
    press(&mut ws, Act::Login(LoginAct::LogIn));
    assert!(ws.login.shown(), "the key is not here");
    assert_eq!(ws.login.refusal(), Some(&Refusal::KeyGone));
}

/// The file with the public half of the account was lost, the key was not: signing in brings it back, and the owner is the owner.
#[test]
fn an_owner_whose_account_file_is_lost_signs_in_and_is_the_owner() {
    let dir = TempDir::new("login-file-lost");
    let services = owner_of(&dir);
    std::fs::remove_file(account::path_in(dir.path())).unwrap();
    let mut ws = Ws::open(dir.path().to_path_buf(), services);
    assert!(ws.login.shown());
    press(&mut ws, Act::Login(LoginAct::LogIn));
    assert_eq!(ws.actor_role(), Some(azworkspace_core::admin_model::Role::Owner));
    assert!(!ws.is_stranger());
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
            if install_open {
                m.ws.flows.open(crate::ws_flow::Flow::Apps);
            }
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
    let id = m.ws.login.signed_in_id().expect("signed in").to_string();
    assert_eq!(user.label, format!("Account {}", &id[..4]), "the account by its first letters, until it has a name");
    assert_eq!((user.settings.as_str(), user.sign_out.as_str()), ("Settings", "Sign out"));
    assert_eq!(crate::ws_frame::sidebar_plan(&m.ws, &m.ws.lines()).user, user);
    // Settings > Account has its name and the way to take it off this computer; Sign out is in the sidebar, on every page
    m.ws.open_view(crate::ws_nav::Section::Settings, crate::ws_nav::View::Account);
    assert_eq!((m.ws.section, m.ws.view()), (crate::ws_nav::Section::Settings, crate::ws_nav::View::Account));
    let app = azul::prelude::RefAny::new(());
    let page = crate::ws_settings::page(&m, &app);
    assert!(crate::has_id(&page, "workspace-account-forget") && !crate::has_id(&page, "workspace-account-sign-out"));
}

/// A keyring whose entry belongs to another build of the program: the quiet one is refused, and the system would hand it to the person.
struct Refusing;

impl azul_storage::keyring::KeyringStore for Refusing {
    fn get(&self, _key: &str) -> Result<Option<String>, azul_storage::keyring::KeyringError> {
        Err(azul_storage::keyring::KeyringError::Denied)
    }
    fn set(&self, _key: &str, _secret: &str) -> Result<(), azul_storage::keyring::KeyringError> {
        Err(azul_storage::keyring::KeyringError::Denied)
    }
    fn delete(&self, _key: &str) -> Result<(), azul_storage::keyring::KeyringError> {
        Err(azul_storage::keyring::KeyringError::Denied)
    }
    fn protection(&self) -> azul_storage::keyring::Protection {
        azul_storage::keyring::Protection::Os
    }
}

/// 23 December, the owner's Mac: the page said that macOS asks now, and nothing came. The job that lets it ask was thrown away with the work of
/// somebody who signed out, because the page that signs in was on the screen.
#[test]
fn a_quiet_refusal_is_followed_by_the_read_that_may_ask() {
    let dir = TempDir::new("login-asks-second");
    let (services, _gate, person, _timer) = counted();
    let mut ws = Ws::open(dir.path().to_path_buf(), services);
    press(&mut ws, Act::Login(LoginAct::Create));
    assert!(ws.login.signed_in());

    let mut ws = Ws::open(dir.path().to_path_buf(), over(person, Arc::new(Refusing)));
    assert!(ws.login.shown());
    let first = reduce_act(&mut ws, Act::Login(LoginAct::LogIn)).into_iter().find_map(|effect| if let Effect::Job(job) = effect { Some(*job) } else { None }).expect("the quiet read");
    let answer = crate::ws_jobs::run(first, &Limits::default());
    // what the window does with an answer (`ws_jobs::on_result`)
    let mut next = crate::ws_jobs::settle(&mut ws, answer);
    assert!(matches!(ws.login.step, Step::Asking(_)), "the page says what comes: {:?}", ws.login.step);
    assert_eq!(next.jobs.iter().map(crate::ws_jobs::WsJob::name).collect::<Vec<_>>(), ["login"], "the read that may ask follows");
    let answer = crate::ws_jobs::run(next.jobs.remove(0), &Limits::default());
    crate::ws_jobs::settle(&mut ws, answer);
    assert!(ws.login.signed_in(), "{:?}", ws.login.step);
}
