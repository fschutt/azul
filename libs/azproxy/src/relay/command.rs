//! `azproxy relay ...` and `azproxy set --site HOST --secret NAME`, in two forms: on the server itself with `--root DIR`, and from the
//! owner's computer with `--proxy NAME` or `--network NAME`, which runs the first form on each server over ssh ([`super::remote`]).
//! A call that names neither is refused: a relay on the owner's computer would serve nobody, and its secret would lie there in the clear.

use std::{
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use serde_json::{json, Value};
use zeroize::Zeroizing;

use super::{
    audit,
    backend::{BackendConfig, BackendKind, DbAddress, RelayError, SqlBackend, TlsMode, ENGINES},
    dialect,
    store::{self, BrowserAccess, RelayConfig, RelayMode, WritePolicy, MAX_SECRET_BYTES},
};
use crate::{
    args::Parsed,
    changes::{self, Change},
    cli::{say, Env},
    outcome::{self, Answer, Cause, Left, Reason},
    store::{valid_site_name, Store},
};

/// The file of an authority that the owner gave (`--ca`), in the folder of the relay.
pub static CA_FILE: &str = "ca.pem";
/// The secret with which the app of the site signs in to its relay (made by the proxy).
pub static APP_SECRET: &str = "AZL_DB_PASSWORD";
/// What a site that had no database meets when it gets one.
static FIRST_BIND: &str = "The app starts again on this database. The contents of its SQLite file are not moved over; they come back with unbind. The jobs db-backup and db-snapshot do not save this database, and a preview writes to it";
/// The most bytes of one part of an export.
const MAX_PART: usize = 512 * 1024;

pub(super) fn refused(why: impl Into<String>) -> Failure {
    Failure::new(exit::REFUSED, "relay-refused", why)
}

/// Ends a command that ran on the server itself (`--root`). With `--json` a failure is an answer too, with its code: the computer that asks acts on
/// the code and shows the message, and reads neither out of a sentence.
pub(crate) fn said(parsed: &Parsed, out: &mut dyn Write, done: Result<i32, Failure>) -> Result<i32, Failure> {
    match done {
        Err(failure) if parsed.has("json") && parsed.value("root").is_some() => {
            say(out, &crate::json::pretty(&outcome::failure_to_value(&failure)))?;
            Ok(failure.exit)
        }
        Err(failure) => Err(failure),
        Ok(status) => Ok(status),
    }
}

/// Says what was done on the server itself and what of it is left, as a line or as the JSON that the owner's computer reads, and gives the status.
fn told(parsed: &Parsed, out: &mut dyn Write, text: &str, left: Vec<Left>) -> Result<i32, Failure> {
    let value = with_left(json!({ "ok": true, "message": text }), &left);
    say(out, &if parsed.has("json") { crate::json::pretty(&value) } else { answer_text(&value) })?;
    Ok(Answer::with_left((), left).end().code())
}

fn with_left(mut value: Value, left: &[Left]) -> Value {
    if !left.is_empty() {
        value["left"] = left.iter().map(outcome::left_to_value).collect();
    }
    value
}

/// The configuration of the database of a site. One that is not there and one that cannot be used are two answers.
pub(super) fn config_of(relay_dir: &Path) -> Result<RelayConfig, Failure> {
    if store::fs_missing(&relay_dir.join("config.toml")) {
        return Err(Failure::new(exit::REFUSED, outcome::NO_DATABASE, "this site has no database yet: azproxy relay bind gives it one"));
    }
    store::load_config(relay_dir).map_err(|why| refused(format!("the configuration of the database of this site cannot be used: {why}")))
}

pub(crate) fn site_of<'a>(parsed: &'a Parsed, what: &str) -> Result<&'a str, Failure> {
    let host = parsed.value("site").ok_or_else(|| Failure::usage(format!("{what}: say which site: --site HOST")))?;
    if valid_site_name(host) {
        Ok(host)
    } else {
        Err(Failure::usage(format!("{host:?} is not a host name: use lower case letters, digits, - and . (for example pages.example.org)")))
    }
}

/// The state folder of the server this runs on: `--root DIR`, which has to be the folder of a proxy.
pub(crate) fn root_of(parsed: &Parsed, what: &str) -> Result<PathBuf, Failure> {
    let Some(dir) = parsed.value("root") else {
        return Err(Failure::new(exit::USAGE, "relay-server", format!("{what}: say which server: --proxy NAME or --network NAME (on the server itself: --root DIR)")));
    };
    let root = std::path::absolute(dir).map_err(|error| Failure::io(dir, &error))?;
    if root.join("bridge.key").is_file() || root.join("sites").is_dir() {
        as_owner(&root, own_user())?;
        Ok(root)
    } else {
        Err(Failure::new(exit::REFUSED, "relay-server", format!("{} is not the state folder of a proxy", root.display())))
    }
}

/// The user this program runs as, and its name; `None` on a system without `/proc`.
pub(crate) fn own_user() -> Option<u32> {
    owner_of(Path::new("/proc/self")).ok().flatten()
}

/// The user that a file or folder belongs to; `None` on a system whose users have no numbers.
fn owner_of(path: &Path) -> std::io::Result<Option<u32>> {
    let meta = std::fs::metadata(path)?;
    #[cfg(unix)]
    return Ok(Some(std::os::unix::fs::MetadataExt::uid(&meta)));
    #[cfg(not(unix))]
    {
        let _ = meta;
        Ok(None)
    }
}

/// The name of a user, from `/etc/passwd`; its number when it has none there.
fn user_name(uid: u32) -> String {
    let text = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    text.lines().map(|line| line.split(':').collect::<Vec<_>>()).find(|parts| parts.get(2) == Some(&uid.to_string().as_str())).and_then(|parts| parts.first().map(|name| (*name).to_string())).unwrap_or_else(|| format!("#{uid}"))
}

/// Refuses to write in the folder of a proxy as another user than the one it belongs to. What root wrote there the proxy could not read,
/// and a link that the user of the proxy put there would lead root to a file of its choice.
pub(crate) fn as_owner(root: &Path, user: Option<u32>) -> Result<(), Failure> {
    let owner = owner_of(root).map_err(|error| Failure::io(&root.display().to_string(), &error))?;
    match (user, owner) {
        (Some(user), Some(owner)) if user != owner => Err(Failure::new(exit::DENIED, "relay-user", format!("{} belongs to {name}, and this runs as {}: run it as {name} (sudo -u {name} azproxy ...)", root.display(), user_name(user), name = user_name(owner)))),
        _ => Ok(()),
    }
}

/// The bytes of `--file PATH`, or of the standard input. `what` names the command.
pub(crate) fn secret_input(parsed: &Parsed, env: &Env, what: &str) -> Result<Zeroizing<Vec<u8>>, Failure> {
    let cap = usize::try_from(MAX_SECRET_BYTES).unwrap_or(usize::MAX);
    let raw = Zeroizing::new(if let Some(path) = parsed.value("file") {
        perm::read_capped(Path::new(path), MAX_SECRET_BYTES)?
    } else if let Some(input) = &env.stdin {
        input.read(cap).map_err(|error| Failure::io("stdin", &error))?
    } else {
        return Err(Failure::usage(format!("{what}: give the value on the standard input or with --file PATH")));
    });
    let text = raw.strip_suffix(b"\n").unwrap_or(&raw);
    let text = text.strip_suffix(b"\r").unwrap_or(text);
    if text.is_empty() {
        return Err(Failure::usage(format!("{what}: the value is empty")));
    }
    Ok(Zeroizing::new(text.to_vec()))
}

/// Writes a secret of a site in the state folder `root` of a proxy, for the user the proxy runs as.
///
/// # Errors
///
/// A usage failure for a name that is none, an IO failure (74).
pub fn write_secret(root: &Path, host: &str, name: &str, value: &[u8]) -> Result<(), Failure> {
    store::secret_write(&root.join("secrets"), host, name, value).map(|_| ())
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
    not_the_apps(name)?;
    #[cfg(feature = "install")]
    if let Some(servers) = super::remote::servers_of(parsed)? {
        let value = secret_input(parsed, env, "set --secret")?;
        let home = crate::cli::home_of(env)?;
        let done = super::remote::set_secret(&crate::cli::CliSsh::of(env), &home, &servers, host, name, &value)?;
        let left: Vec<String> = super::remote::local_leftovers(&home).into_iter().filter(|(site, _)| site == host).map(|(_, name)| name).collect();
        let status = super::remote::report(env, &done, parsed.has("json"), out)?;
        if !left.is_empty() && !parsed.has("json") {
            say(out, &format!("still on this computer, unprotected, from an earlier version: {} (in {}). Set each on the servers, or delete it\n", left.join(", "), home.dir().join("secrets").join(host).display()))?;
        }
        return Ok(status);
    }
    let done = set_secret_here(parsed, env, host, name, out);
    said(parsed, out, done)
}

fn set_secret_here(parsed: &Parsed, env: &Env, host: &str, name: &str, out: &mut dyn Write) -> Result<i32, Failure> {
    let root = root_of(parsed, "set --secret")?;
    write_secret(&root, host, name, &secret_input(parsed, env, "set --secret")?)?;
    changes::note_or_say(&root, env.now, &Change { who: &changes::login(env), what: changes::what::SECRET, site: host, name, more: "" });
    told(parsed, out, &format!("secret {name} written for {host}"), Vec::new())
}

/// The names under which the proxy keeps what it makes itself for a site, and the login of its mail server, begin with this.
static OWN: &str = "AZL_";

/// Whether a secret of this name is the proxy's own. An app never gets it by asking for the name.
pub(crate) fn is_own(name: &str) -> bool {
    name.get(..OWN.len()).is_some_and(|head| head.eq_ignore_ascii_case(OWN))
}

/// Refuses the names of the proxy's own secrets: a password of the owner there would be handed to the app, or written over.
pub(super) fn not_the_apps(name: &str) -> Result<(), Failure> {
    if is_own(name) {
        return Err(Failure::usage(format!("the names that begin with {OWN} are for the secrets that the proxy makes itself: take another one, such as DB_PASSWORD")));
    }
    Ok(())
}

/// `azproxy set --site HOST --runs-on SERVER`: which server of a network runs an app that keeps files ([`crate::peers::seat`]).
///
/// # Errors
///
/// A usage failure (64) for a call that names no server, a refusal for a server that is not in the network, the failures of the disk or of
/// the connection.
pub fn set_seat(parsed: &Parsed, env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    let host = site_of(parsed, "set")?;
    let server = parsed.value("runs-on").filter(|name| crate::home::valid_name(name)).ok_or_else(|| Failure::usage("set: --runs-on needs the name of a server of the network"))?;
    if parsed.has("secret") || !parsed.positionals.is_empty() {
        return Err(Failure::usage("set --runs-on: say one thing at a time"));
    }
    #[cfg(feature = "install")]
    if let Some(servers) = super::remote::servers_of(parsed)? {
        if server == crate::peers::seat::HERE && matches!(servers, super::remote::Servers::Network(_)) {
            return Err(Failure::usage("set --runs-on here: say which one server with --proxy NAME"));
        }
        let done = super::remote::set_seat(&crate::cli::CliSsh::of(env), &crate::cli::home_of(env)?, &servers, host, server)?;
        return super::remote::report(env, &done, parsed.has("json"), out);
    }
    let done = set_seat_here(parsed, env, host, server, out);
    said(parsed, out, done)
}

fn set_seat_here(parsed: &Parsed, env: &Env, host: &str, server: &str, out: &mut dyn Write) -> Result<i32, Failure> {
    let root = root_of(parsed, "set --runs-on")?;
    crate::peers::seat::move_to(&root, host, server)?;
    changes::note_or_say(&root, env.now, &Change { who: &changes::login(env), what: changes::what::RUNS_ON, site: host, name: server, more: "" });
    told(parsed, out, &format!("{host} runs on {server}. Its files stay where they are: what is not on {server} has to be brought there"), Vec::new())
}

fn need<'a>(parsed: &'a Parsed, name: &str, sub: &str) -> Result<&'a str, Failure> {
    parsed.value(name).ok_or_else(|| Failure::usage(format!("relay {sub}: --{name} is needed")))
}

/// What `--tls` and `--ca` ask for, and the certificate of the authority that is to be written.
type Tls = Option<(TlsMode, Option<Vec<u8>>)>;

fn tls_of(parsed: &Parsed, env: &Env, relay_dir: &Path, engine: BackendKind) -> Result<Tls, Failure> {
    let ca = parsed.value("ca");
    match (parsed.value("tls"), ca) {
        (None, None) => Ok(None),
        (Some("system"), None) => Ok(Some((TlsMode::VerifySystem, None))),
        (Some("plaintext"), None) => Ok(Some((TlsMode::Plaintext, None))),
        (None | Some("ca"), Some(_)) if engine == BackendKind::LibSql => Err(Failure::usage("relay bind: --ca is for mysql; a libSQL database is checked by the public authorities")),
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
fn bind(parsed: &Parsed, env: &Env, site: &Store, host: &str) -> Result<(RelayConfig, Option<Vec<u8>>), Failure> {
    let relay_dir = &site.relay_dir();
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
            crate::app_database::Kinds::of_site(site, env.now).allow(host, engine)?;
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
    // What is given here stays as it is said, whatever the program does by itself later.
    for (option, name) in [("browser", "browser"), ("browser-text", "browser_text"), ("only-our-writes", "only_our_writes"), ("tls", "tls"), ("ca", "tls")] {
        if parsed.value(option).is_some() {
            cfg.set.insert(name);
        }
    }
    match parsed.value("browser-text") {
        Some("on") => cfg.browser_text = true,
        Some("off") => cfg.browser_text = false,
        Some(other) => return Err(Failure::usage(format!("relay bind: --browser-text is on or off, not {other:?}"))),
        None => {}
    }
    match parsed.value("only-our-writes") {
        Some("on") => cfg.only_our_writes = true,
        Some("off") => cfg.only_our_writes = false,
        Some(other) => return Err(Failure::usage(format!("relay bind: --only-our-writes is on or off, not {other:?}"))),
        None => {}
    }
    if let Some(word) = parsed.value("browser") {
        cfg.browser = BrowserAccess::from_word(word).ok_or_else(|| Failure::usage("relay bind: --browser is off, read or write"))?;
    }
    if let Some(name) = parsed.value("secret") {
        if !store::valid_secret_name(name) {
            return Err(Failure::usage(format!("{name:?} is no name of a secret: up to 64 letters, digits, _ and -")));
        }
        not_the_apps(name)?;
        cfg.secret_name = name.to_string();
    }
    if let Some(text) = parsed.value("url") {
        cfg.address = Some(DbAddress::parse(cfg.engine, text).map_err(|error| Failure::usage(format!("relay bind: {error}")))?.to_text());
        cfg.token_secret_name = None;
    }
    // The app of the site is its own server code and sends the SQL it is written with; a browser never may. libSQL has no way for an app.
    cfg.mode = if cfg.engine == BackendKind::MySql { RelayMode::Text } else { RelayMode::Handles };
    // A configuration of the first form knew no sign-in and fewer columns that no visitor sees.
    if cfg.who_may_write == WritePolicy::Any {
        cfg.who_may_write = WritePolicy::Claim;
    }
    for column in RelayConfig::default().secret_columns {
        if !cfg.secret_columns.iter().any(|have| have.eq_ignore_ascii_case(&column)) {
            cfg.secret_columns.push(column);
        }
    }
    let mut authority = None;
    if let Some((tls, pem)) = tls_of(parsed, env, relay_dir, cfg.engine)? {
        (cfg.tls, authority) = (tls, pem);
    } else if cfg.engine == BackendKind::LibSql && matches!(cfg.tls, TlsMode::VerifyCa(_)) {
        cfg.tls = TlsMode::VerifySystem;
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
    /// The approved statements that this database cannot run, by name, handle and reason.
    pub failing: Vec<(String, String, String)>,
    /// What does not run with a database that answers, or could not be asked.
    pub left: Vec<Left>,
    /// A right of the database user that the site does not need, or that the setting of the site denies.
    pub note: Option<String>,
    /// What the app says otherwise than this kind of server understands, and how it is said to it.
    pub translations: Vec<String>,
}

/// What the rights of the database user say against the setting. The session of a site is read only where the setting says so, and texts that
/// reach for files are refused, but the rights of the user are the wall behind both.
fn rights_note(grants: &[String], read_only: bool) -> Option<String> {
    let (mut writes, mut files) = (false, false);
    for grant in grants {
        let upper = grant.to_ascii_uppercase();
        let Some((rights, rest)) = upper.strip_prefix("GRANT ").and_then(|text| text.split_once(" ON ")) else { continue };
        let all = rights.contains("ALL PRIVILEGES");
        files |= rights.split(',').any(|right| right.trim() == "FILE") || (all && rest.starts_with("*.*"));
        writes |= all || rights.split(',').any(|right| ["INSERT", "UPDATE", "DELETE", "CREATE", "DROP", "ALTER"].contains(&right.trim()));
    }
    let mut notes = Vec::new();
    if read_only && writes {
        notes.push("the site is set to read only and its database user may write: give it a user with SELECT alone");
    }
    if files {
        notes.push("the database user may read and write files of the database server (FILE): take this right away");
    }
    (!notes.is_empty()).then(|| notes.join("; "))
}

/// How long the database is asked about statements, one after the other.
const ASK_MOST: Duration = Duration::from_secs(20);

/// Signs in to the database of the site once, from this machine, and lets it read every approved statement without running it: a place
/// where the grammar wants a written text and not a value (`SEPARATOR ?`), or a table that is not there, is found here and not by a
/// visitor.
#[must_use]
pub fn look(cfg: &RelayConfig, root: &Path, host: &str) -> Health {
    let started = Instant::now();
    let (relay_dir, secrets) = (Store::new(root).site(host).map(|site| site.relay_dir()).unwrap_or_default(), root.join("secrets"));
    let checked = |backend: BackendConfig| super::check_pool(&backend).and_then(|pool| pool.check().map(|()| pool)).map_err(|error| error.to_string());
    let result = store::backend_of(cfg, &secrets, host).and_then(checked);
    let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let (mut failing, mut left) = (Vec::new(), Vec::new());
    let (mut note, mut against, mut translations) = (None, None, Vec::new());
    if let Ok(pool) = &result {
        // A list that was cut may hide a right.
        let ask = |question: &str| pool.execute(question, &[], 200).and_then(|answer| if answer.truncated { Err(RelayError::BadConfig("the database user has more than 200 lines of rights".to_string())) } else { dialect::lines(&answer.rows) });
        let server = if cfg.engine == BackendKind::MySql { ask("SELECT VERSION(), @@version_comment").map(|said| dialect::Server::of(&said.join(" "))).unwrap_or_default() } else { dialect::Server::default() };
        translations = server.translations().iter().map(|one| format!("{}: {}", one.name, one.does)).collect();
        if !server.keeps_read_only() && (cfg.browser != BrowserAccess::Off || cfg.who_may_write == WritePolicy::ReadOnly) {
            against = dialect::only_reads(&mut |question| ask(question)).err().map(|error| error.to_string());
        }
        if cfg.engine == BackendKind::MySql {
            note = rights_note(&ask("SHOW GRANTS").unwrap_or_default(), cfg.who_may_write == WritePolicy::ReadOnly);
        }
        let unasked = |text: String| Left::Open(Reason::new(Cause::StatementsUnasked, text));
        let list = match store::load_allowlist(&relay_dir, false, cfg.handles_cap) {
            Ok((list, _)) => list,
            Err(why) => {
                left.push(unasked(format!("the approved statements cannot be read: {why}")));
                Default::default()
            }
        };
        let asked = Instant::now();
        for (at, entry) in list.entries().iter().enumerate().filter(|(_, entry)| entry.kind != crate::sqlgate::allowlist::Kind::Session) {
            if asked.elapsed() >= ASK_MOST {
                left.push(unasked(format!("{} more statements were not asked: the time was over", list.len() - at)));
                break;
            }
            match entry.runs().iter().try_for_each(|sql| pool.prepare(sql).map(|_| ())) {
                Err(error) if error.is_connection_error() => {
                    left.push(unasked(format!("{} statements were not asked, because the connection to the database broke: {error}", list.len() - at)));
                    break;
                }
                Err(error) => failing.push((entry.name.clone(), entry.handle.clone(), error.to_string())),
                Ok(_) => {}
            }
        }
    }
    if !failing.is_empty() {
        let names: Vec<String> = failing.iter().map(|(name, handle, why)| format!("{name} ({handle}): {why}")).collect();
        left.insert(0, Left::Undone(Reason::new(Cause::StatementsFail, format!("{} of the approved statements do not run on the database: {}", names.len(), names.join("; ")))));
    }
    // The app of a site that writes has its database all the same; one that is set to read only gets none.
    let mut message = result.err();
    if let Some(against) = against {
        if cfg.who_may_write == WritePolicy::ReadOnly {
            message = Some(against);
        } else {
            let line = format!("no statement of visitors runs: {against}");
            note = Some(note.map_or(line.clone(), |note| format!("{note}; {line}")));
        }
    }
    Health { ok: message.is_none(), engine: cfg.engine.word().to_string(), latency_ms, message, failing, left, note, translations }
}

/// What a check found, as JSON.
fn health_json(host: &str, alias: &str, health: &Health) -> Value {
    let mut value = json!({ "host": host, "alias": alias, "ok": health.ok, "engine": health.engine, "latency_ms": health.latency_ms, "message": health.message, "failing": failing_json(health), "note": health.note, "translations": health.translations });
    if !health.ok {
        value["state"] = json!("partly");
        value["code"] = json!(outcome::DATABASE_CHECK);
    }
    with_left(value, &health.left)
}

/// The statements that do not run on the database, as JSON.
fn failing_json(health: &Health) -> Vec<Value> {
    health.failing.iter().map(|(name, handle, why)| json!({ "name": name, "handle": handle, "message": why })).collect()
}

/// `unbind`: the secret that the configuration names goes, the password of the app, the authority, and last the configuration, so that a
/// call that was cut short finds the names again. The statements and the audit log stay.
fn unbind(root: &Path, relay_dir: &Path, host: &str) -> Result<bool, Failure> {
    let secrets = root.join("secrets").join(host);
    let named = store::secrets_named(relay_dir);
    let secret_files = named.names.into_iter().chain([APP_SECRET.to_string()]).map(|name| secrets.join(name));
    let files = secret_files.chain([relay_dir.join(CA_FILE), relay_dir.join("config.toml")]);
    for file in files {
        match std::fs::remove_file(&file) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(Failure::io(&file.display().to_string(), &error)),
            _ => {}
        }
    }
    Ok(named.unsure)
}

/// The id of the statement that `word` names: by its id, its handle or its name, which stand beside each other in the list.
fn statement_of(rows: &[store::StatementSummary], word: &str, host: &str) -> Result<String, Failure> {
    let found: Vec<&store::StatementSummary> = rows.iter().filter(|row| row.id == word || row.handle == word || row.name == word).collect();
    match found.as_slice() {
        [one] => match &one.left_out {
            Some(why) => Err(refused(format!("the statement {word} of {host} runs for nobody: it {why}"))),
            None => Ok(one.id.clone()),
        },
        [] => Err(refused(format!("{host} has no statement {word}: azproxy relay statements --site {host} lists them"))),
        _ => Err(refused(format!("{host} has {} statements named {word}: give the id of one", found.len()))),
    }
}

fn statements_json(relay_dir: &Path) -> Result<Value, Failure> {
    let rows = store::list_statements(relay_dir).map_err(refused)?;
    let state = |s: &store::StatementSummary| if s.left_out.is_some() { "refused" } else if s.disabled { "disabled" } else { "approved" };
    let items: Vec<Value> = rows.iter().map(|s| json!({ "id": s.id, "handle": s.handle, "name": s.name, "alias": s.alias, "kind": s.kind, "params": s.params, "state": state(s), "why": s.left_out, "hits": 0u64 })).collect();
    Ok(json!({ "ok": true, "statements": items }))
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
    let value = if parsed.has("verify") {
        let mut value = json!({ "ok": verified.is_ok(), "chain_intact_up_to": intact, "broken_at": broken, "checked": checked, "message": message });
        if verified.is_err() {
            value["state"] = json!("partly");
            value["code"] = json!(outcome::LOG_BROKEN);
        }
        value
    } else {
        let limit = match parsed.value("limit") {
            Some(text) => text.parse::<usize>().map_err(|_| Failure::usage("relay audit: --limit is a number"))?.min(500),
            None => 50,
        };
        let records = audit::newest(&path, limit).map_err(refused)?;
        let entries: Vec<Value> = records.iter().map(|r| json!({ "seq": r.seq, "at": r.ts, "action": r.kind, "alias": r.alias, "statement_id": r.stmt, "actor": "relay", "outcome": r.decision.word(), "reason": r.reason, "count": r.count, "rows": r.rows, "prev_hash": r.prev_hash, "hash": r.hash })).collect();
        // The entries of a log that somebody changed are shown, and nobody takes them for true.
        let left: Vec<Left> = verified.as_ref().err().map(|tamper| Left::Undone(Reason::new(Cause::LogBroken, format!("the chain is broken at {}: {}", tamper.seq.unwrap_or(tamper.line), tamper.reason)))).into_iter().collect();
        with_left(json!({ "ok": true, "chain_intact_up_to": intact, "broken_at": broken, "entries": entries }), &left)
    };
    say(out, &if as_json { crate::json::pretty(&value) } else { answer_text(&value) })?;
    Ok(match (&verified, parsed.has("verify")) {
        (Ok(_), _) => exit::OK,
        (Err(_), true) => exit::REFUSED,
        (Err(_), false) => exit::FAILED,
    })
}

/// The answer of a command, which is JSON between two programs, as lines for a person.
pub(crate) fn answer_text(value: &Value) -> String {
    let word = |row: &Value, name: &str| match &row[name] {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    };
    let lines = |rows: &[Value], names: &[&str], none: &str| {
        if rows.is_empty() {
            return format!("{none}\n");
        }
        rows.iter().map(|row| format!("{}\n", names.iter().map(|name| word(row, name)).collect::<Vec<_>>().join(" "))).collect::<String>()
    };
    // What of it is not done, or not known.
    let trouble = outcome::of_value(value.clone()).trouble();
    let left = match outcome::of_value(value.clone()) {
        Answer::Partly { left, .. } => left,
        Answer::Done(_) | Answer::Refused(_) | Answer::Failed(_) | Answer::NoAnswer { .. } | Answer::NotKnown(_) | Answer::NotAsked(_) => Vec::new(),
    };
    let more: String = left.iter().map(|part| format!("  {}\n", part.reason().text)).collect();
    if let Some(rows) = value["statements"].as_array() {
        return lines(rows, &["id", "handle", "name", "kind", "state", "why"], "no approved statements") + &more;
    }
    if let Some(rows) = value["entries"].as_array() {
        return lines(rows, &["seq", "at", "statement_id", "action", "outcome", "reason", "count", "rows"], "the log is empty") + &more;
    }
    if let Some(rows) = value["settings"].as_array() {
        let columns: Vec<&str> = value["secret_columns"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let ours = if value["only_our_writes"] == true { "on" } else { "off" };
        return rows.iter().map(|row| format!("{}={}\n", word(row, "name"), word(row, "value"))).collect::<String>() + &format!("only_our_writes={ours}\nsecret_columns={}\n", columns.join(","));
    }
    if value.get("checked").is_some() {
        return match value["ok"].as_bool() {
            Some(true) => format!("the chain is intact up to {} ({} entries)\n", value["chain_intact_up_to"], value["checked"]),
            _ => format!("the chain is broken at {}: {}\n", value["broken_at"], word(value, "message")),
        };
    }
    if value.get("latency_ms").is_some() {
        let note = value["note"].as_str().map_or_else(String::new, |note| format!("  {note}\n"));
        let said: String = value["translations"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|line| format!("  translated: {line}\n")).collect();
        let note = format!("{said}{note}");
        return if value["ok"] == true { format!("ok ({} ms)\n{note}{more}", value["latency_ms"]) } else { format!("failed: {}\n", word(value, "message")) };
    }
    trouble.map_or_else(|| format!("{}\n", word(value, "message")), |trouble| format!("{}; {trouble}\n", word(value, "message")))
}

/// `relay add`: approves one statement in the folder of a site on the owner's computer. The list (`statements.toml`) goes into the
/// package with the next `azproxy package`; the SQL (`statements.text.toml`) goes to the servers with `relay push-statements`.
fn add(parsed: &Parsed, env: &Env, host: &str, out: &mut dyn Write) -> Result<i32, Failure> {
    let folder = Path::new(need(parsed, "folder", "add")?);
    if !azlin_sdt::sitefile::present(folder) {
        return Err(Failure::usage(format!("relay add: {} has no azproxy.json: give the folder of the site", folder.display())));
    }
    if let Some(file) = parsed.value("reads") {
        return add_reads(parsed, env, host, folder, Path::new(file), out);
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
    let engine = engine_of_add(parsed)?;
    let key = crate::package::site_key(&crate::cli::home_of(env)?, host, &mut azul_crypto::rng::OsRng)?;
    let (entry, left_out) = store::add_to_folder(folder, sql, name, engine, &key).map_err(refused)?;
    let shown = crate::sqlgate::settings::shown(&entry.template);
    if parsed.has("json") {
        let rows: Vec<Value> = left_out.iter().map(|one| json!({ "name": one.name, "handle": one.handle, "why": one.why })).collect();
        say(out, &crate::json::pretty(&json!({ "ok": true, "name": name, "handle": entry.handle, "kind": entry.kind.word(), "params": entry.call_arity(), "shows": shown, "refused": rows })))?;
        return Ok(exit::OK);
    }
    for one in &left_out {
        say(out, &format!("{} ({}) stays as it is written and cannot run: it {}\n", one.name, one.handle, one.why))?;
    }
    say(out, &format!("{name}: handle {}, a {} with {} values\n", entry.handle, entry.kind.word(), entry.call_arity()))?;
    say(out, &format!("Every visitor can run it and read what it gives: {shown}\n"))?;
    say(out, &format!("Next: azproxy relay push-statements --site {host} --folder {} --network NAME, then package and deploy the site\n", folder.display()))?;
    Ok(exit::OK)
}

fn engine_of_add(parsed: &Parsed) -> Result<BackendKind, Failure> {
    parsed.value("engine").map_or(Some(BackendKind::MySql), |word| BackendKind::from_word(word).filter(|_| ENGINES.contains(&word))).ok_or_else(|| Failure::usage(format!("relay add: --engine is one of {}", ENGINES.join(", "))))
}

/// `relay add --reads`: approves the reads of an app, with what everybody may read of its tables ([`super::filter`]).
fn add_reads(parsed: &Parsed, env: &Env, host: &str, folder: &Path, file: &Path, out: &mut dyn Write) -> Result<i32, Failure> {
    if parsed.has("name") || parsed.has("file") {
        return Err(Failure::usage("relay add: --reads names its statements itself: leave --name and --file out"));
    }
    let mut words = std::collections::BTreeMap::new();
    for word in parsed.values("set") {
        let (name, value) = word.split_once('=').ok_or_else(|| Failure::usage(format!("relay add: --set {word} is not WORD=VALUE")))?;
        words.insert(name.to_string(), value.to_string());
    }
    let text = perm::read_capped(file, super::filter::MOST_BYTES as u64)?;
    let text = std::str::from_utf8(&text).map_err(|_| Failure::usage(format!("relay add: {} is not UTF-8 text", file.display())))?;
    let engine = engine_of_add(parsed)?;
    let key = crate::package::site_key(&crate::cli::home_of(env)?, host, &mut azul_crypto::rng::OsRng)?;
    let entries = super::filter::entries(text, &words, store::dialect_of(engine), &key).map_err(refused)?;
    let left_out = store::add_entries_to_folder(folder, &entries, engine).map_err(refused)?;
    let shown = |entry: &crate::sqlgate::allowlist::Entry| entry.gives.as_ref().map_or_else(String::new, |gives| gives.shown());
    if parsed.has("json") {
        let refused: Vec<Value> = left_out.iter().map(|one| json!({ "name": one.name, "handle": one.handle, "why": one.why })).collect();
        let rows: Vec<Value> = entries.iter().map(|entry| json!({ "name": entry.name, "handle": entry.handle, "params": entry.call_arity(), "shows": shown(entry) })).collect();
        say(out, &crate::json::pretty(&json!({ "ok": true, "reads": rows, "refused": refused })))?;
        return Ok(exit::OK);
    }
    for one in &left_out {
        say(out, &format!("{} ({}) stays as it is written and cannot run: it {}\n", one.name, one.handle, one.why))?;
    }
    for entry in &entries {
        say(out, &format!("{}: {}\n", entry.name, shown(entry)))?;
    }
    say(out, &format!("Every visitor can read this, and nothing else of the database. {} reads are approved.\n", entries.len()))?;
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
    let done = here(parsed, env, sub, host, out);
    said(parsed, out, done)
}

/// The command on the server itself.
fn here(parsed: &Parsed, env: &Env, sub: &str, host: &str, out: &mut dyn Write) -> Result<i32, Failure> {
    let root = root_of(parsed, "relay")?;
    let site = Store::new(&root).site(host)?;
    if !site.root().is_dir() {
        return Err(Failure::new(exit::REFUSED, "no-site", format!("{host} is not a site of this server: publish it first")));
    }
    let relay_dir = site.relay_dir();
    let done = |out: &mut dyn Write, text: String| told(parsed, out, &text, Vec::new());
    let note = |what: &str, name: &str, more: &str| changes::note_or_say(&root, env.now, &Change { who: &changes::login(env), what, site: host, name, more });
    match sub {
        "settings" => {
            let words = &parsed.positionals[1..];
            let text = super::settings::run(words, &relay_dir, parsed.has("json"))?;
            if !words.is_empty() {
                note(changes::what::DATABASE_SETTINGS, "", &words.join(" "));
            }
            say(out, &text)?;
            Ok(exit::OK)
        }
        "bind" => {
            let first = store::fs_missing(&relay_dir.join("config.toml"));
            let (cfg, authority) = bind(parsed, env, &site, host)?;
            if let Some(pem) = authority {
                perm::make_private_dir(&relay_dir)?;
                perm::write_file(&relay_dir.join(CA_FILE), &pem, 0o600, true)?;
            }
            store::save_config(&relay_dir, &cfg).map_err(refused)?;
            note(changes::what::DATABASE, &cfg.alias, &format!("{}, {}, TLS {}", cfg.engine.word(), cfg.who_may_write.word(), cfg.tls.word()));
            let changes = if first && cfg.mode == RelayMode::Text { format!(". {FIRST_BIND}") } else { String::new() };
            let live = match crate::control::database_came(&site) {
                Ok(Some(version)) => format!(". Version {version} waited for it and goes live"),
                Ok(None) => String::new(),
                // The database is set all the same.
                Err(failure) => format!(". The version that waits for it could not go live: {}", failure.message),
            };
            done(out, format!("{host} uses {} ({}, TLS {}){changes}{live}", cfg.address.as_deref().unwrap_or("the address in its secret"), cfg.who_may_write.word(), cfg.tls.word()))
        }
        "unbind" => {
            let unsure = unbind(&root, &relay_dir, host)?;
            note(changes::what::NO_DATABASE, "", "");
            // What is left may be the password of a configuration that named another secret: the owner sees the names.
            let left: Vec<String> = std::fs::read_dir(root.join("secrets").join(host)).into_iter().flatten().flatten().map(|entry| entry.file_name().to_string_lossy().to_string()).collect();
            if left.is_empty() {
                return done(out, format!("{host} has no database any more"));
            }
            let text = format!("{host} has no database any more; its other secrets stay: {}", left.join(", "));
            // The configuration is gone, so nobody finds it out later: the owner looks at the secrets now.
            let stay = unsure.then(|| Left::Undone(Reason::new(Cause::SecretsStay, format!("its configuration was damaged, so the password may be one of the secrets that stay: {}", left.join(", ")))));
            let parts: Vec<Left> = stay.into_iter().collect();
            let value = with_left(json!({ "ok": true, "message": text, "secrets": left }), &parts);
            say(out, &if parsed.has("json") { crate::json::pretty(&value) } else { answer_text(&value) })?;
            Ok(Answer::with_left((), parts).end().code())
        }
        "check" => {
            let cfg = config_of(&relay_dir)?;
            let health = look(&cfg, &root, host);
            let value = health_json(host, &cfg.alias, &health);
            say(out, &if parsed.has("json") { crate::json::pretty(&value) } else { format!("{host}: {}", answer_text(&value)) })?;
            Ok(if health.ok { Answer::with_left((), health.left).end().code() } else { exit::REFUSED })
        }
        "push-statements" => {
            let (manifest, text) = pair_of(parsed, env)?;
            // The versions that are on this server go on asking for their own statements: until the next one is live, and after a rollback.
            let versions = site.versions().into_iter().filter_map(|name| crate::site::Site::load(&site.versions_dir().join(name)).ok());
            let listed = versions.filter_map(|version| store::list_in(&version)).flat_map(|text| store::handles_in(&text)).collect();
            let (count, kept) = store::push_keeping(&relay_dir, manifest.as_bytes(), text.as_bytes(), &listed).map_err(refused)?;
            note(changes::what::STATEMENTS, &count.to_string(), "");
            let kept = if kept == 0 { String::new() } else { format!(", {kept} of them for versions that are still here") };
            told(parsed, out, &format!("{host} has {count} approved statements{kept}"), unrun(&relay_dir, &root, host))
        }
        "statements" => {
            let value = statements_json(&relay_dir)?;
            say(out, &if parsed.has("json") { crate::json::pretty(&value) } else { answer_text(&value) })?;
            Ok(exit::OK)
        }
        "approve" | "enable" => {
            let id = &statement_of(&store::list_statements(&relay_dir).map_err(refused)?, need(parsed, "id", sub)?, host)?;
            store::enable_statement(&relay_dir, id).map_err(refused)?;
            note(changes::what::STATEMENT_ON, id, "");
            done(out, format!("statement {id} of {host} runs"))
        }
        "disable" => {
            // The stop of an emergency: a list that cannot be read is no reason to refuse it, an id that is in no list is.
            let id = need(parsed, "id", sub)?;
            let id = &match store::list_statements(&relay_dir) {
                Ok(rows) => statement_of(&rows, id, host)?,
                Err(_) if id.len() >= 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()) => id.to_string(),
                Err(why) => return Err(refused(format!("the list of {host} cannot be read, so give the id of the statement and not its handle: {why}"))),
            };
            store::disable_statement(&relay_dir, id).map_err(refused)?;
            note(changes::what::STATEMENT_OFF, id, "");
            done(out, format!("statement {id} of {host} is refused from now on"))
        }
        "audit" => audit_command(parsed, &relay_dir, out),
        other => Err(Failure::usage(format!("relay: {other:?} is none of bind, unbind, check, add, push-statements, statements, approve, disable, enable, audit and settings"))),
    }
}

/// What of the approved statements does not run on the database of the site, after the list is in place. A site without a database has none that
/// could refuse them.
fn unrun(relay_dir: &Path, root: &Path, host: &str) -> Vec<Left> {
    let unasked = |why: String| vec![Left::Open(Reason::new(Cause::StatementsUnasked, format!("the database could not be asked whether they run: {why}")))];
    match config_of(relay_dir) {
        Ok(cfg) => {
            let health = look(&cfg, root, host);
            health.message.map_or(health.left, unasked)
        }
        Err(failure) if failure.code == outcome::NO_DATABASE => Vec::new(),
        Err(failure) => unasked(failure.message),
    }
}

#[cfg(test)]
#[path = "command_test.rs"]
mod tests;
