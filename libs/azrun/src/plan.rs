//! What one instance needs to know: the announcement of the proxy (which site, which version, where its files are, which secrets
//! are set) and the `[run]`, `[health]` and the other tables of the version's `sdt.toml`, read with the reader of azlin-sdt.
//!
//! The proxy has checked the file (signature, digests, caps) before it announces it, so azrun reads the `sdt.toml` of the version
//! folder as the file that was signed. The announcement is JSON with a cap; every name in it is checked again here, because the
//! socket is the one place where text from outside the program becomes a path and a command.

use std::path::{Component, Path, PathBuf};

use azlin_sdt::{
    limits::Limits as SdtLimits,
    sitefile,
    sitemeta::{self, Kind, Mode as SdtMode, Options, SiteMeta, Source},
    sitemeta_run::{Health, Run},
};

use crate::outside::Outside;

/// How a version takes part: it becomes the live one, it waits to be switched, or it is a preview.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Starts and becomes the live version as soon as it is healthy.
    Live,
    /// Starts and stays until a switch call makes it live.
    Candidate,
    /// Starts on the folders its mounts name for a preview and stops after the idle minutes.
    Preview,
}

impl Mode {
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Mode::Live => "live",
            Mode::Candidate => "candidate",
            Mode::Preview => "preview",
        }
    }
}

/// The call that announces a version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Announce {
    pub site: String,
    pub version: u64,
    /// The folder of the version: `sdt.toml` and `tree/` are in it.
    pub dir: PathBuf,
    pub mode: Mode,
    /// The secrets that are set for the site, by name.
    pub secrets: Vec<(String, String)>,
    /// The way to the database of the site, for a site that has one behind the SQL relay of the proxy.
    pub relay: Option<RelayLink>,
    /// The other ways out of the sandbox; `None` for an app that is not behind a proxy.
    pub outside: Option<Outside>,
    /// A preview that a deploy key brought: it never works on the folders of the site, also while nothing is live yet. Whoever may only show a
    /// preview would else leave an admin of their own behind for the first version.
    pub apart: bool,
}

/// The way of an app to its database: a socket of the proxy that speaks the MySQL protocol, and the sign-in that is for this app alone.
/// The guest has no Unix sockets, so the runner opens a port on the loopback of its own network and passes it on ([`crate::dbdoor`]).
#[derive(Clone, PartialEq, Eq)]
pub struct RelayLink {
    pub socket: PathBuf,
    pub user: String,
    pub password: String,
    pub database: String,
    /// The port on the loopback, once the runner has opened it.
    pub port: Option<u16>,
    /// The path of the script with which a page of the site asks the database.
    pub client: Option<String>,
}

impl std::fmt::Debug for RelayLink {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("RelayLink").field("socket", &self.socket).field("user", &self.user).field("database", &self.database).field("port", &self.port).finish_non_exhaustive()
    }
}

impl RelayLink {
    /// A short name for this way: an app that was started with another one has to start again. It tells nothing of the password.
    #[must_use]
    pub fn id(&self) -> String {
        let parts = [self.socket.as_os_str().as_encoded_bytes(), b"\0", self.user.as_bytes(), b"\0", self.password.as_bytes(), b"\0", self.database.as_bytes()];
        azlin_sdt::text::hex(&azlin_sdt::suite::Suite::V3.digest(&parts)[..8])
    }

    pub(crate) fn from_json(value: &serde_json::Value) -> Result<RelayLink, String> {
        let text = |name: &str, most: usize| -> Result<String, String> {
            let text = value.get(name).and_then(|v| v.as_str()).ok_or_else(|| format!("\"relay\" needs \"{name}\""))?;
            if text.is_empty() || text.len() > most || text.chars().any(char::is_control) {
                return Err(format!("\"{name}\" of \"relay\" is empty, over {most} bytes, or has a control character"));
            }
            Ok(text.to_string())
        };
        let socket = PathBuf::from(text("socket", 107)?);
        if !plain_absolute(&socket) {
            return Err(format!("the relay socket {} is an absolute path without . and .. parts", socket.display()));
        }
        let client = match value.get("client") {
            None | Some(serde_json::Value::Null) => None,
            Some(_) => Some(text("client", 200)?),
        };
        Ok(RelayLink { socket, user: text("user", 64)?, password: text("password", 256)?, database: text("database", 64)?, port: None, client })
    }

    pub(crate) fn to_json(&self) -> serde_json::Value {
        serde_json::json!({ "socket": self.socket.display().to_string(), "user": self.user, "password": self.password, "database": self.database, "client": self.client })
    }
}

/// A host name: lower-case letters, digits, `-` and `.`, at most 253 bytes.
#[must_use]
pub fn host_ok(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && !host.starts_with(['.', '-'])
        && !host.ends_with(['.', '-'])
        && !host.contains("..")
        && host.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
}

fn secret_name_ok(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.starts_with(|c: char| c.is_ascii_uppercase()) && name.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

/// A path that is absolute and has no `.` or `..` part.
#[must_use]
pub fn plain_absolute(path: &Path) -> bool {
    path.is_absolute()
        && path.components().all(|part| match part {
            Component::RootDir | Component::Normal(_) => true,
            // A letter of Windows, and no name of a device or of another computer.
            Component::Prefix(prefix) => matches!(prefix.kind(), std::path::Prefix::Disk(_)),
            Component::CurDir | Component::ParentDir => false,
        })
}

impl Announce {
    /// Reads the JSON of the call: `{"site":"HOST","version":N,"dir":"/abs/path","mode":"live","secrets":{"NAME":"value"}}`.
    ///
    /// # Errors
    ///
    /// A sentence for a call that is no JSON, lacks a key, or holds a name that is not allowed.
    pub fn from_json(text: &str) -> Result<Announce, String> {
        let value: serde_json::Value = serde_json::from_str(text).map_err(|error| format!("the call is not JSON: {error}"))?;
        let object = value.as_object().ok_or("the call is a JSON object")?;
        let site = object.get("site").and_then(|v| v.as_str()).ok_or("the call needs \"site\": the host of the site")?;
        if !host_ok(site) {
            return Err(format!("site {site:?} is a host name of lower-case letters, digits, - and ."));
        }
        let version = object.get("version").and_then(serde_json::Value::as_u64).ok_or("the call needs \"version\": the number of the version")?;
        let dir = PathBuf::from(object.get("dir").and_then(|v| v.as_str()).ok_or("the call needs \"dir\": the folder of the version")?);
        if !plain_absolute(&dir) || dir.as_os_str().len() > 1024 {
            return Err(format!("dir {} is an absolute path without . and .. parts", dir.display()));
        }
        let mode = match object.get("mode").and_then(|v| v.as_str()) {
            None | Some("live") => Mode::Live,
            Some("candidate") => Mode::Candidate,
            Some("preview") => Mode::Preview,
            Some(other) => return Err(format!("mode {other:?} is live, candidate or preview")),
        };
        let mut secrets = Vec::new();
        if let Some(found) = object.get("secrets") {
            let map = found.as_object().ok_or("\"secrets\" is an object of names and values")?;
            if map.len() > 64 {
                return Err(format!("{} secrets are given and the most is 64", map.len()));
            }
            for (name, value) in map {
                let value = value.as_str().ok_or_else(|| format!("the secret {name} is text"))?;
                if !secret_name_ok(name) {
                    return Err(format!("the secret name {name:?} is written with A-Z, 0-9 and _, starting with a letter"));
                }
                if value.len() > 4096 || value.contains('\0') {
                    return Err(format!("the value of the secret {name} is over 4096 bytes or holds a NUL"));
                }
                secrets.push((name.clone(), value.to_string()));
            }
        }
        let relay = match object.get("relay") {
            None | Some(serde_json::Value::Null) => None,
            Some(value) => Some(RelayLink::from_json(value)?),
        };
        let outside = match object.get("outside") {
            None | Some(serde_json::Value::Null) => None,
            Some(value) => Some(Outside::from_json(value)?),
        };
        let apart = match object.get("apart") {
            None => false,
            Some(value) => value.as_bool().ok_or("\"apart\" is true or false")?,
        };
        Ok(Announce { site: site.to_string(), version, dir, mode, secrets, relay, outside, apart })
    }

    /// The JSON of the call, as the proxy writes it.
    #[must_use]
    pub fn to_json(&self) -> String {
        let secrets: serde_json::Map<String, serde_json::Value> = self.secrets.iter().map(|(name, value)| (name.clone(), serde_json::Value::String(value.clone()))).collect();
        let mut obj = serde_json::json!({ "site": self.site, "version": self.version, "dir": self.dir.display().to_string(), "mode": self.mode.word(), "secrets": secrets });
        if self.apart {
            obj["apart"] = serde_json::Value::Bool(true);
        }
        if let Some(relay) = &self.relay {
            obj["relay"] = relay.to_json();
        }
        if let Some(outside) = &self.outside {
            obj["outside"] = outside.to_json();
        }
        obj.to_string()
    }
}

/// A static route that reads a persistent folder of the site (`from = "mount:NAME"`): the runner answers the files of the folder under
/// `prefix` itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountRoute {
    pub prefix: String,
    pub mount: String,
}

/// One version, ready to be started.
#[derive(Clone, Debug)]
pub struct Plan {
    pub site: String,
    /// The first host of the site: `${HOST}` and the `Host` of the health check.
    pub host: String,
    pub version: u64,
    pub mode: Mode,
    pub dir: PathBuf,
    pub tree: PathBuf,
    pub run: Run,
    pub health: Health,
    pub secrets: Vec<(String, String)>,
    /// The static routes that read a persistent folder, in the order of `sdt.toml`.
    pub statics: Vec<MountRoute>,
    /// The way to the database of the site.
    pub relay: Option<RelayLink>,
    /// The other ways out of the sandbox.
    pub outside: Option<Outside>,
    /// As in [`Announce`].
    pub apart: bool,
}

impl Plan {
    /// Reads the `sdt.toml` of the version folder and makes the plan.
    ///
    /// # Errors
    ///
    /// A sentence when the file cannot be read or parsed, when the site is not of the kind `wasix`, when `tree/` is missing or when a
    /// secret that `[run]` lists is not set.
    pub fn load(announce: &Announce, program_version: &str) -> Result<Plan, String> {
        Plan::load_as(announce, &Options { mode: SdtMode::Built, program_version: program_version.to_string() })
    }

    /// [`Plan::load`] with the reader's options: `Mode::Author` reads the file in the form an author writes it (a folder that is not
    /// packaged, and the tests).
    ///
    /// # Errors
    ///
    /// As [`Plan::load`].
    pub fn load_as(announce: &Announce, options: &Options) -> Result<Plan, String> {
        // The folder of an author has an azproxy.json; a version that the proxy adopted has the signed text.
        if options.mode == SdtMode::Author && announce.dir.join(sitefile::FILE).is_file() {
            let site = sitefile::read(&announce.dir, &options.program_version, &SdtLimits::default()).map_err(|error| error.to_string())?;
            return Plan::from_meta(announce, &site.meta);
        }
        let file = announce.dir.join("sdt.toml");
        let text = std::fs::read_to_string(&file).map_err(|error| format!("{}: {error}", file.display()))?;
        let meta = sitemeta::parse(&text, options, &SdtLimits::default()).map_err(|error| error.to_string())?;
        Plan::from_meta(announce, &meta)
    }

    /// The plan of a version whose `sdt.toml` is read already.
    ///
    /// # Errors
    ///
    /// As [`Plan::load`].
    pub fn from_meta(announce: &Announce, meta: &SiteMeta) -> Result<Plan, String> {
        if meta.site.kind != Kind::Wasix {
            return Err(format!("{} is of the kind {}, and azrun runs the kind wasix", announce.site, meta.site.kind.word()));
        }
        let run = meta.run.clone().ok_or("sdt.toml has no [run] table")?;
        if !run.server {
            return Err("[run] server = false (a program that builds files and has no port) is not run by this version of azrun".to_string());
        }
        let host = meta.site.hosts.first().cloned().ok_or("sdt.toml names no host")?;
        if !meta.site.hosts.iter().any(|name| *name == announce.site) {
            return Err(format!("the site {} is not one of the hosts of this sdt.toml ({})", announce.site, meta.site.hosts.join(", ")));
        }
        let tree = announce.dir.join("tree");
        if !tree.is_dir() {
            return Err(format!("{} is not a folder: the version needs its tree/ before it is announced", tree.display()));
        }
        for name in &run.secrets {
            if !announce.secrets.iter().any(|(have, _)| have == name) {
                return Err(format!("the secret {name} is not set for {}: azproxy set --site {} --secret {name} --network NAME", announce.site, announce.site));
            }
        }
        let secrets: Vec<(String, String)> = announce.secrets.iter().filter(|(name, _)| run.secrets.contains(name)).cloned().collect();
        let health = meta.health.clone().unwrap_or(Health { path: "/".to_string(), expect: vec![200], wait_seconds: run.limits.start_seconds, interval_seconds: 10, fail_after: 3 });
        let statics = meta.routes.statics.iter().filter_map(|route| match &route.from {
            Source::Mount(name) => Some(MountRoute { prefix: route.prefix.clone(), mount: name.clone() }),
            // The proxy gives these before it asks the app.
            Source::Tree | Source::Folder(_) => None,
        });
        let statics: Vec<MountRoute> = statics.collect();
        Ok(Plan { site: announce.site.clone(), host, version: announce.version, mode: announce.mode, dir: announce.dir.clone(), tree, run, health, secrets, statics, relay: announce.relay.clone(), outside: announce.outside.clone(), apart: announce.apart })
    }

    /// The values of the secrets, for the lines of a log to be cleaned of them.
    #[must_use]
    pub fn secret_values(&self) -> Vec<String> {
        self.secrets.iter().map(|(_, value)| value.clone()).chain(self.relay.as_ref().map(|relay| relay.password.clone())).chain(self.outside.iter().flat_map(Outside::passwords)).collect()
    }
}

/// A text with `${HOST}`, `${PORT}` and `${secret:NAME}` filled in. A placeholder that has no value is an error.
///
/// # Errors
///
/// A sentence naming the placeholder that cannot be filled.
pub fn expand(text: &str, host: &str, port: Option<u16>, secrets: &[(String, String)]) -> Result<String, String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("${") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        let end = after.find('}').ok_or("a ${ without its }")?;
        let inside = &after[..end];
        match inside {
            "HOST" => out.push_str(host),
            "PORT" => out.push_str(&port.ok_or("${PORT} is used where the program has no port (a job has none)")?.to_string()),
            _ => {
                let name = inside.strip_prefix("secret:").ok_or_else(|| format!("${{{inside}}} is no placeholder"))?;
                let value = secrets.iter().find(|(have, _)| have == name).map(|(_, value)| value).ok_or_else(|| format!("the secret {name} is not set"))?;
                out.push_str(value);
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

#[cfg(test)]
#[path = "plan_test.rs"]
mod tests;
