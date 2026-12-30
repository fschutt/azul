//! The pages functions of the library, for a program that is not the command line: `azci job --pages-to`, the Workspace
//! app. Each is a function with a request value and a result value; none of them prints, reads the environment or asks a
//! question.
//!
//! - [`pack`] makes the `.sdt` file of a folder, signed with the owner key of this computer (what `azproxy package` does).
//! - [`push`], [`set_mode`] and [`rollout`] (feature `install`) go to every proxy of a network over ssh, one after the other. A
//!   proxy that fails does not stop the others: its row says what went wrong, and the call fails only when nothing could be
//!   tried (an unknown network, a network with no proxy, a site that is no host name).
//!
//! A site that is new on a proxy goes live at once with the first file (the mode `auto`). To keep a site's files from going
//! live, push the first file, then call [`set_mode`] with [`Mode::Staged`]: from then on a pushed file is verified and kept,
//! and [`rollout`] says who sees it.

use azdrive_cli::tools::exit::Failure;
use azul_crypto::Rng;

use crate::{home::Home, limits::Limits, packager};

pub use crate::packager::{Built, FolderRequest as PackRequest};

/// Packs a folder, signed with the owner key of this computer, and writes the build in the list of the builds of each of its hosts,
/// so that [`rollout`] names it by its number. The hosts, the name and the kind of the site are in the `azproxy.json` of the folder. A
/// secret that is not named is refused, with the path.
///
/// # Errors
///
/// A refusal (2) for a folder that fails a check (the message names the file and the way out) or a cap that is passed; (74) for the
/// disk; (78) for a key file that is damaged.
pub fn pack(home: &Home, request: &PackRequest<'_>, rng: &mut dyn Rng) -> Result<Built, Failure> {
    packager::package_folder(home, request, &Limits::default().sdt, rng)
}

#[cfg(feature = "install")]
pub use remote_pages::{push, rollout, set_mode, Mode, ProxyReport, Report};

#[cfg(feature = "install")]
mod remote_pages {
    use std::path::Path;

    use azdrive_cli::tools::exit::Failure;
    use azul_crypto::Rng;
    use azworkspace_core::ssh::SshTransport;

    use crate::{
        app_database::Rolled,
        builds,
        home::Home,
        issue,
        limits::Limits,
        networks,
        push as pushing,
        records::{self, Body, PageState},
        store::valid_site_name,
    };

    fn site_of(site: &str) -> Result<&str, Failure> {
        if valid_site_name(site) {
            Ok(site)
        } else {
            Err(Failure::usage(format!("{site:?} is not a host name: use lower case letters, digits, - and . (for example pages.example.org)")))
        }
    }

    /// What one proxy did.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct ProxyReport {
        /// The name of the proxy on this computer.
        pub name: String,
        /// Whether it took what was sent.
        pub ok: bool,
        /// What it said, a sentence for each line.
        pub lines: Vec<String>,
        /// Why it did not, when it did not.
        pub failure: Option<String>,
    }

    /// What every proxy of the network did, in the order of the network.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Report {
        pub network: String,
        pub proxies: Vec<ProxyReport>,
    }

    impl Report {
        /// Whether every proxy took it.
        #[must_use]
        pub fn all_ok(&self) -> bool {
            self.proxies.iter().all(|proxy| proxy.ok)
        }
    }

    fn lines_of(bytes: &[u8]) -> Vec<String> {
        String::from_utf8_lossy(bytes).lines().filter(|line| !line.trim().is_empty()).map(str::to_string).collect()
    }

    fn report_of(name: &str, result: Result<(), Failure>, out: &[u8]) -> ProxyReport {
        ProxyReport { name: name.to_string(), ok: result.is_ok(), lines: lines_of(out), failure: result.err().map(|failure| failure.message) }
    }

    /// Puts a `.sdt` file made for the network (by [`super::pack`]) on every proxy of it, over ssh.
    ///
    /// # Errors
    ///
    /// A usage failure (64) for a site that is no host name, a refusal (2) for an unknown network or a network with no proxy.
    /// A proxy that cannot take the file is a row with `ok` false, not a failure of the call.
    pub fn push(home: &Home, ssh: &dyn SshTransport, network: &str, site: &str, file: &Path, rng: &mut dyn Rng) -> Result<Report, Failure> {
        let site = site_of(site)?;
        let members = networks::members_of(home, network)?;
        let cap = Limits::default().sdt.container_bytes;
        let mut proxies = Vec::with_capacity(members.members.len());
        for name in &members.members {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let result = pushing::push_remote(ssh, home, name, Some(site), file, &[], cap, crate::push::Put::AsSet, rng, &mut out, &mut err);
            proxies.push(report_of(name, result, &out));
        }
        Ok(Report { network: network.to_string(), proxies })
    }

    /// How a site takes a new file.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Mode {
        /// A new file goes live at once (the mode of a site that is new).
        Auto,
        /// A new file is verified and kept, and shown to nobody until a [`rollout`] says who.
        Staged,
    }

    /// Signs the bodies for each proxy of the network with the control key of this computer and sends them.
    fn send(home: &Home, ssh: &dyn SshTransport, network: &str, bodies: &[Body], now: u64, rng: &mut dyn Rng) -> Result<Report, Failure> {
        let members = networks::members_of(home, network)?;
        let held = home.control_keys(false)?;
        let mut proxies = Vec::with_capacity(members.members.len());
        for name in &members.members {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let result = (|| -> Result<(), Failure> {
                let record = home.record(name)?;
                let fingerprint = records::fingerprint(&record.bridge_public);
                let server = crate::serverlist::for_servers(home, std::slice::from_ref(&fingerprint), &[])?.remove(0);
                let bundle = issue::issue(&held.keys, &server, &home.issued_file(&fingerprint), bodies.to_vec(), now, rng)?;
                issue::deliver(ssh, home, name, &bundle, false, rng, &mut out, &mut err).map(|_| ())
            })();
            proxies.push(report_of(name, result, &out));
        }
        Ok(Report { network: network.to_string(), proxies })
    }

    /// Sets the mode of a site on every proxy of the network (signed with the control key of this computer).
    ///
    /// # Errors
    ///
    /// As [`push`], and a failure when this computer has no control key yet (it is made by `install`).
    pub fn set_mode(home: &Home, ssh: &dyn SshTransport, network: &str, site: &str, mode: Mode, now: u64, rng: &mut dyn Rng) -> Result<Report, Failure> {
        let host = site_of(site)?.to_string();
        let state = match mode {
            Mode::Auto => PageState::Live,
            Mode::Staged => PageState::Staged,
        };
        send(home, ssh, network, &[Body::Page { host, state }], now, rng)
    }

    /// Gives the build `version` of the site to `percent` of the visitors on every proxy of the network. The rest get the
    /// build `old`; at 100 the new build is live for everyone and `old` is not needed. A build is named by its number, from
    /// the list that [`super::pack`] writes on this computer. The site must be in the mode [`Mode::Staged`].
    ///
    /// # Errors
    ///
    /// A usage failure (64) for a share over 100, a build that is the same as the old one or an old build that is missing below
    /// 100; a refusal (2) for a build this computer did not make; and as [`set_mode`].
    #[allow(clippy::too_many_arguments)]
    pub fn rollout(home: &Home, ssh: &dyn SshTransport, network: &str, site: &str, version: u64, old: Option<u64>, percent: u8, now: u64, rng: &mut dyn Rng) -> Result<Report, Failure> {
        let host = site_of(site)?.to_string();
        if percent > 100 {
            return Err(Failure::usage("a rollout share is a whole number from 0 to 100"));
        }
        let new = builds::root_of(home, &host, version)?;
        let old_root = match (old, percent) {
            (Some(number), _) => Some(builds::root_of(home, &host, number)?),
            (None, 100) => None,
            (None, _) => return Err(Failure::usage("below 100% the rest of the visitors get an old version: name it")),
        };
        if old_root == Some(new) {
            return Err(Failure::usage("the new and the old build are the same"));
        }
        let dated = crate::released::after_last(home, &host, now);
        let mut report = send(home, ssh, network, &[Body::Rollout { host: host.clone(), new, old: old_root, percent }], dated, rng)?;
        // The servers that took it tell one that was off, as after `azproxy deploy --network`. That one of them cannot does not undo the rollout.
        let answers: Vec<(String, Rolled)> = report.proxies.iter().map(|proxy| (proxy.name.clone(), Rolled::of(proxy.ok, &proxy.lines.join("\n")))).collect();
        let (database, servers) = crate::app_database::release_for(&answers);
        if !servers.is_empty() {
            let release = |origin| crate::released::Release { network: network.to_string(), origin, host: host.clone(), new, old: old_root, percent, database, issued: dated };
            if let Ok((_, holders)) = crate::serverlist::origin_of(home, network).and_then(|origin| crate::released::tell(ssh, home, &release(origin), &servers, now, rng, &mut Vec::new())) {
                for (proxy, (name, answer)) in report.proxies.iter_mut().zip(&answers) {
                    if *answer == Rolled::NeedsAddress && holders.contains(name) {
                        (proxy.ok, proxy.failure) = (true, None);
                        proxy.lines.push(format!("{name}: {}", crate::app_database::FOLLOWS));
                    }
                }
            }
        }
        crate::released::note_order(home, &host, dated);
        Ok(report)
    }
}

#[cfg(test)]
#[path = "pages_test.rs"]
mod tests;
