use azul_core::{
    biometric::{BiometricPrompt, BiometricResult},
    keyring::{KeyringRequest, KeyringResult},
};
use rust_fontconfig::FcFontCache;

use super::*;
use crate::managers::app_services::AppServices;

/// Two windows of one app.
fn two_windows() -> [LayoutWindow; 2] {
    let services = AppServices::new();
    [(); 2].map(|()| {
        let mut window = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
        window.join_app(&services);
        window
    })
}

/// What the pass of a window does with the answers.
fn answers(window: &mut LayoutWindow) -> (Vec<BiometricResult>, Vec<KeyringResult>) {
    let services = &mut window.app_services;
    let biometric = services.biometric.take_answers(window.biometric_manager.in_flight);
    let keyring = services.keyring.take_answers(window.keyring_manager.in_flight);
    for result in &biometric {
        window.biometric_manager.set_last_result(*result);
    }
    for result in &keyring {
        window.keyring_manager.set_last_result(result.clone());
    }
    (biometric, keyring)
}

#[test]
fn an_answer_reaches_the_window_that_asked() {
    let [mut first, mut second] = two_windows();
    // Both windows wait for the keyring, the first one also for a fingerprint.
    for window in [&mut first, &mut second] {
        window.keyring_manager.mark_requests_dispatched(1);
    }
    first.biometric_manager.mark_requests_dispatched(1);
    first.app_services.keyring.results.push(KeyringResult::Retrieved("a secret".into()));
    first.app_services.biometric.results.push(BiometricResult::Authenticated);

    assert_eq!(answers(&mut second), (vec![], vec![]));
    assert_eq!(
        answers(&mut first),
        (vec![BiometricResult::Authenticated], vec![KeyringResult::Retrieved("a secret".into())])
    );
}

#[test]
fn the_heir_of_a_closed_window_gets_its_answers() {
    let [mut closing, mut heir] = two_windows();
    // The platform holds these two queues, and answers after the window closed.
    let sheet = closing.app_services.biometric.results.clone();
    let keyring = closing.app_services.keyring.results.clone();
    closing.biometric_manager.mark_requests_dispatched(1);
    closing.keyring_manager.mark_requests_dispatched(2);
    keyring.push(KeyringResult::Stored);

    assert!(heir.adopt_prompts(closing.take_prompts_for_heir()));
    drop(closing);
    assert_eq!(answers(&mut heir), (vec![], vec![KeyringResult::Stored]));
    assert!(heir.biometric_manager.has_pending_async(), "the sheet is still open");

    sheet.push(BiometricResult::Cancelled);
    keyring.push(KeyringResult::Deleted);
    assert_eq!(
        answers(&mut heir),
        (vec![BiometricResult::Cancelled], vec![KeyringResult::Deleted])
    );
    assert!(!heir.biometric_manager.has_pending_async());
    assert!(!heir.keyring_manager.has_pending_async());
    assert!(heir.app_services.biometric.results_of_closed.is_empty());
    assert!(heir.app_services.keyring.results_of_closed.is_empty());
}

/// The heir can close too, while the sheet is still open.
#[test]
fn the_answers_go_on_to_the_heir_of_the_heir() {
    let [mut closing, mut heir] = two_windows();
    let [mut last, _] = two_windows();
    let sheet = closing.app_services.biometric.results.clone();
    closing.biometric_manager.mark_requests_dispatched(1);
    assert!(heir.adopt_prompts(closing.take_prompts_for_heir()));
    assert!(last.adopt_prompts(heir.take_prompts_for_heir()));
    sheet.push(BiometricResult::Authenticated);
    assert_eq!(answers(&mut last).0, [BiometricResult::Authenticated]);
}

/// "Save and close" stores the password and closes the window in one callback.
#[test]
fn the_heir_starts_what_the_closed_window_had_only_queued() {
    let [mut closing, mut heir] = two_windows();
    closing.app_services.biometric.requests.push(BiometricPrompt::default());
    closing.app_services.keyring.push_request(KeyringRequest::Delete { key: "old".into() });

    assert!(heir.adopt_prompts(closing.take_prompts_for_heir()));
    assert_eq!(heir.app_services.biometric.requests.drain().len(), 1);
    assert_eq!(
        heir.app_services.keyring.drain_requests(),
        [KeyringRequest::Delete { key: "old".into() }]
    );
    assert!(!heir.adopt_prompts(closing.take_prompts_for_heir()), "all of it is handed over");
}
