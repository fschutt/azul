//! One question to the DNS of this computer: the TXT records at a name.
//!
//! A program that looks up the domain of everybody who writes to a person tells the server it asks who that is. So the
//! question goes to the servers the computer uses anyway, by the system's own means, and nowhere else:
//! - Linux, macOS and everything else with `/etc/resolv.conf`: the servers named there.
//! - Windows: `DnsQuery_W` (dnsapi.dll), with the computer's servers, its cache and its rules.
//! - Android 10 and later: `android_res_nquery` (libandroid.so) on the network in use, private DNS included. The caller
//!   names the network ([`Network`]): `<android/multinetwork.h>` says that the value for "no network" must not be taken
//!   for the default one.
//!
//! Where none of these answers there is no answer ([`NoAnswer`]). A public service is never asked instead. Blocking: call
//! it from a worker thread.

#[cfg(any(target_os = "android", test))]
mod android;
mod answer;
#[cfg(not(any(windows, target_os = "android")))]
mod files;
#[cfg(windows)]
mod windows;

use std::{net::IpAddr, time::Duration};

pub use answer::txt_records;

/// How long one question may take. Windows has its own time for it.
#[cfg(not(windows))]
const PATIENCE: Duration = Duration::from_secs(3);

/// Nobody answered: the computer is offline, its server failed, or the system gives a program no way to ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoAnswer;

impl std::fmt::Display for NoAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the DNS of this computer did not answer")
    }
}

impl std::error::Error for NoAnswer {}

/// An Android network, as `android.net.Network.getNetworkHandle()` gives it for the one
/// `ConnectivityManager.getActiveNetwork()` names. Without it nothing is asked on Android; the other systems do not need it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Network(u64);

impl Network {
    /// The network of a handle; `None` for 0, which stands for no network.
    #[must_use]
    pub fn from_handle(handle: u64) -> Option<Network> {
        (handle != 0).then_some(Network(handle))
    }
}

/// Whom to ask.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dns {
    network: Option<Network>,
    named: Vec<IpAddr>,
}

impl Dns {
    /// This computer's DNS. `network`: the one in use, on Android.
    #[must_use]
    pub fn of_this_computer(network: Option<Network>) -> Dns {
        Dns { network, named: Vec::new() }
    }

    /// The servers the person named (a switch of the program), in this order. Windows and Android ask their own all the
    /// same: there a program cannot name one to the system.
    #[must_use]
    pub fn with_servers(mut self, servers: Vec<IpAddr>) -> Dns {
        self.named = servers;
        self
    }

    /// The TXT records at `name`, each with its strings joined; none when the name or the record is not there.
    ///
    /// # Errors
    ///
    /// Nobody answered, or `name` is none that DNS has.
    pub fn txt(&self, name: &str) -> Result<Vec<String>, NoAnswer> {
        if !is_name(name) {
            return Err(NoAnswer);
        }
        self.ask(name)
    }

    #[cfg(not(any(windows, target_os = "android")))]
    fn ask(&self, name: &str) -> Result<Vec<String>, NoAnswer> {
        files::txt(name, &self.named, PATIENCE)
    }

    #[cfg(windows)]
    fn ask(&self, name: &str) -> Result<Vec<String>, NoAnswer> {
        windows::txt(name)
    }

    #[cfg(target_os = "android")]
    fn ask(&self, name: &str) -> Result<Vec<String>, NoAnswer> {
        android::txt(name, self.network.ok_or(NoAnswer)?, PATIENCE)
    }
}

/// Whether DNS can have the name: labels of letters, digits, `-` and `_`, with dots between them.
fn is_name(name: &str) -> bool {
    let label = |l: &str| (1..=63).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    name.len() <= 253 && name.contains('.') && name.split('.').all(label)
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod lib_test;
