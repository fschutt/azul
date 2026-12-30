//! The look at a computer that does not take orders yet, before the first step of a set-up, and what a set-up tells while it runs ([`Event`]).

use std::{
    net::{TcpStream, ToSocketAddrs},
    time::Duration,
};

use crate::{
    checks::{worst, Check, Level},
    limits::Limits,
    ssh::{SshTransport, Target},
    stalwart_plan::{host_checks, parse_probe, probe_script, HostReport, StepId, StepState},
    words::{redact_hex_runs, Outcome, Words},
};

/// What happens to a step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Started,
    Done(StepState),
    Failed(Words),
}

/// What the host check found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostCheck {
    pub report: HostReport,
    pub checks: Vec<Check>,
}

impl HostCheck {
    /// Nothing stops the install.
    #[must_use]
    pub fn can_install(&self) -> bool {
        worst(&self.checks) < Level::Fail
    }
}

/// Whether a port of a server answers, asked from this computer.
pub trait Reach: Send + Sync {
    fn can_connect(&self, host: &str, port: u16) -> bool;
}

/// The real thing: a TCP connection with a time limit.
#[derive(Clone, Debug)]
pub struct TcpReach {
    pub timeout: Duration,
}

impl Default for TcpReach {
    fn default() -> TcpReach {
        TcpReach { timeout: Duration::from_secs(4) }
    }
}

impl Reach for TcpReach {
    fn can_connect(&self, host: &str, port: u16) -> bool {
        (host, port)
            .to_socket_addrs()
            .ok()
            .and_then(|mut addresses| addresses.next())
            .is_some_and(|address| TcpStream::connect_timeout(&address, self.timeout).is_ok())
    }
}

pub(crate) fn timeout(limits: &Limits, seconds: u64) -> Duration {
    Duration::from_secs(seconds.min(limits.command_seconds.max(1)))
}

/// The last line of what a command said, cut to 160 characters. What looks like a secret is blanked.
fn last_line(text: &str) -> String {
    let line = text.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let cut: String = line.chars().take(160).collect();
    redact_hex_runs(&cut)
}

/// Signs in, looks at the server and says whether the install can go on. Nothing is changed.
///
/// # Errors
///
/// The connection fails (the words of [`crate::ssh`]).
pub fn check_host(ssh: &dyn SshTransport, target: &Target, limits: &Limits) -> Outcome<HostCheck> {
    let probe = probe_script();
    let output = ssh.run(target, &probe, timeout(limits, 120))?;
    if output.code != 0 {
        return Err(Words::new("azworkspace-install-failed").arg("step", StepId::HostCheck.name()).arg("code", output.code).arg("detail", last_line(&output.stderr)));
    }
    let report = parse_probe(&output.stdout, limits);
    let checks = host_checks(&report);
    Ok(HostCheck { report, checks })
}
