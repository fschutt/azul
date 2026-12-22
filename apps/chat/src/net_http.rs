//! The requests to the meeting service, on threads: `http_request` blocks, so each request runs on a thread of its own and its answer
//! is queued for the window's thread, which hands it to the room (`net.rs`) and applies what it changed (`engine.rs`).
//!
//! A timer (every [`TICK_MS`]) asks every conversation for its next request. One request per conversation is in flight at a time
//! (the room's state machine sees to it), so a slow service costs a thread per conversation and no more. One more thread waits with
//! the request that the service holds until something changes (net_watch.rs).

use azul::{
    callbacks::{CallbackInfo, TimerCallbackInfo, TimerCallbackReturn},
    http::{HttpGetResult, HttpMethod, HttpRequestConfig},
    prelude::*,
    task::{Thread, ThreadId, ThreadReceiver, ThreadSender, Timer, TimerId},
    time::{Duration, SystemTimeDiff},
    vec::U8Vec,
};

use crate::{
    engine,
    net::{Job, What},
    ui::{scroll_later, wall_ms, ChatApp},
};

/// How often the conversations are asked for a request to send (ms).
pub(crate) const TICK_MS: u64 = 250;
/// What AzChat calls itself on the meeting service.
const USER_AGENT: &str = concat!("AzChat/", env!("CARGO_PKG_VERSION"));

/// A request and the app that gets its answer.
struct ThreadInit {
    job: Job,
    app: RefAny,
}

/// What a finished request resumes with.
struct Reply {
    app: RefAny,
    room: String,
    what: What,
}

/// The method of a request.
fn method_of(name: &str) -> HttpMethod {
    match name {
        "POST" => HttpMethod::Post,
        "PUT" => HttpMethod::Put,
        "DELETE" => HttpMethod::Delete,
        _ => HttpMethod::Get,
    }
}

/// Runs one request: it blocks here, then its answer is queued for `on_answer` on the window's thread.
extern "C" fn http_thread(mut init: RefAny, _sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some((job, reply)) = init.downcast_ref::<ThreadInit>().map(|i| {
        (i.job.clone(), Reply { app: i.app.clone(), room: i.job.room.clone(), what: i.job.what.clone() })
    }) else {
        return;
    };
    let mut config = HttpRequestConfig::create()
        .with_timeout(job.timeout_secs)
        .with_user_agent(USER_AGENT)
        .with_header("accept", "application/json");
    for (name, value) in job.headers {
        config = config.with_header(name, value);
    }
    let _request = config.http_request(
        method_of(job.method),
        job.url.as_str(),
        U8Vec::from(job.body),
        "application/json",
        RefAny::new(reply),
        on_answer,
    );
}

/// Starts `job` on a thread; its answer comes to the app.
pub(crate) fn spawn(info: &mut CallbackInfo, app: &RefAny, job: Job) {
    let init = RefAny::new(ThreadInit { job, app: app.clone() });
    info.add_thread(ThreadId::unique(), Thread::create(init, RefAny::new(()), http_thread));
}

/// The status and the body text of a finished request (no status: nothing answered).
fn reply_of(result: RefAny) -> (Option<u16>, String) {
    let Some(answer) = HttpGetResult::downcast(result).into_option() else {
        return (None, String::new());
    };
    match answer.result.into_result() {
        Ok(response) => (
            Some(response.status_code),
            response.body_as_string().into_option().map(|body| body.as_str().to_string()).unwrap_or_default(),
        ),
        Err(_) => (None, String::new()),
    }
}

/// A request finished: the answer goes to the room, what it changed to the window.
extern "C" fn on_answer(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some((mut app, room, what)) = data.downcast_ref::<Reply>().map(|r| (r.app.clone(), r.room.clone(), r.what.clone())) else {
        return Update::DoNothing;
    };
    let (status, body) = reply_of(result);
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<ChatApp>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let Some(me) = s.identity.as_ref() else {
        return Update::DoNothing;
    };
    let answered = s.net.answered(me, &room, &what, status, &body, wall_ms());
    let mut changed = false;
    for (room, _) in &answered {
        changed |= engine::settle_unsent(s, room);
    }
    s.net.reap();
    for (room, changes) in &answered {
        changed |= engine::apply(s, &mut info, room, changes);
    }
    if s.wants_scroll() {
        scroll_later(&mut info, &handle);
    }
    if changed {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// Every [`TICK_MS`]: each conversation's next request.
extern "C" fn tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let mut shown = false;
    let front = info.callback_info.get_current_window_flags().has_focus;
    let jobs = match data.downcast_mut::<ChatApp>() {
        Some(mut guard) => {
            let s = &mut *guard;
            shown = s.look_around(wall_ms()) || s.pictures.waits();
            s.net.set_front(front);
            // "In the background" is the person's word that their key is read without them: on the phones that have the setting its read
            // asks nothing. Else the app would look for messages in the background and open none.
            if s.locked() && azul_appkit::background::chosen(&s.kit) != azul_appkit::background::InBackground::Off {
                crate::identity::unlock(s, &mut info.callback_info);
            }
            match s.identity.as_ref() {
                Some(me) if s.net.enabled() => s.net.jobs(me, wall_ms(), s.current.as_deref()),
                _ => Vec::new(),
            }
        }
        None => Vec::new(),
    };
    for job in jobs {
        spawn(&mut info.callback_info, &data, job);
    }
    if shown {
        TimerCallbackReturn::continue_and_refresh_dom()
    } else {
        TimerCallbackReturn::continue_unchanged()
    }
}

/// Starts the timer that sends the conversations' requests (once, with the window).
pub(crate) fn start_tick(info: &mut CallbackInfo, app: &RefAny) {
    let timer = Timer::create(app.clone(), tick, info.get_system_time_fn())
        .with_interval(Duration::System(SystemTimeDiff::from_millis(TICK_MS)));
    info.add_timer(TimerId::unique(), timer);
}
