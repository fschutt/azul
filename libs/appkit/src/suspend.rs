//! "Run this when the app was suspended for more than N seconds" (feature `azul`): the screen locked
//! or dark, the machine asleep, a phone's app in the background. What an app that holds a signed-in
//! session signs out with.
//!
//! ```rust,ignore
//! let page = suspend::after(page, 5, app.clone(), sign_out);
//! ```
//!
//! The action runs while the app is still suspended when it can (a machine that is locked and
//! awake: the window under the lock screen has nothing to show by the time it is unlocked), else
//! first thing when the app is back, before its first frame. It can run once in each of the two,
//! so it has to be one that finds its work done.

use azul::{
    callbacks::{CallbackType, TimerCallbackInfo, TimerCallbackReturn},
    css::ApplicationEventFilter,
    dom::SessionChange,
    prelude::*,
    task::{TerminateTimer, Timer, TimerId},
    time::{Duration, SystemTimeDiff},
};

/// How often the app looks while it is suspended, once the time is up or nearly.
const LOOK_MS: u64 = 500;

/// The action of an app and the time it waits for.
struct Rule {
    seconds: u64,
    data: RefAny,
    act: CallbackType,
}

/// The looks at one suspension while it lasts.
struct Watch {
    seconds: u64,
    data: RefAny,
    act: CallbackType,
    /// How long the app had been suspended at the look before.
    before: Option<u64>,
}

/// What one look at the session asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Not suspended, or not for so long.
    Nothing,
    /// Suspended, and not long enough yet: look again.
    Wait,
    /// Suspended for more than the time: act.
    Act,
}

/// What to do on `change` (the last one the app heard) when the app has been, or was, suspended for
/// `suspended_ms`. More than `seconds`: five seconds sharp are not more than five.
#[must_use]
pub fn verdict(change: Option<SessionChange>, suspended_ms: u64, seconds: u64) -> Verdict {
    let long = suspended_ms > seconds.saturating_mul(1000);
    match change {
        None => Verdict::Nothing,
        Some(_) if long => Verdict::Act,
        Some(SessionChange::Resumed) => Verdict::Nothing,
        Some(_) => Verdict::Wait,
    }
}

/// [`verdict`] for a look WHILE the app is suspended, `before` what the look before it saw. The time
/// grows as long as the suspension lasts. A system can tell of the unlock or the wake after the app is
/// back (`Resumed`): the last change is not `Resumed` then, and the time stands still - it is that of an
/// absence whose end has answered for it. So the first look only notes the time.
#[must_use]
pub fn look(
    change: Option<SessionChange>,
    before: Option<u64>,
    suspended_ms: u64,
    seconds: u64,
) -> Verdict {
    match (change, before) {
        (None | Some(SessionChange::Resumed), _) => Verdict::Nothing,
        (_, None) => Verdict::Wait,
        (_, Some(before)) if suspended_ms <= before => Verdict::Nothing,
        _ => verdict(change, suspended_ms, seconds),
    }
}

/// `root` with `act` run on `data` whenever the app was suspended for more than `seconds`. One
/// window of the app does it for all: the session is the app's.
#[must_use]
pub fn after(root: Dom, seconds: u64, data: RefAny, act: CallbackType) -> Dom {
    root.with_callback(
        EventFilter::Application(ApplicationEventFilter::SessionChange),
        RefAny::new(Rule { seconds, data, act }),
        on_session_change,
    )
}

extern "C" fn on_session_change(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(rule) = data.downcast_ref::<Rule>() else {
        return Update::DoNothing;
    };
    match info.get_session_change().into_option() {
        Some(SessionChange::Suspended) => {
            let get_time = info.get_system_time_fn();
            let millis = |ms| Duration::System(SystemTimeDiff::from_millis(ms));
            let watch = Watch {
                seconds: rule.seconds,
                data: rule.data.clone(),
                act: rule.act,
                before: None,
            };
            info.add_timer(
                TimerId::unique(),
                Timer::create(RefAny::new(watch), on_look, get_time)
                    .with_delay(millis(rule.seconds.saturating_mul(1000)))
                    .with_interval(millis(LOOK_MS)),
            );
            Update::DoNothing
        }
        change @ Some(SessionChange::Resumed)
            if verdict(change, info.get_suspended_ms(), rule.seconds) == Verdict::Act =>
        {
            (rule.act)(rule.data.clone(), info)
        }
        _ => Update::DoNothing,
    }
}

extern "C" fn on_look(mut data: RefAny, info: TimerCallbackInfo) -> TimerCallbackReturn {
    let info = info.callback_info;
    let Some(mut watch) = data.downcast_mut::<Watch>() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let suspended_ms = info.get_suspended_ms();
    let before = watch.before.replace(suspended_ms);
    match look(info.get_session_change().into_option(), before, suspended_ms, watch.seconds) {
        // Back: the callback above answers for it.
        Verdict::Nothing => TimerCallbackReturn::terminate_unchanged(),
        Verdict::Wait => TimerCallbackReturn::continue_unchanged(),
        Verdict::Act => TimerCallbackReturn {
            should_update: (watch.act)(watch.data.clone(), info),
            should_terminate: TerminateTimer::Terminate,
        },
    }
}

#[cfg(test)]
#[path = "suspend_test.rs"]
mod suspend_test;
