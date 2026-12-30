use azul::biometric::BiometricResult;
use azul_storage::testing::TempDir;
use azworkspace_core::{limits::Limits, runners_sample::sample_with_runners, secret_stores::{Scope, SecretKey}, stalwart_plan::Secret};

use super::*;
use crate::{
    ws::Services,
    ws_actions::reduce,
    ws_databases::DatabaseSheet,
    ws_jobs,
    ws_lock::{Locked, Why},
    ws_mac_test::Mac,
    ws_secrets::SecretSheet,
};

/// Presses, answers the dialog of the system with `answer` as the window does, and does the work that follows.
pub(crate) fn press_with(ws: &mut Ws, system: &SystemCheck, act: Act, answer: BiometricResult) {
    let effects = reduce(ws, act);
    assert!(matches!(effects.first(), Some(Effect::AskPerson(_))), "the dialog comes first: {effects:?}");
    system.answered(answer);
    works(ws, effects);
}

fn works(ws: &mut Ws, effects: Vec<Effect>) {
    let jobs = |effects: Vec<Effect>| effects.into_iter().filter_map(|effect| if let Effect::Job(job) = effect { Some(*job) } else { None });
    let mut queue: Vec<WsJob> = jobs(effects).collect();
    while let Some(job) = queue.pop() {
        let answer = ws_jobs::run(job, &ws.limits);
        ws.one_less();
        let next = ws_jobs::settle(ws, answer);
        queue.extend(next.jobs);
        if let Some(act) = next.act {
            queue.extend(jobs(reduce(ws, act)));
        }
    }
    ws.busy = None;
}

/// A window of a sample whose person is asked by the system.
fn asks() -> (Ws, Arc<SystemCheck>) {
    let mut ws = Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample_with_runners(), Limits::default(), Services::sample(), None);
    let system = Arc::new(SystemCheck::default());
    ws.services.secrets.system = Some(system.clone());
    (ws, system)
}

fn key() -> SecretKey {
    SecretKey { store: "local".to_string(), scope: Scope::org(), name: "NPM_TOKEN".to_string() }
}

fn show() -> Act {
    Act::Secrets(SecretsAct::Show(key()))
}

fn is_shown(ws: &Ws) -> bool {
    ws.secrets_ui.shown.is_some()
}

#[test]
fn a_yes_does_what_waited_and_holds_for_what_comes_next() {
    let (mut ws, system) = asks();
    press_with(&mut ws, &system, show(), BiometricResult::Authenticated);
    assert!(is_shown(&ws) && ws.proof.waits.is_none());
    ws.close_sheet();
    let effects = reduce(&mut ws, show());
    assert!(!effects.iter().any(|effect| matches!(effect, Effect::AskPerson(_))), "no second question so soon: {effects:?}");
    works(&mut ws, effects);
    assert!(is_shown(&ws));
}

#[test]
fn nothing_but_a_yes_opens_anything() {
    for answer in [BiometricResult::Cancelled, BiometricResult::Failed, BiometricResult::LockedOut, BiometricResult::Unavailable, BiometricResult::NotEnrolled, BiometricResult::Error] {
        let (mut ws, system) = asks();
        press_with(&mut ws, &system, show(), answer);
        assert!(!is_shown(&ws) && ws.proof.shown().is_none() && ws.notice.is_some(), "{answer:?}");
        let effects = reduce(&mut ws, show());
        assert!(matches!(effects.first(), Some(Effect::AskPerson(_))), "asked anew: {effects:?}");
    }
}

#[test]
fn the_proof_holds_for_a_short_time_and_nothing_makes_it_longer() {
    let (mut ws, _system) = asks();
    let second = Duration::from_secs(1);
    ws.proof.given_before(HOLDS - second);
    assert!(ws.proof.shown().is_some());
    let effects = reduce(&mut ws, show());
    works(&mut ws, effects);
    ws.proof.given_before(HOLDS);
    assert!(ws.proof.shown().is_none());
    assert!(matches!(reduce(&mut ws, show()).first(), Some(Effect::AskPerson(_))));
    // the clock was set back, or stood still while the computer slept
    let now = Moment::now();
    assert!(!Moment { steady: now.steady, wall: now.wall + second }.holds_at(now));
    assert!(!Moment { steady: now.steady, wall: now.wall - HOLDS }.holds_at(now));
    assert!(Moment { steady: now.steady, wall: now.wall }.holds_at(now));
}

/// The dialog stays on the screen when the window locks. Whoever answers it then opens nothing.
#[test]
fn an_answer_after_the_window_was_left_is_nobodys() {
    let leaves: [fn(&mut Ws); 2] = [
        Ws::lock,
        |ws| {
            let _drawn = ws.person_left(Why::Away);
        },
    ];
    for leave in leaves {
        let (mac, _home, mut ws) = at_home();
        let system = Arc::new(SystemCheck::default());
        ws.services.secrets.system = Some(system.clone());
        ws.proof.forget();
        let effects = reduce(&mut ws, Act::Recovery(RecoveryAct::Open));
        assert!(matches!(effects.first(), Some(Effect::AskPerson(_))), "{effects:?}");
        leave(&mut ws);
        system.answered(BiometricResult::Authenticated);
        works(&mut ws, effects);
        assert!(ws.proof.shown().is_none() && ws.recovery.code.is_none(), "nothing was opened");
        assert_eq!(ws.sheet, Sheet::None);
        drop(mac);
    }
}

#[test]
fn whoever_leaves_the_window_takes_his_proof_with_him() {
    let (_mac, _home, mut ws) = at_home();
    ws.proof.given();
    assert!(ws.person_left(Why::Away) == Locked::Now);
    assert!(ws.proof.shown().is_none());
    ws.proof.given();
    ws.lock();
    assert!(ws.proof.shown().is_none());
}

/// Somebody signed in with his key and his finger.
fn at_home() -> (Mac, TempDir, Ws) {
    let (mac, home) = (Mac::new(), TempDir::new("proof"));
    let mut ws = mac.start(&home);
    crate::ws_e2e::press(&mut ws, Act::Login(crate::ws_login::LoginAct::Create));
    assert!(ws.login.signed_in());
    (mac, home, ws)
}

#[test]
fn only_the_question_of_the_sign_in_is_a_proof() {
    let (mac, home, ws) = at_home();
    assert!(ws.proof.shown().is_none(), "the first account of a computer is made without a question");
    let mut ws = mac.start(&home);
    crate::ws_e2e::press(&mut ws, Act::Login(crate::ws_login::LoginAct::LogIn));
    assert!(ws.login.signed_in() && ws.proof.shown().is_some());
}

/// He opened something else while the dialog was there: what waited was about the sheet before.
#[test]
fn what_waited_is_not_done_in_another_place() {
    let (mut ws, system) = asks();
    ws.sheet = Sheet::Secrets(SecretSheet::New);
    let effects = reduce(&mut ws, Act::Secrets(SecretsAct::Save));
    ws.close_sheet();
    system.answered(BiometricResult::Authenticated);
    works(&mut ws, effects);
    assert!(ws.proof.shown().is_some() && ws.notice.is_none(), "nothing was tried: {:?}", ws.notice);
}

#[test]
fn one_dialog_at_a_time() {
    let (mut ws, _system) = asks();
    let first = reduce(&mut ws, show());
    assert!(!first.is_empty());
    assert!(reduce(&mut ws, Act::Secrets(SecretsAct::EditOpen(key()))).is_empty());
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-kept-check-open"));
    assert_eq!(ws.proof.waits.as_ref().map(|waiting| waiting.act.clone()), Some(show()), "the first one waits");
}

/// Every action that touches a secret, in a real window where nobody can be asked: not one goes through.
#[test]
fn no_secret_is_touched_without_a_proof() {
    let (mut ws, _system) = asks();
    ws.services.sample_dns = None;
    ws.services.secrets.system = None;
    ws.databases_ui.drafts.secret_value = Secret::new("typed");
    ws.connect_ui.drafts.token.push_str("typed");
    ws.mover.key_kept = true;
    ws.drafts.move_key.0 = "typed".to_string();
    let id = || "one".to_string();
    let acts = vec![
        show(),
        Act::Secrets(SecretsAct::EditOpen(key())),
        Act::Secrets(SecretsAct::EditReload),
        Act::Secrets(SecretsAct::EditSave),
        Act::Secrets(SecretsAct::Save),
        Act::Secrets(SecretsAct::MakeRandom),
        Act::Secrets(SecretsAct::Rotate(key())),
        Act::Secrets(SecretsAct::DeleteSecret),
        Act::Secrets(SecretsAct::DeleteStore(id())),
        Act::Secrets(SecretsAct::Connect),
        Act::Ssh(SshAct::Key(KeyAct::Delete(id()))),
        Act::Ssh(SshAct::Key(KeyAct::Replace(id()))),
        Act::Recovery(RecoveryAct::Open),
        Act::Recovery(RecoveryAct::Save),
        Act::Recovery(RecoveryAct::SaveCopy),
        Act::Team(TeamAct::AddComputer),
        Act::Site(SiteAct::Keys(KeysAct::Make)),
        Act::Site(SiteAct::Out(OutAct::Save)),
        Act::Site(SiteAct::Out(OutAct::Off)),
        Act::Databases(DatabasesAct::RotateSecret),
        Act::Databases(DatabasesAct::Add),
        Act::Databases(DatabasesAct::Bind),
        Act::Databases(DatabasesAct::Enter),
        Act::Zone(ZoneAct::Save),
        Act::Zone(ZoneAct::RemoveToken),
        Act::PageConnect(ConnectAct::SaveKey),
        Act::PageConnect(ConnectAct::ImportKey),
        Act::PageConnect(ConnectAct::SendToken),
        Act::PageConnect(ConnectAct::StopRenewal { page: id() }),
        Act::PageConnect(ConnectAct::Start),
        Act::PageConnect(ConnectAct::Enter),
        Act::Buy(BuyAct::KeySave),
        Act::Move(MoveAct::SaveKey),
        Act::Move(MoveAct::Start),
        Act::Drive(DriveAct::GiveKey),
        Act::Drive(DriveAct::TakeKey),
        Act::Mail(MailAct::Relay(RelayAct::SwitchOn)),
        Act::Mail(MailAct::Relay(RelayAct::SwitchOff(id()))),
        Act::Mail(MailAct::Port25(Port25Act::SaveKey)),
        Act::Mail(MailAct::Port25(Port25Act::ForgetKey)),
        Act::Access(AccessAct::NewPassword(id())),
        Act::Password(PasswordAct::Go),
        Act::MakeMailbox(id()),
        Act::NewSite(NewAct::NewPassword(id())),
        Act::Fleet(FleetAct::DeleteKeys),
        Act::CfKeep(id()),
        Act::CfForget(id()),
        Act::Ci(CiAct::Allow),
        Act::Ci(CiAct::Server(CiServerAct::Start)),
    ];
    let before = ws.workspace.clone();
    for act in acts {
        let mut out = Vec::new();
        ws.notice = None;
        assert_eq!(pass(&mut ws, &act, &mut out), Gate::Shut, "{act:?}");
        assert!(out.is_empty() && ws.notice.is_some(), "{act:?}: {out:?}");
        assert_ne!(wants(&ws, &act), Wants::Nothing);
    }
    assert_eq!(ws.workspace, before);
    // the forms of a database without a secret, and a first key, ask nobody
    ws.databases_ui.drafts.secret_value = Secret::new("");
    ws.mover.key_kept = false;
    for act in [Act::Databases(DatabasesAct::Add), Act::Databases(DatabasesAct::Sheet(DatabaseSheet::Add)), Act::Move(MoveAct::Start), Act::Secrets(SecretsAct::Reload), Act::CloseSheet] {
        assert_eq!(wants(&ws, &act), Wants::Nothing, "{act:?}");
    }
}
