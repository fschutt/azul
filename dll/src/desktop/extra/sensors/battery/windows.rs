//! Windows battery polling via `GetSystemPowerStatus` (`kernel32`).
//!
//! - Present: `BatteryFlag` is neither `128` (no battery) nor `255` (unknown).
//! - Charging / level: `ACLineStatus` or charging flag; `BatteryLifePercent` (`255` = unknown).
//! - Low Power Mode: `SystemStatusFlag == 1` (Battery Saver on Windows 10+).
//! - Thermal state: always unknown (no unprivileged non-COM query exists on Windows).

use super::{readings, seen};
use crate::desktop::extra::sensors::power::platform::system_power_status;

/// Polls the current battery status and records it if the system call succeeds.
pub(super) fn refresh() {
    if let Some(status) = system_power_status() {
        seen(readings::of_windows_status(
            status.ac_line_status,
            status.battery_flag,
            status.battery_life_percent,
            status.system_status_flag,
        ));
    }
}
