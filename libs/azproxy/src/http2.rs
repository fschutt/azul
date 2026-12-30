//! `azproxy http2 (on | off | status) [HOST]`: the owner's switch for HTTP/2, for one site or for every site of a server. It is on until
//! somebody switches it off. Off is a file in the folder of the site or of the server, and the proxy looks at it every second. From then on a
//! new connection is offered HTTP/1.1 alone, in the handshake, so a browser speaks that from its first request. A connection that is open ends
//! as it began.

use std::{
    collections::BTreeSet,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        PoisonError, RwLock,
    },
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use serde_json::json;

use crate::{
    args::Parsed,
    changes::{self, Change},
    cli::{say, Env},
    relay::command::root_of,
    store::{valid_site_name, Store},
};

/// What the owner said about a site.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Said {
    #[default]
    On,
    /// Off for this site.
    Off,
    /// Off for every site of the server.
    OffForServer,
}

impl Said {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Said::On => "on",
            Said::Off => "off",
            Said::OffForServer => "off-server",
        }
    }

    /// The word of a server; one that says nothing has no switch, so it is on.
    #[must_use]
    pub fn of_word(word: Option<&str>) -> Said {
        [Said::Off, Said::OffForServer].into_iter().find(|said| Some(said.word()) == word).unwrap_or_default()
    }
}

/// The file that says off, in the folder of a site or of the server.
fn file(folder: &Path) -> PathBuf {
    folder.join("http2-off")
}

/// `None` when nobody can look now.
fn is_off(folder: &Path) -> Option<bool> {
    file(folder).try_exists().ok()
}

/// What is written down for a site.
#[must_use]
pub fn said(site: &Store) -> Said {
    if is_off(site.base_root()) == Some(true) {
        Said::OffForServer
    } else if is_off(site.root()) == Some(true) {
        Said::Off
    } else {
        Said::On
    }
}

/// The switch as the handshakes read it.
#[derive(Debug, Default)]
pub struct Switch {
    all_off: AtomicBool,
    off: RwLock<BTreeSet<String>>,
}

impl Switch {
    /// Looks at the files of the server and of its sites. What cannot be looked at stays as it was.
    pub fn look<'a>(&self, server: &Path, sites: impl Iterator<Item = (&'a str, &'a Store)>) {
        if let Some(off) = is_off(server) {
            self.all_off.store(off, Ordering::SeqCst);
        }
        let before = self.off.read().unwrap_or_else(PoisonError::into_inner).clone();
        let now: BTreeSet<String> = sites.filter(|(host, site)| is_off(site.root()).unwrap_or_else(|| before.contains(*host))).map(|(host, _)| host.to_string()).collect();
        if now != before {
            *self.off.write().unwrap_or_else(PoisonError::into_inner) = now;
        }
    }

    /// Whether a client that names `host` in the handshake (SNI, in lower case) is offered HTTP/2.
    #[must_use]
    pub fn is_on(&self, host: Option<&str>) -> bool {
        !self.all_off.load(Ordering::SeqCst) && host.is_none_or(|host| !self.off.read().unwrap_or_else(PoisonError::into_inner).contains(host))
    }
}

/// Runs the command, here with `--root DIR` or on the servers that are named.
///
/// # Errors
///
/// A usage failure (64), a refusal (2) for a site that is not there, the failures of the disk or of the connection.
pub fn run(parsed: &Parsed, env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    let words: Vec<&str> = parsed.positionals.iter().map(String::as_str).collect();
    let (word, host) = match words.as_slice() {
        [word] => (*word, None),
        [word, host] => (*word, Some(*host)),
        _ => ("", None),
    };
    if !["on", "off", "status"].contains(&word) {
        return Err(Failure::usage("http2: say on, off or status, and the host when it is for one site: azproxy http2 off HOST --network NAME"));
    }
    if let Some(host) = host.filter(|host| !valid_site_name(host)) {
        return Err(Failure::usage(format!("{host:?} is not a host name: use lower case letters, digits, - and . (for example pages.example.org)")));
    }
    #[cfg(feature = "install")]
    if let Some(servers) = crate::relay::remote::servers_of(parsed)? {
        let words: Vec<&str> = ["http2", word].into_iter().chain(host).chain(["--json"]).collect();
        return crate::relay::remote::run_on(env, &servers, &words, parsed.has("json"), out);
    }
    let done = here(parsed, env, word, host, out);
    crate::relay::command::said(parsed, out, done)
}

fn here(parsed: &Parsed, env: &Env, word: &str, host: Option<&str>, out: &mut dyn Write) -> Result<i32, Failure> {
    let server = Store::open(&root_of(parsed, "http2")?)?;
    let site = host.map(|host| server.site(host)).transpose()?;
    if let Some(host) = host.filter(|_| site.as_ref().is_some_and(|site| !site.root().is_dir())) {
        return Err(Failure::new(exit::REFUSED, "no-site", format!("this proxy has no site {host}")));
    }
    let folder = site.as_ref().map_or_else(|| server.base_root(), Store::root);
    let path = file(folder);
    let was = path.exists();
    match word {
        "on" if was => std::fs::remove_file(&path).map_err(|error| Failure::io(&path.display().to_string(), &error))?,
        "off" => perm::write_file(&path, b"switched off by the owner\n", 0o600, true)?,
        _ => {}
    }
    if word != "status" && was != (word == "off") {
        changes::note_or_say(server.root(), env.now, &Change { who: &changes::login(env), what: changes::what::SETTINGS, site: host.unwrap_or_default(), name: "http2", more: word });
    }
    let (on, text) = match (host, site) {
        (Some(host), Some(site)) => match said(&site) {
            Said::On => (true, format!("HTTP/2 is on for {host}")),
            Said::Off => (false, format!("HTTP/2 is off for {host}")),
            Said::OffForServer => (false, format!("HTTP/2 is off for {host}, as for every site of the server")),
        },
        _ if is_off(server.root()) == Some(true) => (false, "HTTP/2 is off for every site of the server".to_string()),
        _ => {
            let off: Vec<String> = server.site_names().into_iter().filter(|host| server.site(host).is_ok_and(|site| said(&site) == Said::Off)).collect();
            (true, if off.is_empty() { "HTTP/2 is on".to_string() } else { format!("HTTP/2 is on, and off for {}", off.join(", ")) })
        }
    };
    say(out, &if parsed.has("json") { crate::json::pretty(&json!({ "ok": true, "on": on, "message": text })) } else { format!("{text}\n") })?;
    Ok(exit::OK)
}

#[cfg(test)]
#[path = "http2_test.rs"]
mod tests;
