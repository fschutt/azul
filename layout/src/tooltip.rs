//! The tooltip of a window: which element it explains, when it appears, where it stands, how it looks
//! and when it goes. Decided here, for every desktop; a shell only shows the one window it is told to.
//!
//! Two things have something to say about an element: its `title`, and a callback that asks for a tip
//! while the pointer or the keyboard focus is on it (`CallbackInfo::show_tooltip`: the Tooltip widget,
//! an icon-only tool, the reason a button is disabled). Both are only CANDIDATES. Every pass looks at
//! what the pointer is on NOW ([`Seen`]) and brings the one tip up to date with it
//! ([`TooltipManager::step`]), so there is no hide and no show to miss, to double or to cross.
//! Before, a pass compared two hit tests and hid the tip whenever the pointer went from one node to
//! another outside of a titled element - which was every move from a button's padding to its label for
//! a tip a widget had shown.
//!
//! The rules, the same on every desktop:
//! - A tip opens when the pointer has rested on its element for the system's hover delay. Another
//!   element's tip opens at once while one was visible in the last [`WARM_MS`].
//! - Open, it stays as it is, wherever the pointer goes inside the element and for as long as it rests.
//!   Outside, it goes after [`LEAVE_MS`], so a gap between two elements does not blink.
//! - A key, a press, the wheel, a drag and a window that lost the focus take it away at once. It comes
//!   back only after the pointer left the element.
//! - The keyboard's focus opens it too, under the control.

use alloc::vec::Vec;

use azul_core::{
    dom::{DomId, DomNodeId},
    events::{EventType, SyntheticEvent},
    geom::{LogicalPosition, LogicalRect},
    id::NodeId,
    task::{Duration, Instant, OptionDuration, OptionInstant, SystemTimeDiff},
};
use azul_css::{
    dynamic_selector::{CssPropertyWithConditions, DynamicSelectorContext},
    props::{
        basic::{ColorU, PixelValue},
        property::CssProperty,
        style::StyleBackgroundContent,
    },
    system::SystemStyle,
    AzString,
};

use crate::{
    managers::NodeIdMap,
    placement::{cursor_image, FloatingPlacement},
    timer::{Timer, TimerCallback},
    window::LayoutWindow,
    window_state::FullWindowState,
};

/// How long an open tip outlives the pointer's leaving its element, in ms.
pub const LEAVE_MS: u64 = 100;
/// How long after a tip was last visible the next one opens without a delay, in ms.
pub const WARM_MS: u64 = 1000;
/// How long a tip takes to fade in or out, in ms, where animations are on.
pub const FADE_MS: u64 = 120;
/// The time between two steps of a fade, in ms.
const FADE_STEP_MS: u64 = 16;
/// How far the pointer may drift, in logical px, and still rest: the hover box of Windows.
const REST_PX: f32 = 4.0;
/// An element that moved further than this under its open tip was scrolled away from it.
const MOVED_PX: f32 = 8.0;
/// The most elements whose callbacks have a tip on offer at a time.
const MAX_OFFERS: usize = 64;
/// The most characters of a tip; the rest is cut off with an ellipsis.
const MAX_CHARS: usize = 1000;

/// What a callback was called for when it asked for a tip, or took one back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TooltipCause {
    /// The pointer came onto the element, moved on it or left it.
    Hover(DomNodeId),
    /// The element got or lost the keyboard focus.
    Focus(DomNodeId),
    /// Anything else: a click, a timer, a thread. The element, if there was one.
    Call(Option<DomNodeId>),
}

impl TooltipCause {
    /// The cause of a request made by the callback of `node` for `event`.
    #[must_use]
    pub const fn of_event(event: EventType, node: DomNodeId) -> Self {
        match event {
            EventType::MouseEnter
            | EventType::MouseOver
            | EventType::MouseMove
            | EventType::MouseLeave
            | EventType::MouseOut
            | EventType::PenEnter
            | EventType::PenMove
            | EventType::PenLeave => Self::Hover(node),
            EventType::Focus | EventType::FocusIn | EventType::Blur | EventType::FocusOut => {
                Self::Focus(node)
            }
            _ => Self::Call(Some(node)),
        }
    }
}

/// `change` as the callback of `node` for `event` made it: its tooltip requests name their cause. For
/// the dispatcher of events; a request without one is a call.
#[must_use]
pub fn with_cause(
    change: crate::callbacks::CallbackChange,
    event: EventType,
    node: DomNodeId,
) -> crate::callbacks::CallbackChange {
    use crate::callbacks::CallbackChange;
    match change {
        CallbackChange::ShowTooltip { text, anchor, .. } => CallbackChange::ShowTooltip {
            text,
            anchor,
            cause: TooltipCause::of_event(event, node),
        },
        CallbackChange::HideTooltip { .. } => {
            CallbackChange::HideTooltip { cause: TooltipCause::of_event(event, node) }
        }
        other => other,
    }
}

/// Which way a tip was come by: it decides the delay and the place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Via {
    Pointer,
    Focus,
    Call,
}

/// Something to say about an element.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Subject {
    pub(crate) owner: Option<DomNodeId>,
    pub(crate) text: AzString,
    /// Where the callback wants it (`show_tooltip_at`); else at the pointer, or at the control.
    pub(crate) anchor: Option<LogicalRect>,
    pub(crate) via: Via,
}

impl Subject {
    /// Two passes that found the same element, or the same call.
    fn is_the_same_as(&self, other: &Self) -> bool {
        self.owner == other.owner && (self.owner.is_some() || self.text == other.text)
    }
}

/// A tip a callback has on offer for as long as the pointer or the focus stays on its element.
#[derive(Debug, Clone, PartialEq)]
struct Offer {
    owner: DomNodeId,
    text: AzString,
    anchor: Option<LogicalRect>,
}

/// What a pass sees: the elements under the pointer and the focus, and the settings.
#[derive(Debug, Clone)]
pub(crate) struct Seen {
    /// The front-most element under the pointer, then its ancestors.
    pub(crate) path: Vec<DomNodeId>,
    /// What the innermost of them that has something says.
    pub(crate) hovered: Option<Subject>,
    /// The focused element, where the focus is shown (it came by the keyboard).
    pub(crate) focus: Option<DomNodeId>,
    /// What it says.
    pub(crate) focused: Option<Subject>,
    pub(crate) pointer: Option<LogicalPosition>,
    /// A mouse button is held: the pointer drags, or is about to, and explains nothing.
    pub(crate) pressed: bool,
    pub(crate) delay_ms: u64,
    pub(crate) fades: bool,
}

/// What an input took away with the tip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dismissal {
    /// A key: the tip of the element the focus goes to next still opens at once.
    Key,
    /// A press, a drag, the window's focus lost.
    Press,
    /// The wheel: the pointer rests on something else afterwards, or on the same again.
    Scroll,
}

#[derive(Debug, Clone, Default)]
enum Phase {
    #[default]
    Idle,
    /// The pointer (or the focus) is on an element; its tip opens when it has rested.
    Waiting {
        subject: Subject,
        since: Instant,
        at: Option<LogicalPosition>,
    },
    Open {
        subject: Subject,
        placement: FloatingPlacement,
        since: Instant,
        /// It came out of nothing and fades in (not in the place of another tip).
        fades: bool,
        /// Since when nothing under the pointer has a tip.
        left: Option<Instant>,
    },
    Closing {
        subject: Subject,
        placement: FloatingPlacement,
        since: Instant,
    },
}

/// What the shell shows right now, as far as it was told.
#[derive(Debug, Clone, PartialEq)]
struct OnScreen {
    text: AzString,
    placement: FloatingPlacement,
    opacity: f32,
}

/// The timer that runs: when it was started, for how long, and whether it has fired since.
#[derive(Debug, Clone)]
struct Armed {
    since: Instant,
    ms: u64,
    fired: bool,
}

/// What a step wants of the shell.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Orders {
    /// Show this text there; a tip that is open already changes to it.
    pub(crate) show: Option<(AzString, FloatingPlacement, f32)>,
    pub(crate) opacity: Option<f32>,
    pub(crate) hide: bool,
    /// Run the timer for this long.
    pub(crate) wake_ms: Option<u64>,
    /// Stop the timer.
    pub(crate) sleep: bool,
}

/// The one tooltip of a window. See the module documentation.
#[derive(Debug, Clone, Default)]
pub struct TooltipManager {
    phase: Phase,
    /// What callbacks have on offer for elements under the pointer.
    hover_offers: Vec<Offer>,
    /// What the focused element's callback has on offer.
    focus_offer: Option<Offer>,
    /// A tip shown by a call, until it is hidden, dismissed or its element left.
    called: Option<Subject>,
    /// The call has not been looked at yet: is the pointer on its element?
    called_is_new: bool,
    /// The call's element was under the pointer: the tip goes when the pointer leaves it.
    called_over: Option<DomNodeId>,
    /// An input took the tip away: the element under the pointer stays silent until it is left.
    hush: bool,
    hushed: Option<DomNodeId>,
    /// The focused element of the last pass, and whether its tip is still to be shown or open.
    last_focus: Option<DomNodeId>,
    focus_tip: bool,
    pointer_at_focus: Option<LogicalPosition>,
    /// When a tip was last visible, and whether a key ended it.
    seen_until: Option<Instant>,
    ended_by_key: bool,
    on_screen: Option<OnScreen>,
    /// Where the element of the tip on the screen was when the tip opened.
    element_at: Option<LogicalPosition>,
    timer: Option<Armed>,
    /// How often a tip was opened or changed, and how often it was taken off the screen.
    shows: u32,
    hides: u32,
}

impl TooltipManager {
    /// The text on the screen, if a tip is.
    #[must_use]
    pub fn visible_text(&self) -> Option<&AzString> {
        self.on_screen.as_ref().map(|shown| &shown.text)
    }

    /// Where the tip on the screen stands, if one is.
    #[must_use]
    pub fn visible_placement(&self) -> Option<&FloatingPlacement> {
        self.on_screen.as_ref().map(|shown| &shown.placement)
    }

    /// How often the shell was told to show a tip or change it, and to hide it, since the window
    /// opened: a tip that flickers counts up while the pointer rests.
    #[must_use]
    pub const fn counts(&self) -> (u32, u32) {
        (self.shows, self.hides)
    }

    /// Nothing is open, waiting, fading or asked for: a frame has no work here.
    #[must_use]
    pub const fn is_idle(&self) -> bool {
        matches!(self.phase, Phase::Idle)
            && self.on_screen.is_none()
            && self.timer.is_none()
            && self.called.is_none()
    }

    /// The element an open tip explains.
    const fn open_owner(&self) -> Option<DomNodeId> {
        match &self.phase {
            Phase::Open { subject, .. } => subject.owner,
            _ => None,
        }
    }

    /// The timer of the last [`Orders::wake_ms`] fired.
    pub fn note_timer(&mut self) {
        if let Some(timer) = self.timer.as_mut() {
            timer.fired = true;
        }
    }

    /// The input of a pass, before its callbacks run: some of it takes the tip away.
    pub fn note_events(&mut self, events: &[SyntheticEvent]) {
        for event in events {
            let dismissal = match event.event_type {
                EventType::KeyDown => Dismissal::Key,
                EventType::Scroll => Dismissal::Scroll,
                EventType::MouseDown
                | EventType::TouchStart
                | EventType::PenDown
                | EventType::DragStart
                | EventType::WindowFocusOut => Dismissal::Press,
                _ => continue,
            };
            self.dismiss(dismissal, &event.timestamp);
        }
    }

    fn dismiss(&mut self, by: Dismissal, now: &Instant) {
        let was_visible = matches!(self.phase, Phase::Open { .. } | Phase::Closing { .. });
        self.phase = Phase::Idle;
        self.called = None;
        self.called_over = None;
        self.focus_tip = false;
        match by {
            Dismissal::Key => {
                self.hush = true;
                if was_visible {
                    self.seen_until = Some(now.clone());
                }
                self.ended_by_key = true;
            }
            Dismissal::Press => {
                self.hush = true;
                self.seen_until = None;
            }
            Dismissal::Scroll => self.seen_until = None,
        }
    }

    /// A callback asked for a tip.
    pub fn ask(&mut self, cause: TooltipCause, text: &AzString, anchor: Option<LogicalRect>) {
        let text = shortened(text);
        if text.as_str().is_empty() {
            return self.withdraw(cause);
        }
        // A place computed from nothing is no place: at the pointer, then.
        let anchor = anchor.filter(|at| {
            at.origin.x.is_finite()
                && at.origin.y.is_finite()
                && at.size.width.is_finite()
                && at.size.height.is_finite()
        });
        match cause {
            TooltipCause::Hover(owner) => {
                self.hover_offers.retain(|offer| offer.owner != owner);
                if self.hover_offers.len() < MAX_OFFERS {
                    self.hover_offers.push(Offer { owner, text, anchor });
                }
            }
            TooltipCause::Focus(owner) => self.focus_offer = Some(Offer { owner, text, anchor }),
            TooltipCause::Call(owner) => {
                self.called = Some(Subject { owner, text, anchor, via: Via::Call });
                self.called_is_new = true;
            }
        }
    }

    /// A callback takes its tip back (`CallbackInfo::hide_tooltip`). Taken back by an element the
    /// pointer or the focus just left, its own offer goes, and a tip it called or nobody in particular
    /// did (a timer the element started); by a call, whatever is shown goes.
    pub fn withdraw(&mut self, cause: TooltipCause) {
        if let TooltipCause::Hover(owner) | TooltipCause::Focus(owner) = cause {
            let ends = |call: &Subject| call.owner.is_none() || call.owner == Some(owner);
            if self.called.as_ref().is_some_and(ends) {
                self.called = None;
                self.called_over = None;
            }
        }
        match cause {
            TooltipCause::Hover(owner) => self.hover_offers.retain(|offer| offer.owner != owner),
            TooltipCause::Focus(owner) => {
                if self.focus_offer.as_ref().is_some_and(|offer| offer.owner == owner) {
                    self.focus_offer = None;
                }
            }
            TooltipCause::Call(_) => {
                self.phase = Phase::Idle;
                self.called = None;
                self.called_over = None;
                self.focus_tip = false;
                self.hush = true;
                self.seen_until = None;
            }
        }
    }

    fn hover_offer(&self, node: DomNodeId) -> Option<Subject> {
        let offer = self.hover_offers.iter().find(|offer| offer.owner == node)?;
        Some(Subject {
            owner: Some(node),
            text: offer.text.clone(),
            anchor: offer.anchor,
            via: Via::Pointer,
        })
    }

    fn focus_offer(&self, node: DomNodeId) -> Option<Subject> {
        let offer = self.focus_offer.as_ref().filter(|offer| offer.owner == node)?;
        Some(Subject {
            owner: Some(node),
            text: offer.text.clone(),
            anchor: offer.anchor,
            via: Via::Focus,
        })
    }

    /// What should be said now, of everything that could be.
    fn wanted(&mut self, seen: &Seen) -> Option<Subject> {
        if core::mem::take(&mut self.hush) {
            self.hushed = seen.hovered.as_ref().and_then(|subject| subject.owner);
        } else if self.hushed.is_some()
            && self.hushed != seen.hovered.as_ref().and_then(|subject| subject.owner)
        {
            self.hushed = None;
        }
        let hovered = seen
            .hovered
            .as_ref()
            .filter(|_| !seen.pressed)
            .filter(|subject| self.hushed.is_none() || subject.owner != self.hushed);

        if core::mem::take(&mut self.called_is_new) {
            self.called_over = self
                .called
                .as_ref()
                .and_then(|call| call.owner)
                .filter(|owner| seen.path.contains(owner));
        }
        if self.called_over.is_some_and(|owner| !seen.path.contains(&owner)) {
            self.called = None;
            self.called_over = None;
        }

        if seen.focus != self.last_focus {
            self.last_focus = seen.focus;
            self.focus_tip = seen.focus.is_some();
            self.pointer_at_focus = seen.pointer;
        }
        // The pointer moved onto something since the focus came: the pointer's tip, from now on.
        if self.focus_tip && hovered.is_some() && seen.pointer != self.pointer_at_focus {
            self.focus_tip = false;
        }
        let focused = seen.focused.as_ref().filter(|_| self.focus_tip);

        self.called.as_ref().or(focused).or(hovered).cloned()
    }

    /// Bring the tip up to date with what is `seen`. `place` answers where a tip goes, or `None` for
    /// an element that is not laid out.
    pub(crate) fn step(
        &mut self,
        now: &Instant,
        seen: &Seen,
        place: &dyn Fn(&Subject) -> Option<FloatingPlacement>,
    ) -> Orders {
        self.hover_offers.retain(|offer| seen.path.contains(&offer.owner));
        let wanted = self.wanted(seen);
        self.phase = self.next_phase(now, seen, wanted, place);
        if matches!(self.phase, Phase::Open { .. } | Phase::Closing { .. }) {
            self.seen_until = Some(now.clone());
            self.ended_by_key = false;
        }
        let mut orders = self.orders_for_the_screen(now);
        self.set_timer(now, seen, &mut orders);
        orders
    }

    /// A tip was visible a moment ago, so this one needs no delay.
    fn is_warm(&self, now: &Instant, subject: &Subject) -> bool {
        self.seen_until.as_ref().is_some_and(|until| ms_between(until, now) < WARM_MS)
            && (!self.ended_by_key || subject.via == Via::Focus)
    }

    fn next_phase(
        &mut self,
        now: &Instant,
        seen: &Seen,
        wanted: Option<Subject>,
        place: &dyn Fn(&Subject) -> Option<FloatingPlacement>,
    ) -> Phase {
        let phase = core::mem::take(&mut self.phase);
        let Some(wanted) = wanted else {
            return match phase {
                Phase::Idle | Phase::Waiting { .. } => Phase::Idle,
                Phase::Open { subject, placement, since, fades, left } => {
                    let left = left.unwrap_or_else(|| now.clone());
                    if ms_between(&left, now) < LEAVE_MS {
                        Phase::Open { subject, placement, since, fades, left: Some(left) }
                    } else if seen.fades {
                        Phase::Closing { subject, placement, since: now.clone() }
                    } else {
                        Phase::Idle
                    }
                }
                Phase::Closing { ref since, .. } if ms_between(since, now) >= FADE_MS => Phase::Idle,
                closing @ Phase::Closing { .. } => closing,
            };
        };
        let open = |subject: Subject, fades: bool| match place(&subject) {
            Some(placement) => {
                Phase::Open { subject, placement, since: now.clone(), fades, left: None }
            }
            None => Phase::Idle,
        };
        match phase {
            Phase::Open { subject, placement, since, fades, .. }
                if subject.is_the_same_as(&wanted) =>
            {
                // A callback that names another place or, on the move, another text follows the
                // pointer; a title that changed under it stays where it is.
                if wanted.anchor != subject.anchor
                    || (wanted.text != subject.text && self.is_offered(&wanted))
                {
                    return open(wanted, false);
                }
                Phase::Open { subject: wanted, placement, since, fades, left: None }
            }
            Phase::Closing { subject, placement, .. } if subject.is_the_same_as(&wanted) => {
                Phase::Open { subject: wanted, placement, since: now.clone(), fades: false, left: None }
            }
            Phase::Open { .. } | Phase::Closing { .. } => open(wanted, false),
            Phase::Waiting { subject, since, at } if subject.is_the_same_as(&wanted) => {
                if wanted.via == Via::Pointer && !is_near(at, seen.pointer) {
                    return Phase::Waiting { subject: wanted, since: now.clone(), at: seen.pointer };
                }
                if ms_between(&since, now) >= seen.delay_ms {
                    open(wanted, seen.fades)
                } else {
                    Phase::Waiting { subject: wanted, since, at }
                }
            }
            Phase::Idle | Phase::Waiting { .. } => {
                if wanted.via == Via::Call || seen.delay_ms == 0 || self.is_warm(now, &wanted) {
                    open(wanted, seen.fades)
                } else {
                    Phase::Waiting { subject: wanted, since: now.clone(), at: seen.pointer }
                }
            }
        }
    }

    fn is_offered(&self, subject: &Subject) -> bool {
        self.hover_offers.iter().any(|offer| Some(offer.owner) == subject.owner)
    }

    /// What the shell shows against what it should show.
    #[allow(clippy::cast_precision_loss)] // a fade's milliseconds
    fn orders_for_the_screen(&mut self, now: &Instant) -> Orders {
        let part = |since: &Instant| (ms_between(since, now) as f32 / FADE_MS as f32).min(1.0);
        let due = match &self.phase {
            Phase::Open { subject, placement, since, fades, .. } => Some(OnScreen {
                text: subject.text.clone(),
                placement: *placement,
                opacity: if *fades { part(since) } else { 1.0 },
            }),
            Phase::Closing { subject, placement, since } => Some(OnScreen {
                text: subject.text.clone(),
                placement: *placement,
                opacity: 1.0 - part(since),
            }),
            Phase::Idle | Phase::Waiting { .. } => None,
        };
        let mut orders = Orders::default();
        match (&self.on_screen, &due) {
            (Some(_), None) => {
                orders.hide = true;
                self.hides = self.hides.saturating_add(1);
            }
            (Some(shown), Some(due))
                if shown.text == due.text && shown.placement == due.placement =>
            {
                if (shown.opacity - due.opacity).abs() > f32::EPSILON {
                    orders.opacity = Some(due.opacity);
                }
            }
            (_, Some(due)) => {
                orders.show = Some((due.text.clone(), due.placement, due.opacity));
                self.shows = self.shows.saturating_add(1);
            }
            (None, None) => {}
        }
        self.on_screen = due;
        orders
    }

    /// Run the timer until the next thing happens by itself, and no longer.
    fn set_timer(&mut self, now: &Instant, seen: &Seen, orders: &mut Orders) {
        let need = match &self.phase {
            Phase::Idle => None,
            Phase::Waiting { since, .. } => {
                Some(seen.delay_ms.saturating_sub(ms_between(since, now)))
            }
            Phase::Open { since, fades: true, .. } if ms_between(since, now) < FADE_MS => {
                Some(FADE_STEP_MS)
            }
            Phase::Open { left: Some(left), .. } => {
                Some(LEAVE_MS.saturating_sub(ms_between(left, now)))
            }
            Phase::Open { .. } => None,
            Phase::Closing { .. } => Some(FADE_STEP_MS),
        };
        let Some(need) = need.map(|ms| ms.max(1)) else {
            orders.sleep = self.timer.take().is_some();
            return;
        };
        // One that fires earlier may stay: the pointer on its way over an element moves the end of
        // the delay with every pixel, and the step at the early end starts the rest.
        match self.timer.as_mut() {
            Some(timer)
                if !timer.fired
                    && timer.ms.saturating_sub(ms_between(&timer.since, now)) <= need => {}
            // It repeats: the next step of a fade comes by itself.
            Some(timer) if timer.fired && timer.ms == need => {
                timer.since = now.clone();
                timer.fired = false;
            }
            _ => {
                self.timer = Some(Armed { since: now.clone(), ms: need, fired: false });
                orders.wake_ms = Some(need);
            }
        }
    }

    /// The nodes of `dom` were renumbered; one that is not in `map` is gone, and its tip with it.
    pub(crate) fn remap_node_ids(&mut self, dom: DomId, map: &NodeIdMap) {
        let follow = |node: DomNodeId| map.resolve_dom_node_id(dom, node);
        self.hover_offers = core::mem::take(&mut self.hover_offers)
            .into_iter()
            .filter_map(|offer| Some(Offer { owner: follow(offer.owner)?, ..offer }))
            .collect();
        self.focus_offer = self
            .focus_offer
            .take()
            .and_then(|offer| Some(Offer { owner: follow(offer.owner)?, ..offer }));
        self.hushed = self.hushed.and_then(follow);
        self.last_focus = self.last_focus.and_then(follow);
        if self.last_focus.is_none() {
            self.focus_tip = false;
        }
        if let Some(owner) = self.called_over {
            self.called_over = follow(owner);
            if self.called_over.is_none() {
                self.called = None;
            }
        }
        if let Some(call) = self.called.as_mut() {
            call.owner = call.owner.and_then(follow);
        }
        let gone = match &mut self.phase {
            Phase::Idle => false,
            Phase::Waiting { subject, .. }
            | Phase::Open { subject, .. }
            | Phase::Closing { subject, .. } => match subject.owner {
                Some(owner) => {
                    subject.owner = follow(owner);
                    subject.owner.is_none()
                }
                None => false,
            },
        };
        if gone {
            self.phase = Phase::Idle;
            self.seen_until = None;
        }
    }
}

/// The time from `earlier` to `later`, in ms.
fn ms_between(earlier: &Instant, later: &Instant) -> u64 {
    later.duration_since(earlier).as_millis_u64()
}

fn is_near(a: Option<LogicalPosition>, b: Option<LogicalPosition>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => (a.x - b.x).abs() <= REST_PX && (a.y - b.y).abs() <= REST_PX,
        _ => a == b,
    }
}

fn shortened(text: &AzString) -> AzString {
    let trimmed = text.as_str().trim();
    match trimmed.char_indices().nth(MAX_CHARS) {
        Some((end, _)) => AzString::from(alloc::format!("{}\u{2026}", &trimmed[..end])),
        None if trimmed.len() == text.as_str().len() => text.clone(),
        None => AzString::from(trimmed),
    }
}

/// An absolute length in logical px; a relative one has nothing here to be relative to.
fn px(length: &PixelValue) -> Option<f32> {
    length.to_pixels_absolute().into_option()
}

/// How a tip looks: the skin of the window's theme (`widgets::tooltip`), read for its light or dark
/// mode, with the text at the size the user set in the system. Lengths in logical px.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TooltipLook {
    pub background: ColorU,
    pub text: ColorU,
    /// The rule around it, and its width (0 for none).
    pub border: ColorU,
    pub border_width: f32,
    pub radius: f32,
    pub font_size: f32,
    pub padding_x: f32,
    pub padding_y: f32,
    pub shadow: bool,
}

impl TooltipLook {
    /// The look `style` declares under the conditions of `context`.
    #[must_use]
    pub fn from_style(
        style: &[CssPropertyWithConditions],
        context: &DynamicSelectorContext,
        text_scale: f32,
    ) -> Self {
        let mut look = Self {
            background: ColorU::rgb(51, 51, 51),
            text: ColorU::rgb(255, 255, 255),
            border: ColorU::rgb(51, 51, 51),
            border_width: 0.0,
            radius: 0.0,
            font_size: 12.0,
            padding_x: 8.0,
            padding_y: 4.0,
            shadow: false,
        };
        for declared in style {
            if !declared.apply_if.as_ref().iter().all(|condition| condition.matches(context)) {
                continue;
            }
            match &declared.property {
                CssProperty::BackgroundContent(layers) => {
                    let color = layers.get_property().and_then(|layers| {
                        layers.as_ref().iter().find_map(|layer| match layer {
                            StyleBackgroundContent::Color(color) => Some(*color),
                            _ => None,
                        })
                    });
                    if let Some(color) = color {
                        // Opaque: a surface of its own has nothing to shine through to.
                        look.background = ColorU { a: 255, ..color };
                    }
                }
                CssProperty::TextColor(color) => {
                    if let Some(color) = color.get_property() {
                        look.text = color.inner;
                    }
                }
                CssProperty::FontSize(size) => {
                    if let Some(px) = size.get_property().and_then(|size| px(&size.inner)) {
                        look.font_size = px;
                    }
                }
                CssProperty::PaddingLeft(padding) => {
                    if let Some(px) = padding.get_property().and_then(|p| px(&p.inner)) {
                        look.padding_x = px;
                    }
                }
                CssProperty::PaddingTop(padding) => {
                    if let Some(px) = padding.get_property().and_then(|p| px(&p.inner)) {
                        look.padding_y = px;
                    }
                }
                CssProperty::BorderTopLeftRadius(radius) => {
                    if let Some(px) = radius.get_property().and_then(|r| px(&r.inner)) {
                        look.radius = px;
                    }
                }
                CssProperty::BorderTopWidth(width) => {
                    if let Some(px) = width.get_property().and_then(|w| px(&w.inner)) {
                        look.border_width = px;
                    }
                }
                CssProperty::BorderTopColor(color) => {
                    if let Some(color) = color.get_property() {
                        look.border = color.inner;
                    }
                }
                CssProperty::BoxShadowTop(shadow)
                | CssProperty::BoxShadowBottom(shadow)
                | CssProperty::BoxShadowLeft(shadow)
                | CssProperty::BoxShadowRight(shadow) => {
                    look.shadow |= shadow.get_property().is_some();
                }
                _ => {}
            }
        }
        look.font_size = (look.font_size * text_scale).clamp(6.0, 96.0);
        look
    }
}

/// A tip as a shell shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct TooltipView {
    pub text: AzString,
    /// Where it goes, in the window's logical coordinates (`placement::floating_frame`).
    pub placement: FloatingPlacement,
    pub look: TooltipLook,
    /// 0 (not to be seen) to 1. A [`TooltipCommand::Opacity`] follows for each step of a fade.
    pub opacity: f32,
}

/// What a shell has to do for the window's tooltip.
#[derive(Debug, Clone)]
pub enum TooltipCommand {
    /// Show it; a tip that is on the screen changes to it in place, without going away first.
    Show(TooltipView),
    Opacity(f32),
    Hide,
    /// Start this timer as `TOOLTIP_DELAY_TIMER_ID`, instead of one that runs under it.
    Wake(Timer),
    /// Stop the timer `TOOLTIP_DELAY_TIMER_ID`.
    Sleep,
}

/// The timer of the tooltip: its shell hears [`TooltipCommand`]s after it.
extern "C" fn tooltip_timer_callback(
    _data: azul_core::refany::RefAny,
    mut info: crate::timer::TimerCallbackInfo,
) -> azul_core::callbacks::TimerCallbackReturn {
    info.callback_info.push_change(crate::callbacks::CallbackChange::TooltipTimer);
    azul_core::callbacks::TimerCallbackReturn {
        should_update: azul_core::callbacks::Update::DoNothing,
        // The step it brings starts another or stops this one.
        should_terminate: azul_core::task::TerminateTimer::Continue,
    }
}

fn tooltip_timer(now: &Instant, ms: u64) -> Timer {
    let span = |ms| OptionDuration::Some(Duration::System(SystemTimeDiff::from_millis(ms)));
    Timer {
        refany: azul_core::refany::RefAny::new(()),
        node_id: None.into(),
        created: now.clone(),
        run_count: 0,
        last_run: OptionInstant::None,
        // A little less than what the system is asked for: one that wakes the window a moment early
        // would otherwise count for nothing, and the next comes a whole delay later.
        delay: span(ms.saturating_sub(2)),
        interval: span(ms),
        timeout: OptionDuration::None,
        callback: TimerCallback::create(tooltip_timer_callback),
    }
}

impl LayoutWindow {
    /// Bring the window's tooltip up to date: call it after every pass of events, after the timer of
    /// [`TooltipCommand::Wake`] and, while a tip is open or waits, after a layout. What it returns is
    /// for the shell, in order.
    pub fn tooltip_step(
        &mut self,
        now: &Instant,
        window_state: &FullWindowState,
        system_style: &SystemStyle,
    ) -> Vec<TooltipCommand> {
        let mut manager = core::mem::take(&mut self.tooltip);
        if self.tooltip_element_moved(&manager) {
            manager.dismiss(Dismissal::Scroll, now);
        }
        let seen = self.tooltip_seen(&manager, window_state, system_style);
        let orders = manager.step(now, &seen, &|subject| self.place_tooltip(subject, window_state));
        if orders.show.is_some() {
            manager.element_at = manager
                .open_owner()
                .and_then(|owner| self.get_node_laid_out_bounds_on_screen(owner))
                .map(|rect| rect.origin);
        }
        self.tooltip = manager;

        let mut commands = Vec::new();
        if orders.hide {
            commands.push(TooltipCommand::Hide);
        }
        if let Some((text, placement, opacity)) = orders.show {
            let look = self.tooltip_look(window_state, system_style);
            commands.push(TooltipCommand::Show(TooltipView { text, placement, look, opacity }));
        }
        if let Some(opacity) = orders.opacity {
            commands.push(TooltipCommand::Opacity(opacity));
        }
        let id = azul_core::task::TOOLTIP_DELAY_TIMER_ID;
        if let Some(ms) = orders.wake_ms {
            let timer = tooltip_timer(now, ms);
            self.timers.insert(id, timer.clone());
            commands.push(TooltipCommand::Wake(timer));
        } else if orders.sleep {
            self.timers.remove(&id);
            commands.push(TooltipCommand::Sleep);
        }
        commands
    }

    /// A screen reader asks to see the title of `node`, or to be rid of it.
    pub(crate) fn accessibility_tooltip(&mut self, node: DomNodeId, show: bool) {
        let cause = TooltipCause::Call(Some(node));
        if !show {
            self.tooltip.withdraw(cause);
        } else if let Some(Some(title)) = self.title_subject(node, Via::Call) {
            let control = self.get_node_laid_out_bounds_on_screen(node);
            self.tooltip.ask(cause, &title.text, control);
        }
    }

    fn tooltip_seen(
        &self,
        manager: &TooltipManager,
        window_state: &FullWindowState,
        system_style: &SystemStyle,
    ) -> Seen {
        let mouse = &window_state.mouse_state;
        let path = self.hover_path();
        let hovered = path.iter().find_map(|node| {
            manager
                .hover_offer(*node)
                .map(Some)
                .or_else(|| self.title_subject(*node, Via::Pointer))
        });
        let person = mouse.cursor_position.get_position().and_then(|pointer| self.person_at(pointer, &path));
        let hovered = match person {
            // Another person's caret stands in front of the text it is in.
            Some((name, caret)) => {
                Some(Subject { owner: None, text: shortened(&name), anchor: Some(caret), via: Via::Pointer })
            }
            None => hovered.flatten(),
        };
        let focus = self
            .focus_manager
            .get_focused_node()
            .copied()
            .filter(|_| self.focus_manager.focus_is_visible);
        let focused = focus.and_then(|node| {
            manager
                .focus_offer(node)
                .or_else(|| self.title_subject(node, Via::Focus).flatten())
        });
        let animations = self.effective_system_animations();
        Seen {
            path,
            hovered,
            focus,
            focused,
            pointer: mouse.cursor_position.get_position(),
            pressed: mouse.left_down || mouse.right_down || mouse.middle_down,
            delay_ms: u64::from(system_style.input.hover_time_ms),
            fades: animations.focus_ring_duration_ms > 0,
        }
    }

    /// The front-most element under the pointer, then what it is inside of, up to the window's root.
    fn hover_path(&self) -> Vec<DomNodeId> {
        let Some(front) = self.hover_manager.current_hover_node_full() else {
            return Vec::new();
        };
        let mut path = azul_core::events::get_event_path(
            front,
            &|dom, node| self.layout_results.get(&dom)?.styled_dom.event_parent_of(node),
            &|dom| self.virtual_view_manager.host_of_nested_dom(dom),
        );
        path.reverse();
        path
    }

    /// What the `title` of `node` says: `None` without the attribute, `Some(None)` with an empty one,
    /// which as in a browser also silences the titles around it. Only a title does this, never an
    /// accessible label or the text an image stands for. The title of a `<transient-window>` names
    /// that window.
    fn title_subject(&self, node: DomNodeId, via: Via) -> Option<Option<Subject>> {
        let id: NodeId = node.node.into_crate_internal()?;
        let result = self.layout_results.get(&node.dom)?;
        let nodes = result.styled_dom.node_data.as_container();
        let data = nodes.get(id)?;
        if matches!(data.get_node_type(), azul_core::dom::NodeType::TransientWindow(_)) {
            return None;
        }
        let text = data.get_attribute("title")?;
        let text = shortened(&text);
        if text.as_str().is_empty() {
            return Some(None);
        }
        Some(Some(Subject { owner: Some(node), text, anchor: None, via }))
    }

    fn place_tooltip(
        &self,
        subject: &Subject,
        window_state: &FullWindowState,
    ) -> Option<FloatingPlacement> {
        if let Some(anchor) = subject.anchor {
            return Some(FloatingPlacement::tooltip(anchor));
        }
        let control =
            subject.owner.and_then(|owner| self.get_node_laid_out_bounds_on_screen(owner));
        if subject.via == Via::Focus {
            return control.map(FloatingPlacement::tooltip_beside);
        }
        let mouse = &window_state.mouse_state;
        match mouse.cursor_position.get_position() {
            Some(pointer) => Some(FloatingPlacement::tooltip_at_pointer(
                pointer,
                cursor_image(mouse.mouse_cursor_type.into_option()),
                control,
            )),
            None => {
                Some(FloatingPlacement::tooltip_beside(control.unwrap_or_else(LogicalRect::zero)))
            }
        }
    }

    /// The element of the open tip is no longer where it was when the tip opened: it was scrolled, by
    /// whatever means, or the page around it changed.
    fn tooltip_element_moved(&self, manager: &TooltipManager) -> bool {
        let Some(owner) = manager.open_owner() else {
            return false;
        };
        let now = self.get_node_laid_out_bounds_on_screen(owner).map(|rect| rect.origin);
        match (manager.element_at, now) {
            (Some(then), Some(now)) => {
                (then.x - now.x).abs() > MOVED_PX || (then.y - now.y).abs() > MOVED_PX
            }
            _ => false,
        }
    }

    fn tooltip_look(&self, window_state: &FullWindowState, system_style: &SystemStyle) -> TooltipLook {
        let context = self.dynamic_selector_context(window_state);
        let scale = system_style.preferences.effective_text_scale();
        TooltipLook::from_style(&skin_of_the_window(&context), &context, scale)
    }
}

/// The declarations of the tip in the theme of `context`: those of the Tooltip widget.
#[cfg(feature = "widgets")]
fn skin_of_the_window(context: &DynamicSelectorContext) -> Vec<CssPropertyWithConditions> {
    use crate::widgets::themes::UiTheme;
    let theme = azul_css::dynamic_selector::structural_app_theme(context.theme_chain.as_slice())
        .and_then(UiTheme::from_name)
        .unwrap_or_default();
    crate::widgets::tooltip::skin_for(theme).tip.as_ref().to_vec()
}

#[cfg(not(feature = "widgets"))]
fn skin_of_the_window(_context: &DynamicSelectorContext) -> Vec<CssPropertyWithConditions> {
    Vec::new()
}

/// `node` of the root DOM.
#[cfg(test)]
pub(crate) fn root_node(node: usize) -> DomNodeId {
    DomNodeId {
        dom: DomId::ROOT_ID,
        node: azul_core::styled_dom::NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(node))),
    }
}

#[cfg(test)]
#[path = "tooltip_test.rs"]
mod tooltip_test;
