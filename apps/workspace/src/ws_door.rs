//! The way between the sign-in page and the workspace. After a sign-in the two sides of the page slide apart, and the workspace
//! lies behind them. When somebody signs out they come in from the two sides and meet. On a phone they stand one over the
//! other and move up and down.
//!
//! ```text
//! sign-in              opening              open                 closing
//! +--------+--------+  +-----+     +-----+  +-----------------+  +-----+     +-----+
//! |  form  |picture |  |form |works|pict.|  |    workspace    |  |form |still|pict.|
//! |        |        |  | <-- |pace | --> |  |                 |  | --> |pict.| <-- |
//! +--------+--------+  +-----+     +-----+  +-----------------+  +-----+     +-----+
//! ```
//!
//! The door is what is SEEN and guards nothing. Whether somebody is signed in is `crate::shows`' question, and no page asks the
//! door. The locking (`Ws::lock`) is over before a half moves:
//! - opening: the workspace is built and in use, and the engine draws the page that left over it (`-azul-animation-out`). Nothing
//!   waits for that, and nothing of the page that left can be reached.
//! - closing: the workspace is no part of the window any more. Between the halves lies a still picture of its last frame, which no
//!   program can read out, and it goes when the halves have met.
//!
//! They come in when somebody pressed "Sign out", and when the window locks because another program is in front. Every other lock (the
//! computer slept, the screen was locked, an account was removed) covers the window at once, and so does every doubt: a lock shuts the
//! door first, and only these two set it in motion again. No picture is kept of a page that shows a secret. When no timer comes, the
//! halves stand where the next layout puts them: closed.

use std::time::{Duration, Instant};

use azul::{
    callbacks::{TimerCallbackInfo, TimerCallbackReturn},
    css::{AccessibilityPreferences, Css, LogicalSize, SettingState},
    dom::{AttributeType, DomId, SessionChange},
    image::ImageRef,
    prelude::*,
    task::{Timer, TimerId},
    time::{Duration as Wait, SystemTimeDiff},
};

use crate::{Manager, Shows};

/// How long the halves move, in milliseconds.
const SLIDE_MS: u64 = 300;
/// How the halves move: fast at first, and slowly into their place.
const CURVE: &str = "cubic-bezier(0.32, 0.72, 0.24, 1.0)";
/// How long after the press the still picture lies there: the page is built, then the halves move.
const HOLD: Duration = Duration::from_millis(SLIDE_MS + 300);
/// The same in a scene: a slow step of a script is not the end, `tick_ms` is.
const SCENE_HOLD: Duration = Duration::from_secs(20);

/// The key of the box around the halves. The box of the workspace has it too: the engine lets the children of a box leave with a
/// motion when the box itself stays.
pub(crate) const STAGE: &str = "workspace-stage";

/// The id of the still picture.
pub(crate) const STILL: &str = "workspace-door-still";

/// The ways of the halves, for each side in and out.
static KEYFRAMES: &str = "\
@keyframes door-left-in { from { transform: translateX(-100%); } to { transform: translateX(0%); } }
@keyframes door-left-out { from { transform: translateX(0%); } to { transform: translateX(-100%); } }
@keyframes door-right-in { from { transform: translateX(100%); } to { transform: translateX(0%); } }
@keyframes door-right-out { from { transform: translateX(0%); } to { transform: translateX(100%); } }
@keyframes door-top-in { from { transform: translateY(-100%); } to { transform: translateY(0%); } }
@keyframes door-top-out { from { transform: translateY(0%); } to { transform: translateY(-100%); } }
@keyframes door-foot-in { from { transform: translateY(100%); } to { transform: translateY(0%); } }
@keyframes door-foot-out { from { transform: translateY(0%); } to { transform: translateY(100%); } }
";

/// Where the halves are.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum Door {
    /// The workspace is shown.
    #[default]
    Open,
    /// The workspace is shown, and the page that left is drawn over it for a moment.
    Opening { since: Instant },
    /// The sign-in page is shown.
    Closed,
    /// The sign-in page is shown, and its halves come in over a still picture.
    Closing { since: Instant, still: Still },
}

/// What lies between the halves while they come in.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Still {
    /// The press is being carried out: [`begin`] takes the picture.
    Wanted,
    /// The last frame of the workspace, and the size of the window it was made in.
    Picture(ImageRef, LogicalSize),
    /// There is no picture: the ground of the window.
    Ground,
}

impl Still {
    /// Whether it goes with a window of this size.
    fn fits(&self, size: impl FnOnce() -> LogicalSize) -> bool {
        match self {
            Still::Picture(_, made) => *made == size(),
            Still::Wanted | Still::Ground => true,
        }
    }
}

/// Who runs the program.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Run {
    Person,
    /// A script or a test: its pictures stand still.
    #[default]
    Script,
    /// A scene that asked for the motion. The halves move with its clock.
    Scene,
}

/// Whether the halves move or the window changes at once.
#[must_use]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Motion {
    Slides,
    #[default]
    Jumps,
}

/// Whether the page has to be built again.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    IsOld,
    Stays,
}

/// The side of the window a half belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Left,
    Right,
    Top,
    Foot,
}

impl Side {
    const fn name(self) -> &'static str {
        match self {
            Side::Left => "left",
            Side::Right => "right",
            Side::Top => "top",
            Side::Foot => "foot",
        }
    }
}

/// Who runs the program that is started now. `takes_picture`: it was started to save a picture of its window.
pub(crate) fn run_now(takes_picture: bool) -> Run {
    let is_set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    if takes_picture || azul_appkit::headless::is_headless() || is_set("AZ_E2E") || is_set("AZ_E2E_TEST") {
        Run::Script
    } else {
        Run::Person
    }
}

/// Whether the halves move in this run, with these settings of the system.
pub(crate) fn motion(run: Run, settings: &AccessibilityPreferences) -> Motion {
    let is_reduced = settings.reduced_motion == SettingState::On || settings.animation_scale.into_option().is_some_and(|scale| scale <= 0.0);
    match run {
        Run::Script => Motion::Jumps,
        Run::Person | Run::Scene if is_reduced => Motion::Jumps,
        Run::Person | Run::Scene => Motion::Slides,
    }
}

/// The door of a window.
#[derive(Clone, Debug, Default)]
pub(crate) struct DoorUi {
    pub(crate) door: Door,
    pub(crate) run: Run,
    /// What the last layout said.
    motion: Motion,
    /// Goes up when the halves have to stand in their place at once: with another key they are new nodes, and no motion of the
    /// engine that began before goes on with them.
    turn: u32,
}

impl DoorUi {
    /// The window is laid out now and shows `shows`: the door follows. One that nobody set in motion is shut at once. `size` is that of
    /// the window. It is asked only while a picture lies there: a layout that asked is made again for every other size.
    pub(crate) fn follow(&mut self, shows: Shows, motion: Motion, size: impl FnOnce() -> LogicalSize, now: Instant) {
        self.motion = motion;
        match (shows, &self.door) {
            (Shows::Login, Door::Closed) | (Shows::Frame, Door::Open) => {}
            (Shows::Login, Door::Closing { since, still }) if motion == Motion::Slides && now.duration_since(*since) < self.hold() && still.fits(size) => {}
            (Shows::Login, Door::Open | Door::Opening { .. } | Door::Closing { .. }) => {
                let _built = self.cover(); // drop: this layout builds the page
            }
            (Shows::Frame, Door::Opening { since }) if now.duration_since(*since) < Duration::from_millis(SLIDE_MS) => {}
            (Shows::Frame, Door::Closed) => {
                self.door = match motion {
                    Motion::Slides => Door::Opening { since: now },
                    Motion::Jumps => Door::Open,
                };
            }
            (Shows::Frame, Door::Opening { .. } | Door::Closing { .. }) => self.door = Door::Open,
        }
    }

    /// How long a still picture lies there at most.
    const fn hold(&self) -> Duration {
        match self.run {
            Run::Person | Run::Script => HOLD,
            Run::Scene => SCENE_HOLD,
        }
    }

    /// The sign-in page stands there at once, and the still picture is gone.
    pub(crate) fn cover(&mut self) -> Page {
        if self.door == Door::Closed {
            return Page::Stays;
        }
        self.door = Door::Closed;
        self.turn = self.turn.wrapping_add(1);
        Page::IsOld
    }

    /// Nobody looks any more: halves that come in stand there at once. A workspace that is open stays open, whoever is away for a
    /// moment only is not signed out.
    pub(crate) fn end_closing(&mut self) -> Page {
        match &self.door {
            Door::Closing { .. } => self.cover(),
            Door::Open | Door::Opening { .. } | Door::Closed => Page::Stays,
        }
    }

    /// How the workspace goes when somebody signs out now. It is asked before the lock, which covers the window. A workspace that
    /// the page before has not left yet goes at once.
    pub(crate) fn leaving(&self, now: Instant) -> Motion {
        match &self.door {
            Door::Open => self.motion,
            Door::Opening { since } if now.duration_since(*since) >= Duration::from_millis(SLIDE_MS) => self.motion,
            Door::Opening { .. } | Door::Closed | Door::Closing { .. } => Motion::Jumps,
        }
    }

    /// Somebody signed out, and everything is locked: the halves come in, as [`Self::leaving`] said before.
    pub(crate) fn close(&mut self, leaving: Motion, now: Instant) {
        match leaving {
            Motion::Slides => self.door = Door::Closing { since: now, still: Still::Wanted },
            Motion::Jumps => {}
        }
    }

    /// The timer of the closing that began at `begun`: the halves have met, and the picture goes. They stay the same nodes, so that
    /// a button that is held down in this moment is still a press.
    fn met(&mut self, begun: Instant) -> Page {
        match &self.door {
            Door::Closing { since, .. } if *since == begun => {
                self.door = Door::Closed;
                Page::IsOld
            }
            Door::Open | Door::Opening { .. } | Door::Closed | Door::Closing { .. } => Page::Stays,
        }
    }

    /// A step of the window's timer: a motion whose own timer never came is over.
    pub(crate) fn tick(&mut self, now: Instant) -> Page {
        match &self.door {
            Door::Closing { since, .. } if now.duration_since(*since) >= self.hold() => self.cover(),
            Door::Opening { since } if now.duration_since(*since) >= Duration::from_millis(SLIDE_MS) => {
                self.door = Door::Open;
                Page::Stays
            }
            Door::Open | Door::Opening { .. } | Door::Closed | Door::Closing { .. } => Page::Stays,
        }
    }

    /// The key of the half at `side`.
    pub(crate) fn key(&self, side: Side) -> String {
        format!("workspace-door-{}-{}", side.name(), self.turn)
    }

    /// How the half at `side` moves. While the halves come in they have no way out: who signs in then is in the workspace at once.
    pub(crate) fn css(&self, side: Side) -> String {
        let side = side.name();
        if self.motion == Motion::Jumps {
            return String::new();
        }
        match &self.door {
            Door::Closing { .. } => format!("-azul-animation-in: door-{side}-in {SLIDE_MS}ms {CURVE};"),
            Door::Closed => format!("-azul-animation-out: door-{side}-out {SLIDE_MS}ms {CURVE};"),
            Door::Open | Door::Opening { .. } => String::new(),
        }
    }

    /// `stage`, the box around the halves, with the ways they move.
    pub(crate) fn staged(&self, stage: Dom) -> Dom {
        let stage = stage.with_key(STAGE);
        match self.motion {
            Motion::Slides => stage.with_component_css(Css::from_string(KEYFRAMES)),
            Motion::Jumps => stage,
        }
    }

    /// The still picture, to lie under the halves; `(x, y)`: where the window begins, seen from the box around them. It is an image
    /// and nothing else: it hears no press and no key, and assistive technology passes it by.
    pub(crate) fn still(&self, (x, y): (f32, f32)) -> Option<Dom> {
        let Door::Closing { still: Still::Picture(image, size), .. } = &self.door else { return None };
        let css = format!("position: absolute; left: {x}px; top: {y}px; width: {}px; height: {}px;", size.width, size.height);
        Some(Dom::create_image(image.clone()).with_css(css).with_attribute(AttributeType::Hidden).with_id(STILL))
    }

    /// The name scripts know the door by.
    pub(crate) const fn name(&self) -> &'static str {
        match &self.door {
            Door::Open => "open",
            Door::Opening { .. } => "opening",
            Door::Closed => "closed",
            Door::Closing { .. } => "closing",
        }
    }

    /// Whether a still picture of the workspace is kept, for the scripts.
    pub(crate) const fn has_picture(&self) -> bool {
        match &self.door {
            Door::Closing { still: Still::Picture(..), .. } => true,
            Door::Open | Door::Opening { .. } | Door::Closed | Door::Closing { still: Still::Wanted | Still::Ground, .. } => false,
        }
    }
}

/// The timer of one closing.
struct Met {
    app: RefAny,
    begun: Instant,
}

/// Somebody pressed "Sign out", and the keys are gone: takes the picture of the page the window still shows, and starts the timer that
/// takes it away again. Does nothing when no halves come in.
pub(crate) fn begin(ui: &mut DoorUi, app: &RefAny, info: &mut CallbackInfo) {
    let hold = ui.hold();
    let Door::Closing { since, still } = &mut ui.door else { return };
    match still {
        Still::Picture(..) | Still::Ground => return,
        Still::Wanted => {}
    }
    // The picture is painted by the processor. Where a graphics card paints the window, leather and the like are its
    // textures: they are not in the picture, and the page would look like another one for a moment.
    let is_on_card = info.get_gl_context().into_option().is_some();
    let picture = if is_on_card { None } else { info.take_picture(DomId { inner: 0 }).into_option() };
    *still = picture.map_or(Still::Ground, |image| Still::Picture(image, info.get_current_window_state().size.dimensions));
    let met = Met { app: app.clone(), begun: *since };
    let wait = Wait::System(SystemTimeDiff::from_millis(u64::try_from(hold.as_millis()).unwrap_or(u64::MAX)));
    info.add_timer(TimerId::unique(), Timer::create(RefAny::new(met), on_met, info.get_system_time_fn()).with_delay(wait));
}

extern "C" fn on_met(mut data: RefAny, _info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some((mut app, begun)) = data.downcast_ref::<Met>().map(|met| (met.app.clone(), met.begun)) else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let page = app.downcast_mut::<Manager>().map_or(Page::Stays, |mut m| m.ws.door.met(begun));
    match page {
        Page::IsOld => TimerCallbackReturn::terminate_and_refresh_dom(),
        Page::Stays => TimerCallbackReturn::terminate_unchanged(),
    }
}

/// The screen is locked, the lid is closed, the computer goes to sleep: halves that come in stand there at once. What is locked then is
/// `azul_appkit::suspend`'s and `Ws::person_left`'s.
pub(crate) extern "C" fn on_session(mut data: RefAny, info: CallbackInfo) -> Update {
    let is_going = match info.get_session_change().into_option() {
        Some(SessionChange::Suspended | SessionChange::Locked | SessionChange::WillSleep) => true,
        Some(SessionChange::Resumed | SessionChange::Unlocked | SessionChange::Woke) | None => false,
    };
    let Some(mut m) = data.downcast_mut::<Manager>().filter(|_| is_going) else {
        return Update::DoNothing;
    };
    match m.ws.door.end_closing() {
        Page::IsOld => Update::RefreshDom,
        Page::Stays => Update::DoNothing,
    }
}

#[cfg(test)]
#[path = "ws_door_test.rs"]
mod ws_door_test;
