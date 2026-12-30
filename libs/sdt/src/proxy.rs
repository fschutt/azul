//! What the owner's computer keeps about the proxies it installed, as far as a packager needs it. `azproxy`
//! writes these files; `azproxy package` and AzDrive (`Package as page`, `/deploy`) read them, so both seal a
//! page to the same proxy and give it the same site id.
//!
//! ```text
//! <home>/proxies/<name>      a record: where the proxy is, the public key of its slot, what it follows
//! <home>/sites/<name>        the id of the site the proxy serves (the same in every version of it)
//! <home>/sites/<name>@<host> the id of the site of that host, when the proxy serves more than one
//! ```
//!
//! `<home>` is `$AZPROXY_HOME` when it is set, else `$XDG_CONFIG_HOME/azproxy`, else `~/.config/azproxy`
//! ([`home_dir`]; the caller reads the environment and passes the values).
//!
//! The record is read strictly, in the order it is written: a header of another version, a line out of order,
//! an unknown line or a value that is not of its shape is refused with a sentence. This module reads only what
//! a packager needs of it ([`Target`]); `azproxy` checks the rest (the login, the address to bind, the object)
//! when it reads the same record for itself. Every file is read with a cap.
//!
//! `azproxy` also decides what a proxy may be called, when it writes the record. Here a name has to be one plain part of a path ([`plain_part`]).

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use azul_crypto::rng::Rng;

use crate::{
    error::{Result, SdtError},
    suite::KEY_BYTES,
    text::{hex, unhex},
};

/// The first line of a proxy record.
pub const RECORD_HEADER: &str = "azproxy-record 1";
/// The first line of a site id file.
pub const SITE_HEADER: &str = "azproxy-site-id 1";
/// The most bytes of a record or a site id file.
pub const MAX_FILE_BYTES: usize = 16 * 1024;
/// The longest host name of a site.
pub const HOST_MAX: usize = 253;
/// The most proxies this module lists.
pub const MAX_PROXIES: usize = 256;
/// The longest name of an object of a drive.
pub const OBJECT_MAX: usize = 1024;
/// The longest name of an instance of a proxy on its server: the user `azproxy-NAME` must fit the 32 characters of a user name.
pub const INSTANCE_MAX: usize = 24;

/// The longest identity of a drive in a record.
pub const DRIVE_MAX: usize = 1024;

/// The name a drive that is a folder of the computer of the proxy has in an identity when that computer is the owner's own
/// (a proxy reached over the loopback address).
pub const THIS_COMPUTER: &str = "localhost";

/// Whether `host` (the host of a login or of an endpoint) is the computer the program runs on.
#[must_use]
pub fn is_this_computer(host: &str) -> bool {
    matches!(host.trim_matches(['[', ']']).to_ascii_lowercase().as_str(), "localhost" | "127.0.0.1" | "::1")
}

/// The identity of an S3-compatible bucket as a record keeps it: `bucket ENDPOINT NAME`. The endpoint is written the way
/// the drive link and a drive of AzDrive both hold it, in lower case and without a closing `/`, so the same bucket has one
/// identity in both.
#[must_use]
pub fn bucket_drive(endpoint: &str, bucket: &str) -> String {
    format!("bucket {} {}", endpoint.trim().trim_end_matches('/').to_ascii_lowercase(), bucket.trim())
}

/// The identity of a drive that is a folder: `folder HOST PATH`. `host` is the computer the folder is on; a computer that is
/// the one the program runs on is [`THIS_COMPUTER`] whatever it is called.
#[must_use]
pub fn folder_drive(host: &str, path: &str) -> String {
    let host = if is_this_computer(host) { THIS_COMPUTER.to_string() } else { host.trim().to_ascii_lowercase() };
    let path = path.trim();
    let path = if path.len() > 1 { path.trim_end_matches('/') } else { path };
    format!("folder {host} {path}")
}

/// Whether `text` is an identity of a drive as [`bucket_drive`] and [`folder_drive`] write it: one line of at most
/// [`DRIVE_MAX`] bytes, no control character, the kind and what the kind needs.
#[must_use]
pub fn valid_drive(text: &str) -> bool {
    if text.is_empty() || text.len() > DRIVE_MAX || text.chars().any(char::is_control) {
        return false;
    }
    let words: Vec<&str> = text.splitn(3, ' ').collect();
    match words.as_slice() {
        ["bucket", endpoint, bucket] => !endpoint.is_empty() && !bucket.is_empty() && !bucket.contains(' '),
        ["folder", host, path] => !host.is_empty() && !path.is_empty(),
        _ => false,
    }
}

/// Whether `object` is a plain name of an object of a drive: from 1 to [`OBJECT_MAX`] bytes, names between `/`, no empty
/// part, no `.` or `..`, no control character, not in the folder the drive keeps for itself (`.azlin/`).
#[must_use]
pub fn plain_object(object: &str) -> bool {
    !object.is_empty() && object.len() <= OBJECT_MAX && !object.starts_with('/') && !object.starts_with(".azlin/") && !object.chars().any(char::is_control) && !object.split('/').any(|part| part.is_empty() || part == "." || part == "..")
}

/// Whether `text` can be the user or the host of a login: what `ssh` takes without quoting (letters, digits, `.`, `_`, `-`; not first a dot
/// or a dash, so that it is never read as an option). The one rule of every program that builds an `ssh` call from a record. The name of a file in the
/// folder of [`home_dir`] is checked with it too: `../x` and `.part` are none.
#[must_use]
pub fn plain_part(text: &str) -> bool {
    !text.is_empty() && text.len() <= 253 && !text.starts_with(['-', '.']) && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// `user@host` as two parts, both plain ([`plain_part`]), the user at most 32 bytes. `None` for anything else.
#[must_use]
pub fn split_login(login: &str) -> Option<(&str, &str)> {
    login.split_once('@').filter(|(user, host)| plain_part(user) && plain_part(host) && user.len() <= 32)
}

/// Whether `bind` can be given to a socket: an IP address, never a name or an option.
#[must_use]
pub fn valid_bind(bind: &str) -> bool {
    bind.parse::<std::net::IpAddr>().is_ok()
}

/// Whether `host` can name a site: a host name in lower case without a port (letters, digits, `-` and `.`; not
/// first or last a dot or a dash; no empty part).
#[must_use]
pub fn valid_host(host: &str) -> bool {
    !host.is_empty() && host.len() <= HOST_MAX && !host.starts_with(['-', '.']) && !host.ends_with(['-', '.']) && !host.contains("..") && host.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'.')
}

/// Whether `name` can name an instance of a proxy on a server (`azproxy install --instance`): from 1 to [`INSTANCE_MAX`] lower
/// case letters, digits and dashes, the first a letter, no dash last, no two dashes in a row. It becomes a part of a user name,
/// a unit name and a path on the server, so nothing else is let through.
#[must_use]
pub fn valid_instance(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= INSTANCE_MAX
        && bytes[0].is_ascii_lowercase()
        && bytes[bytes.len() - 1] != b'-'
        && !name.contains("--")
        && bytes.iter().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

/// The folder for the state of azproxy on this computer.
#[must_use]
pub fn home_dir(azproxy_home: Option<&str>, xdg_config_home: Option<&str>, user_home: Option<&str>) -> Option<PathBuf> {
    let present = |value: Option<&str>| value.filter(|text| !text.is_empty()).map(PathBuf::from);
    present(azproxy_home).or_else(|| present(xdg_config_home).map(|dir| dir.join("azproxy"))).or_else(|| present(user_home).map(|dir| dir.join(".config").join("azproxy")))
}

/// What a packager needs to know about a proxy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub name: String,
    /// `user@host`.
    pub login: String,
    /// The port the proxy answers on.
    pub port: u16,
    /// The public key of the proxy's slot: what a page is sealed to ([`crate::suite::Suite::slot_public_bytes`] long).
    pub bridge_public: Vec<u8>,
    /// What the proxy follows once it is connected: an object of a drive, or the address of a public link.
    pub object: Option<String>,
    /// The drive that object is in ([`bucket_drive`], [`folder_drive`]), when the proxy follows a drive: what a program that puts
    /// a file there compares with its own drives, so a file never goes to a drive that only has the same name.
    pub drive: Option<String>,
    /// The public key that must sign what the proxy takes, when the owner pinned it.
    pub publisher: Option<[u8; KEY_BYTES]>,
    /// The instance of the proxy on its server, when it is not the first one there (`install --instance`).
    pub instance: Option<String>,
}

impl Target {
    /// The address the proxy answers on from outside, as `host:port`.
    #[must_use]
    pub fn address(&self) -> String {
        let host = self.login.split_once('@').map_or("", |(_, host)| host);
        format!("{host}:{}", self.port)
    }

    /// Whether the proxy follows a public link (and not an object of a drive).
    #[must_use]
    pub fn follows_a_link(&self) -> bool {
        self.object.as_deref().is_some_and(|object| object.starts_with("https://") || object.starts_with("http://"))
    }
}

/// A reader of one of these files: a header, then one `name value` pair a line, in a fixed order.
pub(crate) struct Lines<'a> {
    what: &'static str,
    rest: std::str::Lines<'a>,
    peeked: Option<&'a str>,
    number: usize,
}

impl<'a> Lines<'a> {
    pub(crate) fn new(what: &'static str, text: &'a str, header: &str) -> Result<Lines<'a>> {
        if text.len() > MAX_FILE_BYTES {
            return Err(SdtError::input("sdt-record", format!("{what} is over {MAX_FILE_BYTES} bytes")));
        }
        let mut rest = text.lines();
        let first = rest.next().unwrap_or("");
        if first != header {
            let family = header.rsplit_once(' ').map_or(header, |(name, _)| name);
            let why = if first.starts_with(family) { "is of another version than this program reads" } else { "is not a file of this kind" };
            return Err(SdtError::input("sdt-record", format!("{what} {why} (line 1 should be {header:?})")));
        }
        Ok(Lines { what, rest, peeked: None, number: 1 })
    }

    fn next_line(&mut self) -> Option<&'a str> {
        self.peeked.take().or_else(|| self.rest.next())
    }

    fn pair(&self, line: &'a str, name: &str) -> Result<&'a str> {
        let (word, value) = line.split_once(' ').ok_or_else(|| SdtError::input("sdt-record", format!("{} line {}: expected {name:?} and a value", self.what, self.number)))?;
        if word != name {
            return Err(SdtError::input("sdt-record", format!("{} line {}: expected {name:?}, found {word:?}", self.what, self.number)));
        }
        if value.is_empty() || value.chars().any(char::is_control) {
            return Err(SdtError::input("sdt-record", format!("{} line {}: the value of {name} is empty or has a control character", self.what, self.number)));
        }
        Ok(value)
    }

    pub(crate) fn line(&mut self, name: &str) -> Result<&'a str> {
        self.number += 1;
        let line = self.next_line().ok_or_else(|| SdtError::input("sdt-record", format!("{} ends before its line {name:?}", self.what)))?;
        self.pair(line, name)
    }

    pub(crate) fn optional(&mut self, name: &str) -> Result<Option<&'a str>> {
        let Some(line) = self.next_line() else { return Ok(None) };
        if line.split_once(' ').map(|(word, _)| word) == Some(name) {
            self.number += 1;
            return self.pair(line, name).map(Some);
        }
        self.peeked = Some(line);
        Ok(None)
    }

    pub(crate) fn end(&mut self) -> Result<()> {
        match self.next_line() {
            None => Ok(()),
            Some(_) => Err(SdtError::input("sdt-record", format!("{} line {} is one this program does not know", self.what, self.number + 1))),
        }
    }
}

/// Reads the text of the record of the proxy `name`.
///
/// # Errors
///
/// `sdt-record` for a record that is not exactly the shape `azproxy` writes.
pub fn read_target(name: &str, text: &str) -> Result<Target> {
    let mut lines = Lines::new("a proxy record", text, RECORD_HEADER)?;
    let bad = |what: &str| SdtError::input("sdt-record", format!("the record of proxy {name:?} has a bad {what}"));
    let login = lines.line("login")?.to_string();
    if split_login(&login).is_none() {
        return Err(bad("login"));
    }
    let _ssh_port: u16 = lines.line("ssh-port")?.parse().ok().filter(|port| *port != 0).ok_or_else(|| bad("ssh-port"))?;
    lines.line("key")?;
    if !valid_bind(lines.line("bind")?) {
        return Err(bad("bind"));
    }
    let port: u16 = lines.line("port")?.parse().ok().filter(|port| *port != 0).ok_or_else(|| bad("port"))?;
    let bridge_public = crate::keys::public_from_text(lines.line("bridge-public")?).map_err(|_| bad("bridge-public"))?;
    lines.line("version")?;
    // The id of the server on the links between the servers of a network: `azproxy` reads it; here it is only checked.
    lines.optional("link")?.map(|text| unhex::<48>(text).ok_or_else(|| bad("link"))).transpose()?;
    let object = lines.optional("object")?.map(str::to_string);
    if let Some(object) = &object {
        // What the proxy follows: the address of a public link, or a plain name in a drive. A caller puts the second one under a
        // folder of its own, so a name that climbs out of it is refused here.
        if !(object.starts_with("https://") || object.starts_with("http://") || plain_object(object)) {
            return Err(bad("object"));
        }
    }
    let drive = lines.optional("drive")?.map(|text| if valid_drive(text) { Ok(text.to_string()) } else { Err(bad("drive")) }).transpose()?;
    let publisher = lines.optional("publisher")?.map(|text| unhex::<KEY_BYTES>(text).ok_or_else(|| bad("publisher"))).transpose()?;
    let instance = lines.optional("instance")?.map(|text| if valid_instance(text) { Ok(text.to_string()) } else { Err(bad("instance")) }).transpose()?;
    // The port of the peers of the proxy and how it is installed on its server: `azproxy` reads them; here they are only checked.
    lines.optional("peer-port")?.map(|text| text.parse::<u16>().ok().filter(|port| *port != 0 && *port != 80).ok_or_else(|| bad("peer-port"))).transpose()?;
    lines.optional("mode")?.map(|text| if text == "user" { Ok(()) } else { Err(bad("mode")) }).transpose()?;
    lines.end()?;
    Ok(Target { name: name.to_string(), login, port, bridge_public, object, drive, publisher, instance })
}

/// The text of a file, capped.
pub(crate) fn read_capped(path: &Path) -> Result<String> {
    let file = fs::File::open(path).map_err(|error| SdtError::io(format!("{}: {error}", path.display())))?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(|error| SdtError::io(format!("{}: {error}", path.display())))?;
    if bytes.len() > MAX_FILE_BYTES {
        return Err(SdtError::input("sdt-record", format!("{} is over {MAX_FILE_BYTES} bytes", path.display())));
    }
    String::from_utf8(bytes).map_err(|_| SdtError::input("sdt-record", format!("{} is not text", path.display())))
}

/// The proxy `name` of the computer whose folder is `home`.
///
/// # Errors
///
/// `sdt-no-proxy` for a name that is none or a proxy that is not installed from this computer (the sentence
/// says what to run), `sdt-record` for a record that is damaged, `sdt-io` for the disk.
pub fn load(home: &Path, name: &str) -> Result<Target> {
    let unknown = || SdtError::input("sdt-no-proxy", format!("there is no proxy {name:?} on this computer. Install one: azproxy install --ssh USER@HOST --key FILE --name {name}"));
    if !plain_part(name) {
        return Err(unknown());
    }
    let path = home.join("proxies").join(name);
    if !path.is_file() {
        return Err(unknown());
    }
    read_target(name, &read_capped(&path)?)
}

/// The names of the proxies installed from this computer, sorted (at most [`MAX_PROXIES`]).
#[must_use]
pub fn proxies(home: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(home.join("proxies")).into_iter().flatten().flatten().filter_map(|entry| entry.file_name().into_string().ok()).filter(|name| plain_part(name)).collect();
    names.sort();
    names.truncate(MAX_PROXIES);
    names
}

/// The most characters of `NAME@HOST` as the name of a file. A file system takes 255, and while the file is written its name has a dot before it and `.part-` with
/// the number of the process behind it.
const NAME_AT_HOST: usize = 240;

/// `NAME@HOST`, the file with the id of the site of `host` for a proxy or a network (`what`) with the name `name`.
pub(crate) fn name_at_host(name: &str, host: &str, what: &str) -> Result<String> {
    let file = format!("{name}@{host}");
    if valid_host(host) && file.len() <= NAME_AT_HOST {
        return Ok(file);
    }
    let most = NAME_AT_HOST.saturating_sub(name.len() + 1);
    Err(SdtError::input("sdt-site-name", format!("{host:?} is not a host name that fits: lower case letters, digits, - and . (for example pages.example.org), at most {most} characters for this {what}")))
}

/// The id of the site `site` of the proxy `name` (the only site of it when `site` is `None`): made at the first
/// page that is packaged for it and kept, so that every version is of one site.
///
/// # Errors
///
/// `sdt-name` for a proxy name that cannot be one, `sdt-site-name` for a site that is no host name or would not
/// fit as a file name, `sdt-site-file` for an id file that is damaged, `sdt-rng` when the random source fails,
/// `sdt-io` for the disk.
pub fn site_id(home: &Path, name: &str, site: Option<&str>, rng: &mut dyn Rng) -> Result<[u8; 16]> {
    if !plain_part(name) {
        return Err(SdtError::input("sdt-name", format!("{name:?} cannot name a proxy")));
    }
    let file = match site {
        None => name.to_string(),
        Some(host) => name_at_host(name, host, "proxy")?,
    };
    site_id_in(&home.join("sites"), &file, rng)
}

/// The id kept in the file `path`: strictly read.
fn read_site_file(path: &Path) -> Result<[u8; 16]> {
    let text = read_capped(path)?;
    let bad = || SdtError::input("sdt-site-file", format!("{} has no id of 32 hexadecimal digits", path.display()));
    let mut lines = Lines::new("a site id", &text, SITE_HEADER).map_err(|error| SdtError::input("sdt-site-file", format!("{}: {}", path.display(), error.detail)))?;
    let id = unhex::<16>(lines.line("id").map_err(|_| bad())?).ok_or_else(bad)?;
    lines.end().map_err(|error| SdtError::input("sdt-site-file", format!("{}: {}", path.display(), error.detail)))?;
    Ok(id)
}

/// The id kept in the file `file` of the folder `dir`: read when it is there, made and kept when it is not.
pub(crate) fn site_id_in(dir: &Path, file: &str, rng: &mut dyn Rng) -> Result<[u8; 16]> {
    let path = dir.join(file);
    if path.is_file() {
        return read_site_file(&path);
    }
    let mut id = [0u8; 16];
    rng.fill(&mut id).map_err(|_| SdtError::input("sdt-rng", "the random source failed"))?;
    private_dir(dir)?;
    write_private(&path, format!("{SITE_HEADER}\nid {}\n", hex(&id)).as_bytes())?;
    Ok(id)
}

/// The id of the site of the host `host`, whichever proxy or network serves it: the packager takes the host from `sdt.toml`, so the id
/// belongs to the host. It is kept in `<home>/sites/@HOST`. A host that a proxy or a network of the older commands already holds an id for
/// (`<home>/sites/NAME@HOST`, `<home>/network-sites/NAME@HOST`) keeps that id, so a site that is live stays one site; a host with ids that differ is
/// refused, because there is no way to tell which one the servers hold; a host with none gets a new id.
///
/// # Errors
///
/// `sdt-site-name` for a host that is no host name or would not fit as a file name, `sdt-site-ambiguous` for ids that differ, `sdt-site-file` for an id
/// file that is damaged, `sdt-rng` when the random source fails, `sdt-io` for the disk.
pub fn host_site_id(home: &Path, host: &str, rng: &mut dyn Rng) -> Result<[u8; 16]> {
    if !valid_host(host) || host.len() > 200 {
        return Err(SdtError::input("sdt-site-name", format!("{host:?} is not a host name that fits: lower case letters, digits, - and . (for example pages.example.org)")));
    }
    let sites = home.join("sites");
    let kept = sites.join(format!("@{host}"));
    if kept.is_file() {
        return read_site_file(&kept);
    }
    let suffix = format!("@{host}");
    let mut found: Vec<(PathBuf, [u8; 16])> = Vec::new();
    for folder in [sites.clone(), home.join("network-sites")] {
        let Ok(entries) = fs::read_dir(&folder) else { continue };
        let mut names: Vec<String> = entries.flatten().filter_map(|entry| entry.file_name().into_string().ok()).filter(|name| name.ends_with(&suffix) && name.len() > suffix.len()).collect();
        names.sort();
        for name in names.into_iter().take(MAX_PROXIES) {
            let path = folder.join(&name);
            if path.is_file() {
                let id = read_site_file(&path)?;
                found.push((path, id));
            }
        }
    }
    let mut ids: Vec<[u8; 16]> = found.iter().map(|(_, id)| *id).collect();
    ids.sort_unstable();
    ids.dedup();
    match ids.as_slice() {
        [] => site_id_in(&sites, &format!("@{host}"), rng),
        [id] => {
            private_dir(&sites)?;
            write_private(&kept, format!("{SITE_HEADER}\nid {}\n", hex(id)).as_bytes())?;
            Ok(*id)
        }
        _ => {
            let names: Vec<String> = found.iter().map(|(path, _)| path.display().to_string()).collect();
            Err(SdtError::input(
                "sdt-site-ambiguous",
                format!("the files {} hold different ids for {host}: copy the one the servers hold to {}, then package again", names.join(" and "), kept.display()),
            ))
        }
    }
}

/// A folder only the owner reads and enters (mode 0700 where the system has modes).
fn private_dir(dir: &Path) -> Result<()> {
    let io = |error: &std::io::Error| SdtError::io(format!("{}: {error}", dir.display()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).map_err(|error| io(&error))
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(dir).map_err(|error| io(&error))
    }
}

/// Writes a file that only the owner reads (mode 0600 where the system has modes): the bytes go to a file next
/// to it, which is renamed, so a reader sees the whole file or none. An existing file is not replaced.
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let io = |path: &Path, error: &std::io::Error| SdtError::io(format!("{}: {error}", path.display()));
    let name = path.file_name().map_or_else(|| "file".to_string(), |name| name.to_string_lossy().to_string());
    let temp = path.with_file_name(format!(".{name}.part-{}", std::process::id()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = (|| {
        let mut file = options.open(&temp).map_err(|error| io(&temp, &error))?;
        file.write_all(bytes).and_then(|()| file.sync_all()).map_err(|error| io(&temp, &error))?;
        drop(file);
        if path.exists() {
            return Err(SdtError::io(format!("{} is there already", path.display())));
        }
        fs::rename(&temp, path).map_err(|error| io(path, &error))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

#[cfg(test)]
#[path = "proxy_test.rs"]
mod tests;
