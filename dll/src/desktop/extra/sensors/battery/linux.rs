//! Linux battery/thermal backend reading sysfs directly on the monitor thread (no daemon IPC).
//!
//! - **Batteries**: `/sys/class/power_supply` (`capacity`, `status`; `scope = Device` peripherals excluded).
//! - **Low Power Mode**: `/sys/firmware/acpi/platform_profile == "low-power"` (`false` if ACPI profile is absent).
//! - **Thermal**: hottest trip-point comparison across `/sys/class/thermal`.

use std::path::Path;

use super::{readings, seen, BatteryState};

const POWER_SUPPLY: &str = "/sys/class/power_supply";
const PLATFORM_PROFILE: &str = "/sys/firmware/acpi/platform_profile";
const THERMAL: &str = "/sys/class/thermal";

/// A reading now, kept for the next query.
pub(super) fn refresh() {
    let (present, charging, level_percent) = readings::of_power_supplies(Path::new(POWER_SUPPLY));
    let profile = readings::read_trimmed(Path::new(PLATFORM_PROFILE));
    seen(BatteryState {
        present,
        charging,
        level_percent,
        low_power_mode: readings::low_power_of_platform_profile(&profile),
        thermal: readings::thermal_of_zones(Path::new(THERMAL)),
    });
}
