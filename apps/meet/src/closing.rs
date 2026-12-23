//! Closing the window during a call leaves the call, as the button does: the others are told, and the service takes this device off its list.
//! The window waits for that and for the end of a recording's file, [`AT_MOST_MS`] at most.

use super::*;

/// How long the window waits for the service and for the disk, ms.
const AT_MOST_MS: u64 = 2_000;
/// How long the connections have to say that this person is gone when no service is asked, ms.
const GOODBYE_MS: u64 = 300;
/// How often it looks, ms.
const LOOK_MS: u64 = 50;

/// What the closing of the window waits for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Closing {
    /// It is not being closed.
    #[default]
    No,
    /// The service is being told, until `until_ms` of the app's clock.
    Telling { until_ms: u64 },
    /// No answer is waited for: the window goes from `from_ms` on when the recording is saved, or at `until_ms`.
    Told { from_ms: u64, until_ms: u64 },
}

impl Closing {
    /// The window may go at `now_ms`; `saving`: a recording is still being written.
    #[must_use]
    const fn may_go(self, now_ms: u64, saving: bool) -> bool {
        match self {
            Self::No => false,
            Self::Telling { until_ms } => now_ms >= until_ms,
            Self::Told { from_ms, until_ms } => now_ms >= if saving { until_ms } else { from_ms },
        }
    }
}

/// What the window does when it is asked to close.
#[must_use]
pub(crate) enum OnClose {
    /// It closes.
    Go,
    /// It stays a moment longer; the service is told with this request, if there is one to tell.
    Wait(Option<HttpJob>),
}

/// The window is asked to close, at `now_ms` of the app's clock. Asked a second time it goes at once.
pub(crate) fn ask(s: &mut MeetState, now_ms: u64) -> OnClose {
    let in_a_call = accepts_peers(s);
    // (a recording can still be written when the call was left a moment ago)
    if s.closing != Closing::No || !in_a_call && s.writing.is_none() {
        return OnClose::Go;
    }
    let job = if in_a_call { leave_meeting(s) } else { None };
    let until_ms = now_ms + AT_MOST_MS;
    let goodbye = if in_a_call { GOODBYE_MS } else { 0 };
    s.closing = if job.is_some() { Closing::Telling { until_ms } } else { Closing::Told { from_ms: now_ms + goodbye, until_ms } };
    OnClose::Wait(job)
}

/// The service answered the request to leave, whatever it said.
pub(crate) fn told(s: &mut MeetState) {
    if let Closing::Telling { until_ms } = s.closing {
        s.closing = Closing::Told { from_ms: 0, until_ms };
    }
}

pub(crate) extern "C" fn on_close_requested(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let asked = match data.downcast_mut::<MeetState>() {
        Some(mut s) => {
            // The chat as it stands goes into the meeting's folder before it is cleared.
            flush_files(&mut s, &mut info);
            let now = call_video::now_ms(&s);
            ask(&mut s, now)
        }
        None => OnClose::Go,
    };
    let OnClose::Wait(job) = asked else {
        return Update::DoNothing;
    };
    if let Some(job) = job {
        spawn_http(&mut info, data.clone(), job);
    }
    let get_time = info.get_system_time_fn();
    info.add_timer(
        TimerId::unique(),
        Timer::create(data.clone(), close_when_told, get_time).with_interval(Duration::System(SystemTimeDiff::from_millis(LOOK_MS))),
    );
    // Last: the veto rides on whatever this callback queued.
    info.prevent_window_close();
    Update::RefreshDom
}

extern "C" fn close_when_told(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let go = data.downcast_ref::<MeetState>().is_none_or(|s| s.closing.may_go(call_video::now_ms(&s), s.writing.is_some()));
    if !go {
        return TimerCallbackReturn::continue_unchanged();
    }
    info.callback_info.close_window();
    TimerCallbackReturn::terminate_unchanged()
}

#[cfg(test)]
#[path = "closing_test.rs"]
mod closing_test;
