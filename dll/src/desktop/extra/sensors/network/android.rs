//! Android network state via JNI polling of `ConnectivityManager` every [`POLL`].
//!
//! The first question is answered by the system on the thread that asks: until there is a reading, `NetworkState::query` says
//! "connected, not metered", and an app that starts on mobile data would begin a large transfer on that word.
//!
//! - `connected`: requires both `NET_CAPABILITY_INTERNET` and `NET_CAPABILITY_VALIDATED` (API 23+)
//!   to filter out captive portals and unrouted Wi-Fi.
//! - `metered`: `isActiveNetworkMetered()`.
//! - `constrained`: `getRestrictBackgroundStatus() == ENABLED` (API 24+ Data Saver).
//! - `hotspot`: metered Wi-Fi (Android detects `ANDROID_METERED` DHCP; [`super::hotspot_guess`]).
//! - `kind`: `NetworkCapabilities.hasTransport` (Wi-Fi, cellular, Ethernet, or other).
//!
//! Requires `ACCESS_NETWORK_STATE` in the manifest; otherwise reads fail and return [`NetworkState::UNKNOWN`].

use std::{sync::OnceLock, time::Duration};

use jni::{
    objects::{JObject, JValue},
    JNIEnv,
};

use super::{hotspot_guess, last_seen, seen, NetworkKind, NetworkState};
use crate::desktop::extra::sensors::{system_service, with_activity};

/// How often the thread reads the service.
const POLL: Duration = Duration::from_secs(10);
/// How soon it tries again while it has no reading (the activity is not there yet).
const FIRST_POLL: Duration = Duration::from_millis(250);

/// `NetworkCapabilities` constants.
const NET_CAPABILITY_INTERNET: i32 = 12;
const NET_CAPABILITY_VALIDATED: i32 = 16;
const TRANSPORT_CELLULAR: i32 = 0;
const TRANSPORT_WIFI: i32 = 1;
const TRANSPORT_ETHERNET: i32 = 3;
/// `ConnectivityManager.RESTRICT_BACKGROUND_STATUS_ENABLED`.
const RESTRICT_BACKGROUND_STATUS_ENABLED: i32 = 3;

/// `caps.<method>(value)`, a `(I)Z` method of `NetworkCapabilities`; `false` when it throws.
fn caps_say(env: &mut JNIEnv<'_>, caps: &JObject<'_>, method: &str, value: i32) -> bool {
    match env
        .call_method(caps, method, "(I)Z", &[JValue::Int(value)])
        .and_then(|v| v.z())
    {
        Ok(answer) => answer,
        Err(_) => {
            let _ = env.exception_clear();
            false
        }
    }
}

/// The connectivity service's answer; `None` when it cannot be asked (an exception is left for
/// the caller to clear).
fn read_with(env: &mut JNIEnv<'_>, activity: &JObject<'_>) -> Option<NetworkState> {
    let manager = system_service(env, activity, "connectivity")?;
    let network = env
        .call_method(&manager, "getActiveNetwork", "()Landroid/net/Network;", &[])
        .and_then(|v| v.l())
        .ok()?;
    if network.is_null() {
        return Some(NetworkState::OFFLINE);
    }
    let caps = env
        .call_method(
            &manager,
            "getNetworkCapabilities",
            "(Landroid/net/Network;)Landroid/net/NetworkCapabilities;",
            &[JValue::Object(&network)],
        )
        .and_then(|v| v.l())
        .ok()?;
    if caps.is_null() {
        return Some(NetworkState::OFFLINE);
    }
    // Require NET_CAPABILITY_VALIDATED too so captive portals and dead Wi-Fi read as offline.
    let connected = caps_say(env, &caps, "hasCapability", NET_CAPABILITY_INTERNET)
        && caps_say(env, &caps, "hasCapability", NET_CAPABILITY_VALIDATED);
    let kind = if caps_say(env, &caps, "hasTransport", TRANSPORT_WIFI) {
        NetworkKind::WiFi
    } else if caps_say(env, &caps, "hasTransport", TRANSPORT_CELLULAR) {
        NetworkKind::Cellular
    } else if caps_say(env, &caps, "hasTransport", TRANSPORT_ETHERNET) {
        NetworkKind::Wired
    } else {
        NetworkKind::Other
    };
    let metered = env
        .call_method(&manager, "isActiveNetworkMetered", "()Z", &[])
        .and_then(|v| v.z())
        .ok()?;
    let constrained = match env
        .call_method(&manager, "getRestrictBackgroundStatus", "()I", &[])
        .and_then(|v| v.i())
    {
        Ok(status) => status == RESTRICT_BACKGROUND_STATUS_ENABLED,
        // Before API 24: no Data Saver.
        Err(_) => {
            let _ = env.exception_clear();
            false
        }
    };
    Some(NetworkState {
        kind,
        connected,
        metered,
        constrained,
        hotspot: hotspot_guess(kind, metered),
    })
}

/// One reading on this thread, attached to the app's Java VM for it; `None` before the activity
/// published its VM and when the service cannot be asked.
fn reading() -> Option<NetworkState> {
    with_activity(read_with)
}

/// `Network.getNetworkHandle()` of the network in use now (`net_handle_t` of `<android/multinetwork.h>`); `None` without one.
pub(super) fn handle() -> Option<u64> {
    let handle = with_activity(|env, activity| {
        let manager = system_service(env, activity, "connectivity")?;
        let network = env
            .call_method(&manager, "getActiveNetwork", "()Landroid/net/Network;", &[])
            .and_then(|v| v.l())
            .ok()?;
        if network.is_null() {
            return None;
        }
        env.call_method(&network, "getNetworkHandle", "()J", &[]).and_then(|v| v.j()).ok()
    })?;
    // The header says to take Java's signed number bit by bit.
    Some(u64::from_ne_bytes(handle.to_ne_bytes()))
}

/// Starts the monitor thread once.
fn start() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let spawned = std::thread::Builder::new()
            .name(String::from("azul-network-monitor"))
            .spawn(|| loop {
                if let Some(state) = reading() {
                    seen(state);
                }
                std::thread::sleep(if last_seen().is_some() { POLL } else { FIRST_POLL });
            });
        if let Err(e) = spawned {
            crate::plog_warn!("[network] no monitor thread ({e}): no network readings");
        }
    });
}

/// The last reading, the first one made here; `None` before the activity exists and where the service cannot be asked.
pub(super) fn read() -> Option<NetworkState> {
    start();
    last_seen().or_else(|| {
        let state = reading()?;
        seen(state);
        Some(state)
    })
}
