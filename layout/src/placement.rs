//! Where a floating surface opens: a tooltip, a menu, a popover, a dropdown list.
//!
//! Every floating surface is placed by the same rule. It hangs off an anchor box (the
//! control it belongs to, or the pointer) at one point of that box and grows away from it;
//! when the screen has no room there it flips to the other side of the box, and whatever
//! still sticks out is slid back onto the screen. That is the model `xdg_positioner` takes
//! natively, so a Wayland compositor applies these rules itself, while every other backend
//! measures its surface, picks the screen the anchor is on with [`screen_for_anchor`] and
//! asks [`floating_frame`] where the surface goes. One rule, so a menu, a tooltip and a
//! picker cannot disagree about what the edge of a screen means.
//!
//! Placement happens in the logical coordinates of the window a surface is opened from:
//! its anchor is a box in that window, and the screens are brought into that window's
//! space by its [`WindowToScreen`]. That mapping is the one bridge to the shell's screen
//! unit - physical pixels on Windows and X11, points on macOS - and what crosses it is
//! typed ([`ScreenPoint`], [`ScreenRect`]), so a screen coordinate cannot be passed where
//! a window's logical one is meant, nor a logical one where the native API wants pixels.
//! The functions only compute, they never ask the system anything.
//!
//! `AppKit` speaks of points in a view's own coordinates, which count from the bottom
//! as often as from the top: [`ViewSpace`] is the one bridge to those.

use azul_core::{
    geom::{LogicalPosition, LogicalRect, LogicalSize, PhysicalPositionI32},
    window::MouseCursorType,
};

/// One end of an axis: the left or top end (`Start`), the middle, or the right or bottom
/// end (`End`).
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum AxisEnd {
    /// The left end of the x axis, the top end of the y axis.
    Start,
    /// The middle.
    Center,
    /// The right end of the x axis, the bottom end of the y axis.
    End,
}

impl AxisEnd {
    /// The opposite end; the middle stays where it is.
    #[must_use]
    pub const fn flipped(self) -> Self {
        match self {
            Self::Start => Self::End,
            Self::Center => Self::Center,
            Self::End => Self::Start,
        }
    }
}

/// How a floating surface is placed along one axis.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct AxisRule {
    /// The point of the anchor box the surface hangs from.
    pub anchor: AxisEnd,
    /// Which way the surface grows from that point: `End` grows right (or down), `Start`
    /// grows left (or up), `Center` centres the surface on the point.
    pub grow: AxisEnd,
    /// When the surface would leave the screen, open it on the other side of the anchor
    /// instead - but only if it fits there.
    pub flip: bool,
    /// When it still sticks out, move it back onto the screen.
    pub slide: bool,
    /// When it is longer than the screen, shorten it to the screen (the content scrolls).
    pub resize: bool,
}

impl AxisRule {
    /// Past the anchor's far end: below it on the y axis, right of it on the x axis.
    /// `flip` lets it open before the anchor when there is no room after it.
    #[must_use]
    pub const fn after(flip: bool) -> Self {
        Self {
            anchor: AxisEnd::End,
            grow: AxisEnd::End,
            flip,
            slide: true,
            resize: false,
        }
    }

    /// Before the anchor's near end: above it on the y axis, left of it on the x axis.
    #[must_use]
    pub const fn before(flip: bool) -> Self {
        Self {
            anchor: AxisEnd::Start,
            grow: AxisEnd::Start,
            flip,
            slide: true,
            resize: false,
        }
    }

    /// Lined up with the anchor's start edge and growing on past it - the left edges of a
    /// dropdown and its control together. Flipped, the end edges line up instead.
    #[must_use]
    pub const fn start_aligned(flip: bool) -> Self {
        Self {
            anchor: AxisEnd::Start,
            grow: AxisEnd::End,
            flip,
            slide: true,
            resize: false,
        }
    }

    /// Centred on the anchor, slid onto the screen.
    #[must_use]
    pub const fn centered() -> Self {
        Self {
            anchor: AxisEnd::Center,
            grow: AxisEnd::Center,
            flip: false,
            slide: true,
            resize: false,
        }
    }

    /// Exactly at the anchor's start, whatever the screen says: a surface that covers its
    /// parent window must not be pushed off it.
    #[must_use]
    pub const fn pinned() -> Self {
        Self {
            anchor: AxisEnd::Start,
            grow: AxisEnd::End,
            flip: false,
            slide: false,
            resize: false,
        }
    }

    /// The same rule, and a surface longer than the screen is shortened to it.
    #[must_use]
    pub const fn with_resize(mut self) -> Self {
        self.resize = true;
        self
    }
}

/// What a floating surface asks for: the box it opens from, and how it is placed against
/// that box on each axis.
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct FloatingPlacement {
    /// The box the surface opens from and must not cover: the control, or the pointer.
    pub anchor: LogicalRect,
    /// The placement along x.
    pub x: AxisRule,
    /// The placement along y.
    pub y: AxisRule,
}

impl FloatingPlacement {
    /// A placement from its parts.
    #[must_use]
    pub const fn new(anchor: LogicalRect, x: AxisRule, y: AxisRule) -> Self {
        Self { anchor, x, y }
    }

    /// Below the box with the left edges lined up - a dropdown, a menu opened for a
    /// control. No room below: above it. Too wide: the right edges line up when `flip_x`,
    /// otherwise it is slid sideways.
    #[must_use]
    pub const fn below(anchor: LogicalRect, flip_x: bool) -> Self {
        Self::new(anchor, AxisRule::start_aligned(flip_x), AxisRule::after(true))
    }

    /// Above the box with the left edges lined up. No room above: below it.
    #[must_use]
    pub const fn above(anchor: LogicalRect, flip_x: bool) -> Self {
        Self::new(anchor, AxisRule::start_aligned(flip_x), AxisRule::before(true))
    }

    /// Right of the box with the top edges lined up - a submenu beside its item. No room
    /// on the right: left of it.
    #[must_use]
    pub const fn right_of(anchor: LogicalRect) -> Self {
        Self::new(anchor, AxisRule::after(true), AxisRule::start_aligned(false))
    }

    /// Left of the box with the top edges lined up. No room on the left: right of it.
    #[must_use]
    pub const fn left_of(anchor: LogicalRect) -> Self {
        Self::new(anchor, AxisRule::before(true), AxisRule::start_aligned(false))
    }

    /// At a point, growing right and down from it - a context menu at the pointer. With
    /// `flip`, it opens left of and above the point where there is no room right or below.
    #[must_use]
    pub const fn at_point(point: LogicalPosition, flip: bool) -> Self {
        Self::new(
            LogicalRect::new(point, LogicalSize::zero()),
            AxisRule::after(flip),
            AxisRule::after(flip),
        )
    }

    /// Centred over the box - a dialog over its parent.
    #[must_use]
    pub const fn centered_over(anchor: LogicalRect) -> Self {
        Self::new(anchor, AxisRule::centered(), AxisRule::centered())
    }

    /// Exactly at `origin`, never moved - a surface that covers its parent window.
    #[must_use]
    pub const fn pinned(origin: LogicalPosition) -> Self {
        Self::new(
            LogicalRect::new(origin, LogicalSize::zero()),
            AxisRule::pinned(),
            AxisRule::pinned(),
        )
    }

    /// A tooltip for `anchor`, the box it explains (a control, or the pointer): below it
    /// with the left edges lined up; above it when there is no room below, with the right
    /// edges lined up when there is none to the right. Never taller than the screen.
    #[must_use]
    pub const fn tooltip(anchor: LogicalRect) -> Self {
        Self::new(
            anchor,
            AxisRule::start_aligned(true),
            AxisRule::after(true).with_resize(),
        )
    }

    /// A tooltip for a control the keyboard is on: [`Self::tooltip`], [`TOOLTIP_GAP`] clear of
    /// the control on whichever side it opens.
    #[must_use]
    pub const fn tooltip_beside(control: LogicalRect) -> Self {
        Self::tooltip(LogicalRect::new(
            LogicalPosition::new(control.origin.x, control.origin.y - TOOLTIP_GAP),
            LogicalSize::new(
                control.size.width,
                control.size.height + TOOLTIP_GAP + TOOLTIP_GAP,
            ),
        ))
    }

    /// A tooltip for the element under the pointer: [`TOOLTIP_GAP`] under the cursor's `image`
    /// and starting at its left edge, above it when there is no room below, and to the left when there is none
    /// to the right. `control` is the element's box: under (or over) a control up to
    /// [`TOOLTIP_CONTROL_HEIGHT`] high it leaves the whole control free to read, and stays
    /// at the pointer along x. A larger element - a card, a map - has no edge near the pointer.
    #[must_use]
    pub fn tooltip_at_pointer(
        pointer: LogicalPosition,
        image: CursorImage,
        control: Option<LogicalRect>,
    ) -> Self {
        let mut top = pointer.y - image.above;
        let mut bottom = pointer.y + image.below;
        if let Some(control) = control {
            let end = control.origin.y + control.size.height;
            let holds_the_pointer = control.origin.y <= pointer.y && pointer.y <= end;
            if control.size.height <= TOOLTIP_CONTROL_HEIGHT && holds_the_pointer {
                top = top.min(control.origin.y);
                bottom = bottom.max(end);
            }
        }
        Self::tooltip_beside(LogicalRect::new(
            LogicalPosition::new(pointer.x - image.left, top),
            LogicalSize::new(image.left + image.right, bottom - top),
        ))
    }

    /// Where the top-left of a surface of `size` goes before the screen has a say.
    #[must_use]
    pub const fn preferred_origin(&self, size: LogicalSize) -> LogicalPosition {
        LogicalPosition::new(
            origin_on_axis(
                self.x.anchor,
                self.x.grow,
                self.anchor.origin.x,
                self.anchor.size.width,
                size.width,
            ),
            origin_on_axis(
                self.y.anchor,
                self.y.grow,
                self.anchor.origin.y,
                self.anchor.size.height,
                size.height,
            ),
        )
    }
}

/// One screen in the space a surface is placed in - the logical coordinates of the
/// window it is opened from ([`WindowToScreen::screens`]).
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct ScreenRects {
    /// The whole screen.
    pub bounds: LogicalRect,
    /// The part a floating surface may cover: the screen less the menu bar, dock or
    /// taskbars.
    pub work_area: LogicalRect,
}

/// A point on the desktop in the shell's SCREEN unit: physical pixels on Windows and
/// X11, points on macOS. What window positions, monitor rects and native popup APIs are
/// given in. A type of its own, not a `LogicalPosition`, so the two cannot be mixed up.
#[derive(Debug, Default, Copy, Clone, PartialEq)]
pub struct ScreenPoint {
    /// Right of the desktop's origin.
    pub x: f32,
    /// Below the desktop's origin.
    pub y: f32,
}

impl ScreenPoint {
    /// A point from its coordinates.
    #[must_use]
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    /// Where a window's stored position says it is: `WindowPosition::Initialized`
    /// carries screen units.
    #[must_use]
    #[allow(clippy::cast_precision_loss)] // screen coordinates
    pub const fn of_window_position(position: PhysicalPositionI32) -> Self {
        Self::new(position.x as f32, position.y as f32)
    }
}

/// A size in the shell's screen unit (see [`ScreenPoint`]).
#[derive(Debug, Default, Copy, Clone, PartialEq)]
pub struct ScreenSize {
    /// Width in screen units.
    pub width: f32,
    /// Height in screen units.
    pub height: f32,
}

impl ScreenSize {
    /// A size from its extents.
    #[must_use]
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }
}

/// A rect on the desktop in the shell's screen unit (see [`ScreenPoint`]).
#[derive(Debug, Default, Copy, Clone, PartialEq)]
pub struct ScreenRect {
    /// The top-left corner.
    pub origin: ScreenPoint,
    /// The extent.
    pub size: ScreenSize,
}

impl ScreenRect {
    /// A rect from its corner and extent.
    #[must_use]
    pub const fn new(origin: ScreenPoint, size: ScreenSize) -> Self {
        Self { origin, size }
    }

    /// Whether `point` lies inside (the right and bottom edges excluded).
    #[must_use]
    pub const fn contains(&self, point: ScreenPoint) -> bool {
        point.x >= self.origin.x
            && point.x < self.origin.x + self.size.width
            && point.y >= self.origin.y
            && point.y < self.origin.y + self.size.height
    }
}

/// One screen of the desktop, in screen units.
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct DesktopScreen {
    /// The whole screen.
    pub bounds: ScreenRect,
    /// The part a floating surface may cover: the screen less the menu bar, dock or
    /// panels.
    pub work_area: ScreenRect,
}

/// How a window's logical content space lies on the screen: where the top-left of its
/// content area is, in screen units, and how many screen units one logical px is (the
/// DPI scale on Windows and X11, 1 on macOS where the screen unit is the point).
///
/// The shell knows this and nothing else does: it is what a window hands out to
/// everything that places a floating surface, and the only way between the two spaces.
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct WindowToScreen {
    /// The top-left of the window's content area on the screen.
    pub content_origin: ScreenPoint,
    /// Screen units per logical px.
    pub scale: f32,
}

impl WindowToScreen {
    /// The mapping of a window whose content starts at `content_origin` and whose
    /// logical px is `scale` screen units. A scale that is not a positive number is 1.
    #[must_use]
    pub const fn new(content_origin: ScreenPoint, scale: f32) -> Self {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        Self {
            content_origin,
            scale,
        }
    }

    /// Where a point of the window's content is on the screen.
    #[must_use]
    pub const fn point(&self, point: LogicalPosition) -> ScreenPoint {
        ScreenPoint::new(
            self.content_origin.x + point.x * self.scale,
            self.content_origin.y + point.y * self.scale,
        )
    }

    /// A logical size in screen units.
    #[must_use]
    pub const fn size(&self, size: LogicalSize) -> ScreenSize {
        ScreenSize::new(size.width * self.scale, size.height * self.scale)
    }

    /// Where a box of the window's content is on the screen.
    #[must_use]
    pub const fn rect(&self, rect: LogicalRect) -> ScreenRect {
        ScreenRect::new(self.point(rect.origin), self.size(rect.size))
    }

    /// Where a point of the screen is in the window's content.
    #[must_use]
    pub const fn window_point(&self, point: ScreenPoint) -> LogicalPosition {
        LogicalPosition::new(
            (point.x - self.content_origin.x) / self.scale,
            (point.y - self.content_origin.y) / self.scale,
        )
    }

    /// A size in screen units in logical px.
    #[must_use]
    pub const fn window_size(&self, size: ScreenSize) -> LogicalSize {
        LogicalSize::new(size.width / self.scale, size.height / self.scale)
    }

    /// Where a box of the screen is in the window's content.
    #[must_use]
    pub const fn window_rect(&self, rect: ScreenRect) -> LogicalRect {
        LogicalRect::new(self.window_point(rect.origin), self.window_size(rect.size))
    }

    /// A point of the window's content given in screen units from the content's
    /// top-left - the client coordinates a Win32 or X11 mouse message carries - as a
    /// logical point.
    #[must_use]
    pub const fn window_point_from_content_offset(&self, x: f32, y: f32) -> LogicalPosition {
        LogicalPosition::new(x / self.scale, y / self.scale)
    }

    /// How far `point` is from the content's top-left, in whole screen units: what
    /// `WindowPosition::RelativeToParentWindow` carries for a window opened from this one.
    #[must_use]
    pub const fn offset_from_content(&self, point: ScreenPoint) -> PhysicalPositionI32 {
        PhysicalPositionI32::new(
            round_to_i32(point.x - self.content_origin.x),
            round_to_i32(point.y - self.content_origin.y),
        )
    }

    /// The screens as they lie around this window, in its logical coordinates: what a
    /// floating surface opened from it is placed against.
    #[must_use]
    pub fn screens(&self, desktop: &[DesktopScreen]) -> Vec<ScreenRects> {
        desktop
            .iter()
            .map(|screen| ScreenRects {
                bounds: self.window_rect(screen.bounds),
                work_area: self.window_rect(screen.work_area),
            })
            .collect()
    }
}

/// The work area of the screen a surface anchored at `anchor` belongs on: the screen
/// that contains the anchor's centre, or else the screen nearest to it (a pointer in
/// the gap between two monitors). `None` when no screen is known.
#[must_use]
pub fn screen_for_anchor(anchor: LogicalRect, screens: &[ScreenRects]) -> Option<LogicalRect> {
    let point = LogicalPosition::new(
        anchor.origin.x + anchor.size.width / 2.0,
        anchor.origin.y + anchor.size.height / 2.0,
    );
    let distance = |bounds: &LogicalRect| {
        let dx = gap_to_span(point.x, bounds.origin.x, bounds.origin.x + bounds.size.width);
        let dy = gap_to_span(point.y, bounds.origin.y, bounds.origin.y + bounds.size.height);
        dx.hypot(dy)
    };
    screens
        .iter()
        .find(|screen| screen.bounds.contains(point))
        .or_else(|| {
            screens
                .iter()
                .min_by(|a, b| distance(&a.bounds).total_cmp(&distance(&b.bounds)))
        })
        .map(|screen| screen.work_area)
}

/// Where a floating surface of `size` goes on `screen` (a work area, from
/// [`screen_for_anchor`]): the frame it is shown at, its size shortened where its rule
/// allows and it is longer than the screen.
///
/// Per axis, in this order: shorten it to the screen (`resize`); if it would leave the
/// screen, open it on the other side of the anchor when it fits there (`flip`); slide
/// what still sticks out back on, the start edge winning for a surface longer than the
/// screen (`slide`). An anchor that is not a number - a position a callback computed from
/// nothing - opens at the screen's start rather than nowhere.
#[must_use]
pub const fn floating_frame(
    placement: &FloatingPlacement,
    size: LogicalSize,
    screen: LogicalRect,
) -> LogicalRect {
    let (x, width) = place_on_axis(
        placement.x,
        placement.anchor.origin.x,
        placement.anchor.size.width,
        size.width,
        screen.origin.x,
        screen.size.width,
    );
    let (y, height) = place_on_axis(
        placement.y,
        placement.anchor.origin.y,
        placement.anchor.size.height,
        size.height,
        screen.origin.y,
        screen.size.height,
    );
    LogicalRect::new(LogicalPosition::new(x, y), LogicalSize::new(width, height))
}

/// The space between a tooltip and what it must leave free (the cursor's image, a control), in
/// logical px.
pub const TOOLTIP_GAP: f32 = 4.0;

/// The tallest control a tooltip opens under instead of under the pointer, in logical px: two
/// lines of a button. The bottom of anything taller can be far from the pointer.
pub const TOOLTIP_CONTROL_HEIGHT: f32 = 48.0;

/// How far the picture of a mouse cursor reaches from its hot spot, in logical px.
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct CursorImage {
    pub left: f32,
    pub right: f32,
    pub above: f32,
    pub below: f32,
}

/// The reach of the system's cursor of this type (the arrow for none), as the desktops draw them
/// at their usual size.
#[must_use]
pub const fn cursor_image(cursor: Option<MouseCursorType>) -> CursorImage {
    use MouseCursorType as C;
    let (left, right, above, below) = match cursor {
        None | Some(C::Default | C::Arrow) => (0.0, 12.0, 0.0, 19.0),
        Some(C::Hand) => (6.0, 12.0, 1.0, 19.0),
        Some(C::Text | C::VerticalText) => (5.0, 5.0, 10.0, 10.0),
        // An arrow with a badge beside it, and the hourglass on it.
        Some(C::Alias | C::Copy | C::ContextMenu | C::Help | C::NoDrop | C::NotAllowed | C::Progress) => {
            (2.0, 22.0, 2.0, 24.0)
        }
        // The hot spot in the middle: crosses, hands that grab, double arrows, glasses.
        Some(_) => (12.0, 12.0, 12.0, 12.0),
    };
    CursorImage { left, right, above, below }
}

/// The widest a tooltip's text runs before it wraps, in logical px: about fifty
/// characters, where the platforms' own tooltips wrap.
pub const TOOLTIP_MAX_WIDTH: f32 = 360.0;

/// How wide a tooltip's text may run on a screen `screen_width` wide when the tooltip
/// has `padding` on either side of its text: [`TOOLTIP_MAX_WIDTH`], or less on a screen
/// too narrow for that, so the tooltip always fits beside itself.
#[must_use]
pub const fn tooltip_text_width(screen_width: f32, padding: f32) -> f32 {
    let room = screen_width - padding - padding;
    let width = if room < TOOLTIP_MAX_WIDTH {
        room
    } else {
        TOOLTIP_MAX_WIDTH
    };
    if width > 1.0 {
        width
    } else {
        1.0
    }
}

/// `value` rounded to the nearest whole number, halves away from zero; not a number is 0.
#[allow(clippy::cast_possible_truncation)] // whole screen units
const fn round_to_i32(value: f32) -> i32 {
    if value >= 0.0 {
        (value + 0.5) as i32
    } else {
        (value - 0.5) as i32
    }
}

/// How far `point` lies outside the span `start..end`, zero inside it.
const fn gap_to_span(point: f32, start: f32, end: f32) -> f32 {
    if point < start {
        start - point
    } else if point > end {
        point - end
    } else {
        0.0
    }
}

/// The start of a surface `len` long that hangs off the `anchor` end of the anchor span
/// and grows towards `grow`.
const fn origin_on_axis(
    anchor: AxisEnd,
    grow: AxisEnd,
    anchor_start: f32,
    anchor_len: f32,
    len: f32,
) -> f32 {
    let point = match anchor {
        AxisEnd::Start => anchor_start,
        AxisEnd::Center => anchor_start + anchor_len / 2.0,
        AxisEnd::End => anchor_start + anchor_len,
    };
    match grow {
        AxisEnd::Start => point - len,
        AxisEnd::Center => point - len / 2.0,
        AxisEnd::End => point,
    }
}

/// Whether a surface from `start`, `len` long, lies within `screen_start..screen_end`.
const fn fits(start: f32, len: f32, screen_start: f32, screen_end: f32) -> bool {
    start >= screen_start && start + len <= screen_end
}

/// One axis of [`floating_frame`]: the surface's start and length.
const fn place_on_axis(
    rule: AxisRule,
    anchor_start: f32,
    anchor_len: f32,
    len: f32,
    screen_start: f32,
    screen_len: f32,
) -> (f32, f32) {
    let anchor_start = if anchor_start.is_finite() {
        anchor_start
    } else {
        screen_start
    };
    let anchor_len = if anchor_len.is_finite() && anchor_len > 0.0 {
        anchor_len
    } else {
        0.0
    };
    let mut len = if len.is_finite() && len > 0.0 { len } else { 0.0 };
    if rule.resize && screen_len >= 0.0 && len > screen_len {
        len = screen_len;
    }
    let screen_end = screen_start + screen_len;

    let mut start = origin_on_axis(rule.anchor, rule.grow, anchor_start, anchor_len, len);
    if rule.flip && !fits(start, len, screen_start, screen_end) {
        let flipped = origin_on_axis(
            rule.anchor.flipped(),
            rule.grow.flipped(),
            anchor_start,
            anchor_len,
            len,
        );
        if fits(flipped, len, screen_start, screen_end) {
            start = flipped;
        }
    }
    if rule.slide {
        if start + len > screen_end {
            start = screen_end - len;
        }
        if start < screen_start {
            start = screen_start;
        }
    }
    (start, len)
}

/// Where a view's own coordinates count their y from.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum ViewOrigin {
    /// The bottom left corner, y grows upwards (an `AppKit` view, unless it is flipped).
    BottomLeft,
    /// The top left corner, y grows downwards.
    TopLeft,
}

/// The own coordinates of the view that shows a window's content, as the view says them
/// now: its bounds and the corner they count from.
///
/// The content hangs from the view's top edge. The height of the content (what it was last
/// laid out for) is not the height of the view while a resize or another title bar is on
/// its way, so a point is turned with the view's own height, never with the content's.
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct ViewSpace {
    /// The origin of the view's bounds: x and y.
    pub origin: [f64; 2],
    /// The height of the view's bounds.
    pub height: f64,
    /// The corner the bounds count from.
    pub counts_from: ViewOrigin,
}

impl ViewSpace {
    /// The y of a point `from_top` below the view's top edge - and, the turn being its own
    /// inverse, how far below the top edge the y `from_top` is.
    fn turned(&self, y: f64) -> f64 {
        match self.counts_from {
            ViewOrigin::BottomLeft => self.height - y,
            ViewOrigin::TopLeft => y,
        }
    }

    /// Where a point of the window's content is in the view's coordinates: x and y.
    #[must_use]
    pub fn view_point(&self, point: LogicalPosition) -> [f64; 2] {
        [
            self.origin[0] + f64::from(point.x),
            self.origin[1] + self.turned(f64::from(point.y)),
        ]
    }

    /// Where a point of the view (x and y in its coordinates) is in the window's content.
    #[must_use]
    #[allow(clippy::cast_possible_truncation)] // logical px of a window
    pub fn window_point(&self, point: [f64; 2]) -> LogicalPosition {
        LogicalPosition::new(
            (point[0] - self.origin[0]) as f32,
            self.turned(point[1] - self.origin[1]) as f32,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A click 30 px below the top of a view of 600 px, and the same content point.
    #[test]
    fn a_point_of_the_content_hangs_from_the_top_of_its_view() {
        let click = LogicalPosition::new(120.0, 30.0);
        for (counts_from, y) in [(ViewOrigin::BottomLeft, 570.0), (ViewOrigin::TopLeft, 30.0)] {
            let view = ViewSpace {
                origin: [0.0, 0.0],
                height: 600.0,
                counts_from,
            };
            assert_eq!(view.view_point(click), [120.0, y], "{counts_from:?}");
            assert_eq!(view.window_point([120.0, y]), click, "{counts_from:?}");
        }
    }

    /// Bounds that do not start at 0 (a view scrolled by its bounds) move both ways alike.
    #[test]
    fn a_view_whose_bounds_start_elsewhere_is_turned_there() {
        for counts_from in [ViewOrigin::BottomLeft, ViewOrigin::TopLeft] {
            let view = ViewSpace {
                origin: [10.0, -20.0],
                height: 400.0,
                counts_from,
            };
            let point = LogicalPosition::new(7.0, 90.0);
            assert_eq!(view.window_point(view.view_point(point)), point, "{counts_from:?}");
            assert_eq!(view.view_point(point)[0], 17.0);
        }
    }

    /// The menu of a control opens under the control also while the window's content was laid
    /// out for another height than its view has now: only the view's height counts.
    #[test]
    fn a_taller_view_moves_no_point_away_from_its_top() {
        let under_a_button = LogicalPosition::new(16.0, 52.0);
        for height in [572.0, 600.0, 900.0] {
            let view = ViewSpace {
                origin: [0.0, 0.0],
                height,
                counts_from: ViewOrigin::BottomLeft,
            };
            assert_eq!(height - view.view_point(under_a_button)[1], 52.0);
        }
    }

    fn rect(x: f32, y: f32, w: f32, h: f32) -> LogicalRect {
        LogicalRect::new(LogicalPosition::new(x, y), LogicalSize::new(w, h))
    }

    #[test]
    fn a_tooltip_at_the_pointer_stands_under_the_cursor_and_clear_of_it() {
        let size = LogicalSize::new(200.0, 24.0);
        let arrow = cursor_image(None);
        let open = |x, y, control| {
            floating_frame(
                &FloatingPlacement::tooltip_at_pointer(LogicalPosition::new(x, y), arrow, control),
                size,
                SCREEN,
            )
        };
        // On a card 540 px high: at the pointer, not under the card.
        let card = Some(rect(100.0, 100.0, 960.0, 540.0));
        assert_eq!(open(400.0, 300.0, card), rect(400.0, 300.0 + 19.0 + 4.0, 200.0, 24.0));
        // On a button: under the button, near the pointer along x.
        let button = Some(rect(380.0, 290.0, 500.0, 40.0));
        assert_eq!(open(700.0, 295.0, button), rect(700.0, 334.0, 200.0, 24.0));
        // The pointer low on the button: its image reaches past the edge, and stays free too.
        assert_eq!(open(700.0, 328.0, button), rect(700.0, 351.0, 200.0, 24.0));
        // At the screen's edges: above, and to the left.
        assert_eq!(open(400.0, 1070.0, None), rect(400.0, 1042.0, 200.0, 24.0));
        let low_button = Some(rect(380.0, 1040.0, 500.0, 30.0));
        assert_eq!(open(700.0, 1050.0, low_button), rect(700.0, 1012.0, 200.0, 24.0));
        assert_eq!(open(1900.0, 300.0, None), rect(1712.0, 323.0, 200.0, 24.0));
    }

    /// Wherever the pointer is on the screen, and whatever cursor it wears.
    #[test]
    fn a_tooltip_is_never_under_the_pointer() {
        for cursor in [None, Some(MouseCursorType::Hand), Some(MouseCursorType::Text), Some(MouseCursorType::Move)] {
            for x in (0..1920).step_by(60) {
                for y in (0..1080).step_by(36) {
                    #[allow(clippy::cast_precision_loss)]
                    let at = LogicalPosition::new(x as f32, y as f32);
                    let button = rect(at.x - 20.0, at.y - 8.0, 80.0, 28.0);
                    for control in [None, Some(button)] {
                        let frame = floating_frame(
                            &FloatingPlacement::tooltip_at_pointer(at, cursor_image(cursor), control),
                            LogicalSize::new(360.0, 120.0),
                            SCREEN,
                        );
                        assert!(!frame.contains(at), "{cursor:?} at {at:?}: under the tooltip {frame:?}");
                        assert!(
                            frame.origin.y >= at.y + TOOLTIP_GAP
                                || frame.origin.y + frame.size.height <= at.y - TOOLTIP_GAP,
                            "{cursor:?} at {at:?}: {frame:?} is not clear of it"
                        );
                    }
                }
            }
        }
    }

    /// The pointer as a tooltip's anchor: its hot spot, and the cursor image below it.
    fn pointer(x: f32, y: f32) -> LogicalRect {
        rect(x, y, 0.0, 20.0)
    }

    const SCREEN: LogicalRect = LogicalRect::new(
        LogicalPosition::new(0.0, 0.0),
        LogicalSize::new(1920.0, 1080.0),
    );

    #[test]
    fn a_tooltip_with_room_opens_below_the_pointer_with_its_left_edge_at_it() {
        let frame = floating_frame(
            &FloatingPlacement::tooltip(pointer(400.0, 300.0)),
            LogicalSize::new(200.0, 40.0),
            SCREEN,
        );
        assert_eq!(frame, rect(400.0, 320.0, 200.0, 40.0));
    }

    #[test]
    fn a_tooltip_at_the_right_edge_of_a_screen_opens_left_of_the_cursor() {
        let frame = floating_frame(
            &FloatingPlacement::tooltip(pointer(1850.0, 300.0)),
            LogicalSize::new(200.0, 40.0),
            SCREEN,
        );
        assert_eq!(
            (frame.origin.x, frame.origin.y),
            (1650.0, 320.0),
            "no room right of the pointer: the tooltip's right edge is at the pointer"
        );
    }

    #[test]
    fn a_tooltip_at_the_bottom_edge_of_a_screen_opens_above_the_pointer() {
        let frame = floating_frame(
            &FloatingPlacement::tooltip(pointer(400.0, 1050.0)),
            LogicalSize::new(200.0, 40.0),
            SCREEN,
        );
        assert_eq!(
            (frame.origin.x, frame.origin.y),
            (400.0, 1010.0),
            "no room below the pointer: the tooltip's bottom edge is at the pointer's hot spot"
        );
    }

    #[test]
    fn a_tooltip_in_the_bottom_right_corner_opens_above_and_left_of_the_pointer() {
        let frame = floating_frame(
            &FloatingPlacement::tooltip(pointer(1900.0, 1060.0)),
            LogicalSize::new(300.0, 60.0),
            SCREEN,
        );
        assert_eq!(frame, rect(1600.0, 1000.0, 300.0, 60.0));
    }

    #[test]
    fn a_tooltip_on_a_second_monitor_stays_on_that_monitor() {
        // A monitor left of and above the primary one: its coordinates are negative.
        let second = ScreenRects {
            bounds: rect(-1920.0, -200.0, 1920.0, 1080.0),
            work_area: rect(-1920.0, -175.0, 1920.0, 1055.0),
        };
        let primary = ScreenRects {
            bounds: SCREEN,
            work_area: rect(0.0, 25.0, 1920.0, 1055.0),
        };
        let anchor = pointer(-30.0, 840.0);
        let screen = screen_for_anchor(anchor, &[primary, second]).expect("a screen is known");
        assert_eq!(screen, second.work_area, "the pointer is on the second monitor");

        let frame = floating_frame(
            &FloatingPlacement::tooltip(anchor),
            LogicalSize::new(200.0, 40.0),
            screen,
        );
        assert_eq!(
            frame,
            rect(-230.0, 800.0, 200.0, 40.0),
            "flipped left of and above the pointer, not slid across onto the primary monitor"
        );
    }

    #[test]
    fn a_tooltip_wider_than_its_screen_starts_at_the_screens_left_edge() {
        let narrow = rect(100.0, 0.0, 300.0, 600.0);
        let frame = floating_frame(
            &FloatingPlacement::tooltip(pointer(250.0, 100.0)),
            LogicalSize::new(500.0, 40.0),
            narrow,
        );
        assert_eq!(frame.origin.x, 100.0, "the start of the text is what stays readable");
        assert_eq!(frame.origin.y, 120.0);
    }

    #[test]
    fn a_tooltip_taller_than_its_screen_is_cut_to_the_screen() {
        let frame = floating_frame(
            &FloatingPlacement::tooltip(pointer(400.0, 300.0)),
            LogicalSize::new(200.0, 5000.0),
            SCREEN,
        );
        assert_eq!(frame, rect(400.0, 0.0, 200.0, 1080.0));
    }

    #[test]
    fn a_tooltip_at_a_position_that_is_not_a_number_still_opens_on_its_screen() {
        let frame = floating_frame(
            &FloatingPlacement::tooltip(rect(f32::NAN, f32::INFINITY, 0.0, 0.0)),
            LogicalSize::new(200.0, f32::NAN),
            SCREEN,
        );
        assert!(
            frame.origin.x.is_finite()
                && frame.origin.y.is_finite()
                && frame.size.width.is_finite()
                && frame.size.height.is_finite(),
            "a frame that is not a number would hide the tooltip or crash the window system: \
             {frame:?}"
        );
        assert!(SCREEN.contains(frame.origin));
    }

    #[test]
    fn a_surface_only_flips_when_the_other_side_has_room() {
        // A menu taller than the room both above and below its control: flipping would
        // not help, so it stays below and slides up as far as it must.
        let control = rect(100.0, 500.0, 120.0, 30.0);
        let frame = floating_frame(
            &FloatingPlacement::below(control, true),
            LogicalSize::new(150.0, 700.0),
            SCREEN,
        );
        assert_eq!(frame.origin.y, 380.0);
    }

    #[test]
    fn a_dropdown_too_wide_for_the_right_lines_up_its_right_edge_with_its_control() {
        let control = rect(1800.0, 100.0, 100.0, 30.0);
        let flipping = floating_frame(
            &FloatingPlacement::below(control, true),
            LogicalSize::new(300.0, 200.0),
            SCREEN,
        );
        assert_eq!(flipping.origin.x, 1600.0, "right edges together at 1900");
        let sliding = floating_frame(
            &FloatingPlacement::below(control, false),
            LogicalSize::new(300.0, 200.0),
            SCREEN,
        );
        assert_eq!(sliding.origin.x, 1620.0, "slid until it touches the screen's edge");
    }

    #[test]
    fn a_pinned_surface_is_never_moved_by_the_screen() {
        let frame = floating_frame(
            &FloatingPlacement::pinned(LogicalPosition::new(-50.0, -20.0)),
            LogicalSize::new(800.0, 600.0),
            SCREEN,
        );
        assert_eq!(frame, rect(-50.0, -20.0, 800.0, 600.0));
    }

    #[test]
    fn the_screen_of_a_surface_is_the_one_its_anchor_is_on_or_else_the_nearest() {
        let left = ScreenRects {
            bounds: rect(0.0, 0.0, 1920.0, 1080.0),
            work_area: rect(0.0, 0.0, 1920.0, 1040.0),
        };
        let right = ScreenRects {
            bounds: rect(1920.0, 0.0, 2560.0, 1440.0),
            work_area: rect(1920.0, 0.0, 2560.0, 1400.0),
        };
        let screens = [left, right];
        assert_eq!(
            screen_for_anchor(rect(1920.0, 500.0, 0.0, 0.0), &screens),
            Some(right.work_area),
            "the first column of the right monitor belongs to the right monitor"
        );
        assert_eq!(
            screen_for_anchor(rect(1800.0, 500.0, 200.0, 30.0), &screens),
            Some(left.work_area),
            "a control straddling two monitors belongs to the one its centre is on"
        );
        assert_eq!(
            screen_for_anchor(rect(1900.0, 1300.0, 0.0, 0.0), &screens),
            Some(right.work_area),
            "below the short left monitor and beside the tall right one: the right one is nearer"
        );
        assert_eq!(screen_for_anchor(rect(0.0, 0.0, 0.0, 0.0), &[]), None);
    }

    /// A window on a 2x display at (300, 200) on the desktop sees a monitor's rect in its
    /// own logical px, and that rect maps back onto the same screen pixels.
    #[test]
    fn a_screen_rect_seen_from_a_scaled_window_is_in_its_logical_px() {
        let window = WindowToScreen::new(ScreenPoint::new(300.0, 200.0), 2.0);
        let monitor = ScreenRect::new(ScreenPoint::new(0.0, 0.0), ScreenSize::new(3840.0, 2160.0));
        let seen = window.window_rect(monitor);
        assert_eq!(seen, rect(-150.0, -100.0, 1920.0, 1080.0));
        assert_eq!(window.rect(seen), monitor, "the two spaces map onto each other exactly");
        assert_eq!(
            window.point(LogicalPosition::new(10.0, 20.0)),
            ScreenPoint::new(320.0, 240.0)
        );
        assert_eq!(
            window.offset_from_content(window.point(LogicalPosition::new(10.0, 20.0))),
            PhysicalPositionI32::new(20, 40),
            "an offset from the content origin is in screen units"
        );
        assert_eq!(
            window.window_point_from_content_offset(20.0, 40.0),
            LogicalPosition::new(10.0, 20.0),
            "a mouse message's client pixels are half as many logical px"
        );
    }

    /// A monitor left of the window's own has negative coordinates in the window's space,
    /// and a scale that is not a number is taken as 1.
    #[test]
    fn a_monitor_left_of_the_window_has_negative_window_coordinates() {
        let window = WindowToScreen::new(ScreenPoint::new(100.0, 50.0), f32::NAN);
        let screens = window.screens(&[DesktopScreen {
            bounds: ScreenRect::new(ScreenPoint::new(-1920.0, 0.0), ScreenSize::new(1920.0, 1080.0)),
            work_area: ScreenRect::new(
                ScreenPoint::new(-1920.0, 0.0),
                ScreenSize::new(1920.0, 1040.0),
            ),
        }]);
        assert_eq!(screens.len(), 1);
        assert_eq!(screens[0].bounds, rect(-2020.0, -50.0, 1920.0, 1080.0));
        assert_eq!(screens[0].work_area, rect(-2020.0, -50.0, 1920.0, 1040.0));
    }

    #[test]
    fn a_tooltip_on_a_narrow_screen_wraps_at_the_screen_width() {
        assert_eq!(tooltip_text_width(1920.0, 4.0), TOOLTIP_MAX_WIDTH);
        assert_eq!(tooltip_text_width(208.0, 4.0), 200.0);
        assert_eq!(tooltip_text_width(0.0, 4.0), 1.0, "never zero or negative");
    }
}
