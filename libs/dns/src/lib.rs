//! A question to the DNS of this computer: the TXT, MX or SRV records at a name. (The addresses of a host come from the
//! system already: `std::net::ToSocketAddrs`.)
//!
//! A program that looks up the domain of everybody a person writes to or hears from tells the server it asks who that is.
//! So the question goes to the servers the computer uses anyway, by the system's own means, and nowhere else:
//! - Linux and everything else with `/etc/resolv.conf`: the servers named there.
//! - macOS and iOS: `res_query` (libresolv).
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
#[cfg(target_vendor = "apple")]
mod apple;
#[cfg(not(any(windows, target_os = "android")))]
mod files;
#[cfg(windows)]
mod windows;

use std::net::IpAddr;

pub use answer::txt_records;

/// How long one question may take. Windows has its own time for it.
#[cfg(not(windows))]
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(3);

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

/// A mail server of a domain. An empty `host` says that the domain takes no mail (RFC 7505).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mx {
    pub priority: u16,
    pub host: String,
}

/// A host that offers a service. An empty `target` says that the domain does not offer it (RFC 2782).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Srv {
    pub priority: u16,
    pub weight: u16,
    pub port: u16,
    pub target: String,
}

/// What is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Txt,
    Mx,
    Srv,
}

impl Kind {
    /// The number of the type in a DNS packet, which is also the one Windows takes.
    fn code(self) -> u16 {
        match self {
            Kind::Mx => 15,
            Kind::Txt => 16,
            Kind::Srv => 33,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Record {
    Txt(String),
    Mx(Mx),
    Srv(Srv),
}

/// An answer: whether there is such a name, and its records of the kind that was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Answer {
    exists: bool,
    records: Vec<Record>,
}

impl Answer {
    fn txt(self) -> Vec<String> {
        self.records.into_iter().filter_map(|r| if let Record::Txt(text) = r { Some(text) } else { None }).collect()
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
        self.look_up(name, Kind::Txt).map(Answer::txt)
    }

    /// The mail servers `domain` names, the first to try first; `None` when there is no such domain.
    ///
    /// # Errors
    ///
    /// As [`Dns::txt`].
    pub fn mx(&self, domain: &str) -> Result<Option<Vec<Mx>>, NoAnswer> {
        let answer = self.look_up(domain, Kind::Mx)?;
        let mut found: Vec<Mx> = answer.records.into_iter().filter_map(|r| if let Record::Mx(mx) = r { Some(mx) } else { None }).collect();
        found.sort_by_key(|mx| mx.priority);
        Ok(answer.exists.then_some(found))
    }

    /// The SRV records at `name`, the first to try first; none when the name or the record is not there.
    ///
    /// # Errors
    ///
    /// As [`Dns::txt`].
    pub fn srv(&self, name: &str) -> Result<Vec<Srv>, NoAnswer> {
        let answer = self.look_up(name, Kind::Srv)?;
        let mut found: Vec<Srv> = answer.records.into_iter().filter_map(|r| if let Record::Srv(srv) = r { Some(srv) } else { None }).collect();
        found.sort_by_key(|srv| (srv.priority, std::cmp::Reverse(srv.weight)));
        Ok(found)
    }

    fn look_up(&self, name: &str, kind: Kind) -> Result<Answer, NoAnswer> {
        if !is_name(name) {
            return Err(NoAnswer);
        }
        self.ask(name, kind)
    }

    #[cfg(not(any(windows, target_os = "android")))]
    fn ask(&self, name: &str, kind: Kind) -> Result<Answer, NoAnswer> {
        #[cfg(target_vendor = "apple")]
        if self.named.is_empty() {
            return apple::look_up(name, kind);
        }
        files::look_up(name, kind, &self.named, PATIENCE)
    }

    #[cfg(windows)]
    fn ask(&self, name: &str, kind: Kind) -> Result<Answer, NoAnswer> {
        windows::look_up(name, kind)
    }

    #[cfg(target_os = "android")]
    fn ask(&self, name: &str, kind: Kind) -> Result<Answer, NoAnswer> {
        android::look_up(name, kind, self.network.ok_or(NoAnswer)?, PATIENCE)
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
