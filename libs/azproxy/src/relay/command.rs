//! `azproxy relay ...` and `azproxy set --site HOST --secret NAME`, in two forms: on the server itself with `--root DIR`, and from the
//! owner's computer with `--proxy NAME` or `--network NAME`, which runs the first form on each server over ssh ([`super::remote`]).
//! A call that names neither is refused: a relay on the owner's computer would serve nobody, and its secret would lie there in the clear.

use std::{
    io::Write,
    path::{Path, PathBuf},
    time::Instant,
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use super::{
    audit,
    backend::{BackendKind, DbAddress, SqlBackend, TlsMode, ENGINES},
    store::{self, BrowserAccess, RelayConfig, RelayMode, WritePolicy, MAX_SECRET_BYTES},
};
use crate::{
    args::Parsed,
    cli::{say, Env},
    store::{valid_site_name, Store},
};

/// The file of an authority that the owner gave (`--ca`), in the folder of the relay.
pub static CA_FILE: &str = "ca.pem";
/// The secret with which the app of the site signs in to its relay (made by the proxy).
pub static APP_SECRET: &str = "AZL_DB_PASSWORD";
/// The most bytes of one part of an export.
const MAX_PART: usize = 512 * 1024;

pub(super) fn refused(why: impl Into<String>) -> Failure {
    Failure::new(exit::REFUSED, "relay-refused", why)
}

pub(super) fn site_of<'a>(parsed: &'a Parsed, what: &str) -> Result<&'a str, Failure> {
    let host = parsed.value("site").ok_or_else(|| Failure::usage(format!("{what}: say which site: --site HOST")))?;
    if valid_site_name(host) {
        Ok(host)
    } else {
        Err(Failure::usage(format!("{host:?} is not a host name: use lower case letters, digits, - and . (for example pages.example.org)")))
    }
}

/// The state folder of the server this runs on: `--root DIR`, which has to be the folder of a proxy.
fn root_of(parsed: &Parsed, what: &str) -> Result<PathBuf, Failure> {
    let Some(dir) = parsed.value("root") else {
        return Err(Failure::new(exit::USAGE, "relay-server", format!("{what}: say which server: --proxy NAME or --network NAME (on the server itself: --root DIR)")));
    };
    let root = std::path::absolute(dir).map_err(|error| Failure::io(dir, &error))?;
    if root.join("bridge.key").is_file() || root.join("sites").is_dir() {
        Ok(root)
    } else {
        Err(Failure::new(exit::REFUSED, "relay-server", format!("{} is not the state folder of a proxy", root.display())))
    }
}

/// Gives what root made in the folder of the proxy to the user the proxy runs as (the owner of `root`).
pub(super) fn own_like(root: &Path, paths: &[PathBuf]) -> Result<(), Failure> {
    use std::os::unix::fs::{chown, MetadataExt};
    let owner = std::fs::metadata(root).map_err(|error| Failure::io(&root.display().to_string(), &error))?.uid();
    for path in paths {
        let Ok(meta) = std::fs::symlink_metadata(path) else { continue };
        if meta.uid() != owner && !meta.is_symlink() {
            chown(path, Some(owner), None).map_err(|error| Failure::io(&path.display().to_string(), &error))?;
        }
    }
    Ok(())
}

/// The bytes of `--file PATH`, or of the standard input.
fn secret_input(parsed: &Parsed, env: &Env) -> Result<Zeroizing<Vec<u8>>, Failure> {
    let cap = usize::try_from(MAX_SECRET_BYTES).unwrap_or(usize::MAX);
    let raw = Zeroizing::new(if let Some(path) = parsed.value("file") {
        perm::read_capped(Path::new(path), MAX_SECRET_BYTES)?
    } else if let Some(input) = &env.stdin {
        input.read(cap).map_err(|error| Failure::io("stdin", &error))?
    } else {
        return Err(Failure::usage("set --secret: give the value on the standard input or with --file PATH"));
    });
    let text = raw.strip_suffix(b"\n").unwrap_or(&raw);
    let text = text.strip_suffix(b"\r").unwrap_or(text);
    if text.is_empty() {
        return Err(Failure::usage("set --secret: the value is empty"));
    }
    Ok(Zeroizing::new(text.to_vec()))
}

/// Writes a secret of a site in the state folder `root` of a proxy, for the user the proxy runs as.
///
/// # Errors
///
/// A usage failure for a name that is none, an IO failure (74).
pub fn write_secret(root: &Path, host: &str, name: &str, value: &[u8]) -> Result<(), Failure> {
    let folder = root.join("secrets");
    let file = store::secret_write(&folder, host, name, value)?;
    own_like(root, &[folder.clone(), folder.join(host), file])
}

/// `azproxy set --site HOST --secret NAME`.
///
/// # Errors
///
/// A usage failure (64) for a call that names no server, the failures of the disk or of the connection.
pub fn set_secret(parsed: &Parsed, env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    let host = site_of(parsed, "set")?;
    let name = parsed.value("secret").ok_or_else(|| Failure::usage("set: --site needs --secret NAME"))?;
    if !store::valid_secret_name(name) {
        return Err(Failure::usage(format!("{name:?} is no name of a secret: up to 64 letters, digits, _ and -")));
    }
    #[cfg(feature = "install")]
    if let Some(servers) = super::remote::servers_of(parsed)? {
        let value = secret_input(parsed, env)?;
        let home = crate::cli::home_of(env)?;
        let done = super::remote::set_secret(&crate::cli::CliSsh::of(env), &home, &servers, host, name, &value)?;
        return super::remote::report(&done, out, &mut |()| format!("secret {name} written for {host}"));
    }
    let root = root_of(parsed, "set --secret")?;
    write_secret(&root, host, name, &secret_input(parsed, env)?)?;
    let text = format!("secret {name} written for {host}");
    say(out, &if parsed.has("json") { format!("{}\n", json!({ "ok": true, "message": text })) } else { format!("{text}\n") })?;
    Ok(exit::OK)
}

fn need<'a>(parsed: &'a Parsed, name: &str, sub: &str) -> Result<&'a str, Failure> {
    parsed.value(name).ok_or_else(|| Failure::usage(format!("relay {sub}: --{name} is needed")))
}

/// What `--tls` and `--ca` ask for, and the certificate of the authority that is to be written.
type Tls = Option<(TlsMode, Option<Vec<u8>>)>;

fn tls_of(parsed: &Parsed, env: &Env, relay_dir: &Path) -> Result<Tls, Failure> {
    let ca = parsed.value("ca");
    match (parsed.value("tls"), ca) {
        (None, None) => Ok(None),
        (Some("system"), None) => Ok(Some((TlsMode::VerifySystem, None))),
        (Some("plaintext"), None) => Ok(Some((TlsMode::Plaintext, None))),
        (None | Some("ca"), Some(file)) => {
            let pem = if file == "-" {
                env.stdin.as_ref().ok_or_else(|| Failure::usage("relay bind: --ca - reads the certificate from the standard input"))?.read(256 * 1024).map_err(|error| Failure::io("stdin", &error))?
            } else {
                perm::read_capped(Path::new(file), 256 * 1024)?
            };
            super::mysql::check_ca(&pem).map_err(|error| refused(format!("--ca: {error}")))?;
            Ok(Some((TlsMode::VerifyCa(relay_dir.join(CA_FILE)), Some(pem))))
        }
        _ => Err(Failure::usage("relay bind: --tls is system (the authorities of the server, the default), ca (with --ca FILE) or plaintext (the password and every row cross the network unprotected)")),
    }
}

/// `bind`: changes what is given and leaves the rest of a relay that is there. A new one needs `--engine`, `--url` and `--access`.
/// Nothing is written here: the caller writes the configuration and the certificate of the authority.
fn bind(parsed: &Parsed, env: &Env, relay_dir: &Path, host: &str) -> Result<(RelayConfig, Option<Vec<u8>>), Failure> {
    let there = relay_dir.join("config.toml").exists();
    let mut cfg = if there { store::load_config(relay_dir).map_err(|why| refused(format!("the relay of {host} has a damaged configuration and is left as it is: {why}")))? } else { RelayConfig::default() };
    let alias = parsed.value("alias").unwrap_or(if there { &cfg.alias } else { "main" }).to_string();
    if there && alias != cfg.alias {
        return Err(refused(format!("{host} has the database {} already, and a site has one: unbind it first (azproxy relay unbind --site {host})", cfg.alias)));
    }
    match parsed.value("engine") {
        Some("postgres" | "postgresql") => return Err(refused(format!("postgres is not built yet (engines: {})", ENGINES.join(", ")))),
        Some(word) if ENGINES.contains(&word) => {
            let engine = BackendKind::from_word(word).ok_or_else(|| refused("unknown engine"))?;
            if there && engine != cfg.engine {
                cfg.address = None;
            }
            cfg.engine = engine;
        }
        Some(other) => return Err(Failure::usage(format!("relay bind: {other:?} is no engine (engines: {})", ENGINES.join(", ")))),
        None if there => {}
        None => return Err(Failure::usage("relay bind: --engine is needed for a new relay")),
    }
    match parsed.value("access") {
        Some("ro") => cfg.who_may_write = WritePolicy::ReadOnly,
        Some("rw") if !there || cfg.who_may_write == WritePolicy::ReadOnly => cfg.who_may_write = WritePolicy::Claim,
        Some("rw") => {}
        Some(other) => return Err(Failure::usage(format!("relay bind: --access is ro or rw, not {other:?}"))),
        None if there => {}
        None => return Err(Failure::usage("relay bind: --access ro or rw is needed for a new relay")),
    }
    if let Some(word) = parsed.value("browser") {
        cfg.browser = BrowserAccess::from_word(word).ok_or_else(|| Failure::usage("relay bind: --browser is off, read or write"))?;
    }
    if let Some(name) = parsed.value("secret") {
        if !store::valid_secret_name(name) {
            return Err(Failure::usage(format!("{name:?} is no name of a secret: up to 64 letters, digits, _ and -")));
        }
        cfg.secret_name = name.to_string();
    }
    if let Some(text) = parsed.value("url") {
        cfg.address = Some(DbAddress::parse(cfg.engine, text).map_err(|error| Failure::usage(format!("relay bind: {error}")))?.to_text());
        cfg.token_secret_name = None;
    }
    if !there {
        // The app of the site is its own server code and sends the SQL it is written with; a browser never may.
        cfg.mode = if cfg.engine == BackendKind::MySql { RelayMode::Text } else { RelayMode::Handles };
    }
    let mut authority = None;
    if let Some((tls, pem)) = tls_of(parsed, env, relay_dir)? {
        (cfg.tls, authority) = (tls, pem);
    }
    cfg.site = host.to_string();
    cfg.alias = alias;
    Ok((cfg, authority))
}

/// What a look at the database of a site found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Health {
    pub ok: bool,
    pub engine: String,
    pub latency_ms: u64,
    pub message: Option<String>,
}

/// Signs in to the database of the site once, from this machine.
#[must_use]
pub fn look(cfg: &RelayConfig, root: &Path, host: &str) -> Health {
    let started = Instant::now();
    let one = || store::backend_of(cfg, &root.join("secrets"), host).and_then(|backend| super::build_pool(&backend, 1).and_then(|pool| pool.check()).map_err(|error| error.to_string()));
    let result = Store::new(root).site(host).map_err(|failure| failure.message).and_then(|site| super::topology::check(&site.relay_dir(), &root.join("secrets"), host)).and_then(|several| several.map_or_else(one, Ok));
    Health { ok: result.is_ok(), engine: cfg.engine.word().to_string(), latency_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX), message: result.err() }
}

/// `unbind`: the configuration, the secret it names, the authority and the password of the app go; the statements and the audit log stay.
fn unbind(root: &Path, relay_dir: &Path, host: &str) -> Result<(), Failure> {
    let secrets = root.join("secrets").join(host);
    // The topology goes first: with it left behind, the next database of the site would be ignored. A damaged one names no secrets; they stay then.
    let nodes = super::topology::secret_names(relay_dir);
    let several = [super::topology::config::FILE, super::topology::router::NODES_FILE].map(|name| relay_dir.join(name));
    // The name of the secret is read before the configuration goes; a damaged one names none, and the usual name is taken.
    let named = store::load_config(relay_dir).map_or_else(|_| vec!["DB_URL".to_string()], |cfg| std::iter::once(cfg.secret_name).chain(cfg.token_secret_name).collect());
    let files = several.into_iter().chain(nodes.iter().map(|name| secrets.join(name))).chain([relay_dir.join("config.toml"), relay_dir.join(CA_FILE), secrets.join(APP_SECRET)]).chain(named.iter().map(|name| secrets.join(name)));
    for file in files {
        match std::fs::remove_file(&file) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(Failure::io(&file.display().to_string(), &error)),
            _ => {}
        }
    }
    Ok(())
}

fn statements_json(relay_dir: &Path) -> Result<Value, Failure> {
    let rows = store::list_statements(relay_dir).map_err(refused)?;
    let items: Vec<Value> = rows.iter().map(|s| json!({ "id": s.id, "handle": s.handle, "name": s.name, "alias": s.alias, "kind": s.kind, "params": s.params, "state": if s.disabled { "disabled" } else { "approved" }, "hits": 0u64 })).collect();
    Ok(json!({ "statements": items }))
}

fn audit_command(parsed: &Parsed, relay_dir: &Path, out: &mut dyn Write) -> Result<i32, Failure> {
    let path = relay_dir.join("audit.jsonl");
    let as_json = parsed.has("json");
    if let Some(format) = parsed.value("export") {
        let until = parsed.value("until").map(|text| text.parse::<u64>().map_err(|_| Failure::usage("relay audit: --until is a number"))).transpose()?;
        let text = match format {
            "json" => audit::export_json(&path, until),
            "csv" => audit::export_csv(&path, until),
            other => return Err(Failure::usage(format!("relay audit: --export is json or csv, not {other:?}"))),
        }
        .map_err(refused)?;
        // `--part N`: one part of the text, for an answer over ssh that has a cap.
        if let Some(part) = parsed.value("part") {
            let at = part.parse::<usize>().ok().and_then(|part| part.checked_mul(MAX_PART)).ok_or_else(|| Failure::usage("relay audit: --part is a number"))?;
            let bytes = text.as_bytes().get(at..).unwrap_or(&[]);
            let data = super::backend::base64_encode(&bytes[..bytes.len().min(MAX_PART)]);
            say(out, &format!("{}\n", json!({ "bytes": text.len(), "part_bytes": MAX_PART, "data": data })))?;
        } else {
            say(out, &text)?;
        }
        return Ok(exit::OK);
    }
    let verified = audit::verify_all(&path);
    let (intact, broken, checked, message) = match &verified {
        Ok(report) => (Some(report.last_seq), None, report.entries, None),
        Err(tamper) => (None, Some(tamper.seq.unwrap_or(tamper.line)), tamper.line, Some(tamper.reason.clone())),
    };
    if parsed.has("verify") {
        if as_json {
            say(out, &format!("{}\n", json!({ "ok": verified.is_ok(), "chain_intact_up_to": intact, "broken_at": broken, "checked": checked, "message": message })))?;
        } else {
            match &verified {
                Ok(report) => say(out, &format!("the chain is intact up to {} ({} entries)\n", report.last_seq, report.entries))?,
                Err(tamper) => say(out, &format!("{tamper}\n"))?,
            }
        }
        return Ok(if verified.is_ok() { exit::OK } else { exit::REFUSED });
    }
    let limit = match parsed.value("limit") {
        Some(text) => text.parse::<usize>().map_err(|_| Failure::usage("relay audit: --limit is a number"))?.min(500),
        None => 50,
    };
    let records = audit::newest(&path, limit).map_err(refused)?;
    if as_json {
        let entries: Vec<Value> = records.iter().map(|r| json!({ "seq": r.seq, "at": r.ts, "action": r.kind, "alias": r.alias, "statement_id": r.stmt, "actor": "relay", "outcome": r.decision.word(), "reason": r.reason, "rows": r.rows, "prev_hash": r.prev_hash, "hash": r.hash })).collect();
        say(out, &format!("{}\n", json!({ "chain_intact_up_to": intact, "broken_at": broken, "entries": entries })))?;
    } else {
        for r in &records {
            say(out, &format!("#{} {} {} {} {} {}\n", r.seq, r.alias, r.stmt, r.kind, r.decision.word(), r.reason))?;
        }
    }
    Ok(exit::OK)
}

/// `relay add`: approves one statement in the folder of a site on the owner's computer. The list (`statements.toml`) goes into the
/// package with the next `azproxy package`; the SQL (`statements.text.toml`) goes to the servers with `relay push-statements`.
fn add(parsed: &Parsed, env: &Env, host: &str, out: &mut dyn Write) -> Result<i32, Failure> {
    let folder = Path::new(need(parsed, "folder", "add")?);
    if !folder.join("sdt.toml").is_file() {
        return Err(Failure::usage(format!("relay add: {} has no sdt.toml: give the folder of the site", folder.display())));
    }
    let name = need(parsed, "name", "add")?;
    if name.is_empty() || name.len() > 64 || !name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-') {
        return Err(Failure::usage("relay add: --name is of letters, digits, _ and -"));
    }
    let sql = match (parsed.value("file"), &env.stdin) {
        (Some(file), _) => perm::read_capped(Path::new(file), 64 * 1024)?,
        (None, Some(input)) => input.read(64 * 1024).map_err(|error| Failure::io("stdin", &error))?,
        (None, None) => return Err(Failure::usage("relay add: give the SQL on the standard input or with --file PATH")),
    };
    let sql = std::str::from_utf8(&sql).map_err(|_| Failure::usage("relay add: the SQL is not UTF-8 text"))?;
    let engine = parsed.value("engine").map_or(Some(BackendKind::MySql), |word| BackendKind::from_word(word).filter(|_| ENGINES.contains(&word))).ok_or_else(|| Failure::usage(format!("relay add: --engine is one of {}", ENGINES.join(", "))))?;
    let key = crate::package::site_key(&crate::cli::home_of(env)?, host, &mut azul_crypto::rng::OsRng)?;
    let entry = store::add_to_folder(folder, sql, name, engine, &key).map_err(refused)?;
    say(out, &format!("{name}: handle {}, a {} with {} values\n", entry.handle, entry.kind.word(), entry.call_arity()))?;
    say(out, &format!("Next: azproxy relay push-statements --site {host} --folder {} --network NAME, then package and deploy the site\n", folder.display()))?;
    Ok(exit::OK)
}

/// The two halves of the approved statements: of a folder (`--folder`), of two files, or as one JSON text on the standard input (`--pair -`).
pub(super) fn pair_of(parsed: &Parsed, env: &Env) -> Result<(String, String), Failure> {
    const CAP: u64 = 16 * 1024 * 1024;
    let text = |path: &Path| perm::read_capped(path, CAP).and_then(|bytes| String::from_utf8(bytes).map_err(|_| refused(format!("{} is not UTF-8 text", path.display()))));
    if parsed.value("pair") == Some("-") {
        let input = env.stdin.as_ref().ok_or_else(|| Failure::usage("relay push-statements: --pair - reads the standard input"))?.read(CAP as usize).map_err(|error| Failure::io("stdin", &error))?;
        let value: Value = serde_json::from_slice(&input).map_err(|_| refused("the statements on the standard input are not JSON"))?;
        let half = |name: &str| value[name].as_str().map(str::to_string).ok_or_else(|| refused(format!("the statements on the standard input have no {name:?}")));
        return Ok((half("manifest")?, half("text")?));
    }
    if let Some(folder) = parsed.value("folder") {
        let folder = Path::new(folder);
        return Ok((text(&folder.join(azlin_sdt::statements::FILE))?, text(&folder.join(azlin_sdt::statements::TEXT_FILE))?));
    }
    Ok((text(Path::new(need(parsed, "manifest", "push-statements")?))?, text(Path::new(need(parsed, "text-store", "push-statements")?))?))
}

/// `azproxy relay SUB --site HOST ...`.
///
/// # Errors
///
/// A usage failure (64) for a call that names no server or lacks a flag, a refusal (2) with the sentence of the relay, the failures of
/// the disk or of the connection.
pub fn run(parsed: &Parsed, env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    let sub = parsed.positionals.first().map_or("", String::as_str);
    let host = site_of(parsed, "relay")?;
    if sub == "add" {
        return add(parsed, env, host, out);
    }
    #[cfg(feature = "install")]
    if let Some(servers) = super::remote::servers_of(parsed)? {
        return super::remote::command(parsed, env, &servers, sub, host, out);
    }
    let root = root_of(parsed, "relay")?;
    let site = Store::new(&root).site(host)?;
    if !site.root().is_dir() {
        return Err(refused(format!("{host} is not a site of this server: publish it first")));
    }
    let relay_dir = site.relay_dir();
    let own = || own_like(&root, &[relay_dir.clone(), relay_dir.join("config.toml"), relay_dir.join(CA_FILE), relay_dir.join("statements.json"), relay_dir.join("statements.json.old"), relay_dir.join("disabled.txt")]);
    let done = |out: &mut dyn Write, text: String| -> Result<i32, Failure> {
        if parsed.has("json") {
            say(out, &format!("{}\n", json!({ "ok": true, "message": text })))?;
        } else {
            say(out, &format!("{text}\n"))?;
        }
        Ok(exit::OK)
    };
    match sub {
        "topology" | "nodes" | "promote" => super::topology::command::run(sub, parsed, env, &root, host, out),
        "settings" => {
            let text = super::settings::run(&parsed.positionals[1..], &relay_dir, parsed.has("json")).map_err(refused)?;
            own()?;
            say(out, &text)?;
            Ok(exit::OK)
        }
        "bind" => {
            let (cfg, authority) = bind(parsed, env, &relay_dir, host)?;
            // The topology wins over the configuration, so a new address has to go there too.
            let single = super::topology::rebound(&relay_dir, &cfg).map_err(refused)?;
            if let Some(pem) = authority {
                perm::make_private_dir(&relay_dir)?;
                perm::write_file(&relay_dir.join(CA_FILE), &pem, 0o600, true)?;
            }
            store::save_config(&relay_dir, &cfg).map_err(refused)?;
            let written = single.map_or(Ok(()), |single| single.save(&relay_dir)).map_err(refused);
            let topology = relay_dir.join(super::topology::config::FILE);
            own_like(&root, &[topology.with_extension("lock"), topology])?;
            own()?;
            written?;
            done(out, format!("{host} uses {} ({}, TLS {})", cfg.address.as_deref().unwrap_or("the address in its secret"), cfg.who_may_write.word(), cfg.tls.word()))
        }
        "unbind" => {
            let is_damaged = super::topology::config::Topology::load(&relay_dir).is_err();
            unbind(&root, &relay_dir, host)?;
            let left = if is_damaged { format!(". Its topology could not be read, so the passwords of its servers may still be in {}", root.join("secrets").join(host).display()) } else { String::new() };
            done(out, format!("{host} has no database any more{left}"))
        }
        "check" => {
            let cfg = store::load_config(&relay_dir).map_err(|_| refused(format!("{host} has no database: azproxy relay bind --site {host}")))?;
            let health = look(&cfg, &root, host);
            if parsed.has("json") {
                say(out, &format!("{}\n", json!({ "host": host, "alias": cfg.alias, "ok": health.ok, "engine": health.engine, "latency_ms": health.latency_ms, "message": health.message })))?;
            } else {
                say(out, &format!("{host}: {}\n", health.message.as_deref().map_or_else(|| format!("ok ({} ms)", health.latency_ms), |why| format!("failed: {why}"))))?;
            }
            Ok(if health.ok { exit::OK } else { exit::REFUSED })
        }
        "push-statements" => {
            let (manifest, text) = pair_of(parsed, env)?;
            let count = store::push_statements(&relay_dir, manifest.as_bytes(), text.as_bytes()).map_err(refused)?;
            own()?;
            done(out, format!("{host} has {count} approved statements"))
        }
        "statements" => {
            let value = statements_json(&relay_dir)?;
            if parsed.has("json") {
                say(out, &format!("{value}\n"))?;
            } else {
                for row in value["statements"].as_array().into_iter().flatten() {
                    let word = |name: &str| row[name].as_str().unwrap_or("").to_string();
                    say(out, &format!("{} {} {} {} {}\n", word("id"), word("handle"), word("name"), word("kind"), word("state")))?;
                }
            }
            Ok(exit::OK)
        }
        "approve" | "enable" => {
            let id = need(parsed, "id", sub)?;
            if !store::list_statements(&relay_dir).map_err(refused)?.iter().any(|row| row.id == id) {
                return Err(refused(format!("{host} has no statement {id}: azproxy relay statements --site {host} lists them")));
            }
            store::enable_statement(&relay_dir, id).map_err(refused)?;
            own()?;
            done(out, format!("statement {id} of {host} runs"))
        }
        "disable" => {
            let id = need(parsed, "id", sub)?;
            store::disable_statement(&relay_dir, id).map_err(refused)?;
            own()?;
            done(out, format!("statement {id} of {host} is refused from now on"))
        }
        "audit" => audit_command(parsed, &relay_dir, out),
        other => Err(Failure::usage(format!("relay: {other:?} is none of bind, unbind, check, add, push-statements, statements, approve, disable, enable, audit, settings, topology, nodes and promote"))),
    }
}

#[cfg(test)]
#[path = "command_test.rs"]
mod tests;
