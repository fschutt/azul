//! What a server has that nobody can make again, and what becomes of it when azproxy, or one website, goes from there.
//!
//! [`look`] only reads and lists it: for each website its signed file, the folders that its app writes (uploads, a database in a file), the
//! files that were replaced in them, the app's own keys, how visitors sign in, and the visitors with their passkeys. `save::save` puts all of that into one folder that only
//! root reads, before anything is deleted. The keys of the server itself, the keys of the certificates and the passwords of other services
//! (a database, a mail server) are in neither: they go for good, and the list names them.
//!
//! No link is followed anywhere: the folders belong to the users of the services, and the program runs as root.

use std::{collections::BTreeMap, fs, io, path::{Path, PathBuf}};

use azdrive_cli::tools::{
    exit::{self, Failure},
    timefmt::size,
};
use serde_json::{json, Value};

use crate::{
    relay::command::is_own,
    runner_says,
    store::{is_version_name, live_of, rooms, served::Served, valid_site_name, Store, SIGNED_FILE},
};

#[cfg(feature = "server")]
pub mod save;

/// How the website stands on the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// It has its folder and visitors can be shown it.
    Here,
    /// It was taken away before (`site remove`), and this is left of it.
    TakenAway,
}

impl Standing {
    const fn word(self) -> &'static str {
        match self {
            Standing::Here => "here",
            Standing::TakenAway => "taken-away",
        }
    }

    fn parse(word: &str) -> Option<Standing> {
        [Standing::Here, Standing::TakenAway].into_iter().find(|one| one.word() == word)
    }
}

/// How much lies in a folder. A link and a socket are no files: they are counted for themselves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Amount {
    pub files: u64,
    pub bytes: u64,
    /// Links, sockets and pipes: they are not kept, and the text beside what is kept names them.
    pub others: u64,
}

impl Amount {
    fn add(&mut self, more: Amount) {
        self.files += more.files;
        self.bytes += more.bytes;
        self.others += more.others;
    }

    fn text(self) -> String {
        let plural = |count: u64| if count == 1 { "" } else { "s" };
        let others = if self.others == 0 { String::new() } else { format!(" ({} link{} not kept)", self.others, plural(self.others)) };
        format!("{} in {} file{}{others}", size(self.bytes), self.files, plural(self.files))
    }
}

/// What a server has of one website.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SiteHas {
    pub host: String,
    /// The folder of the network that this copy is from, for a network that the server went out of. `None` for the one it is in.
    pub from: Option<rooms::RoomName>,
    pub standing: Standing,
    /// The number of the version that is kept, and the size of its file.
    pub version: Option<(u64, Amount)>,
    /// The folders that the app writes, by name.
    pub data: Vec<(String, Amount)>,
    /// The files that were replaced in them or deleted from them.
    pub replaced: Amount,
    /// The names of the app's own keys. What the app sealed with them can be read with them only.
    pub keys: Vec<String>,
    /// The names of the passwords of other services.
    pub passwords: Vec<String>,
    /// Whether it has a certificate, with its private key.
    pub certificate: bool,
    /// Whether it has visitors with passkeys.
    pub visitors: bool,
    /// Whether it has settings for the sign-in, with the key that makes the ids of its visitors.
    pub access: bool,
    /// The folders of earlier times on this server that hold such visitors or settings: the website was taken away and came again.
    pub earlier: Vec<String>,
}

/// What [`SiteHas::names`] gives: two servers with the same are the same for a person who agreed to one of them.
#[cfg(feature = "install")]
type Names<'a> = (&'a str, Option<rooms::RoomName>, Standing, Vec<&'a str>, &'a [String], &'a [String], &'a [String], [bool; 4]);

impl SiteHas {
    /// What it has, without how much.
    #[cfg(feature = "install")]
    pub(crate) fn names(&self) -> Names<'_> {
        let data = self.data.iter().map(|(name, _)| name.as_str()).collect();
        (&self.host, self.from, self.standing, data, &self.keys, &self.passwords, &self.earlier, [self.version.is_some(), self.certificate, self.visitors, self.access])
    }

    /// Its host, and for a copy of an earlier network which one that is.
    #[must_use]
    pub fn label(&self) -> String {
        self.from.map_or_else(|| self.host.clone(), |from| format!("{} (from the network before, folder {from})", self.host))
    }

    /// What is kept, in one line.
    #[must_use]
    pub fn kept_text(&self) -> String {
        let mut parts = Vec::new();
        if let Some((version, amount)) = self.version {
            parts.push(format!("version {version} ({})", size(amount.bytes)));
        }
        parts.extend(self.data.iter().map(|(name, amount)| format!("{}: {}", plain(name), amount.text())));
        if self.replaced.files > 0 {
            parts.push(format!("replaced files: {}", self.replaced.text()));
        }
        if !self.keys.is_empty() {
            parts.push(format!("keys of the app: {}", names(&self.keys)));
        }
        if self.access {
            parts.push("the settings of the sign-in".to_string());
        }
        if self.visitors {
            parts.push("visitors with their passkeys".to_string());
        }
        if !self.earlier.is_empty() {
            parts.push(format!("visitors and sign-in of earlier times: {}", names(&self.earlier)));
        }
        if parts.is_empty() { "nothing to keep".to_string() } else { parts.join("; ") }
    }

    /// What goes and what stays when only this website is taken away from the server `label`.
    #[must_use]
    pub fn goes_text(&self, label: &str) -> String {
        let mut goes = Vec::new();
        if self.standing == Standing::Here && self.from.is_none() {
            goes.push("visitors no longer get it".to_string());
        }
        if self.certificate {
            goes.push("its certificate with the private key is deleted".to_string());
        }
        if !self.passwords.is_empty() {
            goes.push(format!("its passwords of other services are deleted: {}", names(&self.passwords)));
        }
        let goes = if goes.is_empty() { "nothing more goes".to_string() } else { goes.join("; ") };
        let label = self.from.map_or_else(|| label.to_string(), |from| format!("{label}, the copy from the network before (folder {from})"));
        format!("{label}: {goes}\n  stays there: {}\n", self.kept_text())
    }

    fn has_nothing(&self) -> bool {
        self.version.is_none() && self.data.is_empty() && self.replaced.files == 0 && self.keys.is_empty() && !self.visitors && !self.access && self.earlier.is_empty()
    }

    fn to_json(&self) -> Value {
        json!({
            "host": self.host,
            "from": self.from.map(|from| from.to_string()),
            "standing": self.standing.word(),
            "version": self.version.map(|(number, amount)| json!({ "number": number, "bytes": amount.bytes, "files": amount.files })),
            "data": self.data.iter().map(|(name, amount)| json!({ "name": name, "files": amount.files, "bytes": amount.bytes, "others": amount.others })).collect::<Vec<_>>(),
            "replaced": { "files": self.replaced.files, "bytes": self.replaced.bytes, "others": self.replaced.others },
            "keys": self.keys,
            "passwords": self.passwords,
            "certificate": self.certificate,
            "visitors": self.visitors,
            "access": self.access,
            "earlier": self.earlier,
        })
    }

    fn parse(value: &Value) -> Option<SiteHas> {
        let amount = |value: &Value| Some(Amount { files: value["files"].as_u64()?, bytes: value["bytes"].as_u64()?, others: value["others"].as_u64().unwrap_or(0) });
        let words = |value: &Value| value.as_array()?.iter().map(|word| word.as_str().map(str::to_string)).collect::<Option<Vec<String>>>();
        Some(SiteHas {
            host: value["host"].as_str().filter(|host| valid_site_name(host))?.to_string(),
            from: match &value["from"] {
                Value::Null => None,
                from => Some(rooms::RoomName::parse(from.as_str()?)?),
            },
            standing: Standing::parse(value["standing"].as_str()?)?,
            version: if value["version"].is_null() { None } else { Some((value["version"]["number"].as_u64()?, amount(&value["version"])?)) },
            data: value["data"].as_array()?.iter().map(|one| Some((one["name"].as_str()?.to_string(), amount(one)?))).collect::<Option<Vec<_>>>()?,
            replaced: amount(&value["replaced"])?,
            keys: words(&value["keys"])?,
            passwords: words(&value["passwords"])?,
            certificate: value["certificate"].as_bool()?,
            visitors: value["visitors"].as_bool()?,
            access: value["access"].as_bool()?,
            earlier: words(&value["earlier"])?,
        })
    }
}

/// What a server has, website by website.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub sites: Vec<SiteHas>,
}

impl Listing {
    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({ "sites": self.sites.iter().map(SiteHas::to_json).collect::<Vec<_>>() })
    }

    /// Reads [`Listing::to_json`]. `None` for anything that this program does not know: a list that is read in part would leave something unsaid.
    #[must_use]
    pub fn parse(text: &str) -> Option<Listing> {
        let value: Value = serde_json::from_str(text).ok()?;
        Some(Listing { sites: value["sites"].as_array()?.iter().map(SiteHas::parse).collect::<Option<Vec<_>>>()? })
    }

    /// Whether there is no file to keep. Then `save::save` makes no folder.
    #[must_use]
    pub fn has_nothing(&self) -> bool {
        self.sites.iter().all(SiteHas::has_nothing)
    }
}

/// Names in a line, without control characters: a file on a server can have any name.
fn names(list: &[String]) -> String {
    list.iter().map(|name| plain(name)).collect::<Vec<_>>().join(", ")
}

pub(crate) fn plain(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).take(200).collect()
}

fn trouble(path: &Path, error: &io::Error) -> Failure {
    Failure::io(&path.display().to_string(), error)
}

/// The folder `parts` below `root`, when it is there. No part of it is a link.
///
/// # Errors
///
/// `link` for a link or a file where a folder has to be, and an IO failure (74).
fn below(root: &Path, parts: &[&str]) -> Result<Option<PathBuf>, Failure> {
    let mut path = root.to_path_buf();
    let steps = std::iter::once(None).chain(parts.iter().map(Some));
    for step in steps {
        if let Some(part) = step {
            path.push(part);
        }
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Err(Failure::new(exit::FAILED, "link", format!("{} is no folder but a link or a file. Look at it on the server; nothing was changed", path.display()))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(trouble(&path, &error)),
        }
    }
    Ok(Some(path))
}

/// The entries of a folder with their kind, by name; a name that is not text is refused, since nobody could be told of it.
fn entries(dir: &Path) -> Result<Vec<(String, fs::FileType)>, Failure> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).map_err(|error| trouble(dir, &error))? {
        let entry = entry.map_err(|error| trouble(dir, &error))?;
        let kind = entry.file_type().map_err(|error| trouble(&entry.path(), &error))?;
        let name = entry.file_name().into_string().map_err(|name| Failure::new(exit::FAILED, "name", format!("{} holds {name:?}, which is no text", dir.display())))?;
        found.push((name, kind));
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(found)
}

/// Is `path` a file, and no link to one?
fn is_file(path: &Path) -> Result<bool, Failure> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(meta.is_file()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(trouble(path, &error)),
    }
}

/// What lies below `dir`, at any depth.
fn amount(dir: &Path) -> Result<Amount, Failure> {
    let mut sum = Amount::default();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(folder) = pending.pop() {
        for entry in fs::read_dir(&folder).map_err(|error| trouble(&folder, &error))? {
            let entry = entry.map_err(|error| trouble(&folder, &error))?;
            let kind = entry.file_type().map_err(|error| trouble(&entry.path(), &error))?;
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file() {
                sum.add(Amount { files: 1, bytes: entry.metadata().map_err(|error| trouble(&entry.path(), &error))?.len(), others: 0 });
            } else {
                sum.others += 1;
            }
        }
    }
    Ok(sum)
}

/// The host of a folder of `sites/.removed`: `HOST-TIME`, or `HOST-TIME-NUMBER` for a second one of the same second. With it the place in time.
pub(crate) fn host_of_removed(name: &str) -> Option<(&str, u64, u32)> {
    let number = |text: &str| text.bytes().all(|b| b.is_ascii_digit()).then(|| text.parse::<u64>().ok()).flatten();
    let (rest, last) = name.rsplit_once('-')?;
    let last = number(last)?;
    if let Some((host, time)) = rest.rsplit_once('-').and_then(|(host, time)| Some((host, number(time).filter(|time| *time > 100_000_000)?))) {
        if last <= 1000 && valid_site_name(host) {
            return Some((host, time, u32::try_from(last).ok()?));
        }
    }
    valid_site_name(rest).then_some((rest, last, 0))
}

/// Where the parts of one website are.
struct Places {
    standing: Standing,
    /// Its folder: `sites/HOST`, or the newest one in `sites/.removed`.
    folder: Option<PathBuf>,
}

/// Every website that has something on this server, from its folder, its secrets or the folders of its app.
fn places(root: &Path, runner: Option<&Path>) -> Result<BTreeMap<String, Places>, Failure> {
    let mut found: BTreeMap<String, Places> = BTreeMap::new();
    if let Some(sites) = below(root, &["sites"])? {
        for (name, kind) in entries(&sites)? {
            if kind.is_dir() && valid_site_name(&name) {
                found.insert(name.clone(), Places { standing: Standing::Here, folder: Some(sites.join(&name)) });
            }
        }
        let mut newest: BTreeMap<String, (u64, u32, PathBuf)> = BTreeMap::new();
        if let Some(removed) = below(&sites, &[".removed"])? {
            for (name, kind) in entries(&removed)? {
                let Some((host, time, number)) = host_of_removed(&name).filter(|_| kind.is_dir()) else { continue };
                if newest.get(host).is_none_or(|(at, count, _)| (*at, *count) < (time, number)) {
                    newest.insert(host.to_string(), (time, number, removed.join(&name)));
                }
            }
        }
        for (host, (_, _, folder)) in newest {
            found.entry(host).or_insert(Places { standing: Standing::TakenAway, folder: Some(folder) });
        }
    }
    let mut more = vec![below(root, &["secrets"])?];
    if let Some(runner) = runner {
        more.push(below(runner, &["mounts"])?);
        more.push(below(runner, &["old"])?);
    }
    for dir in more.into_iter().flatten() {
        for (name, kind) in entries(&dir)? {
            // `.made`, `.elsewhere` and `.given` hold notes about the secrets.
            if kind.is_dir() && !name.starts_with('.') {
                if !valid_site_name(&name) {
                    return Err(Failure::new(exit::FAILED, "unknown-folder", format!("{} belongs to no website. Look at it on the server and move it away; nothing was changed", dir.join(plain(&name)).display())));
                }
                found.entry(name).or_insert(Places { standing: Standing::TakenAway, folder: None });
            }
        }
    }
    Ok(found)
}

/// The version of the site in `folder` that is kept: the live one, else the newest one. The number and the name of its folder.
fn version_of(folder: &Path) -> Result<Option<(u64, String)>, Failure> {
    let Some(versions) = below(folder, &["versions"])? else { return Ok(None) };
    let names: Vec<String> = entries(&versions)?.into_iter().filter(|(name, kind)| kind.is_dir() && is_version_name(name)).map(|(name, _)| name).collect();
    let live = live_of(&Store::taken_away(folder)).map(|(_, name)| name).filter(|name| names.contains(name));
    let Some(name) = live.or_else(|| names.last().cloned()) else { return Ok(None) };
    Ok(name.split_once('-').and_then(|(number, _)| number.parse().ok()).map(|number| (number, name)))
}

/// The secrets of a site: the app's own keys, and the passwords of other services.
#[derive(Debug, Default, PartialEq, Eq)]
struct Secrets {
    keys: Vec<String>,
    passwords: Vec<String>,
}

/// Which file of `secrets/HOST` is a key of the app and which a password of another service. What cannot be told is a key: a key that is lost takes the
/// data with it that the app sealed, and the folder of what is kept is for root alone.
fn secrets(root: &Path, host: &str, folder: Option<&Path>) -> Result<Secrets, Failure> {
    let mut found = Secrets::default();
    let Some(dir) = below(root, &["secrets", host])? else { return Ok(found) };
    // The newest folder of the site that has settings of a relay says which name is its password. A name that only an older one used can be a key
    // of the app by now.
    let removed = removed_of(root, host)?.into_iter().rev();
    let relay = folder.map(Path::to_path_buf).into_iter().chain(removed).map(|folder| crate::relay::store::secrets_named(&Store::taken_away(&folder).relay_dir())).find(|named| !named.names.is_empty()).unwrap_or_default();
    for (name, kind) in entries(&dir)? {
        if !kind.is_file() || name.starts_with('.') {
            continue;
        }
        if name == crate::outside::settings::FILE || relay.names.contains(&name) || is_database_password(&name) {
            found.passwords.push(name);
        } else if !is_own(&name) {
            found.keys.push(name);
        }
    }
    Ok(found)
}

/// The folders of `host` in `sites/.removed`, the oldest first.
fn removed_of(root: &Path, host: &str) -> Result<Vec<PathBuf>, Failure> {
    let mut names: Vec<(u64, u32, PathBuf)> = Vec::new();
    if let Some(removed) = below(root, &["sites", ".removed"])? {
        for (name, kind) in entries(&removed)? {
            let Some((of, time, number)) = host_of_removed(&name).filter(|_| kind.is_dir()) else { continue };
            if of == host {
                names.push((time, number, removed.join(&name)));
            }
        }
    }
    names.sort();
    Ok(names.into_iter().map(|(_, _, folder)| folder).collect())
}

/// The files with people in a folder of a website, and the names under which they are kept.
pub(crate) fn people(folder: &Path) -> Result<Vec<(PathBuf, &'static str)>, Failure> {
    let store = Store::taken_away(folder);
    let mut found = Vec::new();
    for (path, name) in [(crate::visitor::journal::file(&store), "visitors.txt"), (crate::visitor::access::file(&store), "access.txt")] {
        if is_file(&path)? {
            found.push((path, name));
        }
    }
    Ok(found)
}

/// The removed folders of `host` that hold people, without `place`, which is the one that the list tells of anyway. The folder of its name.
pub(crate) fn earlier_of(root: &Path, host: &str, place: Option<&Path>) -> Result<Vec<(String, PathBuf)>, Failure> {
    let mut found = Vec::new();
    for folder in removed_of(root, host)? {
        if Some(folder.as_path()) == place || people(&folder)?.is_empty() {
            continue;
        }
        let name = folder.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        found.push((name, folder));
    }
    Ok(found)
}

/// The files that go when the website `host` is taken away: the folder of the certificate in each of its removed folders, and the passwords of other
/// services.
///
/// # Errors
///
/// As [`look`].
pub(crate) fn doors(proxy: &Store, host: &str) -> Result<Vec<PathBuf>, Failure> {
    let root = proxy.room_root();
    let mut found = Vec::new();
    for folder in &removed_of(root, host)? {
        if let Some(tls) = Store::taken_away(folder).bundle_file().parent() {
            if let Some(tls) = tls.file_name().and_then(|name| name.to_str()).map(|name| below(folder, &[name])).transpose()?.flatten() {
                found.push(tls);
            }
        }
    }
    found.extend(secrets(root, host, None)?.passwords.iter().map(|name| proxy.secrets_dir().join(host).join(name)));
    Ok(found)
}

/// The names under which the owner sets the way to a database outside of the servers; the proxy never makes one of these itself.
pub(crate) fn is_database_password(name: &str) -> bool {
    matches!(name, "MYSQL_PASSWORD" | "DATABASE_URL") || name.starts_with("DB_")
}

/// The folders of all networks that this server has been in, the one it is in first. Each comes with the folder of the app runner for it (`runner` is its home).
fn folders_of(proxy: &Store, runner: Option<&Path>) -> Result<Vec<Part>, Failure> {
    Ok(Served::look(proxy)?.folders().into_iter().map(|(from, store)| Part { runner: runner.map(|home| runner_says::home_in(home, &store)), from, store }).collect())
}

/// The folder of one network.
struct Part {
    from: Option<rooms::RoomName>,
    store: Store,
    runner: Option<PathBuf>,
}

/// Lists what this server has in the folder of the network that it is in, and then in the ones of the networks that it went out of: `runner` is the home of the
/// app runner when there is one, `only` one website.
///
/// # Errors
///
/// An IO failure (74) for whatever cannot be read, and `link` for a link where a folder has to be: a list with a gap would let somebody agree to lose
/// what it does not name.
pub fn look(proxy: &Store, runner: Option<&Path>, only: Option<&str>) -> Result<Listing, Failure> {
    let mut sites = Vec::new();
    for part in folders_of(proxy, runner)? {
        look_in(&part, only, &mut sites)?;
    }
    Ok(Listing { sites })
}

fn look_in(part: &Part, only: Option<&str>, sites: &mut Vec<SiteHas>) -> Result<(), Failure> {
    let (root, runner) = (part.store.room_root(), part.runner.as_deref());
    for (host, place) in places(root, runner)? {
        if only.is_some_and(|only| only != host) {
            continue;
        }
        let folder = place.folder.as_deref();
        let version = match folder.map(version_of).transpose()?.flatten() {
            Some((number, name)) => {
                let dir = folder.unwrap_or(root).join("versions").join(name);
                let signed = dir.join(SIGNED_FILE);
                Some((number, if is_file(&signed)? { Amount { files: 1, bytes: fs::symlink_metadata(&signed).map_err(|error| trouble(&signed, &error))?.len(), others: 0 } } else { amount(&dir)? }))
            }
            None => None,
        };
        let mut data = Vec::new();
        let mut replaced = Amount::default();
        if let Some(runner) = runner {
            if let Some(dir) = below(runner, &["mounts", &host])? {
                for (name, kind) in entries(&dir)? {
                    let here = dir.join(&name);
                    if kind.is_dir() {
                        data.push((name, amount(&here)?));
                    } else {
                        let meta = fs::symlink_metadata(&here).map_err(|error| trouble(&here, &error))?;
                        data.push((name, if kind.is_file() { Amount { files: 1, bytes: meta.len(), others: 0 } } else { Amount { others: 1, ..Amount::default() } }));
                    }
                }
            }
            if let Some(dir) = below(runner, &["old", &host])? {
                replaced = amount(&dir)?;
            }
        }
        let Secrets { keys, passwords } = secrets(root, &host, folder)?;
        let certificate = match folder {
            Some(folder) => is_file(&Store::taken_away(folder).bundle_file())?,
            None => false,
        };
        let visitors = match folder {
            Some(folder) => is_file(&crate::visitor::journal::file(&Store::taken_away(folder)))?,
            None => false,
        };
        let access = match folder {
            Some(folder) => is_file(&crate::visitor::access::file(&Store::taken_away(folder)))?,
            None => false,
        };
        let earlier = earlier_of(root, &host, folder)?.into_iter().map(|(name, _)| name).collect();
        sites.push(SiteHas { host, from: part.from, standing: place.standing, version, data, replaced, keys, passwords, certificate, visitors, access, earlier });
    }
    Ok(())
}

/// `azproxy keep`: the list as one line `KEEP={...}`, and with `--to DIR` the folder where all of it lies now, `KEPT=PATH`, or `KEPT=` for a
/// server without a website. `remove` and `site remove` run it on the server.
///
/// # Errors
///
/// As [`look`] and `save::save`.
pub(crate) fn command(parsed: &crate::args::Parsed, now: u64, out: &mut dyn io::Write) -> Result<i32, Failure> {
    let folder = |flag: &str| parsed.value(flag).map(|text| std::path::absolute(text).map_err(|error| Failure::io(text, &error))).transpose();
    let root = folder("root")?.unwrap_or_else(|| PathBuf::from(crate::config::DEFAULT_ROOT));
    let runner = folder("runner-home")?;
    let only = parsed.value("site");
    if only.is_some_and(|host| !valid_site_name(host)) {
        return Err(Failure::usage("keep: --site is a host name in lower case letters, digits, - and ."));
    }
    let say = |out: &mut dyn io::Write, line: String| writeln!(out, "{line}").map_err(|error| Failure::io("the output", &error));
    // A server that nobody has set up has nothing.
    let proxy = if root.exists() { Some(rooms::open(&root)?) } else { None };
    match folder("to")? {
        None => say(out, format!("KEEP={}", proxy.map_or_else(|| Ok(Listing { sites: Vec::new() }), |proxy| look(&proxy, runner.as_deref(), only))?.to_json()))?,
        #[cfg(feature = "server")]
        Some(to) if only.is_none() => {
            let kept = proxy.map(|proxy| save::save(&proxy, runner.as_deref(), &to, now)).transpose()?.flatten();
            say(out, format!("KEPT={}", kept.map(|path| path.display().to_string()).unwrap_or_default()))?;
        }
        Some(_) => {
            let _ = now;
            return Err(Failure::usage("keep: --to keeps what the whole server has: leave --site out"));
        }
    }
    Ok(exit::OK)
}

#[cfg(test)]
#[path = "takeaway_test.rs"]
mod tests;
