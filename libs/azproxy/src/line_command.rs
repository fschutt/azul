//! `azproxy line (on | off | status) --site HOST`: the owner's switch for the WebSocket of a site. A site has no line until the owner switches
//! it on; on is a file in the folder of the site, and the proxy looks at it every second. Off ends the sockets that are open and refuses new
//! ones, and a page does not come back before it is loaded again, so a site under attack is quiet a second later, and its pages, its app and
//! its forms go on.

use std::{io::Write, path::PathBuf};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use serde_json::json;

use crate::{
    args::Parsed,
    cli::{say, Env},
    relay::command::{root_of, said, site_of},
    store::Store,
};

fn file(site: &Store) -> PathBuf {
    site.root().join("line-on")
}

/// Whether the owner has switched the line of a site on. A file that cannot be looked at counts as one that is not there.
#[must_use]
pub fn is_on(site: &Store) -> bool {
    matches!(file(site).try_exists(), Ok(true))
}

/// Runs the command, here with `--root DIR` or on the servers that are named.
///
/// # Errors
///
/// A usage failure (64), the failures of the disk or of the connection.
pub fn run(parsed: &Parsed, env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    let host = site_of(parsed, "line")?;
    let word = match parsed.positionals.as_slice() {
        [word] if ["on", "off", "status"].contains(&word.as_str()) => word.as_str(),
        _ => return Err(Failure::usage("line: say on, off or status")),
    };
    #[cfg(feature = "install")]
    if let Some(servers) = crate::relay::remote::servers_of(parsed)? {
        return crate::relay::remote::run_on(env, &servers, &["line", word, "--site", host, "--json"], parsed.has("json"), out);
    }
    let _ = env;
    let done = here(parsed, word, host, out);
    said(parsed, out, done)
}

fn here(parsed: &Parsed, word: &str, host: &str, out: &mut dyn Write) -> Result<i32, Failure> {
    let site = Store::open(&root_of(parsed, "line")?)?.site(host)?;
    if !site.root().is_dir() {
        return Err(Failure::new(exit::REFUSED, "no-site", format!("this proxy has no site {host}")));
    }
    let path = file(&site);
    match word {
        "on" => perm::write_file(&path, b"switched on by the owner\n", 0o600, true)?,
        "off" if path.exists() => std::fs::remove_file(&path).map_err(|error| Failure::io(&path.display().to_string(), &error))?,
        _ => {}
    }
    let text = format!("the line of {host} is {}", if is_on(&site) { "on" } else { "off" });
    say(out, &if parsed.has("json") { crate::json::pretty(&json!({ "ok": true, "on": is_on(&site), "message": text })) } else { format!("{text}\n") })?;
    Ok(exit::OK)
}

#[cfg(test)]
#[path = "line_command_test.rs"]
mod tests;
