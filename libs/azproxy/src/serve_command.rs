//! The commands that are the server itself: `azproxy serve`, `azproxy serve --file` on the own computer, and `azproxy sync`.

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
    args::Parsed,
    cli::{home_of, limits_of, resolve, say, Env},
    clock::{self, Clock},
    ending::stop_on_signal,
    localserve,
    runner::Runner,
    serve::load_current,
    server::Shared,
    status::State,
    store::pick_site,
};

/// What `main` does before anything else. `azproxy serve` that no service manager started gets a process above it, which starts it again after a
/// crash; in that process this returns the exit code when the service has ended for good. In the service itself a panic ends the program, but
/// for the work of one visitor or one site, which has a wall of its own (`azlin_contain::on_this_thread`).
#[must_use]
pub fn first(args: &[String]) -> Option<i32> {
    if args.first().map(String::as_str) != Some("serve") {
        return None;
    }
    // TRY_LATER: a changed setting is read by a new start.
    match azlin_service_parent::begin("azproxy", &[exit::TRY_LATER]) {
        azlin_service_parent::Part::Over(code) => Some(code),
        azlin_service_parent::Part::Service => {
            #[cfg(windows)]
            azrun::os::service::log_beside(args, "--config", "azproxy");
            azrun::fault::others_end("azproxy");
            None
        }
    }
}

/// `azproxy sync`: one look at the place of a site, now.
///
/// # Errors
///
/// A usage failure (64) for a site that is not named, the failures of the settings file and of the disk.
pub fn sync(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    let (config, proxy) = resolve(parsed)?;
    let limits = limits_of(parsed, &config)?;
    let store = pick_site(&proxy, parsed.value("site"), false, &limits)?;
    store.ensure()?;
    let shared = Shared::new(load_current(&store, &limits, &mut |line| {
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

/// `azproxy serve`: the server, until it is stopped.
///
/// # Errors
///
/// A usage failure (64), the failures of the settings file, and the one that ended the server.
pub fn serve(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, Failure> {
    if parsed.has("file") {
        return serve_file(parsed, env, out, err, &AtomicBool::new(false));
    }
    for flag in ["lan", "public"] {
        if parsed.has(flag) {
            return Err(Failure::usage(format!("serve: --{flag} is for a page served from a file: azproxy serve --file PATH --{flag}. Try: azproxy help serve")));
        }
    }
    let (mut config, store) = resolve(parsed)?;
    config.runtime = env.vars.get("RUNTIME_DIRECTORY").and_then(|dirs| dirs.split(':').next().map(PathBuf::from));
    let limits = limits_of(parsed, &config)?;
    let clock: Clock = Arc::new(clock::now);
    let stop = stop_on_signal();
    let opener = S3Opener::default();
    let mut log = |line: &str| {
        let _ = writeln!(err, "azproxy: {line}");
    };
    crate::serve::serve(&store, &config, &limits, &opener, &UreqTransport::for_links(limits.link_private), &clock, &stop, &mut log)?;
    azrun::sys::say_ended();
    Ok(exit::OK)
}

/// `serve --file PATH [--lan] [--port N] [--bind ADDRESS] [--public]`: a page served from this computer for a look.
pub(crate) fn serve_file(parsed: &Parsed, env: &Env, out: &mut dyn Write, err: &mut dyn Write, stop: &AtomicBool) -> Result<i32, Failure> {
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
    crate::serve::serve(&prepared.store, &prepared.config, &prepared.limits, &opener, &UreqTransport::for_links(prepared.limits.link_private), &clock, stop, &mut log)?;
    Ok(exit::OK)
}
