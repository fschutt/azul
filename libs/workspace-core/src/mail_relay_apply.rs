//! The relay on the server: switch a domain to send through its relay, and back.
//!
//! "Switch on" first looks at the relay from the server ([`crate::mail_relay_probe`]: connect,
//! greeting, protection, login, no mail). Only when the look says the relay is ready does it put the
//! plan of [`crate::mail_relay::relay_plan`] on the server. A relay that is not ready changes nothing:
//! a broken relay would hold back all the mail of the domain.
//!
//! "Switch off" puts the plan of the relays that remain on the server. With none left, every domain
//! sends directly again.
//!
//! The secrets of the relays are in the text of the scripts and nowhere else: the script goes over
//! the SSH channel on the standard input, never in an argument. A failure is told with the secrets
//! blanked out. The call is made once; there is no automatic repeat.
//!
//! Where it may differ from a real server: the plan is the one of [`crate::mail_relay`] and its
//! caveats hold here too (ledger row WS-29d).

use crate::{
    limits::Limits,
    mail_admin::why,
    mail_relay::{relay_plan, RelayEntry, RelayPair},
    mail_relay_probe::{parse_probe, probe_entry_script, ProbeMode, RelayVerdict, PROBE_SECONDS},
    ssh::{SshTransport, Target},
    stalwart_plan::{apply_script, parse_state, Secret, StepState},
    stalwart_ssh::{last_line, timeout},
    words::{Outcome, Words},
};

/// The seconds the plan may take on the server.
pub const APPLY_SECONDS: u64 = 120;

/// A relay with its secret.
#[derive(Clone, Copy)]
pub struct Active<'a> {
    pub entry: &'a RelayEntry,
    pub secret: &'a Secret,
}

impl std::fmt::Debug for Active<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Active").field("domain", &self.entry.domain).field("secret", &"***").finish()
    }
}

/// What "switch on" did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    /// The look said the relay is not ready: nothing was changed on the server.
    NotReady(RelayVerdict),
    /// The plan is on the server: the domain sends through the relay.
    On,
}

/// The look at the relay from the server. No mail is sent.
///
/// # Errors
///
/// The connection to the server fails (the words of [`crate::ssh`]), or the entry or the secret is
/// not one a script may hold (`azworkspace-relay-setup-invalid`).
pub fn look_at_relay(ssh: &dyn SshTransport, target: &Target, entry: &RelayEntry, secret: &Secret, limits: &Limits) -> Outcome<RelayVerdict> {
    let script = probe_entry_script(entry, secret).ok_or_else(|| Words::new("azworkspace-relay-setup-invalid").arg("field", "secret"))?;
    let output = ssh.run(target, &script, timeout(limits, u64::from(PROBE_SECONDS) + 30))?;
    Ok(parse_probe(&output.stdout, limits).verdict(ProbeMode::of(entry)))
}

/// Puts the plan of `relays` on the server.
fn put_plan(ssh: &dyn SshTransport, target: &Target, relays: &[Active<'_>], limits: &Limits) -> Outcome<StepState> {
    let pairs: Vec<RelayPair<'_>> = relays.iter().map(|r| RelayPair { entry: r.entry, secret: r.secret }).collect();
    let plan = relay_plan(&pairs);
    let script = apply_script(&plan.text).ok_or_else(|| Words::new("azworkspace-relay-plan-unsafe"))?;
    let output = ssh.run(target, &script, timeout(limits, APPLY_SECONDS))?;
    if output.code != 0 {
        let secrets: Vec<&str> = relays.iter().map(|r| r.secret.expose()).collect();
        return Err(why(&output, || Words::new("azworkspace-relay-apply-failed").arg("detail", last_line(&output.stderr, &secrets))));
    }
    Ok(parse_state(&output.stdout))
}

/// Looks at the new relay and, when it is ready, puts it on the server together with `others` (the
/// relays of the other domains, which stay as they are). A relay the domain had before is replaced.
///
/// # Errors
///
/// As [`look_at_relay`]; `azworkspace-relay-plan-unsafe` when a value cannot go into the script;
/// `azworkspace-relay-apply-failed` when the server refuses the plan.
pub fn switch_on(ssh: &dyn SshTransport, target: &Target, new: Active<'_>, others: &[Active<'_>], limits: &Limits) -> Outcome<Switch> {
    let verdict = look_at_relay(ssh, target, new.entry, new.secret, limits)?;
    if verdict != RelayVerdict::Ready {
        return Ok(Switch::NotReady(verdict));
    }
    let mut all: Vec<Active<'_>> = others.iter().copied().filter(|o| o.entry.domain != new.entry.domain).collect();
    all.push(new);
    put_plan(ssh, target, &all, limits)?;
    Ok(Switch::On)
}

/// Puts the plan of the relays that remain on the server: the domain that was switched off sends
/// directly again.
///
/// # Errors
///
/// `azworkspace-relay-plan-unsafe`, `azworkspace-relay-apply-failed`, or the connection fails.
pub fn switch_off(ssh: &dyn SshTransport, target: &Target, remaining: &[Active<'_>], limits: &Limits) -> Outcome<()> {
    put_plan(ssh, target, remaining, limits).map(|_| ())
}

#[cfg(test)]
#[path = "mail_relay_apply_test.rs"]
mod mail_relay_apply_test;
