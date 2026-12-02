//! Linux biometric backend using `fprintd` over the D-Bus system bus (`zbus`).
//!
//! Uses `fprintd` (not PAM) for one-shot verification (`BiometricResult`) and
//! `ListEnrolledFingers` probing (`BiometricKind`). `fprintd` renders no UI of
//! its own; the app displays `prompt.reason`.

use azul_core::biometric::{BiometricKind, BiometricPrompt, BiometricResult};
use azul_layout::managers::shared_queue::SharedQueue;

const SVC: &str = "net.reactivated.Fprint";
const MGR_PATH: &str = "/net/reactivated/Fprint/Manager";
const MGR_IFACE: &str = "net.reactivated.Fprint.Manager";
const DEV_IFACE: &str = "net.reactivated.Fprint.Device";

/// Capability probe (no prompt): a default device with >=1 enrolled finger.
pub fn probe_availability() -> BiometricKind {
    probe().unwrap_or(BiometricKind::NotAvailable)
}

fn probe() -> Option<BiometricKind> {
    use zbus::blocking::{Connection, Proxy};
    // Every failure below collapses into NotAvailable (and the OnceLock in
    // mod.rs caches that for the whole process), so each step names itself —
    // otherwise "no system bus" and "no reader" are indistinguishable.
    let conn = Connection::system()
        .map_err(|e| {
            crate::plog_warn!(
                "[biometric] no D-Bus system bus ({}) — reporting NotAvailable (cached for the \
                 process lifetime)",
                e
            )
        })
        .ok()?;
    let mgr = Proxy::new(&conn, SVC, MGR_PATH, MGR_IFACE)
        .map_err(|e| {
            crate::plog_warn!(
                "[biometric] fprintd Manager proxy failed ({}) — is fprintd installed? Reporting \
                 NotAvailable (cached)",
                e
            )
        })
        .ok()?;
    // GetDefaultDevice errors (NoSuchDevice) when no reader -> NotAvailable.
    let dev_path: zbus::zvariant::OwnedObjectPath = mgr
        .call("GetDefaultDevice", &())
        .map_err(|e| {
            crate::plog_info!(
                "[biometric] fprintd GetDefaultDevice: {} — no fingerprint reader, reporting \
                 NotAvailable (cached)",
                e
            )
        })
        .ok()?;
    let dev = Proxy::new(&conn, SVC, dev_path.as_str(), DEV_IFACE).ok()?;
    // "" = current user (no polkit). Distinguish polkit/D-Bus errors from an empty enrollment list.
    let enrolled: Vec<String> = match dev.call("ListEnrolledFingers", &"") {
        Ok(v) => v,
        Err(e) => {
            crate::plog_warn!(
                "[biometric] ListEnrolledFingers failed ({}) — treating as no enrolled fingers, \
                 reporting NotAvailable (cached)",
                e
            );
            Vec::new()
        }
    };
    Some(if enrolled.is_empty() {
        BiometricKind::NotAvailable
    } else {
        BiometricKind::Fingerprint
    })
}

/// Lists enrolled fingers on the default reader without prompting or claiming it.
///
/// Returns `Some(names)` when a reader exists (`[]` if none enrolled), or `None` if `fprintd`,
/// the system bus, or a reader is unavailable. Used by the keyring gate to detect enrollment changes (`Invalidated`).
pub(crate) fn enrolled_fingers() -> Option<Vec<String>> {
    use zbus::blocking::{Connection, Proxy};
    let conn = Connection::system().ok()?;
    let mgr = Proxy::new(&conn, SVC, MGR_PATH, MGR_IFACE).ok()?;
    let dev_path: zbus::zvariant::OwnedObjectPath = mgr.call("GetDefaultDevice", &()).ok()?;
    let dev = Proxy::new(&conn, SVC, dev_path.as_str(), DEV_IFACE).ok()?;
    let listed: Result<Vec<String>, _> = dev.call("ListEnrolledFingers", &"");
    match listed {
        Ok(names) => Some(names),
        // fprintd answers a user with no fingerprint with this error, not with an empty list.
        Err(e) if e.to_string().contains("NoEnrolledPrints") => Some(Vec::new()),
        // Any other polkit / D-Bus error is "no word from the reader", not "no finger enrolled".
        Err(_) => None,
    }
}

/// Runs a blocking fingerprint verification on the calling thread, returning `Unavailable` if no reader exists.
pub(crate) fn verify_once() -> BiometricResult {
    run_verify().unwrap_or(BiometricResult::Unavailable)
}

/// Starts an asynchronous one-shot verification and pushes the outcome to `results`.
/// `fprintd` shows no modal; the app renders `prompt.reason` itself.
pub fn request(_prompt: &BiometricPrompt, results: &SharedQueue<BiometricResult>) {
    let results = results.clone();
    std::thread::spawn(move || {
        let result = run_verify().unwrap_or(BiometricResult::Unavailable);
        results.push(result);
    });
}

fn run_verify() -> Option<BiometricResult> {
    use zbus::blocking::{Connection, Proxy};
    let conn = Connection::system().ok()?;
    let mgr = Proxy::new(&conn, SVC, MGR_PATH, MGR_IFACE).ok()?;
    let dev_path: zbus::zvariant::OwnedObjectPath = mgr.call("GetDefaultDevice", &()).ok()?;
    let dev = Proxy::new(&conn, SVC, dev_path.as_str(), DEV_IFACE).ok()?;

    let enrolled: Vec<String> = dev.call("ListEnrolledFingers", &"").unwrap_or_default();
    if enrolled.is_empty() {
        // A reader exists with no enrolled fingers, so report NotEnrolled rather than Unavailable.
        return Some(BiometricResult::NotEnrolled);
    }

    // Claim ("" = current user) and subscribe to VerifyStatus before VerifyStart to avoid missing fast matches.
    let claimed: Result<(), _> = dev.call("Claim", &"");
    if let Err(e) = &claimed {
        crate::plog_warn!(
            "[biometric] fprintd Claim failed ({}) — reader busy/already claimed, reporting \
             Unavailable",
            e
        );
        return Some(BiometricResult::Unavailable); // busy / already claimed
    }
    let signals = match dev.receive_signal("VerifyStatus") {
        Ok(s) => s,
        Err(e) => {
            crate::plog_warn!(
                "[biometric] subscribing to VerifyStatus failed ({}) — reporting Error",
                e
            );
            let _: Result<(), _> = dev.call("Release", &());
            return Some(BiometricResult::Error);
        }
    };
    let started: Result<(), _> = dev.call("VerifyStart", &"any"); // any enrolled finger
    if let Err(e) = &started {
        crate::plog_warn!("[biometric] VerifyStart failed ({}) — reporting Error", e);
        let _: Result<(), _> = dev.call("Release", &());
        return Some(BiometricResult::Error);
    }

    // VerifyStatus(result: s, done: b) — wait for the terminal (done) status.
    let mut outcome = BiometricResult::Failed;
    for msg in signals {
        let (res, done): (String, bool) = match msg.body().deserialize() {
            Ok(v) => v,
            Err(_) => continue,
        };
        if done {
            outcome = match res.as_str() {
                "verify-match" => BiometricResult::Authenticated,
                "verify-no-match" => BiometricResult::Failed,
                // verify-disconnected / verify-unknown-error / …
                _ => BiometricResult::Error,
            };
            break;
        }
        // done == false: transient (retry-scan / swipe-too-short / …) — keep waiting.
    }

    // Always pair VerifyStop + Release with Claim/VerifyStart, even on error.
    let _: Result<(), _> = dev.call("VerifyStop", &());
    let _: Result<(), _> = dev.call("Release", &());
    Some(outcome)
}
