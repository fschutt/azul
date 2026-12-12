//! What waits for the keyring, and when it starts.
//!
//! The start of AzDrive opens no drive's keys and reads no checkout. The background work that
//! needs the keyring waits until the person's first action that needs a credential opens the gate
//! ([`crate::keyrings`]). Two things wait here:
//!
//! - The ACTIVATION, once, after the gate opened: the look at the Azlin drives' periods (and its
//!   daily timer ticks), and the recovery registrations that the token server did not take yet.
//!   Opening the gate again changes nothing: the activation is taken once.
//! - The CLAIMS of the unfinished checkouts, whenever the person enters the Add drive flow: the
//!   list of the checkouts lives in the keyring, so looking at it is a keyring read, and nobody
//!   asked for it before.
//!
//! [`Lifecycle`] is the small value the window holds: no `DriveState`, no window. The window asks
//! it after every callback ([`drain`]) and starts what it names.

use azul::prelude::*;

use crate::DriveState;

/// What waits for the keyring, and what already started.
#[derive(Debug, Default, Clone)]
pub(crate) struct Lifecycle {
    /// The gate opened and the activation did not start yet.
    activation_due: bool,
    /// The activation started: the timers' keyring ticks may run.
    activated: bool,
    /// The person entered the Add drive flow and the claims did not start yet.
    claims_wanted: bool,
}

impl Lifecycle {
    /// The gate opened. The activation is due once; a second opening changes nothing.
    pub(crate) fn gate_opened(&mut self) {
        if !self.activated {
            self.activation_due = true;
        }
    }

    /// Takes the activation: `true` once, after the gate opened.
    #[must_use]
    pub(crate) fn take_activation(&mut self) -> bool {
        if !self.activation_due {
            return false;
        }
        self.activation_due = false;
        self.activated = true;
        true
    }

    /// Whether the activation started: the timers' keyring ticks may run.
    #[must_use]
    pub(crate) fn activated(&self) -> bool {
        self.activated
    }

    /// The person entered the Add drive flow: the claims look at the checkouts.
    pub(crate) fn want_claims(&mut self) {
        self.claims_wanted = true;
    }

    /// Takes the claims' turn: `true` once for each time the person entered the flow.
    #[must_use]
    pub(crate) fn take_claims(&mut self) -> bool {
        std::mem::take(&mut self.claims_wanted)
    }
}

/// Starts what waited for the keyring, after a callback: the activation once the gate opened, the
/// claims when the person entered the Add drive flow. Nothing starts while the gate is closed.
pub(crate) fn drain(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    // The claims first: they are an action of the person, and they open the gate.
    if s.lifecycle.take_claims() {
        crate::add_flow::start_claims(info, app, s);
    }
    if s.keyrings.gate().is_open() && s.lifecycle.take_activation() {
        println!(
            "AZDRIVE_KEYRING_OPEN {}",
            s.keyrings.gate().opened_by().unwrap_or("")
        );
        activate(info, app, s);
    }
}

/// The background work that waited: the periods of the Azlin drives and the recovery
/// registrations. Each is idempotent: it looks at what is due and starts nothing when nothing is.
fn activate(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    // An Azlin drive whose period nears its end gets its next month from a kept token: now, then
    // from the window's timer once a day.
    crate::periods::start_redemptions(info, app, s, None);
    // A recovery code the token server did not take yet is sent again (and a code from before the
    // registration was kept is looked up in the server's list).
    #[cfg(feature = "encryption")]
    crate::encryption::retry_registrations(info, app, s, None);
}
