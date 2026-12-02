//! The window's tab content (a ribbon's band, the panels of the tab bars that opted into the chevron) folds away by ITSELF in a
//! window of COMPACT HEIGHT, and unfolds again when the window is tall.
//!
//! A phone held sideways is wide and short (865 x 411 dp): the chrome of a desktop form (the tab row, the band of the ribbon, a
//! location bar) is built for the width and takes two thirds of the height. Material's window size class for it is "compact
//! height", under [`COMPACT_HEIGHT_MAX`] dp: there the band STARTS FOLDED, and the chevron at the left of the tab row unfolds it.
//!
//! The state is the window's one flag, `WindowFlags::tab_content_hidden`, which the chevron flips and the e2e ops read; the engine
//! writes it only where nobody has: [`TabFold`] remembers who decided it last. A value the app started with (a writing app that
//! starts folded on a phone) and a value a person chose with the chevron are never touched again for the session, whatever the
//! window does; a value the engine wrote itself is taken back when the window gets tall again (a phone turned upright shows the
//! band as it had before).
//!
//! The rule is a pure function of the window's height and of whether it is a touch window, so the table of cases is tested without
//! a window; the shells ask it before every layout ([`TabFold::settle`]), and a build asks the same question through the
//! recorded size queries (`widgets::tabs::compact_height_build`), so a rotation across the height builds the DOM again.

use azul_core::{display_features::DisplayPreset, window::WindowFlags};

/// The height, in logical px (dp), under which a window is of compact height: Material's window size class for a phone held
/// sideways (a phone upright is 640 to 930 dp high, a tablet or a desktop window more).
pub const COMPACT_HEIGHT_MAX: f32 = 480.0;

/// Whether a window of this `preset` is a touch window: on a touch platform (Android, iOS) every window is, anywhere else only a
/// window that simulates a phone (`WindowFlags::display_preset`). The same rule `widgets::tabs::phone_build` asks for the width.
#[must_use]
pub const fn is_touch_window(preset: DisplayPreset) -> bool {
    cfg!(any(target_os = "android", target_os = "ios")) || !matches!(preset, DisplayPreset::Off)
}

/// Whether a window `height` dp high is of compact height: a touch window (`touch`) under [`COMPACT_HEIGHT_MAX`]. A desktop
/// window of any size is not (a person who makes a desktop window short has the desktop's chrome and chose the size).
#[must_use]
pub const fn is_compact_height(height: f32, touch: bool) -> bool {
    touch && height < COMPACT_HEIGHT_MAX
}

/// Who decided the value of the flag, as far as the engine can tell.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Default)]
enum Decided {
    /// Nobody: the flag is as the window was made (not folded), and the engine may fold it.
    #[default]
    Nobody,
    /// The engine folded the content because the window is of compact height, and unfolds it when the window is tall again.
    Engine,
    /// The app (the flag was set when the window was made) or a person (the chevron, an op, the app's callback): theirs for the
    /// session.
    Them,
}

/// What the engine knows of the flag `WindowFlags::tab_content_hidden` of one window: who decided it, and what it said when
/// the engine last looked, so that a change made by anybody else is seen as theirs.
// Not `Copy`: the memory is the window's state, and a copy of it would settle on its own and forget what the flag did.
#[allow(missing_copy_implementations)]
#[derive(Debug, Clone, Default)]
pub struct TabFold {
    decided: Decided,
    /// The flag when the engine last looked: `None` before the first look.
    seen: Option<bool>,
}

impl TabFold {
    /// A window nobody has decided anything for yet.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            decided: Decided::Nobody,
            seen: None,
        }
    }

    /// Settle the flag of a window `height` dp high before a layout: fold the content where the window has just become (or starts
    /// as) compact and nobody decided, unfold what the engine folded where the window is tall again. Returns whether the flag
    /// changed (a rebuild is owed: a resize across the height asks the layout for it).
    ///
    /// The first look is the window as it was made: a flag that is already set was the app's decision (a writing app that starts
    /// folded on a phone) and is left alone for good; a flag that moved since the last look was somebody's (the chevron, an op, a
    /// callback of the app) and is theirs for the session, wherever the window goes.
    pub const fn settle(&mut self, flags: &mut WindowFlags, height: f32) -> bool {
        let flag = flags.tab_content_hidden;
        let moved_by_them = match self.seen {
            None => flag,
            Some(seen) => seen != flag,
        };
        if moved_by_them {
            self.decided = Decided::Them;
        }
        let compact = is_compact_height(height, is_touch_window(flags.display_preset));
        let mut changed = false;
        match (self.decided, compact, flag) {
            (Decided::Nobody, true, false) => {
                flags.tab_content_hidden = true;
                self.decided = Decided::Engine;
                changed = true;
            }
            (Decided::Engine, false, true) => {
                flags.tab_content_hidden = false;
                self.decided = Decided::Nobody;
                changed = true;
            }
            _ => {}
        }
        self.seen = Some(flags.tab_content_hidden);
        changed
    }
}

#[cfg(test)]
#[path = "tab_fold_test.rs"]
mod tab_fold_test;
