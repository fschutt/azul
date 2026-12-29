//! Application-level hotplug events — devices and monitors arriving or leaving.
//!
//! These differ from every other manager in this directory: they are not
//! per-node and not hit-tested. A monitor being unplugged belongs to the
//! application, not to whichever node happened to be under the cursor, so the
//! events dispatch at the root and reach subscribers by propagation. That is
//! what the `ApplicationEventFilter` family is for.
//!
//! The family was structurally unreachable before this arc — `matches_filter_phase`
//! returned a flat `false` for it — so nothing had ever needed a producer and
//! no queue existed for the shells to push into. This is that queue.
//!
//! Gamepads do NOT go through here: `GamepadManager` already owns pad state and
//! detects its own arrive/leave edges, so routing them here as well would
//! double-fire.

use alloc::vec::Vec;
use std::time::Duration;

use azul_core::{
    dom::DomNodeId,
    events::{EventData, EventProvider, EventSource, EventType, SessionChange, SyntheticEvent},
    task::Instant,
};

use super::{
    away::{AwayWatch, ForeignDialog, InFront, Look},
    suspend::{whole_ms, Cover, Moment, SuspendCause, SuspendWatch},
};

/// What kind of thing was plugged or unplugged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotplugKind {
    /// An input device (keyboard, pointer, touch, tablet tool or pad).
    Device,
    /// A display.
    Monitor,
}

/// One hotplug transition awaiting emission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hotplug {
    /// Device or monitor.
    pub kind: HotplugKind,
    /// `true` = arrived, `false` = left.
    pub connected: bool,
}

/// Raw pointer motion awaiting dispatch, in device units.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PendingRawMotion {
    pub dx: f64,
    pub dy: f64,
    pub device_id: u64,
}

/// Collects hotplug transitions from the platform backends and yields them as
/// `ApplicationEventFilter` events.
// No Eq: raw motion is f64, and a float has no total equality.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DeviceEventManager {
    pending: Vec<Hotplug>,
    /// Raw motion accumulated since the last drain. Coalesced rather than
    /// queued: a gaming mouse reports up to 1000 times a second, and one
    /// callback per report would swamp an app that only wants to know how far
    /// the pointer moved this frame.
    pending_raw_motion: Option<PendingRawMotion>,
    /// The raw motion the pass that runs now tells of, which `CallbackInfo::get_raw_mouse_motion` answers.
    told_raw_motion: Option<PendingRawMotion>,
    /// The session change (the screen locked, the machine sleeps) this pass
    /// tells of. One per pass: `CallbackInfo::get_session_change` answers ONE
    /// change, and a lock then an unlock are two things the app must do.
    pending_session: Option<SessionChange>,
    /// The session change delivered last, which
    /// `CallbackInfo::get_session_change` answers.
    last_session: Option<SessionChange>,
    /// How long the suspension that ended last was, in ms: the length a
    /// `SessionChange::Resumed` came with.
    last_suspended_ms: u64,
    /// A pass that tells of a session change runs: a frame made inside of it asks for no other
    /// ([`Self::set_telling_session`]).
    telling_session: bool,
    /// How far into the app's session log this window has read
    /// ([`Self::read_next_session_change`]).
    session_seen: u64,
}

impl DeviceEventManager {
    /// A window's manager; it reads its own session log from the start until
    /// [`Self::use_session_log`] points it at its app's.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The window joined the app whose session changes `log` holds: it hears
    /// the changes from now on, not the ones before it joined.
    pub fn use_session_log(&mut self, log: &SessionLog) {
        self.session_seen = log.position();
    }

    /// Record that an input device arrived or left.
    ///
    /// Called from the backends that can actually observe it: Wayland
    /// `wl_seat.capabilities` and the `zwp_tablet_seat_v2` add/remove events,
    /// X11 `XI_HierarchyChanged`, Win32 `WM_DEVICECHANGE`.
    pub fn note_device(&mut self, connected: bool) {
        self.pending.push(Hotplug {
            kind: HotplugKind::Device,
            connected,
        });
    }

    /// Record that a monitor arrived or left.
    ///
    /// Wayland gets this from `wl_registry.global`/`global_remove` for
    /// `wl_output`, Win32 from `WM_DISPLAYCHANGE`, macOS from
    /// `NSApplicationDidChangeScreenParameters`, X11 from `RandR`.
    pub fn note_monitor(&mut self, connected: bool) {
        self.pending.push(Hotplug {
            kind: HotplugKind::Monitor,
            connected,
        });
    }

    /// Record a monitor-count change as the arrivals/departures it implies.
    ///
    /// The backends mostly learn "the display topology changed, here is the
    /// new list" rather than "monitor X left", so this turns a before/after
    /// count into events. Equal counts emit nothing — a resolution or
    /// position change is `WindowMonitorChanged`, not a hotplug.
    pub fn note_monitor_count_change(&mut self, before: usize, after: usize) {
        for _ in before..after {
            self.note_monitor(true);
        }
        for _ in after..before {
            self.note_monitor(false);
        }
    }

    /// Accumulate raw pointer motion. Called by the backends while the
    /// pointer is locked.
    pub fn note_raw_motion(&mut self, dx: f64, dy: f64, device_id: u64) {
        let e = self.pending_raw_motion.get_or_insert(PendingRawMotion {
            dx: 0.0,
            dy: 0.0,
            device_id,
        });
        e.dx += dx;
        e.dy += dy;
        e.device_id = device_id;
    }

    /// Read the accumulated raw motion without consuming it.
    #[must_use]
    pub const fn peek_raw_motion(&self) -> Option<PendingRawMotion> {
        self.pending_raw_motion
    }

    /// The pass that collected the accumulated raw motion tells the app of it: no later pass does again, and a callback
    /// of this one reads it ([`Self::told_raw_motion`]).
    pub const fn tell_raw_motion(&mut self) {
        self.told_raw_motion = self.pending_raw_motion.take();
    }

    /// The raw motion a callback of the pass that runs now is told of.
    #[must_use]
    pub const fn told_raw_motion(&self) -> Option<PendingRawMotion> {
        self.told_raw_motion
    }

    /// The pass is over ([`Self::tell_raw_motion`]).
    pub const fn forget_told_raw_motion(&mut self) {
        self.told_raw_motion = None;
    }

    /// Whether anything is queued (lets a backend skip the drain entirely).
    #[must_use]
    pub const fn has_pending(&self) -> bool {
        !self.pending.is_empty() || self.pending_session.is_some()
    }

    /// Drain the queue.
    pub fn take_pending(&mut self) -> Vec<Hotplug> {
        core::mem::take(&mut self.pending)
    }

    /// Tell of a session change with the events of this pass (the platform backends push into the
    /// app's [`SessionLog`]; [`Self::read_next_session_change`] moves those here).
    pub fn note_session(&mut self, change: SessionChange) {
        self.pending_session = Some(change);
        self.last_session = Some(change);
    }

    /// The session change delivered last, `None` before the first.
    #[must_use]
    pub const fn last_session(&self) -> Option<SessionChange> {
        self.last_session
    }

    /// How long the suspension this window heard the end of last was, in ms.
    #[must_use]
    pub const fn last_suspended_ms(&self) -> u64 {
        self.last_suspended_ms
    }

    /// Whether a pass that tells of a session change runs now.
    #[must_use]
    pub const fn is_telling_session(&self) -> bool {
        self.telling_session
    }

    /// The shell's word for [`Self::is_telling_session`].
    pub const fn set_telling_session(&mut self, telling: bool) {
        self.telling_session = telling;
    }

    /// Take the session change this pass told of.
    pub fn take_pending_session(&mut self) -> Option<SessionChange> {
        self.pending_session.take()
    }

    /// Whether `log` holds a session change this window has not read.
    #[must_use]
    pub fn session_change_is_waiting(&self, log: &SessionLog) -> bool {
        log.position() > self.session_seen
    }

    /// Take the NEXT session change `log` (the app's) holds since this window
    /// last read it, for this pass's events; `false` when there is none.
    /// Every window reads the log for itself: a lock is the application's,
    /// not one window's.
    pub fn read_next_session_change(&mut self, log: &SessionLog) -> bool {
        let Some((position, entry)) = log.next_after(self.session_seen) else {
            return false;
        };
        self.session_seen = position + 1;
        if let Some(ms) = entry.suspended_ms {
            self.last_suspended_ms = ms;
        }
        self.note_session(entry.change);
        true
    }
}

/// How many session changes the log keeps for windows that have not read
/// them yet; a window misses only changes older than its last pass by more.
const SESSION_LOG_LEN: usize = 32;

/// The session changes of one app, as the platform's observers report them
/// from their own threads (a workspace notification, a D-Bus signal, a
/// window message): the last few with their positions, and the suspension
/// they add up to. Every window of the app reads it for itself
/// ([`DeviceEventManager::read_next_session_change`]); a clone is another
/// handle on the SAME log.
#[derive(Debug, Clone, Default)]
pub struct SessionLog {
    entries: alloc::sync::Arc<std::sync::Mutex<SessionEntries>>,
}

/// One change of a [`SessionLog`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionEntry {
    /// What happened.
    pub change: SessionChange,
    /// The length of the suspension that ended, for `SessionChange::Resumed`.
    pub suspended_ms: Option<u64>,
}

/// What a [`SessionLog`] keeps behind its lock.
#[derive(Debug, Default)]
struct SessionEntries {
    /// The position the next change takes.
    next: u64,
    /// The last few changes, each with its position, oldest first.
    kept: Vec<(u64, SessionEntry)>,
    /// What keeps the app from its user now.
    watch: SuspendWatch,
    /// Whether the person is at another program ([`super::away`]).
    away: AwayWatch,
}

impl SessionEntries {
    fn add(&mut self, change: SessionChange, suspended_ms: Option<u64>) {
        let position = self.next;
        self.next += 1;
        self.kept.push((position, SessionEntry { change, suspended_ms }));
        if self.kept.len() > SESSION_LOG_LEN {
            self.kept.remove(0);
        }
    }

    fn begin(&mut self, cause: SuspendCause, now: Moment) {
        if self.watch.begin(cause, now) {
            self.add(SessionChange::Suspended, None);
        }
    }

    fn resumed(&mut self, after: Option<Duration>) {
        if let Some(after) = after {
            self.add(SessionChange::Resumed, Some(whole_ms(after)));
        }
    }
}

impl SessionLog {
    /// A new, empty log of its own, shared with nobody.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn with<R>(&self, f: impl FnOnce(&mut SessionEntries) -> R) -> R {
        f(&mut self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner))
    }

    /// Log one session change for every window's next pass. A lock and a sleep begin a
    /// suspension and their counterparts end it: `Suspended` and `Resumed` follow by themselves.
    pub fn push(&self, change: SessionChange) {
        self.push_at(change, Moment::now());
    }

    /// [`Self::push`] at a moment of the caller's clocks.
    pub fn push_at(&self, change: SessionChange, now: Moment) {
        self.with(|log| {
            log.add(change, None);
            match change {
                SessionChange::Locked => log.begin(SuspendCause::Lock, now),
                SessionChange::WillSleep => log.begin(SuspendCause::Sleep, now),
                SessionChange::Unlocked => {
                    let after = log.watch.end(SuspendCause::Lock, now);
                    log.resumed(after);
                }
                SessionChange::Woke => {
                    let after = log.watch.end(SuspendCause::Sleep, now);
                    log.resumed(after);
                }
                // Said by the log itself, never by a platform.
                SessionChange::Suspended | SessionChange::Resumed => {}
            }
        });
    }

    /// A cause that has no session change of its own (the displays, a phone's background) began
    /// (`holds`) or ended.
    pub fn suspend(&self, cause: SuspendCause, holds: bool) {
        self.suspend_at(cause, holds, Moment::now());
    }

    /// [`Self::suspend`] at a moment of the caller's clocks.
    pub fn suspend_at(&self, cause: SuspendCause, holds: bool, now: Moment) {
        self.with(|log| {
            if holds {
                log.begin(cause, now);
            } else {
                let after = log.watch.end(cause, now);
                log.resumed(after);
            }
        });
    }

    /// A phone's app left the screen, and `cover` is there now. Its return is the end of
    /// [`SuspendCause::Background`].
    pub fn left_the_screen(&self, cover: Cover) {
        self.left_the_screen_at(cover, Moment::now());
    }

    /// [`Self::left_the_screen`] at a moment of the caller's clocks.
    pub fn left_the_screen_at(&self, cover: Cover, now: Moment) {
        self.with(|log| match cover {
            Cover::OwnPicker | Cover::OwnSignIn => {
                if log.watch.own_picker_covers(now) {
                    log.add(SessionChange::Suspended, None);
                }
            }
            Cover::AnythingElse => log.begin(SuspendCause::Background, now),
        });
    }

    /// The screen of a phone went dark ([`SuspendWatch::screen_went_off`]).
    pub fn screen_went_off(&self) {
        self.screen_went_off_at(Moment::now());
    }

    /// [`Self::screen_went_off`] at a moment of the caller's clocks.
    pub fn screen_went_off_at(&self, now: Moment) {
        self.with(|log| {
            if log.watch.screen_went_off(now) {
                log.add(SessionChange::Suspended, None);
            }
        });
    }

    /// Compare the clocks: a sleep nobody announced is logged as `Resumed`
    /// ([`SuspendWatch::look`]).
    pub fn look_at_the_clocks(&self) {
        self.look_at(Moment::now());
    }

    /// [`Self::look_at_the_clocks`] at a moment of the caller's clocks.
    pub fn look_at(&self, now: Moment) {
        self.with(|log| {
            if log.watch.picker_is_no_excuse(now) {
                log.add(SessionChange::Suspended, None);
            }
            let after = log.watch.look(now);
            log.resumed(after);
        });
    }

    /// The user pressed a key or a button in the app: a suspension whose end the platform did not
    /// say is over. The press that locks the screen is not one: it counts from a second on.
    pub fn user_is_here(&self) {
        self.user_is_here_at(Moment::now());
    }

    /// [`Self::user_is_here`] at a moment of the caller's clocks.
    pub fn user_is_here_at(&self, now: Moment) {
        self.with(|log| {
            if log.watch.lasting(now).is_some_and(|d| d >= Duration::from_secs(1)) {
                let after = log.watch.user_is_here(now);
                log.resumed(after);
            }
        });
    }

    /// Log a whole suspension of `ms` milliseconds that is over: what a scenario plays
    /// (the debug op `suspend`).
    pub fn play_suspension(&self, ms: u64) {
        self.with(|log| {
            log.add(SessionChange::Suspended, None);
            log.add(SessionChange::Resumed, Some(ms));
        });
    }

    /// How long the app has been suspended by now, in ms; `None` while it is not.
    #[must_use]
    pub fn suspended_for_ms(&self) -> Option<u64> {
        self.with(|log| log.watch.lasting(Moment::now()).map(whole_ms))
    }

    /// A window looks whether the person is at the app ([`AwayWatch::look`]).
    pub fn look_who_is_in_front(&self, look: Look) {
        self.look_who_is_in_front_at(look, Moment::now());
    }

    /// [`Self::look_who_is_in_front`] at a moment of the caller's clocks.
    pub fn look_who_is_in_front_at(&self, look: Look, now: Moment) {
        self.with(|log| log.away.look(look, now));
    }

    /// A window of the app is gone ([`AwayWatch::window_closed`]).
    pub fn window_closed(&self, window: u64) {
        self.with(|log| log.away.window_closed(window, Moment::now()));
    }

    /// The system asks the person something for this app until [`Self::question_closes`].
    pub fn question_opens(&self) {
        self.with(|log| log.away.question_opens());
    }

    /// The question of [`Self::question_opens`] is over.
    pub fn question_closes(&self) {
        self.with(|log| log.away.question_closes(Moment::now()));
    }

    /// Whether the app waits for a sign-in in the browser ([`AwayWatch::is_signing_in`]).
    #[must_use]
    pub fn is_signing_in(&self) -> bool {
        self.with(|log| log.away.is_signing_in(Moment::now()))
    }

    /// How long the person has been at another program, in ms; when he is back, how long he was the last time.
    #[must_use]
    pub fn away_for_ms(&self) -> u64 {
        self.with(|log| whole_ms(log.away.length(Moment::now())))
    }

    /// The position the next session change will take.
    #[must_use]
    pub fn position(&self) -> u64 {
        self.with(|log| log.next)
    }

    /// The first session change at or after `seen`, with its position.
    #[must_use]
    pub fn next_after(&self, seen: u64) -> Option<(u64, SessionEntry)> {
        self.with(|log| log.kept.iter().find(|(position, _)| *position >= seen).copied())
    }
}

/// The place of one window in the app's log, for the question who is in front. The focus of a window that is gone goes with it.
#[derive(Debug)]
pub struct WindowSeat {
    log: SessionLog,
    window: u64,
}

impl WindowSeat {
    /// The place of the window with the number `window` in the app whose log this is.
    #[must_use]
    pub fn new(log: &SessionLog, window: u64) -> Self {
        Self { log: log.clone(), window }
    }

    /// The window looks who is in front.
    pub fn look(&self, has_focus: bool, in_front: InFront, dialog: ForeignDialog) {
        self.log.look_who_is_in_front(Look { window: self.window, has_focus, in_front, dialog });
    }
}

impl Drop for WindowSeat {
    fn drop(&mut self) {
        self.log.window_closed(self.window);
    }
}

/// A question of the system for this app that is open now: over when this goes.
#[derive(Debug)]
pub struct OpenQuestion {
    log: SessionLog,
}

impl OpenQuestion {
    /// Before the system is asked.
    #[must_use]
    pub fn new(log: &SessionLog) -> Self {
        log.question_opens();
        Self { log: log.clone() }
    }
}

impl Drop for OpenQuestion {
    fn drop(&mut self) {
        self.log.question_closes();
    }
}

/// A sign-in in the browser that the app began and waits for: over when this goes.
#[derive(Debug)]
pub struct BrowserSignIn {
    log: SessionLog,
}

impl BrowserSignIn {
    /// The browser was just opened for it.
    #[must_use]
    pub fn new(log: &SessionLog) -> Self {
        log.with(|entries| entries.away.sign_in_begins(Moment::now()));
        Self { log: log.clone() }
    }
}

impl Drop for BrowserSignIn {
    fn drop(&mut self) {
        self.log
            .with(|entries| entries.away.sign_in_ends(Moment::now()));
    }
}

impl EventProvider for DeviceEventManager {
    /// Yield `DeviceConnected` / `DeviceDisconnected` / `MonitorConnected` /
    /// `MonitorDisconnected` at the root for each queued transition.
    fn get_pending_events(&self, timestamp: Instant) -> Vec<SyntheticEvent> {
        let mut events: Vec<SyntheticEvent> = Vec::new();
        if let Some(m) = self.pending_raw_motion {
            events.push(SyntheticEvent::new(
                EventType::RawMouseMotion,
                EventSource::User,
                DomNodeId::ROOT,
                timestamp.clone(),
                EventData::RawMotion(azul_core::events::RawMotionEventData {
                    dx: m.dx,
                    dy: m.dy,
                    device_id: m.device_id,
                }),
            ));
        }
        events.extend(self.pending_session.iter().map(|_| {
            SyntheticEvent::new(
                EventType::SessionChange,
                EventSource::User,
                DomNodeId::ROOT,
                timestamp.clone(),
                EventData::None,
            )
        }));
        events.extend(self.pending.iter().map(|h| {
            let event_type = match (h.kind, h.connected) {
                (HotplugKind::Device, true) => EventType::DeviceConnected,
                (HotplugKind::Device, false) => EventType::DeviceDisconnected,
                (HotplugKind::Monitor, true) => EventType::MonitorConnected,
                (HotplugKind::Monitor, false) => EventType::MonitorDisconnected,
            };
            SyntheticEvent::new(
                event_type,
                EventSource::User,
                DomNodeId::ROOT,
                timestamp.clone(),
                EventData::None,
            )
        }));
        events
    }
}

#[cfg(test)]
mod monitor_hotplug_tests {
    use azul_core::events::{EventProvider, EventType};

    use super::DeviceEventManager;

    fn kinds(m: &DeviceEventManager) -> Vec<EventType> {
        let ts = azul_core::task::Instant::Tick(azul_core::task::SystemTick::new(0));
        m.get_pending_events(ts)
            .iter()
            .map(|e| e.event_type)
            .collect()
    }

    /// A count diff becomes the arrivals and departures it implies.
    ///
    /// The backends mostly learn "the display topology changed, here is the
    /// new list" rather than "output HDMI-1 left" — RandR, `WM_DISPLAYCHANGE`
    /// and `didChangeScreenParameters` all report it that way — so the count
    /// is what there is to work from.
    #[test]
    fn a_monitor_count_change_becomes_arrivals_and_departures() {
        let mut m = DeviceEventManager::default();
        m.note_monitor_count_change(1, 3);
        assert_eq!(
            kinds(&m),
            vec![EventType::MonitorConnected, EventType::MonitorConnected],
            "two monitors arrived",
        );

        let mut m = DeviceEventManager::default();
        m.note_monitor_count_change(3, 1);
        assert_eq!(
            kinds(&m),
            vec![
                EventType::MonitorDisconnected,
                EventType::MonitorDisconnected
            ],
            "two monitors left",
        );
    }

    /// An UNCHANGED count is not a hotplug.
    ///
    /// A screen-configuration event fires for a resolution or position change
    /// too, and reporting those as a disconnect-plus-connect would make an app
    /// tear down and rebuild per-monitor state on every mode switch. That is
    /// `WindowMonitorChanged`, not a hotplug.
    #[test]
    fn an_unchanged_monitor_count_emits_nothing() {
        let mut m = DeviceEventManager::default();
        m.note_monitor_count_change(2, 2);
        assert!(kinds(&m).is_empty());
        m.note_monitor_count_change(0, 0);
        assert!(kinds(&m).is_empty());
    }
}

#[cfg(test)]
#[path = "session_log_test.rs"]
mod session_log_test;
