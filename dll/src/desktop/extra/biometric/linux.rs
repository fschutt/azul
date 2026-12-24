//! Linux biometric backend over the D-Bus system bus (`zbus`).
//!
//! Where the prompt allows the password, polkit asks: the desktop's own dialog, for the password of the user or whatever his
//! system takes for it (`scripts/linux/io.azul.keyring.policy` has to be installed). Else, and where that action is not
//! installed, `fprintd` asks for a finger; it renders no UI of its own, the app displays `prompt.reason`.
//!
//! An app may take [`BiometricResult::Unavailable`] and [`BiometricResult::NotEnrolled`] as "this computer has nothing to ask
//! with", and go on. So they are given only when every step answered. What was busy or broken is a [`BiometricResult::Error`].

use std::{
    path::Path,
    sync::mpsc::{channel, RecvTimeoutError},
    time::Duration,
};

use azul_core::biometric::{BiometricKind, BiometricPrompt, BiometricResult};
use azul_layout::managers::shared_queue::SharedQueue;

use crate::desktop::extra::keyring::linux::{ask_for_the_user, Polkit};

const SVC: &str = "net.reactivated.Fprint";
const MGR_PATH: &str = "/net/reactivated/Fprint/Manager";
const MGR_IFACE: &str = "net.reactivated.Fprint.Manager";
const DEV_IFACE: &str = "net.reactivated.Fprint.Device";

/// Where the system bus listens. A computer that has none of them has nobody to ask.
static BUS_SOCKETS: [&str; 2] = ["/run/dbus/system_bus_socket", "/var/run/dbus/system_bus_socket"];

/// How long a question waits for a finger: nobody has a button to close it.
const PATIENCE: Duration = Duration::from_secs(110);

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

/// The errors that say that this computer has no reader, or no `fprintd`: not installed, or switched off by its administrator.
static NO_READER: [&str; 5] = ["NoSuchDevice", "ServiceUnknown", "NameHasNoOwner", "UnitMasked", "NoSuchUnit"];

/// What an error of `fprintd` means for a question: no reader, no finger, or nothing of that kind.
fn no_question(error: &zbus::Error) -> BiometricResult {
    let text = error.to_string();
    if text.contains("NoEnrolledPrints") {
        BiometricResult::NotEnrolled
    } else if NO_READER.iter().any(|name| text.contains(name)) {
        BiometricResult::Unavailable
    } else {
        BiometricResult::Error
    }
}

/// Asks for a finger, on the calling thread.
pub(crate) fn verify_once() -> BiometricResult {
    let conn = match zbus::blocking::Connection::system() {
        Ok(conn) => conn,
        Err(e) => {
            crate::plog_warn!("[biometric] no D-Bus system bus ({}): nobody is asked", e);
            let has_bus = BUS_SOCKETS.iter().any(|path| Path::new(path).exists());
            return if has_bus { BiometricResult::Error } else { BiometricResult::Unavailable };
        }
    };
    run_verify(&conn).unwrap_or_else(|e| {
        crate::plog_warn!("[biometric] fprintd: {}: nobody is asked", e);
        no_question(&e)
    })
}

/// Asks who is at the computer: with the dialog of the desktop, which takes the password, else for a finger.
fn ask_owner() -> BiometricResult {
    match ask_for_the_user() {
        Polkit::Granted => BiometricResult::Authenticated,
        Polkit::Dismissed => BiometricResult::Cancelled,
        // the desktop has no way to ask for this program: the reader's word counts
        Polkit::Unregistered | Polkit::NoService => verify_once(),
        // it has one, and it did not work now
        Polkit::NoAgent | Polkit::Refused | Polkit::Broken => match verify_once() {
            BiometricResult::Unavailable | BiometricResult::NotEnrolled => BiometricResult::Error,
            answer @ (BiometricResult::Authenticated
            | BiometricResult::Failed
            | BiometricResult::Cancelled
            | BiometricResult::FellBackToPasscode
            | BiometricResult::Error
            | BiometricResult::LockedOut) => answer,
        },
    }
}

/// Starts an asynchronous one-shot question and pushes the outcome to `results`.
pub fn request(prompt: &BiometricPrompt, results: &SharedQueue<BiometricResult>) {
    let results = results.clone();
    let takes_password = prompt.allow_device_credential;
    std::thread::spawn(move || {
        results.push(if takes_password { ask_owner() } else { verify_once() });
    });
}

fn run_verify(conn: &zbus::blocking::Connection) -> Result<BiometricResult, zbus::Error> {
    use zbus::blocking::Proxy;
    let mgr = Proxy::new(conn, SVC, MGR_PATH, MGR_IFACE)?;
    let dev_path: zbus::zvariant::OwnedObjectPath = mgr.call("GetDefaultDevice", &())?;
    let dev = Proxy::new(conn, SVC, dev_path.as_str(), DEV_IFACE)?;

    // "" = current user
    let enrolled: Vec<String> = dev.call("ListEnrolledFingers", &"")?;
    if enrolled.is_empty() {
        return Ok(BiometricResult::NotEnrolled);
    }

    // Claim ("" = current user) and subscribe to VerifyStatus before VerifyStart to avoid missing fast matches. A reader that
    // another program holds refuses it.
    let claimed: Result<(), zbus::Error> = dev.call("Claim", &"");
    claimed?;
    let signals = match dev.receive_signal("VerifyStatus") {
        Ok(s) => s,
        Err(e) => {
            crate::plog_warn!(
                "[biometric] subscribing to VerifyStatus failed ({}) — reporting Error",
                e
            );
            let _: Result<(), _> = dev.call("Release", &());
            return Ok(BiometricResult::Error);
        }
    };
    let started: Result<(), _> = dev.call("VerifyStart", &"any"); // any enrolled finger
    if let Err(e) = &started {
        crate::plog_warn!("[biometric] VerifyStart failed ({}) — reporting Error", e);
        let _: Result<(), _> = dev.call("Release", &());
        return Ok(BiometricResult::Error);
    }

    // Nobody touched the reader for so long: the connection ends, the signals with it, and fprintd frees the reader of a client that is gone.
    let (over, is_over) = channel::<()>();
    let watched = conn.clone();
    std::thread::spawn(move || match is_over.recv_timeout(PATIENCE) {
        Err(RecvTimeoutError::Timeout) => {
            if let Err(e) = watched.close() {
                crate::plog_warn!("[biometric] the question for a finger could not be ended: {}", e);
            }
        }
        Ok(()) | Err(RecvTimeoutError::Disconnected) => {}
    });

    // VerifyStatus(result: s, done: b) — wait for the terminal (done) status. None came: the reader may be broken, or behind a
    // closed lid, so nobody said no.
    let mut outcome = BiometricResult::Error;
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

    drop(over);
    // Always pair VerifyStop + Release with Claim/VerifyStart, even on error.
    let _: Result<(), _> = dev.call("VerifyStop", &());
    let _: Result<(), _> = dev.call("Release", &());
    Ok(outcome)
}
