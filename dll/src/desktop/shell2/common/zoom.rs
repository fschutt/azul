//! A window that fills the usable part of its screen and goes back to the frame it had, as arithmetic
//! on frames: for the systems where the engine sets the frame itself (macOS). On Windows, X11 and
//! Wayland the system does this.
//!
//! A frame is the whole window with its title bar, if it has one. The engine keeps the frame to go
//! back to in one place ([`Zoom`]), whoever asks: a program, a double click on a title row the app
//! draws, or the green button.

/// How far two edges may be apart and still count as the same (a screen of a broken scale).
const NEAR: f64 = 5.0;

/// A window, or the usable part of a screen: its origin and its size, in the system's own units and
/// direction (AppKit counts from the bottom left).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenFrame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl ScreenFrame {
    /// Whether this window covers `usable`, no more and no less.
    #[must_use]
    pub fn fills(&self, usable: &ScreenFrame) -> bool {
        (self.x - usable.x).abs() < NEAR
            && (self.y - usable.y).abs() < NEAR
            && (self.width - usable.width).abs() < NEAR
            && (self.height - usable.height).abs() < NEAR
    }

    /// Whether a part of this window lies on `usable`.
    fn touches(&self, usable: &ScreenFrame) -> bool {
        self.x < usable.x + usable.width
            && self.x + self.width > usable.x
            && self.y < usable.y + usable.height
            && self.y + self.height > usable.y
    }

    /// A window of this size in the middle of `usable`, made smaller where it is larger.
    #[must_use]
    pub fn centred_in(&self, usable: &ScreenFrame) -> ScreenFrame {
        let width = self.width.min(usable.width);
        let height = self.height.min(usable.height);
        ScreenFrame {
            x: usable.x + (usable.width - width) / 2.0,
            y: usable.y + (usable.height - height) / 2.0,
            width,
            height,
        }
    }

    /// This window made smaller where it is larger than `usable`, and then in its middle.
    fn cut_to(self, usable: &ScreenFrame) -> ScreenFrame {
        if self.width > usable.width || self.height > usable.height || !self.touches(usable) {
            self.centred_in(usable)
        } else {
            self
        }
    }
}

/// The frame a window goes back to when it stops filling its screen.
#[derive(Clone, Copy, Debug, Default)]
pub struct Zoom {
    back: Option<ScreenFrame>,
}

impl Zoom {
    /// A window that fills `usable` from its first frame on; `now` is the frame it was made with.
    #[must_use]
    pub fn filled_at_start(now: ScreenFrame, usable: ScreenFrame) -> Zoom {
        Zoom { back: Some(now.cut_to(&usable)) }
    }

    /// The frame that fills `usable`. The frame the window has now is kept, unless it fills it already.
    pub fn fill(&mut self, now: ScreenFrame, usable: ScreenFrame) -> ScreenFrame {
        if !now.fills(&usable) {
            self.back = Some(now);
        }
        usable
    }

    /// The frame from before the window filled `usable`. One whose screen is gone comes to this one;
    /// where none was kept (the user dragged the window to this size) it is three quarters of the screen.
    pub fn go_back(&mut self, usable: ScreenFrame) -> ScreenFrame {
        match self.back.take().filter(|back| !back.fills(&usable)) {
            Some(back) if back.touches(&usable) => back,
            Some(back) => back.centred_in(&usable),
            None => ScreenFrame {
                width: (usable.width * 0.75).round(),
                height: (usable.height * 0.75).round(),
                ..usable
            }
            .centred_in(&usable),
        }
    }

    /// What the green button does: fills the screen, or goes back.
    pub fn toggle(&mut self, now: ScreenFrame, usable: ScreenFrame) -> ScreenFrame {
        if now.fills(&usable) {
            self.go_back(usable)
        } else {
            self.fill(now, usable)
        }
    }
}

#[cfg(test)]
#[path = "zoom_test.rs"]
mod zoom_test;
