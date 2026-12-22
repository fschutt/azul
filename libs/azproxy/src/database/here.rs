//! `azproxy database here --site HOST --root DIR`: what this server knows about the database of a site, for the owner's computer.

use std::path::Path;

use azdrive_cli::tools::exit::{self, Failure};
use serde_json::{json, Value};

use super::copies;
use crate::{
    relay::store::{fs_missing, load_config},
    store::Store,
};

/// What `here` answers, as JSON: `site` (whether it is here), `app` (whether it runs a program), `bound` (its database: address, TLS,
/// alias, secret), `damaged`, `copies` (backups that this server holds for another one).
///
/// # Errors
///
/// A usage failure (64) for a name that is no host.
pub fn answer(root: &Path, host: &str) -> Result<Value, Failure> {
    let store = Store::new(root);
    let site = store.site(host)?;
    let folder = site.relay_dir();
    let config = if fs_missing(&folder.join("config.toml")) { None } else { Some(load_config(&folder)) };
    let bound = config.as_ref().and_then(|config| config.as_ref().ok()).map(|config| {
        json!({ "address": config.address, "tls": config.tls.word(), "lend": config.lend, "alias": config.alias, "secret": config.secret_name, "browser": config.browser.word() })
    });
    let copies: Vec<Value> = copies::held(root, host).iter().map(|copy| json!({ "name": copy.name, "bytes": copy.bytes })).collect();
    Ok(json!({
        "site": site.root().is_dir(),
        "app": site.root().is_dir() && has_app(&site),
        "bound": bound,
        "damaged": config.is_some_and(|config| config.is_err()),
        "copies": copies,
    }))
}

/// Whether the live version of the site runs a program.
fn has_app(site: &Store) -> bool {
    site.current().ok().flatten().and_then(|dir| crate::site::Site::load(&dir).ok()).is_some_and(|live| live.meta.as_ref().is_some_and(|meta| meta.run.is_some()))
}

/// The refusal of a command that names no site of this server.
pub(super) fn no_site(host: &str, server: &str) -> Failure {
    Failure::new(exit::REFUSED, "database-no-site", format!("{host} is not a site of {server}: publish it there first"))
}

#[cfg(test)]
#[path = "here_test.rs"]
mod tests;
