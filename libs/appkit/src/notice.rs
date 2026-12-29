//! The timer that takes a notice away: one per window, started with the window ([`watch`]).
//!
//! An app says what it did in a notice (the status bar of a desktop, the thin message bar of a phone). The text stands for the time
//! [`crate::notice_rules::show_ms`] says, then the timer empties it and the window is built again, so the bar is gone. The app owns the
//! text and implements [`NoticeHost`] for its state; it sets the text where it likes, in as many places as it likes.
//!
//! ```ignore
//! impl NoticeHost for AppState {
//!     fn notice(&self) -> &str { &self.notice }
//!     fn clear_notice(&mut self) { self.notice.clear(); }
//! }
//! // in the callback of the window that was created: notice::watch::<AppState>(&app, &mut info)
//! ```
//!
//! The clock is the window's own (`TimerCallbackInfo::frame_start`), so a scenario moves it with `tick_ms` and needs no sleep.

use azul::widgets::{StatusBar, StatusBarSegment};
use azul::{
    callbacks::{TimerCallbackInfo, TimerCallbackReturn},
    dom::{AccessibilityInfo, AccessibilityRole},
    option::{OptionButtonOnClick, OptionDuration},
    prelude::*,
    task::{Timer, TimerId},
    time::{Duration, Instant, SystemTimeDiff},
};

pub use crate::notice_rules::{show_ms, Verdict, Watch, MAX_SHOW_MS, MIN_SHOW_MS};

/// How often the timer looks at the notice, ms. A notice stands up to this much longer than [`show_ms`] says.
pub const LOOK_MS: u64 = 500;

/// What an app's state gives the timer: the text of the notice and a way to empty it.
pub trait NoticeHost: 'static {
    /// What the notice says now; empty when it says nothing.
    fn notice(&self) -> &str;

    /// Empties the notice.
    fn clear_notice(&mut self);

    /// Shows `sentence` as the notice.
    fn say(&mut self, sentence: String);
}

/// The `on_link` of a text editor (`RichTextEditor::with_on_link`): opens the link, or shows as the app's notice why it did not open.
pub extern "C" fn on_link<S: NoticeHost>(mut data: RefAny, _info: CallbackInfo, address: azul::str::String) -> Update {
    let Err(why) = crate::files::open_link(address.as_str()) else {
        return Update::DoNothing;
    };
    if let Some(mut state) = data.downcast_mut::<S>() {
        state.say(why);
    }
    Update::RefreshDom
}

/// What the timer keeps between its looks.
struct Watcher {
    /// The app's state, the host.
    app: RefAny,
    /// The time of the first look: the clock the watch reads is counted from it.
    first: Option<Instant>,
    watch: Watch,
}

/// Starts the timer of this window. An app calls it once, from the callback of the window that was created.
pub fn watch<S: NoticeHost>(app: &RefAny, info: &mut CallbackInfo) {
    let watcher = Watcher { app: app.clone(), first: None, watch: Watch::default() };
    let timer = Timer::create(RefAny::new(watcher), look::<S>, info.get_system_time_fn())
        .with_interval(Duration::System(SystemTimeDiff::from_millis(LOOK_MS)));
    info.add_timer(TimerId::unique(), timer);
}

extern "C" fn look<S: NoticeHost>(mut data: RefAny, info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some(mut watcher) = data.downcast_mut::<Watcher>() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let now = info.frame_start.clone();
    let first = watcher.first.get_or_insert_with(|| now.clone()).clone();
    let now_ms = match now.duration_since(first) {
        OptionDuration::Some(Duration::System(passed)) => passed.millis(),
        _ => 0,
    };
    let mut app = watcher.app.clone();
    // the state is in the hands of a callback just now: the next look finds it free
    let Some(mut state) = app.downcast_mut::<S>() else {
        return TimerCallbackReturn::continue_unchanged();
    };
    match watcher.watch.look(state.notice(), now_ms) {
        Verdict::Clear => {
            state.clear_notice();
            TimerCallbackReturn::continue_and_refresh_dom()
        }
        Verdict::Nothing | Verdict::Keep => TimerCallbackReturn::continue_unchanged(),
    }
}

/// The footer of a window: a strip with what the app has to say right now (a job that runs, a notice). With no segment it is an empty
/// node, so the window has no bar at its foot (R-034). On a phone a notice alone is written out over as many lines as it needs: the bar of a
/// phone is one line, and an error was cut before it said what is wrong.
#[must_use]
pub fn strip(segments: Vec<StatusBarSegment>) -> Dom {
    let is_words = |s: &StatusBarSegment| s.icon.as_str().is_empty() && matches!(s.on_click, OptionButtonOnClick::None);
    match segments.as_slice() {
        [] => Dom::create_div(),
        [only] if is_words(only) && crate::shell::is_phone() => Dom::create_div()
            .with_css(
                "display: flex; flex-direction: row; flex-shrink: 0; padding: 12px 14px; background: system:window-background; \
                 border-top: 1px solid system:separator;",
            )
            // a script finds the notice of a phone as it finds a desktop's bar
            .with_class("__azul-native-statusbar")
            .with_accessibility_info(AccessibilityInfo::named(only.label.clone(), AccessibilityRole::StatusBar))
            .with_child(
                Dom::create_p_with_text(only.label.clone())
                    .with_css("margin: 0px; min-width: 0px; font-size: 16px; line-height: 22px; color: system:text; overflow-wrap: anywhere; user-select: text;"),
            ),
        _ => StatusBar::create(segments).dom(),
    }
}
