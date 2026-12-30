//! Linux permission backend via `xdg-desktop-portal` (`org.freedesktop.portal.Desktop`).
//!
//! - Uses `org.freedesktop.portal.Camera::AccessCamera` and `org.freedesktop.portal.Device::AccessDevice`.
//! - Outside Flatpak/Snap, when no portal is reachable, reports `Granted(Full)`: nothing stands between
//!   the program and the camera there. In a sandbox the same means that nobody was asked: `NotDetermined`.
//! - Runs blocking portal dialogs on a one-shot worker thread and pushes results into
//!   `AsyncPermissionResults` for the capability pump.
//! - Geolocation permission is handled by `extra/geolocation/linux.rs` via GeoClue2 `Start`.

use std::{
    collections::HashMap,
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

use azul_layout::managers::{
    notification::wire::in_flatpak_sandbox,
    permission::{
        AsyncPermissionResults, Capability, PermissionDiffEvent, PermissionQuality, PermissionState,
    },
};

use crate::desktop::platform_settings::PlatformEnv;

/// Portal Response codes (org.freedesktop.portal.Request::Response).
const RESPONSE_SUCCESS: u32 = 0;
const RESPONSE_CANCELLED: u32 = 1;

/// Maximum wait for a portal dialog response before the worker stops waiting
/// (any later user response is ignored until the next `Subscribe`).
const PORTAL_DIALOG_TIMEOUT: Duration = Duration::from_secs(120);

static REQUEST_COUNTER: AtomicU32 = AtomicU32::new(0);

/// `results` is the app's queue the portal's answers are parked in.
pub fn handle_event(event: &PermissionDiffEvent, results: &AsyncPermissionResults) {
    match event {
        PermissionDiffEvent::Subscribe { capability, .. } => match capability {
            Capability::Camera => spawn_portal_request(Capability::Camera, results),
            Capability::Microphone => spawn_portal_request(Capability::Microphone, results),
            // Geolocation is handled by GeoClue, and ScreenCapture by the ScreenCast handshake in
            // extra/screencap/linux.rs. Other capabilities lack a Linux portal surface and fall
            // back to the kernel's auto-grant policy when used.
            _ => {}
        },
        // Portal grants are per-app and persistent; release is a no-op.
        PermissionDiffEvent::Release { .. } | PermissionDiffEvent::Reconfigure { .. } => {}
    }
}

pub fn probe_status(capability: Capability) -> PermissionState {
    // Portals expose no non-interactive read-back for pending grants; return NotDetermined so
    // the async Subscribe path (or no-portal fallback) populates the cache.
    let _ = capability;
    PermissionState::NotDetermined
}

/// One-shot worker that runs the portal round-trip and pushes to `results`.
fn spawn_portal_request(capability: Capability, results: &AsyncPermissionResults) {
    results.push((capability, PermissionState::Requested));
    let results = results.clone();
    std::thread::spawn(move || {
        let state = portal_access_blocking(capability);
        results.push((capability, state));
    });
}

/// Blocking portal Access request (worker thread only).
fn portal_access_blocking(capability: Capability) -> PermissionState {
    let Ok(conn) = zbus::blocking::Connection::session() else {
        return no_portal_fallback(capability, "no session bus");
    };
    let (interface, method) = match capability {
        Capability::Camera => ("org.freedesktop.portal.Camera", "AccessCamera"),
        Capability::Microphone => ("org.freedesktop.portal.Device", "AccessDevice"),
        _ => return PermissionState::NotDetermined,
    };
    let Ok(proxy) = zbus::blocking::Proxy::new(
        &conn,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        interface,
    ) else {
        return no_portal_fallback(capability, "portal proxy unavailable");
    };

    // Predict the Request object path from our unique name + handle_token and subscribe
    // before calling, since the portal response can arrive immediately.
    let Some(unique) = conn.unique_name().map(|n| n.to_string()) else {
        return no_portal_fallback(capability, "no unique bus name");
    };
    let sender_token = unique.trim_start_matches(':').replace('.', "_");
    let token = format!("azulperm{}", REQUEST_COUNTER.fetch_add(1, Ordering::SeqCst));
    let request_path = format!(
        "/org/freedesktop/portal/desktop/request/{}/{}",
        sender_token, token
    );
    let Ok(req_proxy) = zbus::blocking::Proxy::new(
        &conn,
        "org.freedesktop.portal.Desktop",
        request_path.as_str(),
        "org.freedesktop.portal.Request",
    ) else {
        return no_portal_fallback(capability, "request proxy unavailable");
    };
    let Ok(mut responses) = req_proxy.receive_signal("Response") else {
        return no_portal_fallback(capability, "cannot subscribe to Response");
    };

    let mut options: HashMap<&str, zbus::zvariant::Value<'_>> = HashMap::new();
    options.insert("handle_token", zbus::zvariant::Value::from(token.as_str()));

    // AccessCamera(options) vs AccessDevice(pid, devices, options) — the
    // Device portal wants the caller pid + a device-class list.
    let call_result: Result<zbus::zvariant::OwnedObjectPath, zbus::Error> = match capability {
        Capability::Camera => proxy.call(method, &(options,)),
        Capability::Microphone => {
            let pid = std::process::id();
            proxy.call(method, &(pid, vec!["microphone"], options))
        }
        _ => return PermissionState::NotDetermined,
    };
    if call_result.is_err() {
        return no_portal_fallback(capability, "portal call failed");
    }

    // Bounded wait for the user's answer (helper channel like screencap —
    // `responses.next()` alone blocks forever on a never-answered dialog).
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        if let Some(msg) = responses.next() {
            let _ = tx.send(msg);
        }
    });
    let Ok(msg) = rx.recv_timeout(PORTAL_DIALOG_TIMEOUT) else {
        crate::plog_warn!(
            "[permission] linux: portal dialog for {:?} unanswered after {:?}",
            capability,
            PORTAL_DIALOG_TIMEOUT
        );
        return PermissionState::NotDetermined;
    };
    let response_code: u32 = match msg
        .body()
        .deserialize::<(u32, HashMap<String, zbus::zvariant::OwnedValue>)>()
    {
        Ok((code, _results)) => code,
        Err(e) => {
            crate::plog_warn!(
                "[permission] linux: malformed portal Response for {:?} ({}) — reporting \
                 NotDetermined",
                capability,
                e
            );
            return PermissionState::NotDetermined;
        }
    };
    match response_code {
        RESPONSE_SUCCESS => PermissionState::Granted(PermissionQuality::Full),
        RESPONSE_CANCELLED => PermissionState::Denied,
        _ => PermissionState::Denied,
    }
}

/// Whether the system keeps this program away from the devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sandbox {
    /// An ordinary program: it opens what its user may open.
    Outside,
    /// Flatpak or Snap: a device is reached only after the person said yes.
    Inside,
}

impl Sandbox {
    fn of_this_process() -> Self {
        let env = PlatformEnv::of_process();
        let flatpak = in_flatpak_sandbox(
            std::path::Path::new("/.flatpak-info").exists(),
            env.flatpak_id.as_deref(),
        );
        if flatpak || env.snap.is_some() {
            Self::Inside
        } else {
            Self::Outside
        }
    }

    /// The answer when no portal could be asked.
    const fn without_a_portal(self) -> PermissionState {
        match self {
            Self::Outside => PermissionState::Granted(PermissionQuality::Full),
            Self::Inside => PermissionState::NotDetermined,
        }
    }
}

/// No portal could be asked about `capability`, for the reason `why`.
fn no_portal_fallback(capability: Capability, why: &str) -> PermissionState {
    let state = Sandbox::of_this_process().without_a_portal();
    crate::plog_warn!("[permission] linux: {why} for {capability:?}, nobody was asked: {state:?}");
    state
}

#[cfg(test)]
#[path = "linux_test.rs"]
mod tests;
