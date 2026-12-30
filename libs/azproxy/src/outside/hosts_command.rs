//! `azproxy hosts --site HOST`: the hosts that the app of a site reaches, and the ones that it asked for lately and did not get to. The list
//! itself stands in `run.reach` of the signed file, and the owner let it on the site with the version: there is nothing to set here.

use std::{collections::BTreeMap, io::Write};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use serde_json::{json, Value};

use crate::{
    args::Parsed,
    cli::{say, Env},
    relay::{
        audit,
        command::{answer_text, root_of, said, site_of},
    },
    store::Store,
};

/// Why an app did not get to a host, for the file of the proxy and for another program.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    NotUnderstood,
    NotConnect,
    SignIn,
    Port,
    NotListed,
    OldVersion,
    NoAddress,
    NotPublic,
    Here,
    Silent,
    NotTls,
    OtherName,
}

impl Kind {
    pub const ALL: [Kind; 12] = [Kind::NotUnderstood, Kind::NotConnect, Kind::SignIn, Kind::Port, Kind::NotListed, Kind::OldVersion, Kind::NoAddress, Kind::NotPublic, Kind::Here, Kind::Silent, Kind::NotTls, Kind::OtherName];

    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Kind::NotUnderstood => "not-understood",
            Kind::NotConnect => "not-connect",
            Kind::SignIn => "sign-in",
            Kind::Port => "port",
            Kind::NotListed => "not-listed",
            Kind::OldVersion => "old-version",
            Kind::NoAddress => "no-address",
            Kind::NotPublic => "not-public",
            Kind::Here => "here",
            Kind::Silent => "silent",
            Kind::NotTls => "not-tls",
            Kind::OtherName => "other-name",
        }
    }

    /// The one with this word; `None` is a word that this version does not know.
    #[must_use]
    pub fn of_word(word: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| kind.word() == word)
    }
}

/// The refused hosts that are shown.
const LAST: usize = 20;
/// The bytes of the list: 32 names of a version, and as many versions as a site shows at once.
const MOST_BYTES: u64 = 256 * 1024;

/// Writes down what the door lets through now.
///
/// # Errors
///
/// The failure of the disk.
pub(super) fn note(store: &Store, lists: &BTreeMap<u64, Vec<String>>) -> Result<(), Failure> {
    let file = store.hosts_file();
    if lists.is_empty() && !file.is_file() {
        return Ok(());
    }
    if let Some(folder) = file.parent() {
        perm::make_private_dir(folder)?;
    }
    let versions: Vec<Value> = lists.iter().map(|(version, hosts)| json!({ "version": version, "hosts": hosts })).collect();
    perm::write_file(&file, Value::Array(versions).to_string().as_bytes(), 0o600, true)
}

/// Runs the command, here with `--root DIR` or on the servers that are named.
///
/// # Errors
///
/// A usage failure (64), a refusal for a site that is not there, the failures of the disk or of the connection.
pub fn run(parsed: &Parsed, env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    let host = site_of(parsed, "hosts")?;
    #[cfg(feature = "install")]
    if let Some(servers) = crate::relay::remote::servers_of(parsed)? {
        return crate::relay::remote::run_on(env, &servers, &["hosts", "--site", host, "--json"], parsed.has("json"), out);
    }
    let _ = env;
    let done = here(parsed, host, out);
    said(parsed, out, done)
}

fn here(parsed: &Parsed, host: &str, out: &mut dyn Write) -> Result<i32, Failure> {
    let site = Store::open(&root_of(parsed, "hosts")?)?.site(host)?;
    if !site.root().is_dir() {
        return Err(Failure::new(exit::REFUSED, "no-site", format!("this proxy has no site {host}")));
    }
    let answer = status(&site, host)?;
    say(out, &if parsed.has("json") { crate::json::pretty(&answer) } else { answer_text(&answer) })?;
    Ok(exit::OK)
}

/// The list that [`note`] wrote; `None` for a text that is none.
fn read(text: &[u8]) -> Option<BTreeMap<u64, Vec<String>>> {
    let value: Value = serde_json::from_slice(text).ok()?;
    let names = |one: &Value| one["hosts"].as_array()?.iter().map(|name| name.as_str().map(str::to_string)).collect::<Option<Vec<_>>>();
    value.as_array()?.iter().map(|one| Some((one["version"].as_u64()?, names(one)?))).collect()
}

/// The hosts of each version that has some.
fn versions(site: &Store) -> Result<BTreeMap<u64, Vec<String>>, Failure> {
    let failed = |why: String| Failure::new(exit::FAILED, "hosts-list", why);
    let file = site.hosts_file();
    // Nothing is written for a site that never had a host.
    let list = if file.is_file() { read(&perm::read_capped(&file, MOST_BYTES)?).ok_or_else(|| failed(format!("{} is no list of hosts", file.display())))? } else { BTreeMap::new() };
    // A list without the hosts of the live version is the one of an earlier version.
    if let Some(live) = site.current()? {
        let meta = crate::site::meta_in(&live)?;
        let hosts = meta.run.map(|run| run.reach).unwrap_or_default();
        let has = meta.generated.and_then(|made| list.get(&made.version));
        if !hosts.is_empty() && has != Some(&hosts) {
            return Err(failed("the list is not written yet: azproxy writes it when it runs, and its log says why it could not".to_string()));
        }
    }
    Ok(list)
}

fn status(site: &Store, host: &str) -> Result<Value, Failure> {
    let log = site.hosts_log_file();
    let versions = versions(site)?;
    let mut refused = if log.is_file() { audit::newest(&log, LAST).map_err(|why| Failure::new(exit::FAILED, "hosts-log", why))? } else { Vec::new() };
    // The log has lines about itself, too.
    refused.retain(|line| line.alias == "hosts");
    let mut lines: Vec<String> = versions.iter().map(|(version, hosts)| format!("version {version} reaches {}", hosts.join(", "))).collect();
    if lines.is_empty() {
        lines.push(format!("the app of {host} reaches no host"));
    }
    lines.extend(refused.iter().map(|line| format!("{} refused {}: {}", crate::http::http_date(line.ts), if line.stmt.is_empty() { "a request" } else { &line.stmt }, line.reason)));
    let refused: Vec<Value> = refused.iter().map(|line| json!({ "at": line.ts, "host": line.stmt, "is": line.kind, "words": line.reason })).collect();
    let versions: Vec<Value> = versions.iter().map(|(version, hosts)| json!({ "version": version, "hosts": hosts })).collect();
    Ok(json!({ "ok": true, "versions": versions, "refused": refused, "message": lines.join("\n") }))
}

#[cfg(test)]
#[path = "hosts_command_test.rs"]
mod tests;
