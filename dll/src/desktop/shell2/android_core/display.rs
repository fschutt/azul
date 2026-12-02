//! Parses Android display features (cutouts, rounded corners, system bars, fingerprint sensor)
//! from the physical-px `int[]` produced by `NativeTextBridge.featuresArray`.
//!
//! Pure std so the contract with Java is testable on all hosts (`android_display_features_contract`).
//! The shell converts values to logical px via [`Px::to_logical`].
//!
//! Layout (version 1):
//! ```text
//! [0]            1     format version
//! [1]            n     cutout count
//! [2 .. 2+4n]          cutout rects: left, top, right, bottom
//! +4                   corner radii: top-left, top-right, bottom-right, bottom-left (API 31)
//! +6                   status bar: present (0/1), left, top, right, bottom, visible (0/1)
//! +6                   navigation bar: present (0/1), left, top, right, bottom, visible (0/1)
//! +1                   fingerprint sensor: -1 = none, 0 = present (kind/position hidden in Android API)
//! ```

/// A rectangle in physical px, `left < right`, `top < bottom`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Px {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Px {
    #[must_use]
    pub const fn width(self) -> i32 {
        self.right - self.left
    }

    #[must_use]
    pub const fn height(self) -> i32 {
        self.bottom - self.top
    }

    /// The rect as `(x, y, width, height)` in logical px for a window whose device pixels per logical px is `scale`.
    #[must_use]
    pub fn to_logical(self, scale: f32) -> (f32, f32, f32, f32) {
        let s = if scale > 0.0 { scale } else { 1.0 };
        (self.left as f32 / s, self.top as f32 / s, self.width() as f32 / s, self.height() as f32 / s)
    }
}

/// Cutout shape heuristic: near-square bounding rects map to `Circle`, others to `RoundedRect`.
/// (Android only exposes bounding rects below API 31, not cutout paths.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeGuess {
    Circle,
    RoundedRect,
}

/// The shape of a cutout of `rect`.
#[must_use]
pub fn guess_shape(rect: Px) -> ShapeGuess {
    let (w, h) = (rect.width().max(1), rect.height().max(1));
    // within a fifth of square
    if w * 5 >= h * 4 && h * 5 >= w * 4 {
        ShapeGuess::Circle
    } else {
        ShapeGuess::RoundedRect
    }
}

/// One system bar: where it is when shown, and whether it is on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bar {
    pub rect: Px,
    pub visible: bool,
}

/// The display features of one dispatch, in physical px.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayFeaturesPx {
    pub cutouts: Vec<Px>,
    /// Top left, top right, bottom right, bottom left.
    pub corners: [i32; 4],
    pub status: Option<Bar>,
    pub navigation: Option<Bar>,
    /// Whether the device has a fingerprint sensor (the kind and the place are not public API).
    pub fingerprint: bool,
}

/// The only version of the array there is.
pub const VERSION: i32 = 1;

fn rect(flat: &[i32], at: usize) -> Option<Px> {
    let r = flat.get(at..at + 4)?;
    Some(Px {
        left: r[0],
        top: r[1],
        right: r[2],
        bottom: r[3],
    })
}

fn bar(flat: &[i32], at: usize) -> Option<Option<Bar>> {
    let b = flat.get(at..at + 6)?;
    if b[0] == 0 {
        return Some(None);
    }
    let rect = Px {
        left: b[1],
        top: b[2],
        right: b[3],
        bottom: b[4],
    };
    Some(Some(Bar { rect, visible: b[5] != 0 }))
}

/// Returns whether requested system bar visibility or cutout mode can still change the snapshot's insets.
///
/// Android applies bar changes across initial dispatches (6-9 ms after window start), so a requested
/// hidden bar that is still visible (or absent from `shown`) indicates insets are still settling.
/// When `shown` is `None`, any hidden-bar or cutout request is treated as pending.
#[must_use]
pub fn bars_request_moves_insets(shown: Option<&DisplayFeaturesPx>, status_hidden: bool, navigation_hidden: bool, draw_into_cutout: bool) -> bool {
    let still_shown = |hidden_wanted: bool, bar: Option<Bar>| hidden_wanted && bar.is_none_or(|b| b.visible);
    shown.map_or(status_hidden || navigation_hidden || draw_into_cutout, |features| {
        still_shown(status_hidden, features.status) || still_shown(navigation_hidden, features.navigation)
    })
}

/// Splits `NativeTextBridge.insetsSnapshot` into `[top, bottom, left, right, ime]` physical-px
/// insets and the trailing display-features array for [`decode`]. Returns `None` if fewer than 5 ints.
#[must_use]
pub fn split_snapshot(snapshot: &[i32]) -> Option<([i32; 5], &[i32])> {
    let head = snapshot.get(..5)?;
    Some(([head[0], head[1], head[2], head[3], head[4]], &snapshot[5..]))
}

/// Decodes `NativeTextBridge.featuresArray` into [`DisplayFeaturesPx`].
/// Returns `None` on unknown version or truncated input; empty cutout rects are skipped.
#[must_use]
pub fn decode(flat: &[i32]) -> Option<DisplayFeaturesPx> {
    if *flat.first()? != VERSION {
        return None;
    }
    let n = usize::try_from(*flat.get(1)?).ok()?;
    // a count the array cannot hold is a cut array (and keeps `4 * n` from overflowing)
    if n > flat.len() {
        return None;
    }
    let mut at = 2;
    let mut cutouts = Vec::with_capacity(n);
    for _ in 0..n {
        let r = rect(flat, at)?;
        if r.width() > 0 && r.height() > 0 {
            cutouts.push(r);
        }
        at += 4;
    }
    let c = flat.get(at..at + 4)?;
    let corners = [c[0].max(0), c[1].max(0), c[2].max(0), c[3].max(0)];
    at += 4;
    let status = bar(flat, at)?;
    at += 6;
    let navigation = bar(flat, at)?;
    at += 6;
    let fingerprint = *flat.get(at)? >= 0;
    Some(DisplayFeaturesPx {
        cutouts,
        corners,
        status,
        navigation,
        fingerprint,
    })
}

#[cfg(test)]
#[path = "display_test.rs"]
mod tests;
