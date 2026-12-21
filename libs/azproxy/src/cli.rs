//! The command line: one function that takes the arguments and the few facts about the computer (as a
//! value, not read from the environment here), and writes to two writers. It returns the exit status; the
//! failures are printed here, once.

use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Arc},
};

use azdrive_cli::{
    tools::exit::{self, Failure},
    transport::UreqTransport,
    upload::S3Opener,
};

use azlin_sdt::{
    sdtfile::{self, OpenOptions as SdtOpen, SdtFile},
    sitemeta::{First as FirstSetting, Mode as SiteMode, Options as SiteOptions, SiteMeta},
    FileSource,
};

use crate::{
    args::{self, Parsed},
    acme, acme_owner, builds, certs, clock, commands,
    config::{valid_bind, Config},
    connect::{self, connect_local, prepare},
    control, folders, help,
    home::Home,
    issue,
    keychain::Keychain,
    lan,
    limits::Limits,
    machines, networks,
    packager,
    plan::{self, MAX_GRANTS, MAX_GRANT_SECONDS, MIN_GRANT_SECONDS},
    pull, push, random,
    records::{self, Body, PageState, PreviewGrant},
    runner::Runner,
    localserve, serve,
    server::{Clock, Shared},
    sitelist,
    sites::pick_site,
    status::State,
    store::Store,
    tls::Policy,
    unit::{Instance, Mode, CONFIG_PATH},
};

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
    /// The base address of the Cloudflare API on the loopback (`http://127.0.0.1:PORT/client/v4`), for a program that runs the local
    /// stack of the testbeds; the real API when none. The command line never sets it.
    pub cloudflare_api: Option<String>,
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

#[cfg(not(feature = "install"))]
fn no_ssh() -> Failure {
    Failure::new(exit::REFUSED, "no-ssh", "this build of azproxy runs on a server and has no ssh part. Use the full program on your own computer (the default build)")
}

pub(crate) fn home_of(env: &Env) -> Result<Home, Failure> {
    env.home.clone().map(|dir| Home::new(dir).with_keychain(env.keychain.clone())).ok_or_else(|| Failure::config("no-home", "there is no folder for the records of azproxy: set AZPROXY_HOME, or HOME"))
}

fn root_of(parsed: &Parsed, config: &Config) -> Result<PathBuf, Failure> {
    match parsed.value("root") {
        Some(root) => std::path::absolute(root).map_err(|error| Failure::io(root, &error)),
        None => Ok(config.root.clone()),
    }
}

/// The settings of a run: the file, then the flags over it.
fn resolve(parsed: &Parsed) -> Result<(Config, Store), Failure> {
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
    let store = Store::new(config.root.clone());
    Ok((config, store))
}

fn limits_of(parsed: &Parsed, config: &Config) -> Result<Limits, Failure> {
    let mut limits = Limits { poll_seconds: config.poll_seconds, ..Limits::default() };
    // The settings of the owner's last record come over the settings file and under the flags of the person at the server.
    control::load_limits(&Store::new(config.root.clone()), &mut limits)?;
    limits.set_all(&parsed.values("limit"))?;
    Ok(limits)
}

pub(crate) fn say(out: &mut dyn Write, text: &str) -> Result<(), Failure> {
    out.write_all(text.as_bytes()).map_err(|error| Failure::io("the output", &error))
}

fn sync_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let (config, proxy) = resolve(parsed)?;
    let limits = limits_of(parsed, &config)?;
    let store = pick_site(&proxy, parsed.value("site"), false, &limits)?;
    store.ensure()?;
    let shared = Shared::new(serve::load_current(&store, &limits, &mut |line| {
        let _ = writeln!(err, "azproxy: {line}");
    }));
    let opener = S3Opener::default();
    let transport = UreqTransport::for_links(limits.link_private);
    let pass = Runner { store: &store, limits: &limits, opener: &opener, transport: &transport, shared: &shared, keeper: None, memory: None }.step(env.now);
    say(out, &format!("{}: version {}: {}\n", pass.status.state.word(), pass.status.version, pass.status.note))?;
    Ok(match pass.status.state {
        State::Serving | State::Waiting => exit::OK,
        State::Refused | State::Expired => exit::REFUSED,
        State::Down => exit::TRY_LATER,
    })
}

fn serve_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    if parsed.has("file") {
        return serve_file(parsed, env, out, err, &AtomicBool::new(false));
    }
    for flag in ["lan", "public"] {
        if parsed.has(flag) {
            return Err(Failure::usage(format!("serve: --{flag} is for a page served from a file: azproxy serve --file PATH --{flag}. Try: azproxy help serve")));
        }
    }
    let (config, store) = resolve(parsed)?;
    let limits = limits_of(parsed, &config)?;
    let clock: Clock = Arc::new(clock::now);
    let stop = AtomicBool::new(false);
    let opener = S3Opener::default();
    let mut log = |line: &str| {
        let _ = writeln!(err, "azproxy: {line}");
    };
    serve::serve(&store, &config, &limits, &opener, &UreqTransport::for_links(limits.link_private), &clock, &stop, &mut log)?;
    Ok(exit::OK)
}

/// `serve --file PATH [--lan] [--port N] [--bind ADDRESS] [--public]`: a page served from this computer for a look.
fn serve_file(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write, stop: &AtomicBool) -> Result<i32, Failure> {
    let source = parsed.value("file").unwrap_or_default();
    for flag in ["config", "root", "limit"] {
        if parsed.has(flag) {
            return Err(Failure::usage(format!("serve --file: --{flag} does not apply: a page served from a file has a state folder of its own. Try: azproxy help serve")));
        }
    }
    let port = match parsed.value("port") {
        None => localserve::DEFAULT_PORT,
        Some(text) => text.parse::<u16>().ok().filter(|port| *port != 0).ok_or_else(|| Failure::usage("--port is from 1 to 65535"))?,
    };
    let lan = parsed.has("lan");
    let found = if lan && parsed.value("bind").is_none() { localserve::lan_address() } else { None };
    let (bind, exposure) = localserve::choose_bind(lan, parsed.has("public"), parsed.value("bind"), found)?;
    let home = home_of(env)?;
    let prepared = localserve::prepare(&home, Path::new(source), &bind, exposure, port, env.now, &mut azul_crypto::rng::OsRng)?;
    say(out, &localserve::banner(source, &prepared, port))?;
    let _ = out.flush();
    let clock: Clock = Arc::new(clock::now);
    let opener = S3Opener::default();
    let mut log = |line: &str| {
        let _ = writeln!(err, "azproxy: {line}");
    };
    serve::serve(&prepared.store, &prepared.config, &prepared.limits, &opener, &UreqTransport::for_links(prepared.limits.link_private), &clock, stop, &mut log)?;
    Ok(exit::OK)
}

fn probe_command(parsed: &Parsed, out: &mut dyn Write) -> Result<i32, Failure> {
    let port: u16 = parsed.value("port").and_then(|port| port.parse().ok()).filter(|port| *port != 0).ok_or_else(|| Failure::usage("probe: --port is needed, from 1 to 65535"))?;
    commands::probe(parsed.value("host").unwrap_or("127.0.0.1"), port, parsed.value("path").unwrap_or("/"), out)?;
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

/// Where a deploy of `host` goes: what `--network`, `--proxy` or `--root` said, else the network that is remembered for the site,
/// else the only network there is. The flags are in the returned words, so that the listing and the records that follow reach the
/// same servers. Also what is remembered for the site, when it is the same network.
fn deploy_scope(home: &Home, parsed: &Parsed, host: &str) -> Result<(Parsed, Option<folders::Binding>), Failure> {
    if [parsed.has("network"), parsed.has("proxy"), parsed.has("root")].iter().filter(|given| **given).count() > 1 {
        return Err(Failure::usage("deploy: give --proxy, --network or --root, only one of them"));
    }
    if parsed.has("proxy") || parsed.has("root") {
        return Ok((parsed.clone(), None));
    }
    let binding = folders::read(home, host)?;
    let network = match (parsed.value("network"), &binding) {
        (Some(network), _) => network.to_string(),
        (None, Some(binding)) => binding.network.clone(),
        (None, None) => match home.network_names().as_slice() {
            [one] => one.clone(),
            [] => return Err(Failure::usage("deploy: there is no network yet. Make one: azproxy network create main PROXY... (azproxy install --ssh USER@HOST adds a server), or say the server: --proxy NAME")),
            many => return Err(Failure::usage(format!("deploy: say which network: --network NAME (the networks: {})", many.join(", ")))),
        },
    };
    let scoped = if parsed.has("network") { parsed.clone() } else { parsed.with("network", &network) };
    Ok((scoped, binding.filter(|one| one.network == network)))
}

/// Switches the site to the mode staged on every server of the network, so that the next version is kept back until a share
/// says who sees it. The version that is live stays live. `true` when every server took the record; a server that did not is a
/// sentence on `err`.
fn stage_site(env: &Env, home: &Home, scoped: &Parsed, site: &str, err: &mut dyn Write) -> Result<bool, Failure> {
    let aims = aims_of("deploy", scoped, home)?;
    let mut all = true;
    for aim in &aims {
        let body = Body::Page { host: site.to_string(), state: PageState::Staged };
        let mut sink: Vec<u8> = Vec::new();
        if let Err(failure) = send_records_to(None, env, aim, home, vec![body], false, &mut sink, err) {
            let _ = writeln!(err, "azproxy: {}: the mode staged was not set: {}", aim.label, failure.message);
            all = false;
        }
    }
    Ok(all)
}

/// What a deploy looks at first: the folder (its `sdt.toml` as the author wrote it) or the file (opened, nothing sent yet).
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
        let authored = azlin_sdt::pack::read_authored(target, &limits.sdt).map_err(|error| packager::failure(&error))?;
        let options = SiteOptions { mode: SiteMode::Author, program_version: PROGRAM_VERSION.to_string() };
        let meta = azlin_sdt::sitemeta::parse(&authored, &options, &limits.sdt).map_err(|error| packager::failure_of(path, &error))?;
        return Ok(Subject::Folder(target.to_path_buf(), Box::new(meta)));
    }
    if !target.exists() {
        return Err(Failure::new(exit::REFUSED, "file-missing", format!("{path} is not there: give a folder with an sdt.toml, or a .sdt file (azproxy package FOLDER FILE.sdt makes one)")));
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
    Err(Failure::usage(format!("deploy: {site} is not one of the hosts of {path} ({}): the hosts are written in sdt.toml, [site] hosts", hosts.join(", "))))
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
    folder: Option<PathBuf>,
}

/// `--acme` for the forms of `deploy` that put no file on the servers: the sentence says how to order the certificate instead.
fn refuse_acme_without_file(parsed: &Parsed, form: &str) -> Result<(), Failure> {
    if parsed.has("acme") {
        return Err(Failure::usage(format!("deploy: --acme goes with a folder or a .sdt file: the certificate is ordered once that file is on the servers. For {form}, order the certificate by itself: azproxy cert HOST --acme --accept-terms --network NAME (or --proxy NAME)")));
    }
    Ok(())
}

fn deploy_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    check_acme_flags(parsed)?;
    let percent_flag = parsed.value("percent").map(percent_of).transpose()?;
    match parsed.positionals.first() {
        None => {
            refuse_acme_without_file(parsed, "a share (--percent)")?;
            roll_out(parsed, env, percent_flag.unwrap_or(100), out, err)
        }
        Some(link) if link.contains("://") => {
            refuse_acme_without_file(parsed, "a link")?;
            follow_link("deploy", parsed, env, out, err)
        }
        Some(path) => deploy_build(parsed, env, path, percent_flag, out, err),
    }
}

/// `deploy FOLDER` and `deploy FILE.sdt`: package when it is a folder, put the file on the servers, and sign the share.
fn deploy_build(parsed: &Parsed, env: &Env, path: &str, percent_flag: Option<u8>, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let home = home_of(env)?;
    let mut limits = Limits::default();
    limits.set_all(&parsed.values("limit"))?;
    if !parsed.has("root") {
        need_ssh()?;
    }
    let subject = look_at(path, &limits)?;
    let meta = subject.meta();
    if matches!(subject, Subject::File(_)) && parsed.has("version") {
        return Err(Failure::usage("deploy: the version of a file is written in it. --version names the number of a build made from a folder, or the version that --percent gives a share to"));
    }
    if matches!(subject, Subject::File(_)) && parsed.has("allow") {
        return Err(Failure::usage("deploy: --allow goes with a folder: the file is made already"));
    }
    let hosts = hosts_of(parsed, &meta.site.hosts, path)?;
    let percent = percent_flag.or(meta.deploy.percent);
    let first_staged = meta.deploy.first == FirstSetting::Staged;
    // The servers are asked what they hold before anything is built, so that a share they cannot take is refused first and a
    // version that a server holds from another computer is counted.
    let mut asked = Asked::default();
    let mut targets: Vec<Target> = Vec::with_capacity(hosts.len());
    let mut learned: Vec<u64> = Vec::new();
    for host in &hosts {
        let (scoped, binding) = deploy_scope(&home, parsed, host)?;
        let held = asked.listing(&scoped, env).and_then(|listing| listing.held(host).map(|(row, _)| row.clone()));
        if let Some(listing) = asked.listing(&scoped, env) {
            if Some(host) == meta.site.hosts.first() {
                learned = listing.versions_of(host).map(|versions| versions.iter().map(|one| one.version).collect()).unwrap_or_default();
            }
        }
        let certificates = asked.listing(&scoped, env).map(|listing| listing.certificate_round(host));
        let standing = standing_of(binding.as_ref(), held.as_ref());
        let target = Target { host: host.clone(), scoped, binding, held, certificates, standing };
        check_share(&target, percent.unwrap_or(100))?;
        targets.push(target);
    }
    let (file, folder, version, build) = match &subject {
        Subject::Folder(folder, _) => {
            let first = meta.site.hosts.first().ok_or_else(|| Failure::new(exit::REFUSED, "sdt-toml-hosts", "sdt.toml [site] hosts names no host: write the host of the site, for example hosts = [\"pages.example.org\"]"))?;
            let kept = home.build_file(first);
            if let Some(parent) = kept.parent() {
                azdrive_cli::tools::perm::make_private_dir(parent)?;
            }
            let version = match parsed.value("version") {
                Some(text) => text.parse::<u64>().map_err(|_| Failure::usage("--version is a whole number"))?,
                None => counted_version(&home, first, &learned)?,
            };
            let allow: Vec<String> = parsed.values("allow").iter().map(|word| (*word).to_string()).collect();
            let request = packager::FolderRequest { folder, out: &kept, version: Some(version), allow: &allow, now: env.now, valid_days: packager::file_valid_days(parsed)? };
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
    let job = Job { parsed, env, home: &home, limits: &limits, file: &file, version, build, percent, first_staged, folder };
    let mut first_failure = exit::OK;
    for target in &targets {
        let status = deploy_site(&job, target, out, err)?;
        if status != exit::OK && first_failure == exit::OK {
            first_failure = status;
        }
    }
    Ok(first_failure)
}

/// Puts the file on every server of the scope of `target`.
fn push_all(job: &Job<'_>, target: &Target, staged: bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let host = target.host.as_str();
    let scoped = &target.scoped;
    let file = job.file.display().to_string();
    let limit_args = job.parsed.values("limit");
    if let Some(root) = scoped.value("root") {
        let proxy = Store::new(std::path::absolute(root).map_err(|error| Failure::io(root, &error))?);
        let store = pick_site(&proxy, Some(host), true, job.limits)?;
        push::accept_report(&store, job.limits, job.env.now, job.file, staged, out)?;
        return Ok(exit::OK);
    }
    if let Some(name) = scoped.value("proxy") {
        return push_proxy(name, Some(host), &file, job.limits, &limit_args, staged, job.env, out, err);
    }
    let network = scoped.value("network").unwrap_or_default();
    let net = networks::members_of(job.home, network)?;
    Ok(networks::for_each_at_once(&net, "proxies took the file", out, err, &|name, out, err| push_proxy(name, Some(host), &file, job.limits, &limit_args, staged, job.env, out, err)))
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

/// Puts the file of the job on the servers of one site and gives the new version its share.
fn deploy_site(job: &Job<'_>, target: &Target, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let host = target.host.as_str();
    let scoped = &target.scoped;
    let scope = scope_words(scoped);
    let version = job.version;
    let share = job.percent.unwrap_or(100);
    // [deploy] first = "staged" holds until a version of the site has been live: a site that is staged and has nothing live (its
    // first version was kept and never rolled out) keeps the next version too, so a first run that failed does not open the site.
    // A rollout record with a share counts as live: the servers apply it on their next look, so the version is live from then on.
    let nothing_live = !target.held.as_ref().is_some_and(|row| row.live.is_some() || row.rollout.as_ref().is_some_and(|rollout| rollout.percent > 0));
    let staged_first = job.first_staged && (target.standing == folders::Staging::New || (target.standing == folders::Staging::Staged && nothing_live));
    let status = push_all(job, target, staged_first, out, err)?;
    if status != exit::OK {
        next_line(out, &format!("azproxy status{scope}   (then deploy again: a server that has the file takes it as it is)"))?;
        return Ok(status);
    }
    let mut standing = target.standing;
    let mut result = exit::OK;
    match target.standing {
        folders::Staging::New | folders::Staging::Staged if staged_first => {
            standing = folders::Staging::Staged;
            say(out, &format!("{host}: version {version} is on every server and nobody sees it yet (sdt.toml says [deploy] first = \"staged\")\n"))?;
            next_line(out, &format!("azproxy deploy --percent 100 --site {host}{scope}"))?;
        }
        folders::Staging::New => {
            if share < 100 {
                say(out, &format!("{host}: the first version of a site goes to everybody: there is no older version for the rest\n"))?;
            }
            // The first version goes live at once. From then on the site is kept in the mode staged: a new version waits on the
            // servers until a share names who sees it, and the version that is live keeps answering. A site that its owner set
            // to auto is left as it is.
            match stage_site(job.env, job.home, scoped, host, err) {
                Ok(true) => {
                    standing = folders::Staging::Staged;
                    say(out, &format!("{host}: version {version} is live for everybody. From now on the site is in the mode staged: a new version is put on the servers and gets the share that --percent says\n"))?;
                    next_line(out, &format!("azproxy site list{scope}"))?;
                }
                Ok(false) | Err(_) => {
                    say(out, &format!("{host}: version {version} is live for everybody, and the mode staged could not be set on every server\n"))?;
                    next_line(out, &format!("azproxy site mode {host} staged{scope}"))?;
                }
            }
        }
        folders::Staging::Auto => {
            say(out, &format!("{host}: version {version} is live for everybody (the site is in the mode auto: a new version goes live at once)\n"))?;
            next_line(out, &format!("azproxy site list{scope}"))?;
        }
        folders::Staging::Staged => {
            let live = target.held.as_ref().and_then(|row| row.live.clone());
            let live_root = live.as_ref().and_then(|one| azlin_sdt::text::unhex::<32>(&one.root));
            if share == 100 && live_root == Some(job.build) {
                say(out, &format!("{host}: version {version} is live for everybody already\n"))?;
                next_line(out, &format!("azproxy site list{scope}"))?;
                return Ok(exit::OK);
            }
            let (old_number, old) = if share == 100 { (None, None) } else { old_root_of(job, target).map(|(number, root)| (number, Some(root)))? };
            if old == Some(job.build) {
                return Err(Failure::usage(format!("deploy: version {version} is the version that the rest of the visitors keep: give another --percent, or deploy a changed folder")));
            }
            let aims = aims_of("deploy", scoped, job.home)?;
            result = send_records_each(scoped, job.env, &aims, job.home, &[Body::Rollout { host: host.to_string(), new: job.build, old, percent: share }], false, out, err)?;
            let (new_name, old_name) = (format!("v{version}"), version_word(old_number));
            say(
                out,
                &match share {
                    100 => format!("{host}: {new_name} is live for everybody\n"),
                    0 => format!("{host}: {new_name} is on the servers and nobody sees it yet; everybody still sees {old_name}\n"),
                    _ => format!("{host}: {new_name} to {share} of every 100 visitors, {old_name} to the rest\n"),
                },
            )?;
            match sitelist::ROLLOUT_STEPS.iter().copied().find(|step| *step > share) {
                Some(step) if share > 0 => next_line(out, &format!("azproxy deploy --percent {step} --site {host}{scope}   (to undo: azproxy rollback --site {host}{scope})"))?,
                None if share == 100 => next_line(out, &format!("azproxy site list{scope}"))?,
                _ => next_line(out, &format!("azproxy preview --site {host}{scope}   (to look at it before anybody else does)"))?,
            }
        }
    }
    remember(job, target, standing, err);
    if result == exit::OK && job.parsed.has("acme") {
        return order_certificate(job, target, out, err);
    }
    Ok(result)
}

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
    Ok(failure.exit)
}

fn order_certificate_with(job: &Job<'_>, target: &Target, ordering: CertificateOrder<'_>, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let host = target.host.as_str();
    let scoped = &target.scoped;
    let scope = scope_words(scoped);
    let again = format!("azproxy cert {host} --acme{scope} --accept-terms");
    let (acme_scope, members) = match (scoped.value("network"), scoped.value("proxy")) {
        (Some(network), _) => match networks::members_of(job.home, network) {
            Ok(net) => (acme_owner::Scope::Network(network), net.members),
            Err(failure) => return not_ordered(host, job.version, &again, &failure, out, err),
        },
        (None, Some(proxy)) => (acme_owner::Scope::Proxy(proxy), vec![proxy.to_string()]),
        (None, None) => return Ok(exit::OK),
    };
    let pointing = match crate::mesh::Pointing::read(job.home, host, &members, job.env.resolve.unwrap_or(crate::mesh::system_resolve)) {
        Ok(pointing) => pointing,
        Err(failure) => return not_ordered(host, job.version, &again, &failure, out, err),
    };
    match crate::mesh::certificate_step(target.certificates.as_ref(), &pointing, host) {
        crate::mesh::CertificateStep::InPlace(words) => {
            say(out, &format!("{host}: a certificate is in place already ({words})\n"))?;
            Ok(exit::OK)
        }
        crate::mesh::CertificateStep::NotPointing(words) => {
            say(out, &format!("{host}: {words}, then run it again\n"))?;
            next_line(out, &again)?;
            Ok(exit::OK)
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
    let cert = parsed.value("cert").ok_or_else(|| Failure::usage("cert: the certificate file is needed: --cert FILE. Try: azproxy help cert"))?;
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
static ACME_ONLY_FLAGS: [&str; 13] = ["staging", "acme-directory", "accept-terms", "email", "new-account", "renew", "wait", "dns-hook", "dns-hook-env", "dns-wait", "dns-01", "token", "network"];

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
    let host = cert_host(parsed)?.ok_or_else(|| Failure::usage("cert --acme: say the host the certificate is for: azproxy cert HOST --acme --network NAME"))?;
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
    if parsed.has("dns-hook") || parsed.has("dns-01") {
        return cert_dns_command(parsed, env, host, &target, out, err);
    }
    if parsed.has("dns-wait") {
        return Err(Failure::usage("cert: --dns-wait goes with --dns-hook or --dns-01"));
    }
    let home = home_of(env)?;
    let ask = acme_ask(parsed, env, host)?;
    let connect = acme_connect(&home, env.now);
    let sleep = |seconds: u64| std::thread::sleep(std::time::Duration::from_secs(seconds));
    let mut rng = azul_crypto::rng::OsRng;
    match target {
        CertTarget::Root(root) => {
            let proxy = Store::new(std::path::absolute(root).map_err(|error| Failure::io(root, &error))?);
            acme_owner::run_local(&home, &proxy, &ask, &connect, &mut rng, &sleep, out, err)
        }
        CertTarget::Proxy(name) => cert_acme_remote(env, &home, acme_owner::Scope::Proxy(name), &ask, &connect, &sleep, out, err),
        CertTarget::Network(name) => cert_acme_remote(env, &home, acme_owner::Scope::Network(name), &ask, &connect, &sleep, out, err),
    }
}

#[cfg(feature = "install")]
fn cert_acme_remote(env: &Env, home: &Home, scope: acme_owner::Scope<'_>, ask: &acme_owner::Ask<'_>, connect: acme_owner::Connect<'_>, sleep: &dyn Fn(u64), out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let ssh = CliSsh::of(env);
    acme_owner::run_remote(&ssh, home, scope, ask, connect, &mut azul_crypto::rng::OsRng, sleep, out, err)
}

#[cfg(not(feature = "install"))]
fn cert_acme_remote(_env: &Env, _home: &Home, _scope: acme_owner::Scope<'_>, _ask: &acme_owner::Ask<'_>, _connect: acme_owner::Connect<'_>, _sleep: &dyn Fn(u64), _out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

/// `cert HOST --acme --dns-hook COMMAND` or `--dns-01 cloudflare --token -`: the certificate is asked for from this computer with the
/// proof `dns-01` and put on the servers as a file; it is not renewed by itself, and the words say so.
fn cert_dns_command(parsed: &Parsed, env: &Env, host: &str, target: &CertTarget<'_>, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let mut limits = Limits::default();
    limits.set_all(&parsed.values("limit"))?;
    // The token is read first, before anything is asked or changed.
    let dns_transport = UreqTransport::new();
    let mut proof = match parsed.value("dns-01") {
        Some(provider) => Some(dns_01_proof(provider, parsed, env, &dns_transport)?),
        None => None,
    };
    let home = home_of(env)?;
    let scope = match target {
        CertTarget::Root(_) => "root",
        CertTarget::Proxy(name) | CertTarget::Network(name) => *name,
    };
    let directory = acme_owner::directory_of(parsed.value("acme-directory"), parsed.has("staging"))?;
    if parsed.has("staging") {
        acme_owner::say_staging(err);
    }
    let settings = acme::Settings { directory, email: parsed.value("email").map(str::to_string), agree_terms: parsed.has("accept-terms"), dns_wait: wait_of(parsed, "dns-wait", acme::DNS_WAIT_DEFAULT, 0, acme::DNS_WAIT_MAX)? };
    let request = acme::Request { host, scope, settings, renew: parsed.has("renew"), new_account: parsed.has("new-account"), limits: &limits, now: env.now };
    let mut hook = match parsed.value("dns-hook") {
        Some(program) => Some(acme::CommandHook::from_flags(program, &parsed.values("dns-hook-env"), &|name| env.vars.get(name))?),
        None => None,
    };
    let dns = match (hook.as_mut(), proof.as_mut()) {
        (Some(hook), _) => Some(hook as &mut dyn acme::DnsHook),
        (None, Some(proof)) => Some(&mut **proof as &mut dyn acme::DnsHook),
        (None, None) => None,
    };
    let transport = acme_connect(&home, env.now)(&request.settings.directory).map_err(|why| acme_owner::no_transport(&why))?;
    let sleep = |seconds: u64| std::thread::sleep(std::time::Duration::from_secs(seconds));
    let obtained = acme::obtain(&home, &request, &*transport, dns, &mut azul_crypto::rng::OsRng, &sleep, err)?;
    let loaded = certs::check(&obtained.bundle, &limits, Policy::Hybrid, env.now, Some(host))?;
    let left = loaded.days_left(env.now);
    let status = match target {
        CertTarget::Root(root) => {
            let proxy = Store::new(std::path::absolute(root).map_err(|error| Failure::io(root, &error))?);
            let store = pick_site(&proxy, Some(host), true, &limits)?;
            certs::import(&store, &obtained.bundle, &limits, Policy::Hybrid, env.now)?;
            say(out, &format!("certificate for {host}: {left} days left\nin place: {}; the proxy takes it at its next look\n", store.bundle_file().display()))?;
            exit::OK
        }
        CertTarget::Proxy(name) => cert_proxy(name, Some(host), &obtained.bundle, &loaded, env, out, err)?,
        CertTarget::Network(name) => {
            let net = networks::members_of(&home, name)?;
            networks::for_each_at_once(&net, "proxies took the certificate", out, err, &|member, out, err| cert_proxy(member, Some(host), &obtained.bundle, &loaded, env, out, err))
        }
    };
    say(out, &format!("This certificate came by the DNS proof and is a file on the servers: nothing renews it by itself. Run this command again before it runs out ({left} days from now). The proof over HTTP (without --dns-hook or --dns-01) is renewed by the servers themselves.\n"))?;
    Ok(status)
}

/// The proof of `--dns-01 PROVIDER` (Cloudflare only), with the token of `--token -`.
#[cfg(feature = "install")]
fn dns_01_proof<'a>(provider: &str, parsed: &Parsed, env: &Env, transport: &'a UreqTransport) -> Result<Box<dyn acme::DnsHook + 'a>, Failure> {
    dns_01_provider(provider)?;
    let token = dns_token(parsed, env)?.ok_or_else(|| Failure::usage("cert: --dns-01 cloudflare needs the token of the zone: --token - < FILE"))?;
    Ok(Box::new(crate::steer::CloudflareProof::new(transport, cloudflare_endpoints(env), token)))
}

#[cfg(not(feature = "install"))]
fn dns_01_proof<'a>(provider: &str, _parsed: &Parsed, _env: &Env, _transport: &'a UreqTransport) -> Result<Box<dyn acme::DnsHook + 'a>, Failure> {
    dns_01_provider(provider)?;
    Err(no_ssh())
}

/// The DNS hosts that `--dns-01` writes to by itself.
fn dns_01_provider(provider: &str) -> Result<(), Failure> {
    if provider == "cloudflare" {
        Ok(())
    } else {
        Err(Failure::usage(format!("cert: --dns-01 takes cloudflare, not {provider}; for another DNS host give --dns-hook COMMAND")))
    }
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
    let mut limits = Limits::default();
    limits.set_all(&parsed.values("limit"))?;
    let bytes = bundle_of(parsed, &limits)?;
    match (parsed.value("proxy"), parsed.value("root")) {
        (Some(_), Some(_)) => Err(Failure::usage("cert: give --proxy or --root, not both")),
        (None, None) => Err(Failure::usage("cert: say which proxy: --proxy NAME (installed from this computer) or --root DIR (running on this computer)")),
        (None, Some(root)) => {
            let proxy = Store::new(std::path::absolute(root).map_err(|error| Failure::io(root, &error))?);
            // A site is only made for a certificate that names it.
            certs::check(&bytes, &limits, Policy::Hybrid, env.now, site)?;
            let store = pick_site(&proxy, site, true, &limits)?;
            let loaded = certs::import(&store, &bytes, &limits, Policy::Hybrid, env.now)?;
            say(out, &format!("certificate for {}: {} days left\nin place: {}; the proxy takes it at its next look\nNext: azproxy status --root {}\n", loaded.facts.names.join(", "), loaded.days_left(env.now), store.bundle_file().display(), proxy.root().display()))?;
            Ok(exit::OK)
        }
        (Some(name), None) => {
            let loaded = certs::check(&bytes, &limits, Policy::Hybrid, env.now, site)?;
            cert_proxy(name, site, &bytes, &loaded, env, out, err)
        }
    }
}

#[cfg(feature = "install")]
fn cert_proxy(name: &str, site: Option<&str>, bytes: &[u8], loaded: &crate::tls::Loaded, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let home = home_of(env)?;
    let ssh = CliSsh::of(env);
    certs::cert_remote(&ssh, &home, name, site, bytes, loaded, env.now, &mut azul_crypto::rng::OsRng, out, err)?;
    Ok(exit::OK)
}

#[cfg(not(feature = "install"))]
fn cert_proxy(_name: &str, _site: Option<&str>, _bytes: &[u8], _loaded: &crate::tls::Loaded, _env: &Env, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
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
    let (config, _) = resolve(parsed)?;
    let host = parsed.value("site").ok_or_else(|| Failure::usage("acme-check: the host is needed: --site HOST"))?;
    if !crate::store::valid_site_name(host) {
        return Err(Failure::usage(format!("acme-check: {host:?} is not a host name: use lower case letters, digits, - and . (for example pages.example.org)")));
    }
    let key_file = parsed.value("key-file").ok_or_else(|| Failure::usage("acme-check: the key file is needed: --key-file FILE"))?;
    let settings_file = parsed.value("settings-file").ok_or_else(|| Failure::usage("acme-check: the settings file is needed: --settings-file FILE"))?;
    let account = acme::read_key(Path::new(key_file), "the account key")?;
    let bytes = azdrive_cli::tools::perm::read_capped(Path::new(settings_file), 4096)?;
    let text = String::from_utf8(bytes).map_err(|_| Failure::config("file-line", "the ACME settings are not text"))?;
    let settings = crate::acme_site::Settings::parse(&text)?;
    let (https, redirect) = match &config.https {
        Some(https) => ("on", https.redirect_port.map_or_else(|| "none".to_string(), |port| port.to_string())),
        None => ("off", "none".to_string()),
    };
    say(out, &format!("AZ-ACME-THUMBPRINT={}\nAZ-ACME-HTTPS={https}\nAZ-ACME-REDIRECT={redirect}\nAZ-ACME-DIRECTORY={}\n", acme::thumbprint(&account), acme::host_name(&settings.directory)))?;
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

fn json_text(value: &serde_json::Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default() + "\n"
}

fn discover_command(parsed: &Parsed, out: &mut dyn Write) -> Result<i32, Failure> {
    let seconds = seconds_of(parsed, "discover", lan::DISCOVER_SECONDS, lan::DISCOVER_SECONDS_MAX)?;
    let found = lan::discover(&lan::DiscoverSettings::lan(std::time::Duration::from_secs(seconds)))?;
    say(out, &if parsed.has("json") { json_text(&lan::found_json(&found, seconds)) } else { lan::found_text(&found, seconds) })?;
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

#[cfg(feature = "install")]
fn remove_command(parsed: &Parsed, env: &Env, ask: &mut dyn FnMut(&str) -> bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let [name] = parsed.positionals.as_slice() else {
        return Err(Failure::usage("remove: say which proxy: azproxy remove NAME (azproxy list shows them). Try: azproxy help remove"));
    };
    let how = match (parsed.has("forget"), parsed.has("uninstall")) {
        (true, true) => return Err(Failure::usage("remove: --uninstall deletes on the server and --forget does not ask the server: give one of them")),
        (true, false) => machines::How::Forget,
        (false, true) => machines::How::Uninstall,
        (false, false) => machines::How::Stop,
    };
    let token = dns_token(parsed, env)?;
    if token.is_some() && !parsed.has("yes") {
        return Err(Failure::usage("remove --token -: the standard input holds the token, so there is no answer to read: give --yes"));
    }
    let home = home_of(env)?;
    let record = home.record(name)?;
    let networks = machines::networks_of(&home, name);
    if !parsed.has("yes") {
        let leaves = if networks.is_empty() { String::new() } else { format!(" It leaves the network {} and its proxy list.", networks.join(", ")) };
        let question = if how == machines::How::Forget {
            format!("Take {name} out of your list without asking {}? If the machine is on, the proxy keeps running there.", record.login)
        } else if how == machines::How::Uninstall {
            let instance = record.server()?;
            let user = if instance.mode() == Mode::System { ", and its user" } else { "" };
            format!("Delete azproxy on {}: {}, its settings, its folder {} with the keys and the pages on it{user}? This cannot be undone.", record.login, instance.service(), instance.root().replace("$HOME", "~"))
        } else {
            format!("Stop {} on {} and take {name} out of your list? Nothing is deleted on the server or here.", record.server()?.service(), record.login)
        };
        if !ask(&format!("{question}{leaves}")) {
            return Err(Failure::new(exit::REFUSED, "not-confirmed", "nothing was changed: it was not confirmed. Run it again and answer y, or give --yes (needed when there is no terminal to ask on)"));
        }
    }
    let ssh = CliSsh::of(env);
    let json = parsed.has("json");
    // The server leaves its networks first, so no deploy and no proxy list reaches it any more, and the servers that stay get the list
    // without it before it stops. With --json the lines of the networks go to the error output and the object names the networks.
    let mut lines: Vec<u8> = Vec::new();
    let mut status = exit::OK;
    for network in &networks {
        let mut members = home.network(network)?;
        if members.remove(name).map_err(|error| crate::home::proxy_failure(&error))? {
            home.save_network(&members)?;
        }
        let count = members.members.len();
        say(&mut lines, &format!("network {network}: {name} left, {count} server{} now\n", if count == 1 { "" } else { "s" }))?;
        let done = network_changed(&home, &ssh, env, network, &crate::steer::DnsAsk::default(), token.as_ref(), &mut lines, err)?;
        status = if status == exit::OK { done } else { status };
    }
    let removed = machines::remove(&ssh, &home, name, how, env.now)?;
    if json {
        err.write_all(&lines).map_err(|error| Failure::io("the output", &error))?;
        let mut value = removed.to_json();
        value["networks_left"] = serde_json::json!(networks);
        say(out, &json_text(&value))?;
    } else {
        say(out, &String::from_utf8_lossy(&lines))?;
        say(out, &removed.to_text())?;
    }
    if !json && !removed.uninstalled && acme::acme_dir(&home).is_dir() {
        say(out, &acme_key_left(name, "azproxy cert HOST --acme --new-account"))?;
    }
    Ok(status)
}

/// The line for a server that left a network or was removed without `--uninstall` while the owner's computer has an ACME account: the
/// account key is still on that server, and a new one makes it good for nothing.
pub(crate) fn acme_key_left(name: &str, command: &str) -> String {
    format!("Next: {command}   (the account key of the certificate authority is still on {name}; a new account makes it good for nothing, and the servers that stay get the new key)\n")
}

#[cfg(not(feature = "install"))]
fn remove_command(_parsed: &Parsed, _env: &Env, _ask: &mut dyn FnMut(&str) -> bool, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

/// Where `install` and `update` fetch the program for a server that is not beside this program: the source of the install scripts
/// (`AZLIN_INSTALL_SOURCE`, else the tools host), kept in the folder `programs` of azproxy.
#[cfg(feature = "install")]
fn server_source(home: &Home, env: &Env) -> crate::server_program::ServerSource {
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
    let binary = parsed.value("binary").map(PathBuf::from);
    let json = parsed.has("json");
    let beside = env.exe_dir.as_deref();
    let done = if json {
        machines::update(&ssh, &home, &parsed.positionals, binary.as_deref(), beside, Some(&server_source(&home, env)), &mut crate::remote::ask_on_terminal, &mut azul_crypto::rng::OsRng, &mut std::io::sink(), err)?
    } else {
        machines::update(&ssh, &home, &parsed.positionals, binary.as_deref(), beside, Some(&server_source(&home, env)), &mut crate::remote::ask_on_terminal, &mut azul_crypto::rng::OsRng, out, err)?
    };
    let failed: Vec<&str> = done.iter().filter(|one| one.result.is_err()).map(|one| one.name.as_str()).collect();
    if json {
        let rows: Vec<serde_json::Value> = done
            .iter()
            .map(|one| match &one.result {
                Ok(installed) => serde_json::json!({ "name": one.name, "ok": true, "installed": installed.to_json() }),
                Err(failure) => serde_json::json!({ "name": one.name, "ok": false, "code": failure.code, "error": failure.message }),
            })
            .collect();
        say(out, &json_text(&serde_json::json!({ "updated": rows })))?;
    } else if done.len() > 1 {
        say(out, &format!("updated {} of {}{}\nNext: azproxy status\n", done.len() - failed.len(), done.len(), crate::networks::not_done(&failed)))?;
    }
    Ok(done.iter().find_map(|one| one.result.as_ref().err()).map_or(exit::OK, |failure| failure.exit))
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
struct CliSsh {
    ssh: azworkspace_core::ssh::OpenSsh,
    allow_classical_kex: bool,
    /// The servers whose classical exchange was said already.
    said: std::sync::Mutex<Vec<String>>,
}

#[cfg(feature = "install")]
impl CliSsh {
    /// The ssh of a command: the rule of the key exchange comes from the command line ([`Env::allow_classical_kex`]).
    fn of(env: &Env) -> CliSsh {
        CliSsh { allow_classical_kex: env.allow_classical_kex, ..CliSsh::default() }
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
        azworkspace_core::ssh::SshTransport::scan_host_key(&self.ssh, host, port)
    }

    fn run(&self, target: &azworkspace_core::ssh::Target, script: &str, timeout: std::time::Duration) -> azworkspace_core::words::Outcome<azworkspace_core::ssh::Output> {
        CliSsh::refuse_store_key(target)?;
        let output = azworkspace_core::ssh::SshTransport::run(&self.policy()?, target, script, timeout)?;
        if let Some(line) = self.classical_once(&target.host, output.kex.as_deref()) {
            // the transport has no writer of the command: the line goes where the failures of the command go
            eprintln!("azproxy: {line}");
        }
        Ok(output)
    }

    fn copy_file(&self, target: &azworkspace_core::ssh::Target, local: &Path, remote: &str, timeout: std::time::Duration) -> azworkspace_core::words::Outcome<()> {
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
    let ssh_target = match (parsed.value("ssh"), &server) {
        (Some(_), Some(_)) => return Err(Failure::usage("install: give --ssh USER@HOST or --server NAME, not both")),
        (Some(target), None) => target.to_string(),
        (None, Some(entry)) => format!("{}:{}", entry.login, entry.ssh_port),
        (None, None) => return Err(Failure::usage("install: --ssh USER@HOST or --server NAME is needed. Try: azproxy help install")),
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
    let installed = crate::install::run(&ssh, &home, &args, env.exe_dir.as_deref(), &mut |key| crate::remote::ask_on_terminal(&label, key), &mut azul_crypto::rng::OsRng, &mut report, err)?;
    let text = String::from_utf8_lossy(&report).into_owned();
    // The network says what comes next, so the line of the install itself is left out.
    say(out, if mesh_request.network.is_some() { crate::mesh::without_next(&text) } else { &text })?;
    crate::mesh::after_install(&home, &mesh_request, &installed.name, out)?;
    let Some(network) = &mesh_request.network else { return Ok(exit::OK) };
    let brought = bring_sites(&home, &ssh, env, network, &installed.name, out, err)?;
    let changed = network_changed(&home, &ssh, env, network, &mesh_request.dns, token.as_ref(), out, err)?;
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
    let listing = sitelist::listing(ssh, home, &sitelist::Scope::Network(network.to_string()), None, env.now)?;
    let limits = Limits::default();
    let kept = |host: &str| -> Option<(PathBuf, String)> {
        let file = home.build_file(host);
        if !file.is_file() {
            return None;
        }
        match look_at(&file.display().to_string(), &limits).ok()? {
            Subject::File(opened) => Some((file, azlin_sdt::text::hex(&opened.build_id))),
            Subject::Folder(..) => None,
        }
    };
    let deploy = help::find("deploy").ok_or_else(|| Failure::usage("deploy is no command of this program"))?;
    let cert = help::find("cert").ok_or_else(|| Failure::usage("cert is no command of this program"))?;
    let mut status = exit::OK;
    for step in crate::bring::plan(&listing, new, network, &kept) {
        // What the commands inside say goes to the error output only when the step fails.
        let mut quiet: Vec<u8> = Vec::new();
        let done: Result<String, Failure> = match &step {
            Step::Have { host, version } => Ok(format!("{host}: version {version} is live on {new} already")),
            Step::Skip { host, why } => Ok(format!("{host}: not brought to {new}: {why}")),
            Step::Follow { host, link, from } => args::parse(deploy, &[link.clone(), "--proxy".to_string(), new.to_string(), "--site".to_string(), host.clone()])
                .and_then(|parsed| follow_link("deploy", &parsed, env, &mut quiet, err))
                .map(|_| format!("{host}: {new} follows the link that {from} follows")),
            Step::Push { host, file, version, from, staged, acme } => {
                let pushed = push_proxy(new, Some(host), &file.display().to_string(), &limits, &[], false, env, &mut quiet, err).and_then(|_| {
                    if *staged {
                        let scoped = args::parse(deploy, &["--proxy".to_string(), new.to_string()])?;
                        stage_site(env, home, &scoped, host, err)?;
                    }
                    Ok(())
                });
                pushed.and_then(|()| {
                    let mut line = format!("{host}: version {version} is live on {new}, as on {from}{}", if *staged { ", in the mode staged" } else { "" });
                    // The account of the network on this computer is the one whose terms were accepted when it was made.
                    let production = acme::account_file(home, network, acme::LETS_ENCRYPT)?.is_file();
                    let staging = acme::account_file(home, network, acme::LETS_ENCRYPT_STAGING)?.is_file();
                    if *acme && (production || staging) {
                        let mut words = vec![host.clone(), "--acme".to_string(), "--network".to_string(), network.to_string(), "--accept-terms".to_string()];
                        if !production {
                            words.push("--staging".to_string());
                        }
                        let parsed = args::parse(cert, &words)?;
                        cert_acme_command(&parsed, env, &mut quiet, err)?;
                        line.push_str(", with the certificate of the network");
                    } else if *acme {
                        line.push_str(&format!("; the certificate of {from} comes from an authority account that is not on this computer: azproxy cert {host} --acme --network {network}"));
                    }
                    Ok(line)
                })
            }
        };
        match done {
            Ok(line) => say(out, &format!("{line}\n"))?,
            Err(failure) => {
                let _ = err.write_all(&quiet);
                say(out, &format!("{}: not brought to {new}: {}\n", step.host(), failure.message))?;
                // A server without the app runner takes no wasix site: a member of the network may be such a server, so that
                // line is no failure of the install.
                if status == exit::OK && failure.code != crate::push::NO_RUNNER {
                    status = failure.exit;
                }
            }
        }
    }
    Ok(status)
}

/// After a server joined or left `network`: the signed proxy list goes to every server of it, and the DNS line says which addresses the
/// name of the network has to have.
#[cfg(feature = "install")]
#[allow(clippy::too_many_arguments)]
fn network_changed(home: &Home, ssh: &CliSsh, env: &Env, network: &str, dns: &crate::steer::DnsAsk, token: Option<&azworkspace_core::stalwart_plan::Secret>, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let members = home.network(network)?;
    let resolve = env.resolve.unwrap_or(crate::mesh::system_resolve);
    let published = if members.members.is_empty() {
        None
    } else {
        let published = crate::proxylist::publish(ssh, home, &members, resolve, env.now, &mut azul_crypto::rng::OsRng, err)?;
        say(out, &published.line())?;
        Some(published)
    };
    let list = published.as_ref().map(|done| &done.list);
    let transport = UreqTransport::new();
    let mut write = |name: &str, wanted: &[(std::net::IpAddr, String)]| -> Result<String, Failure> {
        let token = token.cloned().ok_or_else(|| Failure::usage("--token -: no token"))?;
        crate::steer::write_records(&transport, cloudflare_endpoints(env), token, name, wanted).map(|wrote| wrote.line())
    };
    let writer: Option<crate::steer::Writer<'_>> = if token.is_some() { Some(&mut write) } else { None };
    crate::steer::after_change(home, network, list, dns, writer, out)?;
    Ok(if published.is_some_and(|done| !done.failed.is_empty()) { exit::TRY_LATER } else { exit::OK })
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
            let proxy = Store::new(std::path::absolute(root).map_err(|error| Failure::io(root, &error))?);
            let store = pick_site(&proxy, parsed.value("site"), true, &Limits::default())?;
            let publisher = pinned_publisher(parsed, env, err)?;
            let bundle = prepare(Path::new(place_file), &store.drive_file(), env.now, publisher)?;
            connect_local(&store, &bundle)?;
            say(out, &format!("connected {} to {}\nNext: azproxy serve --root {}\n", store.root().display(), connect::summary(&bundle.place), proxy.root().display()))?;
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

fn follow_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    follow_link("follow", parsed, env, out, err)
}

/// `follow LINK` and `deploy LINK`: the same, said in the words of the verb that was typed.
fn follow_link(verb: &str, parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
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
        return follow_network(network, site_of(verb, parsed)?, &bundle, env, out, err);
    }
    match (parsed.value("proxy"), parsed.value("root")) {
        (Some(_), Some(_)) => Err(Failure::usage(format!("{verb}: give --proxy or --root, not both"))),
        (None, None) => Err(Failure::usage(format!("{verb}: say which proxy: --proxy NAME (installed from this computer) or --root DIR (running on this computer)"))),
        (None, Some(root)) => {
            let proxy = Store::new(std::path::absolute(root).map_err(|error| Failure::io(root, &error))?);
            let store = pick_site(&proxy, parsed.value("site"), true, &Limits::default())?;
            connect_local(&store, &bundle)?;
            say(out, &format!("connected {} to {}\nNext: azproxy serve --root {}\n", store.root().display(), connect::summary(&bundle.place), proxy.root().display()))?;
            Ok(exit::OK)
        }
        (Some(name), None) => follow_proxy(name, parsed.value("site"), &bundle, env, out, err),
    }
}

/// Ties every proxy of the network to the link, one after the other.
fn follow_network(network: &str, site: &str, bundle: &connect::Bundle, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    need_ssh()?;
    let net = networks::members_of(&home_of(env)?, network)?;
    Ok(networks::for_each(&net, "proxies followed the link", out, err, &mut |name, out, err| follow_proxy(name, Some(site), bundle, env, out, err)))
}

#[cfg(feature = "install")]
fn follow_proxy(name: &str, site: Option<&str>, bundle: &connect::Bundle, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let home = home_of(env)?;
    let ssh = CliSsh::of(env);
    connect::connect_remote(&ssh, &home, name, site, bundle, &mut azul_crypto::rng::OsRng, out, err)?;
    Ok(exit::OK)
}

#[cfg(not(feature = "install"))]
fn follow_proxy(_name: &str, _site: Option<&str>, _bundle: &connect::Bundle, _env: &Env, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

#[cfg(feature = "install")]
#[allow(clippy::too_many_arguments)]
fn push_proxy(name: &str, site: Option<&str>, file: &str, limits: &Limits, limit_args: &[&str], staged: bool, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let home = home_of(env)?;
    let ssh = CliSsh::of(env);
    let forwarded: Vec<String> = limit_args.iter().map(|text| (*text).to_string()).collect();
    push::push_remote(&ssh, &home, name, site, Path::new(file), &forwarded, limits.sdt.container_bytes, staged, &mut azul_crypto::rng::OsRng, out, err)?;
    Ok(exit::OK)
}

#[cfg(not(feature = "install"))]
#[allow(clippy::too_many_arguments)]
fn push_proxy(_name: &str, _site: Option<&str>, _file: &str, _limits: &Limits, _limit_args: &[&str], _staged: bool, _env: &Env, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

fn accept_command(parsed: &Parsed, env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    let file = parsed.positionals.first().ok_or_else(|| Failure::usage("accept: the file is needed. Try: azproxy help accept"))?;
    let (config, proxy) = resolve(parsed)?;
    let limits = limits_of(parsed, &config)?;
    let store = pick_site(&proxy, parsed.value("site"), true, &limits)?;
    push::accept_report(&store, &limits, env.now, Path::new(file), parsed.has("staged"), out)?;
    Ok(exit::OK)
}

fn trust_command(parsed: &Parsed, out: &mut dyn Write) -> Result<i32, Failure> {
    let file = parsed.positionals.first().ok_or_else(|| Failure::usage("trust: the file with the public control key is needed. Try: azproxy help trust"))?;
    let (_, store) = resolve(parsed)?;
    let text = Store::read_text(Path::new(file))?;
    let said = match control::trust(&store, &text, parsed.has("replace"))? {
        control::Trusted::Set => "this proxy takes records signed by that owner key from now on",
        control::Trusted::Unchanged => "this proxy takes records from that owner key already: nothing changed",
        control::Trusted::Replaced => "the owner key is replaced: this proxy takes records signed by the new key only",
    };
    say(out, &format!("{said}\n"))?;
    Ok(exit::OK)
}

fn apply_command(parsed: &Parsed, env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    let file = parsed.positionals.first().ok_or_else(|| Failure::usage("apply: the file of records is needed. Try: azproxy help apply"))?;
    let (_, store) = resolve(parsed)?;
    let bundle = control::read_bundle(Path::new(file))?;
    // A signed proxy list of a network comes the same way as a bundle of records.
    if bundle.starts_with(crate::proxylist::LIST_HEADER) {
        let taken = crate::proxylist::accept(&store, &bundle, env.now)?;
        say(out, &format!("{}\n", taken.line()))?;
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
    label: String,
    root: Option<Store>,
    proxy: Option<String>,
    /// The days the records are valid for, when `--valid-days` gave the records an end of their own.
    valid_days: Option<u64>,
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
            Ok(Aim { fingerprint: records::fingerprint(&record.bridge_public), label: name.to_string(), root: None, proxy: Some(name.to_string()), valid_days })
        }
        (None, Some(root)) => {
            let store = Store::new(std::path::absolute(root).map_err(|error| Failure::io(root, &error))?);
            Ok(Aim { fingerprint: control::proxy_fingerprint(&store)?, label: store.root().display().to_string(), root: Some(store), proxy: None, valid_days })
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
        aims.push(Aim { fingerprint: records::fingerprint(&record.bridge_public), label: name.clone(), root: None, proxy: Some(name.clone()), valid_days });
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

/// Signs `bodies` for each proxy of `aims`, one after the other, and puts the bundles where the flags say. A proxy that fails
/// does not stop the others: its failure is a line on `err`, and the status is the one of the first failure. When the records
/// were delivered (not written to a file), the last line is `Next: azproxy site list`, for the same servers.
#[allow(clippy::too_many_arguments)]
fn send_records_all(parsed: &Parsed, env: &Env, aims: &[Aim], home: &Home, bodies: &[Body], restart: bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let status = send_records_each(parsed, env, aims, home, bodies, restart, out, err)?;
    if parsed.value("out").is_none() {
        next_line(out, &format!("azproxy site list{}", scope_words(parsed)))?;
    }
    Ok(status)
}

#[allow(clippy::too_many_arguments)]
fn send_records_each(parsed: &Parsed, env: &Env, aims: &[Aim], home: &Home, bodies: &[Body], restart: bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    if let [aim] = aims {
        return send_records_to(parsed.value("out"), env, aim, home, bodies.to_vec(), restart, out, err);
    }
    let mut first_failure = exit::OK;
    let mut failed: Vec<&str> = Vec::new();
    for aim in aims {
        let file = parsed.value("out").map(|file| member_file(file, &aim.label));
        say(out, &format!("== {} ==\n", aim.label))?;
        let status = match send_records_to(file.as_deref(), env, aim, home, bodies.to_vec(), restart, out, err) {
            Ok(status) => status,
            Err(failure) => {
                let _ = writeln!(err, "azproxy: {}: {}", aim.label, failure.message);
                failure.exit
            }
        };
        if status != exit::OK {
            failed.push(&aim.label);
            if first_failure == exit::OK {
                first_failure = status;
            }
        }
    }
    let total = aims.len();
    say(out, &format!("{} of {total} proxies took the records{}\n", total - failed.len(), networks::not_done(&failed)))?;
    Ok(first_failure)
}

/// Signs `bodies` for the proxy of `aim` and puts the bundle where the flags say: in a file (`--out`), in the proxy of this
/// computer (`--root`), or in the proxy of a server (`--proxy`, over ssh).
#[allow(clippy::too_many_arguments)]
fn send_records(parsed: &Parsed, env: &Env, aim: &Aim, home: &Home, bodies: Vec<Body>, restart: bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    send_records_to(parsed.value("out"), env, aim, home, bodies, restart, out, err)
}

/// [`send_records`] with the file of `--out` given.
#[allow(clippy::too_many_arguments)]
fn send_records_to(out_file: Option<&str>, env: &Env, aim: &Aim, home: &Home, bodies: Vec<Body>, restart: bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let held = home.control_keys(false)?;
    for note in &held.notes {
        let _ = writeln!(err, "azproxy: {note}");
    }
    let count = bodies.len();
    let bundle = issue::issue_valid(&held.keys, &aim.fingerprint, &home.issued_file(&aim.fingerprint), bodies, env.now, aim.valid_days, &mut azul_crypto::rng::OsRng)?;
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
        return Ok(exit::OK);
    }
    if let Some(store) = &aim.root {
        let report = control::apply(store, &bundle, env.now)?;
        return print_report(&report, true, out);
    }
    match &aim.proxy {
        Some(name) => deliver_records(name, &bundle, restart, env, home, out, err),
        None => Err(Failure::usage("say which proxy: --proxy NAME or --root DIR")),
    }
}

#[cfg(feature = "install")]
fn deliver_records(name: &str, bundle: &str, restart: bool, env: &Env, home: &Home, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let ssh = CliSsh::of(env);
    issue::deliver(&ssh, home, name, bundle, restart, &mut azul_crypto::rng::OsRng, out, err)?;
    Ok(exit::OK)
}

#[cfg(not(feature = "install"))]
fn deliver_records(_name: &str, _bundle: &str, _restart: bool, _env: &Env, _home: &Home, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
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
    let words: Vec<&str> = parsed.positionals.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["list"] => site_list(parsed, env, None, out),
        ["show", host] => site_list(parsed, env, Some(*host), out),
        ["list", ..] => Err(Failure::usage("site list: it takes no host; to see one site: azproxy site show HOST")),
        ["show", ..] => Err(Failure::usage("site show: say the host of one site: azproxy site show HOST. Try: azproxy help site")),
        ["remove", rest @ ..] => site_remove(parsed, env, rest, ask, out, err),
        ["mode", rest @ ..] => site_mode(parsed, env, rest, out, err),
        ["pin", rest @ ..] => site_pin(parsed, env, rest, out, err),
        ["pinned"] => site_pinned(parsed, env, out),
        ["pinned", ..] => Err(Failure::usage("site pinned: it takes no extra word: azproxy site pinned. Try: azproxy help site")),
        [other, ..] => Err(Failure::usage(format!("site: {other:?} is not something it does: list, show, remove, mode, pin or pinned. Try: azproxy help site"))),
        [] => Err(Failure::usage("site: say what to do: site list, site show HOST, site remove HOST, site mode HOST staged, site pin HOST on|off, or site pinned. Try: azproxy help site")),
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
        (true, _) => json_text(&with_network(listing.to_json(), network.as_deref())),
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
        let store = Store::new(std::path::absolute(root).map_err(|error| Failure::io(root, &error))?);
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

fn site_remove(parsed: &Parsed, env: &Env, rest: &[&str], ask: &mut dyn FnMut(&str) -> bool, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let [host] = rest else {
        return Err(Failure::usage(if rest.is_empty() { "site remove: the host of the site is needed. Try: azproxy help site" } else { "site remove: it takes one host. Try: azproxy help site" }));
    };
    let host = host_of_site("site remove", host)?;
    let home = home_of(env)?;
    let aims = aims_of("site remove", parsed, &home)?;
    if !parsed.has("yes") && parsed.value("out").is_none() {
        let labels: Vec<&str> = aims.iter().map(|aim| aim.label.as_str()).collect();
        let question = format!("Take the site {host} away from {}? Its folder is kept in sites/.removed there; nothing is deleted.", labels.join(", "));
        if !ask(&question) {
            return Err(Failure::new(exit::REFUSED, "not-confirmed", "nothing was changed: it was not confirmed. Run it again and answer y, or give --yes (needed when there is no terminal to ask on)"));
        }
    }
    let status = send_records_all(parsed, env, &aims, &home, &[Body::Page { host: host.to_string(), state: PageState::Removed }], false, out, err)?;
    // The site is new again when it comes back: the folder is not remembered for it.
    if status == exit::OK && parsed.value("out").is_none() {
        if let Err(failure) = folders::forget(&home, host) {
            let _ = writeln!(err, "azproxy: {}", failure.message);
        }
    }
    Ok(status)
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
    let status = send_records_all(parsed, env, &aims, &home, &[Body::Page { host: host.to_string(), state }], false, out, err)?;
    // What the owner chose is remembered, so that the next deploy does not undo it.
    if status == exit::OK && parsed.value("out").is_none() {
        let staging = if state == PageState::Staged { folders::Staging::Staged } else { folders::Staging::Auto };
        if let Ok(Some(mut binding)) = folders::read(&home, host) {
            if parsed.value("network") == Some(binding.network.as_str()) {
                binding.staging = staging;
                if let Err(failure) = folders::write(&home, &binding) {
                    let _ = writeln!(err, "azproxy: {}", failure.message);
                }
            }
        }
    }
    Ok(status)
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
/// else the only network there is). A command that says it itself is not changed. Nothing is asked of a server here.
fn pointed(command: &str, parsed: &Parsed, home: &Home) -> Result<Parsed, Failure> {
    let mut found = parsed.clone();
    let mut binding: Option<folders::Binding> = None;
    match parsed.value("site") {
        Some(site) => binding = folders::read(home, host_of_site(command, site)?)?,
        None => match folders::of_folder(home, Path::new("."))?.as_slice() {
            [one] => {
                found = found.with("site", &one.host);
                binding = Some(one.clone());
            }
            [] => {}
            many => return Err(Failure::usage(format!("{command}: this folder was deployed as more than one site ({}): say which with --site HOST", many.iter().map(|one| one.host.as_str()).collect::<Vec<_>>().join(", ")))),
        },
    }
    if !(parsed.has("proxy") || parsed.has("network") || parsed.has("root")) {
        let network = match &binding {
            Some(binding) => binding.network.clone(),
            None => match home.network_names().as_slice() {
                [one] => one.clone(),
                [] => return Err(Failure::usage(format!("{command}: say which servers: --network NAME, --proxy NAME or --root DIR. There is no network yet: azproxy network create main PROXY..."))),
                many => return Err(Failure::usage(format!("{command}: say which network: --network NAME (the networks: {})", many.join(", ")))),
            },
        };
        found = found.with("network", &network);
    }
    Ok(found)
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
            Some((_, false)) => Err(Failure::new(exit::REFUSED, "servers-differ", format!("{command}: the servers do not agree about {host} ({}). Send the same version to all of them again (azproxy deploy FOLDER), or say the versions yourself with --version and --old", listing.agreement(host)))),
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

/// `deploy --percent N` with no folder and no file: gives the share to the version that is on the servers already (the newest staged
/// one, or the one `--version` names).
fn roll_out(parsed: &Parsed, env: &Env, percent: u8, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let home = home_of(env)?;
    let told = parsed;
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
    let status = send_records_each(parsed, env, &aims, &home, &[Body::Rollout { host: host.clone(), new, old, percent }], false, out, err)?;
    if parsed.value("out").is_none() {
        let version = |number: Option<u64>| number.map_or_else(|| "the other version".to_string(), |number| format!("v{number}"));
        let (new_name, old_name) = (version(new_number), version(old_number));
        say(
            out,
            &match percent {
                100 => format!("{host}: {new_name} is live for everybody\n"),
                0 => format!("{host}: everybody is back on {old_name}. {new_name} stays on the servers and nobody sees it.\n"),
                _ => format!("{host}: {new_name} to {percent} of every 100 visitors, {old_name} to the rest\n"),
            },
        )?;
        let scope = scope_words(told);
        match sitelist::ROLLOUT_STEPS.iter().copied().find(|step| *step > percent) {
            Some(step) if percent > 0 => next_line(out, &format!("azproxy deploy --percent {step} --site {host}{scope}   (to undo: azproxy rollback --site {host}{scope})"))?,
            _ => next_line(out, &format!("azproxy site list{}", scope_words(parsed)))?,
        }
    }
    Ok(status)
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
    let row = servers.held("rollback", &host)?;
    let back = row.way_back().map_err(|why| Failure::new(exit::REFUSED, "nothing-to-roll-back", format!("rollback: {why}")))?;
    let new = azlin_sdt::text::unhex::<32>(&back.from_root).ok_or_else(|| Failure::new(exit::FAILED, "bad-root", "rollback: a server named a version with a root that is no hash"))?;
    let old = azlin_sdt::text::unhex::<32>(&back.to_root).ok_or_else(|| Failure::new(exit::FAILED, "bad-root", "rollback: a server named a version with a root that is no hash"))?;
    let aims = aims_of("rollback", parsed, &home)?;
    let status = send_records_each(parsed, env, &aims, &home, &[Body::Rollout { host: host.clone(), new, old: Some(old), percent: 0 }], false, out, err)?;
    if parsed.value("out").is_none() {
        say(out, &format!("{}\n", back.words(&host)))?;
        let folder = folders::read(&home, &host)?.map_or_else(|| "FOLDER".to_string(), |binding| binding.folder.display().to_string());
        next_line(out, &format!("azproxy deploy {folder}   (when the fix is ready)"))?;
    }
    Ok(status)
}

fn preview_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let home = home_of(env)?;
    let told = parsed;
    let parsed = &pointed("preview", told, &home)?;
    let mut servers = Servers::new(parsed, env);
    let host = match parsed.value("site") {
        Some(host) => host_of_site("preview", host)?.to_string(),
        None => servers.only_site("preview")?,
    };
    let host = host.as_str();
    let versions = parsed.values("version");
    let mut grants: Vec<PreviewGrant> = Vec::new();
    let mut links: Vec<(String, String)> = Vec::new();
    let mut minutes = 0u64;
    if parsed.has("revoke") {
        if !versions.is_empty() || parsed.has("minutes") {
            return Err(Failure::usage("preview: --revoke takes no --version and no --minutes"));
        }
    } else {
        if versions.len() > MAX_GRANTS {
            return Err(Failure::usage(format!("preview: a site has at most {MAX_GRANTS} grants")));
        }
        let least = MIN_GRANT_SECONDS / 60;
        let most = MAX_GRANT_SECONDS / 60;
        minutes = match parsed.value("minutes") {
            Some(text) => text.parse::<u64>().ok().filter(|minutes| (least..=most).contains(minutes)).ok_or_else(|| Failure::usage(format!("preview: --minutes is a whole number from {least} (one minute) to {most} (7 days)")))?,
            None => 60,
        };
        let until = env.now + minutes * 60;
        // Without --version the browser sees the version that is next to be rolled out: the one of the share that is on, or
        // the newest staged one.
        let mut named: Vec<(u64, [u8; 32])> = Vec::new();
        if versions.is_empty() {
            let one = servers.held("preview", host)?.default_new().map_err(|why| Failure::new(exit::REFUSED, "nothing-to-preview", format!("preview: {why}")))?;
            named.push((one.version, root_of_ref("preview", &one)?));
        }
        for text in versions {
            let number = build_number("preview", "version", text)?;
            named.push((number, servers.root_of(&home, host, number)?));
        }
        for (number, root) in named {
            let token = random::hex_token(&mut azul_crypto::rng::OsRng, 16)?;
            grants.push(PreviewGrant { root, token: plan::token_hash(host, &token), until });
            links.push((format!("version {number}"), format!("https://{host}/?azp-preview={token}")));
        }
    }
    let aims = aims_of("preview", parsed, &home)?;
    let status = send_records_each(parsed, env, &aims, &home, &[Body::Preview { host: host.to_string(), grants }], false, out, err)?;
    if links.is_empty() {
        say(out, &format!("every preview link of {host} is taken back; a browser that holds a cookie of one goes back to the ordinary rule\n"))?;
    } else {
        for (what, link) in &links {
            say(out, &format!("{what}: {link}\n"))?;
        }
        say(out, &format!("Open each link once in the browser that is to see that version. The links work for {minutes} minutes once the proxies have the records. They are shown here only: nothing keeps a copy of the tokens. This run replaced every earlier grant of {host}.\n"))?;
    }
    if parsed.value("out").is_none() {
        next_line(out, &format!("azproxy site list{}", scope_words(parsed)))?;
    }
    Ok(status)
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
    send_records_all(parsed, env, &aims, &home, &[Body::Pin { host: host.to_string(), pinned }], false, out, err)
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
        say(out, &json_text(&with_network(serde_json::json!({ "proxies": proxies }), network.as_deref())))?;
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

fn relay_refused(msg: impl Into<String>) -> Failure {
    Failure::new(exit::REFUSED, "relay-refused", msg)
}

fn set_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    if parsed.value("site").is_some() || parsed.value("secret").is_some() {
        let host = parsed.value("site").ok_or_else(|| Failure::usage("set: --secret needs --site HOST"))?;
        let name = parsed.value("secret").ok_or_else(|| Failure::usage("set: --site needs --secret NAME"))?;
        let root = match parsed.value("root") {
            Some(dir) => std::path::absolute(dir).map_err(|error| Failure::io(dir, &error))?,
            None => home_of(env)?.dir().to_path_buf(),
        };
        let raw = if let Some(path) = parsed.value("file") {
            azdrive_cli::tools::perm::read_capped(Path::new(path), crate::relay::store::MAX_SECRET_BYTES)?
        } else if let Some(input) = &env.stdin {
            input.read(crate::relay::store::MAX_SECRET_BYTES as usize).map_err(|error| Failure::io("stdin", &error))?
        } else {
            return Err(Failure::usage("set --secret: provide the value on standard input or with --file PATH"));
        };
        let trimmed = raw.strip_suffix(b"\n").unwrap_or(&raw);
        let trimmed = trimmed.strip_suffix(b"\r").unwrap_or(trimmed);
        if trimmed.is_empty() {
            return Err(Failure::usage("set --secret: secret value is empty"));
        }
        crate::relay::store::secret_write(&root.join("secrets"), host, name, trimmed)?;
        say(out, &format!("secret {name} written for {host}\n"))?;
        return Ok(exit::OK);
    }
    let words: Vec<&str> = parsed.positionals.iter().map(String::as_str).collect();
    let settings = issue::settings_of(&words)?;
    let home = home_of(env)?;
    let aims = aims_of("set", parsed, &home)?;
    let status = send_records_each(parsed, env, &aims, &home, &[Body::Proxy { limits: settings }], !parsed.has("no-restart"), out, err)?;
    if parsed.value("out").is_none() {
        next_line(out, &format!("azproxy status{}", scope_words(parsed)))?;
    }
    Ok(status)
}

fn relay_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
    let sub = parsed.positionals.first().map(String::as_str).unwrap_or("");
    let host = parsed.value("site").ok_or_else(|| Failure::usage("relay: --site HOST is required"))?;
    if !crate::store::valid_site_name(host) {
        return Err(Failure::usage(format!("{host:?} is not a valid site host name")));
    }
    let root = match parsed.value("root") {
        Some(dir) => std::path::absolute(dir).map_err(|error| Failure::io(dir, &error))?,
        None => home_of(env)?.dir().to_path_buf(),
    };
    let proxy_store = Store::new(&root);
    let site_store = proxy_store.site(host)?;
    let relay_dir = site_store.relay_dir();
    match sub {
        "bind" => {
            let alias = parsed.value("alias").unwrap_or("main");
            let engine_word = parsed.value("engine").ok_or_else(|| Failure::usage("relay bind: --engine is required"))?;
            let engine = match engine_word {
                "libsql" => crate::relay::backend::BackendKind::LibSql,
                "mysql" => crate::relay::backend::BackendKind::MySql,
                "postgres" => return Err(relay_refused("postgres relay backend is not built yet; use mysql or libsql")),
                other => return Err(Failure::usage(format!("relay bind: unknown engine {other:?} (use libsql or mysql)"))),
            };
            let access = parsed.value("access").unwrap_or("rw");
            let who_may_write = match access {
                "ro" => crate::relay::store::WritePolicy::ReadOnly,
                "rw" => crate::relay::store::WritePolicy::Any,
                other => return Err(Failure::usage(format!("relay bind: unknown --access {other:?} (use ro or rw)"))),
            };
            let mut cfg = crate::relay::store::load_config(&relay_dir).unwrap_or_default();
            cfg.site = host.to_string();
            cfg.alias = alias.to_string();
            cfg.engine = engine;
            cfg.who_may_write = who_may_write;
            if let Some(secret) = parsed.value("secret") {
                if !crate::relay::store::valid_secret_name(secret) {
                    return Err(Failure::usage(format!("{secret:?} is not a valid secret name")));
                }
                cfg.secret_name = secret.to_string();
            }
            if let Some(url) = parsed.value("url") {
                // Store non-credential URL only if provided; reject embedded passwords/tokens.
                if url.contains('@') || url.to_ascii_lowercase().contains("password=") || url.to_ascii_lowercase().contains("token=") {
                    return Err(Failure::usage("relay bind: --url must not contain passwords or tokens; pass credentials with `azproxy set --site HOST --secret NAME`"));
                }
            }
            crate::relay::store::save_config(&relay_dir, &cfg).map_err(relay_refused)?;
            say(out, &format!("relay bound for {host} ({alias}, {engine_word}, {access})\n"))?;
            Ok(exit::OK)
        }
        "check" => {
            let alias = parsed.value("alias").unwrap_or("main");
            let cfg = crate::relay::store::load_config(&relay_dir).map_err(relay_refused)?;
            let started = std::time::Instant::now();
            let result = crate::relay::store::secret_read(&root.join("secrets"), host, &cfg.secret_name).and_then(|bytes| {
                let url = std::str::from_utf8(&bytes).map_err(|_| relay_refused("database secret is not valid UTF-8"))?;
                let token = cfg.token_secret_name.as_deref().and_then(|n| crate::relay::store::secret_read(&root.join("secrets"), host, n).ok()).and_then(|b| String::from_utf8(b).ok()).map(zeroize::Zeroizing::new);
                let bcfg = crate::relay::backend::parse_backend_url(url.trim(), token, Some(cfg.tls.clone())).map_err(|e| relay_refused(e.to_string()))?;
                let pool = crate::relay::build_pool(&bcfg, cfg.pool_max).map_err(|e| relay_refused(e.to_string()))?;
                crate::relay::backend::SqlBackend::check(&*pool).map_err(|e| relay_refused(e.to_string()))
            });
            let ms = started.elapsed().as_millis() as u64;
            let (ok, msg) = match result {
                Ok(()) => (true, None),
                Err(failure) => (false, Some(failure.message)),
            };
            if parsed.has("json") {
                let body = serde_json::json!({
                    "host": host,
                    "alias": alias,
                    "ok": ok,
                    "engine": cfg.engine.word(),
                    "latency_ms": ms,
                    "message": msg,
                });
                say(out, &format!("{body}\n"))?;
            } else if ok {
                say(out, &format!("{host} {alias}: ok ({ms} ms)\n"))?;
            } else {
                say(out, &format!("{host} {alias}: failed: {}\n", msg.unwrap_or_default()))?;
            }
            Ok(if ok { exit::OK } else { exit::REFUSED })
        }
        "push-statements" => {
            let manifest = parsed.value("manifest").ok_or_else(|| Failure::usage("relay push-statements: --manifest PATH is required"))?;
            let text_store = parsed.value("text-store").ok_or_else(|| Failure::usage("relay push-statements: --text-store PATH is required"))?;
            let m_bytes = azdrive_cli::tools::perm::read_capped(Path::new(manifest), 16 * 1024 * 1024)?;
            let t_bytes = azdrive_cli::tools::perm::read_capped(Path::new(text_store), 16 * 1024 * 1024)?;
            let count = crate::relay::store::push_statements(&relay_dir, &m_bytes, &t_bytes).map_err(relay_refused)?;
            say(out, &format!("pushed {count} statements for {host}\n"))?;
            Ok(exit::OK)
        }
        "statements" => {
            let rows = crate::relay::store::list_statements(&relay_dir).map_err(relay_refused)?;
            if parsed.has("json") {
                let items: Vec<serde_json::Value> = rows
                    .iter()
                    .map(|s| {
                        serde_json::json!({
                            "id": s.id,
                            "handle": s.handle,
                            "alias": s.alias,
                            "kind": s.kind,
                            "state": if s.disabled { "disabled" } else { "approved" },
                            "hits": 0u64,
                        })
                    })
                    .collect();
                say(out, &format!("{}\n", serde_json::json!({ "statements": items })))?;
            } else {
                for s in &rows {
                    let state = if s.disabled { "disabled" } else { "approved" };
                    say(out, &format!("{} {} {} {} {}\n", s.id, s.handle, s.alias, s.kind, state))?;
                }
            }
            Ok(exit::OK)
        }
        "approve" => {
            let id = parsed.value("id").ok_or_else(|| Failure::usage("relay approve: --id ID is required"))?;
            let _ = crate::relay::store::enable_statement(&relay_dir, id).map_err(relay_refused)?;
            say(out, &format!("approved statement {id} for {host}\n"))?;
            Ok(exit::OK)
        }
        "disable" => {
            let id = parsed.value("id").ok_or_else(|| Failure::usage("relay disable: --id ID is required"))?;
            crate::relay::store::disable_statement(&relay_dir, id).map_err(relay_refused)?;
            say(out, &format!("disabled statement {id} for {host}\n"))?;
            Ok(exit::OK)
        }
        "enable" => {
            let id = parsed.value("id").ok_or_else(|| Failure::usage("relay enable: --id ID is required"))?;
            let _ = crate::relay::store::enable_statement(&relay_dir, id).map_err(relay_refused)?;
            say(out, &format!("enabled statement {id} for {host}\n"))?;
            Ok(exit::OK)
        }
        "audit" => {
            let audit_path = relay_dir.join("audit.jsonl");
            if parsed.has("verify") {
                if !audit_path.exists() {
                    let body = serde_json::json!({ "ok": true, "chain_intact_up_to": 0u64, "broken_at": serde_json::Value::Null, "checked": 0u64, "message": serde_json::Value::Null });
                    say(out, &format!("{body}\n"))?;
                    return Ok(exit::OK);
                }
                match crate::relay::audit::verify(&audit_path) {
                    Ok(rep) => {
                        if parsed.has("json") {
                            say(out, &format!("{}\n", serde_json::json!({ "ok": true, "chain_intact_up_to": rep.last_seq, "broken_at": serde_json::Value::Null, "checked": rep.entries, "message": serde_json::Value::Null })))?;
                        } else {
                            say(out, &format!("chain intact up to {} ({} entries)\n", rep.last_seq, rep.entries))?;
                        }
                        return Ok(exit::OK);
                    }
                    Err(tamper) => {
                        if parsed.has("json") {
                            say(out, &format!("{}\n", serde_json::json!({ "ok": false, "chain_intact_up_to": serde_json::Value::Null, "broken_at": tamper.seq.unwrap_or(tamper.line), "checked": tamper.line, "message": tamper.reason })))?;
                        } else {
                            say(out, &format!("{tamper}\n"))?;
                        }
                        return Ok(exit::REFUSED);
                    }
                }
            }
            if let Some(format) = parsed.value("export") {
                if !audit_path.exists() {
                    let empty = if format == "csv" { "seq,ts,site,alias,stmt,kind,decision,reason,rows,prev_hash,hash\n" } else { "[]\n" };
                    say(out, empty)?;
                    return Ok(exit::OK);
                }
                let text = match format {
                    "json" => crate::relay::audit::export_json(&audit_path).map_err(relay_refused)?,
                    "csv" => crate::relay::audit::export_csv(&audit_path).map_err(relay_refused)?,
                    other => return Err(Failure::usage(format!("relay audit: unknown --export {other:?} (use json or csv)"))),
                };
                say(out, &text)?;
                if !text.ends_with('\n') {
                    say(out, "\n")?;
                }
                return Ok(exit::OK);
            }
            let limit = parsed.value("limit").and_then(|v| v.parse::<usize>().ok()).unwrap_or(50).min(500);
            let (chain_intact_up_to, broken_at, records) = if audit_path.exists() {
                let (intact, broken) = match crate::relay::audit::verify(&audit_path) {
                    Ok(rep) => (Some(rep.last_seq), None),
                    Err(tamper) => (None, Some(tamper.seq.unwrap_or(tamper.line))),
                };
                let all = crate::relay::audit::read_records(&audit_path).map_err(relay_refused)?;
                let start = all.len().saturating_sub(limit);
                (intact, broken, all[start..].to_vec())
            } else {
                (Some(0), None, Vec::new())
            };
            if parsed.has("json") {
                let entries: Vec<serde_json::Value> = records
                    .iter()
                    .rev()
                    .map(|r| {
                        serde_json::json!({
                            "seq": r.seq,
                            "at": r.ts,
                            "action": r.kind,
                            "alias": r.alias,
                            "statement_id": r.stmt,
                            "actor": "relay",
                            "outcome": r.decision.word(),
                            "prev_hash": r.prev_hash,
                            "hash": r.hash,
                        })
                    })
                    .collect();
                say(out, &format!("{}\n", serde_json::json!({ "chain_intact_up_to": chain_intact_up_to, "broken_at": broken_at, "entries": entries })))?;
            } else {
                for r in records.iter().rev() {
                    say(out, &format!("#{} {} {} {} {}\n", r.seq, r.alias, r.stmt, r.kind, r.decision.word()))?;
                }
            }
            Ok(exit::OK)
        }
        other => Err(Failure::usage(format!("relay: unknown subcommand {other:?} (use bind, check, push-statements, statements, approve, disable, enable or audit)"))),
    }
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
            let store = Store::new(std::path::absolute(root).map_err(|error| Failure::io(root, &error))?);
            match link {
                Some(text) => {
                    let found = pull::set_link(&store, text)?;
                    say(out, &format!("this proxy takes records from the bundle at {}\nNext: azproxy status --root {}\n", found.endpoint(), store.root().display()))?;
                }
                None if pull::clear_link(&store)? => say(out, "this proxy follows no control link now; what it applied stays applied\n")?,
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
        let (config, store) = resolve(parsed)?;
        let limits = limits_of(parsed, &config)?;
        if parsed.has("json") {
            let listing = sitelist::list_root(&store, env.now, parsed.value("site"))?;
            say(out, &json_text(&listing.to_json()))?;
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
                Ok(networks::for_each(&net, "proxies answered", out, err, &mut |name, out, _| {
                    say(out, &format!("== {name} ==\n"))?;
                    status_proxy(name, site, env, out)
                }))
            }
            _ => Err(Failure::usage("status --long: say which server: azproxy status --long NAME, or --network NAME")),
        };
    }
    status_overview(parsed, env, named, network, out)
}

/// `check --site HOST`: the findings of [`crate::check`] for the site on every server of its network.
#[cfg(feature = "install")]
fn check_command(parsed: &Parsed, env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    let host = parsed.value("site").ok_or_else(|| Failure::usage("check: say which site: azproxy check --site HOST"))?;
    let home = home_of(env)?;
    let network = match (parsed.value("network"), folders::read(&home, host)?) {
        (Some(network), _) => network.to_string(),
        (None, Some(binding)) => binding.network,
        (None, None) => match home.network_names().as_slice() {
            [one] => one.clone(),
            [] => return Err(Failure::usage("check: there is no network yet; a site is checked on the servers of its network (azproxy network create main PROXY...)")),
            many => return Err(Failure::usage(format!("check: say which network: --network NAME (the networks: {})", many.join(", ")))),
        },
    };
    let net = networks::members_of(&home, &network)?;
    let resolve = env.resolve.unwrap_or(crate::mesh::system_resolve);
    let mut servers = Vec::with_capacity(net.members.len());
    for name in &net.members {
        let record = home.record(name)?;
        let (_, login_host) = crate::home::split_login(&record.login)?;
        let bare = login_host.trim_start_matches('[').trim_end_matches(']');
        let addresses = bare.parse::<std::net::IpAddr>().map_or_else(|_| resolve(bare), |address| vec![address]);
        servers.push(crate::check::Server { name: name.clone(), addresses });
    }
    need_ssh()?;
    let ssh = CliSsh::default();
    let listing = sitelist::listing(&ssh, &home, &sitelist::Scope::Network(network.clone()), Some(host), env.now)?;
    let rows: Vec<(String, Result<Option<sitelist::SiteInfo>, String>)> = listing.proxies.iter().map(|proxy| (proxy.proxy.clone(), proxy.sites.clone().map(|sites| sites.into_iter().find(|site| site.host == host)))).collect();
    let found = resolve(host);
    let dns = if found.is_empty() { Err("the lookup of this computer finds none".to_string()) } else { Ok(found) };
    let built = crate::builds::read(&home, host)?.last().map(|build| (build.version, azlin_sdt::text::hex(&build.root)));
    let facts = crate::check::Facts { host, network: &network, servers: &servers, dns, rows: &rows, built, publisher: None };
    let (text, fine) = crate::check::render(host, &network, &servers, &crate::check::findings(&facts));
    say(out, &text)?;
    Ok(if fine { exit::OK } else { exit::FAILED })
}

#[cfg(not(feature = "install"))]
fn check_command(_parsed: &Parsed, _env: &Env, _out: &mut dyn Write) -> Result<i32, Failure> {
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
        say(out, &json_text(&value))?;
    } else {
        let mut extra = mesh.map_or_else(String::new, |mesh| mesh.lines());
        if let Some((_, Some(line))) = &dns {
            extra.push_str(line);
        }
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
        "follow" => follow_command(&parsed, env, out, err),
        "accept" => accept_command(&parsed, env, out),
        "trust" => trust_command(&parsed, out),
        "apply" => apply_command(&parsed, env, out),
        "control-key" => control_key_command(env, out, err),
        "control-link" => control_link_command(&parsed, env, out, err),
        "site" => site_command(&parsed, env, &mut ask_on_terminal, out, err),
        "preview" => preview_command(&parsed, env, out, err),
        "rollback" => rollback_command(&parsed, env, out, err),
        "set" => set_command(&parsed, env, out, err),
        "relay" => relay_command(&parsed, env, out, err),
        "package" => packager::package_command(&parsed, env, out, err),
        "template" => packager::template_command(&parsed, out),
        "cert" => cert_command(&parsed, env, out, err),
        "cert-check" => cert_check_command(&parsed, env, out),
        "acme-check" => acme_check_command(&parsed, out),
        "serve" => serve_command(&parsed, env, out, err),
        "sync" => sync_command(&parsed, env, out, err),
        "status" => status_command(&parsed, env, out, err),
        "check" => check_command(&parsed, env, out),
        "network" => networks::run(&parsed, &home_of(env)?, out),
        "deploy" => deploy_command(&parsed, env, out, err),
        "list" => list_command(&parsed, env, out),
        "remove" => remove_command(&parsed, env, &mut ask_on_terminal, out, err),
        "update" => update_command(&parsed, env, out, err),
        "discover" => discover_command(&parsed, out),
        "announce" => announce_command(&parsed, env, out, err),
        "keygen" => {
            let (config, _) = resolve(&parsed)?;
            commands::keygen(&root_of(&parsed, &config)?, out)?;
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
                let (config, _) = resolve(&parsed)?;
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
