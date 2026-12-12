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

use crate::{
    args::{self, Parsed},
    certs, clock, commands,
    config::{valid_bind, Config},
    connect::{self, connect_local, prepare},
    control,
    help,
    home::Home,
    keychain::Keychain,
    limits::Limits,
    package::{self, Request},
    push,
    runner::Runner,
    serve,
    server::{Clock, Shared},
    sites::pick_site,
    status::State,
    store::Store,
    tls::Policy,
    unit::CONFIG_PATH,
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
    /// Seconds since 1970 now.
    pub now: u64,
}

#[cfg(not(feature = "install"))]
fn no_ssh() -> Failure {
    Failure::new(exit::REFUSED, "no-ssh", "this build of azproxy runs on a server and has no ssh part. Use the full program on your own computer (the default build)")
}

fn home_of(env: &Env) -> Result<Home, Failure> {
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

fn say(out: &mut dyn Write, text: &str) -> Result<(), Failure> {
    out.write_all(text.as_bytes()).map_err(|error| Failure::io("the output", &error))
}

fn sync_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let (config, proxy) = resolve(parsed)?;
    let limits = limits_of(parsed, &config)?;
    let store = pick_site(&proxy, parsed.value("site"), false, &limits)?;
    store.ensure()?;
    let shared = Shared::new(serve::load_current(&store, &mut |line| {
        let _ = writeln!(err, "azproxy: {line}");
    }));
    let opener = S3Opener::default();
    let transport = UreqTransport::new();
    let pass = Runner { store: &store, limits: &limits, opener: &opener, transport: &transport, shared: &shared, keeper: None }.step(env.now);
    say(out, &format!("{}: version {}: {}\n", pass.status.state.word(), pass.status.version, pass.status.note))?;
    Ok(match pass.status.state {
        State::Serving | State::Waiting => exit::OK,
        State::Refused => exit::REFUSED,
        State::Down => exit::TRY_LATER,
    })
}

fn serve_command(parsed: &Parsed, err: &mut dyn Write) -> Result<i32, Failure> {
    let (config, store) = resolve(parsed)?;
    let limits = limits_of(parsed, &config)?;
    let clock: Clock = Arc::new(clock::now);
    let stop = AtomicBool::new(false);
    let opener = S3Opener::default();
    let mut log = |line: &str| {
        let _ = writeln!(err, "azproxy: {line}");
    };
    serve::serve(&store, &config, &limits, &opener, &UreqTransport::new(), &clock, &stop, &mut log)?;
    Ok(exit::OK)
}

fn probe_command(parsed: &Parsed, out: &mut dyn Write) -> Result<i32, Failure> {
    let port: u16 = parsed.value("port").and_then(|port| port.parse().ok()).filter(|port| *port != 0).ok_or_else(|| Failure::usage("probe: --port is needed, from 1 to 65535"))?;
    commands::probe(parsed.value("host").unwrap_or("127.0.0.1"), port, parsed.value("path").unwrap_or("/"), out)?;
    Ok(exit::OK)
}

fn package_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let folder = parsed.positionals.first().ok_or_else(|| Failure::usage("package: the folder is needed. Try: azproxy help package"))?;
    let proxy = parsed.value("proxy").ok_or_else(|| Failure::usage("package: say which proxy the file is for: --proxy NAME"))?;
    let target = parsed.value("out").ok_or_else(|| Failure::usage("package: say where the file goes: --out FILE"))?;
    let version = parsed.value("version").map(|text| text.parse::<u64>().map_err(|_| Failure::usage("--version is a whole number"))).transpose()?;
    let mut limits = Limits::default();
    limits.set_all(&parsed.values("limit"))?;
    let allow: Vec<String> = parsed.values("allow").iter().map(|path| if path.starts_with('/') { (*path).to_string() } else { format!("/{path}") }).collect();
    let home = home_of(env)?;
    let request = Request { folder: Path::new(folder), out: Path::new(target), proxy, site: parsed.value("site"), version, name: parsed.value("name"), allow, now: env.now };
    let made = package::package(&home, &request, &limits.sdt, &mut azul_crypto::rng::OsRng)?;
    for note in &made.notes {
        let _ = writeln!(err, "azproxy: {note}");
    }
    let next = match home.record(proxy)?.object {
        Some(object) if object.starts_with("http") => format!("Next: publish {target} at the link {object}, or: azproxy push {target} --proxy {proxy}"),
        Some(object) => format!("Next: put {target} at {object} in the place of {proxy}"),
        None => format!("Next: azproxy push {target} --proxy {proxy}"),
    };
    say(out, &format!("packaged {folder}: {} files, {} bytes, version {}, root {}\na link to this page ends with #pk={}\n{next}\n", made.files, made.bytes, made.version, azlin_sdt::text::hex(&made.root)[..16].to_string(), azlin_sdt::text::hex(&made.publisher)))?;
    Ok(exit::OK)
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

fn cert_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let mut limits = Limits::default();
    limits.set_all(&parsed.values("limit"))?;
    let bytes = bundle_of(parsed, &limits)?;
    match (parsed.value("proxy"), parsed.value("root")) {
        (Some(_), Some(_)) => Err(Failure::usage("cert: give --proxy or --root, not both")),
        (None, None) => Err(Failure::usage("cert: say which proxy: --proxy NAME (installed from this computer) or --root DIR (running on this computer)")),
        (None, Some(root)) => {
            let proxy = Store::new(std::path::absolute(root).map_err(|error| Failure::io(root, &error))?);
            // A site is only made for a certificate that names it.
            certs::check(&bytes, &limits, Policy::Hybrid, env.now, parsed.value("site"))?;
            let store = pick_site(&proxy, parsed.value("site"), true, &limits)?;
            let loaded = certs::import(&store, &bytes, &limits, Policy::Hybrid, env.now)?;
            say(out, &format!("certificate for {}: {} days left\nin place: {}; the proxy takes it at its next look\nNext: azproxy status --root {}\n", loaded.facts.names.join(", "), loaded.days_left(env.now), store.bundle_file().display(), proxy.root().display()))?;
            Ok(exit::OK)
        }
        (Some(name), None) => {
            let loaded = certs::check(&bytes, &limits, Policy::Hybrid, env.now, parsed.value("site"))?;
            cert_proxy(name, parsed.value("site"), &bytes, &loaded, env, out, err)
        }
    }
}

#[cfg(feature = "install")]
fn cert_proxy(name: &str, site: Option<&str>, bytes: &[u8], loaded: &crate::tls::Loaded, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let home = home_of(env)?;
    let ssh = azworkspace_core::ssh::OpenSsh::default();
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

fn list_command(env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    let home = home_of(env)?;
    let names = home.names();
    if names.is_empty() {
        say(out, "no proxies yet. Install one: azproxy install --ssh USER@HOST --key FILE\n")?;
    }
    for name in names {
        match home.record(&name) {
            Ok(record) => say(out, &format!("{name:<16} {}:{}  http://{}/  {}\n", record.login, record.ssh_port, record.address(), record.object.as_deref().map_or_else(|| "not connected".to_string(), |object| format!("follows {object}"))))?,
            Err(failure) => say(out, &format!("{name:<16} unreadable: {}\n", failure.message))?,
        }
    }
    Ok(exit::OK)
}

fn help_command(parsed: &Parsed, out: &mut dyn Write) -> Result<i32, Failure> {
    match parsed.positionals.first().map(String::as_str) {
        None => say(out, &help::overview())?,
        Some("limits") => say(out, &help::limits_help())?,
        Some(name) => match help::find(name) {
            Some(command) => say(out, &help::command_help(command))?,
            None => return Err(Failure::usage(format!("there is no command {name:?}. Run: azproxy help"))),
        },
    }
    Ok(exit::OK)
}

#[cfg(feature = "install")]
fn install_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let missing = |flag: &str| Failure::usage(format!("install: --{flag} is needed. Try: azproxy help install"));
    let args = crate::install::InstallArgs {
        ssh: parsed.value("ssh").ok_or_else(|| missing("ssh"))?.to_string(),
        key: PathBuf::from(parsed.value("key").ok_or_else(|| missing("key"))?),
        name: parsed.value("name").map(str::to_string),
        binary: parsed.value("binary").map(PathBuf::from),
        port: parsed.value("port").map(|port| port.parse::<u16>().ok().filter(|port| *port != 0).ok_or_else(|| Failure::usage("--port is from 1 to 65535"))).transpose()?,
        bind: parsed.value("bind").map(str::to_string),
        https_bind: parsed.value("https-bind").map(str::to_string),
        https_port: parsed.value("https-port").map(|port| port.parse::<u16>().ok().filter(|port| *port != 0).ok_or_else(|| Failure::usage("--https-port is from 1 to 65535"))).transpose()?,
        redirect_port: parsed.value("redirect-port").map(|port| port.parse::<u16>().ok().ok_or_else(|| Failure::usage("--redirect-port is from 1 to 65535, or 0 for none"))).transpose()?,
        require_post_quantum: parsed.has("tls-require-post-quantum"),
        host_key: parsed.value("host-key").map(str::to_string),
    };
    let home = home_of(env)?;
    let label = args.ssh.clone();
    let ssh = azworkspace_core::ssh::OpenSsh::default();
    crate::install::run(&ssh, &home, &args, env.exe_dir.as_deref(), &mut |key| crate::remote::ask_on_terminal(&label, key), &mut azul_crypto::rng::OsRng, out, err)?;
    Ok(exit::OK)
}

#[cfg(not(feature = "install"))]
fn install_command(_parsed: &Parsed, _env: &Env, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

fn connect_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let place_file = parsed.positionals.first().ok_or_else(|| Failure::usage("connect: the place file is needed. Try: azproxy help connect"))?;
    if parsed.has("pin-owner") && parsed.has("publisher") {
        return Err(Failure::usage("connect: give --pin-owner or --publisher, not both"));
    }
    let publisher = match (parsed.has("pin-owner"), parsed.value("publisher")) {
        (true, _) => {
            let owner = home_of(env)?.owner_keys(false)?;
            for note in &owner.notes {
                let _ = writeln!(err, "azproxy: {note}");
            }
            Some(owner.signer_public())
        }
        (false, Some(text)) => Some(connect::parse_publisher(text)?),
        (false, None) => None,
    };
    match (parsed.value("proxy"), parsed.value("root")) {
        (Some(_), Some(_)) => Err(Failure::usage("connect: give --proxy or --root, not both")),
        (None, None) => Err(Failure::usage("connect: say which proxy: --proxy NAME (installed from this computer) or --root DIR (running on this computer)")),
        (None, Some(root)) => {
            let proxy = Store::new(std::path::absolute(root).map_err(|error| Failure::io(root, &error))?);
            let store = pick_site(&proxy, parsed.value("site"), true, &Limits::default())?;
            let bundle = prepare(Path::new(place_file), &store.drive_file(), env.now, publisher)?;
            connect_local(&store, &bundle)?;
            say(out, &format!("connected {} to {}\nNext: azproxy serve --root {}\n", store.root().display(), connect::summary(&bundle.place), proxy.root().display()))?;
            Ok(exit::OK)
        }
        (Some(name), None) => connect_proxy(name, parsed.value("site"), Path::new(place_file), publisher, env, out, err),
    }
}

#[cfg(feature = "install")]
fn connect_proxy(name: &str, site: Option<&str>, place_file: &Path, publisher: Option<[u8; 32]>, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let home = home_of(env)?;
    // The drive file of a link lands in the folder of the site: the script names it with the site it picks.
    let bundle = prepare(place_file, &connect::server_drive_file(site)?, env.now, publisher)?;
    let ssh = azworkspace_core::ssh::OpenSsh::default();
    connect::connect_remote(&ssh, &home, name, site, &bundle, &mut azul_crypto::rng::OsRng, out, err)?;
    Ok(exit::OK)
}

#[cfg(not(feature = "install"))]
fn connect_proxy(_name: &str, _site: Option<&str>, _place_file: &Path, _publisher: Option<[u8; 32]>, _env: &Env, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

fn follow_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let text = parsed.positionals.first().ok_or_else(|| Failure::usage("follow: the link is needed, the whole link with the part after the #. Try: azproxy help follow"))?;
    let bundle = connect::link_bundle(text)?;
    match (parsed.value("proxy"), parsed.value("root")) {
        (Some(_), Some(_)) => Err(Failure::usage("follow: give --proxy or --root, not both")),
        (None, None) => Err(Failure::usage("follow: say which proxy: --proxy NAME (installed from this computer) or --root DIR (running on this computer)")),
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

#[cfg(feature = "install")]
fn follow_proxy(name: &str, site: Option<&str>, bundle: &connect::Bundle, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let home = home_of(env)?;
    let ssh = azworkspace_core::ssh::OpenSsh::default();
    connect::connect_remote(&ssh, &home, name, site, bundle, &mut azul_crypto::rng::OsRng, out, err)?;
    Ok(exit::OK)
}

#[cfg(not(feature = "install"))]
fn follow_proxy(_name: &str, _site: Option<&str>, _bundle: &connect::Bundle, _env: &Env, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

fn push_command(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let file = parsed.positionals.first().ok_or_else(|| Failure::usage("push: the file is needed. Try: azproxy help push"))?;
    let mut limits = Limits::default();
    limits.set_all(&parsed.values("limit"))?;
    match (parsed.value("proxy"), parsed.value("root")) {
        (Some(_), Some(_)) => Err(Failure::usage("push: give --proxy or --root, not both")),
        (None, None) => Err(Failure::usage("push: say which proxy: --proxy NAME (installed from this computer) or --root DIR (running on this computer)")),
        (None, Some(root)) => {
            let proxy = Store::new(std::path::absolute(root).map_err(|error| Failure::io(root, &error))?);
            let store = pick_site(&proxy, parsed.value("site"), true, &limits)?;
            push::accept_report(&store, &limits, env.now, Path::new(file), out)?;
            Ok(exit::OK)
        }
        (Some(name), None) => push_proxy(name, parsed.value("site"), file, &limits, &parsed.values("limit"), env, out, err),
    }
}

#[cfg(feature = "install")]
fn push_proxy(name: &str, site: Option<&str>, file: &str, limits: &Limits, limit_args: &[&str], env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let home = home_of(env)?;
    let ssh = azworkspace_core::ssh::OpenSsh::default();
    let forwarded: Vec<String> = limit_args.iter().map(|text| (*text).to_string()).collect();
    push::push_remote(&ssh, &home, name, site, Path::new(file), &forwarded, limits.sdt.container_bytes as u64, &mut azul_crypto::rng::OsRng, out, err)?;
    Ok(exit::OK)
}

#[cfg(not(feature = "install"))]
fn push_proxy(_name: &str, _site: Option<&str>, _file: &str, _limits: &Limits, _limit_args: &[&str], _env: &Env, _out: &mut dyn Write, _err: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

fn accept_command(parsed: &Parsed, env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    let file = parsed.positionals.first().ok_or_else(|| Failure::usage("accept: the file is needed. Try: azproxy help accept"))?;
    let (config, proxy) = resolve(parsed)?;
    let limits = limits_of(parsed, &config)?;
    let store = pick_site(&proxy, parsed.value("site"), true, &limits)?;
    push::accept_report(&store, &limits, env.now, Path::new(file), out)?;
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
    let report = control::apply(&store, &bundle, env.now)?;
    for line in &report.lines {
        say(out, &format!("{line}\n"))?;
    }
    say(out, &format!("{} applied, {} refused\n", report.applied, report.refused))?;
    if report.restart {
        say(out, "the settings are read when the proxy starts again: sudo systemctl restart azproxy\n")?;
    }
    Ok(if report.refused == 0 { exit::OK } else { exit::REFUSED })
}

fn status_command(parsed: &Parsed, env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    if let Some(name) = parsed.value("proxy") {
        return status_proxy(name, parsed.value("site"), env, out);
    }
    let (config, store) = resolve(parsed)?;
    let limits = limits_of(parsed, &config)?;
    commands::status(&store, &config, &limits, env.now, parsed.value("site"), out)?;
    Ok(exit::OK)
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
    let (user, host) = split_login(&record.login)?;
    let ssh = azworkspace_core::ssh::OpenSsh::default();
    let target = Target { host: host.to_string(), port: record.ssh_port, user: user.to_string(), key_path: record.key.clone(), known_hosts: home.known_hosts() };
    let remote = Remote::new(&ssh, target);
    remote.validate()?;
    trust_host(&ssh, &home, host, record.ssh_port, None, &mut |_| false)?;
    let only = match site {
        Some(host) if crate::store::valid_site_name(host) => format!(" --site {host}"),
        Some(host) => return Err(Failure::usage(format!("{host:?} is not a host name: use lower case letters, digits, - and . (for example pages.example.org)"))),
        None => String::new(),
    };
    let answer = remote.run_ok(&format!("set -eu\nif [ \"$(id -u)\" = 0 ]; then SUDO=''; else SUDO='sudo -n'; fi\n$SUDO {BINARY_PATH} status{only}\n"), SCRIPT_SECONDS, "status")?;
    say(out, &answer.stdout)?;
    Ok(exit::OK)
}

#[cfg(not(feature = "install"))]
fn status_proxy(_name: &str, _site: Option<&str>, _env: &Env, _out: &mut dyn Write) -> Result<i32, Failure> {
    Err(no_ssh())
}

fn dispatch(args: &[String], env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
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
    let command = help::find(first).ok_or_else(|| Failure::usage(format!("there is no command {first:?}. Run: azproxy help")))?;
    if rest.iter().any(|arg| arg == "--help" || arg == "-h") {
        say(out, &help::command_help(command))?;
        return Ok(exit::OK);
    }
    let parsed = args::parse(command, rest)?;
    match command.name {
        "install" => install_command(&parsed, env, out, err),
        "connect" => connect_command(&parsed, env, out, err),
        "follow" => follow_command(&parsed, env, out, err),
        "push" => push_command(&parsed, env, out, err),
        "accept" => accept_command(&parsed, env, out),
        "trust" => trust_command(&parsed, out),
        "apply" => apply_command(&parsed, env, out),
        "package" => package_command(&parsed, env, out, err),
        "cert" => cert_command(&parsed, env, out, err),
        "cert-check" => cert_check_command(&parsed, env, out),
        "serve" => serve_command(&parsed, err),
        "sync" => sync_command(&parsed, env, out, err),
        "status" => status_command(&parsed, env, out),
        "list" => list_command(env, out),
        "keygen" => {
            let (config, _) = resolve(&parsed)?;
            commands::keygen(&root_of(&parsed, &config)?, out)?;
            Ok(exit::OK)
        }
        "print-unit" => {
            let (config, _) = resolve(&parsed)?;
            commands::print_unit(&root_of(&parsed, &config)?.display().to_string(), out)?;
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
