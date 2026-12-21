//! The calls of the owner's computer to the relays of servers: each one runs `azproxy relay ... --root ROOT` on the server over the ssh
//! login of its record, as the user the proxy runs as. A secret travels in the script, which ssh reads from its standard input, and
//! reaches the program on its standard input: it is in no argument list, no environment and no file but the one of the server.
//!
//! Every function takes the servers it is for ([`Servers`]) and answers for each of them ([`OnServer`]): the outer error means that
//! nothing was sent, the inner one that this server missed the call.

use std::{
    fs,
    io::Write,
    path::PathBuf,
};

use azdrive_cli::tools::exit::{self, Failure};
use azworkspace_core::{
    ssh::{HostKey, SshTransport, Target},
    stalwart_plan::{sh_quote, values},
};
use azul_crypto::rng::OsRng;
use serde_json::Value;
use zeroize::Zeroizing;

use super::{
    backend::{base64_decode, BackendKind, DbAddress},
    store::{valid_secret_name, BrowserAccess, StatementSummary, WritePolicy},
};
pub use super::{backend::ENGINES, command::Health};
use crate::{
    args::Parsed,
    cli::{say, Env},
    home::{split_login, Home},
    networks,
    random::hex_token,
    remote::{pick, trust_host, Remote, SCRIPT_SECONDS},
    unit::Instance,
};

/// The most characters read of one answer.
const ANSWER_MAX: usize = 1024 * 1024;
/// The most parts of one export (each of 512 KiB).
const MAX_PARTS: usize = 256;

/// Which servers a call is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Servers {
    /// One server installed from this computer.
    Proxy(String),
    /// Every server of a network.
    Network(String),
}

/// What one server answered.
#[derive(Clone, Debug)]
pub struct OnServer<T> {
    pub proxy: String,
    pub result: Result<T, Failure>,
}

/// How the certificate of the database is checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BindTls {
    /// By the authorities the server trusts, and by name.
    System,
    /// By this authority (PEM), and by name.
    CaPem(String),
    /// No TLS: the password and every row cross the network unprotected. Only for a person who chose it.
    Plaintext,
}

/// The database of a site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BindSpec {
    pub site: String,
    /// `main`: a site has one database.
    pub alias: String,
    pub engine: BackendKind,
    pub address: DbAddress,
    pub tls: BindTls,
    /// Whether anything may write: [`WritePolicy::ReadOnly`] or any other value for a database that is written.
    pub access: WritePolicy,
    /// What a visitor's browser may do with approved statements.
    pub browser: BrowserAccess,
    pub secret_name: String,
}

/// The format of an exported audit log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    Json,
    Csv,
}

/// The servers that `--proxy` or `--network` name; `None` for a call with `--root`.
///
/// # Errors
///
/// A usage failure (64) when more than one of the three is given.
pub fn servers_of(parsed: &Parsed) -> Result<Option<Servers>, Failure> {
    match (parsed.value("proxy"), parsed.value("network"), parsed.value("root")) {
        (Some(name), None, None) => Ok(Some(Servers::Proxy(name.to_string()))),
        (None, Some(name), None) => Ok(Some(Servers::Network(name.to_string()))),
        (None, None, _) => Ok(None),
        _ => Err(Failure::usage("give --proxy, --network or --root, only one of them")),
    }
}

/// The script that runs `azproxy WORDS --root ROOT` on the server as the user of the proxy, with `input` on its standard input.
fn script(instance: &Instance, words: &[&str], input: Option<&[u8]>) -> Result<Zeroizing<String>, Failure> {
    let line: Vec<String> = words.iter().map(|word| sh_quote(word)).collect();
    let mut text = Zeroizing::new(format!(
        "set -u\n{as_line}BIN={binary}\nROOT={root}\n\
         if [ ! -x \"$BIN\" ] || [ ! -d \"$ROOT\" ]; then echo 'AZ-ERROR=not-installed' >&2; exit 40; fi\n\
         RC=0\nERRF=$(mktemp) || ERRF=/dev/null\n\
         OUT=$($AS \"$BIN\" {line} --root \"$ROOT\" 2>\"$ERRF\"",
        as_line = instance.as_line(),
        binary = instance.binary(),
        root = instance.root_word(),
        line = line.join(" "),
    ));
    match input {
        Some(input) => {
            let input = std::str::from_utf8(input).ok().filter(|text| !text.contains('\0')).ok_or_else(|| Failure::usage("the value has to be text"))?;
            // The end mark is random, so no value can hold it.
            let mark = format!("AZ_{}", hex_token(&mut OsRng, 16)?);
            text.push_str(&format!(" <<'{mark}'\n"));
            text.push_str(input);
            text.push_str(&format!("\n{mark}\n) || RC=$?\n"));
        }
        None => text.push_str(" </dev/null) || RC=$?\n"),
    }
    text.push_str(
        "echo \"AZ-RC=$RC\"\n\
         printf 'AZ-JSON=%s\\n' \"$(printf '%s' \"$OUT\" | tr -d '\\n')\"\n\
         printf 'AZ-ERR=%s\\n' \"$(head -c 2000 \"$ERRF\" | tr '\\n' ' ')\"\n\
         [ \"$ERRF\" = /dev/null ] || rm -f -- \"$ERRF\"\n",
    );
    Ok(text)
}

/// Runs the command on one server and gives its JSON. A command that ended with another status than `also` or 0 is a failure with what
/// it said.
pub(super) fn ask(ssh: &dyn SshTransport, home: &Home, name: &str, words: &[&str], input: Option<&[u8]>, also: Option<i32>) -> Result<Value, Failure> {
    let record = home.record(name)?;
    let (user, host) = split_login(&record.login)?;
    let target = Target { host: host.to_string(), port: record.ssh_port, user: user.to_string(), key_path: record.key.clone(), known_hosts: home.known_hosts() };
    let remote = Remote::new(ssh, target);
    remote.validate()?;
    let mut never = |_: &HostKey| false;
    trust_host(ssh, home, host, record.ssh_port, None, &mut never)?;
    let output = remote.run_ok(&script(&record.server()?, words, input)?, SCRIPT_SECONDS, "the SQL relay")?;
    let code = pick(&output, "AZ-RC").and_then(|text| text.parse::<i32>().ok()).unwrap_or(exit::FAILED);
    let json = values(&output.stdout, "AZ-JSON", ANSWER_MAX).first().map_or("", |text| *text);
    if code != 0 && Some(code) != also {
        let said = values(&output.stdout, "AZ-ERR", 2000).first().map_or("", |text| text.trim()).to_string();
        // The programs before the relay do not know the command or a flag of it.
        if code == exit::USAGE && ["there is no command", "unknown flag", "relay: unknown subcommand", "is none of bind"].iter().any(|sign| said.contains(sign)) {
            return Err(Failure::new(exit::REFUSED, "server-too-old", format!("the azproxy on {name} is older than this command: update it first (azproxy update {name})")));
        }
        return Err(Failure::new(code, "relay-on-server", if said.is_empty() { format!("azproxy on {name} ended with status {code}") } else { said }));
    }
    if output.truncated {
        return Err(Failure::new(exit::FAILED, "relay-on-server", format!("the answer of {name} is over the cap and was cut")));
    }
    serde_json::from_str(json).map_err(|_| Failure::new(exit::FAILED, "relay-on-server", format!("the answer of {name} is not the one of this command: update it (azproxy update {name})")))
}

pub(super) fn names_of(home: &Home, servers: &Servers) -> Result<Vec<String>, Failure> {
    match servers {
        Servers::Proxy(name) => home.record(name).map(|_| vec![name.clone()]),
        Servers::Network(name) => Ok(networks::members_of(home, name)?.members),
    }
}

pub(super) fn each<T>(home: &Home, servers: &Servers, site: &str, mut call: impl FnMut(&str) -> Result<T, Failure>) -> Result<Vec<OnServer<T>>, Failure> {
    if !crate::store::valid_site_name(site) {
        return Err(Failure::usage(format!("{site:?} is not a host name")));
    }
    Ok(names_of(home, servers)?.into_iter().map(|proxy| OnServer { result: call(&proxy), proxy }).collect())
}

/// Sets the database of a site. The password goes there before, with [`set_secret`].
///
/// # Errors
///
/// A usage failure for a name that is none, a refusal for an unknown server or network.
pub fn bind(ssh: &dyn SshTransport, home: &Home, to: &Servers, spec: &BindSpec) -> Result<Vec<OnServer<()>>, Failure> {
    if !valid_secret_name(&spec.secret_name) {
        return Err(Failure::usage(format!("{:?} is no name of a secret", spec.secret_name)));
    }
    let address = spec.address.to_text();
    let mut words = vec!["relay", "bind", "--site", &spec.site, "--alias", &spec.alias, "--engine", spec.engine.word(), "--url", &address, "--secret", &spec.secret_name];
    words.extend(["--access", if spec.access == WritePolicy::ReadOnly { "ro" } else { "rw" }, "--browser", spec.browser.word()]);
    let pem = match &spec.tls {
        BindTls::System => {
            words.extend(["--tls", "system"]);
            None
        }
        BindTls::Plaintext => {
            words.extend(["--tls", "plaintext"]);
            None
        }
        BindTls::CaPem(pem) => {
            words.extend(["--tls", "ca", "--ca", "-"]);
            Some(pem.as_bytes())
        }
    };
    words.push("--json");
    each(home, to, &spec.site, |proxy| ask(ssh, home, proxy, &words, pem, None).map(|_| ()))
}

/// Writes a secret of a site on the servers (the password of the database). When every server took it, what an earlier version of this
/// program wrote on this computer for the site is removed ([`forget_local`]).
///
/// # Errors
///
/// As [`bind`].
pub fn set_secret(ssh: &dyn SshTransport, home: &Home, to: &Servers, site: &str, name: &str, value: &Zeroizing<Vec<u8>>) -> Result<Vec<OnServer<()>>, Failure> {
    if !valid_secret_name(name) {
        return Err(Failure::usage(format!("{name:?} is no name of a secret")));
    }
    if value.is_empty() || value.contains(&b'\n') || value.contains(&b'\r') {
        return Err(Failure::usage("the value of the secret is empty or has a line break"));
    }
    let done = each(home, to, site, |proxy| ask(ssh, home, proxy, &["set", "--site", site, "--secret", name, "--json"], Some(value), None).map(|_| ()))?;
    if done.iter().all(|one| one.result.is_ok()) {
        forget_local(home, site)?;
    }
    Ok(done)
}

/// Takes the database of a site away: its configuration, its password and the one of the app.
///
/// # Errors
///
/// As [`bind`].
pub fn unbind(ssh: &dyn SshTransport, home: &Home, to: &Servers, site: &str) -> Result<Vec<OnServer<()>>, Failure> {
    each(home, to, site, |proxy| ask(ssh, home, proxy, &["relay", "unbind", "--site", site, "--json"], None, None).map(|_| ()))
}

/// Signs in to the database once from each server.
///
/// # Errors
///
/// As [`bind`].
pub fn check(ssh: &dyn SshTransport, home: &Home, to: &Servers, site: &str) -> Result<Vec<OnServer<Health>>, Failure> {
    each(home, to, site, |proxy| {
        let value = ask(ssh, home, proxy, &["relay", "check", "--site", site, "--json"], None, Some(exit::REFUSED))?;
        let ok = value.get("ok").and_then(Value::as_bool).ok_or_else(|| Failure::new(exit::FAILED, "relay-on-server", format!("{proxy} did not say how the check ended")))?;
        Ok(Health { ok, engine: value["engine"].as_str().unwrap_or("").to_string(), latency_ms: value["latency_ms"].as_u64().unwrap_or(0), message: value["message"].as_str().map(str::to_string) })
    })
}

/// The two halves as one text for the standard input of the server, after they were read as the server will read them.
fn pair_text(manifest: &str, text: &str) -> Result<Vec<u8>, Failure> {
    super::store::parse_entries(manifest, text).map_err(super::command::refused)?;
    Ok(serde_json::json!({ "manifest": manifest, "text": text }).to_string().into_bytes())
}

/// Puts the approved statements of a site in place on the servers: `manifest` is the text of `statements.toml`, `text` the one of
/// `statements.text.toml`. What a version of the site offers of them is said by the list in its signed package.
///
/// # Errors
///
/// As [`bind`]; a refusal when the two do not belong together.
pub fn push_statements(ssh: &dyn SshTransport, home: &Home, to: &Servers, site: &str, manifest: &str, text: &str) -> Result<Vec<OnServer<()>>, Failure> {
    let pair = pair_text(manifest, text)?;
    each(home, to, site, |proxy| ask(ssh, home, proxy, &["relay", "push-statements", "--site", site, "--pair", "-", "--json"], Some(&pair), None).map(|_| ()))
}

/// The approved statements of a site, without their text.
///
/// # Errors
///
/// As [`bind`].
pub fn statements(ssh: &dyn SshTransport, home: &Home, to: &Servers, site: &str) -> Result<Vec<OnServer<Vec<StatementSummary>>>, Failure> {
    each(home, to, site, |proxy| {
        let value = ask(ssh, home, proxy, &["relay", "statements", "--site", site, "--json"], None, None)?;
        let text = |row: &Value, name: &str| row[name].as_str().unwrap_or("").to_string();
        Ok(value["statements"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|row| StatementSummary { id: text(row, "id"), handle: text(row, "handle"), name: text(row, "name"), alias: text(row, "alias"), kind: text(row, "kind"), params: row["params"].as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(0), disabled: row["state"] == "disabled" })
            .collect())
    })
}

fn change(ssh: &dyn SshTransport, home: &Home, to: &Servers, site: &str, sub: &str, id: &str) -> Result<Vec<OnServer<()>>, Failure> {
    each(home, to, site, |proxy| ask(ssh, home, proxy, &["relay", sub, "--site", site, "--id", id, "--json"], None, None).map(|_| ()))
}

/// Lets a statement that was disabled run again.
///
/// # Errors
///
/// As [`bind`].
pub fn approve(ssh: &dyn SshTransport, home: &Home, to: &Servers, site: &str, id: &str) -> Result<Vec<OnServer<()>>, Failure> {
    change(ssh, home, to, site, "approve", id)
}

/// Refuses a statement from now on.
///
/// # Errors
///
/// As [`bind`].
pub fn disable(ssh: &dyn SshTransport, home: &Home, to: &Servers, site: &str, id: &str) -> Result<Vec<OnServer<()>>, Failure> {
    change(ssh, home, to, site, "disable", id)
}

/// The same as [`approve`].
///
/// # Errors
///
/// As [`bind`].
pub fn enable(ssh: &dyn SshTransport, home: &Home, to: &Servers, site: &str, id: &str) -> Result<Vec<OnServer<()>>, Failure> {
    change(ssh, home, to, site, "enable", id)
}

/// The newest `limit` entries of the audit log, as `relay audit --json` prints them.
///
/// # Errors
///
/// As [`bind`].
pub fn audit(ssh: &dyn SshTransport, home: &Home, to: &Servers, site: &str, limit: usize) -> Result<Vec<OnServer<Value>>, Failure> {
    let limit = limit.to_string();
    each(home, to, site, |proxy| ask(ssh, home, proxy, &["relay", "audit", "--site", site, "--limit", &limit, "--json"], None, None))
}

/// Checks the chain of the audit log on each server. A chain that is broken is an answer (`"ok": false`), not a failure.
///
/// # Errors
///
/// As [`bind`].
pub fn audit_verify(ssh: &dyn SshTransport, home: &Home, to: &Servers, site: &str) -> Result<Vec<OnServer<Value>>, Failure> {
    each(home, to, site, |proxy| ask(ssh, home, proxy, &["relay", "audit", "--site", site, "--verify", "--json"], None, Some(exit::REFUSED)))
}

/// The whole audit log of one server, read in parts up to the entry that was the newest when the export began.
///
/// # Errors
///
/// The failure of the connection or of the server, a refusal for a log over the cap.
pub fn audit_export(ssh: &dyn SshTransport, home: &Home, proxy: &str, site: &str, format: ExportFormat) -> Result<Vec<u8>, Failure> {
    if !crate::store::valid_site_name(site) {
        return Err(Failure::usage(format!("{site:?} is not a host name")));
    }
    let newest = ask(ssh, home, proxy, &["relay", "audit", "--site", site, "--limit", "1", "--json"], None, None)?;
    let until = newest["entries"][0]["seq"].as_u64().unwrap_or(0).to_string();
    let format = if format == ExportFormat::Csv { "csv" } else { "json" };
    let mut out: Vec<u8> = Vec::new();
    for part in 0..MAX_PARTS {
        let number = part.to_string();
        let value = ask(ssh, home, proxy, &["relay", "audit", "--site", site, "--export", format, "--until", &until, "--part", &number, "--json"], None, None)?;
        let bad = || Failure::new(exit::FAILED, "relay-on-server", format!("{proxy} sent a part of the log that cannot be read"));
        let total = value["bytes"].as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(bad)?;
        let data = base64_decode(value["data"].as_str().ok_or_else(bad)?).map_err(|()| bad())?;
        let empty = data.is_empty();
        out.extend_from_slice(&data);
        if out.len() >= total {
            return Ok(out);
        }
        if empty {
            return Err(bad());
        }
    }
    Err(Failure::new(exit::REFUSED, "audit-too-big", format!("the audit log of {site} is over {} MiB", MAX_PARTS / 2)))
}

/// The folder of this computer where an earlier version of this program wrote the secrets of sites, when it is not the folder of a proxy.
fn local_secrets(home: &Home) -> Option<PathBuf> {
    let dir = home.dir().join("secrets");
    let real = fs::symlink_metadata(&dir).is_ok_and(|meta| meta.is_dir());
    (real && !home.dir().join("bridge.key").exists()).then_some(dir)
}

/// The secrets of sites that an earlier version wrote on this computer, in the clear: the site and the name of each.
#[must_use]
pub fn local_leftovers(home: &Home) -> Vec<(String, String)> {
    let Some(dir) = local_secrets(home) else { return Vec::new() };
    let mut found = Vec::new();
    for site in fs::read_dir(dir).into_iter().flatten().flatten().filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir())) {
        let host = site.file_name().to_string_lossy().to_string();
        if !crate::store::valid_site_name(&host) {
            continue;
        }
        for file in fs::read_dir(site.path()).into_iter().flatten().flatten().filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file())) {
            found.push((host.clone(), file.file_name().to_string_lossy().to_string()));
        }
    }
    found.sort();
    found
}

/// Removes what an earlier version wrote on this computer for `site`: each secret file is overwritten and then removed, and the relay
/// configuration beside it goes too. A link is removed and never followed. Returns how many secret files went.
///
/// # Errors
///
/// A usage failure for a name that is no host, an IO failure (74).
pub fn forget_local(home: &Home, site: &str) -> Result<usize, Failure> {
    if !crate::store::valid_site_name(site) {
        return Err(Failure::usage(format!("{site:?} is not a host name")));
    }
    let Some(dir) = local_secrets(home).map(|dir| dir.join(site)) else { return Ok(0) };
    let io = |path: &std::path::Path, error: &std::io::Error| Failure::io(&path.display().to_string(), error);
    let mut gone = 0usize;
    if fs::symlink_metadata(&dir).is_ok_and(|meta| meta.is_dir()) {
        for entry in fs::read_dir(&dir).map_err(|error| io(&dir, &error))?.flatten() {
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).map_err(|error| io(&path, &error))?;
            if meta.is_dir() {
                continue;
            }
            if meta.is_file() {
                let mut file = fs::OpenOptions::new().write(true).open(&path).map_err(|error| io(&path, &error))?;
                let zeros = vec![0u8; usize::try_from(meta.len()).unwrap_or(0).min(1024 * 1024)];
                file.write_all(&zeros).and_then(|()| file.sync_all()).map_err(|error| io(&path, &error))?;
                gone += 1;
            }
            fs::remove_file(&path).map_err(|error| io(&path, &error))?;
        }
        let _ = fs::remove_dir(&dir);
        if let Some(parent) = dir.parent() {
            let _ = fs::remove_dir(parent);
        }
    }
    // `sites/` of this computer holds other things of the owner too: only the folder of the relay goes.
    let relay = home.dir().join("sites").join(site).join("relay");
    if fs::symlink_metadata(&relay).is_ok_and(|meta| meta.is_dir()) {
        fs::remove_dir_all(&relay).map_err(|error| io(&relay, &error))?;
    }
    Ok(gone)
}

/// Prints one line for each server and gives the exit status: 0 when every server took the call, else the one of the first that did not.
pub(super) fn report<T>(done: &[OnServer<T>], out: &mut dyn Write, line: &mut dyn FnMut(&T) -> String) -> Result<i32, Failure> {
    let mut status = exit::OK;
    for one in done {
        match &one.result {
            Ok(value) => say(out, &format!("{}: {}\n", one.proxy, line(value)))?,
            Err(failure) => {
                say(out, &format!("{}: failed: {}\n", one.proxy, failure.message))?;
                if status == exit::OK {
                    status = failure.exit;
                }
            }
        }
    }
    Ok(status)
}

/// `azproxy relay SUB --site HOST (--proxy NAME | --network NAME)`: the same words on each server; with `--json` one object for each.
pub(super) fn command(parsed: &Parsed, env: &Env, servers: &Servers, sub: &str, site: &str, out: &mut dyn Write) -> Result<i32, Failure> {
    let home = crate::cli::home_of(env)?;
    let ssh = crate::cli::CliSsh::of(env);
    if matches!(sub, "topology" | "nodes" | "promote" | "settings") {
        return super::topology::remote::command(parsed, env, &ssh, &home, servers, sub, site, out);
    }
    if sub == "audit" {
        if let Some(format) = parsed.value("export") {
            let format = match format {
                "json" => ExportFormat::Json,
                "csv" => ExportFormat::Csv,
                other => return Err(Failure::usage(format!("relay audit: --export is json or csv, not {other:?}"))),
            };
            let names = names_of(&home, servers)?;
            let [name] = names.as_slice() else {
                return Err(Failure::usage(format!("relay audit --export: each server has its own log, say which: --proxy NAME ({})", names.join(", "))));
            };
            let bytes = audit_export(&ssh, &home, name, site, format)?;
            out.write_all(&bytes).map_err(|error| Failure::io("the output", &error))?;
            return Ok(exit::OK);
        }
    }
    let mut words = vec!["relay", sub, "--site", site];
    for name in ["alias", "engine", "url", "access", "browser", "secret", "tls", "id", "limit"] {
        if let Some(value) = parsed.value(name) {
            words.push(FLAG_WORDS[FLAG_WORDS.iter().position(|(flag, _)| *flag == name).unwrap_or(0)].1);
            words.push(value);
        }
    }
    if parsed.has("verify") {
        words.push("--verify");
    }
    let mut input = None;
    if let Some(file) = parsed.value("ca") {
        input = Some(azdrive_cli::tools::perm::read_capped(std::path::Path::new(file), 256 * 1024)?);
        words.extend(["--ca", "-"]);
    }
    if sub == "push-statements" {
        let (manifest, text) = super::command::pair_of(parsed, env)?;
        input = Some(pair_text(&manifest, &text)?);
        words.extend(["--pair", "-"]);
    }
    words.push("--json");
    let done = each(&home, servers, site, |proxy| ask(&ssh, &home, proxy, &words, input.as_deref(), Some(exit::REFUSED).filter(|_| matches!(sub, "check" | "audit"))))?;
    if parsed.has("json") {
        let rows: Vec<Value> = done.iter().map(|one| match &one.result {
            Ok(value) => serde_json::json!({ "proxy": one.proxy, "answer": value, "error": Value::Null }),
            Err(failure) => serde_json::json!({ "proxy": one.proxy, "answer": Value::Null, "error": failure.message }),
        }).collect();
        say(out, &format!("{}\n", Value::Array(rows)))?;
        return Ok(done.iter().find_map(|one| one.result.as_ref().err().map(|failure| failure.exit)).unwrap_or(exit::OK));
    }
    let mut bad = false;
    let status = report(&done, out, &mut |value: &Value| {
        bad |= value.get("ok").and_then(Value::as_bool) == Some(false);
        match (value.get("message").and_then(Value::as_str), value.get("latency_ms").and_then(Value::as_u64)) {
            (Some(message), _) => message.to_string(),
            (None, Some(ms)) => format!("ok ({ms} ms)"),
            (None, None) => value.to_string(),
        }
    })?;
    Ok(if status == exit::OK && bad { exit::REFUSED } else { status })
}

/// The flags that are sent on, with their dashes.
static FLAG_WORDS: [(&str, &str); 9] = [("alias", "--alias"), ("engine", "--engine"), ("url", "--url"), ("access", "--access"), ("browser", "--browser"), ("secret", "--secret"), ("tls", "--tls"), ("id", "--id"), ("limit", "--limit")];

#[cfg(test)]
#[path = "remote_test.rs"]
pub(super) mod tests;
