//! The fingerprint prompts and keyring requests that a window has open, and what becomes of them
//! when the window closes.
//!
//! Each window has queues of its own, so an answer reaches the window that asked. When that window
//! closes first, another window of the app takes its open prompts over: a menu item "Unlock" asks
//! for the fingerprint, the menu closes, and the main window gets the answer.

use alloc::vec::Vec;

use super::{biometric::BiometricChannels, keyring::KeyringChannels, shared_queue::SharedQueue};
use crate::window::LayoutWindow;

/// What a closing window hands over: the queues its answers still arrive in, and how many answers
/// are due.
#[derive(Debug, Default)]
#[must_use = "the answers are lost unless another window adopts them"]
pub struct OpenPrompts {
    biometric: BiometricChannels,
    biometric_in_flight: u32,
    keyring: KeyringChannels,
    keyring_in_flight: u32,
}

impl LayoutWindow {
    /// Takes the open prompts out of this window, which is closing, for a window that stays open
    /// ([`Self::adopt_prompts`]).
    pub fn take_prompts_for_heir(&mut self) -> OpenPrompts {
        let services = &mut self.app_services;
        let biometric = services.biometric.for_window();
        let keyring = services.keyring.for_window();
        OpenPrompts {
            biometric: core::mem::replace(&mut services.biometric, biometric),
            biometric_in_flight: core::mem::take(&mut self.biometric_manager.in_flight),
            keyring: core::mem::replace(&mut services.keyring, keyring),
            keyring_in_flight: core::mem::take(&mut self.keyring_manager.in_flight),
        }
    }

    /// Goes on with the prompts of a window that closed: this window starts the ones that window had
    /// only queued, and takes the answers to the others. Returns whether there are any, so the shell
    /// starts the timer that looks for the answers.
    pub fn adopt_prompts(&mut self, prompts: OpenPrompts) -> bool {
        let any = prompts.biometric_in_flight > 0
            || prompts.keyring_in_flight > 0
            || prompts.biometric.has_queued_requests()
            || prompts.keyring.has_queued_requests();
        let OpenPrompts { biometric, biometric_in_flight, keyring, keyring_in_flight } = prompts;

        let ours = &mut self.app_services.biometric;
        for prompt in biometric.requests.drain() {
            ours.requests.push(prompt);
        }
        if biometric_in_flight > 0 {
            ours.results_of_closed.push(biometric.results);
            ours.results_of_closed.extend(biometric.results_of_closed);
        }
        self.biometric_manager.mark_requests_dispatched(biometric_in_flight);

        let ours = &mut self.app_services.keyring;
        for request in keyring.requests.drain() {
            ours.requests.push(request);
        }
        if keyring_in_flight > 0 {
            ours.results_of_closed.push(keyring.results);
            ours.results_of_closed.extend(keyring.results_of_closed);
        }
        self.keyring_manager.mark_requests_dispatched(keyring_in_flight);
        any
    }
}

/// The answers in `own` and in the queues of closed windows. With the last answer that is due
/// (`awaited`), the queues of the closed windows are let go of.
pub(super) fn take_answers<T>(
    own: &SharedQueue<T>,
    of_closed: &mut Vec<SharedQueue<T>>,
    awaited: u32,
) -> Vec<T> {
    let mut answers = own.drain();
    for queue in of_closed.iter() {
        answers.extend(queue.drain());
    }
    if answers.len() >= awaited as usize {
        of_closed.clear();
    }
    answers
}

#[cfg(test)]
#[path = "open_prompts_test.rs"]
mod tests;
