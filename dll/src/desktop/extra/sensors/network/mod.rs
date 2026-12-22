//! Cached network connectivity, metered, and data-saver state for background transfers.
//!
//! Queries are synchronous and lock-free after the first call starts a background platform
//! monitor; before the first reading or on unsupported targets, [`NetworkState::UNKNOWN`]
//! (connected, unmetered) is returned. No SSID, BSSID, carrier, or address is read.
//!
//! - macOS/iOS: `nw_path_monitor` (`is_expensive` -> metered, `is_constrained` -> constrained).
//! - Windows: WinRT `NetworkInformation` (`Fixed`/`Variable` cost -> metered; limits/roaming/Data Saver -> constrained).
//! - Linux: NetworkManager D-Bus (`Metered` yes/guess-yes -> metered); otherwise unknown.
//! - Android: `ConnectivityManager` polled via JNI every 10 s.
//! - Headless/E2E (`test-hooks`): [`NetworkState::HEADLESS`] or words from [`NETWORK_STATE_FILE_VAR`].

use std::{
    path::Path,
    sync::{Mutex, PoisonError},
};

/// Env var naming the switch file for headless/E2E network state (`TestHooks`).
pub use crate::desktop::extra::extra_settings::NETWORK_STATE_FILE_VAR;

/// What carries the connection.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NetworkKind {
    /// Connection type is unreported by the platform or no network is connected.
    Unknown,
    /// Ethernet.
    Wired,
    /// Wi-Fi.
    WiFi,
    /// A mobile network.
    Cellular,
    /// Other network transport such as a VPN, Bluetooth tethering, or loopback.
    Other,
}

/// The computer's network state (see the module documentation).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NetworkState {
    /// What carries the connection.
    pub kind: NetworkKind,
    /// Whether the computer can reach the internet now.
    pub connected: bool,
    /// The user or the system marks the connection as costly: a mobile network, a phone's
    /// hotspot, a connection the user set to metered.
    pub metered: bool,
    /// The user asked to save data on it: Low Data Mode, Data Saver, a plan near or over its
    /// data limit, roaming.
    pub constrained: bool,
    /// Estimated flag indicating a phone hotspot or tethered mobile data connection.
    ///
    /// - Derived solely from `kind` and OS metered/costly flags (never inspects SSID, carrier, or IP address), so unflagged hotspots appear unmetered and manually metered Wi-Fi networks report `true`.
    pub hotspot: bool,
}

impl NetworkState {
    /// What a headless or E2E run reports without a switch file: wired, connected, free.
    pub const HEADLESS: NetworkState = NetworkState {
        kind: NetworkKind::Wired,
        connected: true,
        metered: false,
        constrained: false,
        hotspot: false,
    };

    /// What a platform without a reading reports: connected and free, its kind unknown.
    pub const UNKNOWN: NetworkState = NetworkState {
        kind: NetworkKind::Unknown,
        connected: true,
        metered: false,
        constrained: false,
        hotspot: false,
    };

    /// No connection.
    pub const OFFLINE: NetworkState = NetworkState {
        kind: NetworkKind::Unknown,
        connected: false,
        metered: false,
        constrained: false,
        hotspot: false,
    };

    /// The network state now (see the module documentation).
    ///
    /// # Returns
    ///
    /// A new `NetworkState` instance initialized via `query` (for example `NetworkState::query(...)`).
    #[must_use]
    pub fn query() -> NetworkState {
        if super::headless_run() {
            return headless_reading();
        }
        platform::read().unwrap_or(NetworkState::UNKNOWN)
    }

    /// `NetworkState::HEADLESS`.
    ///
    /// # Returns
    ///
    /// A new `NetworkState` instance initialized via `headless` (for example `NetworkState::headless(...)`).
    #[must_use]
    pub fn headless() -> NetworkState {
        NetworkState::HEADLESS
    }

    /// The handle of the network an Android device is on now (`net_handle_t`), which a program names when it asks the
    /// system's DNS (`android_res_nquery`).
    ///
    /// # Returns
    ///
    /// The handle; 0 without a network, on every other system and in a headless run.
    #[must_use]
    pub fn android_handle() -> u64 {
        #[cfg(target_os = "android")]
        if !super::headless_run() {
            return platform::handle().unwrap_or(0);
        }
        0
    }

    /// Whether big transfers that can wait may run now: connected, neither metered nor
    /// constrained.
    ///
    /// # Returns
    ///
    /// `true` if `allows_background_transfer` succeeded or matched, or `false` otherwise.
    #[must_use]
    pub fn allows_background_transfer(&self) -> bool {
        self.connected && !self.metered && !self.constrained
    }

    /// Parses whitespace- or comma-separated network tokens for headless runs.
    ///
    /// Recognizes `offline`/`online`, `metered`, `constrained`, `hotspot` (implies metered Wi-Fi
    /// unless another kind is given), and kinds (`wired`, `wifi`, `cellular`, `other`, `unknown`).
    /// Unrecognized tokens are ignored; unspecified fields default to [`NetworkState::HEADLESS`]
    /// (with `offline` defaulting kind to `Unknown`).
    #[must_use]
    pub fn from_words(text: &str) -> NetworkState {
        let mut state = NetworkState::HEADLESS;
        let mut named_kind = false;
        let words = text
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|word| !word.is_empty());
        for word in words {
            let kind = match word.to_ascii_lowercase().as_str() {
                "offline" => {
                    state.connected = false;
                    None
                }
                "online" => {
                    state.connected = true;
                    None
                }
                "metered" => {
                    state.metered = true;
                    None
                }
                "constrained" => {
                    state.constrained = true;
                    None
                }
                "hotspot" => {
                    state.hotspot = true;
                    state.metered = true;
                    None
                }
                "wired" => Some(NetworkKind::Wired),
                "wifi" => Some(NetworkKind::WiFi),
                "cellular" => Some(NetworkKind::Cellular),
                "other" => Some(NetworkKind::Other),
                "unknown" => Some(NetworkKind::Unknown),
                _ => None,
            };
            if let Some(kind) = kind {
                state.kind = kind;
                named_kind = true;
            }
        }
        if state.hotspot && !named_kind {
            state.kind = NetworkKind::WiFi;
        } else if !state.connected && !named_kind {
            state.kind = NetworkKind::Unknown;
        }
        state
    }
}

/// Estimates [`NetworkState::hotspot`] as true only for Wi-Fi connections flagged costly by the OS.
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
fn hotspot_guess(kind: NetworkKind, system_says_costly: bool) -> bool {
    kind == NetworkKind::WiFi && system_says_costly
}

/// A headless run's network: the switch file's words, else [`NetworkState::HEADLESS`].
fn headless_reading() -> NetworkState {
    let hooks = azul_core::run_mode::test_hooks();
    reading_of_file(hooks.network_state_file.as_deref().map(Path::new))
}

/// The network the file at `path` says ([`NetworkState::from_words`]); without a file, or one
/// that cannot be read, [`NetworkState::HEADLESS`].
fn reading_of_file(path: Option<&Path>) -> NetworkState {
    super::switch_file_words(path).map_or(NetworkState::HEADLESS, |text| {
        NetworkState::from_words(&text)
    })
}

/// What the platform monitor saw last; `None` before its first reading.
static LAST_SEEN: Mutex<Option<NetworkState>> = Mutex::new(None);

/// A platform monitor's new reading: what the next query answers.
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
fn seen(state: NetworkState) {
    *LAST_SEEN.lock().unwrap_or_else(PoisonError::into_inner) = Some(state);
}

/// What the platform monitor saw last; `None` before its first reading.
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
fn last_seen() -> Option<NetworkState> {
    *LAST_SEEN.lock().unwrap_or_else(PoisonError::into_inner)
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
    use super::NetworkState;

    pub(super) fn read() -> Option<NetworkState> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{hotspot_guess, reading_of_file, NetworkKind, NetworkState};

    const WIFI: NetworkState = NetworkState {
        kind: NetworkKind::WiFi,
        connected: true,
        metered: false,
        constrained: false,
        hotspot: false,
    };

    #[test]
    fn a_hotspot_is_a_wifi_the_system_itself_marks_costly() {
        assert!(hotspot_guess(NetworkKind::WiFi, true));
        assert!(!hotspot_guess(NetworkKind::WiFi, false), "a free Wi-Fi");
        assert!(
            !hotspot_guess(NetworkKind::Cellular, true),
            "on the phone itself it is its data plan"
        );
        assert!(!hotspot_guess(NetworkKind::Wired, true), "a wired line set to metered");
        assert!(!hotspot_guess(NetworkKind::Unknown, true));
    }

    #[test]
    fn a_hotspot_holds_big_transfers_back_as_a_metered_network_does() {
        let hotspot = NetworkState::from_words("hotspot");
        assert!(!hotspot.allows_background_transfer(), "{hotspot:?}");
    }

    #[test]
    fn big_transfers_wait_on_a_metered_or_low_data_network_and_while_offline() {
        assert!(WIFI.allows_background_transfer());
        assert!(NetworkState::HEADLESS.allows_background_transfer());
        assert!(
            NetworkState::UNKNOWN.allows_background_transfer(),
            "a platform that cannot say does not stop an app's transfers"
        );
        let metered = NetworkState {
            metered: true,
            ..WIFI
        };
        assert!(!metered.allows_background_transfer(), "metered");
        let low_data = NetworkState {
            constrained: true,
            ..WIFI
        };
        assert!(!low_data.allows_background_transfer(), "low data mode");
        assert!(
            !NetworkState::OFFLINE.allows_background_transfer(),
            "offline"
        );
    }

    #[test]
    fn a_headless_runs_network_is_written_in_words() {
        assert_eq!(NetworkState::from_words(""), NetworkState::HEADLESS);
        let hotspot = NetworkState {
            metered: true,
            hotspot: true,
            ..WIFI
        };
        assert_eq!(NetworkState::from_words("hotspot"), hotspot, "a Wi-Fi, metered");
        assert_eq!(NetworkState::from_words("Hotspot wifi"), hotspot);
        assert_eq!(
            NetworkState::from_words("other hotspot"),
            NetworkState {
                kind: NetworkKind::Other,
                ..hotspot
            },
            "Bluetooth tethering: the kind named"
        );
        assert_eq!(
            NetworkState::from_words("wifi metered"),
            NetworkState {
                metered: true,
                ..WIFI
            }
        );
        assert_eq!(
            NetworkState::from_words("Cellular, METERED,\nconstrained\n"),
            NetworkState {
                kind: NetworkKind::Cellular,
                connected: true,
                metered: true,
                constrained: true,
                hotspot: false,
            }
        );
        assert_eq!(NetworkState::from_words("offline\n"), NetworkState::OFFLINE);
        assert_eq!(
            NetworkState::from_words("wifi offline"),
            NetworkState {
                connected: false,
                ..WIFI
            },
            "an offline network keeps the kind it was named"
        );
        assert_eq!(
            NetworkState::from_words("wired teleport"),
            NetworkState::HEADLESS,
            "a word it does not know is left out"
        );
    }

    #[test]
    fn a_test_switches_a_headless_runs_network_through_its_file() {
        let path =
            std::env::temp_dir().join(format!("azul-network-test-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&path);
        assert_eq!(reading_of_file(None), NetworkState::HEADLESS);
        assert_eq!(
            reading_of_file(Some(&path)),
            NetworkState::HEADLESS,
            "no file yet"
        );
        std::fs::write(&path, "cellular metered\n").unwrap();
        let metered = reading_of_file(Some(&path));
        assert!(
            metered.metered && metered.kind == NetworkKind::Cellular,
            "{metered:?}"
        );
        std::fs::write(&path, "wifi").unwrap();
        assert_eq!(
            reading_of_file(Some(&path)),
            WIFI,
            "read again at every query"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_reading_keeps_its_ffi_layout() {
        assert_eq!(core::mem::size_of::<NetworkKind>(), 4);
        assert_eq!(core::mem::size_of::<NetworkState>(), 8);
        assert_eq!(core::mem::align_of::<NetworkState>(), 4);
        assert_eq!(
            core::mem::offset_of!(NetworkState, constrained),
            6,
            "the fields before the hotspot keep their places"
        );
        assert_eq!(core::mem::offset_of!(NetworkState, hotspot), 7);
    }
}
