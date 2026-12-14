//! The pages functions of the library, for a program that is not the command line: `azci job --pages-to`, the Workspace
//! app. Each is a function with a request value and a result value; none of them prints, reads the environment or asks a
//! question.
//!
//! - [`pack`] makes the `.sdt` file of a folder for the proxies of a network (what `azproxy deploy --no-push` does).
//! - [`pack_local`] makes one for the throwaway key of this computer, which `azproxy serve --file` opens, so a job that has no
//!   network still has a `pages.sdt` to look at.
//! - [`push`], [`set_mode`] and [`rollout`] (feature `install`) go to every proxy of a network over ssh, one after the other. A
//!   proxy that fails does not stop the others: its row says what went wrong, and the call fails only when nothing could be
//!   tried (an unknown network, a network with no proxy, a site that is no host name).
//!
//! A site that is new on a proxy goes live at once with the first file (the mode `auto`). To keep a site's files from going
//! live, push the first file, then call [`set_mode`] with [`Mode::Staged`]: from then on a pushed file is verified and kept,
//! and [`rollout`] says who sees it.

use std::path::{Path, PathBuf};

use azdrive_cli::tools::{exit::Failure, perm};
use azlin_sdt::package as sdt;
use azul_crypto::Rng;

use crate::{
    builds,
    commands::keygen,
    home::Home,
    limits::Limits,
    package::{self, Packaged, Recipients, Request},
    store::{valid_site_name, Store},
};

/// The paths that look like secrets and are named on purpose get a slash in front.
fn allowed(paths: &[String]) -> Vec<String> {
    paths.iter().map(|path| if path.starts_with('/') { path.clone() } else { format!("/{path}") }).collect()
}

fn site_of(site: &str) -> Result<&str, Failure> {
    if valid_site_name(site) {
        Ok(site)
    } else {
        Err(Failure::usage(format!("{site:?} is not a host name: use lower case letters, digits, - and . (for example pages.example.org)")))
    }
}

/// What to pack for a network.
pub struct PackRequest<'a> {
    /// The folder with the files of the page.
    pub folder: &'a Path,
    /// The `.sdt` file to write (replaced when it is there).
    pub out: &'a Path,
    /// The network (`azproxy network`): the file is sealed to the key of each of its proxies.
    pub network: &'a str,
    /// The site, by its host (`pages.example.org`); the network keeps one id for it.
    pub site: &'a str,
    /// The version. `None`: the time now in seconds, which rises with every build.
    pub version: Option<u64>,
    /// The name of the page. `None`: the name of the folder.
    pub name: Option<&'a str>,
    /// The paths that look like secrets (`.env`, `*.pem`, `id_*`, `.git/`) and go into the page on purpose.
    pub allow: Vec<String>,
    /// Seconds since 1970 now.
    pub now: u64,
}

/// Packs a folder for the proxies of a network, and writes the build in the list of the builds of the site, so that
/// [`rollout`] names it by its number. A secret that is not named is refused, with the path.
///
/// # Errors
///
/// A usage failure (64) for a site that is no host name; a refusal (2) for an unknown network, a network with no proxy, a
/// folder with a link in it, a secret that is not named or a cap that is passed; (74) for the disk.
pub fn pack(home: &Home, request: &PackRequest<'_>, rng: &mut dyn Rng) -> Result<Packaged, Failure> {
    let site = site_of(request.site)?;
    let asked = Request { folder: request.folder, out: request.out, to: Recipients::Network(request.network), site: Some(site), version: request.version, name: request.name, allow: allowed(&request.allow), block_log2: None, now: request.now };
    let mut made = package::package(home, &asked, &Limits::default().sdt, rng)?;
    if let Err(failure) = builds::record(home, site, builds::Build { version: made.version, root: made.root, time: request.now }) {
        made.notes.push(format!("the build is not in the list of builds of {site} ({}): a rollout cannot name it by its number", failure.message));
    }
    Ok(made)
}

/// The host name of the site that `azproxy serve --file` serves.
pub const LOCAL_SITE: &str = "local";

/// The state folder of `azproxy serve --file`: the throwaway key of this computer, and the site it serves.
#[must_use]
pub fn local_state(home: &Home) -> PathBuf {
    home.dir().join("serve")
}

/// The public key of the throwaway key of this computer (the key of the proxy that `serve --file` runs), made when there is
/// none. It is not the key of any server: a file sealed to it opens only on this computer.
///
/// # Errors
///
/// A failure (74) for the disk, (78) for a key file that is damaged.
pub fn local_public(home: &Home) -> Result<Vec<u8>, Failure> {
    perm::make_private_dir(home.dir())?;
    let root = local_state(home);
    keygen(&root, &mut std::io::sink())?;
    Store::new(root).bridge_public()
}

/// What to pack for this computer.
pub struct LocalRequest<'a> {
    pub folder: &'a Path,
    /// The `.sdt` file to write (replaced when it is there).
    pub out: &'a Path,
    /// The version. `None`: the time now in seconds.
    pub version: Option<u64>,
    /// The name of the page. `None`: the name of the folder.
    pub name: Option<&'a str>,
    pub allow: Vec<String>,
    /// Seconds since 1970 now.
    pub now: u64,
}

/// Packs a folder for the throwaway key of this computer, signed by the owner key of this computer, for `azproxy serve
/// --file`. Nothing is written to the list of builds: the file is not for a network.
///
/// # Errors
///
/// As [`pack`], without the network.
pub fn pack_local(home: &Home, request: &LocalRequest<'_>, rng: &mut dyn Rng) -> Result<Packaged, Failure> {
    let public = local_public(home)?;
    let owner = home.owner_keys(true)?;
    let site_id = home.site_id("local-serve", Some(LOCAL_SITE), rng)?;
    let generator = format!("azproxy {}", env!("CARGO_PKG_VERSION"));
    let asked = sdt::Request {
        folder: request.folder,
        out: request.out,
        proxies: vec![public],
        epoch: 0,
        site_id,
        version: request.version,
        name: request.name,
        fallback_name: LOCAL_SITE,
        allow: allowed(&request.allow),
        block_log2: None,
        now: request.now,
        generator: &generator,
    };
    let made = sdt::package(&asked, &owner.keys, &Limits::default().sdt, rng).map_err(|error| package::failure(&error))?;
    Ok(Packaged { files: made.files, bytes: made.bytes, version: made.version, proxies: 1, epoch: 0, site_id: made.site_id, root: made.root, publisher: made.publisher, notes: owner.notes })
}

#[cfg(feature = "install")]
pub use remote_pages::{push, rollout, set_mode, Mode, ProxyReport, Report};

#[cfg(feature = "install")]
mod remote_pages {
    use azdrive_cli::tools::exit::Failure;
    use azul_crypto::Rng;
    use azworkspace_core::ssh::SshTransport;

    use super::{site_of, Path};
    use crate::{
        builds,
        home::Home,
        issue,
        limits::Limits,
        networks,
        push as pushing,
        records::{self, Body, PageState},
    };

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
            let result = pushing::push_remote(ssh, home, name, Some(site), file, &[], cap, rng, &mut out, &mut err);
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
                let bundle = issue::issue(&held.keys, &fingerprint, &home.issued_file(&fingerprint), bodies.to_vec(), now, rng)?;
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
        send(home, ssh, network, &[Body::Rollout { host, new, old: old_root, percent }], now, rng)
    }
}

#[cfg(test)]
#[path = "pages_test.rs"]
mod tests;
