//! Closing the window during a call leaves the call, as the button does: the others are told, and the service takes this device off its list.
//! The window waits for that and for the end of a recording's file, [`AT_MOST_MS`] at most. Then it waits for the files
//! (`store::Files::close`).

use super::*;
use azul_pim::write_queue::MainClose;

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

/// What the look at the clock does with a close that waits for the service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
enum Look {
    /// It waits on.
    Wait,
    /// The window goes.
    Close,
    /// Somebody else has decided it: a second wish to close is with the files.
    Over,
}

impl Closing {
    /// How it stands at `now_ms`; `saving`: a recording is still being written.
    const fn look(self, now_ms: u64, saving: bool) -> Look {
        let from_ms = match self {
            Self::No => return Look::Over,
            Self::Telling { until_ms } => until_ms,
            Self::Told { from_ms, until_ms } => if saving { until_ms } else { from_ms },
        };
        if now_ms >= from_ms {
            Look::Close
        } else {
            Look::Wait
        }
    }
}

/// What the window does when it is asked to close.
#[must_use]
pub(crate) enum OnClose {
    /// It closes.
    Go,
    /// The call is left first: the window stays a moment longer, and the service is told with this request, if there is one to tell.
    Leave(Option<HttpJob>),
    /// The recording gets its end first: the window goes then, or when its time is over ([`close_when_told`]).
    FinishRecording,
    /// The files are on their way: the window goes once they landed (`data_tree::on_saved`).
    Save,
    /// What cannot be written is said; the next close goes without it.
    Tell,
}

/// The window is asked to close, at `now_ms` of the app's clock and `wall_ms` of the day: first the call is left and a recording gets
/// its end, then the files are written (the caller has queued them). Asked a second time the service is not waited for, the recording and
/// the files are.
pub(crate) fn ask(s: &mut MeetState, now_ms: u64, wall_ms: u64) -> OnClose {
    let in_a_call = accepts_peers(s);
    // (a recording can still be written when the call was left a moment ago)
    if s.closing == Closing::No && (in_a_call || s.writing.is_some()) {
        let job = if in_a_call { leave_meeting(s) } else { None };
        let until_ms = now_ms + AT_MOST_MS;
        let goodbye = if in_a_call { GOODBYE_MS } else { 0 };
        s.closing = if job.is_some() { Closing::Telling { until_ms } } else { Closing::Told { from_ms: now_ms + goodbye, until_ms } };
        return OnClose::Leave(job);
    }
    match s.closing {
        Closing::Telling { until_ms } | Closing::Told { until_ms, .. } if s.writing.is_some() && now_ms < until_ms => {
            s.closing = Closing::Told { from_ms: now_ms, until_ms };
            return OnClose::FinishRecording;
        }
        Closing::No | Closing::Telling { .. } | Closing::Told { .. } => {}
    }
    // The call is left. If the window stays, one that is joined now is left at the next close.
    s.closing = Closing::No;
    let held_back = data_tree::held_back(s);
    match s.files.close(wall_ms, held_back) {
        MainClose::Close => OnClose::Go,
        MainClose::Wait => OnClose::Save,
        MainClose::Tell => OnClose::Tell,
    }
}

/// A call begins: a close from before it, which still waits for the service or for the files, does not end it.
pub(crate) fn call_begins(s: &mut MeetState) {
    s.closing = Closing::No;
    s.files.stay_open();
}

/// The service answered the request to leave, whatever it said.
pub(crate) fn told(s: &mut MeetState) {
    if let Closing::Telling { until_ms } = s.closing {
        s.closing = Closing::Told { from_ms: 0, until_ms };
    }
}

/// The window is asked to close: the chat, the record and the transcript as they stand are queued before the call is left (that clears
/// them), and again for what came since.
pub(crate) extern "C" fn on_close_requested(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    flush_files(s, &mut info, &app);
    transcribe::flush(s, &mut info, &app);
    let now = call_video::now_ms(s);
    match ask(s, now, data_tree::wall_ms()) {
        OnClose::Go => return Update::DoNothing,
        OnClose::Leave(job) => {
            if let Some(job) = job {
                spawn_http(&mut info, app.clone(), job);
            }
            let get_time = info.get_system_time_fn();
            info.add_timer(
                TimerId::unique(),
                Timer::create(app.clone(), close_when_told, get_time).with_interval(Duration::System(SystemTimeDiff::from_millis(LOOK_MS))),
            );
        }
        OnClose::Save => {
            println!("AZMEET_CLOSE_WAITS");
            data_tree::write_on(s, &mut info, &app);
        }
        OnClose::FinishRecording | OnClose::Tell => {}
    }
    // Last: the veto rides on whatever this callback queued.
    info.prevent_window_close();
    Update::RefreshDom
}

extern "C" fn close_when_told(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let look = data.downcast_ref::<MeetState>().map_or(Look::Close, |s| s.closing.look(call_video::now_ms(&s), s.writing.is_some()));
    match look {
        Look::Wait => TimerCallbackReturn::continue_unchanged(),
        Look::Close => {
            // The window is asked once more: now the files answer.
            info.callback_info.close_window();
            TimerCallbackReturn::terminate_unchanged()
        }
        Look::Over => TimerCallbackReturn::terminate_unchanged(),
    }
}

#[cfg(test)]
#[path = "closing_test.rs"]
mod closing_test;
