//! The window's side of `reminders.rs`: the timer that rings what is due and hands the coming
//! reminders to the system, the notification's click, and the close that leaves AzCalendar running
//! (minimized) where nobody else would ring.
//!
//! On stdout, for scripts: `AZCAL_REMINDER <title>` when a reminder is due, `AZCAL_SCHEDULED
//! <posted> <withdrawn>` when the system was told of a change, `AZCAL_NOTIFICATION <kind> <id>`
//! when a notification was clicked, dismissed or failed, `AZCAL_KEPT_RUNNING`.

use azul::{
    notification::{Notification, NotificationEventType},
    prelude::*,
    window::{PlatformCapability, WindowFrame},
};
use chrono::{Local, Utc};

use crate::{
    reminders::{self, Held, Keeper, Memory, Planned, Told},
    settings, CalState,
};

/// The plan is made again after this time at the latest: the horizon moves on.
const PLAN_EVERY_MS: i64 = 60 * 60 * 1000;
/// Two looks further apart than this: the machine slept, or a phone had put the app away.
const SLEPT_MS: i64 = 2 * 60 * 1000;
/// How often the time of the last look is written down while nothing else is.
const REMEMBER_EVERY_MS: i64 = 10 * 60 * 1000;

/// What this run knows besides the [`Memory`].
#[derive(Debug, Default)]
pub(crate) struct Ringer {
    pub(crate) memory: Memory,
    /// The memory as last queued for its file.
    written: Memory,
    /// What this run posted last (`None`: nothing yet).
    posted: Option<Vec<Planned>>,
    /// When the plan was made, and whether something changed since.
    planned_ms: i64,
    pub(crate) dirty: bool,
    /// Notifications can be posted (or recorded, in a headless run).
    can_notify: bool,
    /// Who rings while AzCalendar is closed.
    keeper: Keeper,
    /// The right to show notifications was asked for in this run.
    asked: bool,
    /// Mod+Q: the close that follows closes.
    pub(crate) quitting: bool,
}

impl Ringer {
    pub(crate) fn new(memory: Memory) -> Ringer {
        Ringer {
            written: memory.clone(),
            memory,
            dirty: true,
            ..Ringer::default()
        }
    }

    /// Asks the platform what it does with a notification. On Android the app starts before its
    /// activity, and the answer from then would be "nothing": the window asks again.
    fn ask_the_platform(&mut self) {
        let shows = PlatformCapability::notifications();
        self.can_notify = shows.available || shows.backend.as_str().starts_with("headless");
        self.keeper = if !PlatformCapability::scheduled_notifications().available {
            Keeper::Process
        } else if cfg!(target_os = "windows") {
            Keeper::SystemForMinutes
        } else {
            Keeper::System
        };
    }
}

fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

fn notification(p: &Planned) -> Notification {
    Notification::create(p.id.as_str(), p.title.as_str())
        .with_body(p.body.as_str())
        .with_payload(p.id.as_str())
}

/// One look: what is due rings, and the plan is made again when it is old or something changed.
/// Returns whether the window's reminder line changed.
pub(crate) fn look(s: &mut CalState, info: &mut CallbackInfo) -> bool {
    let now = now_ms();
    let since = now - s.ringer.memory.seen_ms;
    if s.ringer.posted.is_none() || !(0..SLEPT_MS).contains(&since) {
        s.ringer.ask_the_platform();
        s.ringer.dirty = true;
    }
    let shown = ring_what_is_due(s, info, now);
    if s.ringer.dirty || !(0..PLAN_EVERY_MS).contains(&(now - s.ringer.planned_ms)) {
        hand_over(s, info);
    }
    s.ringer.memory.seen_ms = now;
    remember(s);
    shown
}

/// Every reminder that is due: a line in the window, one after the other, and a notification
/// unless it rang already (`reminders::told`).
fn ring_what_is_due(s: &mut CalState, info: &mut CallbackInfo, now: i64) -> bool {
    let due = reminders::due(&s.events, now, &Local, &s.ringer.memory, |e| s.shows(e));
    let running = s.ringer.posted.is_some();
    let mut notifications = 0;
    for d in due {
        let Some(event) = s.events.iter().find(|e| e.id == d.ring.event) else {
            continue;
        };
        println!("AZCAL_REMINDER {}", azul_appkit::said::words(&event.title));
        let given = s.ringer.memory.holds(&d.ring);
        let told = reminders::told(given, s.ringer.keeper, running, d.ring.at_ms, now);
        if told == Told::No && s.ringer.can_notify && notifications < reminders::BUDGET {
            notifications += 1;
            info.post_notification(notification(&reminders::said(&d.ring, event, s.today)));
        }
        // The system said it while nobody was here: the line would say it late a second time.
        if !(told == Told::Yes && d.late) {
            s.reminders_waiting.push_back((d.ring.event.clone(), d.ring.day));
        }
        s.ringer.memory.rang(&d.ring, now);
    }
    // An event deleted meanwhile reminds of nothing.
    let before = s.reminder.clone();
    if s.reminder.as_ref().is_some_and(|(id, _)| s.event_index(id).is_none()) {
        s.reminder = None;
    }
    if s.reminder.is_none() {
        s.reminder = crate::next_reminder(&mut s.reminders_waiting, |id| {
            s.events.iter().any(|e| e.id == id)
        });
    }
    s.reminder != before
}

/// Hands the system the reminders of the coming days: what is new or different, and takes back
/// what is gone.
pub(crate) fn hand_over(s: &mut CalState, info: &mut CallbackInfo) {
    let now = now_ms();
    if !s.ringer.can_notify {
        s.ringer.ask_the_platform();
    }
    let next = if s.ringer.can_notify {
        reminders::plan(&s.events, now, &Local, |e| s.shows(e))
    } else {
        Vec::new()
    };
    let (post, withdraw) =
        reminders::changes(s.ringer.posted.as_deref(), &s.ringer.memory.held, &next, now);
    for id in &withdraw {
        info.withdraw_notification(id.as_str());
    }
    for p in &post {
        info.post_notification(
            notification(p).with_deliver_at(u64::try_from(p.at_ms).unwrap_or(0)),
        );
    }
    if !post.is_empty() || !withdraw.is_empty() {
        println!("AZCAL_SCHEDULED {} {}", post.len(), withdraw.len());
    }
    // The first reminder is when the system is asked for the right to ring it.
    if !post.is_empty() && !s.ringer.asked {
        s.ringer.asked = true;
        info.request_notification_permission();
    }
    // What was given and is not over yet stays known: a look a moment after its time finds that
    // it rang.
    let ringer = &mut s.ringer;
    ringer
        .memory
        .held
        .retain(|h| h.at_ms <= now && h.at_ms > now - PLAN_EVERY_MS * 24);
    ringer.memory.held.extend(next.iter().map(|p| Held {
        id: p.id.clone(),
        at_ms: p.at_ms,
    }));
    ringer.posted = Some(next);
    ringer.planned_ms = now;
    ringer.dirty = false;
}

/// Queues the memory's file when it says something new (the time of the last look alone only now
/// and then).
fn remember(s: &mut CalState) {
    let (memory, written) = (&s.ringer.memory, &s.ringer.written);
    if memory.says_the_same(written) && (memory.seen_ms - written.seen_ms).abs() < REMEMBER_EVERY_MS {
        return;
    }
    s.ringer.written = s.ringer.memory.clone();
    let bytes = s.ringer.memory.to_bytes();
    s.data_writes.put(reminders::FILE_NAME.to_string(), bytes);
}

/// The window is asked to close and nothing waits to be written: whether AzCalendar goes on
/// running, minimized, because coming reminders would ring nowhere else.
pub(crate) fn stays(s: &mut CalState, info: &mut CallbackInfo) -> bool {
    let nobody_else = s.ringer.keeper == Keeper::Process && s.ringer.memory.awaits_any(now_ms());
    if s.ringer.quitting || !s.ringer.can_notify || !nobody_else || !s.keep_running {
        return false;
    }
    let mut state = info.get_current_window_state();
    state.flags.frame = WindowFrame::Minimized;
    info.modify_window_state(state);
    s.notice = crate::l10n::say("azcalendar-kept-running", &[]);
    println!("AZCAL_KEPT_RUNNING");
    true
}

/// The app's notification handler: a click - also the one that started AzCalendar - shows the
/// event.
pub(crate) extern "C" fn on_notification(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(event) = info.get_notification_event().into_option() else {
        return Update::DoNothing;
    };
    let Some(mut guard) = data.downcast_mut::<CalState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let payload = event.payload.as_str();
    let Some((id, day)) = reminders::parse_id(payload) else {
        return Update::DoNothing;
    };
    match event.kind {
        NotificationEventType::Activated | NotificationEventType::ActionInvoked => {
            println!("AZCAL_NOTIFICATION activated {payload}");
            let mut state = info.get_current_window_state();
            if state.flags.frame == WindowFrame::Minimized {
                state.flags.frame = WindowFrame::Normal;
                info.modify_window_state(state);
            }
            if s.event_index(&id).is_none() {
                return Update::DoNothing;
            }
            s.backstage = None;
            s.set_anchor(day);
            if s.reminder.as_ref() == Some(&(id.clone(), day)) {
                crate::dismiss_reminder(s);
            }
            s.selected = Some((id, day));
            Update::RefreshDom
        }
        NotificationEventType::Dismissed => {
            println!("AZCAL_NOTIFICATION dismissed {payload}");
            Update::DoNothing
        }
        NotificationEventType::Failed => {
            println!("AZCAL_NOTIFICATION failed {payload}");
            eprintln!("[azcalendar] a reminder was not shown: {}", event.reason.as_str());
            // Nobody keeps it: the window's line says it, and the next plan tries again.
            s.ringer.memory.held.retain(|h| h.id != payload);
            if let Some(posted) = s.ringer.posted.as_mut() {
                posted.retain(|p| p.id != payload);
            }
            Update::DoNothing
        }
    }
}

/// The reminder in the window was dismissed: the system's notification has nothing more to say. One
/// that is still to come under the same id (the event was put off to later that day) stays.
pub(crate) fn seen(s: &CalState, info: &mut CallbackInfo, event: &str, day: chrono::NaiveDate) {
    let id = reminders::ring_id(event, day);
    if !s.ringer.memory.awaits(&id, now_ms()) {
        info.withdraw_notification(id.as_str());
    }
}

/// The switch of Options: AzCalendar goes on running when its window is closed.
pub(crate) fn set_keep_running(s: &mut CalState, on: bool) {
    s.keep_running = on;
    s.save_setting(&settings::line(settings::KEEP_RUNNING_KEY, if on { "1" } else { "0" }));
}
