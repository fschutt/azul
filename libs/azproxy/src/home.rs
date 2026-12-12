//! What the owner's computer keeps: one record for each proxy it installed (where it is, how to sign in,
//! its public key) and the owner's own key. AzDrive reads the same files for `/deploy`.
//!
//! ```text
//! <home>/proxies/<name>   a record, text, mode 0600
//! <home>/known_hosts      the host keys that were confirmed (the SSH layer of the Workspace app)
//! <home>/owner.key        the owner's keys (mode 0600): made when the first page is packaged
//! <home>/sites/<name>     the id of the site that a proxy serves (the same in every version of it)
//! ```
//!
//! `<home>` is `$AZPROXY_HOME` when it is set, else `$XDG_CONFIG_HOME/azproxy`, else `~/.config/azproxy`.

use std::{
    fs,
    path::{Path, PathBuf},
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::{keys::MAX_KEY_FILE_BYTES, text::hex, text::unhex, OwnerKeys, Suite};
use azul_crypto::rng::OsRng;

use crate::strict::Lines;

pub const RECORD_HEADER: &str = "azproxy-record 1";
pub const SITE_HEADER: &str = "azproxy-site-id 1";
/// The longest name of a proxy.
pub const NAME_MAX: usize = 32;

/// Whether `name` can name a proxy: letters, digits, `.`, `_`, `-`; not first a dot or a dash.
#[must_use]
pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= NAME_MAX && !name.starts_with(['.', '-']) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// The folder for the state of azproxy on this computer.
#[must_use]
pub fn home_dir(azproxy_home: Option<&str>, xdg_config_home: Option<&str>, user_home: Option<&str>) -> Option<PathBuf> {
    let present = |value: Option<&str>| value.filter(|text| !text.is_empty()).map(PathBuf::from);
    present(azproxy_home).or_else(|| present(xdg_config_home).map(|dir| dir.join("azproxy"))).or_else(|| present(user_home).map(|dir| dir.join(".config").join("azproxy")))
}

/// Whether `text` can be the user or the host of a login: what `ssh` takes without quoting.
fn plain(text: &str) -> bool {
    !text.is_empty() && text.len() <= 253 && !text.starts_with(['-', '.']) && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// `user@host` as two parts.
///
/// # Errors
///
/// A usage failure (64) for a login that is not `user@host` of plain characters.
pub fn split_login(login: &str) -> Result<(&str, &str), Failure> {
    match login.split_once('@') {
        Some((user, host)) if plain(user) && plain(host) && user.len() <= 32 => Ok((user, host)),
        _ => Err(Failure::usage(format!("{login:?} is not USER@HOST (letters, digits, . _ - only; an IPv6 address is not read by this version)"))),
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
    /// The public key of the proxy's slot: what a page is sealed to.
    pub bridge_public: [u8; 32],
    /// The program version on the server.
    pub version: String,
    /// What the proxy follows, once it is connected: an object of a drive, or the address of a public link.
    pub object: Option<String>,
    /// The public key that must sign what the proxy takes, when the owner pinned it.
    pub publisher: Option<[u8; 32]>,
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
        if let Some(object) = &self.object {
            text.push_str(&format!("object {object}\n"));
        }
        if let Some(publisher) = &self.publisher {
            text.push_str(&format!("publisher {}\n", hex(publisher)));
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
        let bind = lines.line("bind")?.to_string();
        if !crate::config::valid_bind(&bind) {
            return Err(bad("bind"));
        }
        let port: u16 = lines.line("port")?.parse().ok().filter(|port| *port != 0).ok_or_else(|| bad("port"))?;
        let bridge_public = unhex::<32>(lines.line("bridge-public")?).ok_or_else(|| bad("bridge-public"))?;
        let version = lines.line("version")?.to_string();
        let object = lines.optional("object")?.map(str::to_string);
        if let Some(object) = &object {
            // What the proxy follows: a name in a drive, or the address of a public link.
            if object.starts_with("https://") || object.starts_with("http://") {
                crate::link::PublicLink::parse_endpoint(object).map_err(|why| Failure::config("record-bad", format!("the object {object:?} is not a link of a page: {why}")))?;
            } else {
                crate::place::check_object(object)?;
            }
        }
        let publisher = lines.optional("publisher")?.map(|text| unhex::<32>(text).ok_or_else(|| bad("publisher"))).transpose()?;
        lines.end()?;
        Ok(ProxyRecord { name: name.to_string(), login, ssh_port, key, bind, port, bridge_public, version, object, publisher })
    }

    /// The address the proxy answers on from outside, as `host:port`.
    #[must_use]
    pub fn address(&self) -> String {
        let host = self.login.split_once('@').map_or("", |(_, host)| host);
        format!("{host}:{}", self.port)
    }
}

/// The owner's folder.
#[derive(Clone, Debug)]
pub struct Home {
    dir: PathBuf,
}

impl Home {
    #[must_use]
    pub fn new(dir: impl Into<PathBuf>) -> Home {
        Home { dir: dir.into() }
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
    pub fn owner_key_file(&self) -> PathBuf {
        self.dir.join("owner.key")
    }

    #[must_use]
    pub fn sites_dir(&self) -> PathBuf {
        self.dir.join("sites")
    }

    /// The id of the site the proxy `name` serves (the site `site`, when the proxy has more than one): made at the first
    /// page that is packaged for it and kept, so that every version is of one site. Every site has an id of its own.
    ///
    /// # Errors
    ///
    /// A usage failure (64) for a name that cannot be one or a site that is no host name, (78) for a file that is damaged,
    /// (74) for the disk.
    pub fn site_id(&self, name: &str, site: Option<&str>, rng: &mut dyn azul_crypto::Rng) -> Result<[u8; 16], Failure> {
        if !valid_name(name) {
            return Err(Failure::usage(format!("{name:?} cannot name a proxy")));
        }
        let file = match site {
            None => name.to_string(),
            Some(host) if crate::store::valid_site_name(host) && host.len() + name.len() < 250 => format!("{name}@{host}"),
            Some(host) => return Err(Failure::usage(format!("{host:?} is not a host name that fits: lower case letters, digits, - and . (for example pages.example.org), not more than {} characters with the name of the proxy", 249 - name.len()))),
        };
        let path = self.sites_dir().join(file);
        if path.is_file() {
            let bytes = perm::read_capped(&path, crate::strict::MAX_BYTES as u64)?;
            let text = String::from_utf8(bytes).map_err(|_| Failure::config("site-id", format!("{} is not text", path.display())))?;
            let mut lines = Lines::new("a site id", &text, SITE_HEADER)?;
            let id = unhex::<16>(lines.line("id")?).ok_or_else(|| Failure::config("site-id", format!("{} has no id of 32 hexadecimal digits", path.display())))?;
            lines.end()?;
            return Ok(id);
        }
        let mut id = [0u8; 16];
        rng.fill(&mut id).map_err(|_| Failure::new(exit::FAILED, "entropy", "the random source of this computer did not answer"))?;
        perm::make_private_dir(&self.sites_dir())?;
        perm::write_file(&path, format!("{SITE_HEADER}\nid {}\n", hex(&id)).as_bytes(), 0o600, false)?;
        Ok(id)
    }

    /// Writes (or replaces) a record.
    ///
    /// # Errors
    ///
    /// A usage failure (64) for a name that cannot be one, an IO failure (74).
    pub fn save_record(&self, record: &ProxyRecord) -> Result<(), Failure> {
        if !valid_name(&record.name) {
            return Err(Failure::usage(format!("{:?} cannot name a proxy: use letters, digits, . _ - (at most {NAME_MAX})", record.name)));
        }
        perm::make_private_dir(&self.proxies_dir())?;
        perm::write_file(&self.proxies_dir().join(&record.name), record.to_text().as_bytes(), 0o600, true)
    }

    /// The record of `name`.
    ///
    /// # Errors
    ///
    /// A failure (2) when there is no such proxy, with what to run; (78) for a record that is damaged.
    pub fn record(&self, name: &str) -> Result<ProxyRecord, Failure> {
        let unknown = || Failure::new(exit::REFUSED, "unknown-proxy", format!("there is no proxy {name:?} on this computer. Install one: azproxy install --ssh USER@HOST --key FILE --name {name}"));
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

    /// The names of the proxies, sorted.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.proxies_dir()).into_iter().flatten().flatten().filter_map(|entry| entry.file_name().into_string().ok()).filter(|name| valid_name(name)).collect();
        names.sort();
        names
    }

    /// The owner's keys. With `create` they are made when there are none.
    ///
    /// # Errors
    ///
    /// A failure (2) when there are none and `create` is false, (78) for a file that is open to others or is
    /// no key file, (74) for the disk.
    pub fn owner_keys(&self, create: bool) -> Result<OwnerKeys, Failure> {
        let path = self.owner_key_file();
        if !path.is_file() {
            if !create {
                return Err(Failure::new(exit::REFUSED, "no-owner-key", format!("there is no owner key at {}: it is made when the first page is packaged", path.display())));
            }
            let keys = OwnerKeys::generate(Suite::V1, &mut OsRng).map_err(|error| Failure::new(exit::FAILED, "entropy", error.detail))?;
            perm::write_file(&path, keys.to_text().as_bytes(), 0o600, false)?;
            return Ok(keys);
        }
        let bytes = perm::read_capped(&path, MAX_KEY_FILE_BYTES as u64)?;
        perm::check_private(&path, "it holds the keys of the owner")?;
        let text = String::from_utf8(bytes).map_err(|_| Failure::config("owner-key", format!("{} is not text", path.display())))?;
        OwnerKeys::from_text(&text).map_err(|error| Failure::config("owner-key", format!("{}: {}", path.display(), error.detail)))
    }
}

#[cfg(test)]
#[path = "home_test.rs"]
mod tests;
