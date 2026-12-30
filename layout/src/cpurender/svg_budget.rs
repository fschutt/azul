//! How much of one drawing is painted.
//!
//! An SVG can name a part of itself again and again: ten `<use>` that each name a group of ten
//! `<use>`, sixteen levels deep, are a few kilobytes and ten thousand million million shapes. A
//! group with an opacity is painted onto a picture of its own first, as large as the whole
//! drawing. So a drawing is painted from a budget ([`ContentLimits`]), made once for each
//! document: what no longer fits is left out, the rest of the drawing is there.

use core::cell::Cell;

use azul_css::limits::ContentLimits;

/// Whether there is still something in the budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub(super) enum Room {
    Left,
    Spent,
}

/// Where a group with an opacity or a blend mode is painted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub(super) enum GroupSurface {
    /// On a picture of its own; [`SvgBudget::close_layer`] gives it back.
    OwnLayer,
    /// Straight onto the picture below: too many layers are open already.
    Below,
}

/// What is left for one drawing.
pub(super) struct SvgBudget {
    limits: ContentLimits,
    repeated: Cell<usize>,
    pixels: Cell<u64>,
    open_layers: Cell<usize>,
    depth: Cell<usize>,
}

impl SvgBudget {
    /// The budget of a drawing whose finished picture has `picture` pixels.
    pub(super) fn new(limits: ContentLimits, picture: u64) -> Self {
        Self {
            limits,
            repeated: Cell::new(limits.svg_repeated),
            pixels: Cell::new(
                limits
                    .svg_pixels
                    .max(picture.saturating_mul(limits.svg_overpaint)),
            ),
            open_layers: Cell::new(0),
            depth: Cell::new(0),
        }
    }

    /// Asks to draw a part of the document once more that weighs `weight`
    /// ([`element_weight`]). Refused before the part is copied or walked.
    pub(super) fn repeat(&self, weight: usize) -> Room {
        match self.repeated.get().checked_sub(weight) {
            Some(left) => {
                self.repeated.set(left);
                self.room()
            }
            None => Room::Spent,
        }
    }

    /// Whether anything more is painted.
    pub(super) fn room(&self) -> Room {
        if self.pixels.get() == 0 {
            Room::Spent
        } else {
            Room::Left
        }
    }

    /// `pixels` were painted.
    pub(super) fn painted(&self, pixels: u64) {
        self.pixels.set(self.pixels.get().saturating_sub(pixels));
    }

    /// Asks to go one element deeper, which is a call inside a call; [`Self::leave`] comes back.
    pub(super) fn enter(&self) -> Room {
        let depth = self.depth.get();
        if depth >= self.limits.svg_depth {
            return Room::Spent;
        }
        self.depth.set(depth + 1);
        Room::Left
    }

    /// The element of an [`Self::enter`] that said [`Room::Left`] is painted.
    pub(super) fn leave(&self) {
        self.depth.set(self.depth.get().saturating_sub(1));
    }

    /// Asks for a layer of `pixels`: it is cleared, and later put onto the picture below.
    pub(super) fn open_layer(&self, pixels: u64) -> GroupSurface {
        let open = self.open_layers.get();
        if open >= self.limits.svg_layers {
            return GroupSurface::Below;
        }
        self.open_layers.set(open + 1);
        self.painted(pixels.saturating_mul(2));
        GroupSurface::OwnLayer
    }

    /// The layer of [`GroupSurface::OwnLayer`] is gone again.
    pub(super) fn close_layer(&self) {
        self.open_layers
            .set(self.open_layers.get().saturating_sub(1));
    }

    /// Whether a line of `length` is cut into dashes by a pattern of `period` and `pairs`, or
    /// has so many of them that it is drawn solid.
    pub(super) fn dashes(&self, length: f64, period: f64, pairs: usize) -> Dashes {
        #[allow(clippy::cast_precision_loss)] // counts far below 2^52
        let (pairs, most) = (pairs as f64, self.limits.border_dashes as f64);
        let count = length / period * pairs;
        // A length that is no number is not walked either.
        if !count.is_finite() || count > most {
            return Dashes::DrawnSolid;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0..=most
        Dashes::Walked(count.max(0.0) as u64)
    }

    /// Asks to outline a line `width` wide with `corners` corners and ends. The outline of a
    /// round one has the more points the wider it is, whether they are on the picture or not.
    pub(super) fn outline(&self, corners: u64, width: f64) -> Room {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // a rounded-up count
        let points = (8.0 * (1.0 + width.abs().sqrt())) as u64;
        self.painted(corners.saturating_mul(points));
        self.room()
    }

    #[cfg(test)]
    pub(super) fn pixels_left(&self) -> u64 {
        self.pixels.get()
    }

    #[cfg(test)]
    pub(super) fn repeated_left(&self) -> usize {
        self.repeated.get()
    }
}

/// Whether a dashed line is cut into its dashes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub(super) enum Dashes {
    /// Into so many.
    Walked(u64),
    DrawnSolid,
}

/// The bytes of attributes and text that weigh as much as one more element.
const BYTES_PER_ELEMENT: usize = 64;

/// The weight of one element without those inside it: 1, and 1 more for every 64 bytes of its
/// attributes and texts (a path of a megabyte is not one element's work).
///
/// A document is at most [`ContentLimits::input_bytes`] long, so drawing everything in it once
/// is bounded without a budget; the weight counts what is drawn AGAIN.
pub(super) fn element_weight(node: &azul_core::xml::XmlNode) -> usize {
    let attributes: usize = node
        .attributes
        .inner
        .as_ref()
        .iter()
        .map(|a| a.key.as_str().len() + a.value.as_str().len())
        .sum();
    let texts: usize = node
        .children
        .as_ref()
        .iter()
        .map(|child| match child {
            azul_core::xml::XmlNodeChild::Text(t) => t.as_str().len(),
            azul_core::xml::XmlNodeChild::Element(_) => 0,
        })
        .sum();
    1 + (attributes + texts) / BYTES_PER_ELEMENT
}
