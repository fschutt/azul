//! Cached battery, power-saver, and thermal state for background-work throttling.
//!
//! A background monitor thread (spawned on first query) polls the platform every [`POLL`], so
//! [`BatteryState::query`] reads cached state without blocking. The first query of a process
//! waits up to [`FIRST_READING_WAIT`] for the monitor's first reading; it returns
//! [`BatteryState::UNKNOWN`] when none comes in that time, and on unsupported targets.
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
    sync::{Condvar, Mutex, MutexGuard, Once, PoisonError},
    time::{Duration, Instant},
};

pub(super) mod readings;

/// Environment variable naming the battery state file used in headless/E2E runs (see [`BatteryState::from_words`]).
pub use crate::desktop::extra::extra_settings::BATTERY_STATE_FILE_VAR;

/// How often the monitor reads the platform.
pub const POLL: Duration = Duration::from_secs(20);

/// How long after the monitor starts a query waits for its first reading. A reading takes a few
/// milliseconds; a device that does not answer in this time is reported as [`BatteryState::UNKNOWN`].
pub const FIRST_READING_WAIT: Duration = Duration::from_millis(300);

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
        #[cfg(target_os = "ios")]
        apple::read_on_main_thread(MONITOR.last_seen().is_some());
        MONITOR.latest()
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

/// What the monitor thread saw, and the queries that wait for its first reading.
///
/// A query is a function without a receiver and the iOS main queue hands its reading over without
/// a context, so the process has exactly one of these ([`MONITOR`]). The tests build their own.
struct Monitor {
    shared: Mutex<Shared>,
    /// Signalled when the first reading arrives.
    first_reading: Condvar,
    /// Starts the monitor thread once.
    started: Once,
}

/// What the monitor and its queries share.
#[derive(Clone, Copy)]
struct Shared {
    /// What the monitor saw last; `None` before its first reading.
    last: Option<BatteryState>,
    /// Until when a query without a reading waits for the first one; `None` where no monitor runs.
    wait_until: Option<Instant>,
}

/// The process's monitor.
static MONITOR: Monitor = Monitor::new();

impl Monitor {
    /// A monitor that has seen nothing and expects nothing.
    const fn new() -> Monitor {
        Monitor {
            shared: Mutex::new(Shared {
                last: None,
                wait_until: None,
            }),
            first_reading: Condvar::new(),
            started: Once::new(),
        }
    }

    /// The shared state; a thread that panicked while holding it leaves a state that is still whole.
    fn shared(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The monitor's new reading: what the next query answers. Wakes the queries that wait for the first.
    fn seen(&self, state: BatteryState) {
        self.shared().last = Some(state);
        self.first_reading.notify_all();
    }

    /// What the monitor saw last; `None` before its first reading.
    #[cfg(target_os = "ios")]
    fn last_seen(&self) -> Option<BatteryState> {
        self.shared().last
    }

    /// A monitor starts now: a query without a reading waits `wait` for the first one.
    fn expect_first_reading_within(&self, wait: Duration) {
        self.shared().wait_until = Instant::now().checked_add(wait);
    }

    /// No monitor runs: no query waits for a reading.
    fn expect_no_reading(&self) {
        self.shared().wait_until = None;
        self.first_reading.notify_all();
    }

    /// The battery as last seen. While the monitor's first reading is still expected, it waits for it, no longer
    /// than until the deadline [`Self::expect_first_reading_within`] set. [`BatteryState::UNKNOWN`] without a reading.
    fn latest(&self) -> BatteryState {
        let shared = self.shared();
        let Some(deadline) = shared.wait_until.filter(|_| shared.last.is_none()) else {
            return shared.last.unwrap_or(BatteryState::UNKNOWN);
        };
        let remaining = deadline.saturating_duration_since(Instant::now());
        let (shared, _) = self
            .first_reading
            .wait_timeout_while(shared, remaining, |shared| shared.last.is_none())
            .unwrap_or_else(PoisonError::into_inner);
        shared.last.unwrap_or(BatteryState::UNKNOWN)
    }
}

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
    MONITOR.seen(state);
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
    if !HAS_PLATFORM_READING {
        return;
    }
    MONITOR.started.call_once(|| {
        MONITOR.expect_first_reading_within(FIRST_READING_WAIT);
        let spawned = std::thread::Builder::new()
            .name(String::from("azul-battery-monitor"))
            .spawn(|| loop {
                platform::refresh();
                std::thread::sleep(POLL);
            });
        if let Err(e) = spawned {
            MONITOR.expect_no_reading();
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
#[path = "mod_test.rs"]
mod tests;
