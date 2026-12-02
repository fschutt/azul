//! Determines Android system bar icon appearance (light vs. dark) from rendered edge luma.
//!
//! Because `NativeActivity` draws underneath status and navigation bars, light pages require
//! `WindowInsetsController.APPEARANCE_LIGHT_*` (API 30) or `View.SYSTEM_UI_FLAG_LIGHT_*`
//! (API 23/26) so icons remain visible. Samples top/bottom frame rows with hysteresis so
//! mid-gray backgrounds do not flicker between frames.

/// Rec. 601 integer luma of an opaque color, 0 (black) to 255 (white).
#[must_use]
pub const fn luma(r: u8, g: u8, b: u8) -> u8 {
    ((299 * r as u32 + 587 * g as u32 + 114 * b as u32) / 1000) as u8
}

/// Samples average luma over `rows` of an RGBA8 frame (`STEP`-th pixel of every other row);
/// returns `None` if the band contains no pixels.
#[must_use]
pub fn band_luma(pixels: &[u8], stride: usize, width: usize, rows: (usize, usize)) -> Option<u8> {
    const STEP: usize = 8;
    let (top, bottom) = rows;
    let mut sum = 0u64;
    let mut count = 0u64;
    let mut y = top;
    while y < bottom {
        let row = y.checked_mul(stride)?;
        let mut x = 0;
        while x < width {
            let at = row + x * 4;
            if let Some(px) = pixels.get(at..at + 3) {
                sum += u64::from(luma(px[0], px[1], px[2]));
                count += 1;
            }
            x += STEP;
        }
        y += 2;
    }
    (count > 0).then(|| (sum / count) as u8)
}

/// Above this luma a bar uses dark icons (light background); below [`DARK_BELOW`] it uses light icons.
pub const LIGHT_ABOVE: u8 = 150;
/// See [`LIGHT_ABOVE`].
pub const DARK_BELOW: u8 = 105;

/// Returns whether a bar sits over a light background using hysteresis (`LIGHT_ABOVE` /
/// `DARK_BELOW`), preserving `previous` in the deadband and splitting at 128 if unset.
#[must_use]
pub const fn light_background(previous: Option<bool>, luma: u8) -> bool {
    if luma > LIGHT_ABOVE {
        true
    } else if luma < DARK_BELOW {
        false
    } else {
        match previous {
            Some(light) => light,
            None => luma >= 128,
        }
    }
}

/// What the shell last told the activity about each bar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BarsState {
    status_light: Option<bool>,
    navigation_light: Option<bool>,
}

impl BarsState {
    /// Initial state with no bar appearance sent yet.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            status_light: None,
            navigation_light: None,
        }
    }

    /// Updates status and navigation bar states from sampled lumas (`None` preserves the prior
    /// state); returns `Some((status_light, nav_light))` only when either bar changes.
    pub fn update(&mut self, status_luma: Option<u8>, navigation_luma: Option<u8>) -> Option<(bool, bool)> {
        let status = status_luma.map_or(self.status_light, |l| Some(light_background(self.status_light, l)));
        let navigation =
            navigation_luma.map_or(self.navigation_light, |l| Some(light_background(self.navigation_light, l)));
        if status == self.status_light && navigation == self.navigation_light {
            return None;
        }
        self.status_light = status;
        self.navigation_light = navigation;
        // a bar never sampled is told as it is today: light icons on dark, the system's default
        Some((status.unwrap_or(false), navigation.unwrap_or(false)))
    }

    /// The activity was recreated or the window lost its flags: tell it again at the next frame.
    pub fn forget(&mut self) {
        *self = Self::new();
    }
}

#[cfg(test)]
#[path = "bars_test.rs"]
mod tests;
