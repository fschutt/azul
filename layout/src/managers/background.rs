//! What the app wants to go on with while none of its windows is on the screen: the platform-independent half of
//! `CallbackInfo::start_service`. The types are `azul_core::background`; a shell that can keep the app alive says so
//! ([`BackgroundService::set_support`]) and follows the changes ([`BackgroundService::take_change`]).

use alloc::sync::Arc;
use std::sync::{Mutex, MutexGuard, PoisonError};

use azul_core::background::{ServiceConfig, ServiceKind, ServiceSupport};

/// The most characters of each line of the notification: Android shows fewer.
const LINE_MAX: usize = 200;

#[derive(Debug)]
struct State {
    wanted: Option<ServiceConfig>,
    /// The shell has not heard of the last change.
    changed: bool,
    support: ServiceSupport,
}

impl Default for State {
    fn default() -> Self {
        // An iPhone stops the app, and its shell has no way to be woken yet.
        let support = if cfg!(target_os = "ios") { ServiceSupport::Unavailable } else { ServiceSupport::NotNeeded };
        Self { wanted: None, changed: false, support }
    }
}

/// The one background service of an app. The windows of the app share it (`AppServices::background`); a clone is another
/// handle on the same one.
#[derive(Debug, Clone, Default)]
pub struct BackgroundService {
    state: Arc<Mutex<State>>,
}

impl BackgroundService {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The app wants to go on as `config` says, in place of what it wanted before. Answers whether this system does it, in
    /// one of the two ways.
    pub fn start(&self, mut config: ServiceConfig) -> bool {
        let support = self.support();
        if !matches!(support, ServiceSupport::Full | ServiceSupport::PeriodicOnly) {
            return false;
        }
        for line in [&mut config.title, &mut config.text, &mut config.stop, &mut config.ended] {
            if line.as_str().chars().count() > LINE_MAX {
                *line = line.as_str().chars().take(LINE_MAX).collect::<String>().into();
            }
        }
        if support == ServiceSupport::PeriodicOnly {
            config.kind = ServiceKind::Periodic;
        }
        config.every_minutes = config.minutes();
        let mut state = self.state();
        if state.wanted.as_ref() != Some(&config) {
            state.wanted = Some(config);
            state.changed = true;
        }
        true
    }

    /// The app wants nothing in the background any more, or the person pressed the button of the notification.
    pub fn stop(&self) {
        let mut state = self.state();
        if state.wanted.take().is_some() {
            state.changed = true;
        }
    }

    /// What the app wants now.
    #[must_use]
    pub fn wanted(&self) -> Option<ServiceConfig> {
        self.state().wanted.clone()
    }

    /// What this system can do.
    #[must_use]
    pub fn support(&self) -> ServiceSupport {
        self.state().support
    }

    /// A shell says what its system can do, before the first callback of the app runs.
    pub fn set_support(&self, support: ServiceSupport) {
        self.state().support = support;
    }

    /// For the shell: what is wanted now, when that has changed since the last call. The inner `None`: nothing any more.
    #[must_use]
    pub fn take_change(&self) -> Option<Option<ServiceConfig>> {
        let mut state = self.state();
        core::mem::take(&mut state.changed).then(|| state.wanted.clone())
    }
}

#[cfg(test)]
#[path = "background_test.rs"]
mod background_test;
