//! Cached battery, power-saver, and thermal state for background-work throttling.
//!
//! A background monitor thread (spawned on first query) polls the platform every [`POLL`], so
//! [`BatteryState::query`] reads cached state without blocking. Returns [`BatteryState::UNKNOWN`]
//! before the first reading completes or on unsupported targets.
//!
//! - macOS / iOS: IOKit (`IOPSCopyPowerSourcesInfo`) / `UIDevice` plus `NSProcessInfo` thermal
//!   and Low Power Mode state.
//! - Windows: `GetSystemPowerStatus` (thermal state is `Unknown`).
//! - Linux: `/sys/class/power_supply`, `platform_profile` (`low-power`), and `/sys/class/thermal`.
//! - Android: `BatteryManager` and `PowerManager` via JNI.
//! - Headless / E2E (`test-hooks`): returns [`BatteryState::HEADLESS`] or parses the file in
//!   [`BATTERY_STATE_FILE_VAR`] via [`BatteryState::from_words`].

use std::{
    path::Path,
    sync::{Mutex, OnceLock, PoisonError},
    time::Duration,
};

pub(super) mod readings;

/// Environment variable naming the battery state file used in headless/E2E runs (see [`BatteryState::from_words`]).
pub use crate::desktop::extra::extra_settings::BATTERY_STATE_FILE_VAR;

/// How often the monitor reads the platform.
pub const POLL: Duration = Duration::from_secs(20);

/// How hot the device runs, as the system judges it (its own thresholds, not degrees).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThermalState {
    /// Normal thermal state with no throttling required.
    Nominal,
    /// Slightly warm: the system may start its fans or slow down a little.
    Fair,
    /// Hot: the system slows the device down; background work should wait.
    Serious,
    /// Very hot: the device must cool down; only what the user waits for should run.
    Critical,
    /// The platform does not say.
    Unknown,
}

/// The device's battery and temperature (see the module documentation).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BatteryState {
    /// Whether the device has a system battery (a laptop, a phone); `false` for a desktop and
    /// where the platform does not say.
    pub present: bool,
    /// Whether the battery is on its charger: charging, or full and kept full there.
    pub charging: bool,
    /// How full the battery is, 0 to 100; `BatteryState::LEVEL_UNKNOWN` (255) without a
    /// battery or where the platform does not say.
    pub level_percent: u8,
    /// Whether the user asked the system to save power: Low Power Mode (macOS, iOS), Battery
    /// Saver (Windows), power save (Android), the power-saver profile (Linux).
    pub low_power_mode: bool,
    /// How hot the device runs.
    pub thermal: ThermalState,
}

impl BatteryState {
    /// The level of a battery whose level is unknown, and of no battery.
    pub const LEVEL_UNKNOWN: u8 = 255;

    /// What a headless or E2E run reports without a switch file: no battery, a cool device.
    pub const HEADLESS: BatteryState = BatteryState {
        present: false,
        charging: false,
        level_percent: BatteryState::LEVEL_UNKNOWN,
        low_power_mode: false,
        thermal: ThermalState::Nominal,
    };

    /// What a platform without a reading reports: no battery known, the temperature unknown.
    pub const UNKNOWN: BatteryState = BatteryState {
        present: false,
        charging: false,
        level_percent: BatteryState::LEVEL_UNKNOWN,
        low_power_mode: false,
        thermal: ThermalState::Unknown,
    };

    /// The battery now (see the module documentation).
    ///
    /// # Returns
    ///
    /// A new `BatteryState` instance initialized via `query` (for example `BatteryState::query(...)`).
    #[must_use]
    pub fn query() -> BatteryState {
        if super::headless_run() {
            return headless_reading();
        }
        start_monitor();
        last_seen().unwrap_or(BatteryState::UNKNOWN)
    }

    /// `BatteryState::HEADLESS`.
    ///
    /// # Returns
    ///
    /// A new `BatteryState` instance initialized via `headless` (for example `BatteryState::headless(...)`).
    #[must_use]
    pub fn headless() -> BatteryState {
        BatteryState::HEADLESS
    }

    /// Returns `true` if the device is running on battery (not charging) with a known charge below `below_percent`.
    ///
    /// # Arguments
    ///
    /// * `below_percent` - Below percent value as `u8` (for example `0` or `1`).
    ///
    /// # Returns
    ///
    /// `true` if `runs_low` succeeded or matched, or `false` otherwise.
    #[must_use]
    pub fn runs_low(&self, below_percent: u8) -> bool {
        self.present
            && !self.charging
            && self.level_percent != BatteryState::LEVEL_UNKNOWN
            && self.level_percent < below_percent
    }

    /// Parses a headless battery state from whitespace- or comma-separated tokens.
    ///
    /// Recognized tokens (case-insensitive): `0`..`100` (with optional `%`), `charging`,
    /// `discharging`, `battery`, `no-battery`, `low-power`, and thermal states (`nominal`,
    /// `fair`, `serious`, `critical`). Unspecified fields default to [`BatteryState::HEADLESS`].
    #[must_use]
    pub fn from_words(text: &str) -> BatteryState {
        let mut state = BatteryState::HEADLESS;
        let mut no_battery = false;
        let words = text
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|word| !word.is_empty());
        for word in words {
            match word.to_ascii_lowercase().as_str() {
                "battery" => state.present = true,
                "no-battery" => no_battery = true,
                "charging" => {
                    state.present = true;
                    state.charging = true;
                }
                "discharging" => {
                    state.present = true;
                    state.charging = false;
                }
                "low-power" => state.low_power_mode = true,
                "nominal" => state.thermal = ThermalState::Nominal,
                "fair" => state.thermal = ThermalState::Fair,
                "serious" => state.thermal = ThermalState::Serious,
                "critical" => state.thermal = ThermalState::Critical,
                other => {
                    if let Ok(level) = other.trim_end_matches('%').parse::<u8>() {
                        state.present = true;
                        if level <= 100 {
                            state.level_percent = level;
                        }
                    }
                }
            }
        }
        if no_battery {
            state.present = false;
            state.charging = false;
            state.level_percent = BatteryState::LEVEL_UNKNOWN;
        }
        state
    }
}

/// A headless run's battery: the switch file's words, else [`BatteryState::HEADLESS`].
pub(super) fn headless_reading() -> BatteryState {
    let hooks = azul_core::run_mode::test_hooks();
    reading_of_file(hooks.battery_state_file.as_deref().map(Path::new))
}

/// The battery the file at `path` says ([`BatteryState::from_words`]); without a file, or one
/// that cannot be read, [`BatteryState::HEADLESS`].
pub(super) fn reading_of_file(path: Option<&Path>) -> BatteryState {
    super::switch_file_words(path).map_or(BatteryState::HEADLESS, |text| {
        BatteryState::from_words(&text)
    })
}

/// What the monitor saw last; `None` before its first reading.
static LAST_SEEN: Mutex<Option<BatteryState>> = Mutex::new(None);

/// The monitor's new reading: what the next query answers.
#[cfg_attr(
    not(any(
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "linux",
        target_os = "windows"
    )),
    allow(dead_code)
)]
fn seen(state: BatteryState) {
    *LAST_SEEN.lock().unwrap_or_else(PoisonError::into_inner) = Some(state);
}

/// What the monitor saw last; `None` before its first reading.
fn last_seen() -> Option<BatteryState> {
    *LAST_SEEN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether this target supports platform battery readings (unsupported targets return `Unknown` without a monitor thread).
const HAS_PLATFORM_READING: bool = cfg!(any(
    target_os = "android",
    target_os = "macos",
    target_os = "ios",
    target_os = "linux",
    target_os = "windows"
));

/// Starts the monitor thread once: a platform reading now, then every [`POLL`].
fn start_monitor() {
    static STARTED: OnceLock<()> = OnceLock::new();
    if !HAS_PLATFORM_READING {
        return;
    }
    STARTED.get_or_init(|| {
        let spawned = std::thread::Builder::new()
            .name(String::from("azul-battery-monitor"))
            .spawn(|| loop {
                platform::refresh();
                std::thread::sleep(POLL);
            });
        if let Err(e) = spawned {
            crate::plog_warn!("[battery] no monitor thread ({e}): no battery readings");
        }
    });
}

#[cfg(target_os = "android")]
mod android;
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod apple;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "android")]
use self::android as platform;
#[cfg(any(target_os = "macos", target_os = "ios"))]
use self::apple as platform;
#[cfg(target_os = "linux")]
use self::linux as platform;
#[cfg(target_os = "windows")]
use self::windows as platform;

#[cfg(not(any(
    target_os = "android",
    target_os = "macos",
    target_os = "ios",
    target_os = "linux",
    target_os = "windows"
)))]
mod platform {
    /// No reading on this target.
    pub(super) fn refresh() {}
}

#[cfg(test)]
mod tests {
    use super::{reading_of_file, BatteryState, ThermalState};

    const LAPTOP: BatteryState = BatteryState {
        present: true,
        charging: false,
        level_percent: 23,
        low_power_mode: false,
        thermal: ThermalState::Nominal,
    };

    #[test]
    fn a_battery_runs_low_only_off_its_charger_under_the_level() {
        assert!(LAPTOP.runs_low(30));
        assert!(!LAPTOP.runs_low(23), "23 is not under 23");
        assert!(
            !BatteryState {
                charging: true,
                ..LAPTOP
            }
            .runs_low(30),
            "on its charger"
        );
        assert!(
            !BatteryState {
                level_percent: BatteryState::LEVEL_UNKNOWN,
                ..LAPTOP
            }
            .runs_low(100),
            "a level it does not know"
        );
        assert!(!BatteryState::HEADLESS.runs_low(100), "no battery");
        assert!(!BatteryState::UNKNOWN.runs_low(100));
    }

    #[test]
    fn a_headless_runs_battery_is_written_in_words() {
        assert_eq!(BatteryState::from_words(""), BatteryState::HEADLESS);
        assert_eq!(BatteryState::from_words("battery 23 discharging"), LAPTOP);
        assert_eq!(
            BatteryState::from_words("Battery, 23%,\nDISCHARGING low-power\n"),
            BatteryState {
                low_power_mode: true,
                ..LAPTOP
            }
        );
        assert_eq!(
            BatteryState::from_words("charging 80 serious"),
            BatteryState {
                charging: true,
                level_percent: 80,
                thermal: ThermalState::Serious,
                ..LAPTOP
            }
        );
        assert_eq!(
            BatteryState::from_words("battery"),
            BatteryState {
                level_percent: BatteryState::LEVEL_UNKNOWN,
                ..LAPTOP
            },
            "a battery of an unknown level"
        );
        assert_eq!(
            BatteryState::from_words("critical"),
            BatteryState {
                thermal: ThermalState::Critical,
                ..BatteryState::HEADLESS
            },
            "a hot desktop"
        );
        assert_eq!(
            BatteryState::from_words("23 no-battery"),
            BatteryState::HEADLESS,
            "no battery has no level"
        );
        assert_eq!(
            BatteryState::from_words("battery 140 fair"),
            BatteryState {
                level_percent: BatteryState::LEVEL_UNKNOWN,
                thermal: ThermalState::Fair,
                ..LAPTOP
            },
            "a level over 100 is left out"
        );
        assert_eq!(
            BatteryState::from_words("solar"),
            BatteryState::HEADLESS,
            "a word it does not know is left out"
        );
    }

    #[test]
    fn a_test_switches_a_headless_runs_battery_through_its_file() {
        let path =
            std::env::temp_dir().join(format!("azul-battery-test-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&path);
        assert_eq!(reading_of_file(None), BatteryState::HEADLESS);
        assert_eq!(
            reading_of_file(Some(&path)),
            BatteryState::HEADLESS,
            "no file yet"
        );
        std::fs::write(&path, "battery 23 discharging\n").unwrap();
        assert_eq!(reading_of_file(Some(&path)), LAPTOP);
        std::fs::write(&path, "charging 90").unwrap();
        let charging = reading_of_file(Some(&path));
        assert!(
            charging.charging && charging.level_percent == 90,
            "read again at every query: {charging:?}"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_reading_keeps_its_ffi_layout() {
        assert_eq!(core::mem::size_of::<ThermalState>(), 4);
        assert_eq!(core::mem::size_of::<BatteryState>(), 8);
        assert_eq!(core::mem::align_of::<BatteryState>(), 4);
        assert_eq!(core::mem::offset_of!(BatteryState, level_percent), 2);
        assert_eq!(core::mem::offset_of!(BatteryState, thermal), 4);
    }
}
