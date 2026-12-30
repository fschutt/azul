//! The folder where the proxy keeps what it knows, `/var/lib/azproxy` on a server. Everything in it belongs
//! to the user `azproxy`; nothing in it is read from a request. The layout:
//!
//! ```text
//! bridge.key                        the proxy's key (mode 0600), made by `azproxy keygen`
//! link.key                          the key with which it says to the other servers of a network who it is (mode 0600)
//! connections.txt                   the connections that are open, as the listeners last counted them
//! memory.txt                        live proxy-wide memory pool status, written every five seconds
//! now -> networks/<id>.<n>          the folder of the network that the server is in ([`rooms`]); everything below lies in it
//! sites/<host>/                     one site: everything below is the folder of one site, named by its host
//!   place.txt                       which link or object to follow (`follow` and `connect` write it)
//!   drive.json                      how to sign in to the drive (mode 0600; `connect` writes it)
//!   state/status.txt                what the last look found
//!   state/seen.txt                  the object as the last look saw it (size, tag, date), so a refused file is not fetched again
//!   state/publisher.txt             the public key that signed the first version taken (every later one must match)
//!   state/current                   the folder of the live version
//!   state/certificate.txt           what the last look at the certificate found
//!   tls/bundle.pem                  the certificate chain and the private key in one PEM file (mode 0600; `azproxy cert` writes it)
//!   incoming/                       the file being downloaded
//!   versions/<n>-<root>/            a decoded version: site.idx and f/<number> for every file
//! ```

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::{keys::MAX_KEY_FILE_BYTES, text::hex, BridgeKey};
use azul_crypto::{
    rng::OsRng,
    sig::{sig_keygen, SigningKeys},
};

use crate::{acme::AccountName, limits::Limits, place::Place, records, strict::Lines};

/// The name of the file with the key of the server. A folder that has it is the folder of a server, and not the one of a person's computer.
pub(crate) static BRIDGE_KEY: &str = "bridge.key";

/// The first line of `state/current`.
pub const CURRENT_HEADER: &str = "azproxy-current 1";
/// The first line of `link.key`.
pub const LINK_KEY_HEADER: &str = "azproxy-link-key 1";
/// The first line of the file of the floor.
pub const FLOOR_HEADER: &str = "azproxy-floor 1";
/// The name of the file of the open connections in the folder of the proxy ([`Store::connections_file`]).
pub const CONNECTIONS_FILE: &str = "connections.txt";
/// The name of the file of the live memory status in the folder of the proxy ([`Store::memory_file`]).
pub const MEMORY_FILE: &str = "memory.txt";
/// How the name of a file begins that comes from another server, in the folder of its site for files that come in ([`Store::incoming_dir`]).
pub(crate) const SHARED: &str = "shared-";
/// The largest text file of the store that is read (the keys are capped by their own constant).
pub const MAX_TEXT_BYTES: u64 = 64 * 1024;

/// The state folder of one proxy.
#[derive(Clone, Debug)]
pub struct Store {
    /// The folder of the server, with its keys ([`rooms::Base`]).
    base: PathBuf,
    /// The folder of the network that the server is in, with the sites ([`rooms::NetworkRoom`]).
    room: PathBuf,
    /// The folder of this store: the one of a site, or the one of the network.
    root: PathBuf,
    /// The command that opened it is under way, so no move takes the server to another network. It ends with the last copy of this store.
    #[expect(dead_code, reason = "it is held, never read")]
    under_way: Option<Arc<rooms::UnderWay>>,
}

/// How old a half-decoded folder must be before a pruning removes it: a decode that is still running in another
/// process (a push while the proxy looks at its link) must not lose its folder. A decode takes seconds.
pub const PARTIAL_GRACE: Duration = Duration::from_secs(600);
/// A half-decoded folder whose name holds the number of a process that is still running is kept this long (a decode on a slow disk can
/// take more than [`PARTIAL_GRACE`]); after that the number may be one that another program got later.
pub const PARTIAL_ALIVE_GRACE: Duration = Duration::from_secs(24 * 3600);

/// The name of the folder of a decoded version. It sorts by version, so the oldest sorts first.
#[must_use]
pub fn version_name(version: u64, root: &[u8; 32]) -> String {
    format!("{version:020}-{}", hex(root))
}

/// Whether `name` can be the name of a site: a host name in lower case, without a port.
#[must_use]
pub fn valid_site_name(name: &str) -> bool {
    azlin_sdt::proxy::valid_host(name)
}

/// Whether `name` is a folder of a decoded version.
#[must_use]
pub fn is_version_name(name: &str) -> bool {
    let Some((number, root)) = name.split_once('-') else { return false };
    number.len() == 20 && number.bytes().all(|b| b.is_ascii_digit()) && root.len() == 64 && root.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The name of the signed file beside a version.
pub static SIGNED_FILE: &str = "signed.sdt";

/// Keeps the signed file `file` beside the version folder `version` (`<version>/signed.sdt`), once. A copy that fails costs only
/// the way of the version to another server, so it is not an error of the adoption.
pub fn keep_signed(file: &Path, version: &Path) {
    let target = version.join(SIGNED_FILE);
    if target.is_file() {
        return;
    }
    let part = version.join(format!("{SIGNED_FILE}.part"));
    if fs::copy(file, &part).is_ok() {
        // drop: a copy that is not there costs only that way
        let _ = fs::rename(&part, &target);
    }
    // drop: it is gone when it got its name
    let _ = fs::remove_file(&part);
}

/// The live version of a site: its number and the folder name.
#[must_use]
pub fn live_of(site: &Store) -> Option<(u64, String)> {
    let dir = site.current().ok().flatten()?;
    let name = dir.file_name()?.to_str()?.to_string();
    if !is_version_name(&name) {
        return None;
    }
    Some((name.split_once('-')?.0.parse().ok()?, name))
}

/// Whether this server keeps the signed file of the version `version` of the owner already, live or not (a preview of a deploy key may have the
/// same number and is another one): a version that waits for a rollout (the mode staged) or that
/// was rolled back here is not asked for at every look.
pub(crate) fn keeps(site: &Store, version: u64) -> bool {
    let Ok(entries) = fs::read_dir(site.versions_dir()) else { return false };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|name| is_version_name(name)) else { return false };
        name.split_once('-').and_then(|(number, _)| number.parse::<u64>().ok()) == Some(version) && entry.path().join(SIGNED_FILE).is_file() && !crate::deploykey::take::is_of_key(&entry.path())
    })
}

impl Store {
    /// A store in one folder, with the keys of the server beside its sites. Only a test has one: a server opens the folder of its network ([`Store::open`]).
    #[cfg(test)]
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Store {
        Store::taken_away(root.into())
    }

    /// The parts of a site in a folder that lies aside, such as `sites/.removed/HOST.TIME`: where its certificate is, and the list of its people. It belongs to
    /// no server, so it has no key and no network.
    pub(crate) fn taken_away(folder: impl Into<PathBuf>) -> Store {
        let folder = folder.into();
        Store { base: folder.clone(), room: folder.clone(), root: folder, under_way: None }
    }

    /// Opens the folder of the network that the server with the state folder `root` is in, for a command. The server stays in that network until the last copy of
    /// the store is dropped, so a program that runs for long takes [`rooms::open`].
    ///
    /// # Errors
    ///
    /// As [`rooms::Base::now`], and an IO failure (74).
    pub fn open(root: &Path) -> Result<Store, Failure> {
        rooms::open_to_change(root)
    }

    /// The folder that holds the sites.
    #[must_use]
    pub fn sites_dir(&self) -> PathBuf {
        self.room.join("sites")
    }

    /// The store of one site of this proxy, with the key of the proxy. The folder is not made; see [`Store::ensure_site`].
    ///
    /// # Errors
    ///
    /// A usage failure (64) for a name that is not a host name (lower case letters, digits, `-` and `.`).
    pub fn site(&self, host: &str) -> Result<Store, Failure> {
        if !valid_site_name(host) {
            return Err(Failure::usage(format!("{host:?} is not a host name: use lower case letters, digits, - and . (for example pages.example.org)")));
        }
        Ok(Store { root: self.sites_dir().join(host), ..self.clone() })
    }

    /// Makes the folders of one site, and the folder of the sites.
    ///
    /// # Errors
    ///
    /// As [`Store::site`], and an IO failure (74).
    pub fn ensure_site(&self, host: &str) -> Result<Store, Failure> {
        let site = self.site(host)?;
        perm::make_private_dir(&self.sites_dir())?;
        site.ensure()?;
        Ok(site)
    }

    /// The names of the sites that have a folder, sorted. A folder whose name is not a host name is not a site.
    #[must_use]
    pub fn site_names(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.sites_dir()).into_iter().flatten().flatten().filter(|entry| entry.path().is_dir()).filter_map(|entry| entry.file_name().into_string().ok()).filter(|name| valid_site_name(name)).collect();
        names.sort();
        names
    }

    /// The name of this store's site: the last part of its folder, when it is the folder of a site.
    #[must_use]
    pub fn site_name(&self) -> Option<String> {
        (self.root != self.room && self.root.parent() == Some(self.sites_dir().as_path())).then(|| self.root.file_name().map(|name| name.to_string_lossy().to_string())).flatten()
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The folder of the network that the server is in: the same for the store of the proxy and for the store of each of its sites, whose own folder is
    /// [`Store::root`]. What is known of a network lies in it, and what belongs to the server itself lies in [`Store::base_root`].
    #[must_use]
    pub fn room_root(&self) -> &Path {
        &self.room
    }

    /// The folder of the secrets: a folder for each site, and beside them what the server remembers of a secret (`.made`, `.elsewhere`, `.given`).
    #[must_use]
    pub fn secrets_dir(&self) -> PathBuf {
        self.room.join("secrets")
    }

    /// The folder of the server itself, which stays when it goes to another network: its keys, the key of the owner, the socket of its runner.
    #[must_use]
    pub fn base_root(&self) -> &Path {
        &self.base
    }

    /// The name of the folder of the network; `None` for the one folder of a test.
    #[must_use]
    pub fn room_name(&self) -> Option<rooms::RoomName> {
        if self.room == self.base { None } else { rooms::RoomName::parse(self.room.file_name()?.to_str()?) }
    }

    /// The store of the proxy that this one belongs to.
    #[must_use]
    pub fn proxy(&self) -> Store {
        Store { root: self.room.clone(), ..self.clone() }
    }

    /// The name of the socket `what` of the site `host`. The sockets of all networks lie in one folder, since a path of a socket has at most 107 bytes, so the
    /// digest takes the folder of the network in: an old copy of a site and the new one do not meet on one socket.
    fn socket(&self, what: &[u8], host: &str) -> PathBuf {
        let room = if self.room == self.base { None } else { self.room.file_name() };
        let room = room.map(|name| name.to_string_lossy().to_string()).unwrap_or_default();
        let name = azlin_sdt::text::hex(&azul_crypto::hash::sha256_parts(&[what, room.as_bytes(), b"\0", host.as_bytes()])[..8]);
        self.base.join("relay").join(format!("{name}.sock"))
    }

    #[must_use]
    pub fn bridge_key_file(&self) -> PathBuf {
        self.base.join(BRIDGE_KEY)
    }

    #[must_use]
    pub fn link_key_file(&self) -> PathBuf {
        self.base.join("link.key")
    }

    #[must_use]
    pub fn place_file(&self) -> PathBuf {
        self.root.join("place.txt")
    }

    /// The folder holding a site's SQL relay config, statement store, deny list, and audit log.
    #[must_use]
    pub fn relay_dir(&self) -> PathBuf {
        self.root.join("relay")
    }

    /// How the app of the site stands ([`crate::service_state`]).
    #[must_use]
    pub fn app_state_file(&self) -> PathBuf {
        self.state_dir().join("app.txt")
    }

    /// How the jobs of the app of the site stand ([`crate::app_jobs`]).
    #[must_use]
    pub fn jobs_state_file(&self) -> PathBuf {
        self.state_dir().join("jobs.txt")
    }

    /// The preview links that the running proxy has loaded ([`crate::plan::loaded_previews`]).
    #[must_use]
    pub fn loaded_previews_file(&self) -> PathBuf {
        self.state_dir().join("previews.txt")
    }

    /// How the SQL relay of the site stands ([`crate::service_state`]).
    #[must_use]
    pub fn relay_state_file(&self) -> PathBuf {
        self.state_dir().join("relay.txt")
    }

    /// There when an earlier version of the site lived on a database in a file on this server ([`crate::app_database::note_file`]).
    #[must_use]
    pub fn database_file_note(&self) -> PathBuf {
        self.state_dir().join("database-file.txt")
    }

    /// How the sign-in of the site stands, and the mark that it has one ([`crate::visitor::access::mark`]).
    #[must_use]
    pub fn access_state_file(&self) -> PathBuf {
        self.state_dir().join("access.txt")
    }

    /// The socket on which the relay of a site takes the connections of its app: `relay/<digest>.sock` in the folder of the server. A path
    /// of a socket has at most 107 bytes and a host can have 253, so the name is of one length.
    #[must_use]
    pub fn relay_socket(&self, host: &str) -> PathBuf {
        self.socket(b"azl-relay-socket\0", host)
    }

    /// How the server functions of the site stand ([`crate::service_state`]).
    #[must_use]
    pub fn functions_state_file(&self) -> PathBuf {
        self.state_dir().join("functions.txt")
    }

    /// The audit log of the server functions of the site.
    #[must_use]
    pub fn functions_audit_file(&self) -> PathBuf {
        self.root.join("functions").join("audit.jsonl")
    }

    /// The socket through which the functions of a site reach the hosts of their lists, beside [`Store::relay_socket`].
    #[must_use]
    pub fn reach_socket(&self, host: &str) -> PathBuf {
        self.socket(b"azl-reach-socket\0", host)
    }

    /// The socket through which the app of a site sends its mails ([`crate::outside::smtp`]), beside [`Store::relay_socket`].
    #[must_use]
    pub fn mail_socket(&self, host: &str) -> PathBuf {
        self.socket(b"azl-mail-socket\0", host)
    }

    /// The socket through which the app of a site reaches the hosts of its list ([`crate::outside::hosts`]), beside [`Store::relay_socket`].
    #[must_use]
    pub fn hosts_socket(&self, host: &str) -> PathBuf {
        self.socket(b"azl-hosts-socket\0", host)
    }

    /// The hosts that each version of the site reaches now, and the log of the ones that were refused.
    #[must_use]
    pub fn hosts_file(&self) -> PathBuf {
        self.root.join("hosts").join("now.json")
    }

    #[must_use]
    pub fn hosts_log_file(&self) -> PathBuf {
        self.root.join("hosts").join("log.jsonl")
    }

    /// The log of the mails of the site.
    #[must_use]
    pub fn mail_log_file(&self) -> PathBuf {
        self.root.join("mail").join("log.jsonl")
    }

    /// The mails of its previews that went nowhere ([`crate::outside::held`]).
    #[must_use]
    pub(crate) fn mail_held_file(&self) -> PathBuf {
        self.root.join("mail").join("held.json")
    }

    #[must_use]
    pub fn drive_file(&self) -> PathBuf {
        self.root.join("drive.json")
    }

    #[must_use]
    pub fn state_dir(&self) -> PathBuf {
        self.root.join("state")
    }

    #[must_use]
    pub fn status_file(&self) -> PathBuf {
        self.state_dir().join("status.txt")
    }

    /// What the last look at the certificate found.
    #[must_use]
    pub fn certificate_file(&self) -> PathBuf {
        self.state_dir().join("certificate.txt")
    }

    /// The folder of the accounts at the certificate authorities (ACME), one for the whole proxy: `<proxy>/acme/`.
    #[must_use]
    pub fn acme_dir(&self) -> PathBuf {
        self.room.join("acme")
    }

    /// The key of an account (an ES256 key as PKCS#8 PEM, mode 0600) that the owner's computer wrote to every server of a network.
    #[must_use]
    pub fn acme_account_file(&self, account: &AccountName) -> PathBuf {
        crate::acme::key_in(&self.acme_dir(), account.as_str())
    }

    /// The thumbprint of the key of an account (public text, one line): what the answer to a challenge is built with.
    #[must_use]
    pub fn acme_thumbprint_file(&self, account: &AccountName) -> PathBuf {
        self.acme_dir().join(format!("{}.thumbprint", account.as_str()))
    }

    /// The name of the account that a site is kept with: its folder's `acme-account`.
    #[must_use]
    pub fn acme_account_name_file(&self) -> PathBuf {
        self.root.join("acme-account")
    }

    /// What a site asks the authority for: its folder's `acme.txt`. A site that has the file is kept by ACME.
    #[must_use]
    pub fn acme_file(&self) -> PathBuf {
        self.root.join("acme.txt")
    }

    /// What the last tries to get a certificate found: `state/acme.txt`.
    #[must_use]
    pub fn acme_state_file(&self) -> PathBuf {
        self.state_dir().join("acme.txt")
    }

    /// The file that asks for a new certificate now (`azproxy acme-now`): the renewal loop takes it away when it has looked at it.
    #[must_use]
    pub fn acme_now_file(&self) -> PathBuf {
        self.state_dir().join("acme-now")
    }

    /// The file that holds the first try back for a few minutes (`state/acme-hold`): `azproxy cert HOST --acme` puts it in place on every
    /// server of a network before it puts the settings there, and takes it away from each when the settings are on all of them, so that no
    /// authority asks a server that does not answer yet. Its text is the time (seconds since 1970, the server's own clock) it was made.
    #[must_use]
    pub fn acme_hold_file(&self) -> PathBuf {
        self.state_dir().join("acme-hold")
    }

    /// The file that says another server orders the certificate of this site (`azproxy cert --acme --network`): its text is the name of
    /// that server. A site that has no such file is ordered by this server itself.
    #[must_use]
    pub fn acme_orderer_file(&self) -> PathBuf {
        self.root.join("acme-orderer")
    }

    /// The folder of the certificate and its key.
    #[must_use]
    pub fn tls_dir(&self) -> PathBuf {
        self.root.join("tls")
    }

    /// The certificate chain and the private key in one PEM file (mode 0600).
    #[must_use]
    pub fn bundle_file(&self) -> PathBuf {
        self.tls_dir().join("bundle.pem")
    }

    /// The connections that are open, as the listeners last counted them: `connections.txt` in the folder of the proxy, for the store of
    /// a site too.
    #[must_use]
    pub fn connections_file(&self) -> PathBuf {
        self.base.join(CONNECTIONS_FILE)
    }

    /// Live memory pool status written beside `connections.txt` in the folder of the proxy.
    #[must_use]
    pub fn memory_file(&self) -> PathBuf {
        self.base.join(MEMORY_FILE)
    }

    #[must_use]
    pub fn seen_file(&self) -> PathBuf {
        self.state_dir().join("seen.txt")
    }

    #[must_use]
    pub fn publisher_file(&self) -> PathBuf {
        self.state_dir().join("publisher.txt")
    }

    #[must_use]
    pub fn current_file(&self) -> PathBuf {
        self.state_dir().join("current")
    }

    /// The file of the floor: the highest version that this proxy made live for the site. A site of a proxy keeps it beside the
    /// folders of the sites (`sites/.floors/HOST`), so a site that is taken away and made again still has it; a store that is no
    /// site of a proxy keeps it in `state/floor.txt`.
    #[must_use]
    pub fn floor_file(&self) -> PathBuf {
        match self.site_name() {
            Some(host) => self.sites_dir().join(".floors").join(host),
            None => self.state_dir().join("floor.txt"),
        }
    }

    /// The floor of this site: the version below which a file is refused when no live version can be compared with (a proxy whose
    /// live version cannot be read). 0 when this proxy never made a version live.
    ///
    /// # Errors
    ///
    /// A config failure (78) for a file of the floor that is damaged, so that a damaged file does not open the way to an old version.
    pub fn floor(&self) -> Result<u64, Failure> {
        let path = self.floor_file();
        if !path.is_file() {
            return Ok(0);
        }
        let text = Store::read_text(&path)?;
        let mut lines = Lines::new("the floor file", &text, FLOOR_HEADER)?;
        let version = lines.line("version")?;
        lines.end()?;
        version.parse::<u64>().map_err(|_| Failure::config("file-line", format!("{} names {version:?}, which is no version number", path.display())))
    }

    /// Writes the floor: `version` when it is above the floor, or in any case with `exact` (the owner went back to an older version by a
    /// signed record, and the floor goes back with it). The caller holds the lock of the adoption.
    ///
    /// # Errors
    ///
    /// An IO failure (74), or as [`Store::floor`].
    pub fn note_floor(&self, version: u64, exact: bool) -> Result<(), Failure> {
        if !exact && self.floor()? >= version {
            return Ok(());
        }
        perm::write_file(&self.floor_file(), format!("{FLOOR_HEADER}\nversion {version}\n").as_bytes(), 0o600, true)
    }

    /// What the owner wants for the versions of this site: the mode, the rollout and the preview grants ([`crate::plan`]).
    #[must_use]
    pub fn plan_file(&self) -> PathBuf {
        self.state_dir().join("plan.txt")
    }

    fn waits_file(&self) -> PathBuf {
        self.state_dir().join("waits.txt")
    }

    /// The version that the adopter kept back for its database, though the owner lets new versions go live at once.
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn waits(&self) -> Result<Option<String>, Failure> {
        let path = self.waits_file();
        if !path.is_file() {
            return Ok(None);
        }
        Ok(Some(Store::read_text(&path)?.trim().to_string()).filter(|name| !name.is_empty()))
    }

    /// Writes down which version waits so; `None` when none does.
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn note_waits(&self, version: Option<&str>) -> Result<(), Failure> {
        if version.is_none() && self.waits()?.is_none() {
            return Ok(());
        }
        perm::write_file(&self.waits_file(), format!("{}\n", version.unwrap_or_default()).as_bytes(), 0o600, true)
    }

    /// What the visitors of this site met in the last 24 hours, as sums ([`crate::traffic`]).
    #[must_use]
    pub fn traffic_file(&self) -> PathBuf {
        self.state_dir().join("traffic.txt")
    }

    /// What several visitors of this site ask for now, and whether memory answers it ([`crate::kept::asked`]).
    #[must_use]
    pub fn asked_file(&self) -> PathBuf {
        self.state_dir().join("asked.json")
    }

    /// The visitors, requests and pages of each hour and day, of all servers of the network ([`crate::numbers`]).
    #[must_use]
    pub fn numbers_dir(&self) -> PathBuf {
        self.state_dir().join("numbers")
    }

    /// Why this proxy took a new version back by itself ([`crate::autoback`]).
    #[must_use]
    pub fn back_file(&self) -> PathBuf {
        self.state_dir().join("rolledback.txt")
    }

    /// The file that is locked while the plan is changed.
    #[must_use]
    pub fn plan_lock_file(&self) -> PathBuf {
        self.state_dir().join("plan.lock")
    }

    #[must_use]
    pub fn incoming_dir(&self) -> PathBuf {
        self.root.join("incoming")
    }

    #[must_use]
    pub fn versions_dir(&self) -> PathBuf {
        self.root.join("versions")
    }

    /// Makes the folders (mode 0700 where they are new).
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn ensure(&self) -> Result<(), Failure> {
        for dir in [self.root.clone(), self.state_dir(), self.incoming_dir(), self.versions_dir()] {
            perm::make_private_dir(&dir)?;
        }
        Ok(())
    }

    /// Whether the file or folder is there. `Path::exists` says no also when the disk does not answer: then a site whose approval file cannot be looked at
    /// would take versions without an approval.
    ///
    /// # Errors
    ///
    /// A failure of the disk (74).
    pub fn is_there(path: &Path) -> Result<bool, Failure> {
        path.try_exists().map_err(|error| Failure::io(&path.display().to_string(), &error))
    }

    /// Reads a small text file of the store.
    ///
    /// # Errors
    ///
    /// A failure (2 for a file that is not there, 74 for a read error, 78 for a file that is not text).
    pub fn read_text(path: &Path) -> Result<String, Failure> {
        let bytes = perm::read_capped(path, MAX_TEXT_BYTES)?;
        String::from_utf8(bytes).map_err(|_| Failure::config("file-line", format!("{} is not text", path.display())))
    }

    /// The proxy's key.
    ///
    /// # Errors
    ///
    /// A failure when the file is not there (2), is readable by others (78), or is no key file (78).
    pub fn bridge_key(&self) -> Result<BridgeKey, Failure> {
        let path = self.bridge_key_file();
        let bytes = perm::read_capped(&path, MAX_KEY_FILE_BYTES as u64)?;
        perm::check_private(&path, "it holds the key of the proxy")?;
        let text = String::from_utf8(bytes).map_err(|_| Failure::config("file-line", format!("{} is not text", path.display())))?;
        BridgeKey::from_text(&text).map_err(|error| Failure::config("bridge-key", format!("{}: {}", path.display(), error.detail)))
    }

    /// The public key of this proxy as it announces it (`BridgeKey::announced_public`): what names the proxy, and what the
    /// fingerprint of a record is made from.
    ///
    /// # Errors
    ///
    /// As [`Store::bridge_key`].
    pub fn bridge_public(&self) -> Result<Vec<u8>, Failure> {
        self.bridge_key()?.announced_public().map_err(|error| Failure::config("bridge-key", error.detail))
    }

    /// The key with which this server says on a link to another one who it is; it is made the first time. The signed list names its id, which the
    /// owner's computer has from [`crate::commands::keygen`].
    ///
    /// # Errors
    ///
    /// A failure when the key cannot be made (1) or written (74), is readable by others (78), or is no key file (78).
    pub fn link_key(&self) -> Result<SigningKeys, Failure> {
        let path = self.link_key_file();
        if !path.is_file() {
            let (_, keys) = sig_keygen(azlin_mesh::SUITE, &mut OsRng).map_err(|error| Failure::new(exit::FAILED, "entropy", format!("the key for the links could not be made: {error:?}")))?;
            match perm::write_file(&path, records::seed_text(LINK_KEY_HEADER, &keys).as_bytes(), 0o600, false) {
                Ok(()) => {}
                // Another process was faster: its key counts.
                Err(failure) if failure.code == "exists" => {}
                Err(failure) => return Err(failure),
            }
        }
        let bytes = zeroize::Zeroizing::new(perm::read_capped(&path, MAX_KEY_FILE_BYTES as u64)?);
        perm::check_private(&path, "it holds the key with which this server speaks to the others")?;
        let text = std::str::from_utf8(&bytes).map_err(|_| Failure::config("file-line", format!("{} is not text", path.display())))?;
        records::seed_from_text(LINK_KEY_HEADER, text).map_err(|refusal| Failure::config("link-key", format!("{}: {}", path.display(), refusal.text)))
    }

    /// Makes a new key for the links in place of the one that is there. A server that was taken out of a network comes back with it: the list of that network
    /// names the old one as removed for ever.
    ///
    /// # Errors
    ///
    /// A failure when the key cannot be made (1) or written (74).
    pub fn new_link_key(&self) -> Result<SigningKeys, Failure> {
        let (_, keys) = sig_keygen(azlin_mesh::SUITE, &mut OsRng).map_err(|error| Failure::new(exit::FAILED, "entropy", format!("the key for the links could not be made: {error:?}")))?;
        perm::write_file(&self.link_key_file(), records::seed_text(LINK_KEY_HEADER, &keys).as_bytes(), 0o600, true)?;
        self.link_key()
    }

    /// The place this proxy follows.
    ///
    /// # Errors
    ///
    /// A failure when `place.txt` is not there (2: nothing is connected yet) or is not a place file (78).
    pub fn place(&self) -> Result<Place, Failure> {
        let path = self.place_file();
        if !path.is_file() {
            return Err(Failure::new(2, "not-connected", format!("{} is not there: nothing is connected to this site. Run: azproxy follow LINK --site HOST (or, for a test, azproxy connect PLACE-FILE --site HOST)", path.display())));
        }
        Place::parse(&Store::read_text(&path)?)
    }

    /// The folder of the live version, `None` while there is none.
    ///
    /// # Errors
    ///
    /// A config failure (78) for a `current` file that is damaged.
    pub fn current(&self) -> Result<Option<PathBuf>, Failure> {
        let path = self.current_file();
        if !path.is_file() {
            return Ok(None);
        }
        let text = Store::read_text(&path)?;
        let mut lines = Lines::new("the current file", &text, CURRENT_HEADER)?;
        let name = lines.line("dir")?;
        lines.end()?;
        if !is_version_name(name) {
            return Err(Failure::config("file-line", format!("{} names {name:?}, which is no version folder", path.display())));
        }
        let dir = self.versions_dir().join(name);
        Ok(dir.is_dir().then_some(dir))
    }

    /// Makes the version in the folder `name` the live one. The file is written beside and renamed, so a
    /// reader sees the old name or the new one.
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn set_current(&self, name: &str) -> Result<(), Failure> {
        crate::app_database::note_file(self)?;
        perm::write_file(&self.current_file(), format!("{CURRENT_HEADER}\ndir {name}\n").as_bytes(), 0o600, true)
    }

    /// The decoded versions, oldest first.
    #[must_use]
    pub fn versions(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.versions_dir()).into_iter().flatten().flatten().filter_map(|entry| entry.file_name().into_string().ok()).filter(|name| is_version_name(name)).collect();
        names.sort();
        names
    }

    /// The folder of the decoded version with this root, `None` when there is none.
    #[must_use]
    pub fn version_dir(&self, root: &[u8; 32]) -> Option<PathBuf> {
        let tail = format!("-{}", hex(root));
        self.versions().into_iter().find(|name| name.ends_with(&tail)).map(|name| self.versions_dir().join(name))
    }

    /// The number of the decoded version with this root, `None` when there is none.
    #[must_use]
    pub fn version_number(&self, root: &[u8; 32]) -> Option<u64> {
        let dir = self.version_dir(root)?;
        dir.file_name()?.to_str()?.split_once('-')?.0.parse().ok()
    }

    /// Removes the versions past the newest `keep`, never the live one, never the one that visitors get from the server that runs (it may
    /// still make the pages of the live one) and never the one `state/current` names (another process may have put that one in place), never one that the plan of the site names (the two versions of a rollout and
    /// the ones a preview shows), and every half-decoded folder that is older than [`PARTIAL_GRACE`]
    /// (what a run that stopped left; a younger one may be a decode that is still running in another process). Only
    /// folders of this store's `versions` are touched.
    pub fn prune(&self, keep: usize, live: &str) {
        self.prune_with(keep, live, PARTIAL_GRACE);
    }

    /// [`Store::prune`] with the age a half-decoded folder must have to be removed.
    pub fn prune_with(&self, keep: usize, live: &str, grace: Duration) {
        let named = self.current().ok().flatten().and_then(|dir| dir.file_name().map(|name| name.to_string_lossy().to_string()));
        // A plan that cannot be read may name any version: none is removed then.
        let planned: Option<Vec<String>> = crate::plan::Plan::load(self).ok().map(|plan| plan.roots().iter().map(|root| format!("-{}", hex(root))).collect());
        let served = crate::serving::read(self).filter(|_| crate::serving::held(self));
        // What a deploy key put beside the site takes none of the places of the versions that the site goes back to: it stays as long as it is needed.
        let (beside, names): (Vec<String>, Vec<String>) = self.versions().into_iter().partition(|name| crate::deploykey::take::is_beside(&self.versions_dir().join(name)));
        let surplus = if planned.is_some() { names.len().saturating_sub(keep.max(1)) } else { 0 };
        let beside = if planned.is_some() { beside } else { Vec::new() };
        let mut planned = planned.unwrap_or_default();
        // The open previews of the deploy keys, and what waits for a person.
        planned.extend(crate::deploykey::take::needed(self).iter().map(|root| format!("-{}", hex(root))));
        for name in names.iter().take(surplus).chain(&beside).filter(|name| name.as_str() != live && !served.is_some_and(|served| name.split('-').next().and_then(|number| number.parse().ok()) == Some(served)) && Some(name.as_str()) != named.as_deref() && !planned.iter().any(|tail| name.ends_with(tail.as_str()))) {
            let _ = fs::remove_dir_all(self.versions_dir().join(name));
        }
        for entry in fs::read_dir(self.versions_dir()).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let age = entry.metadata().and_then(|meta| meta.modified()).ok().and_then(|time| time.elapsed().ok());
            let old_enough = age.is_some_and(|age| age >= grace);
            // The age is the time of the last change of the folder itself, which does not move while the files in its `f` folder are written:
            // a decode that takes longer than the grace is not cut under its own writer while its process is running.
            let running = partial_process(&name).is_some_and(|pid| !matches!(crate::lock::process(pid), crate::lock::Process::Gone)) && age.is_some_and(|age| age < PARTIAL_ALIVE_GRACE);
            if old_enough && !running && name.ends_with(".partial") {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
}

/// The number of the process in the name of a half-decoded folder (`<version>.<pid>-<thread>.partial`), `None` for a name without one.
fn partial_process(name: &str) -> Option<u32> {
    let (_, tail) = name.strip_suffix(".partial")?.rsplit_once('.')?;
    tail.split('-').next()?.parse().ok()
}

/// Whether the proxy has room for the site `host`: a site that has its folder already always has. A new one is refused
/// when the proxy has as many sites as the setting `sites` allows.
///
/// # Errors
///
/// A refusal (2) that names the setting and the sites there are.
pub fn room_for(proxy: &Store, host: &str, limits: &Limits) -> Result<(), Failure> {
    let mut names = proxy.site_names();
    // A copy of the network from before is served too.
    let of_before = served::Served::look(proxy).map(|served| served.that_answer()).unwrap_or_default();
    names.extend(of_before.iter().map(|old| old.host().to_string()));
    names.sort();
    names.dedup();
    if names.iter().any(|name| name == host) || names.len() < limits.sites {
        return Ok(());
    }
    Err(Failure::new(
        exit::REFUSED,
        "sites-full",
        format!("this proxy serves {} sites already ({}) and the most is {} (setting sites): take a site away first, or raise sites", names.len(), names.join(", "), limits.sites),
    ))
}

/// The site a command works on: the one that was named, or the only one the proxy has. A site that is named and has
/// no folder yet is made when `create` is set (and there is room for it); otherwise it is an error.
///
/// # Errors
///
/// A usage failure (64) for a name that is no host name, for no site and none named, for several and none named, and
/// for a name that is no site when `create` is not set; the refusal of [`room_for`].
pub fn pick_site(proxy: &Store, named: Option<&str>, create: bool, limits: &Limits) -> Result<Store, Failure> {
    let names = proxy.site_names();
    match named {
        Some(host) if create => {
            room_for(proxy, host, limits)?;
            proxy.ensure_site(host)
        }
        Some(host) if names.iter().any(|name| name == host) => proxy.site(host),
        Some(host) => Err(Failure::usage(format!("this proxy has no site {host}{}", list_of(&names)))),
        None => match names.as_slice() {
            [only] => proxy.site(only),
            [] => Err(Failure::usage("this proxy has no site yet: name the host of the first one with --site HOST (for example --site pages.example.org)")),
            many => Err(Failure::usage(format!("this proxy has {} sites ({}): say which with --site HOST", many.len(), many.join(", ")))),
        },
    }
}

fn list_of(names: &[String]) -> String {
    if names.is_empty() {
        " and no site at all yet".to_string()
    } else {
        format!(" (it has: {})", names.join(", "))
    }
}

pub mod rooms;
pub mod served;

#[cfg(test)]
#[path = "store_test.rs"]
mod tests;
