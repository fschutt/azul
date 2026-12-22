//! An app that goes on while none of its windows is on the screen: the phone lies in a pocket, or the person is in
//! another app. The types of `CallbackInfo::start_service`.
//!
//! On a desktop nothing is needed, a hidden window's timers and threads run on. A phone stops an app some seconds after
//! it left the screen. [`ServiceConfig`] says what the app wants instead, and the system wakes it: it then hears
//! [`LifecycleEvent::CheckNow`](crate::lifecycle::LifecycleEvent::CheckNow), has some seconds for its timers and
//! threads, and posts a notification when it found something.

use azul_css::AzString;

/// How an app goes on in the background.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub enum ServiceKind {
    /// The system wakes the app every so many minutes for a short look. Nothing is shown for it. While the phone lies
    /// still the system may make the pauses longer.
    Periodic,
    /// The app runs on, with its connections open, so that a message arrives at once. Android shows a quiet notification
    /// for as long as it lasts, with a button that ends it.
    Keepalive,
}

/// What an app wants to go on with in the background (`CallbackInfo::start_service`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct ServiceConfig {
    /// The first line of the quiet notification of [`ServiceKind::Keepalive`].
    pub title: AzString,
    /// The second line: what the app does in the background.
    pub text: AzString,
    /// The label of the button that ends it.
    pub stop: AzString,
    /// What a notification says when the system ended the app to make room for others: there are no more checks until it is
    /// opened again. Empty for none.
    pub ended: AzString,
    /// Minutes from one [`LifecycleEvent::CheckNow`](crate::lifecycle::LifecycleEvent::CheckNow) to the next, held between
    /// 15 and 1440 ([`Self::minutes`]).
    pub every_minutes: u32,
    /// Woken now and then, or running on.
    pub kind: ServiceKind,
}

/// The shortest and the longest pause between two checks, in minutes. Android holds an app to one wake-up in about nine
/// minutes while the phone lies still; a quarter of an hour is what it plans for everybody.
const PAUSE_MINUTES: (u32, u32) = (15, 24 * 60);

impl ServiceConfig {
    /// A look every `every_minutes`, with nothing shown.
    #[must_use]
    pub const fn periodic(every_minutes: u32) -> Self {
        Self {
            title: AzString::from_const_str(""),
            text: AzString::from_const_str(""),
            stop: AzString::from_const_str(""),
            ended: AzString::from_const_str(""),
            every_minutes,
            kind: ServiceKind::Periodic,
        }
    }

    /// The app runs on. `title`, `text` and `stop` are the two lines and the button of the notification Android shows for it.
    #[must_use]
    pub const fn keepalive(title: AzString, text: AzString, stop: AzString) -> Self {
        Self {
            title,
            text,
            stop,
            ended: AzString::from_const_str(""),
            every_minutes: PAUSE_MINUTES.0,
            kind: ServiceKind::Keepalive,
        }
    }

    /// `text` is what a notification says when the system ended the app ([`Self::ended`]).
    #[must_use]
    pub fn with_ended(mut self, text: AzString) -> Self {
        self.ended = text;
        self
    }

    /// The pause between two checks that is kept, in minutes.
    #[must_use]
    pub fn minutes(&self) -> u32 {
        self.every_minutes.clamp(PAUSE_MINUTES.0, PAUSE_MINUTES.1)
    }
}

/// What this system can do for an app in the background (`CallbackInfo::get_service_support`).
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(C)]
pub enum ServiceSupport {
    /// The app runs on by itself (a desktop): there is nothing to switch on.
    #[default]
    NotNeeded,
    /// Both kinds.
    Full,
    /// [`ServiceKind::Periodic`] only. A `Keepalive` is taken as that.
    PeriodicOnly,
    /// Neither: the system gives this app no time in the background.
    Unavailable,
}
