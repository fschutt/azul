//! The certificate authorities of a guest: one dated file, `ca-bundle` of the tool store, that the programs of a job trust. When an
//! authority is dropped, this file is replaced and nothing else.
//!
//! The file is the newest that the signed list names. azci carries one of its own (`libs/azci-tools/ca-bundle/ca-bundle.pem`), which is
//! the floor: a machine that never reached the store has it, and an older one of the store is not taken in its place. The file goes to
//! another machine with the job, as the other files of the job do.
//!
//! A guest gets it as a folder, read-only, at the places where programs look by themselves: [`MOUNTS`]. Both mounts of `/etc/ssl` are
//! needed: the packages python, php and wget bring lists of their own there, and python's lies in `/etc/ssl/certs`, which a mount of
//! `/etc/ssl` alone does not cover.
//!
//! Some programs have to be told. Those written in Go look at no place in a guest and read `SSL_CERT_FILE`. PHP takes the file for its
//! streams from a setting ([`PHP`]). node and pip bring a list of their own: node only adds to it, whatever variable names the file, so a
//! script takes the list out before the program starts ([`NODE`]); pip adds its list to that of the system unless its settings say
//! otherwise ([`PIP`]).
//!
//! What a job sets itself stays. So azci sets no variable that is stronger than a weaker way to say the same: `REQUESTS_CA_BUNDLE`
//! would win over the `cert` of a pip.conf and over `session.verify` of a script, `CURL_CA_BUNDLE` over an `SSL_CERT_FILE` of the job.
//! Behind a door that ends every connection itself only its own authority is right, and there those are set too ([`BEHIND_A_DOOR`]).

use std::{
    fs,
    path::{Path, PathBuf},
};

use azlin_secrets::Transport;

use crate::{
    job::{Spec, Store},
    replicate::{self, Setup},
    runner::registry_name,
    tool_use::{self, Used},
    tools_list::Guard,
};

/// The name of the file in the tool store.
pub static NAME: &str = "ca-bundle";
/// The file that azci carries, with the version and the digest of its row in `tools.json`.
static OWN: &[u8] = include_bytes!("../../azci-tools/ca-bundle/ca-bundle.pem");
static OWN_VERSION: &str = "2026-12-03";
static OWN_DIGEST: &str = "sha384:6d4ddd51cc8b9fd136651ad0bac4f9014d6d1b635489cb2ae0051005d84b8337cae30065b20d2b8a4b5283625d1d0a8f";
/// The target of the row, as of every file of a guest.
static TARGET: &str = "wasm32-wasix";
/// A larger file is no list of authorities.
const LARGEST: u64 = 4 << 20;

/// Loaded by node before the program: sets its authorities to those of the file, and to those of a `NODE_EXTRA_CA_CERTS` of the job.
static NODE: &str = include_str!("../../azci-tools/ca-bundle/node.js");
/// Loaded by [`NODE`]: chmod and the mode of a new file, which the node of the tool store takes and does not set.
static NODE_MODES: &str = include_str!("../../azci-tools/ca-bundle/modes.js");
static PHP: &str = include_str!("../../azci-tools/ca-bundle/php.ini");
static PIP: &str = include_str!("../../azci-tools/ca-bundle/pip.conf");

/// The names under which the folder holds the file.
static NAMES: [&str; 4] = ["ssl/cert.pem", "ssl/cacert.pem", "ssl/certs/ca-certificates.crt", "ssl/certs/ca-bundle.crt"];
static FILES: [(&str, &str); 4] = [("ssl/azci/node.js", NODE), ("ssl/azci/modes.js", NODE_MODES), ("ssl/azci/php.ini", PHP), ("pip/pip.conf", PIP)];
/// The parts of the folder and where every guest sees them.
static MOUNTS: [(&str, &str); 2] = [("ssl", "/etc/ssl"), ("ssl/certs", "/etc/ssl/certs")];
/// Those of the guests that have a tool.
static MOUNTS_OF: [(&str, (&str, &str)); 1] = [("python", ("pip", "/etc/xdg/pip"))];
/// The file as a guest sees it.
pub static FILE: &str = "/etc/ssl/certs/ca-certificates.crt";
/// The variables of the guests that have a tool, besides `SSL_CERT_FILE`, which every guest has.
static VARIABLES_OF: [(&str, (&str, &str)); 4] = [
    ("node", ("NODE_OPTIONS", "--require /etc/ssl/azci/node.js")),
    ("node-quickjs", ("NODE_OPTIONS", "--require /etc/ssl/azci/node.js")),
    ("php", ("PHP_INI_SCAN_DIR", "/etc/ssl/azci")),
    ("wasix-php", ("PHP_INI_SCAN_DIR", "/etc/ssl/azci")),
];
/// Set to [`FILE`] as well where one authority is the only right one: the ways to name a file that win over others.
static BEHIND_A_DOOR: [&str; 8] =
    ["CURL_CA_BUNDLE", "REQUESTS_CA_BUNDLE", "PIP_CERT", "NODE_EXTRA_CA_CERTS", "GIT_SSL_CAINFO", "CARGO_HTTP_CAINFO", "AWS_CA_BUNDLE", "DENO_CERT"];

/// The cargo of the store has no TLS and asks a proxy for everything: it is told where the door is on the loopback of the job.
static CARGO_PROXY: &str = "CARGO_HTTP_PROXY";

/// What a guest is given to trust.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trust {
    /// The folder of the host with [`NAMES`] and [`FILES`].
    pub folder: PathBuf,
    /// Whether the engine can keep the guest from writing there. A folder that it can write to is one of its own job.
    pub read_only: bool,
    /// The folder holds the authority of a door and no other.
    pub door: bool,
}

pub fn is_bundle(used: &Used) -> bool {
    used.name == NAME && !used.package
}

/// The file that azci carries, as a file of a job.
fn own() -> Used {
    Used { name: NAME.to_string(), digest: OWN_DIGEST.to_string(), package: false }
}

/// Puts the file that azci carries among the files of the tools.
fn lay_out_own(store: &Store) -> Result<Used, String> {
    let used = own();
    if !tool_use::has(store, &used) {
        tool_use::take(store, &used, OWN)?;
    }
    Ok(used)
}

/// The file for a job that starts on this machine. A store of the user's own is the user's choice, whatever the date of its file; without
/// one the highest version of the signed list is taken when it is newer than the one azci carries. When the newest does not come, the
/// newest that this machine has is taken, and the job says so. A file that the list has withdrawn is never taken.
pub fn bring(store: &Store, setup: &Setup, transport: &dyn Transport, guard: &Guard, say: &mut dyn FnMut(String)) -> Result<Used, String> {
    let folder = tool_use::folder(store);
    let used = |found: replicate::Brought| Used { name: found.tool.name, digest: found.digest, package: false };
    if let Some(location) = &setup.own {
        let held = replicate::tools_of(location, transport, setup.scratch.join("ca"))?;
        let newest = held.iter().filter(|tool| tool.name == NAME && tool.target == TARGET).max_by_key(|tool| replicate::order(&tool.version));
        if let Some(tool) = newest {
            let found = replicate::bring_build(setup, transport, (NAME, &tool.version, TARGET), &folder, say)?;
            return found.map(used).ok_or_else(|| format!("{NAME} {} left your tool store while the job was made", tool.version));
        }
        return lay_out_own(store);
    }
    let newer: Vec<String> = guard.versions(NAME, TARGET).into_iter().filter(|version| replicate::order(version) > replicate::order(OWN_VERSION)).collect();
    let kept_only = Setup { own: None, cache: setup.cache.clone(), master: None, scratch: setup.scratch.clone() };
    for (at, version) in newer.iter().enumerate() {
        // the store is asked for the newest only
        let from = if at == 0 { setup } else { &kept_only };
        let why = match replicate::bring_build_with(from, transport, (NAME, version, TARGET), &folder, guard, say) {
            Ok(Some(found)) => return Ok(used(found)),
            Ok(None) => "the store does not have it".to_string(),
            Err(why) => why,
        };
        if at == 0 {
            say(format!("the certificate authorities of {version} did not come, this job has an older list: {why}"));
        }
    }
    still_good(guard)?;
    lay_out_own(store)
}

/// An error when the signed list has withdrawn the file that azci carries.
pub fn still_good(guard: &Guard) -> Result<(), String> {
    match guard.withdrawn(OWN_DIGEST) {
        None => Ok(()),
        Some(why) => Err(format!("the certificate authorities of {OWN_VERSION} that this azci carries are {why}. A newer list is in the tool store: connect to the internet, or run azci update")),
    }
}

/// Whether a file that came with a job is the one that this azci carries: it needs no line of the signed list.
pub fn is_own(used: &Used) -> bool {
    *used == own()
}

/// The folder for a guest. `tools` are the files of the job; one that came without a CA file gets the one that azci carries. With `only`
/// (the certificates of a door, as PEM) the folder holds these and no other. Such a folder, and one that the engine lets the guest write
/// to (`read_only` is false), is made in the folder of the job; the others are shared by all jobs with the same file.
pub fn trust(store: &Store, tools: &[Used], job_folder: &Path, only: Option<&str>, read_only: bool) -> Result<Trust, String> {
    if let Some(pem) = only {
        if !pem.contains("-----BEGIN CERTIFICATE-----") {
            return Err("the authority of the door is no certificate".to_string());
        }
        let folder = job_folder.join("ca");
        fill(&folder, pem.as_bytes())?;
        return Ok(Trust { folder, read_only, door: true });
    }
    let used = match tools.iter().find(|used| is_bundle(used)) {
        Some(used) if !is_own(used) => used.clone(),
        // the one that azci carries is never missing
        _ => lay_out_own(store)?,
    };
    let file = tool_use::blob(store, &used);
    let read = || crate::fsio::read_capped(&file, LARGEST as usize);
    if !read_only {
        let folder = job_folder.join("ca");
        fill(&folder, &read()?)?;
        return Ok(Trust { folder, read_only, door: false });
    }
    let parts: Vec<&[u8]> = std::iter::once(used.digest.as_bytes()).chain(FILES.iter().map(|(_, text)| text.as_bytes())).collect();
    let folder = tool_use::folder(store).join("ca").join(crate::cache::id_of(azul_crypto::hash::HashRole::Id, &parts));
    if !folder.is_dir() {
        // under a name of its own until it is whole; of two jobs that make it at the same time the first one stays
        let part = folder.with_extension(format!("{}-{}.part", std::process::id(), crate::clock::now_ns()));
        fill(&part, &read()?)?;
        if let Err(why) = fs::rename(&part, &folder) {
            let _ = fs::remove_dir_all(&part);
            if !folder.is_dir() {
                return Err(crate::fsio::io_error(&folder, &why));
            }
        }
    }
    Ok(Trust { folder, read_only, door: false })
}

fn fill(folder: &Path, authorities: &[u8]) -> Result<(), String> {
    let files = NAMES.iter().map(|name| (*name, authorities)).chain(FILES.iter().map(|(name, text)| (*name, text.as_bytes())));
    for (name, bytes) in files {
        let file = folder.join(name);
        let above = file.parent().unwrap_or(folder);
        fs::create_dir_all(above).map_err(|e| crate::fsio::io_error(above, &e))?;
        fs::write(&file, bytes).map_err(|e| crate::fsio::io_error(&file, &e))?;
    }
    Ok(())
}

/// Whether the guest may have the tool. A package that Wasmer takes from its registry can be any of them.
fn has(spec: &Spec, tool: &str) -> bool {
    spec.tools.iter().any(|used| used.name == tool) || spec.packages.iter().any(|package| registry_name(package))
}

/// The folders of the guest, as arguments of the engine.
pub fn volumes(trust: &Trust, spec: &Spec) -> Vec<String> {
    let flag = if trust.read_only { "--volume-ro" } else { "--volume" };
    // pip follows an SSL_CERT_FILE of the job only without these settings
    let named = |variable: &str| spec.variables.iter().any(|(name, _)| name == variable);
    let own = !trust.door && (named("SSL_CERT_FILE") || named("SSL_CERT_DIR"));
    let of_tools = MOUNTS_OF.iter().filter(|(tool, _)| !own && has(spec, tool)).map(|(_, mount)| mount);
    MOUNTS
        .iter()
        .chain(of_tools)
        .flat_map(|(part, place)| [flag.to_string(), format!("{}:{place}", trust.folder.join(part).display())])
        .collect()
}

/// The variables of the guest. The caller leaves out those that the job sets, and appends `NODE_OPTIONS` to the one of the job.
pub fn variables(trust: &Trust, spec: &Spec) -> Vec<(String, String)> {
    let mut out = vec![("SSL_CERT_FILE", FILE)];
    for (tool, variable) in VARIABLES_OF {
        if has(spec, tool) && !out.contains(&variable) {
            out.push(variable);
        }
    }
    if trust.door {
        out.extend(BEHIND_A_DOOR.iter().map(|name| (*name, FILE)));
    }
    let mut out: Vec<(String, String)> = out.into_iter().map(|(name, value)| (name.to_string(), value.to_string())).collect();
    if trust.door && has(spec, "cargo") {
        out.push((CARGO_PROXY.to_string(), format!("http://127.0.0.1:{}", crate::door::LOOPBACK_PORT)));
    }
    out
}

#[cfg(test)]
#[path = "guest_ca_test.rs"]
mod tests;
