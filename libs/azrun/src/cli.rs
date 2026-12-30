//! The command line of azrun.
//!
//! `azrun serve` is the runner: it listens on a unix socket and starts the apps the proxy announces. The other commands call a
//! runner that is running: `state`, `logs`, `health`, and the calls of the proxy (`announce`, `switch`, `stop`, `restart`), which a
//! person uses to try a version by hand.

use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
    thread,
};

use azlin_sdt::sitemeta::Mode as SdtMode;

use crate::{
    callers::Callers,
    cap::Caps,
    client,
    engine::{self, Engine, Landlock},
    instance::Context,
    leftover,
    limits::Limits,
    mounts,
    network::Network,
    networks::Networks,
    plan::{Announce, Mode},
    ports::PortPool,
    server, sys, unit,
    words::Kept,
    VERSION,
};

const SERVE_FLAGS: &[&str] = &["--home", "--socket", "--engine", "--tools", "--cache", "--set"];
const SERVE_SWITCHES: &[&str] = &["--exit-when-stdin-closes", "--no-sandbox-for-tests", "--author-files", "--without-walls"];

/// What `main` does before anything else. `azrun serve` that no service manager started gets a process above it, which starts it again after a
/// crash; in that process this returns the exit code when the runner has ended for good. In the runner itself, and in the host of the
/// sandboxes, a panic ends the program, but for the work of one visitor or one site, which has a wall of its own
/// (`azlin_contain::on_this_thread`).
#[must_use]
pub fn first(args: &[String]) -> Option<i32> {
    match args.first().map(String::as_str) {
        Some("serve") => match azlin_service_parent::begin("azrun", &[]) {
            azlin_service_parent::Part::Over(code) => return Some(code),
            azlin_service_parent::Part::Service => crate::fault::others_end("azrun"),
        },
        Some(crate::functions::host::HOST_COMMAND_WORD) => crate::fault::others_end("azrun"),
        _ => {}
    }
    None
}

/// Flags and switches of one command, parsed.
struct Flags {
    values: Vec<(String, String)>,
    switches: Vec<String>,
}

impl Flags {
    fn parse(command: &str, args: &[String], valued: &[&str], switches: &[&str]) -> Result<Flags, String> {
        let mut flags = Flags { values: Vec::new(), switches: Vec::new() };
        let mut at = 0;
        while at < args.len() {
            let word = args[at].as_str();
            if switches.contains(&word) {
                flags.switches.push(word.to_string());
                at += 1;
            } else if valued.contains(&word) {
                let value = args.get(at + 1).ok_or_else(|| format!("azrun {command}: {word} needs a value"))?;
                flags.values.push((word.to_string(), value.clone()));
                at += 2;
            } else {
                let known: Vec<&str> = valued.iter().chain(switches.iter()).copied().collect();
                return Err(format!("azrun {command}: {word} is no flag of this command; the flags are {}. Run azrun help {command}.", known.join(", ")));
            }
        }
        Ok(flags)
    }

    fn one(&self, name: &str) -> Option<&str> {
        self.values.iter().rev().find(|(have, _)| have == name).map(|(_, value)| value.as_str())
    }

    fn all(&self, name: &str) -> Vec<&str> {
        self.values.iter().filter(|(have, _)| have == name).map(|(_, value)| value.as_str()).collect()
    }

    fn switch(&self, name: &str) -> bool {
        self.switches.iter().any(|have| have == name)
    }
}

const HELP: &str = "azrun runs the apps of an azproxy: it starts each app under Wasmer (WASIX) on a loopback port, keeps it healthy and passes the requests of the proxy to it.

Start here
  azrun serve --home DIR --engine PATH  run the runner: it listens on a unix socket and starts the apps the proxy announces
  azrun state --socket PATH             the networks of the server, their sites with the versions, the ports and the health
  azrun logs --socket PATH --network NAME --site HOST  the last lines of the log of a site
  azrun health --socket PATH            one line that says whether the runner takes calls
  azrun announce --socket PATH --network NAME --site HOST --version N --dir DIR   start a version by hand
  azrun switch --socket PATH --network NAME --site HOST --version N               make a ready version the live one
  azrun stop --socket PATH --network NAME --site HOST --version N                 stop a version
  azrun restart --socket PATH --network NAME --site HOST --version N              end the process of a version and start it again
  azrun print-unit                      the systemd unit of the runner, as the install of azproxy writes it
  azrun version                         the version of this build
  azrun help COMMAND                    the sentence, the usage, the examples and the flags of one command
";

fn help_for(command: &str) -> Option<String> {
    let text = match command {
        "serve" => "Runs the runner: it listens on a unix socket (mode 0660), starts the apps that the proxy announces and passes the requests of visitors to them.

usage
  azrun serve --home DIR --engine PATH [--socket PATH] [--tools DIR] [--cache DIR] [--set NAME=VALUE]

examples
  # the runner of a proxy, as its service unit starts it
  azrun serve --home /var/lib/azrun --engine /var/lib/azrun/engine/wasmer --socket /run/azrun/azrun.sock
  # a smaller number of versions at the same time
  azrun serve --home /var/lib/azrun --engine /opt/wasmer/bin/wasmer --set instances=2

flags
  --home DIR            the folder of the runner: for each network the mounts, run folders, secrets, logs and the spool of bodies
  --engine PATH         the wasmer of the tools store
  --socket PATH         where to listen; HOME/azrun.sock by default
  --tools DIR           the folder with the packages of the tools store, one file for each digest; HOME/tools by default
  --cache DIR           the compiled code of the runtimes, which the apps read; HOME/engine-cache by default. Each
                        processor has a folder of its own in it, so a disk that moves to another machine brings no code that does not run
  --set NAME=VALUE      one setting: instances, instances-per-site, port-first, port-last, idle-minutes, connections, head-bytes,
                        read-seconds, memory-body-bytes, spool-mb, spool-mb-of-a-site, failed-starts,
                        memory-grace-seconds, kill-after-seconds, sandboxes, sandboxes-per-site, sandboxes-ahead, function-connections, function-queue,
                        function-queue-seconds
  --exit-when-stdin-closes  ends the runner when its standard input closes, for a proxy that starts it as a child
  --no-sandbox-for-tests    starts the commands as programs of this machine, without Wasmer; for tests only
  --without-walls       starts apps also where the system cannot keep a website out of the files of the others (a Linux without
                        Landlock, a Mac whose sandbox does not hold): only for a machine whose websites are all your own. The
                        state says so
  --author-files        reads the azproxy.json of a folder that is not packaged
",
        "state" => "Prints the state of the runner as JSON: the networks, and for each its sites, their live version, every version with its state, port, restarts and memory.

usage
  azrun state --socket PATH [--network NAME [--site HOST]]

examples
  azrun state --socket /run/azrun/azrun.sock
  azrun state --socket /run/azrun/azrun.sock --network 3f9a0c1122334455667788990011aabb.2 --site blog.example.org

A server that went from one network to another can have the same host in both. NAME is the name of the folder of the network, as this command prints it
without --network: the id and a number, or local-ID.NUMBER for a server that is in no network.
",
        "logs" => "Prints the last lines of the log of a site: its app, its requests and the notes of the runner.

usage
  azrun logs --socket PATH --network NAME --site HOST [--lines N]

examples
  azrun logs --socket /run/azrun/azrun.sock --network 3f9a0c1122334455667788990011aabb.2 --site blog.example.org --lines 50
",
        "health" => "Prints one line that says whether the runner takes calls.

usage
  azrun health --socket PATH
",
        "announce" => "Starts a version of a site from a version folder (sdt.toml and tree/). A secret is read from a file, never from the command line.

usage
  azrun announce --socket PATH --network NAME --site HOST --version N --dir DIR [--mode live|candidate|preview] [--secret-file NAME=FILE]

examples
  azrun announce --socket /run/azrun/azrun.sock --network 3f9a0c1122334455667788990011aabb.2 --site blog.example.org --version 3 --dir /var/lib/azproxy/networks/3f9a0c1122334455667788990011aabb.2/sites/blog.example.org/versions/3-ab12 --secret-file WP_SECRET=/etc/azproxy/wp_secret
",
        "switch" | "stop" | "restart" => "switch makes a version that is ready the live one of its site (its before-switch jobs run first and the old version drains). stop ends a version. restart ends the process of a version and starts it again.

usage
  azrun switch --socket PATH --network NAME --site HOST --version N
  azrun stop --socket PATH --network NAME --site HOST --version N
  azrun restart --socket PATH --network NAME --site HOST --version N

examples
  azrun switch --socket /run/azrun/azrun.sock --network 3f9a0c1122334455667788990011aabb.2 --site blog.example.org --version 4
",
        "print-unit" => "Prints the systemd unit of the runner: its own user, only the loopback network for the apps, the folders it may write, and the socket the proxy connects to.

usage
  azrun print-unit [--instance NAME] [--binary PATH] [--engine PATH]

examples
  azrun print-unit
  azrun print-unit --instance shop --engine /var/lib/azrun-shop/engine/wasmer

flags
  --instance NAME       the runner that goes with the proxy of that instance name; the default runner without it
  --binary PATH         where azrun is installed; /usr/local/bin/azrun by default
  --engine PATH         the wasmer of the tools store; HOME/engine/wasmer by default
",
        "version" => "Prints the version of this build.\n\nusage\n  azrun version\n",
        _ => return None,
    };
    Some(text.to_string())
}

/// Runs the command line and returns the exit code.
pub fn run(args: &[String]) -> i32 {
    let mut out = std::io::stdout();
    let mut err = std::io::stderr();
    let Some((command, rest)) = args.split_first() else {
        let _ = write!(out, "{HELP}");
        return 0;
    };
    let outcome = match command.as_str() {
        "help" | "--help" | "-h" => match rest.first() {
            None => {
                let _ = write!(out, "{HELP}");
                Ok(())
            }
            Some(name) => match help_for(name) {
                Some(text) => {
                    let _ = write!(out, "{text}");
                    Ok(())
                }
                None => Err(format!("azrun help: {name} is no command. The commands are serve, state, logs, health, announce, switch, stop, restart, print-unit and version.")),
            },
        },
        "version" | "--version" => {
            let _ = writeln!(out, "azrun {VERSION}");
            Ok(())
        }
        "serve" => serve(rest, &mut out),
        "print-unit" => print_unit(rest, &mut out),
        // Started by the runner itself, and in no help.
        crate::functions::host::HOST_COMMAND_WORD => sandbox_host(rest),
        #[cfg(target_os = "macos")]
        word if word == crate::walls_mac::LOOK_WORD => crate::walls_mac::look(rest, &mut out),
        "state" => call_state(rest, &mut out),
        "logs" => call_logs(rest, &mut out),
        "health" => call_health(rest, &mut out),
        "announce" => call_announce(rest, &mut out),
        "switch" | "stop" | "restart" => call_target(command, rest, &mut out),
        other => Err(format!("azrun: {other} is no command. Run azrun help.")),
    };
    match outcome {
        Ok(()) => 0,
        Err(text) => {
            let _ = writeln!(err, "{text}");
            1
        }
    }
}

fn wants_help(command: &str, args: &[String], out: &mut dyn Write) -> bool {
    if args.iter().any(|word| word == "--help" || word == "-h") {
        if let Some(text) = help_for(command) {
            let _ = write!(out, "{text}");
        }
        return true;
    }
    false
}

fn serve(args: &[String], out: &mut dyn Write) -> Result<(), String> {
    if wants_help("serve", args, out) {
        return Ok(());
    }
    let flags = Flags::parse("serve", args, SERVE_FLAGS, SERVE_SWITCHES)?;
    let home = PathBuf::from(flags.one("--home").ok_or("azrun serve: --home DIR is needed (the folder of the runner). Run azrun help serve.")?);
    if !crate::plan::plain_absolute(&home) {
        return Err(format!("azrun serve: --home {} is an absolute path without . and .. parts", home.display()));
    }
    let mut limits = Limits::default();
    for setting in flags.all("--set") {
        let (name, value) = setting.split_once('=').ok_or_else(|| format!("azrun serve: --set {setting} is written NAME=VALUE"))?;
        limits.set(name, value).map_err(|why| format!("azrun serve: {why}"))?;
    }
    limits.check().map_err(|why| format!("azrun serve: {why}"))?;
    let began = crate::unit::began(&|name| std::env::var(name).ok());
    let mut engine = if flags.switch("--no-sandbox-for-tests") {
        without_a_sandbox(began)?
    } else {
        let program = PathBuf::from(flags.one("--engine").ok_or("azrun serve: --engine PATH is needed (the wasmer of the tools store). Run azrun help serve.")?);
        if !program.is_file() {
            return Err(format!("azrun serve: the engine {} is not a file", program.display()));
        }
        Engine::Wasmer {
            program,
            tools: flags.one("--tools").map_or_else(|| home.join("tools"), PathBuf::from),
            // the walls are tried further down, and until then no app could start
            kept: Kept::EngineOnly,
            cache: flags.one("--cache").map_or_else(|| home.join("engine-cache"), PathBuf::from).join(std::env::consts::ARCH),
        }
    };
    // The shutdown signals are blocked before any thread exists, so that every thread has them blocked and one thread takes them.
    sys::block_shutdown_signals();
    mounts::make_private_dir(&home).map_err(|error| format!("azrun serve: {}: {error}", home.display()))?;
    if let Engine::Wasmer { cache, .. } = &engine {
        mounts::make_private_dir(&crate::compiled::store(cache)).map_err(|error| format!("azrun serve: {}: {error}", cache.display()))?;
    }
    let socket = flags.one("--socket").map_or_else(|| home.join("azrun.sock"), PathBuf::from);
    let _home = leftover::claim(&home).map_err(|why| format!("azrun serve: {why}"))?;
    if let Engine::Wasmer { kept, .. } = &mut engine {
        let asked = if flags.switch("--without-walls") { Landlock::GoWithout } else { Landlock::Needed };
        let (found, says) = engine::kept_here(asked, &home);
        *kept = found;
        if let Some(says) = says {
            let _ = writeln!(out, "azrun: the walls of the apps: {says}");
        }
    }
    let listener = server::bind(&socket).map_err(|why| format!("azrun serve: {why}"))?;
    let left = leftover::sweep(&home);
    if left > 0 {
        let _ = writeln!(out, "azrun: {left} process(es) that an earlier run left were ended");
    }
    // Before the first app, and after the ones of an earlier run are gone: their groups can be removed now.
    let (caps, refused) = Caps::take(&|name| std::env::var(name).ok());
    let _ = writeln!(out, "azrun: memory cap of the apps: {}{}", caps.standing().sentence(), refused.map_or_else(String::new, |error| format!(": {error}")));
    let ports = PortPool::new(limits.port_first, limits.port_last);
    let callers = Callers::find(&(limits.port_first..=limits.port_last)).ok_or("azrun serve: no row of free ports to call the apps from: other programs listen between 10000 and 32767")?;
    let walls = crate::engine::kept(&engine);
    let context = Context { home: home.clone(), engine, limits, ports, callers: Arc::new(callers), compiled: Default::default(), crews: Default::default(), caps: Arc::new(caps), on_disk: Default::default(), versions: Default::default(), sandboxes: Default::default() };
    let networks = Networks::new(context, if flags.switch("--author-files") { SdtMode::Author } else { SdtMode::Built });
    let server = Arc::new(server::Server::spawn(Arc::clone(&networks), listener, socket.clone(), began));
    if let Some(watched) = crate::watchdog::Watched::of(&|name| std::env::var(name).ok(), std::process::id()) {
        let socket = socket.clone();
        // It ends with the process: systemd asks no more once the service stops.
        thread::Builder::new()
            .name("azrun-watchdog".to_string())
            .spawn(move || {
                crate::fault::again("azrun", "the word to systemd", &|| false, &mut || {
                    watched.run(&std::sync::atomic::AtomicBool::new(false), &mut || crate::client::call(&socket, "GET", "/v1/state", &[], b"", std::time::Duration::from_secs(10)).is_ok());
                });
            })
            .map_err(|error| format!("azrun serve: the thread for the watchdog of systemd: {error}"))?;
    }
    let others = Arc::clone(&networks);
    crate::fault::begun("azrun", "the old folders of networks that this server left", thread::Builder::new().name("azrun-others".to_string()).spawn(move || {
        crate::fault::again("azrun", "the old folders of networks that this server left", &|| false, &mut || {
            loop {
                // The proxy has named every network that it still has sites of long before that.
                thread::sleep(std::time::Duration::from_secs(60));
                others.empty_the_others();
            }
        });
    }));
    // drop: a runner whose log is closed still runs its apps, and `azrun state` says the walls too
    let _ = writeln!(out, "azrun: walls of the apps: {}", walls.sentence());
    let _ = writeln!(out, "azrun {VERSION} listens on {} with the home {}", socket.display(), home.display());
    let _ = out.flush();
    let ending = {
        let (networks, server) = (Arc::clone(&networks), Arc::clone(&server));
        move |why: &str| {
            let _ = writeln!(std::io::stderr(), "azrun: {why}; the apps stop now");
            server.stop();
            networks.shutdown();
        }
    };
    let signal_end = ending.clone();
    let _ = thread::Builder::new().name("azrun-signals".to_string()).spawn(move || {
        let signal = sys::wait_shutdown_signal();
        signal_end(&format!("signal {signal}"));
    });
    if flags.switch("--exit-when-stdin-closes") {
        let stdin_end = ending;
        let _ = thread::Builder::new().name("azrun-stdin".to_string()).spawn(move || {
            let mut sink = [0u8; 256];
            let mut stdin = std::io::stdin();
            while matches!(stdin.read(&mut sink), Ok(count) if count > 0) {}
            stdin_end("the standard input closed");
        });
    }
    server.wait();
    // The accept loop ended: the thread that ended it stops the apps. This call waits for the same end, so the process ends after the apps do.
    networks.shutdown();
    Ok(())
}

#[cfg(all(feature = "sandbox", target_os = "linux"))]
fn sandbox_host(args: &[String]) -> Result<(), String> {
    match crate::functions::inside::run(args)? {
        0 => Ok(()),
        code => Err(format!("azrun sandbox-host: ended with {code}")),
    }
}

#[cfg(not(all(feature = "sandbox", target_os = "linux")))]
fn sandbox_host(_args: &[String]) -> Result<(), String> {
    Err("this azrun was built without the engine for server functions".to_string())
}

fn print_unit(args: &[String], out: &mut dyn Write) -> Result<(), String> {
    if wants_help("print-unit", args, out) {
        return Ok(());
    }
    let flags = Flags::parse("print-unit", args, &["--instance", "--binary", "--engine"], &[])?;
    let names = unit::Names::new(flags.one("--instance"))?;
    let engine = flags.one("--engine").map_or_else(|| format!("{}/engine/wasmer", names.home()), str::to_string);
    // A share that cannot be read must not stop an update: the usual one is as good.
    let share = std::fs::read_to_string(names.share_file()).ok().and_then(|text| unit::percent(&text).ok()).unwrap_or(unit::MEMORY_PERCENT);
    let text = unit::unit_text(&names, flags.one("--binary").unwrap_or(unit::BINARY_PATH), &engine, share, crate::room::total_mib())?;
    let _ = write!(out, "{text}");
    Ok(())
}

fn socket_of(command: &str, flags: &Flags) -> Result<PathBuf, String> {
    flags.one("--socket").map(PathBuf::from).ok_or_else(|| format!("azrun {command}: --socket PATH is needed (the socket of the runner). Run azrun help {command}."))
}

fn network_of(command: &str, flags: &Flags) -> Result<Network, String> {
    let name = flags.one("--network").ok_or_else(|| format!("azrun {command}: --network NAME is needed: azrun state shows the networks of this server. Run azrun help {command}."))?;
    Network::parse(name).ok_or_else(|| format!("azrun {command}: --network {name} is no name of a network: azrun state shows them"))
}

fn site_of(command: &str, flags: &Flags) -> Result<String, String> {
    flags.one("--site").map(str::to_string).ok_or_else(|| format!("azrun {command}: --site HOST is needed. Run azrun help {command}."))
}

fn version_of(command: &str, flags: &Flags) -> Result<u64, String> {
    flags.one("--version").and_then(|text| text.parse().ok()).ok_or_else(|| format!("azrun {command}: --version N is needed, the number of the version. Run azrun help {command}."))
}

fn show(reply: &client::Reply, out: &mut dyn Write) -> Result<(), String> {
    let text = reply.text();
    if reply.status >= 400 {
        let sentence = reply.json().ok().and_then(|value| value.get("error").and_then(|error| error.as_str().map(str::to_string))).unwrap_or_else(|| text.trim().to_string());
        return Err(format!("azrun: the runner answered {}: {sentence}", reply.status));
    }
    let _ = write!(out, "{text}");
    Ok(())
}

fn call_state(args: &[String], out: &mut dyn Write) -> Result<(), String> {
    if wants_help("state", args, out) {
        return Ok(());
    }
    let flags = Flags::parse("state", args, &["--socket", "--network", "--site"], &[])?;
    let socket = socket_of("state", &flags)?;
    let reply = match (flags.one("--network"), flags.one("--site")) {
        (None, None) => client::get_of_all(&socket, "/v1/state")?,
        (_, site) => client::get(&socket, &network_of("state", &flags)?, &site.map_or_else(|| "/v1/state".to_string(), |site| format!("/v1/state?site={site}")))?,
    };
    show(&reply, out)
}

fn call_logs(args: &[String], out: &mut dyn Write) -> Result<(), String> {
    if wants_help("logs", args, out) {
        return Ok(());
    }
    let flags = Flags::parse("logs", args, &["--socket", "--network", "--site", "--lines"], &[])?;
    let site = site_of("logs", &flags)?;
    let lines = flags.one("--lines").unwrap_or("100");
    show(&client::get(&socket_of("logs", &flags)?, &network_of("logs", &flags)?, &format!("/v1/logs?site={site}&lines={lines}"))?, out)
}

fn call_health(args: &[String], out: &mut dyn Write) -> Result<(), String> {
    if wants_help("health", args, out) {
        return Ok(());
    }
    let flags = Flags::parse("health", args, &["--socket"], &[])?;
    show(&client::get_of_all(&socket_of("health", &flags)?, "/v1/health")?, out)
}

fn call_announce(args: &[String], out: &mut dyn Write) -> Result<(), String> {
    if wants_help("announce", args, out) {
        return Ok(());
    }
    let flags = Flags::parse("announce", args, &["--socket", "--network", "--site", "--version", "--dir", "--mode", "--secret-file"], &[])?;
    let mode = match flags.one("--mode") {
        None | Some("live") => Mode::Live,
        Some("candidate") => Mode::Candidate,
        Some("preview") => Mode::Preview,
        Some(other) => return Err(format!("azrun announce: --mode {other} is live, candidate or preview")),
    };
    let mut secrets = Vec::new();
    for pair in flags.all("--secret-file") {
        let (name, file) = pair.split_once('=').ok_or_else(|| format!("azrun announce: --secret-file {pair} is written NAME=FILE"))?;
        let value = std::fs::read_to_string(Path::new(file)).map_err(|error| format!("azrun announce: {file}: {error}"))?;
        secrets.push((name.to_string(), value.trim_end_matches(['\n', '\r']).to_string()));
    }
    let dir = std::fs::canonicalize(flags.one("--dir").ok_or("azrun announce: --dir DIR is needed, the folder of the version. Run azrun help announce.")?).map_err(|error| format!("azrun announce: --dir: {error}"))?;
    let call = Announce { site: site_of("announce", &flags)?, version: version_of("announce", &flags)?, dir, mode, secrets, relay: None, outside: None, apart: false };
    show(&client::post_json(&socket_of("announce", &flags)?, &network_of("announce", &flags)?, "/v1/version", &call.to_json())?, out)
}

fn call_target(command: &str, args: &[String], out: &mut dyn Write) -> Result<(), String> {
    if wants_help(command, args, out) {
        return Ok(());
    }
    let flags = Flags::parse(command, args, &["--socket", "--network", "--site", "--version"], &[])?;
    let body = serde_json::json!({ "site": site_of(command, &flags)?, "version": version_of(command, &flags)? }).to_string();
    show(&client::post_json(&socket_of(command, &flags)?, &network_of(command, &flags)?, &format!("/v1/{command}"), &body)?, out)
}

/// A test starts the commands of an app as plain programs. A service has the sites of strangers, so a line in its unit cannot take their walls away.
fn without_a_sandbox(began: crate::unit::Began) -> Result<Engine, String> {
    match began {
        crate::unit::Began::ByHand => Ok(Engine::Direct),
        crate::unit::Began::Service => Err("azrun serve: --no-sandbox-for-tests is for a test that a person starts, and a service manager started this one. Take it out of the unit".to_string()),
    }
}

#[cfg(test)]
#[path = "cli_test.rs"]
mod tests;
