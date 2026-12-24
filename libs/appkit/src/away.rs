//! "Run this when the person was at something else for more than N seconds" (feature `azul`): another app is in front, or the
//! windows of this one are hidden or minimised. What an app that must not stay open behind another one signs out with, beside
//! [`crate::suspend`], which tells of a locked screen and a sleep.
//!
//! ```rust,ignore
//! let page = away::after(page, 5, app.clone(), sign_out);
//! ```
//!
//! The dialogs and menus of the app are not something else, and neither is the question that the system asks for it (a fingerprint, the
//! password of the computer): azul says that (`CallbackInfo::get_away_ms`).
//!
//! The action runs behind the other app, once the time is up, and again when the person comes back: it has to be one that finds its
//! work done.

use azul::{
    callbacks::{CallbackType, TimerCallbackInfo, TimerCallbackReturn},
    prelude::*,
    task::{TerminateTimer, Timer, TimerId},
    time::{Duration, SystemTimeDiff},
    window::WindowEventFilter,
};

/// How often the app looks while its window does not have the focus, once the time is up or nearly.
const LOOK_MS: u64 = 500;

/// The action of an app and the time it waits for.
#[derive(Clone)]
struct Rule {
    seconds: u64,
    data: RefAny,
    act: CallbackType,
}

/// What one look asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// He is at the window, and was not away for so long: nothing more to look at.
    Here,
    /// The window does not have the focus, and he is not away for so long: look again.
    Wait,
    /// He was, or is, away for more than the time: act.
    Act,
}

/// What to do when the window has the focus or not and the person was away for `away_ms` ([`CallbackInfo::get_away_ms`]). More than
/// `seconds`: five seconds sharp are not more than five.
#[must_use]
pub const fn verdict(has_focus: bool, away_ms: u64, seconds: u64) -> Verdict {
    if away_ms > seconds.saturating_mul(1000) {
        Verdict::Act
    } else if has_focus {
        Verdict::Here
    } else {
        Verdict::Wait
    }
}

/// Whether the person is away by now for more than `seconds`, for an action that comes without him (a timer, a program that presses
/// the buttons). With the focus he is here: the length is that of an absence which ended.
#[must_use]
pub fn is_away(info: &CallbackInfo, seconds: u64) -> bool {
    !has_focus(info) && verdict(false, info.get_away_ms(), seconds) == Verdict::Act
}

fn has_focus(info: &CallbackInfo) -> bool {
    info.get_current_window_state().window_focused
}

/// `root` with `act` run on `data` whenever the person was at something else for more than `seconds`. The main window of the app does it.
#[must_use]
pub fn after(root: Dom, seconds: u64, data: RefAny, act: CallbackType) -> Dom {
    let rule = RefAny::new(Rule { seconds, data, act });
    root.with_callback(EventFilter::Window(WindowEventFilter::WindowFocusLost), rule.clone(), on_gone)
        .with_callback(EventFilter::Window(WindowEventFilter::WindowFocusReceived), rule, on_back)
}

extern "C" fn on_gone(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(rule) = data.downcast_ref::<Rule>().map(|rule| rule.clone()) else {
        return Update::DoNothing;
    };
    let get_time = info.get_system_time_fn();
    let millis = |ms| Duration::System(SystemTimeDiff::from_millis(ms));
    info.add_timer(
        TimerId::unique(),
        Timer::create(RefAny::new(rule.clone()), on_look, get_time)
            .with_delay(millis(rule.seconds.saturating_mul(1000)))
            .with_interval(millis(LOOK_MS)),
    );
    Update::DoNothing
}

/// He is back, before the first frame that shows him anything: behind another app the timer may have stood still.
extern "C" fn on_back(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some(rule) = data.downcast_ref::<Rule>().map(|rule| rule.clone()) else {
        return Update::DoNothing;
    };
    match verdict(true, info.get_away_ms(), rule.seconds) {
        Verdict::Act => (rule.act)(rule.data, info),
        Verdict::Here | Verdict::Wait => Update::DoNothing,
    }
}

extern "C" fn on_look(mut data: RefAny, info: TimerCallbackInfo) -> TimerCallbackReturn {
    let info = info.callback_info;
    let Some(rule) = data.downcast_ref::<Rule>().map(|rule| rule.clone()) else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    if has_focus(&info) {
        // the callback above has answered for it
        return TimerCallbackReturn::terminate_unchanged();
    }
    match verdict(false, info.get_away_ms(), rule.seconds) {
        Verdict::Here => TimerCallbackReturn::terminate_unchanged(),
        // a dialog of the app has the focus, or he is not away for so long
        Verdict::Wait => TimerCallbackReturn::continue_unchanged(),
        Verdict::Act => TimerCallbackReturn { should_update: (rule.act)(rule.data, info), should_terminate: TerminateTimer::Terminate },
    }
}

#[cfg(test)]
#[path = "away_test.rs"]
mod away_test;
