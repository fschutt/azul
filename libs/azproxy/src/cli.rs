//! The command line: one function that takes the arguments and the few facts about the computer (as a
//! value, not read from the environment here), and writes to two writers. It returns the exit status; the
//! failures are printed here, once.

use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc},
};

use azdrive_cli::tools::exit::{self, Failure};

use azlin_sdt::{
    sdtfile::{self, OpenOptions as SdtOpen, SdtFile},
    sitemeta::{First as FirstSetting, SiteMeta},
    FileSource,
};

use crate::{
    app_database::Rolled,
    args::{self, Parsed},
    acme, acme_dns, acme_owner, builds, certs,
    changes::{self, Change},
    clock, commands,
    config::{valid_bind, Config},
    connect::{self, connect_local, prepare},
    control, firstrun::{For, Stage}, firstrun_order::{self, AppStand}, folders, help,
    home::Home,
    issue,
    keychain::Keychain,
    lan,
    limits::Limits,
    machines, networks,
    outcome::{self, AllDone, Answer, Answers, Cause, End, Left, Reason},
    package::project::{self, Wanted},
    packager,
    plan::{self, MAX_GRANTS, MAX_GRANT_SECONDS, MIN_GRANT_SECONDS},
    pull, push, random,
    records::{self, Body, PageState, PreviewGrant},
    shows, sitelist,
    store::{pick_site, rooms, valid_site_name, Store},
    tls::Policy,
    unit::{Instance, Mode, CONFIG_PATH},
    webclient::switch::Order,
};

#[cfg(feature = "install")]
use crate::serverlist::{About, CaughtUp, Hears, Leavers, Renewed, Saved};

pub(crate) mod account;
#[cfg(feature = "install")]
mod network;
mod uploads;

/// The transport of a program that has its own way to the servers ([`Env::ssh`]). It has the rule for the key exchange itself.
#[cfg(feature = "install")]
#[derive(Clone)]
pub struct OwnSsh(pub std::sync::Arc<dyn azworkspace_core::ssh::SshTransport>);

#[cfg(feature = "install")]
impl std::fmt::Debug for OwnSsh {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OwnSsh(..)")
    }
}

/// What the command line is told about the computer.
#[derive(Clone, Debug, Default)]
pub struct Env {
    /// The folder of the owner's records and keys, when the computer has one.
    pub home: Option<PathBuf>,
    /// Where the owner's keys are kept: the keyring of the computer, or a file in `home`.
    pub keychain: Keychain,
    /// The folder of this program (the programs for the servers are looked for there).
    pub exe_dir: Option<PathBuf>,
    /// The folder `.ssh` of the person (where the key for a server is looked for when `--key` is not given).
    pub ssh_dir: Option<PathBuf>,
    /// The name of this computer (what `announce` says when `--name` is not given).
    pub host_name: Option<String>,
    /// The variables of the environment of this computer, for the command that `--dns-hook` starts (it gets the ones `--dns-hook-env` names).
    pub vars: Vars,
    /// How a name is looked up (`deploy --acme` asks whether the name of the site points at a server); the look-up of this computer when none.
    pub resolve: Option<crate::mesh::Resolve>,
    /// Seconds since 1970 now.
    pub now: u64,
    /// Reads at most this many bytes of the standard input (`--token -`); none in the tests.
    pub stdin: Option<Input>,
    /// `--allow-classical-kex` was given: ssh may fall back to a classical key exchange with a server that offers no
    /// post-quantum one, and the connection that does says so in one line. Off unless the command line says so.
    pub allow_classical_kex: bool,
    /// The way to the servers of a program that has its own (AzWorkspace reads keys from its key store, `store:NAME`); the
    /// ssh of this computer when none.
    #[cfg(feature = "install")]
    pub ssh: Option<OwnSsh>,
    /// The base address of the Cloudflare API on the loopback (`http://127.0.0.1:PORT/client/v4`), for a program that runs the local
    /// stack of the testbeds; the real API when none. The command line never sets it.
    pub cloudflare_api: Option<String>,
    /// What came of the command on each server, for a program that calls [`run`] itself: it reads these rows, and never the text.
    pub heard: outcome::Heard,
    /// How long a command looks whether visitors get what it did ([`shows::settle`]).
    pub patience: shows::Patience,
    /// Whether what goes wrong is said in colour: only the command line says so, when its errors go to a terminal.
    pub colour: bool,
}

impl Env {
    /// `text` in red, where there is colour: a warning that nobody may miss.
    pub(crate) fn red(&self, text: &str) -> String {
        if self.colour { format!("\u{1b}[31m{text}\u{1b}[0m") } else { text.to_string() }
    }
}

/// What `--token -` reads: at most the given number of bytes of the standard input of this program, or, in a program that calls [`run`]
/// itself (AzWorkspace), the token it holds in memory. So the token never stands in the arguments or in the environment of a program.
#[derive(Clone)]
pub struct Input(Arc<dyn Fn(usize) -> std::io::Result<Vec<u8>> + Send + Sync>);

impl Input {
    pub fn new(read: impl Fn(usize) -> std::io::Result<Vec<u8>> + Send + Sync + 'static) -> Input {
        Input(Arc::new(read))
    }

    /// At most `cap` bytes.
    ///
    /// # Errors
    ///
    /// The error of the reader.
    pub fn read(&self, cap: usize) -> std::io::Result<Vec<u8>> {
        (self.0)(cap)
    }
}

impl std::fmt::Debug for Input {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Input")
    }
}

/// The flag of every command that reaches a server over ssh: a server that offers no post-quantum key exchange may be
/// reached with a classical one. The same word as AzWorkspace's (`azworkspace_core::policy::ALLOW_CLASSICAL_FLAG`).
pub const ALLOW_CLASSICAL_KEX: &str = "--allow-classical-kex";

/// The variables of the environment, as name and value. Kept in memory only; a printout of them shows the names.
#[derive(Clone, Default)]
pub struct Vars(Vec<(String, String)>);

impl Vars {
    #[must_use]
    pub fn new(pairs: Vec<(String, String)>) -> Vars {
        Vars(pairs)
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<String> {
        self.0.iter().find(|(have, _)| have == name).map(|(_, value)| value.clone())
    }
}

impl std::fmt::Debug for Vars {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.0.iter().map(|(name, _)| name)).finish()
    }
}

/// The mode of `--mode WORD`.
fn mode_of(word: &str) -> Result<Mode, Failure> {
    Mode::parse(word).ok_or_else(|| Failure::usage(format!("--mode {word:?}: give system (a service of the system, with root or sudo) or user (a service of the user that signs in)")))
}

/// What a build of azproxy can leave out (the features in `Cargo.toml`), when a command needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Without {
    /// `install`: the program of a server reaches no other one over ssh.
    Ssh,
    /// `server`: the program of a desktop serves no site itself.
    Server,
}

impl From<Without> for Failure {
    fn from(without: Without) -> Failure {
        let (code, words) = match without {
            Without::Ssh => ("no-ssh", "this build of azproxy runs on a server and has no ssh part. Use the full program on your own computer (the default build)"),
            Without::Server if cfg!(windows) => ("not-on-windows", "azproxy on Windows serves no website itself. Install it on a server that runs Linux: azproxy install USER@SERVER"),
            Without::Server => ("no-server", "this build of azproxy has no server part. Use the full program (the default build), or run the command on the server"),
        };
        Failure::new(exit::REFUSED, code, words)
    }
}

#[cfg(not(feature = "install"))]
pub(crate) fn no_ssh() -> Failure {
    Without::Ssh.into()
}

pub(crate) fn home_of(env: &Env) -> Result<Home, Failure> {
    env.home.clone().map(|dir| Home::new(dir).with_keychain(env.keychain.clone())).ok_or_else(|| Failure::config("no-home", "there is no folder for the records of azproxy: set AZPROXY_HOME, or HOME"))
}

fn root_of(parsed: &Parsed, config: &Config) -> Result<PathBuf, Failure> {
    match parsed.value("root") {
        Some(root) => std::path::absolute(root).map_err(|error| Failure::io(root, &error)),
        // A folder that nobody named is the one of the proxy that runs on this computer. A build without the server part has none.
        None if cfg!(not(feature = "server")) && parsed.value("config").is_none() => Err(Without::Server.into()),
        None => Ok(config.root.clone()),
    }
}

/// The settings of a run, and the folder of the network that this server is in. The server stays in that network until the command drops the store.
pub(crate) fn resolve(parsed: &Parsed) -> Result<(Config, Store), Failure> {
    let config = settings_of(parsed)?;
    let store = Store::open(&config.root)?;
    Ok((config, store))
}

/// The settings of a run: the file, then the flags over it.
pub(crate) fn settings_of(parsed: &Parsed) -> Result<Config, Failure> {
    let explicit = parsed.value("config");
    let path = explicit.map_or_else(|| PathBuf::from(CONFIG_PATH), PathBuf::from);
    let mut config = if path.is_file() {
        Config::parse(&Store::read_text(&path)?)?
    } else if explicit.is_some() {
        return Err(Failure::new(exit::REFUSED, "file-missing", format!("{} is not there", path.display())));
    } else {
        Config::default()
    };
    config.root = root_of(parsed, &config)?;
    if let Some(bind) = parsed.value("bind") {
        if !valid_bind(bind) {
            return Err(Failure::usage(format!("--bind {bind:?} is not an IP address")));
        }
        config.bind = bind.to_string();
    }
    if let Some(port) = parsed.value("port") {
        config.port = port.parse::<u16>().ok().filter(|port| *port != 0).ok_or_else(|| Failure::usage("--port is from 1 to 65535"))?;
    }
    Ok(config)
}

pub(crate) fn limits_of(parsed: &Parsed, config: &Config) -> Result<Limits, Failure> {
    let mut limits = Limits { poll_seconds: config.poll_seconds, ..Limits::default() };
    // The settings of the owner's last record come over the settings file and under the flags of the person at the server.
    control::load_limits(&Store::open(&config.root)?, &mut limits)?;
    limits.set_all(&parsed.values("limit"))?;
    Ok(limits)
}

pub(crate) fn say(out: &mut dyn Write, text: &str) -> Result<(), Failure> {
    out.write_all(text.as_bytes()).map_err(|error| Failure::io("the output", &error))
}

fn probe_command(parsed: &Parsed, out: &mut dyn Write) -> Result<i32, Failure> {
    let port: u16 = parsed.value("port").and_then(|port| port.parse().ok()).filter(|port| *port != 0).ok_or_else(|| Failure::usage("probe: --port is needed, from 1 to 65535"))?;
    let wait = seconds_of(parsed, "probe", 5, commands::PROBE_WAIT_MAX)?;
    if parsed.has("tls") {
        let site = parsed.value("site").ok_or_else(|| Failure::usage("probe: --tls needs --site HOST"))?;
        commands::probe_tls(parsed.value("host").unwrap_or("127.0.0.1"), port, site, wait, out)?;
        return Ok(exit::OK);
    }
    commands::probe_site(parsed.value("host").unwrap_or("127.0.0.1"), port, parsed.value("path").unwrap_or("/"), parsed.value("site"), wait, out)?;
    Ok(exit::OK)
}

/// The next number of a site: one more than the highest that this computer built or that a server holds, 1 for a new site.
fn counted_version(home: &Home, host: &str, learned: &[u64]) -> Result<u64, Failure> {
    let built = builds::read(home, host)?.iter().map(|build| build.version).max();
    Ok(learned.iter().copied().chain(built).max().map_or(1, |top| top.saturating_add(1)))
}

/// The site a command that works on a network needs.
fn site_of<'a>(command: &str, parsed: &'a Parsed) -> Result<&'a str, Failure> {
    let site = parsed.value("site").ok_or_else(|| Failure::usage(format!("{command}: with --network, name the site: --site HOST (a network keeps one id for each site)")))?;
    if !crate::store::valid_site_name(site) {
        return Err(Failure::usage(format!("{site:?} is not a host name: use lower case letters, digits, - and . (for example pages.example.org)")));
    }
    Ok(site)
}

/// What a command that reaches the servers of a network needs: the part of this program that speaks ssh.
#[cfg(feature = "install")]
fn need_ssh() -> Result<(), Failure> {
    Ok(())
}

#[cfg(not(feature = "install"))]
fn need_ssh() -> Result<(), Failure> {
    Err(no_ssh())
}

/// Whom the account of the network `network` at a certificate authority is for: the network with this id, and no other one of that name.
#[cfg(feature = "install")]
fn network_holder(home: &Home, network: &str) -> Result<acme::Holder, Failure> {
    crate::serverlist::origin_of(home, network).map(|origin| acme::Holder::network(network, &origin))
}

#[cfg(not(feature = "install"))]
fn network_holder(_home: &Home, _network: &str) -> Result<acme::Holder, Failure> {
    Err(no_ssh())
}

/// The network that `command` is for, when neither `--network`, `--proxy` nor `--root` said it: the one that the site `host` was deployed to, else
/// `default`. It never guesses: with the networks `apps` and `shop` and no `default` it names them and stops, also when there is only one.
///
/// # Errors
///
/// A usage failure (64) with the names to choose from, or with the command that makes the first server or network.
fn network_for(command: &str, home: &Home, host: Option<&str>) -> Result<String, Failure> {
    if home.names().is_empty() {
        return Err(Failure::usage(format!("{command}: there is no server yet. Next: azproxy install USER@HOST")));
    }
    if let Some(binding) = host.map(|host| folders::read(home, host)).transpose()?.flatten() {
        return Ok(binding.network);
    }
    let known = home.network_names();
    if known.iter().any(|name| name == networks::DEFAULT) {
        return Ok(networks::DEFAULT.to_string());
    }
    Err(Failure::usage(if known.is_empty() {
        let servers = home.names();
        format!("{command}: no server is in a network yet ({}). Next: azproxy network move {} {}", servers.join(", "), servers[0], networks::DEFAULT)
    } else {
        format!("{command}: say which network: --network NAME (the networks: {})", known.join(", "))
    }))
}

/// The words of a command with the network that it is for ([`network_for`]), when it did not say one.
fn placed(command: &str, parsed: &Parsed, home: &Home, host: Option<&str>) -> Result<Parsed, Failure> {
    if parsed.has("network") || parsed.has("proxy") || parsed.has("root") {
        return Ok(parsed.clone());
    }
    Ok(parsed.with("network", &network_for(command, home, host)?))
}

/// Where a deploy of `host` goes: what `--network`, `--proxy` or `--root` said, else the network that is remembered for the site,
/// else `default`. The flags are in the returned words, so that the listing and the records that follow reach the
/// same servers. Also what is remembered for the site, when it is the same network.
fn deploy_scope(home: &Home, parsed: &Parsed, host: &str) -> Result<(Parsed, Option<folders::Binding>), Failure> {
    if [parsed.has("network"), parsed.has("proxy"), parsed.has("root")].iter().filter(|given| **given).count() > 1 {
        return Err(Failure::usage("deploy: give --proxy, --network or --root, only one of them"));
    }
    if parsed.has("proxy") || parsed.has("root") {
        return Ok((parsed.clone(), None));
    }
    let binding = folders::read(home, host)?;
    let scoped = placed("deploy", parsed, home, Some(host))?;
    let binding = binding.filter(|one| scoped.value("network") == Some(one.network.as_str()));
    Ok((scoped, binding))
}

/// Switches the site to the mode staged on each of `aims`, so that the next version is kept back until a share says who sees it. The version that
/// is live stays live. A server that did not take the record has the site all the same, so its row is done in part.
fn stage_site(env: &Env, home: &Home, keys: &crate::keychain::HeldControl, aims: &[Aim], site: &str, err: &mut dyn Write) -> Answers<()> {
    let labels: Vec<&str> = aims.iter().map(|aim| aim.label.as_str()).collect();
    let mut left = aims.iter();
    Answers::ask(&labels, |_| {
        let Some(aim) = left.next() else { return Answer::NotAsked(Reason::new(Cause::NotForIt, "the record is not for this server")) };
        let body = Body::Page { host: site.to_string(), state: PageState::Staged };
        // What it says step by step is said when it does not work.
        let mut sink: Vec<u8> = Vec::new();
        let answer = outcome::of(send_records_to(keys, None, env, aim, home, vec![body], false, &mut sink, err));
        let words = |trouble: Option<String>| Reason::new(Cause::NotHeldBack, format!("the site does not hold new versions back there, because the mode staged was not set ({})", trouble.unwrap_or_default()));
        match (answer.end(), answer.trouble()) {
            (End::Done, _) => Answer::Done(()),
            (End::NotDone, trouble) => Answer::Partly { did: (), left: vec![Left::Undone(words(trouble))] },
            (End::NotKnown, trouble) => Answer::Partly { did: (), left: vec![Left::Open(words(trouble))] },
        }
    })
}

/// What a deploy looks at first: the folder (its `azproxy.json`) or the file (opened, nothing sent yet).
enum Subject {
    Folder(PathBuf, Box<SiteMeta>),
    File(Box<SdtFile>),
}

impl Subject {
    fn meta(&self) -> &SiteMeta {
        match self {
            Self::Folder(_, meta) => meta,
            Self::File(file) => &file.meta,
        }
    }
}

/// The version of this program, for `min_azproxy`.
const PROGRAM_VERSION: &str = env!("CARGO_PKG_VERSION");

fn look_at(path: &str, limits: &Limits) -> Result<Subject, Failure> {
    let target = Path::new(path);
    if target.is_dir() {
        return Ok(Subject::Folder(target.to_path_buf(), Box::new(packager::site_of(target, &limits.sdt)?.meta)));
    }
    if !target.exists() {
        return Err(Failure::new(exit::REFUSED, "file-missing", format!("{path} is not there: give a folder with an azproxy.json, or a .sdt file (azproxy package FOLDER FILE.sdt makes one)")));
    }
    if crate::adopt::first_form(target) {
        return Err(Failure::new(exit::REFUSED, "sdt-old-form", format!("{path} is a file of the first form. Make the zip form of it: azproxy package {path} NEW.sdt --site HOST")));
    }
    let source = FileSource::open(target).map_err(|error| packager::failure_of(path, &error))?;
    let options = SdtOpen { limits: limits.sdt.clone(), program_version: PROGRAM_VERSION.to_string(), publisher: None };
    let file = sdtfile::open(&source, &options).map_err(|error| packager::failure_of(path, &error))?;
    // The file is read back on this computer before anything is sent: a file that does not match its own list is not put on a server.
    file.verify_all(&source, |_, _| Ok(())).map_err(|error| packager::failure_of(path, &error))?;
    Ok(Subject::File(Box::new(file)))
}

/// What the servers of one scope said about the sites, asked once for each scope.
#[derive(Default)]
struct Asked {
    scopes: Vec<(String, Option<sitelist::Listing>)>,
}

impl Asked {
    fn listing(&mut self, scoped: &Parsed, env: &Env) -> Option<&sitelist::Listing> {
        let words = scope_words(scoped);
        if !self.scopes.iter().any(|(known, _)| *known == words) {
            self.scopes.push((words.clone(), site_listing(scoped, env, None).ok().map(|(listing, _, _)| listing)));
        }
        self.scopes.iter().find(|(known, _)| *known == words).and_then(|(_, listing)| listing.as_ref())
    }
}

/// One site of a deploy: where it goes and what the servers say about it now.
struct Target {
    host: String,
    scoped: Parsed,
    binding: Option<folders::Binding>,
    /// What the servers said about the site before the file was sent; `None` when they could not be asked or do not have it.
    held: Option<sitelist::SiteInfo>,
    /// What every server that answered held for the certificate of the site; `None` when they could not be asked.
    certificates: Option<sitelist::CertificateRound>,
    /// The mode of the site: `New` when no server has it yet.
    standing: folders::Staging,
    /// A server that answered has no such site, and another one has it.
    newcomer: bool,
    /// The word of the owner about the files from the network before, which the servers get first, and what he is told about it.
    word: Option<(uploads::Word, String)>,
}

fn standing_of(binding: Option<&folders::Binding>, held: Option<&sitelist::SiteInfo>) -> folders::Staging {
    match (held, binding) {
        (Some(row), _) if row.mode == "staged" => folders::Staging::Staged,
        (Some(_), Some(one)) if one.staging == folders::Staging::New => folders::Staging::New,
        (Some(_), _) => folders::Staging::Auto,
        (None, Some(one)) => one.staging,
        (None, None) => folders::Staging::New,
    }
}

/// The share of a deploy of this site that is refused before anything is built or sent.
fn check_share(target: &Target, percent: u8) -> Result<(), Failure> {
    let scope = scope_words(&target.scoped);
    let host = &target.host;
    if target.standing == folders::Staging::Auto && percent < 100 {
        return Err(Failure::new(exit::REFUSED, "site-mode-auto", format!("{host} is in the mode auto, where a file goes live at once and a share below 100 has no meaning: azproxy site mode {host} staged{scope}")));
    }
    if target.standing == folders::Staging::Staged && percent < 100 && target.held.as_ref().is_some_and(|row| row.live.is_none()) {
        return Err(Failure::new(exit::REFUSED, "nothing-live", format!("{host} has no live version yet, so there is none for the rest of the visitors: the first version goes to everybody with --percent 100")));
    }
    Ok(())
}

/// The hosts of the file that this deploy is for: all of them, or the one that `--site` names.
fn hosts_of(parsed: &Parsed, hosts: &[String], path: &str) -> Result<Vec<String>, Failure> {
    let Some(site) = parsed.value("site") else { return Ok(hosts.to_vec()) };
    if hosts.iter().any(|host| host == site) {
        return Ok(vec![site.to_string()]);
    }
    Err(Failure::usage(format!("deploy: {site} is not one of the hosts of {path} ({}): the hosts are written in azproxy.json, site.hosts", hosts.join(", "))))
}

/// The flags of the certificate on a deploy: they go with `--acme`, which needs `--accept-terms` and a network or a server.
fn check_acme_flags(parsed: &Parsed) -> Result<(), Failure> {
    if !parsed.has("acme") {
        for flag in ["accept-terms", "email", "staging", "new-account"] {
            if parsed.has(flag) {
                return Err(Failure::usage(format!("deploy: --{flag} goes with --acme")));
            }
        }
        return Ok(());
    }
    if parsed.has("root") {
        return Err(Failure::usage("deploy: --acme orders the certificate for servers that this computer installed: --network NAME or --proxy NAME (for a proxy that runs here: azproxy cert HOST --acme --root DIR)"));
    }
    if !parsed.has("accept-terms") {
        return Err(Failure::usage("deploy --acme: the authority asks you to agree to its terms of service: add --accept-terms (azproxy cert HOST --acme shows the address of the terms first). No file was put on a server"));
    }
    Ok(())
}

/// What the sites of one file share.
struct Job<'a> {
    parsed: &'a Parsed,
    env: &'a Env,
    home: &'a Home,
    limits: &'a Limits,
    file: &'a Path,
    version: u64,
    build: [u8; 32],
    percent: Option<u8>,
    first_staged: bool,
    /// The app would keep its database in a file on the server ([`crate::app_database`]).
    on_a_file: bool,
    folder: Option<PathBuf>,
    /// The one-off setup that goes with this deploy.
    setup: SetupOf,
}

/// What a deploy knows of the setup of the site.
enum SetupOf {
    /// The app has no setup step.
    NoStep,
    /// The order goes with the deploy.
    Now(firstrun_order::Prepared),
    /// `--setup-later`: the owner orders it afterwards, and the deploy ends well with the site closed.
    Later,
    /// The app has a setup step, and nobody said anything about it: the site may be there already.
    NotOrdered,
}

/// `--acme` for the forms of `deploy` that put no file on the servers: the sentence says how to order the certificate instead.
fn refuse_acme_without_file(parsed: &Parsed, form: &str) -> Result<(), Failure> {
    if parsed.has("acme") {
        return Err(Failure::usage(format!("deploy: --acme goes with a folder or a .sdt file: the certificate is ordered once that file is on the servers. For {form}, order the certificate by itself: azproxy cert HOST --acme --accept-terms --network NAME (or --proxy NAME)")));
    }
    Ok(())
}

fn deploy_command(parsed: &Parsed, env: &Env, ask: &mut dyn FnMut(&str) -> bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    check_acme_flags(parsed)?;
    let percent_flag = parsed.value("percent").map(percent_of).transpose()?;
    if let Some(secret) = crate::deploykey::command::secret_of(parsed, env)? {
        return crate::deploykey::send::run(&secret, parsed, env, out, err);
    }
    if let Some(flag) = ["preview", "ask", "minutes", "commit", "at", "json"].iter().find(|flag| parsed.has(flag)) {
        return Err(Failure::usage(format!("deploy: --{flag} goes with a deploy key (--key-env NAME)")));
    }
    if !parsed.positionals.first().is_some_and(|path| !path.contains("://")) {
        if let (None, Some(flag)) = (parsed.positionals.first(), uploads::FLAGS.into_iter().find(|flag| parsed.has(flag))) {
            return Err(Failure::usage(format!("deploy: --{flag} goes with a folder, a .sdt file or a link. For a site that is on the servers: azproxy site uploads HOST --from-before (or --empty)")));
        }
        // The share of a version that is on the servers can say as well that the setup comes afterwards.
        let of_a_link = parsed.positionals.first().map(|_| "setup-later");
        if let Some(flag) = ["framework", "output"].iter().find(|flag| parsed.has(flag)) {
            return Err(Failure::usage(format!("deploy: --{flag} goes with the folder of a project")));
        }
        if let Some(flag) = firstrun_order::FLAGS.iter().copied().chain(of_a_link).find(|flag| parsed.has(flag)) {
            return Err(Failure::usage(format!("deploy: --{flag} goes with a folder or a .sdt file. For a site that is on the servers: azproxy site setup HOST setup.json")));
        }
    }
    match parsed.positionals.first() {
        None => {
            refuse_acme_without_file(parsed, "a share (--percent)")?;
            roll_out(parsed, env, percent_flag.unwrap_or(100), out, err)
        }
        Some(link) if link.contains("://") => {
            refuse_acme_without_file(parsed, "a link")?;
            follow_link("deploy", parsed, env, ask, out, err)
        }
        Some(path) => deploy_build(parsed, env, path, percent_flag, ask, out, err),
    }
}

/// `deploy FOLDER` and `deploy FILE.sdt`: package when it is a folder, put the file on the servers, and sign the share.
#[allow(clippy::too_many_arguments)]
fn deploy_build(parsed: &Parsed, env: &Env, path: &str, percent_flag: Option<u8>, ask: &mut dyn FnMut(&str) -> bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let home = home_of(env)?;
    #[cfg(feature = "install")]
    let dns_req = deploy_dns_request(parsed, env)?;
    let mut limits = Limits::default();
    limits.set_all(&parsed.values("limit"))?;
    if !parsed.has("root") {
        need_ssh()?;
    }
    let wanted = Wanted::of(parsed, "deploy", parsed.value("site"))?;
    if Path::new(path).is_dir() {
        // An azproxy.json is written for a site that has somewhere to go.
        if let Some(host) = wanted.host {
            deploy_scope(&home, parsed, host)?;
        }
        project::ready(Path::new(path), &wanted, &limits.sdt, &mut azul_crypto::rng::OsRng, err)?;
    } else if let Some(flag) = wanted.flag() {
        return Err(Failure::usage(format!("deploy: --{flag} goes with the folder of a project")));
    }
    let subject = look_at(path, &limits)?;
    let meta = subject.meta();
    if matches!(subject, Subject::File(_)) && parsed.has("version") {
        return Err(Failure::usage("deploy: the version of a file is written in it. --version names the number of a build made from a folder, or the version that --percent gives a share to"));
    }
    if matches!(subject, Subject::File(_)) && (parsed.has("allow") || parsed.has("allow-found")) {
        return Err(Failure::usage("deploy: --allow goes with a folder: the file is made already"));
    }
    if matches!(subject, Subject::File(_)) && parsed.has("optimize") {
        return Err(Failure::usage("deploy: --optimize goes with a folder: the file is made already"));
    }
    let hosts = hosts_of(parsed, &meta.site.hosts, path)?;
    let step = meta.run.as_ref().and_then(|run| run.setup.as_ref());
    let later = parsed.has("setup-later");
    let setup = match (parsed.value("setup"), step) {
        (Some(_), _) if later => return Err(Failure::usage("deploy: --setup orders the setup now, and --setup-later says that it comes afterwards: give one of the two")),
        (None, None) if later => return Err(Failure::usage(format!("deploy: {path} has no setup step (run.setup in azproxy.json), so --setup-later has nothing to say"))),
        (Some(_), None) => return Err(Failure::usage(format!("deploy: {path} has no setup step (run.setup in azproxy.json), so --setup has nothing to do"))),
        (Some(_), Some(_)) if hosts.len() > 1 => return Err(Failure::usage("deploy: --setup is for one site: say which with --site HOST")),
        (Some(file), Some(step)) => SetupOf::Now(firstrun_order::setup(parsed, env, file, Some(step), err)?),
        (None, step) => match firstrun_order::FLAGS.iter().find(|flag| parsed.has(flag)) {
            Some(flag) => return Err(Failure::usage(format!("deploy: --{flag} goes with --setup FILE"))),
            None if later => SetupOf::Later,
            None if step.is_some() => SetupOf::NotOrdered,
            None => SetupOf::NoStep,
        },
    };
    let percent = percent_flag.or(meta.deploy.percent);
    let first_staged = meta.deploy.first == FirstSetting::Staged;
    // The servers are asked what they hold before anything is built, so that a share they cannot take is refused first and a
    // version that a server holds from another computer is counted.
    let mut asked = Asked::default();
    let mut targets: Vec<Target> = Vec::with_capacity(hosts.len());
    let said = uploads::Said::of("deploy", parsed)?;
    let mut learned: Vec<u64> = Vec::new();
    for host in &hosts {
        let (scoped, binding) = deploy_scope(&home, parsed, host)?;
        let held = asked.listing(&scoped, env).and_then(|listing| listing.held(host).map(|(row, _)| row.clone()));
        if let Some(listing) = asked.listing(&scoped, env) {
            if Some(host) == meta.site.hosts.first() {
                learned = listing.versions_of(host).map(|versions| versions.iter().map(|one| one.version).collect()).unwrap_or_default();
                // The previews of deploy keys have numbers as well, and a number is one version.
                learned.push(listing.highest_of(host));
            }
        }
        let certificates = asked.listing(&scoped, env).map(|listing| listing.certificate_round(host));
        let standing = standing_of(binding.as_ref(), held.as_ref());
        let newcomer = asked.listing(&scoped, env).is_some_and(|listing| listing.lacks(host));
        let target = Target { host: host.clone(), scoped, binding, held, certificates, standing, newcomer, word: None };
        check_share(&target, percent.unwrap_or(100))?;
        targets.push(target);
    }
    // Before anything is built: without an answer nothing is.
    for target in &mut targets {
        if let Some(listing) = asked.listing(&target.scoped, env) {
            let again = format!("azproxy deploy {path} --site {}{}", target.host, scope_words(&target.scoped));
            let question = uploads::Question { listing, host: &target.host, said: &said, noted: &[], app: uploads::App::of(&meta), again: &again };
            target.word = word_before(&home, target.scoped.value("network"), question, ask, err)?;
            say(out, &uploads::without_mail(listing, &target.host))?;
        }
    }
    let (file, folder, version, build) = match &subject {
        Subject::Folder(folder, _) => {
            let first = meta.site.hosts.first().ok_or_else(|| Failure::new(exit::REFUSED, "sdt-toml-hosts", "azproxy.json site.hosts names no host: write the host of the site, for example \"hosts\": [\"pages.example.org\"]"))?;
            let kept = home.build_file(first);
            if let Some(parent) = kept.parent() {
                azdrive_cli::tools::perm::make_private_dir(parent)?;
            }
            let version = match parsed.value("version") {
                Some(text) => text.parse::<u64>().map_err(|_| Failure::usage("--version is a whole number"))?,
                None => counted_version(&home, first, &learned)?,
            };
            let allow: Vec<String> = parsed.values("allow").iter().map(|word| (*word).to_string()).collect();
            let secret_ok: Vec<String> = parsed.values("secret-ok").iter().map(|place| (*place).to_string()).collect();
            let valid_days = packager::file_valid_days(parsed)?;
            if parsed.has("allow-found") {
                packager::allow_found(folder, &allow, &limits.sdt, err)?;
            }
            if let Some(words) = parsed.value("optimize") {
                packager::optimize(folder, words, &limits.sdt, err)?;
            }
            let request = packager::FolderRequest { folder, out: &kept, version: Some(version), allow: &allow, now: env.now, valid_days, php: packager::PhpRequest { runtime: packager::Runtime::of(parsed.value("php-runtime"), &home, env), public: &secret_ok, agreed: parsed.value("public-code") } };
            let built = packager::package_folder(&home, &request, &limits.sdt, &mut azul_crypto::rng::OsRng)?;
            for note in &built.notes {
                let _ = writeln!(err, "azproxy: {note}");
            }
            for warning in &built.made.warnings {
                let _ = writeln!(err, "azproxy: warning: {warning}");
            }
            say(out, &packager::made_text(path, &kept.display().to_string(), &built.made, false))?;
            (kept, Some(folders::normal(folder)), built.made.version, built.made.build_id)
        }
        Subject::File(opened) => {
            let generated = opened.meta.generated.as_ref().ok_or_else(|| Failure::new(exit::REFUSED, "sdt-not-built", format!("{path} has no [build] table: it is not made by azproxy package")))?;
            (PathBuf::from(path), None, generated.version, opened.build_id)
        }
    };
    let on_a_file = crate::app_database::is_in_a_file(meta);
    let job = Job { parsed, env, home: &home, limits: &limits, file: &file, version, build, percent, first_staged, on_a_file, folder, setup };
    // The sites of one file: what is not known of one of them wins, then what is not done.
    let mut whole = exit::OK;
    for target in &targets {
        let status = deploy_site(&job, target, out, err)?;
        whole = match (whole, status) {
            (exit::OK, status) => status,
            (_, exit::TRY_LATER) => exit::TRY_LATER,
            (whole, _) => whole,
        };
    }
    #[cfg(feature = "install")]
    if let Some((dns_ask, token, replace)) = dns_req {
        let network = parsed
            .value("network")
            .map(str::to_string)
            .or_else(|| targets.first().and_then(|t| t.scoped.value("network").map(str::to_string)))
            .unwrap_or_else(|| "default".to_string());
        sync_network_dns(&home, env, &network, &dns_ask, token, replace, out)?;
    }
    Ok(whole)
}

/// Puts the file on every server of the scope of `target`, with a row for each.
///
/// # Errors
///
/// What is wrong before a server is asked, and every failure of a folder of this computer (`--root`).
fn push_all(job: &Job<'_>, target: &Target, put: push::Put, out: &mut dyn Write, err: &mut dyn Write) -> Result<Answers<()>, Failure> {
    let host = target.host.as_str();
    let scoped = &target.scoped;
    let file = job.file.display().to_string();
    let limit_args = job.parsed.values("limit");
    if let Some(root) = scoped.value("root") {
        let proxy = Store::open(Path::new(root))?;
        let store = pick_site(&proxy, Some(host), true, job.limits)?;
        push::accept_report(&store, job.limits, job.env.now, job.file, put, out)?;
        return Ok(Answers::ask(&[proxy.base_root().display().to_string()], |_| Answer::Done(())));
    }
    let push = |name: &str, out: &mut dyn Write, err: &mut dyn Write| outcome::of(push_proxy(name, Some(host), &file, job.limits, &limit_args, put, job.env, out, err));
    if let Some(name) = scoped.value("proxy") {
        job.home.record(name)?;
        let answers = Answers::ask(&[name], |name| push(name, out, err));
        outcome::say_troubles(&answers, err);
        return Ok(answers);
    }
    let network = scoped.value("network").unwrap_or_default();
    let net = networks::members_of(job.home, network)?;
    let answers = networks::for_each_at_once(&net.members, out, err, &push);
    say_rows(&answers, network, "proxies took the file", out, err)?;
    Ok(answers)
}

/// The trouble of each server on `err`, and the line of the network that counts those that did it.
fn say_rows<T>(answers: &Answers<T>, network: &str, done: &str, out: &mut dyn Write, err: &mut dyn Write) -> Result<(), Failure> {
    outcome::say_troubles(answers, err);
    say(out, &format!("network {network}: {}\n", outcome::summary(answers, done)))
}

/// Whether the visitors of a site get what its servers have for them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Door {
    Open,
    /// A server that was asked has the site paused: visitors get a short page and a 503 until the owner lets it go on.
    Paused,
}

impl Door {
    /// The beginning of a sentence about what visitors of `host` get.
    fn lead(self, host: &str) -> String {
        match self {
            Door::Open => format!("{host}: "),
            Door::Paused => format!("{host}: the site is paused; when it goes on (azproxy site go-on {host} --network NAME): "),
        }
    }
}

/// Looks until each server that did it gives its visitors what `want` says ([`shows::settle`]).
fn look(parsed: &Parsed, env: &Env, home: &Home, answers: Answers<()>, want: &shows::Want<'_>) -> (Answers<()>, Door) {
    let mut door = Door::Open;
    let seen = shows::settle(answers, want, &env.patience, &mut |names| {
        let listing = match parsed.value("root") {
            Some(root) => sitelist::list_root(&Store::open(Path::new(root))?, env.now, Some(want.host)),
            None => listing_of(env, home, names, want.host),
        }?;
        let sites = listing.proxies.iter().filter_map(|proxy| proxy.sites.as_ref().ok()).flatten();
        // A later look asks only the servers that are not ready: one that was seen paused stays paused.
        if sites.filter(|info| info.host == want.host).any(|info| info.paused.is_some()) {
            door = Door::Paused;
        }
        Ok(listing)
    });
    (seen, door)
}

#[cfg(feature = "install")]
fn listing_of(env: &Env, home: &Home, names: &[String], host: &str) -> Result<sitelist::Listing, Failure> {
    Ok(sitelist::listing_of(&CliSsh::of(env), home, names, Some(host)))
}

#[cfg(not(feature = "install"))]
fn listing_of(_env: &Env, _home: &Home, _names: &[String], _host: &str) -> Result<sitelist::Listing, Failure> {
    Err(no_ssh())
}

/// A folder of this computer that the command is for (`--root`) and in which no server runs, so that nobody gets anything from it.
fn idle_folder<'a>(parsed: &'a Parsed, host: &str) -> Result<Option<&'a str>, Failure> {
    let Some(root) = parsed.value("root") else { return Ok(None) };
    let proxy = Store::open(Path::new(root))?;
    let site = pick_site(&proxy, Some(host), false, &Limits::default())?;
    Ok(if crate::serving::given(&site).is_none() { Some(root) } else { None })
}

/// The version that the rest of the visitors keep: the live one, or the old one of the share that is on.
fn old_root_of(job: &Job<'_>, target: &Target) -> Result<(Option<u64>, [u8; 32]), Failure> {
    let refused = |why: String| Failure::new(exit::REFUSED, "nothing-to-roll-out", format!("deploy: {why}"));
    let row = match &target.held {
        Some(row) => row.clone(),
        None => {
            let mut servers = Servers::new(&target.scoped, job.env);
            servers.held("deploy", &target.host)?
        }
    };
    let one = row.default_old().map_err(refused)?;
    Ok((Some(one.version), root_of_ref("deploy", &one)?))
}

/// The words for a version that has a number.
fn version_word(number: Option<u64>) -> String {
    number.map_or_else(|| "the other version".to_string(), |number| format!("v{number}"))
}

/// The sentence that a version is live, for a command that has seen it on every server.
fn live_for_everybody(_proof: &AllDone, door: Door, host: &str, version: &str, more: &str) -> String {
    format!("{}{version} is live for everybody{more}\n", door.lead(host))
}

/// The sentence of a share, for a command that has seen it on every server.
fn share_words(proof: &AllDone, door: Door, host: &str, percent: u8, new: &str, old: &str) -> String {
    match percent {
        100 => live_for_everybody(proof, door, host, new, ""),
        0 => format!("{}{new} is on the servers and nobody sees it yet; everybody still sees {old}\n", door.lead(host)),
        _ => format!("{}{new} to {percent} of every 100 visitors, {old} to the rest\n", door.lead(host)),
    }
}

/// What the visitors are to get when `new` has the share `percent` and `old` the rest.
fn wanted<'a>(host: &'a str, percent: u8, new: [u8; 32], old: Option<[u8; 32]>, numbers: &'a [(u64, [u8; 32])]) -> shows::Want<'a> {
    let want = shows::Want { host, numbers, ..shows::Want::default() };
    match (percent, old) {
        (0, Some(old)) => shows::Want { everybody: Some(old), kept: Some(new), ..want },
        (100, _) | (_, None) => shows::Want { everybody: Some(new), ..want },
        (_, Some(old)) => shows::Want { share: Some((percent, new, old)), ..want },
    }
}

/// Puts the file of the job on the servers of one site and gives the new version its share. It says that visitors get it only when every server
/// was seen to give it to them.
fn deploy_site(job: &Job<'_>, target: &Target, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let host = target.host.as_str();
    let scoped = &target.scoped;
    let scope = scope_words(scoped);
    let version = format!("version {}", job.version);
    let share = job.percent.unwrap_or(100);
    // [deploy] first = "staged" holds until a version of the site has been live: a site that is staged and has nothing live (its
    // first version was kept and never rolled out) keeps the next version too, so a first run that failed does not open the site.
    // A rollout record with a share counts as live: the servers apply it on their next look, so the version is live from then on.
    let nothing_live = !target.held.as_ref().is_some_and(|row| row.live.is_some() || row.rollout.as_ref().is_some_and(|rollout| rollout.percent > 0));
    let staged_first = job.first_staged && (target.standing == folders::Staging::New || (target.standing == folders::Staging::Staged && nothing_live));
    // The servers hold it back as well. It is said here, so that nobody reads that the version is live.
    let is_new = target.standing == folders::Staging::New || target.held.is_some();
    let waits = job.on_a_file && is_new && nothing_live && !target.held.as_ref().is_some_and(|row| row.services.relay.is_some());
    let kept = staged_first || waits;
    // The records that come after the file need the control key and the servers: what cannot be read here is said before anything is sent.
    let (keys, mut aims) = match target.standing {
        folders::Staging::New | folders::Staging::Staged if !kept => (Some(control_keys(job.home, err)?), aims_of("deploy", scoped, job.home)?),
        _ if matches!(job.setup, SetupOf::Now(_)) && !waits => (Some(control_keys(job.home, err)?), aims_of("deploy", scoped, job.home)?),
        folders::Staging::New | folders::Staging::Staged | folders::Staging::Auto => (None, Vec::new()),
    };
    if let Some((word, words)) = &target.word {
        give_word(job, target, word, if kept { folders::Staging::Staged } else { target.standing }, err)?;
        say(out, words)?;
    }
    let pushed = push_all(job, target, if kept { push::Put::Staged } else { push::Put::AsSet }, out, err)?;
    let took: Vec<String> = pushed.split().done.into_iter().map(|(server, ())| server.to_string()).collect();
    let away = pushed.rows().iter().any(|(_, answer)| matches!(answer, Answer::NoAnswer { .. }));
    // A server that is off does not hold a new version back from the visitors of the others: it hears of the release when it is there again
    // ([`crate::released`]), and of a site that is new, with its version ([`crate::netsite`]). A first version that nobody is to see yet
    // waits until every server has it.
    let goes_on = !took.is_empty() && !kept;
    if pushed.all_done().is_none() && !goes_on {
        job.env.heard.note(&pushed);
        next_line(out, &format!("azproxy status{scope}   (then deploy again: a server that has the file takes it as it is)"))?;
        return Ok(pushed.end().code());
    }
    let idle = idle_folder(scoped, host)?;
    let numbers = [(job.version, job.build)];
    // The setup is asked about when the version is there.
    let app = if matches!(job.setup, SetupOf::NoStep) { shows::AppIs::Open } else { shows::AppIs::OpenOrNotSetUp };
    let everybody = shows::Want { app, ..wanted(host, 100, job.build, None, &numbers) };
    let settled = |answers: Answers<()>, want: &shows::Want<'_>| if idle.is_some() { (answers, Door::Open) } else { look(scoped, job.env, job.home, answers, want) };
    aims.retain(|aim| took.contains(&aim.label));
    let stage = |err: &mut dyn Write| match &keys {
        Some(keys) => stage_site(job.env, job.home, keys, &aims, host, err),
        None => Answers::ask(&took, |_| Answer::NotAsked(Reason::new(Cause::NotHeldBack, "the mode staged was not asked for"))),
    };
    let mut standing = target.standing;
    let mut opens = Opens::AsSeen;
    let seen = match target.standing {
        _ if waits => {
            standing = folders::Staging::Staged;
            let (seen, _) = settled(pushed, &shows::Want { everybody: None, kept: Some(job.build), ..everybody });
            match seen.all_done() {
                Some(_proof) => say(out, &format!("{host}: {version} is on every server and stays a preview: its app keeps its database in a file on one server, which is for trying out, and the site has no database address\n"))?,
                None => say(out, &shows::words_of(host, &seen))?,
            }
            next_line(out, &format!("azproxy set --site {host} --secret DB_PASSWORD{scope} < FILE"))?;
            next_line(out, &crate::app_database::advice(host, &scope))?;
            next_line(out, &format!("azproxy deploy --percent 100 --site {host}{scope}"))?;
            // No order goes out: it would find no live version, and the password that was made for it would be nobody's.
            if !matches!(job.setup, SetupOf::NoStep) {
                next_line(out, &format!("azproxy site setup {host} setup.json{scope}"))?;
            }
            if staged_first || matches!(job.setup, SetupOf::Later) {
                seen
            } else {
                seen.then(|_, ()| Answer::Partly { did: (), left: vec![Left::Undone(Reason::new(Cause::NeedsDatabase, "the version stays a preview there: its app keeps its database in a file, and the site has no database address"))] })
            }
        }
        _ if staged_first => {
            standing = folders::Staging::Staged;
            let (seen, _) = settled(pushed, &shows::Want { everybody: None, kept: Some(job.build), ..everybody });
            match seen.all_done() {
                Some(_proof) => say(out, &format!("{host}: {version} is on every server and nobody sees it yet (azproxy.json says deploy.first: \"staged\")\n"))?,
                None => say(out, &shows::words_of(host, &seen))?,
            }
            if matches!(job.setup, SetupOf::Now(_)) {
                opens = leave_setup(job, target, keys.as_ref(), &aims, out, err)?;
            }
            next_line(out, &format!("azproxy deploy --percent 100 --site {host}{scope}"))?;
            seen
        }
        folders::Staging::New => {
            if share < 100 {
                say(out, &format!("{host}: the first version of a site goes to everybody: there is no older version for the rest\n"))?;
            }
            // The first version goes live at once. From then on the site is kept in the mode staged: a new version waits on the
            // servers until a share names who sees it, and the version that is live keeps answering. A site that its owner set
            // to auto is left as it is.
            let staged = stage(err);
            let held_back = staged.all_done();
            let more = match held_back {
                Some(_) => {
                    standing = folders::Staging::Staged;
                    ". From now on the site is in the mode staged: a new version is put on the servers and gets the share that --percent says"
                }
                None => "",
            };
            let (live, door) = settled(pushed, &everybody);
            opens = say_live(job, target, keys.as_ref(), &aims, idle, &live, &|proof| live_for_everybody(proof, door, host, &version, more), out, err)?;
            say(out, &shows::not_held_back(host, &staged))?;
            let seen = shows::joined(live, &staged);
            match (held_back, &opens) {
                (Some(_proof), Opens::AsSeen) => next_line(out, &format!("azproxy site list{scope}"))?,
                // What comes next is said: the site is closed until its setup has run.
                (Some(_proof), Opens::Closed(_)) => {}
                (None, _) => next_line(out, &format!("azproxy site mode {host} staged{scope}"))?,
            }
            seen
        }
        folders::Staging::Auto => {
            let (seen, door) = settled(pushed, &everybody);
            opens = say_live(job, target, keys.as_ref(), &aims, idle, &seen, &|proof| live_for_everybody(proof, door, host, &version, " (the site is in the mode auto: a new version goes live at once)"), out, err)?;
            // A server that is new for a site on a file keeps the version until a rollout names it, and only a site in the mode staged takes one.
            let waits_for_a_share = |part: &Left| matches!(part, Left::Undone(reason) if reason.why == Cause::NotYet);
            if job.on_a_file && seen.rows().iter().any(|(_, row)| matches!(row, Answer::Partly { left, .. } if left.iter().any(waits_for_a_share))) {
                next_line(out, &format!("azproxy site mode {host} staged{scope}"))?;
                next_line(out, &format!("azproxy deploy --percent 100 --site {host} --version {}{scope}", job.version))?;
            } else if matches!(opens, Opens::AsSeen) {
                next_line(out, &format!("azproxy site list{scope}"))?;
            }
            seen
        }
        folders::Staging::Staged => 'staged: {
            // A server that gets the site for the first time took the version live, in the mode auto. It holds new versions back as the others
            // do from now on, and gets the share with them.
            let pushed = if target.newcomer { shows::joined(pushed, &stage(err)) } else { pushed };
            let live = target.held.as_ref().and_then(|row| row.live.clone());
            let live_root = live.as_ref().and_then(|one| azlin_sdt::text::unhex::<32>(&one.root));
            if share == 100 && live_root == Some(job.build) && !target.newcomer {
                let (seen, door) = settled(pushed, &everybody);
                opens = say_live(job, target, keys.as_ref(), &aims, idle, &seen, &|proof| live_for_everybody(proof, door, host, &version, " already"), out, err)?;
                if matches!(opens, Opens::AsSeen) {
                    next_line(out, &format!("azproxy site list{scope}"))?;
                }
                break 'staged seen;
            }
            let (old_number, old) = if share == 100 { (None, None) } else { old_root_of(job, target).map(|(number, root)| (number, Some(root)))? };
            if old == Some(job.build) {
                return Err(Failure::usage(format!("deploy: {version} is the version that the rest of the visitors keep: give another --percent, or deploy a changed folder")));
            }
            let sent = send_rollout(scoped, job.env, &aims, job.home, host, job.build, old, live_root, share, out, err)?;
            let ordered = shows::joined(pushed, &sent.answers);
            let numbers: Vec<(u64, [u8; 32])> = numbers.into_iter().chain(old_number.zip(old)).collect();
            let (seen, door) = settled(ordered, &shows::Want { app, ..wanted(host, share, job.build, old, &numbers) });
            let (new_name, old_name) = (format!("v{}", job.version), version_word(old_number));
            let not_all = idle.is_none() && seen.all_done().is_none();
            if share > 0 && !not_all {
                opens = say_live(job, target, keys.as_ref(), &aims, idle, &seen, &|proof| share_words(proof, door, host, share, &new_name, &old_name), out, err)?;
            }
            match (idle, seen.all_done()) {
                (_, _) if matches!(opens, Opens::Closed(_)) => {}
                (Some(root), _) => {
                    if share == 0 {
                        say(out, &shows::only_in_a_folder(host, root))?;
                    }
                    next_line(out, &format!("azproxy site list{scope}"))?;
                }
                (None, Some(proof)) => {
                    if share == 0 {
                        say(out, &share_words(&proof, door, host, share, &new_name, &old_name))?;
                    }
                    match sitelist::ROLLOUT_STEPS.iter().copied().find(|step| *step > share) {
                        Some(step) if share > 0 => next_line(out, &format!("azproxy deploy --percent {step} --site {host}{scope}   (to undo: azproxy rollback --site {host}{scope})"))?,
                        None if share == 100 => next_line(out, &format!("azproxy site list{scope}"))?,
                        _ => next_line(out, &format!("azproxy site preview {host}{scope}   (to look at it before anybody else does)"))?,
                    }
                }
                (None, None) => {
                    not_everywhere(host, &format!("azproxy deploy --percent {share} --site {host} --version {}", job.version), scoped, &seen, sent.told, out)?;
                    if share == 100 && the_rest_is_off(&seen) && matches!(job.setup, SetupOf::Now(_)) {
                        opens = finish_setup(job, target, keys.as_ref(), &aims, out, err)?;
                    } else {
                        setup_next(job, target, out)?;
                    }
                }
            }
            seen
        }
    };
    // The app starts by itself when they are set.
    let unset = shows::unset_secrets(&seen);
    for name in &unset {
        next_line(out, &format!("azproxy set --site {host} --secret {name}{scope} < FILE"))?;
    }
    if unset.iter().any(|name| name == "DB_PASSWORD") {
        next_line(out, &crate::app_database::advice(host, &scope))?;
    }
    job.env.heard.note(&seen);
    remember(job, target, standing, err);
    if !took.is_empty() {
        let spread = tell_site(job, target, standing, &took, err);
        // Of a site in the mode staged the rollout said so above.
        if away && target.standing != folders::Staging::Staged {
            let words = match spread {
                #[cfg(feature = "install")]
                Spread::ByTheServers => "a server that was not reached takes it from the others when it is there again",
                Spread::ByTheOwnerOnly => "a server that was not reached does not have it: deploy again when it is there",
            };
            say(out, &format!("{host}: {words}\n"))?;
        }
    }
    // The certificate is for the name of the site: one that is closed until its setup has run gets it too.
    let status = match (shows::is_out(&seen), job.parsed.has("acme")) {
        (true, true) => order_certificate(job, target, out, err)?.max(seen.end().code()),
        (true, false) => {
            say_where_the_name_is(job, target, out)?;
            seen.end().code()
        }
        (false, _) => seen.end().code(),
    };
    #[cfg(feature = "install")]
    if scoped.value("root").is_none() && !took.is_empty() && job.env.ssh.is_none() {
        warn_deploy_reachability(job.home, job.env, &took, err);
    }
    Ok(opens.status(status))
}

/// Probes external TCP ports 80 and 443 on `server_host`; only invokes `local_open` if a port fails
/// externally, and returns warnings plus the sorted list of ports that are not open locally.
#[cfg(feature = "install")]
pub(crate) fn deploy_reachability_status(server_host: &str, probe: &dyn Fn(&str, u16) -> Result<(), String>, local_open: &dyn Fn(&[u16]) -> Vec<u16>) -> (Vec<String>, Vec<u16>) {
    let mut failed = Vec::new();
    for port in [80_u16, 443_u16] {
        if let Err(why) = probe(server_host, port) {
            failed.push((port, why));
        }
    }
    if failed.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let failed_ports: Vec<u16> = failed.iter().map(|(port, _)| *port).collect();
    let open = local_open(&failed_ports);
    let mut closed_local: Vec<u16> = failed_ports.into_iter().filter(|port| !open.contains(port)).collect();
    closed_local.sort_unstable();
    let warnings = failed
        .into_iter()
        .filter_map(|(port, why)| crate::install::external_reachability_message(server_host, port, open.contains(&port), Err(&why)))
        .collect();
    (warnings, closed_local)
}

/// Probes external TCP ports 80 and 443 on `server_host`; only invokes `local_open` if a port fails
/// externally, and formats crisp warnings distinguishing local bind/sudo from hoster firewall blocks.
#[cfg(all(feature = "install", test))]
pub(crate) fn deploy_reachability_warnings(server_host: &str, probe: &dyn Fn(&str, u16) -> Result<(), String>, local_open: &dyn Fn(&[u16]) -> Vec<u16>) -> Vec<String> {
    deploy_reachability_status(server_host, probe, local_open).0
}

#[cfg(feature = "install")]
pub(crate) fn deploy_sudo_fix_command(record: &crate::home::ProxyRecord) -> String {
    let mut flags = Vec::new();
    if let Some(inst) = &record.instance {
        flags.push(format!("--instance {inst}"));
        flags.push(format!("--port {}", record.port));
    }
    flags.push("--public".to_string());
    let extra = flags.join(" ");
    match record.mode {
        crate::unit::Mode::System => crate::install::sudo_install_command(&record.login, record.ssh_port, &extra),
        crate::unit::Mode::User => {
            let target = if record.ssh_port == 22 { record.login.clone() } else { format!("{}:{}", record.login, record.ssh_port) };
            format!("azproxy install {target} --mode user {extra}")
        }
    }
}

#[cfg(feature = "install")]
#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_deploy_closed_ports(
    record: &crate::home::ProxyRecord,
    server_host: &str,
    closed_local: &[u16],
    interactive: bool,
    remote: &crate::remote::Remote<'_>,
    probe: &dyn Fn(&str, u16) -> Result<(), String>,
    local_open: &dyn Fn(&[u16]) -> Vec<u16>,
    confirm: &mut dyn FnMut(&str) -> bool,
    ask_password: &mut dyn FnMut(&[u16], &str) -> Option<zeroize::Zeroizing<String>>,
    rng: &mut dyn azul_crypto::Rng,
    err: &mut dyn Write,
) {
    if closed_local.is_empty() {
        return;
    }
    let list = closed_local.iter().map(u16::to_string).collect::<Vec<_>>().join(" and ");
    let fix_cmd = deploy_sudo_fix_command(record);
    if !interactive {
        let _ = writeln!(err, "azproxy: to open port {list}, run: {fix_cmd}");
        return;
    }
    let server_label = if record.name.is_empty() || record.login.contains(&record.name) {
        record.login.clone()
    } else {
        format!("{} ({})", record.name, record.login)
    };
    if !confirm(&format!("azproxy: open port {list} on {server_label} now (requires sudo)?")) {
        let _ = writeln!(err, "azproxy: to open them later, run: {fix_cmd}");
        return;
    }
    let Some(password) = ask_password(closed_local, &server_label) else {
        let _ = writeln!(err, "azproxy: sudo password not provided; to open them later, run: {fix_cmd}");
        return;
    };
    let min_port = closed_local.iter().copied().min().unwrap_or(80);
    if let Err(failure) = crate::install::enable_low_ports_via_sudo(remote, min_port, &password, rng) {
        let _ = writeln!(err, "azproxy: {}", failure.message);
        let _ = writeln!(err, "azproxy: to open them later, run: {fix_cmd}");
        return;
    }
    let _ = writeln!(err, "azproxy: enabled privileged port {list} on {server_label} (persisted in {})", crate::install::SYSCTL_PORTS_CONF);
    let (after_warnings, still_closed) = deploy_reachability_status(server_host, probe, local_open);
    if after_warnings.is_empty() {
        let _ = writeln!(err, "azproxy: port {list} on {server_host} now reachable");
        return;
    }
    for warning in after_warnings {
        let _ = writeln!(err, "azproxy: warning: {warning}");
    }
    if !still_closed.is_empty() {
        let _ = writeln!(err, "azproxy: to finish opening port {list}, run: {fix_cmd}");
    }
}

/// Non-fatal post-deploy reachability check for remote servers: warns on `err` if TCP 80 or 443
/// is not reachable externally, checking `ss -Hltn` over SSH only for closed ports to distinguish
/// local bind/sudo failures from external host/cloud firewall blocks. When a port is not open
/// locally and stdin/stderr are terminals, offers to enable privileged ports via the hidden sudo
/// prompt and re-checks reachability; otherwise prints the clean `azproxy install` command.
#[cfg(feature = "install")]
fn warn_deploy_reachability(home: &Home, env: &Env, servers: &[String], err: &mut dyn Write) {
    use std::io::IsTerminal;
    let ssh = CliSsh::of(env);
    let tcp_probe = |host: &str, port: u16| crate::install::probe_tcp_reachability(host, port, std::time::Duration::from_secs(2));
    let interactive = std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
    for name in servers {
        let Ok(record) = home.record(name) else { continue };
        let Ok((user, server_host)) = crate::home::split_login(&record.login) else { continue };
        if server_host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback()) {
            continue;
        }
        let target = azworkspace_core::ssh::Target {
            host: server_host.to_string(),
            port: record.ssh_port,
            user: user.to_string(),
            key_path: record.key.clone(),
            known_hosts: home.known_hosts(),
        };
        let remote = crate::remote::Remote::new(&ssh, target);
        let local_open = |ports: &[u16]| {
            let port_list = ports.iter().map(u16::to_string).collect::<Vec<_>>().join(" ");
            let script = format!("LOCAL_OPEN=''\nif command -v ss >/dev/null 2>&1; then for P in {port_list}; do if [ -n \"$(ss -Hltn \"sport = :$P\" 2>/dev/null)\" ]; then LOCAL_OPEN=\"$LOCAL_OPEN $P\"; fi; done; fi\necho \"LOCAL_OPEN=$LOCAL_OPEN\"\n");
            remote.run(&script, 10).map(|out| crate::install::local_open_ports(&out)).unwrap_or_default()
        };
        let (warnings, closed_local) = deploy_reachability_status(server_host, &tcp_probe, &local_open);
        for warning in warnings {
            let _ = writeln!(err, "azproxy: warning: {warning}");
        }
        handle_deploy_closed_ports(
            &record,
            server_host,
            &closed_local,
            interactive,
            &remote,
            &tcp_probe,
            &local_open,
            &mut ask_on_terminal,
            &mut |ports, login| crate::install::prompt_sudo_password(&crate::install::sudo_password_prompt(ports, login)),
            &mut azul_crypto::rng::OsRng,
            err,
        );
    }
}

/// Whether visitors reach a version that its servers give them.
#[must_use]
enum Opens {
    /// As the rows of the servers say.
    AsSeen,
    /// The site is closed until its setup has run, with the exit status of the deploy.
    Closed(i32),
}

impl Opens {
    /// The exit status of a deploy whose rows have the status `seen`: a closed site that is as the owner wants it does not hide what is wrong with a server.
    fn status(&self, seen: i32) -> i32 {
        match self {
            Opens::AsSeen | Opens::Closed(exit::OK) => seen,
            Opens::Closed(status) => *status,
        }
    }
}

/// The next step for a site whose setup was not ordered, when its app has a setup step.
fn setup_next(job: &Job<'_>, target: &Target, out: &mut dyn Write) -> Result<(), Failure> {
    match &job.setup {
        SetupOf::NoStep | SetupOf::NotOrdered => Ok(()),
        SetupOf::Now(_) | SetupOf::Later => next_line(out, &format!("azproxy site setup {} setup.json{}", target.host, scope_words(&target.scoped))),
    }
}

/// Whether every server took the version but those that are off. Such a one holds the setup back as little as the version: it runs once for the
/// site, on a server that is there.
fn the_rest_is_off(seen: &Answers<()>) -> bool {
    seen.rows().iter().all(|(_, answer)| match answer {
        Answer::Done(()) | Answer::NoAnswer { .. } => true,
        Answer::Partly { .. } | Answer::Refused(_) | Answer::Failed(_) | Answer::NotKnown(_) | Answer::NotAsked(_) => false,
    })
}

/// Says what visitors get of a version that is for them. A site with a setup step is open when its setup has run, and the setup that goes with the
/// deploy runs here: `words` is said only after it.
#[allow(clippy::too_many_arguments)]
fn say_live(job: &Job<'_>, target: &Target, keys: Option<&crate::keychain::HeldControl>, aims: &[Aim], idle: Option<&str>, seen: &Answers<()>, words: &dyn Fn(&AllDone) -> String, out: &mut dyn Write, err: &mut dyn Write) -> Result<Opens, Failure> {
    let host = target.host.as_str();
    match (idle, seen.all_done()) {
        (Some(root), _) => {
            say(out, &shows::only_in_a_folder(host, root))?;
            if matches!(job.setup, SetupOf::Now(_)) {
                return leave_setup(job, target, keys, aims, out, err);
            }
            setup_next(job, target, out)?;
            Ok(Opens::AsSeen)
        }
        (None, Some(proof)) => {
            let opens = finish_setup(job, target, keys, aims, out, err)?;
            if matches!(opens, Opens::AsSeen) {
                say(out, &words(&proof))?;
            }
            Ok(opens)
        }
        (None, None) => {
            say(out, &shows::words_of(host, seen))?;
            if the_rest_is_off(seen) && matches!(job.setup, SetupOf::Now(_)) {
                return finish_setup(job, target, keys, aims, out, err);
            }
            setup_next(job, target, out)?;
            Ok(Opens::AsSeen)
        }
    }
}

/// The last step before a deploy says "live": the setup that goes with it has run, or the site needs none.
fn finish_setup(job: &Job<'_>, target: &Target, keys: Option<&crate::keychain::HeldControl>, aims: &[Aim], out: &mut dyn Write, err: &mut dyn Write) -> Result<Opens, Failure> {
    let (host, scoped) = (target.host.as_str(), &target.scoped);
    let status = match &job.setup {
        SetupOf::NoStep => return Ok(Opens::AsSeen),
        SetupOf::Now(setup) => match order_setup(job, target, setup, keys, aims, out, err)? {
            Reached::Nobody(end) => return Ok(Opens::Closed(end.code())),
            Reached::Somebody => await_order(scoped, job.env, host, setup, out)?,
        },
        SetupOf::Later => {
            say(out, &format!("{host}: version {} is on the servers. Nobody reaches the site before its setup has run\n", job.version))?;
            setup_next(job, target, out)?;
            return Ok(Opens::Closed(exit::OK));
        }
        // A version with a share stands beside one that is live, and that one says whether the site is set up.
        SetupOf::NotOrdered => say_stand(scoped, job.env, host, job.version, job.percent.unwrap_or(100), out)?,
    };
    Ok(if status == exit::OK { Opens::AsSeen } else { Opens::Closed(status) })
}

/// Leaves the setup with servers that do not give the version to anybody yet: it runs when they do, within a day. A password that was made here is
/// told now.
fn leave_setup(job: &Job<'_>, target: &Target, keys: Option<&crate::keychain::HeldControl>, aims: &[Aim], out: &mut dyn Write, err: &mut dyn Write) -> Result<Opens, Failure> {
    let SetupOf::Now(setup) = &job.setup else { return Ok(Opens::AsSeen) };
    match order_setup(job, target, setup, keys, aims, out, err)? {
        Reached::Nobody(end) => Ok(Opens::Closed(end.code())),
        Reached::Somebody => {
            setup.report(&target.host, &firstrun_order::End::new(Stage::Waits(For::Version), "the order is good for a day"), target.scoped.has("json"), out)?;
            Ok(Opens::AsSeen)
        }
    }
}

/// Asks the servers whether the app of `version`, which has a setup step, answers or waits for its setup, and says so when nobody reaches the site.
/// A version with a share below 100 stands beside the one that is live, which is asked for. Returns the exit status.
fn say_stand(scoped: &Parsed, env: &Env, host: &str, version: u64, share: u8, out: &mut dyn Write) -> Result<i32, Failure> {
    let mut ask = || site_listing(scoped, env, Some(host)).map(|(listing, _, _)| firstrun_order::apps_of(&listing, host)).unwrap_or_default();
    let stand = firstrun_order::stand(&mut ask, (share == 100).then_some(version), &mut firstrun_order::pause_from(std::time::Instant::now()));
    if let Some(sentence) = stand.sentence(host, version) {
        say(out, &sentence)?;
        let scope = scope_words(scoped);
        next_line(out, &match stand {
            AppStand::Unset => format!("azproxy site setup {host} setup.json{scope}"),
            AppStand::Answers | AppStand::NotSaid | AppStand::NotKnown => format!("azproxy site show {host}{scope}"),
        })?;
    }
    Ok(stand.exit())
}

/// Whether an order is on a server.
#[must_use]
enum Reached {
    /// On one at least, or it may be: it can be carried out, so it is waited for, and a password that was made here is told. The others were named.
    Somebody,
    Nobody(End),
}

/// Sends the setup of a deploy to the servers `aims`, which took the version.
fn order_setup(job: &Job<'_>, target: &Target, setup: &firstrun_order::Prepared, keys: Option<&crate::keychain::HeldControl>, aims: &[Aim], out: &mut dyn Write, err: &mut dyn Write) -> Result<Reached, Failure> {
    let read;
    let keys = match keys {
        Some(keys) => keys,
        None => {
            read = control_keys(job.home, err)?;
            &read
        }
    };
    let (reached, _rows) = send_order(&target.scoped, job.env, job.home, keys, aims, &target.host, setup, out, err)?;
    Ok(reached)
}

/// Whether a server has an order, or may have it. One that failed after it took the records writes an order down before the rest.
fn may_carry_out(answer: &Answer<()>) -> bool {
    outcome::may_have(answer) || matches!(answer, Answer::Failed(reason) if reason.why == Cause::HalfApplied)
}

/// Whether a server surely does not have what was sent to it. One that failed may have written it down before.
fn is_without_it(answer: &Answer<()>) -> bool {
    match answer {
        Answer::Refused(_) | Answer::NotAsked(_) | Answer::NoAnswer { sent: outcome::Sent::No, .. } => true,
        Answer::Done(()) | Answer::Partly { .. } | Answer::Failed(_) | Answer::NotKnown(_) | Answer::NoAnswer { sent: outcome::Sent::Maybe, .. } => false,
    }
}

/// Keeps a password that was made here, and sends the order ([`send_sealed`]). When surely no server has it, the password goes too.
///
/// # Errors
///
/// What is wrong before a server is asked, and every failure of a file or a folder of this computer.
#[allow(clippy::too_many_arguments)]
fn send_order(parsed: &Parsed, env: &Env, home: &Home, keys: &crate::keychain::HeldControl, aims: &[Aim], host: &str, order: &firstrun_order::Prepared, out: &mut dyn Write, err: &mut dyn Write) -> Result<(Reached, Answers<()>), Failure> {
    order.keep()?;
    let sent = send_sealed(parsed, env, home, keys, aims, host, order, out, err);
    match &sent {
        Ok((Reached::Somebody, _)) => {}
        Ok((Reached::Nobody(_), answers)) if answers.rows().iter().all(|(_, answer)| is_without_it(answer)) => {
            if let Err(failure) = order.unkeep() {
                let _ = writeln!(err, "azproxy: the file with a password that no site has stays: {}", failure.message);
            }
        }
        Ok((Reached::Nobody(_), _)) => order.tell_unsure(out, err)?,
        // The failure is said by the caller, and it may be one of the output.
        Err(_) => {
            let _ = order.tell_unsure(out, err); // drop: the caller says the failure, and the output may be what failed
        }
    }
    sent
}

/// Seals the order to each server of `aims`, signs it and sends it, or writes it to files (`--out`).
///
/// # Errors
///
/// What is wrong before a server is asked, and every failure of a file or a folder of this computer.
#[allow(clippy::too_many_arguments)]
fn send_sealed(parsed: &Parsed, env: &Env, home: &Home, keys: &crate::keychain::HeldControl, aims: &[Aim], host: &str, order: &firstrun_order::Prepared, out: &mut dyn Write, err: &mut dyn Write) -> Result<(Reached, Answers<()>), Failure> {
    let body = |aim: &Aim| crate::firstrun::seal(&aim.public, host, order.what, order.id, &order.wish, &mut azul_crypto::rng::OsRng).map(|sealed| vec![Body::Setup { host: host.to_string(), order: sealed }]);
    let labels: Vec<&str> = aims.iter().map(|aim| aim.label.as_str()).collect();
    if let [aim] = aims {
        if parsed.has("out") || aim.root.is_some() {
            send_records_to(keys, parsed.value("out"), env, aim, home, body(aim)?, false, out, err)?;
            return Ok((Reached::Somebody, Answers::ask(&labels, |_| Answer::Done(()))));
        }
    }
    let mut left = aims.iter();
    let answers = Answers::ask(&labels, |label| {
        let Some(aim) = left.next() else { return Answer::NotAsked(Reason::new(Cause::NotForIt, "the order is not for this server")) };
        let file = parsed.value("out").map(|file| member_file(file, label));
        outcome::of(body(aim).and_then(|bodies| send_records_to(keys, file.as_deref(), env, aim, home, bodies, false, out, err)).map(|_said| ()))
    });
    outcome::say_troubles(&answers, err);
    let reached = if answers.rows().iter().any(|(_, answer)| may_carry_out(answer)) { Reached::Somebody } else { Reached::Nobody(answers.end()) };
    Ok((reached, answers))
}

/// Waits until the servers have carried the order out, and says how it went.
fn await_order(parsed: &Parsed, env: &Env, host: &str, order: &firstrun_order::Prepared, out: &mut dyn Write) -> Result<i32, Failure> {
    let start = std::time::Instant::now();
    let mut told = Vec::new();
    let end = loop {
        let waited = start.elapsed().as_secs();
        if let Ok((listing, _, _)) = site_listing(parsed, env, Some(host)) {
            if let Some(end) = firstrun_order::end_of(&listing, host, &order.id, waited) {
                break end;
            }
            told = firstrun_order::told_of(&listing, host, &order.id);
        }
        if waited >= order.seconds {
            break firstrun_order::end_in_time(&told);
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    };
    order.report(host, &end, parsed.has("json"), out)
}

/// `site setup HOST setup.json` and `site password HOST ADMIN`: a one-off order for the app of a site that is on the servers.
fn site_order(parsed: &Parsed, env: &Env, rest: &[&str], what: azrun::words::Do, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let is_setup = what == azrun::words::Do::Setup;
    let command = if is_setup { "site setup" } else { "site password" };
    let [host, more] = rest else {
        return Err(Failure::usage(format!("{command}: say the host and {}: azproxy {command} HOST {}. Try: azproxy help site", if is_setup { "the file with the values" } else { "the name of the admin" }, if is_setup { "setup.json" } else { "ADMIN" })));
    };
    let host = host_of_site(command, host)?;
    let home = home_of(env)?;
    let aims = aims_of(command, parsed, &home)?;
    let order = if is_setup { firstrun_order::setup(parsed, env, more, None, err)? } else { firstrun_order::password(parsed, env, more, err)? };
    let keys = control_keys(&home, err)?;
    let (reached, answers) = send_order(parsed, env, &home, &keys, &aims, host, &order, out, err)?;
    env.heard.note(&answers);
    if let Reached::Nobody(end) = reached {
        return Ok(end.code());
    }
    if parsed.has("out") {
        return order.report(host, &firstrun_order::End::new(Stage::Waits(For::Delivery), ""), parsed.has("json"), out);
    }
    await_order(parsed, env, host, &order, out)
}

/// Whether the servers of a network tell each other of a site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
enum Spread {
    /// A server of the network holds the word of the owner and hands it to the others. Only a program that signs can bring this about.
    #[cfg(feature = "install")]
    ByTheServers,
    /// None holds it: a server that was off hears of the site by the next deploy.
    ByTheOwnerOnly,
}

/// What the owner says about the files that a server has of the site from the network before. `None` when no server waits for it, or when he said it already.
#[cfg(feature = "install")]
fn word_before(home: &Home, network: Option<&str>, question: uploads::Question<'_>, ask: &mut dyn FnMut(&str) -> bool, err: &mut dyn Write) -> Result<Option<(uploads::Word, String)>, Failure> {
    let (listing, host) = (question.listing, question.host);
    let signed = match network {
        Some(network) => crate::netsite::last(home, network, host)?.filter(|site| !site.gone).and_then(|site| site.start).map(|start| (network, start)),
        None => None,
    };
    let word = match signed {
        Some((network, start)) => uploads::once_more(listing, host, network, &start, question.said)?,
        None => uploads::decide(&uploads::Question { noted: &uploads::noted(home, network, host)?, ..question }, ask, err)?,
    };
    Ok(word.map(|word| (word.clone(), uploads::who_knows(listing, host, &word))))
}

/// As above, for the state folder of this computer (`--root`).
#[cfg(not(feature = "install"))]
fn word_before(_home: &Home, _network: Option<&str>, question: uploads::Question<'_>, ask: &mut dyn FnMut(&str) -> bool, err: &mut dyn Write) -> Result<Option<(uploads::Word, String)>, Failure> {
    let (listing, host) = (question.listing, question.host);
    let word = uploads::decide(&question, ask, err)?;
    Ok(word.map(|word| (word.clone(), uploads::who_knows(listing, host, &word))))
}

/// Gives that word to the servers. No version is sent before every server that waits for it has it.
fn give_word(job: &Job<'_>, target: &Target, word: &uploads::Word, standing: folders::Staging, err: &mut dyn Write) -> Result<(), Failure> {
    match target.scoped.value("root") {
        Some(root) => uploads::note_here(&Store::open(Path::new(root))?, job.env, &target.host, &word.chosen),
        None => give_word_away(job, target, word, standing, err),
    }
}

#[cfg(feature = "install")]
fn give_word_away(job: &Job<'_>, target: &Target, word: &uploads::Word, standing: folders::Staging, err: &mut dyn Write) -> Result<(), Failure> {
    let ssh = CliSsh::of(job.env);
    let Some(network) = target.scoped.value("network") else { return uploads::give_note(&ssh, job.home, &target.host, word) };
    let Subject::File(file) = look_at(&job.file.display().to_string(), job.limits)? else { return Err(Failure::usage("deploy: a file is sent, not a folder")) };
    let members = networks::members_of(job.home, network)?.members;
    let list = crate::serverlist::list_of(job.home, network)?;
    let site = site_text(job, target, network, &list, file.sig.publisher, standing, Some(uploads::start(job.home, &word.chosen)?));
    uploads::give_signed(&ssh, job.home, job.env, &site, word, &members, err)
}

#[cfg(not(feature = "install"))]
fn give_word_away(_job: &Job<'_>, _target: &Target, _word: &uploads::Word, _standing: folders::Staging, _err: &mut dyn Write) -> Result<(), Failure> {
    Err(no_ssh())
}

/// The text that says that the site of a deploy is one of the network.
#[cfg(feature = "install")]
fn site_text(job: &Job<'_>, target: &Target, network: &str, list: &crate::serverlist::ServerList, publisher: [u8; 32], standing: folders::Staging, start: Option<crate::netsite::Start>) -> crate::netsite::NetworkSite {
    crate::netsite::NetworkSite {
        network: network.to_string(),
        origin: list.origin,
        list: list.serial,
        host: target.host.clone(),
        publisher,
        mode: if standing == folders::Staging::Staged { crate::plan::Mode::Staged } else { crate::plan::Mode::Auto },
        closed: crate::netsite::stays_closed(job.home, network, &target.host),
        approval: crate::approval::remembered(job.home, &target.host),
        start,
        gone: false,
        issued: job.env.now,
    }
}

/// Tells the servers of the network that took the file that the site is one of the network, so that a server that was off, or joins later,
/// hears of it from them ([`crate::netsite`]). Nothing is sent when they know it.
#[cfg(feature = "install")]
fn tell_site(job: &Job<'_>, target: &Target, standing: folders::Staging, servers: &[String], err: &mut dyn Write) -> Spread {
    let Some(network) = target.scoped.value("network") else { return Spread::ByTheOwnerOnly };
    let publisher = match look_at(&job.file.display().to_string(), job.limits) {
        Ok(Subject::File(file)) => file.sig.publisher,
        Ok(_) | Err(_) => return Spread::ByTheOwnerOnly,
    };
    // An answer that was signed once goes on in each later text. A note that cannot be read may hold one.
    let known = crate::serverlist::list_of(job.home, network).and_then(|list| {
        let last = crate::netsite::last(job.home, network, &target.host).map_err(|failure| Failure { message: format!("{}. It may say whether the site takes over the files of the network before, so nothing is signed: when the file is taken away, a server that has such files asks again", failure.message), ..failure })?;
        Ok((list, last.filter(|site| !site.gone).and_then(|site| site.start)))
    });
    let (list, start) = match known {
        Ok(known) => known,
        Err(failure) => {
            // drop: a reader that went away ends no command that is under way
            let _ = writeln!(err, "azproxy: a server that was off does not hear of {}: {}", target.host, failure.message);
            return Spread::ByTheOwnerOnly;
        }
    };
    let site = site_text(job, target, network, &list, publisher, standing, start);
    say_site(job.env, job.home, &site, servers, err)
}

#[cfg(not(feature = "install"))]
fn tell_site(_job: &Job<'_>, _target: &Target, _standing: folders::Staging, _servers: &[String], _err: &mut dyn Write) -> Spread {
    Spread::ByTheOwnerOnly
}

/// Signs `site` and gives it to `servers`, when it says something new.
#[cfg(feature = "install")]
fn say_site(env: &Env, home: &Home, site: &crate::netsite::NetworkSite, servers: &[String], err: &mut dyn Write) -> Spread {
    match crate::netsite::tell(&CliSsh::of(env), home, site, servers, env.now, &mut azul_crypto::rng::OsRng, err) {
        Ok(None) => Spread::ByTheServers,
        Ok(Some(told)) if told.is_empty() => Spread::ByTheOwnerOnly,
        Ok(Some(_)) => Spread::ByTheServers,
        Err(failure) => {
            let _ = writeln!(err, "azproxy: a server that was off does not hear of {}: {}", site.host, failure.message);
            Spread::ByTheOwnerOnly
        }
    }
}

/// What the owner changed about a site that the servers of `network` know as one of the network goes into their text too. A site without a text
/// gets none: it is told with the next deploy.
#[cfg(feature = "install")]
pub(crate) fn site_changed(env: &Env, home: &Home, network: Option<&str>, host: &str, change: &dyn Fn(&mut crate::netsite::NetworkSite), err: &mut dyn Write) {
    let mut site = match network.map(|network| crate::netsite::last(home, network, host)) {
        Some(Ok(Some(site))) if !site.gone => site,
        Some(Ok(_)) | None => return,
        Some(Err(failure)) => {
            let _ = writeln!(err, "azproxy: a server that was off does not hear of the change of {host}: {}", failure.message);
            return;
        }
    };
    let Ok(members) = home.network(&site.network).map(|network| network.members) else { return };
    change(&mut site);
    // drop: say_site wrote every server that did not take it, and why, on `err`; the order itself went to them already
    let _ = say_site(env, home, &site, &members, err);
}

#[cfg(not(feature = "install"))]
pub(crate) fn site_changed(_env: &Env, _home: &Home, _network: Option<&str>, _host: &str, _change: &dyn Fn(&mut crate::netsite::NetworkSite), _err: &mut dyn Write) {}

/// The site is out of `network`: a server that was off must not keep it, and must not bring it back to one that joins later. Taken away from
/// one server only, the text on this computer goes, so that the next deploy to a network of that server says again that the site is there. With
/// `--out` the order waits in a file and nothing is sent: only the note is written, so that no install brings the site.
#[cfg(feature = "install")]
fn site_gone(env: &Env, home: &Home, parsed: &Parsed, host: &str, err: &mut dyn Write) {
    let Some(network) = parsed.value("network") else {
        if parsed.value("out").is_some() {
            return;
        }
        let networks = match parsed.value("proxy").map(|name| machines::networks_of(home, name)) {
            Some(Ok(networks)) => networks,
            Some(Err(failure)) => {
                let _ = writeln!(err, "azproxy: the notes of {host} stay: {}", failure.message);
                return;
            }
            None => Vec::new(),
        };
        for network in networks {
            if let Err(failure) = crate::netsite::forget_last(home, &network, host) {
                let _ = writeln!(err, "azproxy: the note of {host} for the network {network} stays: {}", failure.message);
            }
        }
        return;
    };
    let Ok(members) = home.network(network).map(|network| network.members) else { return };
    // the key is only for whoever reads the text: a damaged note is no reason to say nothing
    let before = crate::netsite::last(home, network, host).unwrap_or_default();
    let list = match crate::serverlist::list_of(home, network) {
        Ok(list) => list,
        Err(failure) => {
            // drop: a reader that went away ends no command that is under way
            let _ = writeln!(err, "azproxy: a server that was off does not hear that {host} is gone from {network}: {}", failure.message);
            return;
        }
    };
    let gone = crate::netsite::NetworkSite {
        network: network.to_string(),
        origin: list.origin,
        list: list.serial,
        host: host.to_string(),
        publisher: before.map_or([0; 32], |site| site.publisher),
        mode: crate::plan::Mode::Auto,
        closed: false,
        approval: None,
        start: None,
        gone: true,
        issued: env.now,
    };
    if parsed.value("out").is_some() {
        if let Err(failure) = crate::netsite::note(home, &gone) {
            let _ = writeln!(err, "azproxy: a server that joins {network} may get {host} from the others: {}", failure.message);
        }
        return;
    }
    // drop: as in site_changed
    let _ = say_site(env, home, &gone, &members, err);
}

#[cfg(not(feature = "install"))]
fn site_gone(_env: &Env, _home: &Home, _parsed: &Parsed, _host: &str, _err: &mut dyn Write) {}

/// What orders a certificate for the servers of a scope: the ssh and the authority of this computer, or a stand-in in a test.
type CertificateOrder<'a> = &'a dyn Fn(acme_owner::Scope<'_>, &acme_owner::Ask<'_>, &mut dyn Write, &mut dyn Write) -> Result<i32, Failure>;

/// `deploy --acme`: when the name of the site points at a server and a server has no certificate, the certificate is ordered as
/// `cert HOST --acme` orders it (one server of a network orders, the others take it); else the line says what is left to do.
fn order_certificate(job: &Job<'_>, target: &Target, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let connect = acme_connect(job.home, job.env.now);
    let sleep = |seconds: u64| std::thread::sleep(std::time::Duration::from_secs(seconds));
    order_certificate_with(job, target, &|scope, ask, out, err| cert_acme_remote(job.env, job.home, scope, ask, &connect, &sleep, out, err), out, err)
}

/// The words for a trouble after the file is on the servers: the version is there, the certificate is not ordered, and the line to run.
fn not_ordered(host: &str, version: u64, again: &str, failure: &Failure, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let _ = writeln!(err, "azproxy: {host}: version {version} is on the servers and the certificate was not ordered: {}", failure.message);
    next_line(out, again)?;
    Ok(outcome::failed::<()>(failure).end().code())
}

/// Where the name `host` is and where the servers of `scoped` are; `None` for a folder of this computer.
fn pointing_of(home: &Home, scoped: &Parsed, host: &str, env: &Env) -> Result<Option<crate::mesh::Pointing>, Failure> {
    let members = match (scoped.value("network"), scoped.value("proxy")) {
        (Some(network), _) => networks::members_of(home, network)?.members,
        (None, Some(proxy)) => vec![proxy.to_string()],
        (None, None) => return Ok(None),
    };
    crate::mesh::Pointing::read(home, host, &members, env.resolve.unwrap_or(crate::mesh::system_resolve)).map(Some)
}

/// Says it when the name of a site that is out is not at its servers, for then no visitor finds it.
fn say_where_the_name_is(job: &Job<'_>, target: &Target, out: &mut dyn Write) -> Result<(), Failure> {
    // What cannot be read of the servers was said by the deploy itself.
    match pointing_of(job.home, &target.scoped, &target.host, job.env) {
        Ok(Some(pointing)) if !pointing.points() => say(out, &format!("{}: no visitor finds it yet: {}\n", target.host, pointing.words(&target.host))),
        Ok(_) | Err(_) => Ok(()),
    }
}

fn order_certificate_with(job: &Job<'_>, target: &Target, ordering: CertificateOrder<'_>, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let host = target.host.as_str();
    let scoped = &target.scoped;
    let scope = scope_words(scoped);
    let again = format!("azproxy cert {host} --acme{scope} --accept-terms");
    let acme_scope = match (scoped.value("network"), scoped.value("proxy")) {
        (Some(network), _) => acme_owner::Scope::Network(network),
        (None, Some(proxy)) => acme_owner::Scope::Proxy(proxy),
        (None, None) => return Ok(exit::OK),
    };
    let pointing = match pointing_of(job.home, scoped, host, job.env) {
        Ok(Some(pointing)) => pointing,
        Ok(None) => return Ok(exit::OK),
        Err(failure) => return not_ordered(host, job.version, &again, &failure, out, err),
    };
    match crate::mesh::certificate_step(target.certificates.as_ref(), &pointing, host) {
        crate::mesh::CertificateStep::InPlace(words) => {
            say(out, &format!("{host}: a certificate is in place already ({words})\n"))?;
            Ok(exit::OK)
        }
        crate::mesh::CertificateStep::NotPointing(words) => {
            // The version is live and the certificate that was asked for is not there.
            say(out, &format!("{host}: {words}, then run it again\n"))?;
            next_line(out, &again)?;
            Ok(End::NotDone.code())
        }
        crate::mesh::CertificateStep::Order => {
            let ask = match acme_ask(job.parsed, job.env, host) {
                Ok(ask) => ask,
                Err(failure) => return not_ordered(host, job.version, &again, &failure, out, err),
            };
            match ordering(acme_scope, &ask, out, err) {
                Ok(status) => Ok(status),
                Err(failure) => not_ordered(host, job.version, &again, &failure, out, err),
            }
        }
    }
}

/// Remembers the folder, the site and the network, so that the next deploy in that folder needs neither flag.
fn remember(job: &Job<'_>, target: &Target, standing: folders::Staging, err: &mut dyn Write) {
    let Some(network) = target.scoped.value("network") else { return };
    let folder = job.folder.clone().or_else(|| target.binding.as_ref().map(|one| one.folder.clone())).unwrap_or_else(|| folders::normal(job.file.parent().unwrap_or_else(|| Path::new("."))));
    let binding = folders::Binding { host: target.host.clone(), network: network.to_string(), folder, staging: standing };
    if let Err(failure) = folders::write(job.home, &binding) {
        let host = &target.host;
        let _ = writeln!(err, "azproxy: this folder is not remembered for {host} ({}): the next deploy needs --site {host} and --network {network}", failure.message);
    }
}

/// The bytes of a certificate chain and its key from the files that were named.
fn bundle_of(parsed: &Parsed, limits: &Limits) -> Result<Vec<u8>, Failure> {
    let cert = parsed.value("cert").ok_or_else(|| Failure::usage("cert: say where the certificate comes from: --acme --accept-terms asks Let's Encrypt for one, --cert FILE --key FILE gives yours. Try: azproxy help cert"))?;
    let mut bytes = azdrive_cli::tools::perm::read_capped(Path::new(cert), certs::bundle_cap(limits) as u64)?;
    match parsed.value("key") {
        Some(key_file) => {
            azdrive_cli::tools::perm::check_private(Path::new(key_file), "it holds the private key")?;
            let key = azdrive_cli::tools::perm::read_capped(Path::new(key_file), limits.key_bytes as u64)?;
            bytes = certs::join_bundle(&bytes, &key);
        }
        None if String::from_utf8_lossy(&bytes).contains("PRIVATE KEY-----") => {
            azdrive_cli::tools::perm::check_private(Path::new(cert), "it holds the private key")?;
        }
        None => return Err(Failure::usage("cert: the certificate file holds no private key: give it with --key FILE")),
    }
    Ok(bytes)
}

/// The flags that only mean something with `--acme`.
static ACME_ONLY_FLAGS: [&str; 13] = ["name", "staging", "acme-directory", "accept-terms", "email", "new-account", "renew", "wait", "dns-hook", "dns-hook-env", "dns-wait", "dns-01", "token"];

/// Where a certificate goes.
enum CertTarget<'a> {
    Root(&'a str),
    Proxy(&'a str),
    Network(&'a str),
}

fn cert_target<'a>(parsed: &'a Parsed) -> Result<CertTarget<'a>, Failure> {
    match (parsed.value("proxy"), parsed.value("network"), parsed.value("root")) {
        (Some(name), None, None) => Ok(CertTarget::Proxy(name)),
        (None, Some(name), None) => Ok(CertTarget::Network(name)),
        (None, None, Some(root)) => Ok(CertTarget::Root(root)),
        (None, None, None) => Err(Failure::usage("cert: say which servers: --network NAME (every server of a network), --proxy NAME (one server installed from this computer) or --root DIR (a proxy that runs on this computer)")),
        _ => Err(Failure::usage("cert: give --network, --proxy or --root, only one of them")),
    }
}

/// The host of the command: the word after `cert`, or `--site`.
fn cert_host(parsed: &Parsed) -> Result<Option<&str>, Failure> {
    match (parsed.positionals.first().map(String::as_str), parsed.value("site")) {
        (Some(word), Some(site)) if word != site => Err(Failure::usage(format!("cert: the host is {word} and --site says {site}: give one of them"))),
        (Some(word), _) => Ok(Some(word)),
        (None, site) => Ok(site),
    }
}

/// The seconds of `--wait` or `--dns-wait`: from `least` to `most`, or `default`.
fn wait_of(parsed: &Parsed, flag: &str, default: u64, least: u64, most: u64) -> Result<u64, Failure> {
    match parsed.value(flag) {
        None => Ok(default),
        Some(text) => text.parse::<u64>().ok().filter(|seconds| (least..=most).contains(seconds)).ok_or_else(|| Failure::usage(format!("cert: --{flag} is from {least} to {most} seconds"))),
    }
}

/// The transport to the authority of a directory, from this computer: the usual roots, and the classical group for the one host of the
/// directory (a program that is built for a test bed trusts the roots in the file of test roots of `<home>/acme` when it is there).
fn acme_connect(home: &Home, now: u64) -> impl Fn(&str) -> Result<Box<dyn azul_storage::Transport>, String> {
    let roots = crate::acme_serve::test_roots_file(&acme::acme_dir(home));
    move |directory: &str| crate::acme_serve::connect_real(directory, now, roots.as_deref())
}

/// What the flags of `cert --acme` and of `deploy --acme` ask of the authority for the site `host`.
fn acme_ask<'a>(parsed: &'a Parsed, env: &Env, host: &'a str) -> Result<acme_owner::Ask<'a>, Failure> {
    Ok(acme_owner::Ask {
        host,
        names: parsed.values("name").into_iter().map(str::to_string).collect(),
        dns: None,
        staging: parsed.has("staging"),
        directory: parsed.value("acme-directory"),
        accept_terms: parsed.has("accept-terms"),
        email: parsed.value("email"),
        new_account: parsed.has("new-account"),
        renew: parsed.has("renew"),
        wait_seconds: wait_of(parsed, "wait", acme_owner::WAIT_DEFAULT, 1, acme_owner::WAIT_MAX)?,
        now: env.now,
    })
}

fn cert_acme_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    if parsed.has("cert") || parsed.has("key") {
        return Err(Failure::usage("cert: give --acme, or --cert (and --key): not both"));
    }
    let host = cert_host(parsed)?.ok_or_else(|| Failure::usage("cert --acme: say the host the certificate is for: azproxy cert HOST --acme"))?;
    let parsed = &placed("cert", parsed, &home_of(env)?, Some(host))?;
    let target = cert_target(parsed)?;
    if parsed.has("dns-hook") && parsed.has("dns-01") {
        return Err(Failure::usage("cert: give --dns-hook or --dns-01, not both"));
    }
    if parsed.has("dns-hook-env") && !parsed.has("dns-hook") {
        return Err(Failure::usage("cert: --dns-hook-env goes with --dns-hook"));
    }
    if parsed.has("token") && !parsed.has("dns-01") {
        return Err(Failure::usage("cert: --token goes with --dns-01 cloudflare"));
    }
    if parsed.has("dns-wait") && !parsed.has("dns-hook") && !parsed.has("dns-01") {
        return Err(Failure::usage("cert: --dns-wait goes with --dns-hook or --dns-01"));
    }
    // The command of the person runs here: for a proxy of this computer the proxy runs it itself at every renewal, for a server the
    // certificate goes there as a file.
    if parsed.has("dns-hook") && !matches!(target, CertTarget::Root(_)) {
        let done = cert_hook_command(parsed, env, host, &target, out, err);
        accounts_go_on(env, &home_of(env)?, out, err);
        return done;
    }
    let dns = cert_dns_of(parsed, env)?;
    let home = home_of(env)?;
    let ask = acme_owner::Ask { dns, ..acme_ask(parsed, env, host)? };
    // The authority asks the name for the proof, and it takes a handful of wrong tries in an hour. A name with another address may have a
    // service in front of it that passes the question on.
    if ask.dns.is_none() {
        if let Some(pointing) = pointing_of(&home, parsed, host, env)?.filter(|pointing| !pointing.points()) {
            let words = pointing.words(host);
            if pointing.host.is_empty() {
                return Err(Failure::new(exit::REFUSED, "name-not-pointing", format!("no certificate was asked for: {words}. For a certificate before that: --dns-01 cloudflare --token -")));
            }
            let _ = writeln!(err, "azproxy: {words}, unless a service in front of the servers has that address");
        }
    }
    let connect = acme_connect(&home, env.now);
    let sleep = |seconds: u64| std::thread::sleep(std::time::Duration::from_secs(seconds));
    let mut rng = azul_crypto::rng::OsRng;
    match target {
        CertTarget::Root(root) => {
            let proxy = Store::open(Path::new(root))?;
            let done = acme_owner::run_local(&home, &proxy, &ask, &connect, &mut rng, &sleep, out, err);
            accounts_go_on(env, &home, out, err);
            done
        }
        CertTarget::Proxy(name) => cert_acme_remote(env, &home, acme_owner::Scope::Proxy(name), &ask, &connect, &sleep, out, err),
        CertTarget::Network(name) => cert_acme_remote(env, &home, acme_owner::Scope::Network(name), &ask, &connect, &sleep, out, err),
    }
}

#[cfg(feature = "install")]
fn cert_acme_remote(env: &Env, home: &Home, scope: acme_owner::Scope<'_>, ask: &acme_owner::Ask<'_>, connect: acme_owner::Connect<'_>, sleep: &dyn Fn(u64), out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let ssh = CliSsh::of(env);
    // An account of this computer is new already then, and the servers have it.
    let is_changed = ask.new_account && account::renew(env, &ssh, home, &scope, out, err)?;
    let done = acme_owner::run_remote(&ssh, home, scope, &acme_owner::Ask { new_account: ask.new_account && !is_changed, ..ask.clone() }, connect, &mut azul_crypto::rng::OsRng, sleep, out, err);
    accounts_go_on(env, home, out, err);
    done
}

#[cfg(not(feature = "install"))]
fn cert_acme_remote(_env: &Env, _home: &Home, _scope: acme_owner::Scope<'_>, _ask: &acme_owner::Ask<'_>, _connect: acme_owner::Connect<'_>, _sleep: &dyn Fn(u64), _out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

/// The command of `--dns-hook` with the variables of `--dns-hook-env`.
fn dns_hook_of(program: &str, parsed: &Parsed, env: &Env) -> Result<acme::CommandHook, Failure> {
    acme::CommandHook::from_flags(program, &parsed.values("dns-hook-env"), &|name| env.vars.get(name))
}

/// What a server needs to write the record of the proof over DNS by itself: the token of `--dns-01 cloudflare --token -`, or the command
/// of `--dns-hook` for a proxy of this computer. `None` without those flags. The token is read before anything is asked or changed.
fn cert_dns_of(parsed: &Parsed, env: &Env) -> Result<Option<acme_dns::Config>, Failure> {
    let wait = wait_of(parsed, "dns-wait", acme::DNS_WAIT_DEFAULT, 0, acme::DNS_WAIT_MAX)?;
    if let Some(program) = parsed.value("dns-hook") {
        return acme_dns::Config::hook(&dns_hook_of(program, parsed, env)?, wait).map(Some);
    }
    match parsed.value("dns-01") {
        None => Ok(None),
        Some("cloudflare") => {
            match parsed.value("token") {
                None => return Err(Failure::usage("cert: --dns-01 cloudflare needs the token of the zone: --token - < FILE")),
                Some("-") => {}
                Some(_) => return Err(Failure::usage("--token takes - only: the token comes on the standard input, --token - < FILE")),
            }
            let read = env.stdin.as_ref().ok_or_else(|| Failure::usage("--token -: this program has no standard input to read"))?;
            let bytes = read.read(acme_dns::TOKEN_MAX + 1).map_err(|error| Failure::io("the standard input", &error))?;
            acme_dns::Config::cloudflare(bytes, wait).map(Some)
        }
        Some(provider) => Err(Failure::usage(format!("cert: --dns-01 takes cloudflare, not {provider}; for another DNS host give --dns-hook COMMAND"))),
    }
}

/// `cert HOST --acme --dns-hook COMMAND` for servers: the certificate is asked for from this computer with the proof `dns-01` and put on
/// the servers as a file; it is not renewed by itself, and the words say so.
fn cert_hook_command(parsed: &Parsed, env: &Env, host: &str, target: &CertTarget<'_>, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let mut limits = Limits::default();
    limits.set_all(&parsed.values("limit"))?;
    let program = parsed.value("dns-hook").ok_or_else(|| Failure::usage("cert: --dns-hook COMMAND is needed"))?;
    let mut hook = dns_hook_of(program, parsed, env)?;
    let more: Vec<String> = parsed.values("name").into_iter().map(str::to_string).collect();
    let names = acme::names_of(host, &more)?;
    // Asked before the certificate authority is: a certificate that cannot go anywhere is not asked for.
    need_ssh()?;
    let home = home_of(env)?;
    match target {
        CertTarget::Network(name) => networks::members_of(&home, name).map(drop)?,
        CertTarget::Proxy(name) | CertTarget::Root(name) => home.record(name).map(drop)?,
    }
    let holder = match target {
        CertTarget::Network(name) => network_holder(&home, name)?,
        CertTarget::Proxy(name) | CertTarget::Root(name) => acme::Holder::proxy(name),
    };
    let directory = acme_owner::directory_of(parsed.value("acme-directory"), parsed.has("staging"))?;
    if parsed.has("staging") {
        acme_owner::say_staging(err);
    }
    #[cfg(feature = "install")]
    if let CertTarget::Network(name) = target {
        acme_owner::only_one_account(&CliSsh::of(env), &home, name, &directory, parsed.has("new-account"), err)?;
    }
    let settings = acme::Settings { directory, email: parsed.value("email").map(str::to_string), agree_terms: parsed.has("accept-terms"), dns_wait: wait_of(parsed, "dns-wait", acme::DNS_WAIT_DEFAULT, 0, acme::DNS_WAIT_MAX)? };
    let request = acme::Request { host, names: &names, scope: &holder.scope, settings, renew: parsed.has("renew"), new_account: parsed.has("new-account"), limits: &limits, now: env.now };
    let transport = acme_connect(&home, env.now)(&request.settings.directory).map_err(|why| acme_owner::no_transport(&why))?;
    let sleep = |seconds: u64| std::thread::sleep(std::time::Duration::from_secs(seconds));
    let obtained = acme::obtain(&home, &request, &*transport, Some(&mut hook), &mut azul_crypto::rng::OsRng, &sleep, err)?;
    let loaded = certs::check(&obtained.bundle, &limits, Policy::Hybrid, env.now, Some(host))?;
    let left = loaded.days_left(env.now);
    let status = match target {
        CertTarget::Network(name) => {
            let net = networks::members_of(&home, name)?;
            let answers = networks::for_each_at_once(&net.members, out, err, &|member, out, err| outcome::of(cert_proxy(member, Some(host), &obtained.bundle, &loaded, env, out, err)));
            say_rows(&answers, name, "proxies took the certificate", out, err)?;
            env.heard.note(&answers);
            answers.end().code()
        }
        CertTarget::Proxy(name) | CertTarget::Root(name) => on_one(env, name, err, &mut |err| cert_proxy(name, Some(host), &obtained.bundle, &loaded, env, out, err))?,
    };
    say(out, &format!("This certificate came by your command on this computer and is a file on the servers: run this command again before it runs out ({left} days from now). With --dns-01 cloudflare, and with the proof over HTTP, the servers renew it themselves.\n"))?;
    Ok(status)
}

/// `acme off HOST`: the site is not kept by ACME any more; the certificate in place serves until it ends.
fn acme_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let words: Vec<&str> = parsed.positionals.iter().map(String::as_str).collect();
    let host = match words.as_slice() {
        ["off", host] => host,
        ["accounts"] | ["take-account", _] => return account::on_server(parsed, env, &words, out),
        [word @ ("new-account" | "go-on" | "done")] => return change_account(parsed, env, word, out, err),
        _ => return Err(Failure::usage("acme: say what to do: azproxy acme off HOST, acme new-account --network NAME, or acme go-on (to ask for a certificate: azproxy cert HOST --acme)")),
    };
    let host = host_of_site("acme off", host)?;
    let parsed = &placed("acme off", parsed, &home_of(env)?, Some(host))?;
    match cert_target(parsed).map_err(|failure| Failure::usage(failure.message.replacen("cert:", "acme off:", 1)))? {
        CertTarget::Root(root) => acme_owner::off_local(&Store::open(Path::new(root))?, host, env.now, out),
        CertTarget::Proxy(name) => acme_off_remote(env, acme_owner::Scope::Proxy(name), host, out, err),
        CertTarget::Network(name) => acme_off_remote(env, acme_owner::Scope::Network(name), host, out, err),
    }
}

#[cfg(feature = "install")]
fn change_account(parsed: &Parsed, env: &Env, word: &str, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    account::command(parsed, env, word, out, err)
}

#[cfg(not(feature = "install"))]
fn change_account(_parsed: &Parsed, _env: &Env, _word: &str, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

/// Tries the rest of an earlier change of an ACME account again, after a command that talks to the authority anyway.
#[cfg(feature = "install")]
fn accounts_go_on(env: &Env, home: &Home, out: &mut dyn Write, err: &mut dyn Write) {
    // drop: what is open was said, and `azproxy status` names it
    let _ = account::go_on(env, &CliSsh::of(env), home, out, err);
}

#[cfg(not(feature = "install"))]
fn accounts_go_on(_env: &Env, _home: &Home, _out: &mut dyn Write, _err: &mut dyn Write) {}

#[cfg(feature = "install")]
fn acme_off_remote(env: &Env, scope: acme_owner::Scope<'_>, host: &str, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    acme_owner::run_off(&CliSsh::of(env), &home_of(env)?, scope, host, out, err)
}

#[cfg(not(feature = "install"))]
fn acme_off_remote(_env: &Env, _scope: acme_owner::Scope<'_>, _host: &str, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

fn cert_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    if parsed.has("acme") {
        return cert_acme_command(parsed, env, out, err);
    }
    for flag in ACME_ONLY_FLAGS {
        if parsed.has(flag) {
            return Err(Failure::usage(format!("cert: --{flag} goes with --acme: it is for a certificate that is asked for from a certificate authority. Try: azproxy help cert")));
        }
    }
    let site = cert_host(parsed)?;
    // On a server without a list of its own the certificate is for the proxy that runs there.
    let told;
    let parsed = if has_servers(env) && parsed.has("cert") {
        told = placed("cert", parsed, &home_of(env)?, site)?;
        &told
    } else {
        parsed
    };
    let mut limits = Limits::default();
    limits.set_all(&parsed.values("limit"))?;
    if [parsed.has("proxy"), parsed.has("network"), parsed.has("root")].iter().filter(|given| **given).count() > 1 {
        return Err(Failure::usage("cert: give --proxy, --network or --root, only one of them"));
    }
    // One certificate for every server of the network: a visitor meets any of them under the same name.
    if let Some(network) = parsed.value("network") {
        let net = networks::members_of(&home_of(env)?, network)?;
        let bytes = bundle_of(parsed, &limits)?;
        let loaded = certs::check(&bytes, &limits, Policy::Hybrid, env.now, site)?;
        let answers = networks::for_each(&net.members, out, err, &mut |name, out, err| outcome::of(cert_proxy(name, site, &bytes, &loaded, env, out, err)));
        say_rows(&answers, network, "proxies have the certificate", out, err)?;
        env.heard.note(&answers);
        return Ok(answers.end().code());
    }
    let bytes = bundle_of(parsed, &limits)?;
    match (parsed.value("proxy"), parsed.value("root")) {
        (Some(_), Some(_)) => Err(Failure::usage("cert: give --proxy, --network or --root, only one of them")),
        (None, None) => Err(Failure::usage("cert: say which proxy: --proxy NAME (installed from this computer), --network NAME (every server of a network) or --root DIR (running on this computer)")),
        (None, Some(root)) => {
            let proxy = Store::open(Path::new(root))?;
            // A site is only made for a certificate that names it.
            certs::check(&bytes, &limits, Policy::Hybrid, env.now, site)?;
            let store = pick_site(&proxy, site, true, &limits)?;
            let loaded = certs::import(&store, &bytes, &limits, Policy::Hybrid, env.now)?;
            say(out, &format!("certificate for {}: {} days left\nin place: {}; the proxy takes it at its next look\n", loaded.facts.names.join(", "), loaded.days_left(env.now), store.bundle_file().display()))?;
            if store.acme_file().is_file() {
                say(out, &format!("{}\n", certs::acme_goes_on(&store.site_name().unwrap_or_default())))?;
            }
            say(out, &format!("Next: azproxy status --root {}\n", proxy.base_root().display()))?;
            Ok(exit::OK)
        }
        (Some(name), None) => {
            let loaded = certs::check(&bytes, &limits, Policy::Hybrid, env.now, site)?;
            on_one(env, name, err, &mut |err| cert_proxy(name, site, &bytes, &loaded, env, out, err))
        }
    }
}

#[cfg(feature = "install")]
fn cert_proxy(name: &str, site: Option<&str>, bytes: &[u8], loaded: &crate::tls::Loaded, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<(), Failure> {
    let home = home_of(env)?;
    let ssh = CliSsh::of(env);
    certs::cert_remote(&ssh, &home, name, site, bytes, loaded, env.now, &mut azul_crypto::rng::OsRng, out, err).map(|_placed| ())
}

#[cfg(not(feature = "install"))]
fn cert_proxy(_name: &str, _site: Option<&str>, _bytes: &[u8], _loaded: &crate::tls::Loaded, _env: &Env, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<(), Failure> {
    Err(no_ssh())
}

fn cert_check_command(parsed: &Parsed, env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    use std::io::Read as _;
    let mut limits = Limits::default();
    limits.set_all(&parsed.values("limit"))?;
    let cap = certs::bundle_cap(&limits);
    let mut bytes = Vec::new();
    std::io::stdin().take(cap as u64 + 1).read_to_end(&mut bytes).map_err(|error| Failure::io("the standard input", &error))?;
    certs::check_report(&bytes, &limits, env.now, parsed.value("site"), out)?;
    Ok(exit::OK)
}

/// What `cert --acme` asks of a server before it writes anything: the account key it was given makes this thumbprint, the settings are
/// settings, and this is what the proxy listens on. Nothing is written and the authority is not asked.
fn acme_check_command(parsed: &Parsed, out: &mut dyn Write) -> Result<i32, Failure> {
    let (config, store) = resolve(parsed)?;
    let host = parsed.value("site").ok_or_else(|| Failure::usage("acme-check: the host is needed: --site HOST"))?;
    if !crate::store::valid_site_name(host) {
        return Err(Failure::usage(format!("acme-check: {host:?} is not a host name: use lower case letters, digits, - and . (for example pages.example.org)")));
    }
    let key_file = parsed.value("key-file").ok_or_else(|| Failure::usage("acme-check: the key file is needed: --key-file FILE"))?;
    let settings_file = parsed.value("settings-file").ok_or_else(|| Failure::usage("acme-check: the settings file is needed: --settings-file FILE"))?;
    let account = acme::read_key(Path::new(key_file), "the account key")?;
    let bytes = azdrive_cli::tools::perm::read_capped(Path::new(settings_file), crate::strict::MAX_BYTES as u64)?;
    let text = String::from_utf8(bytes).map_err(|_| Failure::config("file-line", "the ACME settings are not text"))?;
    let settings = crate::acme_site::Settings::parse(&text)?;
    let missing = crate::acme_site::unanswered(&store, &settings);
    if !missing.is_empty() {
        return Err(acme_owner::no_site_for(&missing));
    }
    // Compared with what the site has now: whether the authority is to be asked.
    let wanted = crate::acme_site::Wanted::of(&store.site(host)?, host, &settings, &Limits::default(), clock::now());
    let (https, redirect) = match &config.https {
        Some(https) => ("on", https.redirect_port.map_or_else(|| "none".to_string(), |port| port.to_string())),
        None => ("off", "none".to_string()),
    };
    say(out, &format!("AZ-ACME-THUMBPRINT={}\nAZ-ACME-HTTPS={https}\nAZ-ACME-REDIRECT={redirect}\nAZ-ACME-DIRECTORY={}\nAZ-ACME-ORDER={}\n", acme::thumbprint(&account), acme::host_name(&settings.directory), wanted.word()))?;
    Ok(exit::OK)
}

fn list_command(parsed: &Parsed, env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    let home = home_of(env)?;
    let found = machines::list(&home);
    say(out, &if parsed.has("json") { machines::list_json(&found) } else { machines::list_text(&found) })?;
    Ok(exit::OK)
}

/// A whole number of seconds from 1 to `most`, or `default`.
fn seconds_of(parsed: &Parsed, command: &str, default: u64, most: u64) -> Result<u64, Failure> {
    match parsed.value("seconds") {
        None => Ok(default),
        Some(text) => text.parse::<u64>().ok().filter(|seconds| (1..=most).contains(seconds)).ok_or_else(|| Failure::usage(format!("{command}: --seconds is from 1 to {most}"))),
    }
}

/// A port from `least` to 65535, or `default`.
fn port_of(parsed: &Parsed, command: &str, flag: &str, default: u16, least: u16) -> Result<u16, Failure> {
    match parsed.value(flag) {
        None => Ok(default),
        Some(text) => text.parse::<u16>().ok().filter(|port| *port >= least).ok_or_else(|| Failure::usage(format!("{command}: --{flag} is from {least} to 65535"))),
    }
}

fn discover_command(parsed: &Parsed, out: &mut dyn Write) -> Result<i32, Failure> {
    let seconds = seconds_of(parsed, "discover", lan::DISCOVER_SECONDS, lan::DISCOVER_SECONDS_MAX)?;
    let found = lan::discover(&lan::DiscoverSettings::lan(std::time::Duration::from_secs(seconds)))?;
    say(out, &if parsed.has("json") { crate::json::pretty(&lan::found_json(&found, seconds)) } else { lan::found_text(&found, seconds) })?;
    Ok(exit::OK)
}

fn announce_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let name = parsed.value("name").map(str::to_string).or_else(|| env.host_name.clone()).ok_or_else(|| Failure::usage("announce: this computer has no name that is known here: give one with --name NAME"))?;
    let me = lan::Announcement { program: "azproxy".to_string(), name, ssh_port: port_of(parsed, "announce", "ssh-port", 22, 1)?, port: port_of(parsed, "announce", "port", 0, 0)?, version: env!("CARGO_PKG_VERSION").to_string() };
    let seconds = seconds_of(parsed, "announce", lan::ANNOUNCE_SECONDS, lan::ANNOUNCE_SECONDS_MAX)?;
    lan::check_announcement(&me)?;
    let _ = writeln!(err, "azproxy: announcing {} on the local network for {seconds} seconds (UDP port {}); Ctrl-C stops it", me.name, lan::PORT);
    let done = lan::announce(&lan::AnnounceSettings::lan(seconds), &me, &AtomicBool::new(false), &mut |line| {
        let _ = writeln!(err, "azproxy: {line}");
    })?;
    say(out, &format!("answered {} of {} questions\nNext: azproxy discover   (on another computer of this network)\n", done.answers, done.questions))?;
    Ok(exit::OK)
}

/// What to type while the servers `missing`, `first` among them, do not have the list of `network`. A server that another computer put in has no login here, and
/// `network move` knows no such server.
#[cfg(feature = "install")]
fn to_give_the_list(home: &Home, network: &str, first: &str, missing: &[String]) -> String {
    match missing.iter().find(|member| home.record(member).is_ok()) {
        Some(member) => format!("azproxy network move {member} {network}   (until this command ends with 0)"),
        None => format!("azproxy install USER@SERVER --name {first} --network {network}"),
    }
}

#[cfg(feature = "install")]
fn remove_command(parsed: &Parsed, env: &Env, ask: &mut dyn FnMut(&str) -> bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    remove_over(&CliSsh::of(env), parsed, env, ask, out, err)
}

#[cfg(feature = "install")]
fn remove_over(ssh: &dyn azworkspace_core::ssh::SshTransport, parsed: &Parsed, env: &Env, ask: &mut dyn FnMut(&str) -> bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let done = remove_steps(ssh, parsed, env, ask, out, err);
    if let (Err(_), Ok(home)) = (&done, home_of(env)) {
        // A removal that stopped half way took the server out of some networks already, and it knows their ACME accounts.
        if crate::acme_change::leaving(&home).is_ok_and(|notes| !notes.is_empty()) {
            // drop: what is open was said, and `azproxy status` names it
            let _ = account::go_on(env, ssh, &home, &mut Vec::new(), err);
        }
    }
    done
}

#[cfg(feature = "install")]
fn remove_steps(ssh: &dyn azworkspace_core::ssh::SshTransport, parsed: &Parsed, env: &Env, ask: &mut dyn FnMut(&str) -> bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    use crate::farewell::{self, How};
    let [name] = parsed.positionals.as_slice() else {
        return Err(Failure::usage("remove: say which proxy: azproxy remove NAME (azproxy list shows them). Try: azproxy help remove"));
    };
    let how = if parsed.has("forget") { How::Forget } else { How::TakeAway };
    let token = dns_token(parsed, env)?;
    if token.is_some() && !parsed.has("yes") {
        return Err(Failure::usage("remove --token -: the standard input holds the token, so there is no answer to read: give --yes"));
    }
    let home = home_of(env)?;
    let record = match how {
        How::Forget => home.record(name)?,
        How::TakeAway => farewell::find(&home, name)?,
    };
    let networks = still_in(&home, name)?;
    let json = parsed.has("json");
    let found = match how {
        How::Forget => None,
        How::TakeAway => Some(farewell::look(ssh, &home, name).map_err(|failure| if failure.code == outcome::SSH_UNREACHABLE {
            Failure { message: format!("{}. Nothing was changed. Next: azproxy remove {name} --forget   (when the machine is gone)", failure.message), ..failure }
        } else {
            failure
        })?),
    };
    // Said with --yes too: what is deleted is in the output of the run that deleted it.
    let listed = found.as_ref().map(farewell::Found::to_text).unwrap_or_default();
    if json {
        err.write_all(listed.as_bytes()).map_err(|error| Failure::io("the output", &error))?;
    } else {
        say(out, &listed)?;
    }
    // A server without azproxy (its disk was made new, for example) has no files to agree to, so only the networks that it leaves are asked about.
    let empty = found.as_ref().is_some_and(farewell::Found::is_empty);
    if !parsed.has("yes") && !(empty && networks.is_empty()) {
        let leaves = if networks.is_empty() { String::new() } else { format!(" It leaves the network {} and its proxy list.", networks.join(", ")) };
        let question = match how {
            How::Forget => format!("Take {name} out of your list without asking {}? If the machine is on, the proxy keeps running there.", record.login),
            How::TakeAway if empty => format!("Take {name} out of your list?"),
            How::TakeAway => format!("Take azproxy away from {}? What goes for good cannot be brought back.", record.login),
        };
        if !ask(&format!("{question}{leaves}")) {
            return Err(Failure::new(exit::REFUSED, "not-confirmed", "nothing was changed: it was not confirmed. Run it again and answer y, or give --yes (needed when there is no terminal to ask on)"));
        }
    }
    // The server leaves its networks first, so no deploy and no proxy list reaches it any more, and the servers that stay get the list
    // without it before it stops. With --json the lines of the networks go to the error output and the object names the networks.
    let mut lines: Vec<u8> = Vec::new();
    let mut status = exit::OK;
    // Every network is left before anything happens to the server, and one that does not work does not keep it in the others.
    let mut not_told: Vec<(&str, Failure)> = Vec::new();
    let mut no_dns: Vec<(&str, Failure)> = Vec::new();
    crate::acme_change::went_out(&home, &acme::Holder::proxy(name).scope, None, &[crate::acme_change::Gone { name: name.clone(), link: None }])?;
    note_leaving(&home, name, &networks)?;
    let one = [name.as_str()];
    let about = match how {
        How::Forget => About::Without(name),
        How::TakeAway => About::Leaving(&one),
    };
    for network in &networks {
        let caught = crate::serverlist::catch_up(ssh, &home, network, about, &mut lines, err);
        // Whatever stops the rest, the next list that is signed goes without it.
        crate::serverlist::will_leave(ssh, &home, network, &[name])?;
        let members = home.change_network(network, |members| members.remove(name).map_err(|error| crate::home::proxy_failure(&error)));
        let (caught, count) = match (caught, members) {
            (Ok(caught), Ok((members, _))) => (caught, members.members.len()),
            (Err(failure), _) | (Ok(_), Err(failure)) => {
                not_told.push((network.as_str(), failure));
                continue;
            }
        };
        say(&mut lines, &format!("network {network}: {name} left, {count} server{} now\n", if count == 1 { "" } else { "s" }))?;
        match network_changed(&home, ssh, env, network, caught, Leavers { servers: &[name], hear: Hears::TheList }, &crate::steer::DnsAsk::default(), token.as_ref(), &mut lines, err) {
            Ok(done) => {
                status = if status == exit::OK { done } else { status };
                say(&mut lines, &secrets_left(&home, network, name))?;
            }
            Err(failure) if failure.code == NO_DNS => no_dns.push((network.as_str(), failure)),
            Err(failure) => not_told.push((network.as_str(), failure)),
        }
        // The members are saved already, so the command that gives the list again is another one.
        let missing = crate::serverlist::undelivered(&home, network);
        if let Some(first) = missing.first().filter(|_| count > 0) {
            // drop: a reader that went away ends no command that is under way
            let _ = writeln!(err, "azproxy: the new list of {network} is not on {}: {name} keeps its access there\nNext: {}", missing.join(", "), to_give_the_list(&home, network, first, &missing));
        }
    }
    let words = if token.is_some() { " --yes --token - < TOKEN-FILE" } else { "" };
    if let Some((_, first)) = not_told.first() {
        let which: Vec<String> = not_told.iter().map(|(network, failure)| format!("{network}: {}", failure.message)).collect();
        let _ = writeln!(err, "azproxy: the servers that stay were not told that {name} is out of {}", which.join("; "));
        if how == How::Forget {
            // the server is not asked anyway: it is out of the network here, and the others hear it with the next list ([`crate::serverlist::will_leave`])
            status = if status == exit::OK { first.exit } else { status };
        } else {
            err.write_all(&lines).map_err(|error| Failure::io("the output", &error))?;
            return Err(Failure::new(first.exit, "network-not-told", format!("{name} is out of its networks on this computer and still runs as before: the servers that stay do not know it yet. Next: azproxy remove {name}{words}   (the same command again, until it ends with 0), or azproxy remove {name} --forget when the machine is gone")));
        }
    }
    if let Some((_, first)) = no_dns.first() {
        err.write_all(&lines).map_err(|error| Failure::io("the output", &error))?;
        let which: Vec<String> = no_dns.iter().map(|(network, failure)| format!("{network}: {}", failure.message)).collect();
        let forget = if how == How::Forget { " --forget" } else { "" };
        return Err(Failure::new(first.exit, NO_DNS, format!("the servers that stay know that {name} is out, and the DNS host did not take the new records ({}). The name still leads visitors to {name}, so it was not stopped. Next: azproxy remove {name}{forget}{words}   (the same command again, until it ends with 0)", which.join("; "))));
    }
    // What only this server knows of who may see a site is noted before nobody can ask it any more.
    let asks = match how {
        How::TakeAway if empty => crate::visitor::owner::Asks::Nothing,
        How::TakeAway => crate::visitor::owner::Asks::Sites,
        How::Forget => crate::visitor::owner::Asks::Nothing,
    };
    crate::visitor::owner::leaves(ssh, &home, name, asks)?;
    let removed = farewell::remove(ssh, &home, name, how, found.as_ref(), env.now)?;
    note_leaving(&home, name, &[])?;
    if json {
        err.write_all(&lines).map_err(|error| Failure::io("the output", &error))?;
        let mut value = removed.to_json();
        value["networks_left"] = serde_json::json!(networks);
        say(out, &crate::json::pretty(&value))?;
    } else {
        say(out, &String::from_utf8_lossy(&lines))?;
        say(out, &removed.to_text())?;
    }
    let mut text = Vec::new();
    let after = account::after_removal(env, ssh, &home, &mut text, err);
    let text = String::from_utf8_lossy(&text).into_owned();
    if json {
        err.write_all(text.as_bytes()).map_err(|error| Failure::io("the output", &error))?;
    } else {
        say(out, &text)?;
        if how == How::Forget && after.had_account {
            say(out, &left_with_the_account(name))?;
        }
    }
    Ok(match after.left {
        crate::acme_change::Left::Something if status == exit::OK => exit::TRY_LATER,
        crate::acme_change::Left::Something | crate::acme_change::Left::Nothing => status,
    })
}

/// The code of a change of a network that every server heard of, and the DNS host did not take.
#[cfg(feature = "install")]
static NO_DNS: &str = "network-dns";

/// The networks that `name` is in: by the files here, by the list that was signed last, and by the note of a removal that did not end. A list
/// that could not be signed after the server was taken out still names it, and the servers that stay go by that list. A list that is damaged
/// counts as one that names it: the next one that is signed takes its place. A network whose file is damaged is a failure.
#[cfg(feature = "install")]
fn still_in(home: &Home, name: &str) -> Result<Vec<String>, Failure> {
    let mut networks = machines::networks_of(home, name)?;
    networks.extend(noted_leaving(home, name));
    for network in home.network_names() {
        let names_it = match crate::serverlist::saved(home, &network) {
            Ok(Saved::Nothing) => false,
            Ok(Saved::List(list)) => list.members.iter().any(|member| member.name == name),
            Ok(Saved::Damaged(_)) | Err(_) => true,
        };
        if names_it {
            networks.push(network);
        }
    }
    networks.sort();
    networks.dedup();
    Ok(networks)
}

#[cfg(feature = "install")]
fn leaving_file(home: &Home, name: &str) -> PathBuf {
    home.dir().join("leaving").join(format!("{name}.txt"))
}

/// The networks of the note of [`note_leaving`] that are here.
#[cfg(feature = "install")]
fn noted_leaving(home: &Home, name: &str) -> Vec<String> {
    let known = home.network_names();
    let left = std::fs::read_to_string(leaving_file(home, name)).unwrap_or_default();
    left.lines().filter(|network| known.iter().any(|one| one == network)).map(str::to_string).collect()
}

/// Writes down which networks the server `name` is leaving, so that the same command said again does all of it; without networks the note goes.
#[cfg(feature = "install")]
fn note_leaving(home: &Home, name: &str, networks: &[String]) -> Result<(), Failure> {
    let file = leaving_file(home, name);
    if networks.is_empty() {
        return match std::fs::remove_file(&file) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(Failure::io(&file.display().to_string(), &error)),
            Ok(()) | Err(_) => Ok(()),
        };
    }
    azdrive_cli::tools::perm::make_private_dir(&home.dir().join("leaving"))?;
    azdrive_cli::tools::perm::write_file(&file, format!("{}\n", networks.join("\n")).as_bytes(), 0o600, true)
}

/// The lines for a server that knew an ACME account, and left its network or was taken out of the list with `--forget`: what it shows still ends with its
/// certificates, and a token of a DNS zone that was given to it cannot be taken back from here.
#[cfg(feature = "install")]
fn left_with_the_account(name: &str) -> String {
    format!("What {name} still shows of the websites from before gets no new certificate there: the page ends with the certificate that it has.\nIf a certificate was ordered with --dns-01, the token of that DNS zone is still on {name}: delete it at the DNS host, and give the others a new one: azproxy cert HOST --acme --dns-01 cloudflare --token -\n")
}

#[cfg(not(feature = "install"))]
fn remove_command(_parsed: &Parsed, _env: &Env, _ask: &mut dyn FnMut(&str) -> bool, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

/// Where `install` and `update` fetch the program for a server that is not beside this program: the source of the install scripts
/// (`AZLIN_INSTALL_SOURCE`, else the tools host), kept in the folder `programs` of azproxy.
#[cfg(feature = "install")]
pub(crate) fn server_source(home: &Home, env: &Env) -> crate::server_program::ServerSource {
    crate::server_program::ServerSource {
        base: env.vars.get(crate::server_program::SOURCE_VARIABLE).filter(|base| !base.is_empty()).unwrap_or_else(|| crate::server_program::DEFAULT_SOURCE.to_string()),
        cache: home.programs_dir(),
        release: crate::server_program::RELEASE_KEY.map(str::to_string),
        now: env.now,
    }
}

#[cfg(feature = "install")]
fn update_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let home = home_of(env)?;
    let ssh = CliSsh::of(env);
    let wish = match (parsed.has("check"), parsed.has("rollback")) {
        (true, true) => return Err(Failure::usage("update: --check changes nothing and --rollback does: give one of them")),
        (true, false) => crate::upgrade::Wish::Check,
        (false, true) => crate::upgrade::Wish::Back,
        (false, false) => crate::upgrade::Wish::Update,
    };
    let names = match (parsed.value("network"), parsed.positionals.as_slice()) {
        (Some(_), [_, ..]) => return Err(Failure::usage("update: give the names of the servers or --network NAME, one of the two")),
        (Some(network), []) => home.network(network)?.members,
        (None, []) => home.names(),
        (None, names) => {
            for name in names {
                home.record(name)?;
            }
            names.to_vec()
        }
    };
    crate::upgrade::command(&ssh, &home, &server_source(&home, env), &names, wish, parsed.has("json"), out, err)
}

#[cfg(not(feature = "install"))]
fn update_command(_parsed: &Parsed, _env: &Env, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

fn help_command(parsed: &Parsed, out: &mut dyn Write) -> Result<i32, Failure> {
    match parsed.positionals.first().map(String::as_str) {
        None => say(out, &help::overview())?,
        Some("limits") => say(out, &help::limits_help())?,
        Some("all") => say(out, &help::all())?,
        Some(name) => match help::find(name) {
            Some(command) => say(out, &help::command_help(command))?,
            None => return Err(Failure::usage(format!("there is no command {name:?}. Run: azproxy help"))),
        },
    }
    Ok(exit::OK)
}

/// The ssh of this program: the ssh of this computer, which signs in with a key from a file. A server whose key is kept in the
/// key store of AzWorkspace (the record says `key store:NAME`, see [`crate::sshkey`]) is for that app: here it is a sentence at the
/// first call, not a failure of `ssh` to find a file that is not there.
///
/// The key exchange follows the post-quantum rule of AzWorkspace ([`azworkspace_core::policy::cli_kex`]): ssh offers
/// `mlkem768x25519-sha256`, then `sntrup761x25519-sha512`, and nothing else; a server that offers neither is refused with what it
/// offers. With `--allow-classical-kex` ssh offers those first and then its own classical default, and a connection that used a
/// classical exchange is said in one line on stderr, once for each server.
#[cfg(feature = "install")]
#[derive(Default)]
pub(crate) struct CliSsh {
    /// The transport of the program that calls this library, when it has one.
    own: Option<OwnSsh>,
    ssh: azworkspace_core::ssh::OpenSsh,
    allow_classical_kex: bool,
    /// The servers whose classical exchange was said already.
    said: std::sync::Mutex<Vec<String>>,
}

#[cfg(feature = "install")]
impl CliSsh {
    /// The ssh of a command: the rule of the key exchange comes from the command line ([`Env::allow_classical_kex`]).
    pub(crate) fn of(env: &Env) -> CliSsh {
        CliSsh { own: env.ssh.clone(), allow_classical_kex: env.allow_classical_kex, ..CliSsh::default() }
    }

    fn refuse_store_key(target: &azworkspace_core::ssh::Target) -> azworkspace_core::words::Outcome<()> {
        match crate::sshkey::store_name(&target.key_path) {
            Some(_) => Err(azworkspace_core::words::Words::new("azproxy-key-in-store")),
            None => Ok(()),
        }
    }

    /// The ssh of this computer with the key exchanges of the rule, out of the ones it knows (`ssh -Q kex`).
    fn policy(&self) -> azworkspace_core::words::Outcome<azworkspace_core::ssh::PolicySsh> {
        let local = self.ssh.supported_kex()?;
        let kex = azworkspace_core::policy::cli_kex(&local, self.allow_classical_kex)?;
        Ok(azworkspace_core::ssh::PolicySsh { ssh: self.ssh.clone(), kex })
    }

    /// The one line for a connection to `host` that used a classical exchange, the first time for that host; none otherwise.
    fn classical_once(&self, host: &str, kex: Option<&str>) -> Option<String> {
        let line = azworkspace_core::policy::classical_line(host, kex)?;
        let mut said = self.said.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if said.iter().any(|h| h == host) {
            return None;
        }
        said.push(host.to_string());
        Some(line)
    }
}

#[cfg(feature = "install")]
impl azworkspace_core::ssh::SshTransport for CliSsh {
    fn scan_host_key(&self, host: &str, port: u16) -> azworkspace_core::words::Outcome<azworkspace_core::ssh::HostKey> {
        match &self.own {
            Some(own) => own.0.scan_host_key(host, port),
            None => azworkspace_core::ssh::SshTransport::scan_host_key(&self.ssh, host, port),
        }
    }

    fn scan_host_keys(&self, host: &str, port: u16) -> azworkspace_core::words::Outcome<Vec<azworkspace_core::ssh::HostKey>> {
        match &self.own {
            Some(own) => own.0.scan_host_keys(host, port),
            None => azworkspace_core::ssh::SshTransport::scan_host_keys(&self.ssh, host, port),
        }
    }

    fn scan_host_keys_of(&self, host: &str, port: u16, kinds: &[azworkspace_core::ssh::KeyKind]) -> azworkspace_core::words::Outcome<Vec<azworkspace_core::ssh::HostKey>> {
        match &self.own {
            Some(own) => own.0.scan_host_keys_of(host, port, kinds),
            None => azworkspace_core::ssh::SshTransport::scan_host_keys_of(&self.ssh, host, port, kinds),
        }
    }

    fn run(&self, target: &azworkspace_core::ssh::Target, script: &str, timeout: std::time::Duration) -> azworkspace_core::words::Outcome<azworkspace_core::ssh::Output> {
        if let Some(own) = &self.own {
            return own.0.run(target, script, timeout);
        }
        CliSsh::refuse_store_key(target)?;
        let output = azworkspace_core::ssh::SshTransport::run(&self.policy()?, target, script, timeout)?;
        if let Some(line) = self.classical_once(&target.host, output.kex.as_deref()) {
            // the transport has no writer of the command: the line goes where the failures of the command go
            eprintln!("azproxy: {line}");
        }
        Ok(output)
    }

    fn copy_file(&self, target: &azworkspace_core::ssh::Target, local: &Path, remote: &str, timeout: std::time::Duration) -> azworkspace_core::words::Outcome<()> {
        if let Some(own) = &self.own {
            return own.0.copy_file(target, local, remote, timeout);
        }
        CliSsh::refuse_store_key(target)?;
        azworkspace_core::ssh::SshTransport::copy_file(&self.policy()?, target, local, remote, timeout)
    }
}

#[cfg(feature = "install")]
fn install_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let home = home_of(env)?;
    let mesh_request = crate::mesh::Request::read(parsed, &home)?;
    let token = dns_token(parsed, env)?;
    if token.is_some() {
        let Some(network) = &mesh_request.network else {
            return Err(Failure::usage("install --token -: the token writes the DNS name of a network: give --network NAME"));
        };
        if mesh_request.dns.name.is_none() && crate::steer::name_of(&home, network)?.is_none() {
            return Err(Failure::usage(format!("install --token -: the network {network} has no DNS name yet: give it once with --dns NAME")));
        }
    }
    let server = parsed.value("server").map(|name| home.server(name)).transpose()?;
    let named = match (parsed.value("ssh"), parsed.positionals.first()) {
        (Some(_), Some(_)) => return Err(Failure::usage("install: name the server once: azproxy install USER@HOST")),
        (Some(target), None) => Some(target),
        (None, target) => target.map(String::as_str),
    };
    let ssh_target = match (named, &server) {
        (Some(_), Some(_)) => return Err(Failure::usage("install: give USER@HOST or --server NAME, not both")),
        (Some(target), None) => target.to_string(),
        (None, Some(entry)) => format!("{}:{}", entry.login, entry.ssh_port),
        (None, None) => return Err(Failure::usage("install: say which server: azproxy install USER@HOST")),
    };
    let key = match (parsed.value("key"), server.as_ref().and_then(|entry| entry.key.as_ref().map(|key| (entry.name.as_str(), key)))) {
        (Some(key), _) => PathBuf::from(key),
        (None, Some((_, crate::servers::KeyRef::File(path)))) => path.clone(),
        (None, Some((name, crate::servers::KeyRef::Store(store)))) => {
            return Err(Failure::usage(format!("install: the key of server {name} is {store:?} in the key store of AzWorkspace; this program reads a key from a file: --key FILE. Install from AzWorkspace to use the key store")));
        }
        (None, None) => crate::install::default_key(env.ssh_dir.as_deref())?,
    };
    if crate::sshkey::store_name(&key).is_some() {
        return Err(Failure::usage("install: --key store:NAME is a key that AzWorkspace keeps in the key store; this program reads a key from a file: --key FILE. Install from AzWorkspace to use the key store"));
    }
    if parsed.has("public") && parsed.has("https-bind") {
        return Err(Failure::usage("install: give --public or --https-bind ADDRESS, not both (--public is --https-bind 0.0.0.0)"));
    }
    let mut args = crate::install::InstallArgs {
        ssh: ssh_target,
        key,
        name: parsed.value("name").map(str::to_string).or_else(|| if parsed.has("instance") { None } else { server.as_ref().map(|entry| entry.name.clone()) }),
        binary: parsed.value("binary").map(PathBuf::from),
        port: parsed.value("port").map(|port| port.parse::<u16>().ok().filter(|port| *port != 0).ok_or_else(|| Failure::usage("--port is from 1 to 65535"))).transpose()?,
        bind: parsed.value("bind").map(str::to_string),
        https_bind: parsed.value("https-bind").map(str::to_string).or_else(|| parsed.has("public").then(|| "0.0.0.0".to_string())),
        https_port: parsed.value("https-port").map(|port| port.parse::<u16>().ok().filter(|port| *port != 0).ok_or_else(|| Failure::usage("--https-port is from 1 to 65535"))).transpose()?,
        redirect_port: parsed.value("redirect-port").map(|port| port.parse::<u16>().ok().ok_or_else(|| Failure::usage("--redirect-port is from 1 to 65535, or 0 for none"))).transpose()?,
        require_post_quantum: parsed.has("tls-require-post-quantum"),
        proxy_from: parsed.value("proxy-from").map(str::to_string),
        host_key: parsed.value("host-key").map(str::to_string).or_else(|| server.as_ref().and_then(|entry| entry.host_key.clone())),
        instance: parsed.value("instance").map(str::to_string),
        runner: parsed.has("runner"),
        runner_files: parsed.value("runner-files").map(PathBuf::from),
        runner_memory: parsed.value("runner-memory").map(|share| azrun::unit::percent(share).map_err(|why| Failure::usage(format!("--runner-memory: {why}")))).transpose()?,
        mode: parsed.value("mode").map(mode_of).transpose()?,
        server_source: Some(server_source(&home, env)),
    };
    if parsed.has("lan") {
        let located = crate::install::locate_on_lan(&args.ssh, &lan::DiscoverSettings::lan(std::time::Duration::from_secs(2)))?;
        match &located.announced {
            Some(name) => {
                let _ = writeln!(err, "azproxy: {name} answered on the local network from {}", located.address);
                if args.name.is_none() {
                    args.name = Some(name.clone());
                }
            }
            None => {
                let _ = writeln!(err, "azproxy: {} is {}, an address of a local network", args.ssh, located.address);
            }
        }
        args.ssh = located.target;
    }
    let label = args.ssh.clone();
    let ssh = CliSsh::of(env);
    let mut report = Vec::new();
    use std::io::IsTerminal;
    let tcp_probe = |host: &str, port: u16| crate::install::probe_tcp_reachability(host, port, std::time::Duration::from_secs(2));
    let probe: Option<&dyn Fn(&str, u16) -> Result<(), String>> = if env.ssh.is_none() { Some(&tcp_probe) } else { None };
    let ask_sudo = |ports: &[u16], login: &str| crate::install::prompt_sudo_password(&crate::install::sudo_password_prompt(ports, login));
    let prompt_sudo: Option<&dyn Fn(&[u16], &str) -> Option<zeroize::Zeroizing<String>>> =
        if env.ssh.is_none() && std::io::stdin().is_terminal() && std::io::stderr().is_terminal() { Some(&ask_sudo) } else { None };
    let installed = crate::install::run_with_probe_and_sudo(
        &ssh,
        &home,
        &args,
        env.exe_dir.as_deref(),
        &mut |key| crate::remote::ask_on_terminal(&label, key),
        &mut azul_crypto::rng::OsRng,
        &mut |event| {
            let _ = writeln!(err, "{}", event.line());
        },
        &mut report,
        probe,
        prompt_sudo,
    )?;
    let text = String::from_utf8_lossy(&report).into_owned();
    // Only now is it known what the server is called, and so whether it is in a network already.
    // The server says it itself when another computer of yours put it into a network that this one does not know.
    let mesh_request = match network::of_install(&ssh, &home, &installed.name, mesh_request) {
        Ok(request) => request,
        Err(failure) => {
            say(out, crate::mesh::without_next(&text))?;
            return Err(failure);
        }
    };
    // The network says what comes next, so the line of the install itself is left out.
    say(out, if mesh_request.network.is_some() { crate::mesh::without_next(&text) } else { &text })?;
    // Before the server is put into the network here: another computer may have put more servers in, or this very one.
    let joins = match &mesh_request.network {
        Some(network) => Some((network, crate::serverlist::catch_up(&ssh, &home, network, About::Servers(&[&installed.name]), out, err)?)),
        None => None,
    };
    crate::mesh::after_install(&home, &mesh_request, &installed.name, installed.certificate_words(), out)?;
    let Some((network, caught)) = joins else {
        // It may have another key, address, port or place than before.
        let mut status = exit::OK;
        for name in machines::networks_of(&home, &installed.name)? {
            let done = crate::serverlist::renew(&ssh, &home, &name, &installed.name, env.resolve.unwrap_or(crate::mesh::system_resolve), env.now, &mut azul_crypto::rng::OsRng, out, err);
            match &done {
                Renewed::Same => {}
                Renewed::Signed(published) => {
                    say(out, &published.line())?;
                    if !published.failed.is_empty() {
                        status = exit::TRY_LATER;
                    }
                }
                Renewed::NotSigned(failure) => {
                    status = failure.exit;
                    let _ = writeln!(err, "azproxy: the server list of {name} was not signed: {}", failure.message);
                }
            }
        }
        accounts_go_on(env, &home, out, err);
        return Ok(status);
    };
    crate::acme_change::stays(&home, &installed.name)?;
    // The list first: a server that has a site and no list yet takes itself for the only one and starts an app beside its files.
    let changed = network_changed(&home, &ssh, env, network, caught, Leavers::NOBODY, &mesh_request.dns, token.as_ref(), out, err)?;
    if crate::serverlist::undelivered(&home, network).contains(&installed.name) {
        say(out, &format!("the sites of {network} are not brought to {}: it has not taken the list\nNext: run the same install command again\n", installed.name))?;
        return Ok(if changed == exit::OK { exit::TRY_LATER } else { changed });
    }
    let brought = bring_sites(&home, &ssh, env, network, &installed.name, out, err)?;
    accounts_go_on(env, &home, out, err);
    Ok(if brought == exit::OK { changed } else { brought })
}

/// Where the calls to Cloudflare go: the real API, or the loopback base that [`Env::cloudflare_api`] names.
#[cfg(feature = "install")]
fn cloudflare_endpoints(env: &Env) -> azworkspace_core::cloudflare::Endpoints {
    match env.cloudflare_api.as_deref() {
        Some(base) => azworkspace_core::cloudflare::Endpoints::local(base),
        None => azworkspace_core::cloudflare::Endpoints::production(),
    }
}

/// The token of the DNS host from `--token -`: read from the standard input once, at the start of the command, before anything is
/// changed. Only `-` is taken, so a token never stands in the arguments, and it is never put into the environment of another program.
#[cfg(feature = "install")]
fn dns_token(parsed: &Parsed, env: &Env) -> Result<Option<azworkspace_core::stalwart_plan::Secret>, Failure> {
    let Some(value) = parsed.value("token") else { return Ok(None) };
    if value != "-" {
        return Err(Failure::usage("--token takes - only: the token comes on the standard input, --token - < FILE"));
    }
    let read = env.stdin.as_ref().ok_or_else(|| Failure::usage("--token -: this program has no standard input to read"))?;
    let bytes = read.read(crate::steer::TOKEN_MAX + 1).map_err(|error| Failure::io("the standard input", &error))?;
    crate::steer::read_token(bytes).map(Some)
}

/// The sites of `network` on its new server `new` (`install --network`): a site that follows a link is followed there too, a site that
/// was put on the servers as a file gets the build of this computer when that build is the live version, in the same mode, and a site
/// whose certificate the authority gave the network gets it there too. One line for each site.
#[cfg(feature = "install")]
#[allow(clippy::too_many_arguments)]
fn bring_sites(home: &Home, ssh: &CliSsh, env: &Env, network: &str, new: &str, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    use crate::bring::Step;
    let mut listing = sitelist::listing(ssh, home, &sitelist::Scope::Network(network.to_string()), None, env.now)?;
    let mut whole = End::Done;
    for (host, why) in leave_out_gone(home, &mut listing, network, new) {
        say(out, &format!("{host}: not brought to {new}: {}\n", why.words(&host, network)))?;
        whole = whole.and(why.end());
    }
    let limits = Limits::default();
    let build = |kept_for: &str| -> Option<crate::bring::Build> {
        let file = home.build_file(kept_for);
        if !file.is_file() {
            return None;
        }
        match look_at(&file.display().to_string(), &limits).ok()? {
            Subject::File(opened) => Some(crate::bring::Build { file, root: azlin_sdt::text::hex(&opened.build_id), hosts: opened.meta.site.hosts.clone() }),
            Subject::Folder(..) => None,
        }
    };
    let hosts = listing.hosts();
    let kept = |host: &str| crate::bring::build_for(host, &hosts, &build);
    let deploy = help::find("deploy").ok_or_else(|| Failure::usage("deploy is no command of this program"))?;
    // The certificates come after all the sites: one with several names is proven by the sites of all of them.
    let mut orders: Vec<(String, String)> = Vec::new();
    let approved = |host: &str| crate::approval::remembered(home, host);
    for (server, why) in crate::bring::unread(&listing, new) {
        say(out, &format!("{server} did not say which sites it has, so one that only {server} has is not brought to {new}: {why}\n"))?;
        whole = whole.and(End::NotKnown);
    }
    let own = home.owner_keys(false).ok().map(|keys| keys.publisher());
    let ours = |host: &str, publisher: &[u8; 32]| crate::approval::is_ours(publisher, own.as_ref(), approved(host).as_ref());
    let spreads = tell_listing(env, home, &listing, network, new, own.as_ref(), err);
    for step in crate::bring::plan(&listing, new, &kept, &|host| approved(host).map(|build| crate::approval::word_of(&build)), &ours, &|host| spreads.iter().any(|told| told == host)) {
        // What the commands inside say goes to the error output only when the step fails.
        let mut quiet: Vec<u8> = Vec::new();
        let scoped = args::parse(deploy, &["--proxy".to_string(), new.to_string()])?;
        let aims = aims_of("install", &scoped, home)?;
        let approval = match approved(step.host()).filter(|_| !matches!(step, Step::Skip { .. } | Step::Wait { .. })) {
            Some(build) => send_records_each(&scoped, env, &aims, home, &[Body::Approval { host: step.host().to_string(), build: Some(build) }], false, &mut quiet, err).and_then(|answers| all_or_failure(&answers)),
            None => Ok(()),
        };
        // A paused site is paused on the new server before it has a version or a link, also when the owner puts it there by hand later.
        let hushed = bring_pause(home, ssh, env, network, new, step.host(), &listing);
        let done: Result<String, Failure> = match (&step, approval, hushed) {
            // without its approval the new server would take any version
            (_, Err(failure), _) => Err(Failure { message: format!("{new} did not take the approval of its versions: {}", failure.message), ..failure }),
            (_, Ok(()), Err(failure)) => Err(failure),
            (Step::Have { host, version, .. }, Ok(()), Ok(())) => Ok(format!("{host}: version {version} is live on {new} already")),
            (Step::Skip { host, why }, Ok(()), Ok(())) => {
                whole = whole.and(why.end());
                Ok(format!("{host}: not brought to {new}: {}", why.words(host, network)))
            }
            (Step::Wait { host, version, from, acme, address }, Ok(()), Ok(())) => {
                // Not there yet, and neither is its certificate, which comes the same way.
                whole = whole.and(End::NotKnown);
                let certificate = if *acme { " with its certificate" } else { "" };
                let database = match address {
                    crate::bring::Address::There => format!(". Its app waits there for the address of its database: {}", crate::app_database::advice(host, &format!(" --proxy {new}"))),
                    crate::bring::Address::NotSaid | crate::bring::Address::Nowhere => String::new(),
                };
                // A site that only some visitors may see shows nothing there before the settings name the new server.
                bring_settings(home, ssh, env, network, from, new, host, err)
                    .map(|end| {
                        whole = whole.and(end);
                        format!("{host}: {new} takes version {version} from {from} by itself{certificate}, within minutes{database}")
                    })
                    .map_err(|failure| Failure { message: format!("it takes the site from {from} by itself and shows nothing of it before the settings that say who may see it are there: {}", failure.message), ..failure })
            }
            (Step::Follow { host, link, from }, Ok(()), Ok(())) => bring_settings(home, ssh, env, network, from, new, host, err)
                .and_then(|end| {
                    whole = whole.and(end);
                    connect::link_bundle(link)
                })
                .and_then(|bundle| follow_proxy(new, Some(host), &bundle, env, &mut quiet, err))
                .map(|()| format!("{host}: {new} follows the link that {from} follows")),
            (Step::Push { host, file, version, from, staged, shares, put, .. }, Ok(()), Ok(())) => {
                let given = bring_settings(home, ssh, env, network, from, new, host, err).map(|end| whole = whole.and(end));
                // The keys come after the site: a server takes none for a site that it does not have. One that misses them serves the site all the same.
                // A control key that cannot be read is said before the file goes over, not after it.
                let keys = given.and_then(|()| if *staged { control_keys(home, err).map(Some) } else { Ok(None) });
                let pushed = keys.and_then(|keys| {
                    push_proxy(new, Some(host), &file.display().to_string(), &limits, &[], *put, env, &mut quiet, err)?;
                    let Some(keys) = keys else { return Ok(false) };
                    // The site is there either way: what is left is a line of its own.
                    let answers = stage_site(env, home, &keys, &aims, host, err);
                    outcome::say_troubles(&answers, err);
                    whole = whole.and(answers.end());
                    Ok(answers.all_done().is_some())
                });
                if pushed.is_ok() {
                    whole = whole.and(match crate::deploykey::owner::give(ssh, home, std::slice::from_ref(from), new, host, env.now, &mut azul_crypto::rng::OsRng, err) {
                        Ok(crate::deploykey::owner::Given::NoKeys) => End::Done,
                        Ok(crate::deploykey::owner::Given::Told(answers)) => {
                            outcome::say_troubles(&answers, err);
                            answers.end()
                        }
                        Err(failure) => {
                            say(out, &format!("{host}: {new} did not get the deploy keys, so no version comes to it by one: {}\n", failure.message))?;
                            outcome::failed::<()>(&failure).end()
                        }
                    });
                }
                let keeps_back = crate::app_database::keeps_back(&String::from_utf8_lossy(&quiet));
                pushed.and_then(|held_back| {
                    if keeps_back {
                        let first = match crate::bring::address_in(&listing, new, host) {
                            crate::bring::Address::There | crate::bring::Address::Nowhere => format!("{new} does not have the database address of the site: {}, and then", crate::app_database::advice(host, &format!(" --proxy {new}"))),
                            crate::bring::Address::NotSaid => "not every server said whether it has a database address for the site: when all of them answer:".to_string(),
                        };
                        return Err(Failure::new(exit::REFUSED, crate::app_database::NEEDS_ONE, format!("version {version} is on {new} and stays a preview, because {first} azproxy deploy --percent 100 --site {host} --version {version} --network {network}")));
                    }
                    let shared = shares.as_ref().map_or_else(String::new, |with| format!("; its certificate comes with the one of {with}"));
                    let mode = match (*staged, held_back) {
                        (true, true) => ", in the mode staged",
                        (true, false) => ", and it does not hold new versions back there: the line above says why",
                        (false, _) => "",
                    };
                    Ok(format!("{host}: version {version} is on {new}, as on {from}{mode}{shared}"))
                })
            }
        };
        match done {
            Ok(line) => {
                say(out, &format!("{line}\n"))?;
                match crate::bring::certificate_of(&step, &listing, new) {
                    crate::bring::Certificate::Nothing => {}
                    crate::bring::Certificate::Order { host, from } => orders.push((host, from)),
                    crate::bring::Certificate::Ask { host, from, others } => {
                        let command = bring_words(home, network, &host)?.join(" ");
                        say(out, &format!("{host}: no certificate was ordered for {new}: {from} says that it renews one, and {} does not say so. When it is right: azproxy cert {command}\n", others.join(", ")))?;
                        // The site is there and has no certificate that a browser takes: the install is not done.
                        whole = whole.and(End::NotDone);
                    }
                }
            }
            Err(failure) => {
                let _ = err.write_all(&quiet);
                say(out, &format!("{}: not brought to {new}: {}\n", step.host(), failure.message))?;
                // A server without the app runner takes no wasix site: a member of the network may be such a server, so that
                // line is no failure of the install.
                if failure.code != crate::push::NO_RUNNER {
                    whole = whole.and(outcome::failed::<()>(&failure).end());
                }
            }
        }
    }
    let ordered = bring_certificates(&orders, new, &|host, from, quiet, err| bring_certificate(home, env, network, host, from, quiet, err), out, err)?;
    Ok(whole.and(ordered).code())
}

/// The sign-in settings of the site go to `new` before anything of it does; the end says whether `from` knows of the new one.
#[cfg(feature = "install")]
#[allow(clippy::too_many_arguments)]
fn bring_settings(home: &Home, ssh: &CliSsh, env: &Env, network: &str, from: &str, new: &str, host: &str, err: &mut dyn Write) -> Result<End, Failure> {
    match crate::visitor::owner::give(ssh, home, &[from.to_string()], new, host, env.now, &mut azul_crypto::rng::OsRng, err)? {
        crate::visitor::owner::Given::NoSettings { silent } if silent.is_empty() => Ok(End::Done),
        // It had the site a moment ago, and may have settings for it.
        crate::visitor::owner::Given::NoSettings { silent } => Err(Failure { exit: exit::TRY_LATER, ..crate::visitor::known::unsure(host, &silent, &[], &format!("--network {network}")) }),
        crate::visitor::owner::Given::Has { others, .. } => {
            outcome::say_troubles(&others, err);
            Ok(others.end())
        }
    }
}

/// The first row that is not done, as the failure of a command that has one server.
#[cfg(feature = "install")]
fn all_or_failure(answers: &Answers<()>) -> Result<(), Failure> {
    answers.rows().iter().try_for_each(|(_, answer)| outcome::one(answer.clone()))
}

/// What this computer said last about a pause of the site goes to `new` before anything of it does ([`crate::pause::to_bring`]).
#[cfg(feature = "install")]
fn bring_pause(home: &Home, ssh: &CliSsh, env: &Env, network: &str, new: &str, host: &str, listing: &sitelist::Listing) -> Result<(), Failure> {
    let says = listing.proxies.iter().find(|proxy| proxy.sites.as_ref().is_ok_and(|sites| sites.iter().any(|site| site.host == host && site.paused.is_some()))).map(|proxy| proxy.proxy.as_str());
    let Some(paused) = crate::pause::to_bring(crate::pause::last(home, network, host).as_ref(), says, network, host)? else { return Ok(()) };
    let answers = crate::pause::tell(ssh, home, network, host, paused, &[new.to_string()], env.now, &mut azul_crypto::rng::OsRng)?;
    all_or_failure(&answers).map_err(|failure| Failure::new(failure.exit, "pause-not-given", format!("{new} did not take the word whether {host} is paused, so the site does not go there: {}", failure.message)))
}

/// Takes the sites out of `listing` that the owner took away from `network`. A server that was off, or that a stranger took over, shows them still:
/// they must not come to the new server, nor back to the others. Each with the reason.
#[cfg(feature = "install")]
fn leave_out_gone(home: &Home, listing: &mut sitelist::Listing, network: &str, new: &str) -> Vec<(String, crate::bring::Skipped)> {
    use crate::bring::Skipped;
    let mut left: Vec<(String, Skipped)> = Vec::new();
    for proxy in listing.proxies.iter_mut().filter(|proxy| proxy.proxy != new) {
        let name = &proxy.proxy;
        // a network whose note says that the site is there, or cannot be read
        let other = |host: &str| machines::networks_shown(home, name).into_iter().filter(|other| other != network).find(|other| crate::netsite::last(home, other, host).map_or(true, |last| last.is_some_and(|text| !text.gone)));
        let Ok(sites) = proxy.sites.as_mut() else { continue };
        sites.retain(|site| {
            let host = &site.host;
            let why = match crate::netsite::last(home, network, host) {
                Ok(Some(text)) if text.gone => Skipped::TakenAway { from: name.clone(), other: other(host) },
                Ok(Some(_) | None) => return true,
                Err(failure) => Skipped::NoteUnread { why: failure.message },
            };
            left.push((host.clone(), why));
            false
        });
    }
    left
}

/// Signs the sites of `listing` that the servers of `network` do not know as sites of the network (they were put there by an earlier azproxy).
/// A server that joins takes them from the others then. Only sites that this computer deployed to `network` ([`folders::of_network`]) and whose
/// publisher is the key of this computer (`own`), or the one that it approved: what a server says about its sites and their publishers is not signed,
/// and a site that the owner gave to one server stays there. The mode is the one that this computer noted. Returns the hosts that the servers know.
#[cfg(feature = "install")]
fn tell_listing(env: &Env, home: &Home, listing: &sitelist::Listing, network: &str, new: &str, own: Option<&[u8; 32]>, err: &mut dyn Write) -> Vec<String> {
    let mut known: Vec<String> = Vec::new();
    let Ok(members) = home.network(network).map(|network| network.members) else { return known };
    let ours = match folders::of_network(home, network).and_then(|ours| Ok((ours, crate::serverlist::list_of(home, network)?))) {
        Ok(ours) => ours,
        Err(failure) => {
            let _ = writeln!(err, "azproxy: {new} does not take the sites of {network} by itself: {}", failure.message);
            return known;
        }
    };
    let (ours, list) = ours;
    for site in listing.proxies.iter().filter(|proxy| proxy.proxy != new).filter_map(|proxy| proxy.sites.as_ref().ok()).flatten() {
        if site.live.is_none() || site.follows.is_some() || known.contains(&site.host) {
            continue;
        }
        let bound = ours.iter().find(|one| one.host == site.host);
        let there = match crate::netsite::last(home, network, &site.host) {
            Ok(None) => false,
            Ok(Some(text)) if !text.gone => true,
            // [`leave_out_gone`] left them out, and said why
            Ok(Some(_)) | Err(_) => continue,
        };
        let approval = crate::approval::remembered(home, &site.host);
        let publisher = site.publisher.as_deref().and_then(azlin_sdt::text::unhex::<32>);
        let Some(publisher) = publisher.filter(|key| crate::approval::is_ours(key, own, approval.as_ref())) else { continue };
        if there {
            known.push(site.host.clone());
            continue;
        }
        let Some(bound) = bound else { continue };
        let text = crate::netsite::NetworkSite {
            network: network.to_string(),
            origin: list.origin,
            list: list.serial,
            host: site.host.clone(),
            publisher,
            mode: match bound.staging {
                folders::Staging::Staged => crate::plan::Mode::Staged,
                // nothing was noted: a server that says staged is believed, for a version that waits harms nobody
                folders::Staging::New if site.mode == "staged" => crate::plan::Mode::Staged,
                folders::Staging::New | folders::Staging::Auto => crate::plan::Mode::Auto,
            },
            closed: crate::visitor::known::asks_for_sign_in(home, &site.host),
            approval,
            start: None,
            gone: false,
            issued: env.now,
        };
        if say_site(env, home, &text, &members, err) == Spread::ByTheServers {
            known.push(site.host.clone());
        }
    }
    known
}

/// What orders the certificate of a host for the servers of a network, or a stand-in in a test: the host, a server that has it, and the two
/// outputs.
#[cfg(feature = "install")]
type BringOrder<'a> = &'a dyn Fn(&str, &str, &mut dyn Write, &mut dyn Write) -> Result<String, Failure>;

/// The certificates of the sites that were brought to `new`, one after the other: a line for each, and how all of them ended.
#[cfg(feature = "install")]
fn bring_certificates(orders: &[(String, String)], new: &str, order: BringOrder<'_>, out: &mut dyn Write, err: &mut dyn Write) -> Result<End, Failure> {
    let mut whole = End::Done;
    for (host, from) in orders {
        let mut quiet: Vec<u8> = Vec::new();
        match order(host, from, &mut quiet, err) {
            Ok(line) => say(out, &format!("{line}\n"))?,
            Err(failure) => {
                let _ = err.write_all(&quiet);
                say(out, &format!("{host}: its certificate was not brought to {new}: {}\n", failure.message))?;
                whole = whole.and(outcome::failed::<()>(&failure).end());
            }
        }
    }
    Ok(whole)
}

/// The words after `azproxy cert` that order the certificate of `host` for `network`: with `--staging` when this computer has only an account at
/// the staging service for it.
#[cfg(feature = "install")]
fn bring_words(home: &Home, network: &str, host: &str) -> Result<Vec<String>, Failure> {
    let mut words = vec![host.to_string(), "--acme".to_string(), "--network".to_string(), network.to_string(), "--accept-terms".to_string()];
    let id = network_holder(home, network)?.scope;
    if !acme::account_file(home, &id, acme::LETS_ENCRYPT)?.is_file() && acme::account_file(home, &id, acme::LETS_ENCRYPT_STAGING)?.is_file() {
        words.push("--staging".to_string());
    }
    Ok(words)
}

/// The certificate that the authority gave `network` for `host`, on every server of it: the command that the person would type. It reads the
/// proof and the names from the servers that have them.
#[cfg(feature = "install")]
fn bring_certificate(home: &Home, env: &Env, network: &str, host: &str, from: &str, out: &mut dyn Write, err: &mut dyn Write) -> Result<String, Failure> {
    // The account of the network on this computer is the one whose terms were accepted when it was made.
    let id = network_holder(home, network)?.scope;
    if !acme::account_file(home, &id, acme::LETS_ENCRYPT)?.is_file() && !acme::account_file(home, &id, acme::LETS_ENCRYPT_STAGING)?.is_file() {
        return Err(Failure::new(exit::FAILED, "acme", format!("the certificate of {from} comes from an authority account that is not on this computer: azproxy cert {host} --acme --network {network}")));
    }
    let words = bring_words(home, network, host)?;
    let cert = help::find("cert").ok_or_else(|| Failure::usage("cert is no command of this program"))?;
    match cert_acme_command(&args::parse(cert, &words)?, env, out, err)? {
        exit::OK => Ok(format!("{host}: every server of {network} has its certificate")),
        status => Err(Failure::new(status, "acme", format!("not every server of {network} has it yet: azproxy cert {}", words.join(" ")))),
    }
}

/// A line for each app of `network` that was built on this computer and keeps files, which may be on `server`, and one for each of its
/// secrets: `server`, which is out now, knows them.
#[cfg(feature = "install")]
fn secrets_left(home: &Home, network: &str, server: &str) -> String {
    let mut text = String::new();
    for binding in folders::of_network(home, network).unwrap_or_default() {
        let Ok(Subject::File(opened)) = look_at(&home.build_file(&binding.host).display().to_string(), &Limits::default()) else { continue };
        let Some(run) = opened.meta.run.as_ref() else { continue };
        if run.mounts.iter().any(|mount| matches!(mount.source, azlin_sdt::sitemeta_run::MountSource::Persist { .. })) {
            text.push_str(&format!("When {} ran on {server}: bring its files to another server, then azproxy set --site {} --runs-on SERVER --network {network}\n", binding.host, binding.host));
        }
        for name in run.secrets.clone() {
            text.push_str(&format!("Next: azproxy set --site {} --secret {name} --network {network}   ({server} knows the secret the app had; a new one makes it good for nothing, and visitors log in again)\n", binding.host));
        }
    }
    text
}

/// After a server joined or left `network`: the signed proxy list goes to every server of it and to the ones in `left`, and the DNS line says which addresses the
/// name of the network has to have. `caught` is what the servers said before the change.
#[cfg(feature = "install")]
#[allow(clippy::too_many_arguments)]
fn network_changed(home: &Home, ssh: &dyn azworkspace_core::ssh::SshTransport, env: &Env, network: &str, caught: CaughtUp, left: Leavers<'_>, dns: &crate::steer::DnsAsk, token: Option<&azworkspace_core::stalwart_plan::Secret>, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let members = home.network(network)?;
    let resolve = env.resolve.unwrap_or(crate::mesh::system_resolve);
    let published = crate::serverlist::publish_change(ssh, home, &members, caught, left, resolve, env.now, &mut azul_crypto::rng::OsRng, out, err)?;
    let list = published.as_ref().map(|done| &done.list).filter(|list| !list.members.is_empty());
    let transport = azdrive_cli::transport::UreqTransport::new();
    let mut write = |name: &str, wanted: &[(std::net::IpAddr, String)]| -> Result<String, Failure> {
        let token = token.cloned().ok_or_else(|| Failure::usage("--token -: no token"))?;
        crate::steer::write_records(&transport, cloudflare_endpoints(env), token, name, wanted).map(|wrote| wrote.line())
    };
    let writer: Option<crate::steer::Writer<'_>> = if token.is_some() { Some(&mut write) } else { None };
    crate::steer::after_change(home, network, list, dns, writer, out).map_err(|failure| if token.is_some() { Failure::new(failure.exit, NO_DNS, failure.message) } else { failure })?;
    // Nobody has the new list, and this computer can give it to nobody either.
    if let Some(first) = published.as_ref().filter(|_| members.members.is_empty()).and_then(|done| done.others.first()) {
        // drop: a reader that went away ends no command that is under way
        let _ = writeln!(err, "azproxy: this computer has no login for the servers that stay in {network}, so they do not know of the change\nNext: azproxy install USER@SERVER --name {first} --network {network}   (it gives {first} the list, and the others have it from there)");
    }
    Ok(if published.is_some_and(|done| !done.failed.is_empty()) { exit::TRY_LATER } else { exit::OK })
}

/// `azproxy network ...`: without words the overview, else [`network::command`].
#[cfg(feature = "install")]
fn network_command(parsed: &Parsed, env: &Env, ask: &mut dyn FnMut(&str) -> bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    if parsed.positionals.is_empty() {
        return network_overview(&CliSsh::of(env), parsed, env, out);
    }
    network::command(parsed, env, ask, out, err)
}

/// What is open of a change of an ACME account; empty when nothing is.
#[cfg(feature = "install")]
fn acme_open_text(open: &[String]) -> String {
    if open.is_empty() {
        return String::new();
    }
    format!("{}\n  Next: azproxy acme go-on\n", open.join("\n"))
}

/// `azproxy network`: every network with its servers, and whether each one answers ([`crate::network_overview`]). Exit status 75 when one does not.
#[cfg(feature = "install")]
fn network_overview(ssh: &dyn azworkspace_core::ssh::SshTransport, parsed: &Parsed, env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    use crate::network_overview::{Overview, Reach};
    let home = home_of(env)?;
    let listing = sitelist::listing_of(ssh, &home, &home.names(), None);
    let shown = Overview::of(&home, &listing, &|name| networks::without_login(&home, &home.network(name)?));
    let open = account::open_lines(&home);
    if parsed.has("json") {
        let mut value = shown.to_json();
        value["acme_open"] = serde_json::json!(open);
        say(out, &crate::json::pretty(&value))?;
    } else {
        say(out, &format!("{}{}", acme_open_text(&open), shown.text()))?;
    }
    Ok(match shown.reach() {
        Reach::All => exit::OK,
        Reach::NotAll => exit::TRY_LATER,
    })
}

#[cfg(not(feature = "install"))]
fn network_command(_parsed: &Parsed, _env: &Env, _ask: &mut dyn FnMut(&str) -> bool, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

#[cfg(not(feature = "install"))]
fn install_command(_parsed: &Parsed, _env: &Env, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

/// What the proxy of a connect is tied to: the key that `--publisher` names, none with `--no-pin`, else the owner key of this
/// computer (made when there is none, as `package` makes it).
fn pinned_publisher(parsed: &Parsed, env: &Env, err: &mut dyn Write) -> Result<Option<[u8; 32]>, Failure> {
    match (parsed.has("no-pin"), parsed.value("publisher")) {
        (false, None) => {
            let owner = home_of(env)?.owner_keys(true)?;
            for note in &owner.notes {
                let _ = writeln!(err, "azproxy: {note}");
            }
            Ok(Some(owner.publisher()))
        }
        (false, Some(text)) => Ok(Some(connect::parse_publisher(text)?)),
        (true, _) => {
            let _ = writeln!(err, "azproxy: no key is pinned: the proxy takes the key that signed the first file it sees, and refuses a file that another key signed after that");
            Ok(None)
        }
    }
}

fn connect_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let place_file = parsed.positionals.first().ok_or_else(|| Failure::usage("connect: the place file is needed. Try: azproxy help connect"))?;
    if parsed.has("no-pin") && parsed.has("publisher") {
        return Err(Failure::usage("connect: give --publisher KEY or --no-pin, not both"));
    }
    if let Some(text) = parsed.value("publisher") {
        connect::parse_publisher(text)?;
    }
    match (parsed.value("proxy"), parsed.value("root")) {
        (Some(_), Some(_)) => Err(Failure::usage("connect: give --proxy or --root, not both")),
        (None, None) => Err(Failure::usage("connect: say which proxy: --proxy NAME (installed from this computer) or --root DIR (running on this computer)")),
        (None, Some(root)) => {
            let proxy = Store::open(Path::new(root))?;
            let store = pick_site(&proxy, parsed.value("site"), true, &Limits::default())?;
            let publisher = pinned_publisher(parsed, env, err)?;
            let bundle = prepare(Path::new(place_file), &store.drive_file(), env.now, publisher)?;
            connect_local(&store, &bundle)?;
            say(out, &format!("connected {} to {}\nNext: azproxy serve --root {}\n", store.root().display(), connect::summary(&bundle.place), proxy.base_root().display()))?;
            Ok(exit::OK)
        }
        (Some(name), None) => {
            let publisher = pinned_publisher(parsed, env, err)?;
            connect_proxy(name, parsed.value("site"), Path::new(place_file), publisher, env, out, err)
        }
    }
}

#[cfg(feature = "install")]
fn connect_proxy(name: &str, site: Option<&str>, place_file: &Path, publisher: Option<[u8; 32]>, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let home = home_of(env)?;
    // The drive file of a link lands in the folder of the site: the script names it with the site it picks.
    let instance = home.record(name)?.server()?;
    let bundle = prepare(place_file, &connect::server_drive_file(&instance, site)?, env.now, publisher)?;
    let ssh = CliSsh::of(env);
    connect::connect_remote(&ssh, &home, name, site, &bundle, &mut azul_crypto::rng::OsRng, out, err)?;
    Ok(exit::OK)
}

#[cfg(not(feature = "install"))]
fn connect_proxy(_name: &str, _site: Option<&str>, _place_file: &Path, _publisher: Option<[u8; 32]>, _env: &Env, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

fn follow_command(parsed: &Parsed, env: &Env, ask: &mut dyn FnMut(&str) -> bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    follow_link("follow", parsed, env, ask, out, err)
}

/// `follow LINK` and `deploy LINK`: the same, said in the words of the verb that was typed.
fn follow_link(verb: &str, parsed: &Parsed, env: &Env, ask: &mut dyn FnMut(&str) -> bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let said = uploads::Said::of(verb, parsed)?;
    let text = parsed.positionals.first().ok_or_else(|| Failure::usage(format!("{verb}: the link is needed, the whole link with the part after the #. Try: azproxy help {verb}")))?;
    let bundle = connect::link_bundle(text).map_err(|mut failure| {
        if let Some(rest) = failure.message.strip_prefix("follow: ") {
            failure.message = format!("{verb}: {rest}");
        }
        failure
    })?;
    if let Some(network) = parsed.value("network") {
        if parsed.value("proxy").is_some() || parsed.value("root").is_some() {
            return Err(Failure::usage(format!("{verb}: give --proxy, --network or --root, only one of them")));
        }
        let host = site_of(verb, parsed)?;
        let word = word_of_link(verb, parsed, env, host, &said, ask, err)?;
        return follow_network(network, host, &bundle, word, env, out, err);
    }
    match (parsed.value("proxy"), parsed.value("root")) {
        (Some(_), Some(_)) => Err(Failure::usage(format!("{verb}: give --proxy or --root, not both"))),
        (None, None) => Err(Failure::usage(format!("{verb}: say which proxy: --proxy NAME (installed from this computer) or --root DIR (running on this computer)"))),
        (None, Some(root)) => {
            let proxy = Store::open(Path::new(root))?;
            let store = pick_site(&proxy, parsed.value("site"), true, &Limits::default())?;
            if let Some(host) = store.site_name() {
                if let Some((word, words)) = word_of_link(verb, parsed, env, &host, &said, ask, err)? {
                    uploads::note_here(&proxy, env, &host, &word.chosen)?;
                    say(out, &words)?;
                }
            }
            connect_local(&store, &bundle)?;
            say(out, &format!("connected {} to {}\nNext: azproxy serve --root {}\n", store.root().display(), connect::summary(&bundle.place), proxy.base_root().display()))?;
            Ok(exit::OK)
        }
        (Some(name), None) => {
            if let Some(host) = parsed.value("site") {
                if let Some((word, words)) = word_of_link(verb, parsed, env, host, &said, ask, err)? {
                    give_note(env, host, &word)?;
                    say(out, &words)?;
                }
            }
            on_one(env, name, err, &mut |err| follow_proxy(name, parsed.value("site"), &bundle, env, out, err))
        }
    }
}

/// A step for one server, as a row: the trouble is a line on `err`, and the status is the one of the row. A name that this computer has no record
/// of is no server that was asked. Every such step goes over ssh, so a program without that part says this first.
fn on_one(env: &Env, name: &str, err: &mut dyn Write, step: &mut dyn FnMut(&mut dyn Write) -> Result<(), Failure>) -> Result<i32, Failure> {
    need_ssh()?;
    home_of(env)?.record(name)?;
    let answers = Answers::ask(&[name], |_| outcome::of(step(err)));
    outcome::say_troubles(&answers, err);
    env.heard.note(&answers);
    Ok(answers.end().code())
}

/// The word of the owner about what a server has of the site from the network before, asked before any server looks at the link: the app behind it would begin with a
/// new key. Nobody knows here what lies behind the link, so a server that does not answer stops the first version whatever it is.
fn word_of_link(verb: &str, parsed: &Parsed, env: &Env, host: &str, said: &uploads::Said, ask: &mut dyn FnMut(&str) -> bool, err: &mut dyn Write) -> Result<Option<(uploads::Word, String)>, Failure> {
    let (listing, _, _) = site_listing(parsed, env, Some(host))?;
    let again = format!("azproxy {verb} LINK --site {host}{}", scope_words(parsed));
    let question = uploads::Question { listing: &listing, host, said, noted: &[], app: uploads::App::NotKnown, again: &again };
    if parsed.value("root").is_some() {
        // A server has no notes of the owner's computer.
        let word = uploads::decide(&question, ask, err)?;
        return Ok(word.map(|word| (word.clone(), uploads::who_knows(&listing, host, &word))));
    }
    word_before(&home_of(env)?, parsed.value("network"), question, ask, err)
}

#[cfg(feature = "install")]
fn give_note(env: &Env, host: &str, word: &uploads::Word) -> Result<(), Failure> {
    uploads::give_note(&CliSsh::of(env), &home_of(env)?, host, word)
}

#[cfg(not(feature = "install"))]
fn give_note(_env: &Env, _host: &str, _word: &uploads::Word) -> Result<(), Failure> {
    Err(no_ssh())
}

/// The text that says that a site behind a link is one of the network. A server that joins later hears of the site by it, and that it is gone when the owner
/// takes it away.
#[cfg(feature = "install")]
fn site_of_link(env: &Env, home: &Home, network: &str, host: &str, bundle: &connect::Bundle, word: Option<&uploads::Word>) -> Result<crate::netsite::NetworkSite, Failure> {
    let publisher = bundle.place.publisher.ok_or_else(|| Failure::usage("follow: the link names no publisher"))?;
    let list = crate::serverlist::list_of(home, network)?;
    let last = crate::netsite::last(home, network, host)?.filter(|site| !site.gone);
    let start = match word {
        Some(word) => Some(uploads::start(home, &word.chosen)?),
        None => last.as_ref().and_then(|site| site.start.clone()),
    };
    Ok(crate::netsite::NetworkSite {
        network: network.to_string(),
        origin: list.origin,
        list: list.serial,
        host: host.to_string(),
        publisher,
        mode: last.map_or(crate::plan::Mode::Auto, |site| site.mode),
        closed: crate::netsite::stays_closed(home, network, host),
        approval: crate::approval::remembered(home, host),
        start,
        gone: false,
        issued: env.now,
    })
}

/// Ties every proxy of the network to the link, one after the other. The word about the files from before goes to them first.
#[cfg(feature = "install")]
fn follow_network(network: &str, site: &str, bundle: &connect::Bundle, word: Option<(uploads::Word, String)>, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let home = home_of(env)?;
    let net = networks::members_of(&home, network)?;
    let text = site_of_link(env, &home, network, site, bundle, word.as_ref().map(|(word, _)| word))?;
    if let Some((word, words)) = &word {
        uploads::give_signed(&CliSsh::of(env), &home, env, &text, word, &net.members, err)?;
        say(out, words)?;
    }
    let answers = networks::for_each(&net.members, out, err, &mut |name, out, err| outcome::of(follow_proxy(name, Some(site), bundle, env, out, err)));
    let took: Vec<String> = answers.split().done.into_iter().map(|(name, ())| name.to_string()).collect();
    if !took.is_empty() {
        // drop: say_site wrote every server that did not take it, and why, on `err`
        let _ = say_site(env, &home, &text, &took, err);
    }
    say_rows(&answers, network, "proxies followed the link", out, err)?;
    env.heard.note(&answers);
    Ok(answers.end().code())
}

#[cfg(not(feature = "install"))]
fn follow_network(network: &str, site: &str, bundle: &connect::Bundle, _word: Option<(uploads::Word, String)>, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    need_ssh()?;
    let net = networks::members_of(&home_of(env)?, network)?;
    let answers = networks::for_each(&net.members, out, err, &mut |name, out, err| outcome::of(follow_proxy(name, Some(site), bundle, env, out, err)));
    say_rows(&answers, network, "proxies followed the link", out, err)?;
    env.heard.note(&answers);
    Ok(answers.end().code())
}

#[cfg(feature = "install")]
fn follow_proxy(name: &str, site: Option<&str>, bundle: &connect::Bundle, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<(), Failure> {
    let home = home_of(env)?;
    let ssh = CliSsh::of(env);
    connect::connect_remote(&ssh, &home, name, site, bundle, &mut azul_crypto::rng::OsRng, out, err).map(|_place| ())
}

#[cfg(not(feature = "install"))]
fn follow_proxy(_name: &str, _site: Option<&str>, _bundle: &connect::Bundle, _env: &Env, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<(), Failure> {
    Err(no_ssh())
}

#[cfg(feature = "install")]
#[allow(clippy::too_many_arguments)]
fn push_proxy(name: &str, site: Option<&str>, file: &str, limits: &Limits, limit_args: &[&str], put: push::Put, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<(), Failure> {
    let home = home_of(env)?;
    let ssh = CliSsh::of(env);
    let forwarded: Vec<String> = limit_args.iter().map(|text| (*text).to_string()).collect();
    push::push_remote(&ssh, &home, name, site, Path::new(file), &forwarded, limits.sdt.container_bytes, put, &mut azul_crypto::rng::OsRng, out, err).map(|_pushed| ())
}

#[cfg(not(feature = "install"))]
#[allow(clippy::too_many_arguments)]
fn push_proxy(_name: &str, _site: Option<&str>, _file: &str, _limits: &Limits, _limit_args: &[&str], _put: push::Put, _env: &Env, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<(), Failure> {
    Err(no_ssh())
}

fn accept_command(parsed: &Parsed, env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    let file = parsed.positionals.first().ok_or_else(|| Failure::usage("accept: the file is needed. Try: azproxy help accept"))?;
    let (config, proxy) = resolve(parsed)?;
    let limits = limits_of(parsed, &config)?;
    let store = pick_site(&proxy, parsed.value("site"), true, &limits)?;
    let put = match (parsed.has("staged"), parsed.has("live-elsewhere")) {
        (true, _) => push::Put::Staged,
        (false, true) => push::Put::Known,
        (false, false) => push::Put::AsSet,
    };
    push::accept_report(&store, &limits, env.now, Path::new(file), put, out)?;
    Ok(exit::OK)
}

fn trust_command(parsed: &Parsed, env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    let file = match (parsed.value("key-file"), parsed.positionals.first()) {
        (Some(_), Some(_)) => return Err(Failure::usage("trust: name the key file once: azproxy trust KEYFILE (or --key-file FILE)")),
        (Some(file), None) => file,
        (None, Some(file)) => file.as_str(),
        (None, None) => return Err(Failure::usage("trust: the file with the public control key is needed. Try: azproxy help trust")),
    };
    let (_, store) = resolve(parsed)?;
    let text = Store::read_text(Path::new(file))?;
    let trusted = control::trust(&store, &text, parsed.has("replace"))?;
    if let Some(key) = control::read_trusted(&store)?.filter(|_| trusted != control::Trusted::Unchanged) {
        changes::note_or_say(store.base_root(), env.now, &Change { who: &changes::login(env), what: changes::what::OWNER_KEY, name: &changes::owner(&key), ..Change::default() });
    }
    let said = match trusted {
        control::Trusted::Set => "this proxy takes records signed by that owner key from now on",
        control::Trusted::Unchanged => "this proxy takes records from that owner key already: nothing changed",
        control::Trusted::Replaced => "the owner key is replaced: this proxy takes records signed by the new key only",
    };
    say(out, &format!("{said}\n"))?;
    Ok(exit::OK)
}

fn apply_command(parsed: &Parsed, env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    let file = parsed.positionals.first().ok_or_else(|| Failure::usage("apply: the file of records is needed. Try: azproxy help apply"))?;
    let bundle = control::read_bundle(Path::new(file))?;
    // The signed list of the servers of a network comes the same way as a bundle of records.
    if bundle.starts_with(crate::serverlist::LIST_START) {
        use crate::serverlist::Taken;
        // It may move the server, and a move waits for every command that is under way in the folder of now: this one is not one of them.
        let store = rooms::open(&settings_of(parsed)?.root)?;
        let was = crate::serverlist::joined(&store)?;
        let taken = crate::serverlist::accept(&store, &bundle)?;
        let is_change = match &taken {
            Taken::New { .. } | Taken::InPlaceOfDamaged { .. } => true,
            Taken::Out { network, .. } => was == crate::serverlist::Joined::In(network.clone()),
            Taken::Same { .. } => false,
        };
        if let (true, Taken::New { network, serial, .. } | Taken::InPlaceOfDamaged { network, serial } | Taken::Same { network, serial } | Taken::Out { network, serial }) = (is_change, &taken) {
            changes::note_or_say(store.base_root(), env.now, &Change { who: &changes::login(env), what: changes::what::NETWORK, name: network, more: &format!("list {serial}"), ..Change::default() });
        }
        say(out, &format!("{}\n", taken.line()))?;
        return Ok(exit::OK);
    }
    let (config, store) = resolve(parsed)?;
    // The access settings of a site come the same way too.
    if bundle.starts_with(crate::visitor::access::HEADER) {
        let taken = crate::visitor::access::accept(&store, &bundle, crate::visitor::access::From::Owner(&limits_of(parsed, &config)?), env.now)?;
        say(out, &format!("{}\n", taken.line()))?;
        return Ok(exit::OK);
    }
    // The deploy keys of a site as well.
    if bundle.starts_with(crate::deploykey::list::HEADER) {
        let taken = crate::deploykey::list::accept(&store, &bundle, env.now)?;
        say(out, &format!("{}\n", taken.line()))?;
        let settled = crate::deploykey::take::settle_now(&store.site(&taken.site)?, &limits_of(parsed, &config)?, env.now);
        for line in settled.map_err(|failure| Failure { message: format!("the list of the deploy keys is taken, and the previews are not in line with it yet: {}", failure.message), ..failure })? {
            say(out, &format!("{line}\n"))?;
        }
        return Ok(exit::OK);
    }
    // A pause of a site, or its end.
    if bundle.starts_with(crate::pause::HEADER) {
        let taken = crate::pause::accept(&store, &bundle, env.now)?;
        say(out, &format!("{}\n", taken.as_ref().map_or_else(|| "held already".to_string(), crate::pause::line)))?;
        return Ok(exit::OK);
    }
    // And so does what the owner released on a network.
    if bundle.starts_with(crate::released::RELEASE_HEADER) {
        for line in crate::released::apply(&store, &bundle, env.now)? {
            say(out, &format!("{line}\n"))?;
        }
        return Ok(exit::OK);
    }
    // And the word on which sites a network has.
    if bundle.starts_with(crate::netsite::HEADER) {
        for line in crate::netsite::apply(&store, &bundle, env.now)? {
            say(out, &format!("{line}\n"))?;
        }
        return Ok(exit::OK);
    }
    let report = control::apply(&store, &bundle, env.now)?;
    print_report(&report, false, out)
}

/// What `apply` says about a bundle: a line for each record, the counts, and the restart when settings were written.
///
/// With `signed_now` the records were signed by this run: one that the proxy took for a record it had applied before did not change
/// anything, so it is a refusal. Without it (a file of records that is applied) it is not an error: a bundle that is made again holds the
/// records of before.
fn print_report(report: &control::Report, signed_now: bool, out: &mut dyn Write) -> Result<i32, Failure> {
    for line in &report.lines {
        say(out, &format!("{line}\n"))?;
    }
    let replayed = if signed_now { 0 } else { report.replayed };
    let refused = report.refused - replayed;
    if replayed == 0 {
        say(out, &format!("{} applied, {refused} refused\n", report.applied))?;
    } else {
        say(out, &format!("{} applied, {replayed} already applied, {refused} refused\n", report.applied))?;
    }
    if report.restart {
        say(out, &format!("the settings are read when the proxy starts again: {}\n", control::RESTART_HINT))?;
    }
    Ok(if refused == 0 { exit::OK } else { exit::REFUSED })
}

/// The control key of this computer: its public half is printed, and the key is made when there is none.
fn control_key_command(env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let held = home_of(env)?.control_keys(true)?;
    for note in &held.notes {
        let _ = writeln!(err, "azproxy: {note}");
    }
    say(out, &records::public_text(&held.keys.verify_keys()))?;
    Ok(exit::OK)
}

/// The proxy the records are for: its fingerprint, how to call it, and its folder when it runs on this computer.
struct Aim {
    fingerprint: String,
    /// The public key of the proxy: what a secret for it is sealed to.
    public: Vec<u8>,
    label: String,
    root: Option<Store>,
    proxy: Option<String>,
    /// The days the records are valid for, when `--valid-days` gave the records an end of their own.
    valid_days: Option<u64>,
}

impl Aim {
    /// The proxy and its network, as a record names them.
    fn server(&self, home: &Home) -> Result<records::ForServer, Failure> {
        match &self.root {
            Some(store) => crate::serverlist::here(store),
            None => server_of(home, &self.fingerprint),
        }
    }
}

#[cfg(feature = "install")]
fn server_of(home: &Home, id: &str) -> Result<records::ForServer, Failure> {
    crate::serverlist::for_servers(home, &[id.to_string()], &[]).map(|mut servers| servers.remove(0))
}

#[cfg(not(feature = "install"))]
fn server_of(_home: &Home, _id: &str) -> Result<records::ForServer, Failure> {
    Err(no_ssh())
}

/// The days of `--valid-days`, from 1 to 366.
fn valid_days_of(command: &str, parsed: &Parsed) -> Result<Option<u64>, Failure> {
    let Some(text) = parsed.value("valid-days") else {
        return Ok(None);
    };
    match text.parse::<u64>() {
        Ok(days) if (1..=issue::MAX_VALID_DAYS).contains(&days) => Ok(Some(days)),
        _ => Err(Failure::usage(format!("{command}: --valid-days is a number of days from 1 to {}", issue::MAX_VALID_DAYS))),
    }
}

fn aim_of(command: &str, parsed: &Parsed, home: &Home) -> Result<Aim, Failure> {
    let valid_days = valid_days_of(command, parsed)?;
    match (parsed.value("proxy"), parsed.value("root")) {
        (Some(_), Some(_)) => Err(Failure::usage(format!("{command}: give --proxy or --root, not both"))),
        (None, None) => Err(Failure::usage(format!("{command}: say which proxy: --proxy NAME (installed from this computer) or --root DIR (running on this computer)"))),
        (Some(name), None) => {
            let record = home.record(name)?;
            Ok(Aim { fingerprint: records::fingerprint(&record.bridge_public), public: record.bridge_public, label: name.to_string(), root: None, proxy: Some(name.to_string()), valid_days })
        }
        (None, Some(root)) => {
            let store = Store::open(Path::new(root))?;
            let public = store.bridge_public()?;
            Ok(Aim { fingerprint: records::fingerprint(&public), public, label: store.base_root().display().to_string(), root: Some(store), proxy: None, valid_days })
        }
    }
}

/// The proxies the records are for: the one of `--proxy` or `--root`, or every proxy of the network of `--network`.
fn aims_of(command: &str, parsed: &Parsed, home: &Home) -> Result<Vec<Aim>, Failure> {
    let Some(network) = parsed.value("network") else {
        return aim_of(command, parsed, home).map(|aim| vec![aim]);
    };
    if parsed.value("proxy").is_some() || parsed.value("root").is_some() {
        return Err(Failure::usage(format!("{command}: give --proxy, --network or --root, only one of them")));
    }
    let valid_days = valid_days_of(command, parsed)?;
    let net = networks::members_of(home, network)?;
    let mut aims = Vec::with_capacity(net.members.len());
    for name in &net.members {
        let record = home.record(name)?;
        aims.push(Aim { fingerprint: records::fingerprint(&record.bridge_public), public: record.bridge_public, label: name.clone(), root: None, proxy: Some(name.clone()), valid_days });
    }
    Ok(aims)
}

/// The file for one member of a network: `records.txt` is `records.NAME.txt`.
fn member_file(file: &str, member: &str) -> String {
    let path = Path::new(file);
    match (path.file_stem().and_then(|stem| stem.to_str()), path.extension().and_then(|extension| extension.to_str())) {
        (Some(stem), Some(extension)) => path.with_file_name(format!("{stem}.{member}.{extension}")).display().to_string(),
        _ => format!("{file}.{member}"),
    }
}

/// What `--proxy`, `--network` or `--root` said, as the next command would say it (` --network main`).
fn scope_words(parsed: &Parsed) -> String {
    match (parsed.value("network"), parsed.value("proxy"), parsed.value("root")) {
        (Some(network), _, _) => format!(" --network {network}"),
        (None, Some(proxy), _) => format!(" --proxy {proxy}"),
        (None, None, Some(root)) => format!(" --root {root}"),
        (None, None, None) => String::new(),
    }
}

/// The last line of a command: what to type next.
fn next_line(out: &mut dyn Write, what: &str) -> Result<(), Failure> {
    say(out, &format!("Next: {what}\n"))
}

/// The control keys of this computer, read once for all servers of a command.
fn control_keys(home: &Home, err: &mut dyn Write) -> Result<crate::keychain::HeldControl, Failure> {
    let held = home.control_keys(false)?;
    for note in &held.notes {
        let _ = writeln!(err, "azproxy: {note}");
    }
    Ok(held)
}

/// [`send_records_each`] for a command that ends there: when the records were delivered (not written to a file), the last line is
/// `Next: azproxy site list`, for the same servers.
#[allow(clippy::too_many_arguments)]
fn send_records_all(parsed: &Parsed, env: &Env, aims: &[Aim], home: &Home, bodies: &[Body], restart: bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<Answers<()>, Failure> {
    let answers = send_records_each(parsed, env, aims, home, bodies, restart, out, err)?;
    env.heard.note(&answers);
    if parsed.value("out").is_none() {
        next_line(out, &format!("azproxy site list{}", scope_words(parsed)))?;
    }
    Ok(answers)
}

/// Whether a server of the network holds the release, so that one that was not reached hears of it from there. Only a program that signs can give it to them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Told {
    /// No server holds it: one that was not reached never hears of it.
    Nobody,
    /// It names the version that goes, so every server knows whether it is for it.
    #[cfg(feature = "install")]
    WithTheOld,
    /// It is for everybody and does not name the version that goes, because this computer does not know it.
    #[cfg(feature = "install")]
    WithoutTheOld,
}

/// What came of a rollout that was sent.
struct Rollout {
    answers: Answers<()>,
    told: Told,
}

/// Sends the rollout of `host` to each proxy of `aims`. When it is for a network, the servers that took it get the signed release of the network
/// as well ([`crate::released`]): the record is an order to one server, the release is what a server that was off hears from the others.
/// `gone` is the version that everybody saw until now, when it is known.
#[allow(clippy::too_many_arguments)]
fn send_rollout(parsed: &Parsed, env: &Env, aims: &[Aim], home: &Home, host: &str, new: [u8; 32], old: Option<[u8; 32]>, gone: Option<[u8; 32]>, percent: u8, out: &mut dyn Write, err: &mut dyn Write) -> Result<Rollout, Failure> {
    let bodies = [Body::Rollout { host: host.to_string(), new, old, percent }];
    let dated = dated_for(home, &bodies, env.now);
    let sent = send_records_said(parsed, env, aims, home, &bodies, false, out, err);
    let mut servers: Vec<(String, Rolled)> = sent.iter().flat_map(Answers::rows).map(|(server, row)| (server.clone(), Rolled::of_row(row))).collect();
    // One that did not take the file was not asked, and may have the database address of the site.
    let members = parsed.value("network").and_then(|network| home.network(network).ok()).map(|network| network.members).unwrap_or_default();
    let not_asked: Vec<String> = members.into_iter().filter(|name| !servers.iter().any(|(server, _)| server == name)).collect();
    servers.extend(not_asked.into_iter().map(|name| (name, Rolled::NotDone)));
    let (database, to_tell) = crate::app_database::release_for(&servers);
    let (told, holders) = match parsed.value("network") {
        Some(network) if parsed.value("out").is_none() && !to_tell.is_empty() => {
            tell_network(env, home, network, &|origin| crate::released::Release { network: network.to_string(), origin, host: host.to_string(), new, old: old.or(gone), percent, database, issued: dated }, &to_tell, err)
        },
        _ => (Told::Nobody, Vec::new()),
    };
    note_dated(home, host, dated);
    let sent = sent?;
    let mut rows = sent.rows().iter().zip(&servers);
    let labels: Vec<&String> = sent.rows().iter().map(|(server, _)| server).collect();
    let answers = Answers::ask(&labels, |_| match rows.next() {
        // It refused the order for want of an address, and goes live by the release.
        Some((_, (server, Rolled::NeedsAddress))) if holders.contains(server) => {
            let _ = writeln!(out, "{server}: {}", crate::app_database::FOLLOWS);
            Answer::Done(())
        }
        Some(((_, row), _)) => row.clone().then(|_said| Answer::Done(())),
        None => Answer::NotAsked(Reason::new(Cause::NotForIt, "the record is not for this server")),
    });
    Ok(Rollout { answers, told })
}

/// Gives the release of `network` to `servers`, made for the id of the network: a failure is a line and does not undo the rollout. The servers that hold it are named.
#[cfg(feature = "install")]
fn tell_network(env: &Env, home: &Home, network: &str, release: &dyn Fn(crate::serverlist::Origin) -> crate::released::Release, servers: &[String], err: &mut dyn Write) -> (Told, Vec<String>) {
    match crate::serverlist::origin_of(home, network).and_then(|origin| crate::released::tell(&CliSsh::of(env), home, &release(origin), servers, env.now, &mut azul_crypto::rng::OsRng, err)) {
        Ok((_, holders)) if holders.is_empty() => (Told::Nobody, holders),
        Ok((release, holders)) if release.percent < 100 || release.old.is_some() => (Told::WithTheOld, holders),
        Ok((_, holders)) => (Told::WithoutTheOld, holders),
        Err(failure) => {
            let _ = writeln!(err, "azproxy: a server that was off does not hear of this release: {}", failure.message);
            (Told::Nobody, Vec::new())
        }
    }
}

#[cfg(not(feature = "install"))]
fn tell_network(_env: &Env, _home: &Home, _network: &str, _release: &dyn Fn(crate::serverlist::Origin) -> crate::released::Release, _servers: &[String], _err: &mut dyn Write) -> (Told, Vec<String>) {
    (Told::Nobody, Vec::new())
}

/// Signs `bodies` for each proxy of `aims`, one after the other, and puts the bundles where the flags say: in a file (`--out`), in the proxy of
/// this computer (`--root`), or in the proxies of the servers, over ssh. One that fails does not stop the others: it is a row, and its trouble is a
/// line on `err`.
///
/// # Errors
///
/// What is wrong before a server is asked, and every failure of a file or a folder of this computer.
#[allow(clippy::too_many_arguments)]
fn send_records_each(parsed: &Parsed, env: &Env, aims: &[Aim], home: &Home, bodies: &[Body], restart: bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<Answers<()>, Failure> {
    send_records_said(parsed, env, aims, home, bodies, restart, out, err).map(|answers| answers.then(|_, _said| Answer::Done(())))
}

/// [`send_records_each`], with the lines that each server said.
///
/// # Errors
///
/// As [`send_records_each`].
#[allow(clippy::too_many_arguments)]
fn send_records_said(parsed: &Parsed, env: &Env, aims: &[Aim], home: &Home, bodies: &[Body], restart: bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<Answers<Vec<String>>, Failure> {
    let keys = control_keys(home, err)?;
    let labels: Vec<&str> = aims.iter().map(|aim| aim.label.as_str()).collect();
    if let [aim] = aims {
        let sent = send_records_to(&keys, parsed.value("out"), env, aim, home, bodies.to_vec(), restart, out, err);
        if parsed.has("out") || aim.root.is_some() {
            let mut said = Some(sent?);
            return Ok(Answers::ask(&labels, |_| Answer::Done(said.take().unwrap_or_default())));
        }
        let mut sent = Some(outcome::of(sent));
        let answers = Answers::ask(&labels, |_| sent.take().unwrap_or_else(|| Answer::NotAsked(Reason::new(Cause::NotForIt, "the record is not for this server"))));
        outcome::say_troubles(&answers, err);
        return Ok(answers);
    }
    let mut left = aims.iter();
    let answers = Answers::ask(&labels, |label| {
        let Some(aim) = left.next() else { return Answer::NotAsked(Reason::new(Cause::NotForIt, "the record is not for this server")) };
        let file = parsed.value("out").map(|file| member_file(file, label));
        outcome::of(say(out, &format!("== {label} ==\n")).and_then(|()| send_records_to(&keys, file.as_deref(), env, aim, home, bodies.to_vec(), restart, out, err)))
    });
    outcome::say_troubles(&answers, err);
    say(out, &format!("{}\n", outcome::summary(&answers, "proxies took the records")))?;
    Ok(answers)
}

/// The time that records with these bodies get: a rollout comes after the release that this computer signed last for its site.
#[cfg(feature = "install")]
fn dated_for(home: &Home, bodies: &[Body], now: u64) -> u64 {
    let hosts = bodies.iter().filter_map(|body| match body {
        Body::Rollout { host, .. } => Some(host),
        _ => None,
    });
    hosts.map(|host| crate::released::after_last(home, host, now)).max().unwrap_or(now)
}

#[cfg(not(feature = "install"))]
fn dated_for(_home: &Home, _bodies: &[Body], now: u64) -> u64 {
    now
}

/// The next order about `host` comes after this one, whatever the clock says then.
#[cfg(feature = "install")]
fn note_dated(home: &Home, host: &str, dated: u64) {
    crate::released::note_order(home, host, dated);
}

#[cfg(not(feature = "install"))]
fn note_dated(_home: &Home, _host: &str, _dated: u64) {}

/// Signs `bodies` for the proxy of `aim` and puts the bundle in the file `out_file`, in the folder of the proxy, or on its server. It gives the lines
/// that the server said.
#[allow(clippy::too_many_arguments)]
fn send_records_to(held: &crate::keychain::HeldControl, out_file: Option<&str>, env: &Env, aim: &Aim, home: &Home, bodies: Vec<Body>, restart: bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<Vec<String>, Failure> {
    let count = bodies.len();
    let dated = dated_for(home, &bodies, env.now);
    let bundle = issue::issue_valid(&held.keys, &aim.server(home)?, &home.issued_file(&aim.fingerprint), bodies, dated, aim.valid_days, &mut azul_crypto::rng::OsRng)?;
    if let Some(days) = aim.valid_days {
        say(out, &format!("the records end {days} day{} from now: a proxy of this version applies them until then and refuses them after; a proxy of an older version refuses a record that has an end (record-malformed)\n", if days == 1 { "" } else { "s" }))?;
    }
    if let Some(file) = out_file {
        // A file that is there holds the records of before: the new ones are added, so that a link that serves the file carries
        // what a proxy that was offline missed.
        let (text, total) = if Path::new(file).is_file() {
            let before = String::from_utf8(azdrive_cli::tools::perm::read_capped(Path::new(file), records::MAX_BUNDLE_BYTES as u64 + 1)?).map_err(|_| Failure::new(exit::REFUSED, "out-not-a-bundle", format!("{file} is there and is not text: give another name, or move it away")))?;
            issue::merge(&before, &bundle, &aim.fingerprint)?
        } else {
            (bundle, count)
        };
        azdrive_cli::tools::perm::write_file(Path::new(file), text.as_bytes(), 0o644, true)?;
        say(out, &format!("signed {count} record{} for {}, and wrote them to {file} ({total} in the file now)\nNext: publish the file at the control link of the proxy, or on the server, as the user the proxy runs as: azproxy apply {file}\n", if count == 1 { "" } else { "s" }, aim.label))?;
        return Ok(Vec::new());
    }
    if let Some(store) = &aim.root {
        let report = control::apply(store, &bundle, env.now)?;
        return match print_report(&report, true, out)? {
            exit::OK => Ok(report.lines),
            status => Err(Failure::new(status, "refused", "the proxy refused: the lines above say what and why. A record of the bundle that passed its checks was applied")),
        };
    }
    match &aim.proxy {
        // A bundle of several records may be applied in part, so its failure never reads as one that changed nothing.
        Some(name) => deliver_records(name, &bundle, restart, env, home, out, err).map_err(|failure| if count > 1 && failure.exit == exit::REFUSED { Failure { exit: exit::FAILED, ..failure } } else { failure }),
        None => Err(Failure::usage("say which proxy: --proxy NAME or --root DIR")),
    }
}

#[cfg(feature = "install")]
fn deliver_records(name: &str, bundle: &str, restart: bool, env: &Env, home: &Home, out: &mut dyn Write, err: &mut dyn Write) -> Result<Vec<String>, Failure> {
    let ssh = CliSsh::of(env);
    issue::deliver(&ssh, home, name, bundle, restart, &mut azul_crypto::rng::OsRng, out, err).map(|delivered| delivered.lines)
}

#[cfg(not(feature = "install"))]
fn deliver_records(_name: &str, _bundle: &str, _restart: bool, _env: &Env, _home: &Home, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<Vec<String>, Failure> {
    Err(no_ssh())
}

/// Asks a question on the terminal: yes only for `y` or `yes`; no when there is no terminal to ask on.
fn ask_on_terminal(question: &str) -> bool {
    use std::io::{BufRead, IsTerminal};
    if !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
        return false;
    }
    eprint!("{question} [y/N] ");
    let _ = std::io::stderr().flush();
    let mut answer = String::new();
    std::io::stdin().lock().read_line(&mut answer).is_ok() && matches!(answer.trim(), "y" | "Y" | "yes" | "Yes")
}

fn site_command(parsed: &Parsed, env: &Env, ask: &mut dyn FnMut(&str) -> bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    // What is about one site goes to the servers that it was deployed to; a list is of all servers.
    let told;
    let parsed = match parsed.positionals.as_slice() {
        [word, host, ..] if !matches!(word.as_str(), "list" | "show" | "pinned" | "preview") && valid_site_name(host) => {
            told = placed(&format!("site {word}"), parsed, &home_of(env)?, Some(host))?;
            &told
        }
        _ => parsed,
    };
    let words: Vec<&str> = parsed.positionals.iter().map(String::as_str).collect();
    if let (Some(flag), false) = (uploads::FLAGS.iter().find(|flag| parsed.has(flag)), matches!(words.first(), Some(&"uploads" | &"remove"))) {
        return Err(Failure::usage(format!("site: --{flag} goes with site uploads. Try: azproxy help site")));
    }
    if let (Some(flag), false) = (["version", "minutes", "revoke"].iter().find(|flag| parsed.has(flag)), words.first() == Some(&"preview")) {
        return Err(Failure::usage(format!("site: --{flag} goes with site preview. Try: azproxy help site")));
    }
    match words.as_slice() {
        ["list"] => site_list(parsed, env, None, out),
        ["show", host] => site_list(parsed, env, Some(*host), out),
        ["list", ..] => Err(Failure::usage("site list: it takes no host; to see one site: azproxy site show HOST")),
        ["show", ..] => Err(Failure::usage("site show: say the host of one site: azproxy site show HOST. Try: azproxy help site")),
        ["preview"] => site_preview(parsed, env, out, err),
        ["preview", host] => site_preview(&parsed.with("site", host), env, out, err),
        ["preview", ..] => Err(Failure::usage("site preview: say one site: azproxy site preview HOST. Try: azproxy help site")),
        ["remove", rest @ ..] if parsed.has("from-before") => uploads::remove(parsed, env, rest, ask, out, err),
        ["remove", rest @ ..] => site_remove(parsed, env, rest, ask, out, err),
        ["uploads", rest @ ..] => uploads::command(parsed, env, rest, out, err),
        ["mode", rest @ ..] => site_mode(parsed, env, rest, out, err),
        ["pin", rest @ ..] => site_pin(parsed, env, rest, out, err),
        [word @ ("pause" | "go-on"), rest @ ..] => site_pause(parsed, env, rest, *word == "pause", out, err),
        ["approve", rest @ ..] => site_approve(parsed, env, rest, out, err),
        ["client", rest @ ..] => site_client(parsed, env, rest, out, err),
        ["ask-again", rest @ ..] => site_ask_again(parsed, env, rest, out, err),
        ["setup", rest @ ..] => site_order(parsed, env, rest, azrun::words::Do::Setup, out, err),
        ["password", rest @ ..] => site_order(parsed, env, rest, azrun::words::Do::Password, out, err),
        ["pinned"] => site_pinned(parsed, env, out),
        ["pinned", ..] => Err(Failure::usage("site pinned: it takes no extra word: azproxy site pinned. Try: azproxy help site")),
        [other, ..] => Err(Failure::usage(format!("site: {other:?} is not something it does: list, show, preview, remove, uploads, mode, pause, go-on, approve, setup, password, pin, pinned or client. Try: azproxy help site"))),
        [] => Err(Failure::usage("site: say what to do: site list, site show HOST, site preview HOST, site remove HOST, site uploads HOST --from-before|--empty, site mode HOST staged, site pause HOST, site go-on HOST, site approve HOST FILE.sdt, site setup HOST setup.json, site password HOST ADMIN, site pin HOST on|off, site pinned, or site client HOST on|reload|off. Try: azproxy help site")),
    }
}

/// `site list` and `site show HOST`: what the proxies have, side by side.
fn site_list(parsed: &Parsed, env: &Env, host: Option<&str>, out: &mut dyn Write) -> Result<i32, Failure> {
    let command = if host.is_some() { "site show" } else { "site list" };
    for flag in ["out", "yes"] {
        if parsed.has(flag) {
            return Err(Failure::usage(format!("{command}: --{flag} does not apply to it. Try: azproxy help site")));
        }
    }
    let host = host.map(|host| host_of_site(command, host)).transpose()?;
    // The text of site show names the sites there are when the one asked for is not there, so it needs all of them.
    let (listing, scope, network) = site_listing(parsed, env, if parsed.has("json") { host } else { None })?;
    let text = match (parsed.has("json"), host) {
        (true, _) => crate::json::pretty(&with_network(listing.to_json(), network.as_deref())),
        (false, Some(host)) => listing.show_text(host, env.now, &scope)?,
        (false, None) => listing.text(network.as_deref(), &scope),
    };
    say(out, &text)?;
    Ok(if listing.proxies.iter().any(|proxy| proxy.sites.is_err()) { exit::TRY_LATER } else { exit::OK })
}

/// The listing, the words that say which servers the next command is for (` --network main`), and the network they share.
fn site_listing(parsed: &Parsed, env: &Env, site: Option<&str>) -> Result<(sitelist::Listing, String, Option<String>), Failure> {
    if let Some(root) = parsed.value("root") {
        if parsed.has("proxy") || parsed.has("network") {
            return Err(Failure::usage("site list: give --proxy, --network or --root, only one of them"));
        }
        let store = Store::open(Path::new(root))?;
        return Ok((sitelist::list_root(&store, env.now, site)?, format!(" --root {root}"), None));
    }
    site_listing_remote(parsed, env, site)
}

#[cfg(feature = "install")]
fn site_listing_remote(parsed: &Parsed, env: &Env, site: Option<&str>) -> Result<(sitelist::Listing, String, Option<String>), Failure> {
    let scope = match (parsed.value("proxy"), parsed.value("network")) {
        (None, None) => sitelist::Scope::All,
        (Some(proxy), None) => sitelist::Scope::Proxy(proxy.to_string()),
        (None, Some(network)) => sitelist::Scope::Network(network.to_string()),
        (Some(_), Some(_)) => return Err(Failure::usage("site list: give --proxy, --network or --root, only one of them")),
    };
    let home = home_of(env)?;
    let ssh = CliSsh::of(env);
    let listing = sitelist::listing(&ssh, &home, &scope, site, env.now)?;
    let (flags, network) = sitelist::scope_words(&home, &scope, &listing);
    Ok((listing, flags, network))
}

#[cfg(not(feature = "install"))]
fn site_listing_remote(_parsed: &Parsed, _env: &Env, _site: Option<&str>) -> Result<(sitelist::Listing, String, Option<String>), Failure> {
    Err(no_ssh())
}

/// The host a command that signs records for a site names, checked.
fn host_of_site<'a>(command: &str, host: &'a str) -> Result<&'a str, Failure> {
    if crate::store::valid_site_name(host) {
        Ok(host)
    } else {
        Err(Failure::usage(format!("{command}: {host:?} is not a host name: use lower case letters, digits, - and . (for example pages.example.org)")))
    }
}

/// What a removal of the site `host` takes from each server and what stays there, for a person who is asked next.
#[cfg_attr(not(feature = "install"), allow(unused_variables))]
fn site_goes(env: &Env, home: &Home, aims: &[Aim], host: &str) -> String {
    let mut text = String::new();
    for aim in aims {
        let found = match (&aim.root, &aim.proxy) {
            (Some(store), _) => crate::takeaway::look(store, None, Some(host)).map(|listing| listing.sites),
            #[cfg(feature = "install")]
            (None, Some(name)) => crate::farewell::look_at_site(&CliSsh::of(env), home, name, host),
            (None, _) => Ok(Vec::new()),
        };
        text.push_str(&match found {
            Ok(copies) if !copies.is_empty() => copies.iter().map(|site| site.goes_text(&aim.label)).collect(),
            Ok(_) => format!("{}: nothing of {host} is there\n", aim.label),
            Err(failure) => format!("{}: it cannot be listed what it has of {host}: {}\n  There too the certificate and the passwords of other services go, and the files of the app stay.\n", aim.label, failure.message),
        });
    }
    text
}

fn site_remove(parsed: &Parsed, env: &Env, rest: &[&str], ask: &mut dyn FnMut(&str) -> bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let [host] = rest else {
        return Err(Failure::usage(if rest.is_empty() { "site remove: the host of the site is needed. Try: azproxy help site" } else { "site remove: it takes one host. Try: azproxy help site" }));
    };
    let host = host_of_site("site remove", host)?;
    let home = home_of(env)?;
    let aims = aims_of("site remove", parsed, &home)?;
    if parsed.value("out").is_none() {
        say(err, &site_goes(env, &home, &aims, host))?;
    }
    if !parsed.has("yes") && parsed.value("out").is_none() {
        let labels: Vec<&str> = aims.iter().map(|aim| aim.label.as_str()).collect();
        let question = format!("Take the site {host} away from {}?", labels.join(", "));
        if !ask(&question) {
            return Err(Failure::new(exit::REFUSED, "not-confirmed", "nothing was changed: it was not confirmed. Run it again and answer y, or give --yes (needed when there is no terminal to ask on)"));
        }
    }
    // Read before the site goes: afterwards no server can say which deploy keys it had.
    #[cfg(feature = "install")]
    let deploy_keys = if parsed.value("out").is_none() {
        let servers: Vec<&str> = aims.iter().filter_map(|aim| aim.proxy.as_deref()).collect();
        crate::deploykey::owner::lists_on(&CliSsh::of(env), &home, &servers, host, env.now)
    } else {
        Vec::new()
    };
    let answers = send_records_all(parsed, env, &aims, &home, &[Body::Page { host: host.to_string(), state: PageState::Removed }], false, out, err)?;
    env.heard.note(&answers);
    #[cfg_attr(not(feature = "install"), allow(unused_mut))]
    let mut whole = answers.end();
    site_gone(env, &home, parsed, host, err);
    // The site is new again when it comes back: the folder is not remembered for it.
    if answers.all_done().is_some() && parsed.value("out").is_none() {
        if let Err(failure) = folders::forget(&home, host) {
            let _ = writeln!(err, "azproxy: {}", failure.message);
        }
    }
    // A pause is over with the site, on every server of the network: the site is a new one when it comes back, and an old text that somebody
    // kept is older than this word. A server that missed the removal goes on with both until it hears of it.
    #[cfg(feature = "install")]
    if let Some(network) = parsed.value("network").filter(|network| answers.all_done().is_some() && parsed.value("out").is_none() && crate::pause::last(&home, network, host).is_some()) {
        let members = networks::members_of(&home, network)?.members;
        let told = crate::pause::tell(&CliSsh::of(env), &home, network, host, false, &members, env.now, &mut azul_crypto::rng::OsRng)?;
        // A pause that a server keeps closes the site when it comes back.
        for (name, answer) in told.rows() {
            if let Some(trouble) = answer.trouble() {
                // drop: a reader that went away ends no command that is under way, and the status says it too
                let _ = writeln!(err, "azproxy: {name} did not hear that the pause of {host} is over: {trouble}");
            }
        }
        env.heard.note(&told);
        whole = whole.and(told.end());
    }
    // Its deploy keys are over, on the servers with the folder and here, also when one of the servers did not hear of it. Is the site on other
    // servers too, the keys go on there. A folder of this computer (`--root`) has no list here.
    #[cfg(feature = "install")]
    if parsed.value("out").is_none() && aims.iter().all(|aim| aim.root.is_none()) {
        let from: Vec<String> = aims.iter().map(|aim| aim.fingerprint.clone()).collect();
        whole = whole.and(match crate::deploykey::owner::gone(&CliSsh::of(env), &home, &from, &deploy_keys, host, env.now, &mut azul_crypto::rng::OsRng, err) {
            Ok(end) => end,
            Err(failure) => {
                // drop: a reader that went away ends no command that is under way, and the status says it too
                let _ = writeln!(err, "azproxy: the deploy keys of {host}: {}", failure.message);
                outcome::failed::<()>(&failure).end()
            }
        });
    }
    Ok(whole.code())
}

fn site_mode(parsed: &Parsed, env: &Env, rest: &[&str], out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let [host, mode] = rest else {
        return Err(Failure::usage("site mode: say the host and the mode: site mode HOST staged (or auto). Try: azproxy help site"));
    };
    let host = host_of_site("site mode", host)?;
    let state = match *mode {
        "staged" => PageState::Staged,
        "auto" => PageState::Live,
        other => return Err(Failure::usage(format!("site mode: {other:?} is not a mode: staged or auto"))),
    };
    let home = home_of(env)?;
    let aims = aims_of("site mode", parsed, &home)?;
    let answers = send_records_all(parsed, env, &aims, &home, &[Body::Page { host: host.to_string(), state }], false, out, err)?;
    // What the owner chose is remembered, so that the next deploy does not undo it.
    if answers.all_done().is_some() && parsed.value("out").is_none() {
        let staging = if state == PageState::Staged { folders::Staging::Staged } else { folders::Staging::Auto };
        site_changed(env, &home, parsed.value("network"), host, &|site| site.mode = if state == PageState::Staged { crate::plan::Mode::Staged } else { crate::plan::Mode::Auto }, err);
        if let Ok(Some(mut binding)) = folders::read(&home, host) {
            if parsed.value("network") == Some(binding.network.as_str()) {
                binding.staging = staging;
                if let Err(failure) = folders::write(&home, &binding) {
                    let _ = writeln!(err, "azproxy: {}", failure.message);
                }
            }
        }
    }
    Ok(answers.end().code())
}

/// A number of a build, from `--version` or `--old`.
fn build_number(command: &str, flag: &str, text: &str) -> Result<u64, Failure> {
    text.parse().map_err(|_| Failure::usage(format!("{command}: --{flag} is the number of a build, a whole number")))
}

/// The share of a deploy: a whole number from 0 to 100, with or without a `%`.
fn percent_of(text: &str) -> Result<u8, Failure> {
    text.strip_suffix('%').unwrap_or(text).parse::<u8>().ok().filter(|percent| *percent <= 100).ok_or_else(|| Failure::usage("deploy: --percent is a whole number from 0 to 100, with or without a %"))
}

/// What a command that signs a rollout, a preview or a way back was not told, found out from the folder it is run in and from
/// the networks of this computer: the site (the one this folder was deployed as) and which servers (the network of that site,
/// else `default`). A command that says it itself is not changed. Nothing is asked of a server here.
fn pointed(command: &str, parsed: &Parsed, home: &Home) -> Result<Parsed, Failure> {
    let mut found = parsed.clone();
    let mut host = parsed.value("site").map(|site| host_of_site(command, site).map(str::to_string)).transpose()?;
    if host.is_none() {
        match folders::of_folder(home, Path::new("."))?.as_slice() {
            [one] => {
                found = found.with("site", &one.host);
                host = Some(one.host.clone());
            }
            [] => {}
            many => return Err(Failure::usage(format!("{command}: this folder was deployed as more than one site ({}): say which with --site HOST", many.iter().map(|one| one.host.as_str()).collect::<Vec<_>>().join(", ")))),
        }
    }
    placed(command, &found, home, host.as_deref())
}

/// The servers of a command, asked once and only when something has to be learned from them (a command that is told the
/// site and the versions, and signs to a file, needs no server).
struct Servers<'a> {
    parsed: &'a Parsed,
    env: &'a Env,
    listing: Option<sitelist::Listing>,
}

impl<'a> Servers<'a> {
    fn new(parsed: &'a Parsed, env: &'a Env) -> Self {
        Self { parsed, env, listing: None }
    }

    /// What every server of the command says for every site.
    fn listing(&mut self) -> Result<&sitelist::Listing, Failure> {
        if self.listing.is_none() {
            self.listing = Some(site_listing(self.parsed, self.env, None)?.0);
        }
        self.listing.as_ref().ok_or_else(|| Failure::new(exit::FAILED, "no-listing", "the servers were not asked"))
    }

    /// The only site the servers have, when the command was not told which.
    fn only_site(&mut self, command: &str) -> Result<String, Failure> {
        let hosts = self.listing()?.hosts();
        match hosts.as_slice() {
            [one] => Ok(one.clone()),
            [] => Err(Failure::new(exit::REFUSED, "no-site", format!("{command}: no server that answered has a site yet. Deploy one: azproxy deploy FOLDER --site HOST"))),
            many => Err(Failure::usage(format!("{command}: say the site: --site HOST (the sites on the servers: {})", many.join(", ")))),
        }
    }

    /// What the servers hold for `host`, when they hold the same.
    fn held(&mut self, command: &str, host: &str) -> Result<sitelist::SiteInfo, Failure> {
        let scope = scope_words(self.parsed);
        let listing = self.listing()?;
        match listing.held(host) {
            None => {
                let why: Vec<String> = listing.proxies.iter().filter_map(|proxy| proxy.sites.as_ref().err().map(|why| format!("{}: {why}", proxy.proxy))).collect();
                if why.is_empty() {
                    Err(Failure::new(exit::REFUSED, "unknown-site", format!("{command}: no server has a site {host}. Deploy it: azproxy deploy FOLDER --site {host}")))
                } else {
                    Err(Failure::new(exit::TRY_LATER, "servers-not-asked", format!("{command}: no server could be asked ({}): say the versions yourself with --version and --old", why.join("; "))))
                }
            }
            Some((row, true)) => Ok(row.clone()),
            Some((_, false)) => Err(Failure::new(exit::REFUSED, "servers-differ", format!("{command}: the servers do not agree about {host} ({}). To fix it: {}. Or say the versions yourself with --version and --old", listing.agreement(host), listing.fix(host, &scope)))),
        }
    }

    /// The root of the version `number` of `host`: from the builds of this computer, else from what the servers name (a version
    /// that CI or another computer built).
    fn root_of(&mut self, home: &Home, host: &str, number: u64) -> Result<[u8; 32], Failure> {
        let local = match builds::root_of(home, host, number) {
            Ok(root) => return Ok(root),
            Err(local) if local.code == "unknown-version" => local,
            Err(other) => return Err(other),
        };
        let Ok(listing) = self.listing() else { return Err(local) };
        match listing.versions_of(host) {
            Ok(versions) => versions.iter().find(|one| one.version == number).and_then(|one| azlin_sdt::text::unhex::<32>(&one.root)).ok_or_else(|| Failure::new(exit::REFUSED, "unknown-version", format!("{}; the servers that answered do not have it either", local.message))),
            Err(why) => Err(Failure::new(exit::REFUSED, "versions-differ", why)),
        }
    }
}

fn root_of_ref(command: &str, one: &sitelist::VersionRef) -> Result<[u8; 32], Failure> {
    azlin_sdt::text::unhex::<32>(&one.root).ok_or_else(|| Failure::new(exit::FAILED, "bad-root", format!("{command}: a server named the version {} with a root that is no hash", one.version)))
}

/// Whether the app of the version `number` has a setup step, as the servers say.
///
/// # Errors
///
/// No server says it: nobody can tell then whether visitors reach the site.
fn has_setup_step(parsed: &Parsed, env: &Env, host: &str, number: Option<u64>) -> Result<bool, Failure> {
    let silent = |why: &str| Failure::new(exit::TRY_LATER, "deploy-stand", format!("the servers have the order, and they do not say whether the site answers: {why}. Look with: azproxy site show {host}{}", scope_words(parsed)));
    let (listing, _, _) = site_listing(parsed, env, Some(host)).map_err(|failure| silent(&failure.message))?;
    let rows: Vec<_> = listing.proxies.iter().filter_map(|proxy| proxy.sites.as_ref().ok()).flatten().filter(|row| row.host == host).collect();
    if rows.is_empty() {
        return Err(silent("none answered"));
    }
    Ok(rows.iter().any(|row| number.is_some_and(|number| row.with_setup.contains(&number))))
}

/// `deploy --percent N` with no folder and no file: gives the share to the version that is on the servers already (the newest staged
/// one, or the one `--version` names).
fn roll_out(parsed: &Parsed, env: &Env, percent: u8, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let home = home_of(env)?;
    let told = parsed;
    #[cfg(feature = "install")]
    let dns_req = deploy_dns_request(told, env)?;
    let parsed = &pointed("deploy", told, &home)?;
    let mut servers = Servers::new(parsed, env);
    let host = match parsed.value("site") {
        Some(host) => host_of_site("deploy", host)?.to_string(),
        None => servers.only_site("deploy")?,
    };
    let number = |flag: &str| parsed.value(flag).map(|text| build_number("deploy", flag, text)).transpose();
    let (named_new, named_old) = (number("version")?, number("old")?);
    // What was not named is what the servers hold: the version that is staged, and the one that is live.
    let row = if named_new.is_none() || (named_old.is_none() && percent < 100) { Some(servers.held("deploy", &host)?) } else { None };
    let refused = |why: String| Failure::new(exit::REFUSED, "nothing-to-roll-out", format!("deploy: {why}"));
    let (new_number, new) = match (named_new, &row) {
        (Some(number), _) => (Some(number), servers.root_of(&home, &host, number)?),
        (None, Some(row)) => {
            let one = row.default_new().map_err(refused)?;
            (Some(one.version), root_of_ref("deploy", &one)?)
        }
        (None, None) => return Err(Failure::usage("deploy: say the version that gets the share: --version N. Try: azproxy help deploy")),
    };
    let (old_number, old) = match (named_old, &row, percent) {
        (Some(number), _, _) => (Some(number), Some(servers.root_of(&home, &host, number)?)),
        (None, _, 100) => (None, None),
        (None, Some(row), _) => {
            let one = row.default_old().map_err(refused)?;
            (Some(one.version), Some(root_of_ref("deploy", &one)?))
        }
        (None, None, _) => return Err(Failure::usage("deploy: below 100% the rest of the visitors get an old version: name it with --old N")),
    };
    if old == Some(new) {
        return Err(Failure::usage("deploy: --version and --old are the same build"));
    }
    let aims = aims_of("deploy", parsed, &home)?;
    let gone = row.as_ref().and_then(|row| row.live.as_ref()).and_then(|live| azlin_sdt::text::unhex::<32>(&live.root));
    let sent = send_rollout(parsed, env, &aims, &home, &host, new, old, gone, percent, out, err)?;
    if parsed.value("out").is_some() {
        // The records wait in files: what visitors get is up to whoever brings them to the servers.
        return Ok(sent.answers.end().code());
    }
    if let Some(root) = idle_folder(parsed, &host)? {
        say(out, &shows::only_in_a_folder(&host, root))?;
        let next = if percent > 0 && has_setup_step(parsed, env, &host, new_number)? { format!("azproxy site setup {host} setup.json") } else { "azproxy site list".to_string() };
        next_line(out, &format!("{next}{}", scope_words(parsed)))?;
        return Ok(sent.answers.end().code());
    }
    let numbers: Vec<(u64, [u8; 32])> = new_number.map(|number| (number, new)).into_iter().chain(old_number.zip(old)).collect();
    let sets_up = percent > 0 && has_setup_step(parsed, env, &host, new_number)?;
    let want = shows::Want { app: if sets_up { shows::AppIs::OpenOrNotSetUp } else { shows::AppIs::Open }, ..wanted(&host, percent, new, old, &numbers) };
    let (seen, door) = look(parsed, env, &home, sent.answers, &want);
    env.heard.note(&seen);
    let Some(proof) = seen.all_done() else {
        let version = new_number.map_or_else(String::new, |number| format!(" --version {number}"));
        not_everywhere(&host, &format!("azproxy deploy --percent {percent} --site {host}{version}"), parsed, &seen, sent.told, out)?;
        return Ok(seen.end().code());
    };
    // A version that sets its site up is live for visitors when its app answers, and not before.
    if sets_up {
        let number = new_number.unwrap_or_default();
        if parsed.has("setup-later") {
            say(out, &format!("{host}: version {number} is for everybody. Nobody reaches the site before its setup has run\n"))?;
            next_line(out, &format!("azproxy site setup {host} setup.json{}", scope_words(told)))?;
            return Ok(exit::OK);
        }
        let status = say_stand(parsed, env, &host, number, percent, out)?;
        if status != exit::OK {
            return Ok(status);
        }
    }
    let (new_name, old_name) = (version_word(new_number), version_word(old_number));
    let words = if percent == 0 { format!("{}everybody is back on {old_name}. {new_name} stays on the servers and nobody sees it.\n", door.lead(&host)) } else { share_words(&proof, door, &host, percent, &new_name, &old_name) };
    say(out, &words)?;
    let scope = scope_words(told);
    match sitelist::ROLLOUT_STEPS.iter().copied().find(|step| *step > percent) {
        Some(step) if percent > 0 => next_line(out, &format!("azproxy deploy --percent {step} --site {host}{scope}   (to undo: azproxy rollback --site {host}{scope})"))?,
        _ => next_line(out, &format!("azproxy site list{}", scope_words(parsed)))?,
    }
    #[cfg(feature = "install")]
    if let Some((dns_ask, token, replace)) = dns_req {
        let network = parsed.value("network").map(str::to_string).unwrap_or_else(|| "default".to_string());
        sync_network_dns(&home, env, &network, &dns_ask, token, replace, out)?;
    }
    Ok(seen.end().code())
}

/// What is said when visitors do not get it from every server: each server with what it gives them. The sentence of a rollout that is done
/// (`everybody is back on v3`) would be read in the middle of an incident, while a server that refused still shows the version that has to go.
/// `again` is the command for one server: the same command for the whole network is refused from now on, because its servers do not agree.
fn not_everywhere(host: &str, again: &str, parsed: &Parsed, seen: &Answers<()>, told: Told, out: &mut dyn Write) -> Result<(), Failure> {
    say(out, &shows::words_of(host, seen))?;
    // The servers that never got the order. One that has it and does not give it yet is not among them.
    let without = |answer: &Answer<()>| match answer {
        Answer::Refused(_) | Answer::Failed(_) | Answer::NoAnswer { .. } | Answer::NotKnown(_) | Answer::NotAsked(_) => true,
        Answer::Done(()) | Answer::Partly { .. } => false,
    };
    let have: Vec<String> = seen.rows().iter().filter(|(_, answer)| !without(answer)).map(|(server, _)| server.clone()).collect();
    if have.len() < seen.rows().len() {
        let more: Option<&str> = match told {
            Told::Nobody => None,
            #[cfg(feature = "install")]
            Told::WithTheOld => Some(""),
            #[cfg(feature = "install")]
            Told::WithoutTheOld => Some(", unless it shows a newer version"),
        };
        if let Some(more) = more {
            say(out, &format!("{host}: a server that was not reached takes it from the others when it is there again{more}\n"))?;
        }
        if parsed.value("network").is_some() {
            return next_line(out, &format!("{again} --proxy NAME   (once for each server named above)"));
        }
    }
    next_line(out, &format!("azproxy site list{}", scope_words(parsed)))
}

fn rollback_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let home = home_of(env)?;
    let told = parsed;
    let parsed = &pointed("rollback", told, &home)?;
    let mut servers = Servers::new(parsed, env);
    let host = match parsed.value("site") {
        Some(host) => host_of_site("rollback", host)?.to_string(),
        None => servers.only_site("rollback")?,
    };
    let _agreed = servers.held("rollback", &host)?;
    let (back, lacking) = servers.listing()?.way_back(&host).map_err(|why| Failure::new(exit::REFUSED, "nothing-to-roll-back", format!("rollback: {why}")))?;
    if !lacking.is_empty() {
        say(out, &format!("{host}: the version just before is not on {}, so everybody goes to the newest one that every server has\n", lacking.join(", ")))?;
    }
    let new = azlin_sdt::text::unhex::<32>(&back.from_root).ok_or_else(|| Failure::new(exit::FAILED, "bad-root", "rollback: a server named a version with a root that is no hash"))?;
    let old = azlin_sdt::text::unhex::<32>(&back.to_root).ok_or_else(|| Failure::new(exit::FAILED, "bad-root", "rollback: a server named a version with a root that is no hash"))?;
    let aims = aims_of("rollback", parsed, &home)?;
    let sent = send_rollout(parsed, env, &aims, &home, &host, new, Some(old), None, 0, out, err)?;
    if parsed.value("out").is_some() {
        return Ok(sent.answers.end().code());
    }
    if let Some(root) = idle_folder(parsed, &host)? {
        say(out, &shows::only_in_a_folder(&host, root))?;
        next_line(out, &format!("azproxy site list{}", scope_words(parsed)))?;
        return Ok(sent.answers.end().code());
    }
    // The version that goes need not be on every server; the one that comes back has to be.
    let numbers: Vec<(u64, [u8; 32])> = back.from_number.map(|number| (number, new)).into_iter().chain(back.to_number.map(|number| (number, old))).collect();
    let (seen, door) = look(parsed, env, &home, sent.answers, &shows::Want { host: &host, everybody: Some(old), numbers: &numbers, ..shows::Want::default() });
    env.heard.note(&seen);
    let Some(proof) = seen.all_done() else {
        not_everywhere(&host, &format!("azproxy rollback --site {host}"), parsed, &seen, sent.told, out)?;
        return Ok(seen.end().code());
    };
    say(out, &format!("{}\n", back.words(&proof, &door.lead(&host))))?;
    let folder = folders::read(&home, &host)?.map_or_else(|| "FOLDER".to_string(), |binding| binding.folder.display().to_string());
    next_line(out, &format!("azproxy deploy {folder}   (when the fix is ready)"))?;
    Ok(seen.end().code())
}

/// The most time that a server gets to load a version for a preview.
const PREVIEW_LOADS: std::time::Duration = std::time::Duration::from_secs(90);

/// Whether what is written in a preview is written on the live site too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Database {
    /// The site has none outside its servers, or no server that answered says so.
    NotSeen,
    /// The preview uses the database of the live site.
    Shared,
}

/// Asks the servers that took the preview links of `host` until they have loaded them, for at most [`PREVIEW_LOADS`], and puts what is left into
/// their rows: one that still loads is open with [`Cause::Preparing`]. The last part names those of `versions` whose app has visitors of the site
/// on one of the servers.
fn previews_loaded(env: &Env, home: &Home, answers: Answers<()>, host: &str, versions: &[u64]) -> (Answers<()>, Database, Vec<u64>) {
    let links = versions.len();
    let began = std::time::Instant::now();
    let took: Vec<String> = answers.split().done.into_iter().map(|(server, ())| server.to_string()).collect();
    let mut database = Database::NotSeen;
    let mut visited: Vec<u64> = Vec::new();
    loop {
        let listing = listing_of(env, home, &took, host);
        let look = |server: &str| -> Option<Left> {
            let row = match &listing {
                Ok(listing) => listing.proxies.iter().find(|one| one.proxy == server).map_or_else(|| Err("it is not in the list".to_string()), |one| one.sites.as_ref().map_err(Clone::clone)),
                Err(failure) => Err(failure.message.clone()),
            };
            match row.map(|sites| sites.iter().find(|info| info.host == host)) {
                Err(why) => Some(Left::Open(Reason::new(Cause::NotSeen, format!("it took the link and did not say whether it loaded the version: {why}")))),
                Ok(None) => Some(Left::Undone(Reason::new(Cause::NoSite, format!("this server has no site {host}")))),
                Ok(Some(info)) => match (&info.monitor.gives, info.previews.loaded) {
                    (sitelist::Runs::NoServer, _) => Some(Left::Undone(Reason::new(Cause::NoServer, "azproxy does not run there"))),
                    (sitelist::Runs::Gives(_) | sitelist::Runs::NotSaid, None) => Some(Left::Open(Reason::new(Cause::NotSeen, "it does not say whether it loaded the version"))),
                    (sitelist::Runs::Gives(_) | sitelist::Runs::NotSaid, Some(loaded)) if loaded < links => Some(Left::Open(Reason::new(Cause::Preparing, "it still loads the version"))),
                    (sitelist::Runs::Gives(_) | sitelist::Runs::NotSaid, Some(_)) => None,
                },
            }
        };
        let left: Vec<(&String, Option<Left>)> = took.iter().map(|server| (server, look(server))).collect();
        if let Ok(listing) = &listing {
            let outside = listing.proxies.iter().filter_map(|one| one.sites.as_ref().ok()).flatten().any(|info| info.host == host && info.services.relay.is_some());
            if outside {
                database = Database::Shared;
            }
            let infos: Vec<&sitelist::SiteInfo> = listing.proxies.iter().filter_map(|one| one.sites.as_ref().ok()).flatten().filter(|info| info.host == host && info.services.app.is_some()).collect();
            visited = versions.iter().copied().filter(|version| infos.iter().any(|info| info.gives_to_visitors(*version))).collect();
        }
        let loads = left.iter().any(|(_, left)| matches!(left, Some(Left::Open(reason)) if reason.why == Cause::Preparing));
        if !loads || began.elapsed() >= PREVIEW_LOADS {
            let seen = answers.then(|server, ()| Answer::with_left((), left.iter().find(|(name, _)| *name == server).and_then(|(_, left)| left.clone()).into_iter().collect()));
            return (seen, database, visited);
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

fn site_preview(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let home = home_of(env)?;
    let told = parsed;
    let parsed = &pointed("site preview", told, &home)?;
    let mut servers = Servers::new(parsed, env);
    let host = match parsed.value("site") {
        Some(host) => host_of_site("site preview", host)?.to_string(),
        None => servers.only_site("site preview")?,
    };
    let host = host.as_str();
    let versions = parsed.values("version");
    let mut grants: Vec<PreviewGrant> = Vec::new();
    let mut links: Vec<(u64, String)> = Vec::new();
    let mut minutes = 0u64;
    if parsed.has("revoke") {
        if !versions.is_empty() || parsed.has("minutes") {
            return Err(Failure::usage("site preview: --revoke takes no --version and no --minutes"));
        }
    } else {
        if versions.len() > MAX_GRANTS {
            return Err(Failure::usage(format!("site preview: a site has at most {MAX_GRANTS} grants")));
        }
        let least = MIN_GRANT_SECONDS / 60;
        let most = MAX_GRANT_SECONDS / 60;
        minutes = match parsed.value("minutes") {
            Some(text) => text.parse::<u64>().ok().filter(|minutes| (least..=most).contains(minutes)).ok_or_else(|| Failure::usage(format!("site preview: --minutes is a whole number from {least} (one minute) to {most} (7 days)")))?,
            None => 60,
        };
        let until = env.now + minutes * 60;
        // Without --version the browser sees the version that is next to be rolled out: the one of the share that is on, or
        // the newest staged one.
        let mut named: Vec<(u64, [u8; 32])> = Vec::new();
        if versions.is_empty() {
            let one = servers.held("site preview", host)?.default_new().map_err(|why| Failure::new(exit::REFUSED, "nothing-to-preview", format!("site preview: {why}")))?;
            named.push((one.version, root_of_ref("site preview", &one)?));
        }
        for text in versions {
            let number = build_number("site preview", "version", text)?;
            named.push((number, servers.root_of(&home, host, number)?));
        }
        for (number, root) in named {
            let token = random::hex_token(&mut azul_crypto::rng::OsRng, 16)?;
            grants.push(PreviewGrant { root, token: plan::token_hash(host, &token), until });
            links.push((number, format!("https://{host}/?azp-preview={token}")));
        }
    }
    let aims = aims_of("site preview", parsed, &home)?;
    let answers = send_records_each(parsed, env, &aims, &home, &[Body::Preview { host: host.to_string(), grants }], false, out, err)?;
    let seen = if links.is_empty() {
        match (answers.all_done(), parsed.has("out")) {
            (Some(_proof), false) => say(out, &format!("every preview link of {host} is taken back; a browser that holds a cookie of one gets a page that says so, with the way to the site\n"))?,
            (Some(_proof), true) => {}
            (None, _) => {
                say(out, &shows::words_of(host, &answers))?;
                say(out, &format!("{host}: a preview link that was given out still opens on the servers that did not take it back, until its time is over. Run it again: azproxy site preview {host} --revoke{}\n", scope_words(parsed)))?;
            }
        }
        answers
    } else {
        // Records that go to a file, or to a folder on this computer, wait for a proxy that nobody asks here.
        let numbers: Vec<u64> = links.iter().map(|(number, _)| *number).collect();
        let (seen, database, visited) = if parsed.has("out") || parsed.has("root") { (answers, Database::NotSeen, Vec::new()) } else { previews_loaded(env, &home, answers, host, &numbers) };
        env.heard.note(&seen);
        let loads = |answer: &Answer<()>| matches!(answer, Answer::Partly { left, .. } if left.iter().any(|part| part.reason().why == Cause::Preparing));
        let late: Vec<&str> = seen.rows().iter().filter(|(_, answer)| loads(answer)).map(|(server, _)| server.as_str()).collect();
        if !late.is_empty() {
            return Err(Failure::new(exit::TRY_LATER, "preview-not-loaded", format!("site preview: {} did not load the version for the link in {} seconds, so the link is not given out: azproxy status{}, then make it again", late.join(", "), PREVIEW_LOADS.as_secs(), scope_words(parsed))));
        }
        if seen.all_done().is_none() {
            say(out, &shows::words_of(host, &seen))?;
        }
        if seen.split().done.is_empty() {
            say(out, &format!("{host}: no server opens the link, so it is not given out\n"))?;
            next_line(out, &format!("azproxy status{}", scope_words(parsed)))?;
            return Ok(seen.end().code());
        }
        for (number, link) in &links {
            say(out, &format!("version {number}: {link}\n"))?;
        }
        for number in visited {
            say(out, &format!("Visitors of the site get version {number} as well, so it is no copy: what is done with its link is done on the live site, and its mails go out.\n"))?;
        }
        if database == Database::Shared {
            say(out, "This site has a database outside its servers, and the preview uses the same one: what is written or deleted in the preview is so on the live site, at once.\n")?;
        }
        say(out, &format!("Open each link once in the browser that is to see that version. The links work for {minutes} minutes once the proxies have the records. They are shown here only: nothing keeps a copy of the tokens. This run replaced every earlier grant of {host}.\n"))?;
        seen
    };
    env.heard.note(&seen);
    if parsed.value("out").is_none() {
        next_line(out, &format!("azproxy site list{}", scope_words(parsed)))?;
    }
    Ok(seen.end().code())
}

/// `site approve HOST FILE.sdt` and `site approve HOST off`: which build an admin lets on a site ([`crate::approval`]).
fn site_approve(parsed: &Parsed, env: &Env, rest: &[&str], out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let [host, what] = rest else {
        return Err(Failure::usage("site approve: say the host and the file: site approve HOST FILE.sdt (or off). Try: azproxy help site"));
    };
    let host = host_of_site("site approve", host)?;
    let build = if *what == "off" {
        if parsed.has("later") {
            return Err(Failure::usage("site approve: --later goes with a file"));
        }
        None
    } else {
        let Subject::File(file) = look_at(what, &Limits::default())? else {
            return Err(Failure::usage("site approve: give the .sdt file of the build, not a folder"));
        };
        if !file.meta.site.hosts.iter().any(|named| named == host) {
            return Err(Failure::new(exit::REFUSED, "other-host", format!("site approve: {what} is a page of {}, not of {host}", file.meta.site.hosts.join(", "))));
        }
        Some(records::ApprovedBuild { publisher: file.sig.publisher, root: file.build_id, later: parsed.has("later") })
    };
    let home = home_of(env)?;
    let aims = aims_of("site approve", parsed, &home)?;
    let answers = send_records_all(parsed, env, &aims, &home, &[Body::Approval { host: host.to_string(), build: build.clone() }], false, out, err)?;
    // A server that joins the network gets it before it gets a file, and AzWorkspace sees who the site was given to last. An approval that no
    // server took, and none can have taken, is not remembered.
    if answers.rows().iter().any(|(_, answer)| outcome::may_have(answer)) {
        crate::approval::remember(&home, host, build.as_ref())?;
        site_changed(env, &home, parsed.value("network"), host, &|site| site.approval.clone_from(&build), err);
    }
    Ok(answers.end().code())
}

fn site_ask_again(parsed: &Parsed, env: &Env, rest: &[&str], out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let [host, key] = rest else {
        return Err(Failure::usage("site ask-again: say the host and the publisher: site ask-again HOST PUBLISHER (64 hexadecimal digits; azproxy site show HOST names it). Try: azproxy help site"));
    };
    let host = host_of_site("site ask-again", host)?;
    let publisher = azlin_sdt::text::unhex::<32>(key).ok_or_else(|| Failure::usage(format!("site ask-again: {key:?} is no publisher: 64 hexadecimal digits, as azproxy site show {host} --json names it")))?;
    let home = home_of(env)?;
    let aims = aims_of("site ask-again", parsed, &home)?;
    // first here: a server that joins now, or one that does not answer, never gets the old rule from this computer
    crate::approval::remember_ended(&home, host, &publisher)?;
    Ok(send_records_all(parsed, env, &aims, &home, &[Body::AskAgain { host: host.to_string(), publisher }], false, out, err)?.end().code())
}

/// `site pause HOST` and `site go-on HOST`: the word of the owner to every server of a network ([`crate::pause`]).
#[cfg(feature = "install")]
fn site_pause(parsed: &Parsed, env: &Env, rest: &[&str], paused: bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let command = if paused { "site pause" } else { "site go-on" };
    let [host] = rest else { return Err(Failure::usage(format!("{command}: say one host: {command} pages.example.org --network main. Try: azproxy help site"))) };
    let host = host_of_site(command, host)?;
    let Some(network) = parsed.value("network") else { return Err(Failure::usage(format!("{command}: say the network: every server of it hears the same (--network NAME; azproxy network lists them)"))) };
    for flag in ["proxy", "root", "out", "valid-days", "later"] {
        if parsed.has(flag) || parsed.value(flag).is_some() {
            return Err(Failure::usage(format!("{command}: --{flag} does not apply to it. Try: azproxy help site")));
        }
    }
    let home = home_of(env)?;
    let members = networks::members_of(&home, network)?.members;
    let answers = crate::pause::tell(&CliSsh::of(env), &home, network, host, paused, &members, env.now, &mut azul_crypto::rng::OsRng)?;
    env.heard.note(&answers);
    outcome::say_troubles(&answers, err);
    say(out, &format!("{host}: {}\n", outcome::summary(&answers, if paused { "servers have it paused" } else { "servers show it again" })))?;
    Ok(answers.end().code())
}

#[cfg(not(feature = "install"))]
fn site_pause(_parsed: &Parsed, _env: &Env, _rest: &[&str], _paused: bool, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
    Err(Failure::usage("site pause: this program is the one of a server; the owner's computer says it"))
}

fn site_pin(parsed: &Parsed, env: &Env, rest: &[&str], out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let [host, word] = rest else {
        return Err(Failure::usage("site pin: say the host and on or off: site pin HOST on (or off). Try: azproxy help site"));
    };
    let host = host_of_site("site pin", host)?;
    let pinned = match *word {
        "on" => true,
        "off" => false,
        other => return Err(Failure::usage(format!("site pin: {other:?} is not a choice: on or off"))),
    };
    let home = home_of(env)?;
    let aims = aims_of("site pin", parsed, &home)?;
    Ok(send_records_all(parsed, env, &aims, &home, &[Body::Pin { host: host.to_string(), pinned }], false, out, err)?.end().code())
}

/// `site client HOST on|reload|off|clean`: the owner's word to the browsers that keep the site.
fn site_client(parsed: &Parsed, env: &Env, rest: &[&str], out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let [host, word] = rest else {
        return Err(Failure::usage("site client: say the host and on, reload, off or clean: site client HOST off. Try: azproxy help site"));
    };
    let host = host_of_site("site client", host)?;
    let order = Order::of_word(word).ok_or_else(|| Failure::usage(format!("site client: {word:?} is not a choice: on, reload, off or clean")))?;
    let home = home_of(env)?;
    let aims = aims_of("site client", parsed, &home)?;
    Ok(send_records_all(parsed, env, &aims, &home, &[Body::Client { host: host.to_string(), order }], false, out, err)?.end().code())
}

fn site_pinned(parsed: &Parsed, env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    for flag in ["out", "yes"] {
        if parsed.has(flag) {
            return Err(Failure::usage(format!("site pinned: --{flag} does not apply to it. Try: azproxy help site")));
        }
    }
    let (listing, scope, network) = site_listing(parsed, env, None)?;
    if parsed.has("json") {
        let proxies: Vec<serde_json::Value> = listing
            .proxies
            .iter()
            .map(|proxy| match &proxy.sites {
                Ok(sites) => {
                    let pinned: Vec<serde_json::Value> = sites.iter().filter(|site| site.pinned).map(sitelist::SiteInfo::to_json).collect();
                    let mut obj = serde_json::json!({ "name": proxy.proxy, "address": proxy.address, "reachable": true, "pinned": pinned, "error": serde_json::Value::Null });
                    if let Some(memory) = &proxy.memory {
                        obj["memory"] = memory.to_json();
                    }
                    obj
                }
                Err(why) => serde_json::json!({ "name": proxy.proxy, "address": proxy.address, "reachable": false, "pinned": serde_json::Value::Null, "error": why }),
            })
            .collect();
        say(out, &crate::json::pretty(&with_network(serde_json::json!({ "proxies": proxies }), network.as_deref())))?;
    } else {
        for proxy in &listing.proxies {
            match &proxy.sites {
                Err(why) => say(out, &format!("{}   DOWN   {why}\n", proxy.proxy))?,
                Ok(sites) => {
                    let mem_text = proxy.memory.as_ref().map_or_else(String::new, |mem| {
                        format!(
                            "   pin budget {} used {} headroom {} evictions {}",
                            sitelist::bytes_text(mem.pin_budget_bytes),
                            sitelist::bytes_text(mem.pinned_used_bytes),
                            sitelist::bytes_text(mem.surge_headroom_bytes),
                            mem.evictions
                        )
                    });
                    say(out, &format!("{}{mem_text}\n", proxy.proxy))?;
                    let pinned: Vec<&sitelist::SiteInfo> = sites.iter().filter(|site| site.pinned).collect();
                    if pinned.is_empty() {
                        say(out, "  (no pinned sites)\n")?;
                    } else {
                        for site in pinned {
                            say(
                                out,
                                &format!(
                                    "  {}   index {}   bodies {}   cache {}\n",
                                    site.host,
                                    sitelist::bytes_text(site.memory_index_bytes),
                                    sitelist::bytes_text(site.memory_body_bytes),
                                    sitelist::bytes_text(site.app_cache_bytes)
                                ),
                            )?;
                        }
                    }
                }
            }
        }
        next_line(out, &format!("azproxy site list{scope}"))?;
    }
    Ok(if listing.proxies.iter().any(|proxy| proxy.sites.is_err()) { exit::TRY_LATER } else { exit::OK })
}

fn set_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    if parsed.value("runs-on").is_some() {
        return crate::relay::command::set_seat(parsed, env, out);
    }
    if parsed.value("site").is_some() || parsed.value("secret").is_some() {
        return crate::relay::command::set_secret(parsed, env, out);
    }
    let words: Vec<&str> = parsed.positionals.iter().map(String::as_str).collect();
    let settings = issue::settings_of(&words)?;
    let home = home_of(env)?;
    let aims = aims_of("set", parsed, &home)?;
    let answers = send_records_each(parsed, env, &aims, &home, &[Body::Proxy { limits: settings }], !parsed.has("no-restart"), out, err)?;
    env.heard.note(&answers);
    if parsed.value("out").is_none() {
        next_line(out, &format!("azproxy status{}", scope_words(parsed)))?;
    }
    Ok(answers.end().code())
}

fn relay_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
    crate::relay::command::run(parsed, env, out)
}

fn control_link_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let remove = parsed.has("remove");
    let link = match (parsed.positionals.first(), remove) {
        (Some(_), true) => return Err(Failure::usage("control-link: give a link or --remove, not both")),
        (None, false) => return Err(Failure::usage("control-link: the link is needed, or --remove. Try: azproxy help control-link")),
        (link, _) => link.map(String::as_str),
    };
    match (parsed.value("proxy"), parsed.value("root")) {
        (Some(_), Some(_)) => Err(Failure::usage("control-link: give --proxy or --root, not both")),
        (None, None) => Err(Failure::usage("control-link: say which proxy: --proxy NAME (installed from this computer) or --root DIR (running on this computer)")),
        (None, Some(root)) => {
            let store = Store::open(Path::new(root))?;
            match link {
                Some(text) => {
                    let found = pull::set_link(&store, text)?;
                    changes::note_or_say(store.base_root(), env.now, &Change { who: &changes::login(env), what: changes::what::CONTROL_LINK, name: "on", ..Change::default() });
                    say(out, &format!("this proxy takes records from the bundle at {}\nNext: azproxy status --root {}\n", found.endpoint(), store.base_root().display()))?;
                }
                None if pull::clear_link(&store)? => {
                    changes::note_or_say(store.base_root(), env.now, &Change { who: &changes::login(env), what: changes::what::CONTROL_LINK, name: "off", ..Change::default() });
                    say(out, "this proxy follows no control link now; what it applied stays applied\n")?;
                }
                None => say(out, "this proxy followed no control link\n")?,
            }
            Ok(exit::OK)
        }
        (Some(name), None) => control_link_proxy(name, link, env, out, err),
    }
}

#[cfg(feature = "install")]
fn control_link_proxy(name: &str, link: Option<&str>, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    // The link is read here first, so that the server is sent a link that is known to be one.
    let endpoint = link.map(|text| pull::check_link(text).map(|found| found.endpoint())).transpose()?;
    let home = home_of(env)?;
    let ssh = CliSsh::of(env);
    pull::link_remote(&ssh, &home, name, endpoint.as_deref(), out, err)?;
    Ok(exit::OK)
}

#[cfg(not(feature = "install"))]
fn control_link_proxy(_name: &str, _link: Option<&str>, _env: &Env, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

fn status_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let named = match (parsed.positionals.first().map(String::as_str), parsed.value("proxy")) {
        (Some(_), Some(_)) => return Err(Failure::usage("status: name the server once: status NAME, or --proxy NAME")),
        (Some(name), None) | (None, Some(name)) => Some(name),
        (None, None) => None,
    };
    let network = parsed.value("network");
    let local = parsed.has("root") || parsed.has("config");
    if [named.is_some(), network.is_some(), local].iter().filter(|given| **given).count() > 1 {
        return Err(Failure::usage("status: give --proxy, --network or --root, only one of them"));
    }
    if parsed.has("long") && parsed.has("json") {
        return Err(Failure::usage("status: --json is for the short status; --long is the text of each server as it prints it"));
    }
    // On a server, where nothing was installed from, the status is the one of the proxy that runs there.
    if local || (named.is_none() && network.is_none() && !has_servers(env)) {
        if !local && !parsed.has("json") && !settings_of(parsed)?.root.exists() {
            say(out, "no server yet\nNext: azproxy install USER@HOST\n")?;
            return Ok(exit::OK);
        }
        let (config, store) = resolve(parsed)?;
        let limits = limits_of(parsed, &config)?;
        if parsed.has("json") {
            let listing = sitelist::list_root(&store, env.now, parsed.value("site"))?;
            say(out, &crate::json::pretty(&listing.to_json()))?;
        } else {
            commands::status(&store, &config, &limits, env.now, parsed.value("site"), out)?;
        }
        return Ok(exit::OK);
    }
    need_ssh()?;
    if parsed.has("long") {
        let site = parsed.value("site");
        return match (named, network) {
            (Some(name), None) => status_proxy(name, site, env, out),
            (None, Some(network)) => {
                let net = networks::members_of(&home_of(env)?, network)?;
                let answers = networks::for_each(&net.members, out, err, &mut |name, out, _| outcome::of(say(out, &format!("== {name} ==\n")).and_then(|()| status_proxy(name, site, env, out))));
                say_rows(&answers, network, "proxies answered", out, err)?;
                Ok(answers.end().code())
            }
            _ => Err(Failure::usage("status --long: say which server: azproxy status --long NAME, or --network NAME")),
        };
    }
    status_overview(parsed, env, named, network, out)
}

/// Direct HTTPS reachability check from this computer for `azproxy check`.
#[cfg(feature = "install")]
fn check_https_reachability(host: &str, found: &[std::net::IpAddr]) -> Result<crate::check::Reachability, String> {
    use azul_storage::{CallLimits, ExpectedBody, HttpCall, Method, RequestTimeout, Transport};
    use std::time::Duration;

    let Some(first) = found.first().copied() else {
        return Err("no DNS address to connect to".to_string());
    };
    let sock = std::net::SocketAddr::new(first, 443);
    let (tls_ok, tls_note) = match crate::certlook::shown(host, sock, crate::certlook::browser_roots(), Duration::from_secs(5)) {
        Ok(Some(cert)) if cert.trusted => (true, "trusted".to_string()),
        Ok(Some(_)) => (false, "self-signed or untrusted certificate".to_string()),
        Ok(None) => (false, "no certificate presented".to_string()),
        Err(failure) => return Err(failure.message),
    };
    let transport = azdrive_cli::transport::UreqTransport::new();
    let call = HttpCall {
        method: Method::Get,
        url: format!("https://{host}/"),
        headers: vec![("Host".to_string(), host.to_string())],
        body: Vec::new(),
        content_type: String::new(),
        limits: CallLimits { timeout: RequestTimeout::Overall(Duration::from_secs(5)), answer: ExpectedBody::Stream { max: 64 * 1024 } },
    };
    let (status, vary_cookie, set_cookie) = match transport.send(&call) {
        Ok(reply) => {
            let vary_cookie = reply
                .headers
                .iter()
                .any(|(k, v)| k.eq_ignore_ascii_case("vary") && v.split(',').any(|tok| tok.trim().eq_ignore_ascii_case("cookie")));
            let set_cookie = reply.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("set-cookie"));
            (Some(reply.status), vary_cookie, set_cookie)
        }
        Err(_) => (None, false, false),
    };
    Ok(crate::check::Reachability { status, tls_ok, tls_note, vary_cookie, set_cookie })
}

/// `check --site HOST`: the findings of [`crate::check`] for the site on every server of its network.
#[cfg(feature = "install")]
fn check_command(parsed: &Parsed, env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    let host = parsed.value("site").ok_or_else(|| Failure::usage("check: say which site: azproxy check --site HOST"))?;
    let home = home_of(env)?;
    let network = match parsed.value("network") {
        Some(network) => network.to_string(),
        None => network_for("check", &home, Some(host))?,
    };
    let (members, scope) = (networks::members_of(&home, &network)?.members, sitelist::Scope::Network(network.clone()));
    let resolve = env.resolve.unwrap_or(crate::mesh::system_resolve);
    let mut servers = Vec::with_capacity(members.len());
    for name in &members {
        let record = home.record(name)?;
        let (_, login_host) = crate::home::split_login(&record.login)?;
        let bare = login_host.trim_start_matches('[').trim_end_matches(']');
        let addresses = bare.parse::<std::net::IpAddr>().map_or_else(|_| resolve(bare), |address| vec![address]);
        servers.push(crate::check::Server { name: name.clone(), addresses });
    }
    need_ssh()?;
    let ssh = CliSsh::default();
    let listing = sitelist::listing(&ssh, &home, &scope, Some(host), env.now)?;
    let rows: Vec<(String, Result<Option<sitelist::SiteInfo>, String>)> = listing.proxies.iter().map(|proxy| (proxy.proxy.clone(), proxy.sites.clone().map(|sites| sites.into_iter().find(|site| site.host == host)))).collect();
    let found = resolve(host);
    let reachability = if found.is_empty() { None } else { Some(check_https_reachability(host, &found)) };
    let dns = if found.is_empty() { Err("the lookup of this computer finds none".to_string()) } else { Ok(found) };
    let built = crate::builds::read(&home, host)?.last().map(|build| (build.version, azlin_sdt::text::hex(&build.root)));
    let facts = crate::check::Facts { host, network: &network, servers: &servers, dns, rows: &rows, built, publisher: None, reachability };
    let (text, fine) = crate::check::render(host, &network, &servers, &crate::check::findings(&facts));
    say(out, &text)?;
    Ok(if fine { exit::OK } else { exit::FAILED })
}

#[cfg(not(feature = "install"))]
fn check_command(_parsed: &Parsed, _env: &Env, _out: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

/// Validates and reads optional `--dns NAME --token - [--replace]` flags on `deploy`.
#[cfg(feature = "install")]
fn deploy_dns_request(parsed: &Parsed, env: &Env) -> Result<Option<(crate::steer::DnsAsk, Option<azworkspace_core::stalwart_plan::Secret>, bool)>, Failure> {
    let dns_ask = crate::steer::DnsAsk::read(parsed)?;
    let token = dns_token(parsed, env)?;
    let replace = parsed.has("replace");
    match (dns_ask.name.is_some(), token, replace) {
        (false, None, false) => Ok(None),
        (false, None, true) => Err(Failure::usage("deploy: --replace needs --dns NAME or --token - < TOKEN-FILE")),
        (_, token, replace) => Ok(Some((dns_ask, token, replace))),
    }
}

/// Resolves the wanted `(IpAddr, server_name)` list for `network`: uses the signed server list if present,
/// otherwise resolves each member's login address from the local home records.
#[cfg(feature = "install")]
fn wanted_for_network(home: &Home, env: &Env, network: &str) -> Result<Vec<(std::net::IpAddr, String)>, Failure> {
    if let Some(list) = crate::serverlist::saved(home, network)?.list() {
        return Ok(crate::steer::wanted(&list));
    }
    let members = networks::members_of(home, network)?.members;
    let resolve = env.resolve.unwrap_or(crate::mesh::system_resolve);
    let mut wanted = Vec::new();
    for name in members {
        let record = home.record(&name)?;
        let (_, login_host) = crate::home::split_login(&record.login)?;
        let bare = login_host.trim_start_matches('[').trim_end_matches(']');
        let addresses = bare.parse::<std::net::IpAddr>().map_or_else(|_| resolve(bare), |address| vec![address]);
        for addr in addresses {
            wanted.push((addr, name.clone()));
        }
    }
    Ok(wanted)
}

/// Builds provider-aware guidance when DNS for `name` needs adjusting and no token was supplied.
#[cfg(feature = "install")]
fn missing_dns_token_guidance(name: &str, current: &[std::net::IpAddr], wanted: &[(std::net::IpAddr, String)]) -> String {
    let reason = if current.is_empty() {
        "currently has no address".to_string()
    } else {
        let now: Vec<String> = current.iter().map(ToString::to_string).collect();
        format!("currently points to {}", now.join(", "))
    };
    let ns_hosts = crate::steer::lookup_ns_hosts(name);
    let provider = crate::steer::detect_dns_provider(&ns_hosts);
    let wanted_ips: Vec<String> = wanted.iter().map(|(addr, _)| addr.to_string()).collect();
    crate::steer::dns_token_guidance(provider, name, &wanted_ips, &reason)
}

/// Shared DNS sync helper used by both `azproxy deploy` and `azproxy dns sync`.
/// When `token` is `None`, checks existing DNS records first: skips without a token if they already match,
/// or returns provider-aware token guidance if an adjustment is needed.
#[cfg(feature = "install")]
fn sync_network_dns(home: &Home, env: &Env, network: &str, dns_ask: &crate::steer::DnsAsk, token: Option<azworkspace_core::stalwart_plan::Secret>, replace: bool, out: &mut dyn Write) -> Result<Option<crate::steer::Wrote>, Failure> {
    let name = match &dns_ask.name {
        Some(name) => name.clone(),
        None => crate::steer::name_of(home, network)?.ok_or_else(|| Failure::usage(format!("the network {network} has no DNS name yet: give it once with --dns NAME (or --to NAME)")))?,
    };
    let wanted = wanted_for_network(home, env, network)?;
    let Some(token) = token else {
        let resolve = env.resolve.unwrap_or(crate::mesh::system_resolve);
        let current = resolve(&name);
        if crate::steer::dns_matches(&current, &wanted) {
            if dns_ask.name.is_some() && crate::serverlist::saved(home, network)?.list().is_some() {
                crate::steer::save_name(home, network, &name)?;
            }
            say(out, &format!("DNS: {name} already matches the network servers; skipped (no token needed)\n"))?;
            return Ok(None);
        }
        return Err(Failure::usage(missing_dns_token_guidance(&name, &current, &wanted)));
    };
    let transport = azdrive_cli::transport::UreqTransport::new();
    let wrote = crate::steer::write_records_with(&transport, cloudflare_endpoints(env), token, &name, &wanted, replace)?;
    if dns_ask.name.is_some() && crate::serverlist::saved(home, network)?.list().is_some() {
        crate::steer::save_name(home, network, &name)?;
    }
    say(out, &wrote.line())?;
    Ok(Some(wrote))
}

/// `azproxy dns (plan | sync) [--network NAME | --site HOST] --to NAME [--token -] [--replace] [--json]`.
#[cfg(feature = "install")]
fn dns_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
    let action = parsed.positionals.first().map(String::as_str).ok_or_else(|| Failure::usage("dns: say plan or sync: azproxy dns (plan | sync) --to NAME [--token - < TOKEN-FILE]"))?;
    if action != "plan" && action != "sync" {
        return Err(Failure::usage(format!("dns: unknown action {action:?}: give plan or sync")));
    }
    if action == "plan" && parsed.has("replace") {
        return Err(Failure::usage("dns plan: --replace goes with dns sync"));
    }
    let home = home_of(env)?;
    let network = match parsed.value("network") {
        Some(network) => network.to_string(),
        None => network_for("dns", &home, parsed.value("site"))?,
    };
    let dns_name = match parsed.value("to") {
        Some(raw) => {
            let name = raw.trim_end_matches('.').to_ascii_lowercase();
            if !crate::store::valid_site_name(&name) || !name.contains('.') {
                return Err(Failure::usage(format!("--to: {name:?} is no host name: lower case letters, digits, - and ., with at least one dot (for example main.pages.example.org)")));
            }
            name
        }
        None => crate::steer::name_of(&home, &network)?.ok_or_else(|| Failure::usage(format!("dns {action}: give --to NAME (network {network} has no saved DNS name)")))?,
    };
    let token = dns_token(parsed, env)?;
    let wanted = wanted_for_network(&home, env, &network)?;
    match action {
        "plan" => {
            let Some(token) = token else {
                let resolve = env.resolve.unwrap_or(crate::mesh::system_resolve);
                let current = resolve(&dns_name);
                if crate::steer::dns_matches(&current, &wanted) {
                    if parsed.has("json") {
                        let json = serde_json::json!({ "name": dns_name, "skipped": true, "reason": "already matches network servers" });
                        say(out, &format!("{}\n", crate::json::pretty(&json)))?;
                    } else {
                        say(out, &format!("DNS plan: {dns_name} already matches the network servers; nothing to change (no token needed)\n"))?;
                    }
                    return Ok(exit::OK);
                }
                return Err(Failure::usage(missing_dns_token_guidance(&dns_name, &current, &wanted)));
            };
            let transport = azdrive_cli::transport::UreqTransport::new();
            let plan = crate::steer::plan_records(&transport, cloudflare_endpoints(env), token, &dns_name, &wanted)?;
            if parsed.has("json") {
                say(out, &format!("{}\n", crate::json::pretty(&plan.to_json())))?;
            } else {
                say(out, &plan.lines())?;
            }
            Ok(exit::OK)
        }
        "sync" => {
            let dns_ask = crate::steer::DnsAsk { name: Some(dns_name.clone()) };
            let replace = parsed.has("replace");
            if parsed.has("json") {
                let mut sink = std::io::sink();
                let wrote = sync_network_dns(&home, env, &network, &dns_ask, token, replace, &mut sink)?;
                let json = match wrote {
                    Some(wrote) => wrote.to_json(),
                    None => serde_json::json!({ "name": dns_name, "skipped": true, "reason": "already matches network servers" }),
                };
                say(out, &format!("{}\n", crate::json::pretty(&json)))?;
            } else {
                sync_network_dns(&home, env, &network, &dns_ask, token, replace, out)?;
            }
            Ok(exit::OK)
        }
        _ => Err(Failure::usage("dns: give plan or sync")),
    }
}

#[cfg(not(feature = "install"))]
fn dns_command(_parsed: &Parsed, _env: &Env, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

/// Whether this computer has installed azproxy on a server (so `status` asks them, not a proxy that runs here).
#[cfg(feature = "install")]
fn has_servers(env: &Env) -> bool {
    env.home.as_ref().is_some_and(|dir| !Home::new(dir.clone()).names().is_empty())
}

#[cfg(not(feature = "install"))]
fn has_servers(_env: &Env) -> bool {
    false
}

/// `status`: one line for each server, and one sentence about how they stand.
#[cfg(feature = "install")]
fn status_overview(parsed: &Parsed, env: &Env, named: Option<&str>, network: Option<&str>, out: &mut dyn Write) -> Result<i32, Failure> {
    let scope = match (named, network) {
        (Some(name), _) => sitelist::Scope::Proxy(name.to_string()),
        (None, Some(network)) => sitelist::Scope::Network(network.to_string()),
        (None, None) => sitelist::Scope::All,
    };
    let home = home_of(env)?;
    let ssh = CliSsh::of(env);
    let listing = sitelist::listing(&ssh, &home, &scope, parsed.value("site"), env.now)?;
    let (flags, shared) = sitelist::scope_words(&home, &scope, &listing);
    let mesh = network.map(|name| crate::mesh::Mesh::new(&home, name, &listing));
    let dns = match network {
        Some(name) => dns_status(&home, name, &listing, env.resolve.unwrap_or(crate::mesh::system_resolve))?,
        None => None,
    };
    let open = account::open_lines(&home);
    if parsed.has("json") {
        let mut value = with_network(listing.to_json(), shared.as_deref());
        if let Some(mesh) = &mesh {
            let picture = mesh.to_json();
            value["members"] = picture["members"].clone();
            value["orders"] = picture["orders"].clone();
        }
        if let Some((name, line)) = &dns {
            value["dns"] = serde_json::json!({ "name": name, "problem": line.as_deref().map(str::trim_end) });
        }
        value["acme_open"] = serde_json::json!(open);
        say(out, &crate::json::pretty(&value))?;
    } else {
        let mut extra = mesh.map_or_else(String::new, |mesh| mesh.lines());
        for proxy in listing.proxies.iter().filter(|_| network.is_some()) {
            if let Some(seen) = &proxy.peers {
                extra.push_str(&crate::peers::lines(&proxy.proxy, seen));
            }
        }
        if let Some((_, Some(line))) = &dns {
            extra.push_str(line);
        }
        extra.push_str(&acme_open_text(&open));
        say(out, &listing.status_text_with(shared.as_deref(), &flags, &extra))?;
    }
    Ok(if listing.proxies.iter().any(|proxy| proxy.sites.is_err()) { exit::TRY_LATER } else { exit::OK })
}

/// The DNS name of `network` and the line `DNS: ...` when an address in it is dead or one is missing (`None` for the line when the
/// name is as it should be); `None` for a network that has no DNS name.
#[cfg(feature = "install")]
fn dns_status(home: &Home, network: &str, listing: &sitelist::Listing, resolve: crate::mesh::Resolve) -> Result<Option<(String, Option<String>)>, Failure> {
    let Some(name) = crate::steer::name_of(home, network)? else { return Ok(None) };
    let names: Vec<String> = listing.proxies.iter().map(|proxy| proxy.proxy.clone()).collect();
    let pointing = crate::mesh::Pointing::read(home, &name, &names, resolve)?;
    let seen: Vec<crate::steer::Seen> = pointing
        .servers
        .iter()
        .map(|(server, addresses)| crate::steer::Seen {
            name: server.clone(),
            login: home.record(server).map(|record| record.login).unwrap_or_default(),
            addresses: addresses.clone(),
            answered: listing.proxies.iter().any(|proxy| proxy.proxy == *server && proxy.sites.is_ok()),
        })
        .collect();
    let line = crate::steer::status_line(&name, network, &pointing.host, &seen);
    Ok(Some((name, line)))
}

#[cfg(not(feature = "install"))]
fn status_overview(_parsed: &Parsed, _env: &Env, _named: Option<&str>, _network: Option<&str>, _out: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

/// The JSON of a listing with the network its servers share (`null` for none).
fn with_network(mut value: serde_json::Value, network: Option<&str>) -> serde_json::Value {
    value["network"] = serde_json::json!(network);
    value
}

#[cfg(feature = "install")]
fn status_proxy(name: &str, site: Option<&str>, env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    use azworkspace_core::ssh::Target;

    use crate::{
        home::split_login,
        remote::{trust_host, Remote, SCRIPT_SECONDS},
        unit::BINARY_PATH,
    };
    let home = home_of(env)?;
    let record = home.record(name)?;
    let instance = record.server()?;
    let config = instance.config_flag();
    let (user, host) = split_login(&record.login)?;
    let ssh = CliSsh::of(env);
    let target = Target { host: host.to_string(), port: record.ssh_port, user: user.to_string(), key_path: record.key.clone(), known_hosts: home.known_hosts() };
    let remote = Remote::new(&ssh, target);
    remote.validate()?;
    trust_host(&ssh, &home, host, record.ssh_port, None, &mut |_| false)?;
    let only = match site {
        Some(host) if crate::store::valid_site_name(host) => format!(" --site {host}"),
        Some(host) => return Err(Failure::usage(format!("{host:?} is not a host name: use lower case letters, digits, - and . (for example pages.example.org)"))),
        None => String::new(),
    };
    let program = match instance.mode() {
        Mode::System => format!("if [ \"$(id -u)\" = 0 ]; then SUDO=''; else SUDO='sudo -n'; fi\n$SUDO {BINARY_PATH}"),
        Mode::User => format!("{}{}", instance.privilege(), instance.binary()),
    };
    let answer = remote.run_ok(&format!("set -eu\n{program} status{config}{only}\n"), SCRIPT_SECONDS, "status")?;
    say(out, &answer.stdout)?;
    Ok(exit::OK)
}

#[cfg(not(feature = "install"))]
fn status_proxy(_name: &str, _site: Option<&str>, _env: &Env, _out: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

fn dispatch(args: &[String], env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    // the exception of the key exchange is one flag for every command, wherever it stands on the line
    if args.iter().any(|arg| arg == ALLOW_CLASSICAL_KEX) {
        let rest: Vec<String> = args.iter().filter(|arg| *arg != ALLOW_CLASSICAL_KEX).cloned().collect();
        return dispatch(&rest, &Env { allow_classical_kex: true, ..env.clone() }, out, err);
    }
    let Some(first) = args.first() else {
        // Whoever has servers sees them, and not how to begin.
        #[cfg(feature = "install")]
        if has_servers(env) {
            say(out, &machines::list_text(&machines::list(&home_of(env)?)))?;
            say(out, &format!("\n{}", help::main_verbs()))?;
            return Ok(exit::OK);
        }
        say(out, &help::overview())?;
        return Ok(exit::OK);
    };
    let rest = &args[1..];
    match first.as_str() {
        "-h" | "--help" => {
            say(out, &help::overview())?;
            return Ok(exit::OK);
        }
        "-V" | "--version" => {
            say(out, concat!("azproxy ", env!("CARGO_PKG_VERSION"), "\n"))?;
            return Ok(exit::OK);
        }
        _ => {}
    }
    let command = match (help::find(first), help::alias_of(first)) {
        (Some(command), _) => command,
        (None, Some(command)) => {
            let _ = writeln!(err, "azproxy: {first} is another word for {}: type azproxy {} next time", command.name, command.name);
            command
        }
        (None, None) => return Err(Failure::usage(format!("there is no command {first:?}. Run: azproxy help"))),
    };
    if rest.iter().any(|arg| arg == "--help" || arg == "-h") {
        say(out, &help::command_help(command))?;
        return Ok(exit::OK);
    }
    let parsed = args::parse(command, rest)?;
    match command.name {
        "install" => install_command(&parsed, env, out, err),
        "connect" => connect_command(&parsed, env, out, err),
        "follow" => follow_command(&parsed, env, &mut ask_on_terminal, out, err),
        "accept" => accept_command(&parsed, env, out),
        "trust" => trust_command(&parsed, env, out),
        "apply" => apply_command(&parsed, env, out),
        "control-key" => control_key_command(env, out, err),
        "control-link" => control_link_command(&parsed, env, out, err),
        "site" => site_command(&parsed, env, &mut ask_on_terminal, out, err),
        #[cfg(feature = "server")]
        "preview" => crate::preview::command::preview(&parsed, out),
        "rollback" => rollback_command(&parsed, env, out, err),
        "set" => set_command(&parsed, env, out, err),
        "relay" => relay_command(&parsed, env, out, err),
        "access" => crate::visitor::command::run(&parsed, env, out, err),
        "deploy-key" => crate::deploykey::command::run(&parsed, env, out, err),
        "line" => crate::line_command::run(&parsed, env, out),
        "mail" => crate::outside::command::run(&parsed, env, out),
        "alert" => crate::alert::run(&parsed, env, out),
        "hosts" => crate::outside::hosts_command::run(&parsed, env, out),
        "http2" => crate::http2::run(&parsed, env, out),
        "refresh" => crate::refresh::run(&parsed, env, out),
        "numbers" => {
            let done = crate::numbers_command::run(&parsed, env, out);
            crate::relay::command::said(&parsed, out, done)
        }
        "changes" => {
            let done = changes::run(&parsed, env, out);
            crate::relay::command::said(&parsed, out, done)
        }
        "package" => packager::package_command(&parsed, env, out, err),
        "template" => packager::template_command(&parsed, out),
        "workflow" => crate::package::workflow::command(&parsed, out, err),
        "cert" => cert_command(&parsed, env, out, err),
        "acme" => acme_command(&parsed, env, out, err),
        "mcp" => crate::mcp::command(env, parsed.value("root"), parsed.has("tools"), &mut std::io::stdin().lock(), out),
        "cert-check" => cert_check_command(&parsed, env, out),
        "acme-check" => acme_check_command(&parsed, out),
        #[cfg(feature = "server")]
        "serve" => crate::serve_command::serve(&parsed, env, err),
        #[cfg(feature = "server")]
        "sync" => crate::serve_command::sync(&parsed, env, out, err),
        #[cfg(not(feature = "server"))]
        "preview" | "serve" | "sync" => Err(Without::Server.into()),
        "status" => status_command(&parsed, env, out, err),
        "check" => check_command(&parsed, env, out),
        "dns" => dns_command(&parsed, env, out, err),
        "network" => network_command(&parsed, env, &mut ask_on_terminal, out, err),
        "deploy" => deploy_command(&parsed, env, &mut ask_on_terminal, out, err),
        "list" => list_command(&parsed, env, out),
        "keep" => crate::takeaway::command(&parsed, env.now, out),
        "remove" => remove_command(&parsed, env, &mut ask_on_terminal, out, err),
        "update" => update_command(&parsed, env, out, err),
        "discover" => discover_command(&parsed, out),
        "announce" => announce_command(&parsed, env, out, err),
        "keygen" => {
            let config = settings_of(&parsed)?;
            commands::keygen(&root_of(&parsed, &config)?, if parsed.has("new-link-key") { commands::Keys::NewLink } else { commands::Keys::Missing }, out)?;
            Ok(exit::OK)
        }
        "print-unit" => {
            let mode = parsed.value("mode").map(mode_of).transpose()?.unwrap_or_default();
            let instance = Instance::new(parsed.value("instance"))?.in_mode(mode);
            // An instance that is given no folder has the folder of its own, not the one of the first proxy (a service of the
            // user names its folder with --root: the script that installs it knows the home).
            let root = if parsed.value("root").is_none() && instance.name().is_some() && mode == Mode::System {
                PathBuf::from(instance.root())
            } else {
                let config = settings_of(&parsed)?;
                root_of(&parsed, &config)?
            };
            commands::print_unit(&root.display().to_string(), &instance, out)?;
            Ok(exit::OK)
        }
        "probe" => probe_command(&parsed, out),
        "help" => help_command(&parsed, out),
        _ => say(out, concat!("azproxy ", env!("CARGO_PKG_VERSION"), "\n")).map(|()| exit::OK),
    }
}

/// Runs a command line and gives the exit status. A failure is printed on `err`, once.
pub fn run(args: &[String], env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    match dispatch(args, env, out, err) {
        Ok(status) => status,
        Err(failure) => {
            let _ = writeln!(err, "azproxy: {}", failure.message);
            failure.exit
        }
    }
}

#[cfg(test)]
#[path = "cli_test.rs"]
mod tests;
