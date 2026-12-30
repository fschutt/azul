//! Headless integration tests for protected keyring and biometric capability flows through the
//! engine pump, exercising callback channels, keyring manager, and scripted biometric outcomes.

use azul_core::keyring::{
    KeyringNamespace, KeyringProtection, KeyringPrompt, KeyringRequest, KeyringResult,
};
use azul_css::AzString;
use azul_layout::{
    managers::{biometric::BiometricPrompt, stand_in_user::ScriptedOutcome},
    window::LayoutWindow,
};
use rust_fontconfig::FcFontCache;

use super::pump;

fn window() -> LayoutWindow {
    LayoutWindow::new(FcFontCache::default()).expect("a layout window")
}

/// Whether the keyring of this run is the stand-in (a debug build, or a run of a test build): a
/// test never touches the machine's own keychain.
fn keyring_is_the_stand_in() -> bool {
    cfg!(debug_assertions) || azul_core::run_mode::test_hooks().keyring_headless
}

/// A key no other test of this process uses: each test names its own (`what` differs between
/// the tests), because the stand-in's store is the process's one.
fn key(what: &str) -> AzString {
    AzString::from(format!("pump-flow/{what}"))
}

/// What a callback does and the next frame sees: queue the op, run the pump, read the answer.
fn ask(lw: &mut LayoutWindow, request: KeyringRequest) -> KeyringResult {
    lw.app_services
        .keyring
        .push_request_in(KeyringNamespace::create("org.example.PumpFlow".into()), request);
    pump(lw);
    lw.keyring_manager
        .last_result()
        .cloned()
        .expect("the pump answered the request")
}

fn prompt() -> KeyringPrompt {
    KeyringPrompt::create("Unlock your vault".into())
}

fn store(key: &AzString, secret: &str, protection: KeyringProtection) -> KeyringRequest {
    KeyringRequest::Store {
        key: key.clone(),
        secret: secret.into(),
        protection,
        prompt: prompt(),
    }
}

fn unlock(key: &AzString) -> KeyringRequest {
    KeyringRequest::Unlock {
        key: key.clone(),
        prompt: prompt(),
    }
}

fn get(key: &AzString) -> KeyringRequest {
    KeyringRequest::Get { key: key.clone() }
}

#[test]
fn a_protected_secret_goes_through_the_whole_engine_path_with_every_answer_told_apart() {
    if !keyring_is_the_stand_in() {
        return;
    }
    let mut lw = window();
    let user = lw.app_services.biometric.user.clone();
    let vault = key("vault");

    // With no enrollment, the protection level cannot be satisfied and no secret is stored.
    assert_eq!(
        ask(&mut lw, store(&vault, "s3cr3t", KeyringProtection::Biometric)),
        KeyringResult::NotEnrolled
    );
    assert_eq!(ask(&mut lw, get(&vault)), KeyringResult::NotFound);

    // The user enrolls a finger and a passcode; now it is stored, and a get never opens it.
    user.enroll(true, true);
    assert_eq!(
        ask(&mut lw, store(&vault, "s3cr3t", KeyringProtection::Biometric)),
        KeyringResult::Stored
    );
    assert_eq!(ask(&mut lw, get(&vault)), KeyringResult::WouldPrompt);

    // The sheet, with the user failing, cancelling, locking the sensor out, and then matching.
    user.script([
        ScriptedOutcome::Mismatch,
        ScriptedOutcome::Cancel,
        ScriptedOutcome::Lockout,
        ScriptedOutcome::Match,
    ]);
    assert_eq!(ask(&mut lw, unlock(&vault)), KeyringResult::Failed);
    assert_eq!(ask(&mut lw, unlock(&vault)), KeyringResult::Cancelled);
    assert_eq!(ask(&mut lw, unlock(&vault)), KeyringResult::LockedOut);
    assert_eq!(
        ask(&mut lw, unlock(&vault)),
        KeyringResult::Retrieved("s3cr3t".into())
    );

    // A finger is added: the biometric item is invalidated, store it again to go on.
    user.enrollment_changed();
    assert_eq!(ask(&mut lw, unlock(&vault)), KeyringResult::Invalidated);
    assert_eq!(ask(&mut lw, get(&vault)), KeyringResult::Invalidated);
    assert_eq!(
        ask(&mut lw, store(&vault, "again", KeyringProtection::Biometric)),
        KeyringResult::Stored
    );
    assert_eq!(
        ask(&mut lw, unlock(&vault)),
        KeyringResult::Retrieved("again".into())
    );

    // Gone for good.
    assert_eq!(ask(&mut lw, KeyringRequest::Delete { key: vault.clone() }), KeyringResult::Deleted);
    assert_eq!(ask(&mut lw, unlock(&vault)), KeyringResult::NotFound);
}

#[test]
fn the_pass_of_a_user_presence_secret_survives_a_change_of_the_fingers() {
    if !keyring_is_the_stand_in() {
        return;
    }
    let mut lw = window();
    let user = lw.app_services.biometric.user.clone();
    user.enroll(true, true);
    let token = key("token");
    assert_eq!(
        ask(&mut lw, store(&token, "t0ken", KeyringProtection::UserPresence)),
        KeyringResult::Stored
    );
    user.enrollment_changed();
    user.script([ScriptedOutcome::Passcode]);
    assert_eq!(
        ask(&mut lw, unlock(&token)),
        KeyringResult::Retrieved("t0ken".into()),
        "the passcode opens a user-presence item whatever the fingers did"
    );
}

#[test]
fn an_unprotected_secret_is_read_without_the_user_and_nothing_of_the_script_is_used() {
    if !keyring_is_the_stand_in() {
        return;
    }
    let mut lw = window();
    let user = lw.app_services.biometric.user.clone();
    user.enroll(true, true);
    user.script([ScriptedOutcome::Cancel]);
    let plain = key("plain");
    assert_eq!(
        ask(&mut lw, store(&plain, "x", KeyringProtection::DeviceUnlocked)),
        KeyringResult::Stored
    );
    assert_eq!(ask(&mut lw, get(&plain)), KeyringResult::Retrieved("x".into()));
    assert_eq!(ask(&mut lw, unlock(&plain)), KeyringResult::Retrieved("x".into()));
    assert_eq!(user.pending_outcomes(), 1, "no sheet came up");
}

/// Two windows of one app are open and the first asks. The pass of the second one comes first.
#[test]
fn an_answer_reaches_the_window_that_asked_when_another_window_runs_its_pass_first() {
    use azul_core::biometric::BiometricResult;
    use azul_layout::managers::app_services::AppServices;
    if !keyring_is_the_stand_in() {
        return;
    }
    let services = AppServices::new();
    let (mut asking, mut other) = (window(), window());
    asking.join_app(&services);
    other.join_app(&services);

    asking.app_services.keyring.push_request(get(&key("two windows")));
    let gate_is_the_stand_in = azul_core::run_mode::test_hooks().no_biometric;
    if gate_is_the_stand_in {
        asking.app_services.biometric.requests.push(BiometricPrompt::default());
    }
    pump(&mut other);
    pump(&mut asking);
    assert_eq!(other.keyring_manager.last_result(), None);
    assert_eq!(asking.keyring_manager.last_result(), Some(&KeyringResult::NotFound));
    if gate_is_the_stand_in {
        assert_eq!(other.biometric_manager.last_result(), None);
        assert_eq!(asking.biometric_manager.last_result(), Some(BiometricResult::Unavailable));
    }
}

#[test]
fn the_standalone_gate_and_the_availability_follow_the_same_scripted_user() {
    use azul_core::biometric::{BiometricKind, BiometricResult};
    let mut lw = window();
    let user = lw.app_services.biometric.user.clone();

    // With no enrollment, the prompt returns `Unavailable`. Only test-hook runs hit the stand-in;
    // normal runs would query the host sensor.
    let in_a_test_run = azul_core::run_mode::test_hooks().no_biometric;
    if in_a_test_run {
        lw.app_services.biometric.requests.push(BiometricPrompt::default());
        pump(&mut lw);
        assert_eq!(lw.biometric_manager.last_result(), Some(BiometricResult::Unavailable));
        assert_eq!(lw.biometric_manager.availability(), BiometricKind::NotAvailable);

        user.enroll(true, true);
        user.script([ScriptedOutcome::Mismatch, ScriptedOutcome::Match]);
        for want in [BiometricResult::Failed, BiometricResult::Authenticated] {
            lw.app_services.biometric.requests.push(BiometricPrompt::default());
            pump(&mut lw);
            assert_eq!(lw.biometric_manager.last_result(), Some(want));
        }
        assert_eq!(lw.biometric_manager.availability(), BiometricKind::Fingerprint);
    }
}

#[test]
fn a_permission_that_may_ask_waits_for_the_users_gesture_and_a_decided_one_is_not_asked() {
    use azul_layout::managers::permission::{Admission, Capability, PermissionState};
    let mut lw = window();
    // With no requests or mounted permissions, `pump` leaves capability state empty.
    pump(&mut lw);
    assert!(lw.permission_manager.capabilities_in_use().is_empty());
    let manager = &mut lw.permission_manager;
    manager.set_status(Capability::Camera, PermissionState::Denied);
    assert_eq!(manager.admit(Capability::Camera), Admission::Skip, "denied is not asked again");
    assert_eq!(
        manager.admit(Capability::Microphone),
        Admission::Hold,
        "an undecided one waits for a gesture"
    );
    manager.note_gesture();
    assert_eq!(manager.admit(Capability::Microphone), Admission::Go);
}

/// An answer that comes before the first layout has no callback to reach: the window has no DOM. The
/// pass must not clear its event then (`completions_can_be_heard`), or the app that asked in its create
/// callback never hears it. Android's keyring answers at once and lost its answer this way.
#[test]
fn a_window_that_has_not_laid_out_yet_hears_no_completion() {
    let lw = window();
    assert!(lw.layout_results.is_empty(), "a new window has no DOM");
    assert!(!super::completions_can_be_heard(&lw));
}
