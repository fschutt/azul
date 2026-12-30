//! What the owner's computer keeps: one record for each proxy it installed (where it is, how to sign in,
//! its public key) and the owner's own key. AzDrive reads the same files for `/deploy`.
//!
//! ```text
//! <home>/proxies/<name>   a record, text, mode 0600
//! <home>/known_hosts      the host keys that were confirmed (the SSH layer of the Workspace app)
//! <home>/owner.key        the owner's keys (mode 0600), only on a computer without a keyring: made when the
//!                         first page is packaged (with a keyring they are an entry of it, see `keychain`)
//! <home>/sites/<name>     the id of the site that a proxy serves (the same in every version of it)
//! <home>/networks/<name>  a network: its epoch and the proxies in it (`azproxy network`; AzWorkspace reads and writes it
//!                         through this library; the `/deploy` of AzDrive does not read it, it puts a page on one proxy)
//! <home>/network-sites/<name>@<host>
//!                         the id of the site of that host in that network
//! <home>/rooms/<id>/       what this computer said last to one network, by the id of the network ([`NetworkNotes`]): the texts about its sites, the pauses,
//!                         the name in DNS, the alerts, and which servers came into it with files
//! <home>/places/<name>  where a proxy is declared to be: latitude, longitude and a label (`position`; `install --location`)
//! <home>/builds/<host>.txt, <host>.sdt
//!                         the builds of a site that this computer made (`builds`), and the newest file of `deploy`
//! <home>/folders/<host>.txt
//!                         the folder, the network and the mode a site was deployed with (`folders`)
//! <home>/servers/<name>   a server as AzWorkspace keeps it: login, ssh port, host key, a reference to the ssh key (`servers`).
//!                         AzWorkspace writes it, this program reads it (`install --server NAME`)
//! <home>/lock             who is writing now (`lock`): the networks, the records of the proxies, the servers and the host keys
//!                         are written by one program at a time
//! ```
//!
//! `<home>` is `$AZPROXY_HOME` when it is set, else `$XDG_CONFIG_HOME/azproxy`, else `~/.config/azproxy`. AzWorkspace asks
//! [`Home`] for the folder and does not make a rule of its own, so there is one home on a computer.

use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::{
    network::Network,
    text::{hex, unhex},
    Kind, SdtError,
};

use crate::{
    keychain::{Held, Keychain},
    lock::{self, HomeLock},
    position::Position,
    servers::ServerEntry,
    strict::Lines,
    unit::{Instance, Mode},
};

// The names and the folder of the records are the ones AzDrive reads too (`azlin_sdt::proxy`).
pub use azlin_sdt::proxy::{home_dir, RECORD_HEADER, SITE_HEADER};

// The one rule for the name of a network and of a server: the signed list of a network holds these names, and refuses any other.
pub use azlin_mesh::valid_name;

/// The most characters that [`valid_name`] takes.
pub const NAME_MAX: usize = 64;
/// The rule of [`valid_name`] for a sentence: `"_x" cannot name a network: use ...`.
pub const NAME_RULE: &str = "use 1 to 64 letters, digits, . _ - and begin with a letter or a digit";

/// The failure for an error of the shared reader of these files: a name that is none is a usage failure, a file that is
/// damaged a config failure, the disk 74.
/// A change of a network asks its servers, so its turn lasts longer than one write: this many times the wait for the lock of the folder (3 minutes).
const TURN_WAITS: u32 = 36;

pub(crate) fn proxy_failure(error: &SdtError) -> Failure {
    match (error.kind, error.code) {
        (_, "sdt-name" | "sdt-site-name") => Failure::usage(error.detail.clone()),
        (_, "sdt-site-file") => Failure::config("site-id", error.detail.clone()),
        (_, "sdt-no-network") => Failure::new(exit::REFUSED, "unknown-network", error.detail.clone()),
        (_, "sdt-network-full" | "sdt-network-epoch") => Failure::new(exit::REFUSED, error.code, error.detail.clone()),
        (_, "sdt-record") => Failure::config("record-bad", error.detail.clone()),
        (Kind::Io, _) => Failure::new(exit::IO, "io", error.detail.clone()),
        (_, "sdt-rng") => Failure::new(exit::FAILED, "entropy", "the random source of this computer did not answer"),
        _ => Failure::new(exit::FAILED, error.code, error.detail.clone()),
    }
}

/// `user@host` as two parts.
///
/// # Errors
///
/// A usage failure (64) for a login that is not `user@host` of plain characters.
pub fn split_login(login: &str) -> Result<(&str, &str), Failure> {
    match azlin_sdt::proxy::split_login(login) {
        Some(parts) => Ok(parts),
        None => Err(Failure::usage(format!("{login:?} is not USER@HOST (letters, digits, . _ - only; an IPv6 address is not read by this version)"))),
    }
}

/// One installed proxy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProxyRecord {
    pub name: String,
    /// `user@host`.
    pub login: String,
    pub ssh_port: u16,
    pub key: PathBuf,
    pub bind: String,
    pub port: u16,
    /// The public key of the proxy: what names it in a record and a certificate account (32 bytes for suite 1, 1,665 for suite 3).
    pub bridge_public: Vec<u8>,
    /// The id under which the other servers of a network know it ([`crate::store::Store::link_key`]).
    pub link: azlin_mesh::Id,
    /// The program version on the server.
    pub version: String,
    /// What the proxy follows, once it is connected: an object of a drive, or the address of a public link.
    pub object: Option<String>,
    /// The drive that object is in (`azlin_sdt::proxy::bucket_drive`, `folder_drive`), when the proxy follows a drive. A program
    /// that puts a file there compares it with its own drives, so a file never goes to a drive that only has the same name.
    pub drive: Option<String>,
    /// The public key that must sign what the proxy takes, when the owner pinned it.
    pub publisher: Option<[u8; 32]>,
    /// The instance of the proxy on its server, when it is not the first one there (`install --instance`).
    pub instance: Option<String>,
    /// The port of the server's redirect listener, where its peers ask for the proxy list and the versions, when it is not 80.
    pub peer_port: Option<u16>,
    /// How the proxy is installed on its server (`install --mode`); the line `mode user` for a service of the user.
    pub mode: Mode,
}

impl ProxyRecord {
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut text = format!(
            "{RECORD_HEADER}\nlogin {}\nssh-port {}\nkey {}\nbind {}\nport {}\nbridge-public {}\nversion {}\n",
            self.login,
            self.ssh_port,
            self.key.display(),
            self.bind,
            self.port,
            hex(&self.bridge_public),
            self.version.chars().filter(|c| !c.is_control()).collect::<String>().replace(' ', "_"),
        );
        text.push_str(&format!("link {}\n", self.link));
        if let Some(object) = &self.object {
            text.push_str(&format!("object {object}\n"));
        }
        if let Some(drive) = &self.drive {
            text.push_str(&format!("drive {drive}\n"));
        }
        if let Some(publisher) = &self.publisher {
            text.push_str(&format!("publisher {}\n", hex(publisher)));
        }
        if let Some(instance) = &self.instance {
            text.push_str(&format!("instance {instance}\n"));
        }
        if let Some(port) = self.peer_port {
            text.push_str(&format!("peer-port {port}\n"));
        }
        if self.mode != Mode::System {
            text.push_str(&format!("mode {}\n", self.mode.word()));
        }
        text
    }

    /// # Errors
    ///
    /// A config failure (78) for a record that is not exactly this shape.
    pub fn parse(name: &str, text: &str) -> Result<ProxyRecord, Failure> {
        let mut lines = Lines::new("a proxy record", text, RECORD_HEADER)?;
        let bad = |what: &str| Failure::config("record-bad", format!("the record of proxy {name:?} has a bad {what}"));
        let login = lines.line("login")?.to_string();
        split_login(&login).map_err(|_| bad("login"))?;
        let ssh_port: u16 = lines.line("ssh-port")?.parse().ok().filter(|port| *port != 0).ok_or_else(|| bad("ssh-port"))?;
        let key = PathBuf::from(lines.line("key")?);
        if crate::sshkey::store_name(&key).is_some_and(|name| !crate::sshkey::valid_store_name(name)) {
            return Err(bad("key"));
        }
        let bind = lines.line("bind")?.to_string();
        if !azlin_sdt::proxy::valid_bind(&bind) {
            return Err(bad("bind"));
        }
        let port: u16 = lines.line("port")?.parse().ok().filter(|port| *port != 0).ok_or_else(|| bad("port"))?;
        let bridge_public = azlin_sdt::keys::public_from_text(lines.line("bridge-public")?).map_err(|_| bad("bridge-public"))?;
        let version = lines.line("version")?.to_string();
        let link = azlin_mesh::Id::parse(lines.line("link")?).ok_or_else(|| bad("link"))?;
        let object = lines.optional("object")?.map(str::to_string);
        if let Some(object) = &object {
            // What the proxy follows: a name in a drive, or the address of a public link.
            if object.starts_with("https://") || object.starts_with("http://") {
                crate::link::PublicLink::parse_endpoint(object).map_err(|why| Failure::config("record-bad", format!("the object {object:?} is not a link of a page: {why}")))?;
            } else {
                crate::place::check_object(object)?;
            }
        }
        let drive = lines.optional("drive")?.map(|text| if azlin_sdt::proxy::valid_drive(text) { Ok(text.to_string()) } else { Err(bad("drive")) }).transpose()?;
        let publisher = lines.optional("publisher")?.map(|text| unhex::<32>(text).ok_or_else(|| bad("publisher"))).transpose()?;
        let instance = lines.optional("instance")?.map(|text| if azlin_sdt::proxy::valid_instance(text) { Ok(text.to_string()) } else { Err(bad("instance")) }).transpose()?;
        let peer_port = lines.optional("peer-port")?.map(|text| text.parse::<u16>().ok().filter(|port| *port != 0 && *port != 80).ok_or_else(|| bad("peer-port"))).transpose()?;
        // The default mode has no line, so a record of a service of the system reads the same in an older program.
        let mode = lines.optional("mode")?.map(|text| Mode::parse(text).filter(|mode| *mode != Mode::System).ok_or_else(|| bad("mode"))).transpose()?.unwrap_or_default();
        lines.end()?;
        Ok(ProxyRecord { name: name.to_string(), login, ssh_port, key, bind, port, bridge_public, link, version, object, drive, publisher, instance, peer_port, mode })
    }

    /// The instance of the proxy on its server: the names of its service, its user, its folder and its settings, and the
    /// paths for its mode.
    ///
    /// # Errors
    ///
    /// A usage failure (64) for an instance name that is none (a record that was changed by hand).
    pub fn server(&self) -> Result<Instance, Failure> {
        Instance::new(self.instance.as_deref()).map(|instance| instance.in_mode(self.mode))
    }

    /// The address the proxy answers on from outside, as `host:port`.
    #[must_use]
    pub fn address(&self) -> String {
        let host = self.login.split_once('@').map_or("", |(_, host)| host);
        format!("{host}:{}", self.port)
    }
}

/// What this computer keeps about one network: `rooms/ID/`. The folder has the id of the network and not its name. Example: the owner deletes `main` and founds a
/// new `main`. A pause or a removal that he said for the first one says nothing about the second.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkNotes {
    home: PathBuf,
    dir: PathBuf,
}

impl NetworkNotes {
    /// The folders that hold a file for each host.
    pub(crate) const OF_HOSTS: [&'static str; 2] = ["network-sites", "pauses"];
    /// The files of the network as a whole.
    pub(crate) const OF_NETWORK: [&'static str; 2] = ["dns", "came"];

    #[must_use]
    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    /// The text about the site `host` that was signed last ([`crate::netsite`]).
    #[must_use]
    pub fn site_file(&self, host: &str) -> PathBuf {
        self.dir.join("network-sites").join(format!("{host}.txt"))
    }

    /// The word about the site `host` that was signed last: it is paused, or goes on ([`crate::pause`]).
    #[must_use]
    pub fn pause_file(&self, host: &str) -> PathBuf {
        self.dir.join("pauses").join(format!("{host}.txt"))
    }

    /// The name of the network in DNS ([`crate::steer`]).
    #[must_use]
    pub fn dns_file(&self) -> PathBuf {
        self.dir.join("dns")
    }

    /// The servers that came into the network with files of a site ([`crate::serverlist::note_came`]).
    #[must_use]
    pub fn came_file(&self) -> PathBuf {
        self.dir.join("came")
    }

    /// The alerts of the network ([`crate::alert`]).
    #[must_use]
    pub fn watch_dir(&self) -> PathBuf {
        self.dir.join("watch")
    }

    /// Writes a file of these notes, and makes its folders.
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn write(&self, file: &Path, bytes: &[u8]) -> Result<(), Failure> {
        for folder in [self.home.join("rooms"), self.dir.clone()].iter().map(PathBuf::as_path).chain(file.parent()) {
            perm::make_private_dir(folder)?;
        }
        perm::write_file(file, bytes, 0o600, true)
    }
}

/// The owner's folder.
#[derive(Clone, Debug)]
pub struct Home {
    dir: PathBuf,
    keychain: Keychain,
    /// How this program names itself to one that finds the lock held (`azproxy 0.1.0`; AzWorkspace says its own).
    program: String,
    /// How long a write waits for the lock.
    lock_wait: Duration,
}

impl Home {
    #[must_use]
    pub fn new(dir: impl Into<PathBuf>) -> Home {
        Home { dir: dir.into(), keychain: Keychain::files(), program: lock::OWN_NAME.to_string(), lock_wait: lock::WAIT }
    }

    /// This folder, written by the program `program` (a line such as `AzWorkspace 0.1.0`): the name that a program that finds the
    /// lock held says.
    #[must_use]
    pub fn with_program(mut self, program: &str) -> Home {
        self.program = program.to_string();
        self
    }

    /// This folder, with another time to wait for the lock than the 5 seconds of [`lock::WAIT`].
    #[must_use]
    pub fn with_lock_wait(mut self, wait: Duration) -> Home {
        self.lock_wait = wait;
        self
    }

    /// Takes the lock of the folder: one writer at a time ([`crate::lock`]). A function of this type that writes takes it for the
    /// one write; a program that writes the files itself takes it first and drops it after.
    ///
    /// # Errors
    ///
    /// A failure (75, `home-in-use`) when a living process holds it for longer than the wait, (74) for the disk.
    pub fn lock(&self) -> Result<HomeLock, Failure> {
        lock::acquire(&self.dir, &self.program, self.lock_wait)
    }

    /// This folder with the keychain that holds the owner's keys.
    #[must_use]
    pub fn with_keychain(mut self, keychain: Keychain) -> Home {
        self.keychain = keychain;
        self
    }

    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    #[must_use]
    pub fn proxies_dir(&self) -> PathBuf {
        self.dir.join("proxies")
    }

    #[must_use]
    pub fn known_hosts(&self) -> PathBuf {
        self.dir.join("known_hosts")
    }

    #[must_use]
    pub fn control_key_file(&self) -> PathBuf {
        self.dir.join("control.key")
    }

    /// The list of the builds of one site that this computer made ([`crate::builds`]).
    #[must_use]
    pub fn builds_file(&self, host: &str) -> PathBuf {
        self.dir.join("builds").join(format!("{host}.txt"))
    }

    /// The folder that was deployed for one site, and its network ([`crate::folders`]).
    #[must_use]
    pub fn folder_file(&self, host: &str) -> PathBuf {
        self.dir.join("folders").join(format!("{host}.txt"))
    }

    /// The file `azproxy deploy` keeps for a site when it is not told where to put it: the newest build of the site, as a `.sdt`
    /// file that every proxy of the network takes.
    #[must_use]
    pub fn build_file(&self, host: &str) -> PathBuf {
        self.dir.join("builds").join(format!("{host}.sdt"))
    }

    /// The file of the counters this computer issued for the proxy with this fingerprint.
    #[must_use]
    pub fn issued_file(&self, proxy: &str) -> PathBuf {
        self.dir.join("issued").join(format!("{proxy}.txt"))
    }

    /// The control key that signs records, from the keyring of this computer when it has one, else from the file `control.key`
    /// ([`crate::keychain`]).
    ///
    /// # Errors
    ///
    /// As [`Keychain::control_keys`].
    pub fn control_keys(&self, create: bool) -> Result<crate::keychain::HeldControl, Failure> {
        self.keychain.control_keys(self, create)
    }

    #[must_use]
    pub fn owner_key_file(&self) -> PathBuf {
        self.dir.join("owner.key")
    }

    #[must_use]
    pub fn sites_dir(&self) -> PathBuf {
        self.dir.join("sites")
    }

    /// What this computer keeps about the network with the id `id`. [`crate::serverlist::notes`] goes by the name of a network.
    #[must_use]
    pub fn notes_of(&self, id: &crate::serverlist::Origin) -> NetworkNotes {
        NetworkNotes { home: self.dir.clone(), dir: self.dir.join("rooms").join(hex(id)) }
    }

    #[must_use]
    pub fn networks_dir(&self) -> PathBuf {
        self.dir.join("networks")
    }

    /// The names of the networks, sorted.
    #[must_use]
    pub fn network_names(&self) -> Vec<String> {
        azlin_sdt::network::networks(&self.dir)
    }

    /// The network `name`.
    ///
    /// # Errors
    ///
    /// A failure (2) when there is no such network, with what to run; (78) for a file that is damaged; (74) for the disk.
    pub fn network(&self, name: &str) -> Result<Network, Failure> {
        azlin_sdt::network::load_network(&self.dir, name).map_err(|error| proxy_failure(&error))
    }

    /// Reads the network `name`, changes it and writes it, all of it under the lock of the folder: what another program wrote just before is in it.
    /// Gives it as it is now, with what `change` gave.
    ///
    /// # Errors
    ///
    /// As [`Home::network`] and [`Home::save_network`], and what `change` says; then the file stays as it was.
    pub fn change_network<T>(&self, name: &str, change: impl FnOnce(&mut Network) -> Result<T, Failure>) -> Result<(Network, T), Failure> {
        let lock = self.lock()?;
        let before = self.network(name)?;
        let mut network = before.clone();
        let done = change(&mut network)?;
        if network != before {
            self.write_network(&lock, &network)?;
        }
        Ok((network, done))
    }

    /// Makes the network `network`, and gives `false` when there is one of that name.
    ///
    /// # Errors
    ///
    /// As [`Home::save_network`].
    pub fn make_network(&self, network: &Network) -> Result<bool, Failure> {
        let lock = self.lock()?;
        if self.networks_dir().join(&network.name).exists() {
            return Ok(false);
        }
        self.write_network(&lock, network).map(|()| true)
    }

    /// Takes away the network `name`, which has no member.
    ///
    /// # Errors
    ///
    /// (2, `network-not-empty`) when it has one by now, as [`Home::network`], and (74) for the disk.
    pub fn delete_network(&self, name: &str) -> Result<(), Failure> {
        let _lock = self.lock()?;
        let network = self.network(name)?;
        if !network.members.is_empty() {
            return Err(Failure::new(exit::REFUSED, "network-not-empty", format!("the network {name} has servers: {}", network.members.join(", "))));
        }
        let file = self.networks_dir().join(name);
        fs::remove_file(&file).map_err(|error| Failure::io(&file.display().to_string(), &error))
    }

    /// Whose turn it is to change the network `name` and its signed list. Whoever changes one asks its servers first, which takes a while; another program that
    /// did the same meanwhile would sign a list from what was there before, and take back what the first one did. Held by [`crate::serverlist::CaughtUp`].
    ///
    /// # Errors
    ///
    /// (75) when another program still has it after some minutes, with its name.
    pub fn turn(&self, name: &str) -> Result<HomeLock, Failure> {
        if !valid_name(name) {
            return Err(Failure::usage(format!("{name:?} cannot name a network: {NAME_RULE}")));
        }
        lock::turn(&self.dir, lock::Thing::Network(name), &self.program, self.lock_wait * TURN_WAITS)
    }

    /// Writes (or replaces) a network.
    ///
    /// # Errors
    ///
    /// A usage failure (64) for a name that cannot be one, (78) for a network that could not be read back (members that are not in
    /// order, or too many), an IO failure (74).
    pub fn save_network(&self, network: &Network) -> Result<(), Failure> {
        self.write_network(&self.lock()?, network)
    }

    /// `_lock` is the proof that no other program writes now.
    fn write_network(&self, _lock: &HomeLock, network: &Network) -> Result<(), Failure> {
        if !valid_name(&network.name) {
            return Err(Failure::usage(format!("{:?} cannot name a network: {NAME_RULE}", network.name)));
        }
        // what cannot be read back would take the network away from every command
        azlin_sdt::network::read_network(&network.name, &network.to_text()).map_err(|error| proxy_failure(&error))?;
        perm::make_private_dir(&self.networks_dir())?;
        perm::write_file(&self.networks_dir().join(&network.name), network.to_text().as_bytes(), 0o600, true)
    }

    /// The id of the site `site` of the network `network`: made at the first page that is packaged for it and kept, so that
    /// every version is of one site on every proxy of the network.
    ///
    /// # Errors
    ///
    /// A usage failure (64) for a name that cannot be one or a site that is no host name, (78) for a file that is damaged,
    /// (74) for the disk.
    pub fn network_site_id(&self, network: &str, site: &str, rng: &mut dyn azul_crypto::Rng) -> Result<[u8; 16], Failure> {
        azlin_sdt::network::network_site_id(&self.dir, network, site, rng).map_err(|error| proxy_failure(&error))
    }

    /// The id of the site the proxy `name` serves (the site `site`, when the proxy has more than one): made at the first
    /// page that is packaged for it and kept, so that every version is of one site. Every site has an id of its own.
    ///
    /// # Errors
    ///
    /// A usage failure (64) for a name that cannot be one or a site that is no host name, (78) for a file that is damaged,
    /// (74) for the disk.
    pub fn site_id(&self, name: &str, site: Option<&str>, rng: &mut dyn azul_crypto::Rng) -> Result<[u8; 16], Failure> {
        azlin_sdt::proxy::site_id(&self.dir, name, site, rng).map_err(|error| proxy_failure(&error))
    }

    /// Writes (or replaces) a record.
    ///
    /// # Errors
    ///
    /// A usage failure (64) for a name that cannot be one, an IO failure (74).
    pub fn save_record(&self, record: &ProxyRecord) -> Result<(), Failure> {
        if !valid_name(&record.name) {
            return Err(Failure::usage(format!("{:?} cannot name a proxy: {NAME_RULE}", record.name)));
        }
        let _lock = self.lock()?;
        perm::make_private_dir(&self.proxies_dir())?;
        perm::write_file(&self.proxies_dir().join(&record.name), record.to_text().as_bytes(), 0o600, true)
    }

    /// The record of `name`.
    ///
    /// # Errors
    ///
    /// A failure (2) when there is no such proxy, with what to run; (78) for a record that is damaged.
    pub fn record(&self, name: &str) -> Result<ProxyRecord, Failure> {
        let unknown = || Failure::new(exit::REFUSED, "unknown-proxy", format!("there is no proxy {name:?} on this computer. Install one: azproxy install USER@HOST --key FILE --name {name}"));
        if !valid_name(name) {
            return Err(unknown());
        }
        let path = self.proxies_dir().join(name);
        if !path.is_file() {
            return Err(unknown());
        }
        let bytes = perm::read_capped(&path, crate::strict::MAX_BYTES as u64)?;
        let text = String::from_utf8(bytes).map_err(|_| Failure::config("record-bad", format!("{} is not text", path.display())))?;
        ProxyRecord::parse(name, &text)
    }

    /// Takes the record of `name` out of the list of the proxies: it is moved to `removed-proxies/NAME-TIME`, so that nothing is
    /// deleted and the record can be put back by moving the file.
    ///
    /// # Errors
    ///
    /// A failure (2) when there is no such proxy, (74) for the disk.
    pub fn retire_record(&self, name: &str, now: u64) -> Result<PathBuf, Failure> {
        let from = self.proxies_dir().join(name);
        if !valid_name(name) || !from.is_file() {
            return Err(Failure::new(exit::REFUSED, "unknown-proxy", format!("there is no proxy {name:?} on this computer. See the proxies: azproxy list")));
        }
        let _lock = self.lock()?;
        let dir = self.dir.join("removed-proxies");
        perm::make_private_dir(&dir)?;
        let to = dir.join(format!("{name}-{now}"));
        fs::rename(&from, &to).map_err(|error| Failure::io(&to.display().to_string(), &error))?;
        let place = self.places_dir().join(name);
        if place.is_file() {
            let kept = dir.join(format!("{name}-{now}.place"));
            fs::rename(&place, &kept).map_err(|error| Failure::io(&kept.display().to_string(), &error))?;
        }
        Ok(to)
    }

    /// The last record of `name` that was taken out ([`Home::retire_record`]).
    #[must_use]
    pub fn removed_record(&self, name: &str) -> Option<ProxyRecord> {
        let files = fs::read_dir(self.dir.join("removed-proxies")).into_iter().flatten().flatten();
        let time = |file: &fs::DirEntry| file.file_name().to_str()?.strip_prefix(name)?.strip_prefix('-').filter(|time| time.bytes().all(|b| b.is_ascii_digit()))?.parse::<u64>().ok();
        let (_, path) = files.filter_map(|file| Some((time(&file)?, file.path()))).max()?;
        let text = String::from_utf8(perm::read_capped(&path, crate::strict::MAX_BYTES as u64).ok()?).ok()?;
        ProxyRecord::parse(name, &text).ok()
    }

    /// The records of the proxies that were taken out ([`Home::retire_record`]). One that cannot be read is not among them.
    #[must_use]
    pub fn removed_records(&self) -> Vec<ProxyRecord> {
        let files = fs::read_dir(self.dir.join("removed-proxies")).into_iter().flatten().flatten();
        let texts = files.filter_map(|file| Some((file.file_name().into_string().ok()?, String::from_utf8(perm::read_capped(&file.path(), crate::strict::MAX_BYTES as u64).ok()?).ok()?)));
        texts.filter_map(|(name, text)| ProxyRecord::parse(&name, &text).ok()).collect()
    }

    /// The folder of the places that proxies are declared to be at ([`crate::position`]), one file for each.
    #[must_use]
    pub fn places_dir(&self) -> PathBuf {
        self.dir.join("places")
    }

    /// Writes (or replaces) the place of the proxy `name`.
    ///
    /// # Errors
    ///
    /// A usage failure (64) for a name that cannot be a proxy, an IO failure (74).
    pub fn save_place(&self, name: &str, place: &Position) -> Result<(), Failure> {
        if !valid_name(name) {
            return Err(Failure::usage(format!("{name:?} cannot name a proxy: {NAME_RULE}")));
        }
        let _lock = self.lock()?;
        perm::make_private_dir(&self.places_dir())?;
        perm::write_file(&self.places_dir().join(name), place.to_text().as_bytes(), 0o600, true)
    }

    /// The place of the proxy `name`; `None` for a proxy that was given none.
    ///
    /// # Errors
    ///
    /// A config failure (78) for a file that is damaged.
    pub fn place(&self, name: &str) -> Result<Option<Position>, Failure> {
        let path = self.places_dir().join(name);
        if !valid_name(name) || !path.is_file() {
            return Ok(None);
        }
        let bytes = perm::read_capped(&path, crate::strict::MAX_BYTES as u64)?;
        let text = String::from_utf8(bytes).map_err(|_| Failure::config("place-bad", format!("{} is not text", path.display())))?;
        Position::from_text(&text).map(Some)
    }

    /// The programs for the servers that were fetched from the manifest of the release ([`crate::server_program`]).
    #[must_use]
    pub fn programs_dir(&self) -> PathBuf {
        self.dir.join("programs")
    }

    /// The folder of the servers, one file for each ([`crate::servers`]).
    #[must_use]
    pub fn servers_dir(&self) -> PathBuf {
        self.dir.join("servers")
    }

    /// The server `name` of the list that AzWorkspace keeps.
    ///
    /// # Errors
    ///
    /// A failure (2) when there is no such server, with what to run; (78) for a file that is damaged.
    pub fn server(&self, name: &str) -> Result<ServerEntry, Failure> {
        let unknown = || Failure::new(exit::REFUSED, "unknown-server", format!("there is no server {name:?} in the list of this computer (the list is written by AzWorkspace into {}). Name the server by its login instead: azproxy install USER@HOST", self.servers_dir().display()));
        if !valid_name(name) {
            return Err(unknown());
        }
        let path = self.servers_dir().join(name);
        if !path.is_file() {
            return Err(unknown());
        }
        let bytes = perm::read_capped(&path, crate::strict::MAX_BYTES as u64)?;
        let text = String::from_utf8(bytes).map_err(|_| Failure::config("server-bad", format!("{} is not text", path.display())))?;
        ServerEntry::parse(name, &text)
    }

    /// The names of the servers, sorted.
    #[must_use]
    pub fn server_names(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.servers_dir()).into_iter().flatten().flatten().filter_map(|entry| entry.file_name().into_string().ok()).filter(|name| valid_name(name)).collect();
        names.sort();
        names
    }

    /// Writes (or replaces) the file of a server. This is the call of the program that is the master of the list (AzWorkspace);
    /// no command of azproxy calls it. It takes the lock of the folder for the write.
    ///
    /// # Errors
    ///
    /// A usage failure (64) for an entry that would not read back, (75) when the folder is in use, (74) for the disk.
    pub fn save_server(&self, entry: &ServerEntry) -> Result<(), Failure> {
        entry.check()?;
        let _lock = self.lock()?;
        perm::make_private_dir(&self.servers_dir())?;
        perm::write_file(&self.servers_dir().join(&entry.name), entry.to_text().as_bytes(), 0o600, true)
    }

    /// Takes the file of a server out of the list (the server was removed in AzWorkspace). It takes the lock of the folder.
    ///
    /// # Errors
    ///
    /// A failure (2) when there is no such server, (75) when the folder is in use, (74) for the disk.
    pub fn remove_server(&self, name: &str) -> Result<(), Failure> {
        let path = self.servers_dir().join(name);
        if !valid_name(name) || !path.is_file() {
            return Err(Failure::new(exit::REFUSED, "unknown-server", format!("there is no server {name:?} in the list of this computer")));
        }
        let _lock = self.lock()?;
        fs::remove_file(&path).map_err(|error| Failure::io(&path.display().to_string(), &error))
    }

    /// The names of the proxies, sorted.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.proxies_dir()).into_iter().flatten().flatten().filter_map(|entry| entry.file_name().into_string().ok()).filter(|name| valid_name(name)).collect();
        names.sort();
        names
    }

    /// The owner's keys. With `create` they are made when there are none. They are in the keyring of this
    /// computer when it has one, else in the file `owner.key` ([`crate::keychain`]).
    ///
    /// # Errors
    ///
    /// A failure (2) when there are none and `create` is false, (77) when the person declined the keyring's
    /// prompt, (78) when the keys are damaged or a file is open to others, (1) or (74) for the keyring and the disk.
    pub fn owner_keys(&self, create: bool) -> Result<Held, Failure> {
        self.keychain.owner_keys(self, create)
    }
}

#[cfg(test)]
#[path = "home_test.rs"]
mod tests;
