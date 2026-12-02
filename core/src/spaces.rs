//! Strongly typed pointer and layout coordinate spaces (`#[repr(transparent)]` over `LogicalPosition` / `LogicalRect`).
//!
//! Each space marks a distinct transformation stage (`WindowPoint` -> `StaticLayoutPoint` ->
//! `BorderBoxLocal` -> `ContentBoxLocal` -> `ScrolledContentPoint`) so ancestor scroll `A`,
//! static border-box origin `P`, content inset `E`, and own scroll `S` cannot be mixed or double-counted.
//! All conversions are `const fn` with zero runtime overhead.

use crate::geom::{LogicalPosition, LogicalRect};

/// Scroll container content offset (up/left relative to its scrollport).
///
/// Kept distinct from positions so scroll offsets and coordinates cannot be mixed at call sites.
#[derive(Debug, Copy, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct ScrollOffset(pub LogicalPosition);

impl ScrollOffset {
    /// Zero scroll offset.
    #[inline]
    #[must_use]
    pub const fn zero() -> Self {
        Self(LogicalPosition::zero())
    }

    /// Build an offset from raw components.
    #[inline]
    #[must_use]
    pub const fn new(x: f32, y: f32) -> Self {
        Self(LogicalPosition { x, y })
    }

    /// The raw offset.
    #[inline]
    #[must_use]
    pub const fn get(self) -> LogicalPosition {
        self.0
    }

    /// Accumulate another container's offset into this one.
    #[inline]
    #[must_use]
    pub const fn plus(self, other: Self) -> Self {
        Self(LogicalPosition {
            x: self.0.x + other.0.x,
            y: self.0.y + other.0.y,
        })
    }
}

/// Left and top inset from a node's border box to its content box (`padding + border-width`).
#[derive(Debug, Copy, Clone, Default, PartialEq)]
#[repr(C)]
pub struct ContentInset {
    /// `padding-left + border-left-width`
    pub left: f32,
    /// `padding-top + border-top-width`
    pub top: f32,
}

impl ContentInset {
    /// Zero padding and zero border (content box equals border box).
    pub const ZERO: Self = Self {
        left: 0.0,
        top: 0.0,
    };

    /// Build an inset from the already-summed left/top edges.
    #[inline]
    #[must_use]
    pub const fn new(left: f32, top: f32) -> Self {
        Self { left, top }
    }
}

/// Declare a `#[repr(transparent)]` point newtype with the shared boilerplate.
macro_rules! point_space {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        // Preserve `LogicalPosition`'s trait set (including quantized Eq/Ord/Hash).
        #[derive(Debug, Copy, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[repr(transparent)]
        pub struct $name(LogicalPosition);

        impl $name {
            /// Wraps a raw position already in this coordinate space (for use at producer boundaries).
            #[inline]
            #[must_use]
            pub const fn new(p: LogicalPosition) -> Self {
                Self(p)
            }

            /// The origin of this space.
            #[inline]
            #[must_use]
            pub const fn zero() -> Self {
                Self(LogicalPosition::zero())
            }

            /// Unwraps to an untyped position (for use at consumer boundaries with documented space expectations).
            #[inline]
            #[must_use]
            pub const fn get(self) -> LogicalPosition {
                self.0
            }

            /// The x component, in this space.
            #[inline]
            #[must_use]
            pub const fn x(self) -> f32 {
                self.0.x
            }

            /// The y component, in this space.
            #[inline]
            #[must_use]
            pub const fn y(self) -> f32 {
                self.0.y
            }
        }
    };
}

point_space! {
    /// Space 1: raw pointer position in window coordinates as delivered by the platform.
    WindowPoint
}

point_space! {
    /// Space 2: window point mapped into static layout coordinates (`calculated_positions` space)
    /// with ancestor scroll and transforms inverted (`w + A`), excluding the node's own scroll.
    StaticLayoutPoint
}

point_space! {
    /// Space 3: coordinates relative to a node's static border-box origin (`w + A - P`), excluding own scroll.
    ///
    /// Matches WebRender's `point_relative_to_item` and `CallbackInfo::get_cursor_relative_to_node`
    /// (used by sliders, split panes, color wheels, and pan gestures).
    BorderBoxLocal
}

point_space! {
    /// Space 4: coordinates relative to a node's static content-box origin (`w + A - P - E`), excluding own scroll.
    ContentBoxLocal
}

point_space! {
    /// Space 5: content-box-local coordinates with the node's own scroll applied (`w + A - P - E + S`).
    ///
    /// Required by `UnifiedLayout::hittest_cursor` because inline text layout is built unscrolled.
    ScrolledContentPoint
}

impl WindowPoint {
    /// Maps into static layout space by adding accumulated ancestor scroll (`w -> w + A`).
    ///
    /// Pass an ancestors-only sum ([`Inclusivity::AncestorsOnly`]) to avoid double-counting own scroll.
    #[inline]
    #[must_use]
    pub const fn to_static_layout(self, ancestor_scroll: ScrollOffset) -> StaticLayoutPoint {
        StaticLayoutPoint(LogicalPosition {
            x: self.0.x + ancestor_scroll.0.x,
            y: self.0.y + ancestor_scroll.0.y,
        })
    }
}

impl StaticLayoutPoint {
    /// Maps back to window space (`w + A -> w`).
    #[inline]
    #[must_use]
    pub const fn to_window(self, ancestor_scroll: ScrollOffset) -> WindowPoint {
        WindowPoint(LogicalPosition {
            x: self.0.x - ancestor_scroll.0.x,
            y: self.0.y - ancestor_scroll.0.y,
        })
    }

    /// Subtracts the node's static border-box origin (`w + A -> w + A - P`).
    #[inline]
    #[must_use]
    pub const fn to_border_box_local(self, border_box_origin: LogicalPosition) -> BorderBoxLocal {
        BorderBoxLocal(LogicalPosition {
            x: self.0.x - border_box_origin.x,
            y: self.0.y - border_box_origin.y,
        })
    }
}

impl BorderBoxLocal {
    /// Adds back the node's static border-box origin (`w + A - P -> w + A`).
    #[inline]
    #[must_use]
    pub const fn to_static_layout(self, border_box_origin: LogicalPosition) -> StaticLayoutPoint {
        StaticLayoutPoint(LogicalPosition {
            x: self.0.x + border_box_origin.x,
            y: self.0.y + border_box_origin.y,
        })
    }

    /// Steps inward from border box to content box (`... - P -> ... - P - E`).
    #[inline]
    #[must_use]
    pub const fn to_content_box_local(self, inset: ContentInset) -> ContentBoxLocal {
        ContentBoxLocal(LogicalPosition {
            x: self.0.x - inset.left,
            y: self.0.y - inset.top,
        })
    }
}

impl ContentBoxLocal {
    /// Steps outward from content box to border box (`... - P - E -> ... - P`).
    #[inline]
    #[must_use]
    pub const fn to_border_box_local(self, inset: ContentInset) -> BorderBoxLocal {
        BorderBoxLocal(LogicalPosition {
            x: self.0.x + inset.left,
            y: self.0.y + inset.top,
        })
    }

    /// Adds the node's own scroll offset to enter scrollable content space (`... - P - E -> ... - P - E + S`).
    #[inline]
    #[must_use]
    pub const fn scrolled_by(self, own_scroll: ScrollOffset) -> ScrolledContentPoint {
        ScrolledContentPoint(LogicalPosition {
            x: self.0.x + own_scroll.0.x,
            y: self.0.y + own_scroll.0.y,
        })
    }
}

impl ScrolledContentPoint {
    /// Subtracts the node's own scroll offset (`... + S -> ...`).
    #[inline]
    #[must_use]
    pub const fn unscrolled_by(self, own_scroll: ScrollOffset) -> ContentBoxLocal {
        ContentBoxLocal(LogicalPosition {
            x: self.0.x - own_scroll.0.x,
            y: self.0.y - own_scroll.0.y,
        })
    }

    /// Clamps coordinates to `0..=width` and `0..=height`, e.g. when a drag leaves the block.
    #[inline]
    #[must_use]
    pub const fn clamp_to(self, width: f32, height: f32) -> Self {
        Self(LogicalPosition {
            x: self.0.x.clamp(0.0, width.max(0.0)),
            y: self.0.y.clamp(0.0, height.max(0.0)),
        })
    }
}

/// Declare a `#[repr(transparent)]` rect newtype: the rect half of the
/// vocabulary, for the text path's cursor -> screen direction.
macro_rules! rect_space {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Copy, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[repr(transparent)]
        pub struct $name(LogicalRect);

        impl $name {
            /// Wraps a raw rect already in this coordinate space (for use at producer boundaries).
            #[inline]
            #[must_use]
            pub const fn new(r: LogicalRect) -> Self {
                Self(r)
            }

            /// Unwraps to an untyped rect (for use at consumer boundaries).
            #[inline]
            #[must_use]
            pub const fn get(self) -> LogicalRect {
                self.0
            }
        }
    };
}

rect_space! {
    /// Unscrolled inline text layout rect relative to the block's content box (from
    /// `UnifiedLayout::get_cursor_rect` / `get_selection_rects`); convert via `TextTarget::rect_to_window`.
    TextLayoutRect
}

rect_space! {
    /// Rect in final window coordinates with all scroll, transform, and nested-DOM offsets applied
    /// (used for platform IME positioning).
    WindowRect
}

/// Controls whether an ancestor tree walk starts at the node itself or at its parent.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum Inclusivity {
    /// Start at the node itself. Correct when the node's own scrolling is part
    /// of the answer: how far this box's content has moved, or which box a
    /// caret inside it lives in.
    SelfAndAncestors,
    /// Start at the node's parent (appropriate for box position queries or scroll-chaining to outer containers).
    AncestorsOnly,
}

impl Inclusivity {
    /// Whether the walk visits the starting node.
    #[inline]
    #[must_use]
    pub const fn includes_self(self) -> bool {
        matches!(self, Self::SelfAndAncestors)
    }
}

#[cfg(test)]
#[path = "spaces_test.rs"]
mod spaces_test;
