//! The calls of the owner's computer to the relays of servers: each one runs `azproxy relay ... --root ROOT` on the server over the ssh
//! login of its record, as the user the proxy runs as. A secret travels in the script, which ssh reads from its standard input, and
//! reaches the program on its standard input: it is in no argument list, no environment and no file but the one of the server.
//!
//! Every function takes the servers it is for ([`Servers`]) and gives a row for each of them ([`Answers`]) with the JSON that the server
//! printed: an error means that nothing was sent. What a server left undone is in its row, up to the exit status ([`report`]).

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
    command::answer_text,
    store::valid_secret_name,
};
use crate::{
    args::Parsed,
    cli::{say, Env},
    home::{split_login, Home},
    networks,
    outcome::{self, Answer, Answers, Cause, Reason},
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

/// Runs the command on one server and gives the JSON that it printed. With a status that is not 0 it has to say by itself what is not done
/// (`"ok": false`, or a `"left"`); a program that says less did not work, and its status and its error output tell how.
///
/// # Errors
///
/// The failure of the connection, or of the program on the server. An answer that cannot be read is one of which nobody knows what it means (75),
/// and so is a program that was ended in the middle of its work.
pub(crate) fn ask(ssh: &dyn SshTransport, home: &Home, name: &str, words: &[&str], input: Option<&[u8]>) -> Result<Value, Failure> {
    let record = home.record(name)?;
    let (user, host) = split_login(&record.login)?;
    let target = Target { host: host.to_string(), port: record.ssh_port, user: user.to_string(), key_path: record.key.clone(), known_hosts: home.known_hosts() };
    let remote = Remote::new(ssh, target);
    remote.validate()?;
    let mut never = |_: &HostKey| false;
    trust_host(ssh, home, host, record.ssh_port, None, &mut never)?;
    let output = remote.run_ok(&script(&record.server()?, words, input)?, SCRIPT_SECONDS, "azproxy on the server")?;
    let unread = |why: &str| Failure::new(exit::TRY_LATER, "answer-unread", format!("{name}: {why}"));
    let code = pick(&output, "AZ-RC").and_then(|text| text.parse::<i32>().ok()).ok_or_else(|| unread("it did not say how the command ended"))?;
    let json = values(&output.stdout, "AZ-JSON", ANSWER_MAX).first().map_or("", |text| *text);
    let value = serde_json::from_str::<Value>(json);
    let explains = |value: &Value| value["ok"] == false || value["left"].as_array().is_some_and(|left| !left.is_empty());
    match (code, value) {
        _ if output.truncated => Err(unread("its answer is over the cap and was cut")),
        (exit::OK, Ok(value)) => Ok(value),
        (exit::OK, Err(_)) => Err(unread(&format!("its answer is not the one of this command: update it (azproxy update {name})"))),
        (_, Ok(value)) if explains(&value) => Ok(value),
        // This program made the words, so a server that refuses them without an answer is one that does not know them.
        (exit::USAGE, Err(_)) => Err(Failure::new(exit::REFUSED, outcome::TOO_OLD, format!("the azproxy on {name} is older than this command: update it first (azproxy update {name})"))),
        // A panic, or a signal.
        (101 | 128.., Err(_)) => Err(unread(&format!("azproxy was ended with status {code} before it answered"))),
        (_, _) => {
            let said = values(&output.stdout, "AZ-ERR", 2000).first().map_or("", |text| text.trim()).to_string();
            Err(Failure::new(code, "relay-on-server", if said.is_empty() { format!("azproxy on {name} ended with status {code}") } else { said }))
        }
    }
}

/// [`ask`] as the row of the server.
fn asked(ssh: &dyn SshTransport, home: &Home, name: &str, words: &[&str], input: Option<&[u8]>) -> Answer<Value> {
    match ask(ssh, home, name, words, input) {
        Ok(value) => outcome::of_value(value),
        Err(failure) => outcome::failed(&failure),
    }
}

/// [`ask`] for a command that shows something: its JSON is what the server has. A server that does not show it says so by itself.
pub(crate) fn shown(ssh: &dyn SshTransport, home: &Home, name: &str, words: &[&str]) -> Answer<Value> {
    match ask(ssh, home, name, words, None) {
        Ok(value) if value["ok"] == false => outcome::of_value(value),
        Ok(value) => Answer::Done(value),
        Err(failure) => outcome::failed(&failure),
    }
}

pub(crate) fn names_of(home: &Home, servers: &Servers) -> Result<Vec<String>, Failure> {
    match servers {
        Servers::Proxy(name) => home.record(name).map(|_| vec![name.clone()]),
        Servers::Network(name) => Ok(networks::members_of(home, name)?.members),
    }
}

/// Says on each of the servers which one runs the app of `site` ([`crate::peers::seat`]). The one that is to run it is asked first and alone:
/// until it said that it took it, nothing is sent to another one, or the others would send every visitor to a server that has nothing to show.
/// Another one that cannot be reached now hears of it from the others.
///
/// # Errors
///
/// A usage failure for a name that is none, a refusal for an unknown server or network, and for a server that is not in it.
pub(super) fn set_seat(ssh: &dyn SshTransport, home: &Home, to: &Servers, site: &str, server: &str) -> Result<Answers<Value>, Failure> {
    if !crate::store::valid_site_name(site) {
        return Err(Failure::usage(format!("{site:?} is not a host name")));
    }
    let say = |proxy: &str| asked(ssh, home, proxy, &["set", "--site", site, "--runs-on", server, "--json"], None);
    let names = names_of(home, to)?;
    if names.len() < 2 {
        return Ok(Answers::ask(&names, say));
    }
    let named = |name: &&String| *name == server || home.record(name).is_ok_and(|record| crate::records::fingerprint(&record.bridge_public) == server);
    let first = names.iter().find(named).ok_or_else(|| Failure::new(exit::REFUSED, "seat", format!("{server} is no server of this network: it has {}", names.join(", "))))?;
    let took = say(first);
    Ok(Answers::ask(&names, |name| match (&took, name == first) {
        (_, true) => took.clone(),
        (Answer::Done(_), false) => match say(name) {
            // A server that does not hold the site has nothing to run.
            Answer::Refused(reason) if reason.why == Cause::NoSite => Answer::Done(serde_json::json!({ "ok": true, "message": format!("it has no site {site}, so nothing changes for it") })),
            other => other,
        },
        (_, false) => Answer::NotAsked(Reason::new(Cause::NotForIt, format!("{server} is to run the app and did not say that it took it"))),
    }))
}

/// Writes a secret of a site on the servers (the password of the database). When every server took it, what an earlier version of this
/// program wrote on this computer under the same name is removed; [`local_leftovers`] names the others.
///
/// # Errors
///
/// A usage failure for a name that is none, a refusal for an unknown server or network.
pub(super) fn set_secret(ssh: &dyn SshTransport, home: &Home, to: &Servers, site: &str, name: &str, value: &Zeroizing<Vec<u8>>) -> Result<Answers<Value>, Failure> {
    if !crate::store::valid_site_name(site) {
        return Err(Failure::usage(format!("{site:?} is not a host name")));
    }
    if !valid_secret_name(name) {
        return Err(Failure::usage(format!("{name:?} is no name of a secret")));
    }
    super::command::not_the_apps(name)?;
    if value.is_empty() || value.contains(&0) {
        return Err(Failure::usage("the value of the secret is empty or has a zero byte"));
    }
    let answers = Answers::ask(&names_of(home, to)?, |proxy| asked(ssh, home, proxy, &["set", "--site", site, "--secret", name, "--json"], Some(value)));
    // The one that was sent, and no other: another file may be the only copy there is.
    if answers.all_done().is_some() {
        forget_one(home, site, name)?;
    }
    Ok(answers)
}

/// The two halves as one text for the standard input of the server, after they were read as the server will read them.
fn pair_text(manifest: &str, text: &str) -> Result<Vec<u8>, Failure> {
    super::store::parse_entries(manifest, text, None).map_err(super::command::refused)?;
    Ok(serde_json::json!({ "manifest": manifest, "text": text }).to_string().into_bytes())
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
    // A log that somebody changed is exported all the same: whoever reads it finds the place.
    let newest = ask(ssh, home, proxy, &["relay", "audit", "--site", site, "--limit", "1", "--json"], None)?;
    let until = newest["entries"][0]["seq"].as_u64().unwrap_or(0).to_string();
    let format = if format == ExportFormat::Csv { "csv" } else { "json" };
    let mut out: Vec<u8> = Vec::new();
    let mut whole = None;
    for part in 0..MAX_PARTS {
        let number = part.to_string();
        let value = ask(ssh, home, proxy, &["relay", "audit", "--site", site, "--export", format, "--until", &until, "--part", &number, "--json"], None)?;
        let bad = || Failure::new(exit::FAILED, "relay-on-server", format!("{proxy} sent a part of the log that cannot be read"));
        let total = value["bytes"].as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(bad)?;
        // The oldest entries go when the log makes room: the parts are then of two texts.
        if *whole.get_or_insert(total) != total {
            return Err(Failure::new(exit::TRY_LATER, "audit-moved", format!("the audit log of {site} on {proxy} made room while it was read: try again")));
        }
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

/// Whether the folder of this program on this computer is the one of a server: that one has the key of the server in it.
fn is_a_server(home: &Home) -> bool {
    home.dir().join(crate::store::BRIDGE_KEY).exists()
}

/// The folder of this computer where an earlier version of this program wrote the secrets of sites, when it is not the folder of a proxy.
fn local_secrets(home: &Home) -> Option<PathBuf> {
    let dir = home.dir().join("secrets");
    let real = fs::symlink_metadata(&dir).is_ok_and(|meta| meta.is_dir());
    (real && !is_a_server(home)).then_some(dir)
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

/// Overwrites and removes one secret file of this computer. A link is removed and never followed.
fn forget_one(home: &Home, site: &str, name: &str) -> Result<bool, Failure> {
    let Some(path) = local_secrets(home).map(|dir| dir.join(site).join(name)) else { return Ok(false) };
    let io = |error: &std::io::Error| Failure::io(&path.display().to_string(), error);
    // The folder of the site has to be one: under a link lies something else.
    let folder = path.parent().and_then(|dir| fs::symlink_metadata(dir).ok()).is_some_and(|meta| meta.is_dir());
    let Some(meta) = fs::symlink_metadata(&path).ok().filter(|meta| folder && !meta.is_dir()) else { return Ok(false) };
    if meta.is_file() {
        let mut file = fs::OpenOptions::new().write(true).open(&path).map_err(|error| io(&error))?;
        let zeros = vec![0u8; usize::try_from(meta.len()).unwrap_or(0).min(1024 * 1024)];
        file.write_all(&zeros).and_then(|()| file.sync_all()).map_err(|error| io(&error))?;
    }
    fs::remove_file(&path).map_err(|error| io(&error))?;
    for dir in path.ancestors().skip(1).take(2) {
        // Empty folders go; one with something in it stays.
        let _ = fs::remove_dir(dir);
    }
    Ok(meta.is_file())
}

/// Removes everything that an earlier version wrote on this computer for `site`: its secret files, each overwritten first, and the relay
/// configuration. For a person who saw the names ([`local_leftovers`]) and said yes. Returns how many secret files went.
///
/// # Errors
///
/// A usage failure for a name that is no host, an IO failure (74).
pub fn forget_local(home: &Home, site: &str) -> Result<usize, Failure> {
    if !crate::store::valid_site_name(site) {
        return Err(Failure::usage(format!("{site:?} is not a host name")));
    }
    if is_a_server(home) {
        return Ok(0);
    }
    let io = |path: &std::path::Path, error: &std::io::Error| Failure::io(&path.display().to_string(), error);
    let mut gone = 0usize;
    for (_, name) in local_leftovers(home).into_iter().filter(|(host, _)| host == site) {
        gone += usize::from(forget_one(home, site, &name)?);
    }
    // `sites/` of this computer holds other things of the owner too: only the folder of the relay goes.
    let relay = home.dir().join("sites").join(site).join("relay");
    if fs::symlink_metadata(&relay).is_ok_and(|meta| meta.is_dir()) {
        fs::remove_dir_all(&relay).map_err(|error| io(&relay, &error))?;
    }
    Ok(gone)
}

/// Prints a line for each server, or the rows as JSON, notes them for a program that called this one, and gives the status of all of them.
pub(super) fn report(env: &Env, answers: &Answers<Value>, json: bool, out: &mut dyn Write) -> Result<i32, Failure> {
    env.heard.note(answers);
    if json {
        say(out, &crate::json::pretty(&outcome::to_value_with(answers, Value::clone)))?;
        return Ok(answers.end().code());
    }
    for (server, answer) in answers.rows() {
        let words = match answer {
            // What is left stands in the lines of the answer ([`answer_text`]).
            Answer::Done(did) | Answer::Partly { did, .. } => answer_text(did).trim_end().replace('\n', "\n  "),
            Answer::Refused(_) | Answer::Failed(_) | Answer::NoAnswer { .. } | Answer::NotKnown(_) | Answer::NotAsked(_) => answer.trouble().unwrap_or_default(),
        };
        say(out, &format!("{server}: {words}\n"))?;
    }
    Ok(answers.end().code())
}

/// Runs `azproxy WORDS --root ROOT` on each server, and says what each of them said.
///
/// # Errors
///
/// A refusal for an unknown server or network; the output cannot be written.
pub(crate) fn run_on(env: &Env, to: &Servers, words: &[&str], json: bool, out: &mut dyn Write) -> Result<i32, Failure> {
    run_with(env, to, words, None, json, out)
}

/// [`run_on`] with `input` on the standard input of each of them, for a secret.
///
/// # Errors
///
/// As [`run_on`].
pub(crate) fn run_with(env: &Env, to: &Servers, words: &[&str], input: Option<&[u8]>, json: bool, out: &mut dyn Write) -> Result<i32, Failure> {
    let (ssh, home) = (crate::cli::CliSsh::of(env), crate::cli::home_of(env)?);
    let answers = Answers::ask(&names_of(&home, to)?, |proxy| asked(&ssh, &home, proxy, words, input));
    report(env, &answers, json, out)
}

/// `azproxy relay SUB --site HOST (--proxy NAME | --network NAME)`: the same words on each server; with `--json` one object for each.
pub(super) fn command(parsed: &Parsed, env: &Env, servers: &Servers, sub: &str, site: &str, out: &mut dyn Write) -> Result<i32, Failure> {
    let (ssh, home) = (crate::cli::CliSsh::of(env), crate::cli::home_of(env)?);
    command_over(parsed, env, (&ssh, &home, servers), sub, site, out)
}

/// [`command`] over a given connection.
fn command_over(parsed: &Parsed, env: &Env, (ssh, home, servers): (&dyn SshTransport, &Home, &Servers), sub: &str, site: &str, out: &mut dyn Write) -> Result<i32, Failure> {
    if sub == "audit" {
        if let Some(format) = parsed.value("export") {
            let format = match format {
                "json" => ExportFormat::Json,
                "csv" => ExportFormat::Csv,
                other => return Err(Failure::usage(format!("relay audit: --export is json or csv, not {other:?}"))),
            };
            let names = names_of(home, servers)?;
            let [name] = names.as_slice() else {
                return Err(Failure::usage(format!("relay audit --export: each server has its own log, say which: --proxy NAME ({})", names.join(", "))));
            };
            let bytes = outcome::one(outcome::of(audit_export(ssh, home, name, site, format)))?;
            out.write_all(&bytes).map_err(|error| Failure::io("the output", &error))?;
            return Ok(exit::OK);
        }
    }
    // The address is read here, before anything is sent: on the servers it is a word of a command line, which their users and the log of
    // sudo can read, so a password in it must not get there.
    let address = match parsed.value("url") {
        Some(text) => {
            let engine = parsed.value("engine").or_else(|| text.split_once("://").map(|(scheme, _)| scheme)).and_then(BackendKind::from_word);
            let engine = engine.ok_or_else(|| Failure::usage("relay bind: give the address with its scheme: mysql://USER@HOST:3306/DATABASE or libsql://HOST"))?;
            Some(DbAddress::parse(engine, text).map_err(|error| Failure::usage(format!("relay bind: {error}. Nothing was sent")))?.to_text())
        }
        None => None,
    };
    let mut words = vec!["relay", sub];
    // The changes of `relay settings`, NAME=VALUE.
    words.extend(parsed.positionals.iter().skip(1).map(String::as_str));
    words.extend(["--site", site]);
    for (name, flag) in &FLAG_WORDS {
        if let Some(value) = if *name == "url" { address.as_deref() } else { parsed.value(name) } {
            words.extend([*flag, value]);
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
    let answers = Answers::ask(&names_of(home, servers)?, |proxy| asked(ssh, home, proxy, &words, input.as_deref()));
    report(env, &answers, parsed.has("json"), out)
}

/// The flags that are sent on, with their dashes.
static FLAG_WORDS: [(&str, &str); 12] = [("only-our-writes", "--only-our-writes"), ("browser-text", "--browser-text"), ("alias", "--alias"), ("engine", "--engine"), ("url", "--url"), ("access", "--access"), ("browser", "--browser"), ("secret", "--secret"), ("tls", "--tls"), ("id", "--id"), ("limit", "--limit"), ("until", "--until")];

#[cfg(test)]
#[path = "remote_test.rs"]
pub(crate) mod tests;
