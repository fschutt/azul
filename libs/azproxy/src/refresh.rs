//! `azproxy refresh --site HOST`: everything that is kept of a site is old at once, for a change that no server saw: a database that somebody wrote to
//! by another way, a file that was put into the folder of the site. The visitors get the pages of before until the new ones are made, a moment later.
//!
//! The command leaves a file with the time in the folder of the site; the proxy that runs looks for it with every look at the site.

use std::{
    io::Write,
    path::{Path, PathBuf},
};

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

#[cfg(feature = "server")]
mod look;
#[cfg(feature = "server")]
pub use look::Refresh;

static FILE: &str = "refresh.txt";
/// What stands for a write that nobody knows the tables of.
pub(crate) static SOMETHING: &str = "CALL written_past_the_proxy()";

fn file_of(site: &Path) -> PathBuf {
    site.join(FILE)
}

/// Asks for it in the folder of a site; `now` in seconds since 1970.
///
/// # Errors
///
/// The failure of the disk.
pub fn ask(site: &Path, now: u64) -> Result<(), Failure> {
    perm::write_file(&file_of(site), format!("{now}\n").as_bytes(), 0o600, true)
}

/// `azproxy refresh --site HOST (--proxy NAME | --network NAME | --root DIR)`.
///
/// # Errors
///
/// A usage failure (64) for a call that names no server, a refusal (2) for a site that is not there, the failures of the disk or of the connection.
pub fn run(parsed: &Parsed, env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    let host = site_of(parsed, "refresh")?;
    #[cfg(feature = "install")]
    if let Some(servers) = crate::relay::remote::servers_of(parsed)? {
        return crate::relay::remote::run_on(env, &servers, &["refresh", "--site", host, "--json"], parsed.has("json"), out);
    }
    let done = here(parsed, env, host, out);
    said(parsed, out, done)
}

fn here(parsed: &Parsed, env: &Env, host: &str, out: &mut dyn Write) -> Result<i32, Failure> {
    let site = Store::open(&root_of(parsed, "refresh")?)?.site(host)?;
    if !site.root().is_dir() {
        return Err(Failure::new(exit::REFUSED, "no-site", format!("{host} is not a site of this server: publish it first")));
    }
    ask(site.root(), env.now)?;
    let text = format!("every page of {host} is made again");
    say(out, &if parsed.has("json") { crate::json::pretty(&json!({ "ok": true, "message": text })) } else { format!("{text}\n") })?;
    Ok(exit::OK)
}

#[cfg(test)]
#[path = "refresh_test.rs"]
mod tests;
