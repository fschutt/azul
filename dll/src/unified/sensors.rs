//! Unified device-state readings (`PowerState`, `BatteryState`, `ThermalState`,
//! `NetworkState`, `NetworkKind`), re-exported from `desktop::extra::sensors`.
//! No identifying metadata (network names, addresses, carriers, or serials) is read.

#[cfg(az_desktop)]
pub use crate::desktop::extra::sensors::{
    battery::{BatteryState, ThermalState, BATTERY_STATE_FILE_VAR},
    network::{NetworkKind, NetworkState, NETWORK_STATE_FILE_VAR},
    power::PowerState,
};

/// wasm stub of the desktop `ThermalState` with identical `#[repr(C)]` layout.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThermalState {
    Nominal,
    Fair,
    Serious,
    Critical,
    Unknown,
}

/// wasm stub of the desktop `BatteryState` with identical `#[repr(C)]` layout.
/// Always returns [`BatteryState::UNKNOWN`] because web APIs do not provide synchronous
/// battery/thermal readings across browsers.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BatteryState {
    pub present: bool,
    pub charging: bool,
    pub level_percent: u8,
    pub low_power_mode: bool,
    pub thermal: ThermalState,
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl BatteryState {
    pub const LEVEL_UNKNOWN: u8 = 255;
    pub const HEADLESS: BatteryState = BatteryState {
        present: false,
        charging: false,
        level_percent: BatteryState::LEVEL_UNKNOWN,
        low_power_mode: false,
        thermal: ThermalState::Nominal,
    };
    pub const UNKNOWN: BatteryState = BatteryState {
        present: false,
        charging: false,
        level_percent: BatteryState::LEVEL_UNKNOWN,
        low_power_mode: false,
        thermal: ThermalState::Unknown,
    };

    #[must_use]
    pub fn query() -> BatteryState {
        BatteryState::UNKNOWN
    }

    #[must_use]
    pub fn headless() -> BatteryState {
        BatteryState::HEADLESS
    }

    #[must_use]
    pub fn runs_low(&self, below_percent: u8) -> bool {
        self.present
            && !self.charging
            && self.level_percent != BatteryState::LEVEL_UNKNOWN
            && self.level_percent < below_percent
    }
}

/// wasm stub of the desktop `PowerState` with identical `#[repr(C)]` layout.
/// Always returns [`PowerState::UNKNOWN`] because browsers lack synchronous power/idle APIs.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PowerState {
    pub on_mains: bool,
    pub idle_secs: u64,
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl PowerState {
    pub const HEADLESS: PowerState = PowerState {
        on_mains: true,
        idle_secs: 0,
    };
    pub const UNKNOWN: PowerState = PowerState {
        on_mains: false,
        idle_secs: 0,
    };

    #[must_use]
    pub fn query() -> PowerState {
        PowerState::UNKNOWN
    }

    #[must_use]
    pub fn headless() -> PowerState {
        PowerState::HEADLESS
    }

    #[must_use]
    pub fn is_idle_on_mains(&self, min_idle_secs: u64) -> bool {
        self.on_mains && self.idle_secs >= min_idle_secs
    }
}

/// wasm stub of the desktop `NetworkKind` with identical `#[repr(C)]` layout.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NetworkKind {
    Unknown,
    Wired,
    WiFi,
    Cellular,
    Other,
}

/// wasm stub of the desktop `NetworkState` with identical `#[repr(C)]` layout.
/// Always returns [`NetworkState::UNKNOWN`] because `navigator.connection` is unavailable
/// in several browsers and not wired here.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NetworkState {
    pub kind: NetworkKind,
    pub connected: bool,
    pub metered: bool,
    pub constrained: bool,
    pub hotspot: bool,
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl NetworkState {
    pub const HEADLESS: NetworkState = NetworkState {
        kind: NetworkKind::Wired,
        connected: true,
        metered: false,
        constrained: false,
        hotspot: false,
    };
    pub const UNKNOWN: NetworkState = NetworkState {
        kind: NetworkKind::Unknown,
        connected: true,
        metered: false,
        constrained: false,
        hotspot: false,
    };
    pub const OFFLINE: NetworkState = NetworkState {
        kind: NetworkKind::Unknown,
        connected: false,
        metered: false,
        constrained: false,
        hotspot: false,
    };

    #[must_use]
    pub fn query() -> NetworkState {
        NetworkState::UNKNOWN
    }

    #[must_use]
    pub fn headless() -> NetworkState {
        NetworkState::HEADLESS
    }

    /// Only Android names its networks by a handle: 0 everywhere else.
    #[must_use]
    pub fn android_handle() -> u64 {
        0
    }

    #[must_use]
    pub fn allows_background_transfer(&self) -> bool {
        self.connected && !self.metered && !self.constrained
    }
}
