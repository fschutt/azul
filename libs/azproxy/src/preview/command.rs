//! `azproxy preview PATH`: starts the server for one site, and packs the folder again when it changes, until Ctrl-C.

use std::{
    io::Write,
    net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket},
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use azdrive_cli::tools::exit::{self, Failure};
use azul_crypto::rng::OsRng;

use super::{
    bench::{Bench, Own, Taken, LOCAL_SITE},
    watch::{Now, Rest, Watched, EACH},
    Cannot, Preview,
};
use crate::{
    args::Parsed,
    cli::say,
    clock::{self, Clock},
    config::Exposure,
    lan::is_lan_address,
    server::{Mode, Server, Shared},
    sites::Sites,
};

/// The port when `--port` does not say one.
const DEFAULT_PORT: u16 = 8080;
/// How soon Ctrl-C is seen.
const TICK: Duration = Duration::from_millis(50);

/// The address of this computer on a local network: the one that its own route to the network uses. A UDP socket that is connected only chooses the route, and
/// sends no packet. `None` when there is no route, or the route is a public address.
fn lan_address() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    let address = socket.local_addr().ok()?.ip();
    (is_lan_address(address) && !address.is_loopback()).then_some(address)
}

/// Where the preview listens: on this computer, or with `--lan` at its address on the local network, which is `found`.
fn listens_on(lan: bool, found: Option<IpAddr>) -> Result<(IpAddr, Exposure), Failure> {
    match (lan, found) {
        (false, _) => Ok((IpAddr::V4(Ipv4Addr::LOCALHOST), Exposure::ThisComputer)),
        (true, Some(address)) => Ok((address, Exposure::LocalNetwork)),
        (true, None) => Err(Failure::new(exit::REFUSED, "no-lan-address", "preview --lan: this computer has no address on a local network. Without --lan the preview is for this computer")),
    }
}

/// `azproxy preview PATH [--port N] [--lan]`.
///
/// # Errors
///
/// A usage failure (64) for a missing path or a port that is none, a refusal (2) for a folder that cannot be packed at the start, (74) for a port that is taken.
pub fn preview(parsed: &Parsed, out: &mut dyn Write) -> Result<i32, Failure> {
    let asked = Asked::of(parsed)?;
    // Before any other thread starts: the signals are kept for one.
    let stop = crate::ending::stop_on_signal();
    run(&asked, out, &stop)
}

/// What the words of the command say.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Asked {
    pub path: String,
    pub port: u16,
    pub lan: bool,
}

impl Asked {
    pub(crate) fn of(parsed: &Parsed) -> Result<Asked, Failure> {
        let Some(path) = parsed.positionals.first() else {
            return Err(Failure::usage("preview: say which folder or .sdt file: azproxy preview FOLDER. For a link to a version on your servers: azproxy site preview"));
        };
        let port = match parsed.value("port") {
            None => DEFAULT_PORT,
            Some(text) => text.parse::<u16>().ok().filter(|port| *port != 0).ok_or_else(|| Failure::usage("--port is from 1 to 65535"))?,
        };
        Ok(Asked { path: path.clone(), port, lan: parsed.has("lan") })
    }
}

/// Serves until `stop` is set.
pub(crate) fn run(asked: &Asked, out: &mut dyn Write, stop: &AtomicBool) -> Result<i32, Failure> {
    let source = Path::new(&asked.path);
    if !source.exists() {
        return Err(Failure::new(exit::REFUSED, "preview-path", format!("{} is not there", asked.path)));
    }
    let (address, exposure) = listens_on(asked.lan, if asked.lan { lan_address() } else { None })?;
    let own = Own::make(&mut OsRng)?;
    let mut bench = Bench::in_folder(own.dir(), clock::now(), &mut OsRng)?;
    let mut watched = Watched::new(source);
    let mut rest = Rest::new(watched.look());
    let first = bench.take(source, clock::now(), &mut OsRng)?;

    let sites = Arc::new(Sites::new());
    let preview = Arc::new(Preview::new(address, clock::now().saturating_mul(1000)));
    sites.set_preview(Arc::clone(&preview));
    let clock: Clock = Arc::new(clock::now);
    let server = Server::bind_exposed(&address.to_string(), asked.port, Mode::Plain, exposure, Arc::clone(&sites), bench.limits().clone(), clock)?;
    let mut teller = Teller { path: &asked.path, said: Vec::new(), left_out: Vec::new() };
    let start = teller.start(server.addr(), asked.lan, &first);
    let shared = Arc::new(Shared::new(Some(first.site)));
    sites.add(LOCAL_SITE, Arc::clone(&shared));
    let end = server.stop_handle();
    thread::scope(|scope| {
        let serving = thread::Builder::new().name("azproxy-preview".to_string()).spawn_scoped(scope, move || server.run()).map_err(|error| Failure::io("a thread for the preview", &error))?;
        let told = (|| -> Result<(), Failure> {
            tell(out, &start)?;
            while pause(stop, &serving) {
                for sentence in preview.policies_to_say() {
                    tell(out, &format!("{sentence}\n"))?;
                }
                let began = Instant::now();
                let now = rest.after(watched.look(), began);
                let looked = began.elapsed();
                match now {
                    Now::Same | Now::Settling => {}
                    Now::Pack => {
                        // The site file first: it says which files belong to the site.
                        watched.read_again();
                        rest.packs(watched.look());
                        match bench.take(source, clock::now(), &mut OsRng) {
                            Ok(taken) => {
                                let line = teller.changed(&taken);
                                shared.set(taken.site);
                                preview.took();
                                tell(out, &line)?;
                            }
                            Err(failure) => {
                                preview.failed(&failure.message);
                                tell(out, &teller.failed(&failure))?;
                            }
                        }
                    }
                }
                // A large folder is looked at less often, so that this takes a tenth of one processor at most.
                let more = (looked * 10).saturating_sub(EACH);
                let until = Instant::now() + more;
                while Instant::now() < until && !stop.load(Ordering::SeqCst) {
                    thread::sleep(TICK);
                }
            }
            Ok(())
        })();
        end.stop();
        told
    })?;
    Ok(exit::OK)
}

/// Waits for the time of the next look; `false` when the preview ends.
fn pause(stop: &AtomicBool, serving: &thread::ScopedJoinHandle<'_, ()>) -> bool {
    let until = Instant::now() + EACH;
    while Instant::now() < until {
        if stop.load(Ordering::SeqCst) || serving.is_finished() {
            return false;
        }
        thread::sleep(TICK);
    }
    true
}

fn tell(out: &mut dyn Write, text: &str) -> Result<(), Failure> {
    say(out, text)?;
    out.flush().map_err(|error| Failure::io("the output", &error))
}

/// The lines for the terminal. What was said once is not said again after each change.
struct Teller<'a> {
    path: &'a str,
    said: Vec<String>,
    left_out: Vec<Cannot>,
}

impl Teller<'_> {
    fn start(&mut self, address: SocketAddr, lan: bool, taken: &Taken) -> String {
        let who = if lan { "Every device in your network can open it.\n" } else { "" };
        let news = self.news(taken);
        format!("Preview of {}: http://{address}/\n{who}{news}The page reloads when a file changes. Stop it with Ctrl-C.\n", self.path)
    }

    fn changed(&mut self, taken: &Taken) -> String {
        let count = taken.site.files().len();
        format!("changed: {count} {}\n{}", if count == 1 { "file" } else { "files" }, self.news(taken))
    }

    /// The reason in one line; the tab shows the same, but with `--lan`.
    fn failed(&self, failure: &Failure) -> String {
        format!("not shown, the last good version stays: {}\n", failure.message.split_whitespace().collect::<Vec<&str>>().join(" "))
    }

    /// What this version has that the ones before did not have.
    fn news(&mut self, taken: &Taken) -> String {
        let mut text = String::new();
        for note in &taken.notes {
            if !self.said.contains(note) {
                text.push_str(&format!("{note}\n"));
                self.said.push(note.clone());
            }
        }
        let left_out = taken.site.meta.as_deref().map(Cannot::all_of).unwrap_or_default();
        if left_out != self.left_out && !left_out.is_empty() {
            text.push_str(&format!("not run in a preview: {}\n", left_out.iter().map(Cannot::words).collect::<Vec<String>>().join(", ")));
        }
        self.left_out = left_out;
        if let Some(idle) = taken.site.meta.as_deref().and_then(|meta| crate::commands::idle_words(meta.web.idle_controls)) {
            if !self.said.contains(&idle) {
                text.push_str(&format!("{idle}\n"));
                self.said.push(idle);
            }
        }
        text
    }
}

#[cfg(test)]
#[path = "command_test.rs"]
mod tests;
