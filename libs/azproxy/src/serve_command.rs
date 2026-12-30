//! The commands that are the server itself: `azproxy serve` and `azproxy sync`.

use std::{
    io::Write,
    path::PathBuf,
    sync::Arc,
};

use azdrive_cli::{
    tools::exit::{self, Failure},
    transport::UreqTransport,
    upload::S3Opener,
};

use crate::{
    args::Parsed,
    cli::{limits_of, resolve, say, settings_of, Env},
    clock::{self, Clock},
    ending::stop_on_signal,
    runner::Runner,
    serve::load_current,
    server::Shared,
    status::State,
    store::{pick_site, rooms},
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

/// A service manager, or the process above this one ([`first`]), starts the server again. This is the last line for a person who has neither.
fn with_the_command(failure: Failure, parsed: &Parsed) -> Failure {
    Failure { message: format!("{}. If nothing does: azproxy serve{}", failure.message, parsed.flags_text()), ..failure }
}

/// `azproxy serve`: the server, until it is stopped.
///
/// # Errors
///
/// A usage failure (64), the failures of the settings file, and the one that ended the server.
pub fn serve(parsed: &Parsed, env: &Env, err: &mut dyn Write) -> Result<i32, Failure> {
    let mut config = settings_of(parsed)?;
    // The server is in this folder from its start to its end. It does not keep the owner from moving it: it ends then, and begins again in the other one.
    let store = rooms::open(&config.root)?;
    config.runtime = env.vars.get("RUNTIME_DIRECTORY").and_then(|dirs| dirs.split(':').next().map(PathBuf::from));
    let limits = limits_of(parsed, &config)?;
    let clock: Clock = Arc::new(clock::now);
    let stop = stop_on_signal();
    let opener = S3Opener::default();
    let mut log = |line: &str| {
        let _ = writeln!(err, "azproxy: {line}");
    };
    crate::serve::serve(&store, &config, &limits, &opener, &UreqTransport::for_links(limits.link_private), &clock, &stop, &mut log).map_err(|failure| if failure.code == "restart" { with_the_command(failure, parsed) } else { failure })?;
    Ok(exit::OK)
}

#[cfg(test)]
#[path = "serve_command_test.rs"]
mod tests;
