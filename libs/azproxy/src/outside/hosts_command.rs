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
    let site = Store::new(&root_of(parsed, "hosts")?).site(host)?;
    if !site.root().is_dir() {
        return Err(Failure::new(exit::REFUSED, "no-site", format!("this proxy has no site {host}")));
    }
    let answer = status(&site, host)?;
    say(out, &if parsed.has("json") { format!("{answer}\n") } else { answer_text(&answer) })?;
    Ok(exit::OK)
}

fn status(site: &Store, host: &str) -> Result<Value, Failure> {
    let (file, log) = (site.hosts_file(), site.hosts_log_file());
    let versions: Value = if file.is_file() {
        serde_json::from_slice(&perm::read_capped(&file, MOST_BYTES)?).map_err(|error| Failure::new(exit::FAILED, "hosts-list", format!("{}: {error}", file.display())))?
    } else {
        json!([])
    };
    let refused = if log.is_file() { audit::newest(&log, LAST).map_err(|why| Failure::new(exit::FAILED, "hosts-log", why))? } else { Vec::new() };
    let mut lines: Vec<String> = versions
        .as_array()
        .into_iter()
        .flatten()
        .map(|one| {
            let names: Vec<&str> = one["hosts"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            format!("version {} reaches {}", one["version"], names.join(", "))
        })
        .collect();
    if lines.is_empty() {
        lines.push(format!("the app of {host} reaches no host"));
    }
    lines.extend(refused.iter().map(|line| format!("{} refused {}: {}", crate::http::http_date(line.ts), if line.stmt.is_empty() { "a request" } else { &line.stmt }, line.reason)));
    let refused: Vec<Value> = refused.iter().map(|line| json!({ "at": line.ts, "host": line.stmt, "is": line.kind, "words": line.reason })).collect();
    Ok(json!({ "ok": true, "versions": versions, "refused": refused, "message": lines.join("\n") }))
}

#[cfg(test)]
#[path = "hosts_command_test.rs"]
mod tests;
