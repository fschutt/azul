//! `azworkspace-vmorders`: gives the orders of the app to the program `azlin-root` on a real computer you own, one step at a time.
//!
//! ```text
//! azworkspace-vmorders USER@HOST --port 22 --key FILE --work DIR --program FILE STEP
//!
//! take               brings the program there and makes this work folder its owner
//! look               prints how the server stands
//! lock-down [PORT..] locks it down with these ports open beside SSH, signs in anew and says yes
//! no-yes [PORT..]    locks it down and never says yes: after five minutes the old settings have to be back
//! standing           prints whether a change waits, holds or went back
//! updates            switches the security updates on
//! open PORT          lets one more port in
//! stranger           tries everything with another key, which has to be refused
//! ```
//!
//! It uses the code of the app from the connection to the last answer. The computer is changed for real: use one that is meant for it. The work folder
//! holds the signing key of the test, what the app remembers of the server, and the pinned host key, so the steps can be days and restarts apart.

use std::{
    collections::BTreeSet,
    fs,
    io::Write as _,
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

use azlin_orders::{
    frame,
    send::{Known, Login, Processor, Sender, Sent},
    Ended, OsRng, Refusal, Rng,
};
use azlin_root::{Order, Port, Protocol};
use azul_crypto::{
    registry::SUITE_STRONG_1024,
    sig::{sig_keygen, SigningKeys},
};
use azworkspace_core::{
    orders::ToServer,
    server_orders::{OwnedServer, Taken},
    ssh::{check_host_key, pin, HostTrust, OpenSsh, Target},
    words::{Outcome, Words},
};

const HELP: &str = "azworkspace-vmorders USER@HOST --port N --key FILE --work DIR --program FILE take|look|lock-down|no-yes|standing|updates|open|stranger [PORT..]";
/// How long one order may take. The first lock down can install a package.
const LIMIT: Duration = Duration::from_secs(600);

struct Trial {
    target: Target,
    work: PathBuf,
    program: PathBuf,
    ssh: OpenSsh,
}

fn new_keys(rng: &mut dyn Rng) -> Result<SigningKeys, String> {
    sig_keygen(SUITE_STRONG_1024, rng).map(|(_, keys)| keys).map_err(|error| format!("no key: {error:?}"))
}

/// The owner of this work folder. The first step makes the key.
fn owner(work: &Path) -> Result<SigningKeys, String> {
    let path = work.join("owner.key");
    match fs::read(&path) {
        Ok(bytes) => SigningKeys::from_bytes(SUITE_STRONG_1024, &bytes).map_err(|error| format!("{}: {error:?}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let keys = new_keys(&mut OsRng)?;
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let mut file = options.open(&path).map_err(|error| format!("{}: {error}", path.display()))?;
            file.write_all(&keys.to_bytes()).map_err(|error| format!("{}: {error}", path.display()))?;
            Ok(keys)
        }
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

impl Trial {
    fn known_path(&self) -> PathBuf {
        self.work.join("known.json")
    }

    /// What the app remembers of the server. `None` before the first step.
    fn known(&self) -> Result<Option<Known>, String> {
        match fs::read(self.known_path()) {
            Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|error| format!("known.json: {error}")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("known.json: {error}")),
        }
    }

    fn keep(&self, known: Known) -> Result<(), String> {
        serde_json::to_vec(&known).map_err(|error| error.to_string()).and_then(|bytes| fs::write(self.known_path(), bytes).map_err(|error| error.to_string()))
    }

    /// The program from the file. The file is for one processor, and a server with another one gets a refusal here.
    fn fetch(&self, processor: Processor) -> Outcome<Vec<u8>> {
        println!("the server has the processor {processor:?}");
        fs::read(&self.program).map_err(|error| Words::new("azworkspace-orders-refused").arg("host", self.target.host.as_str()).arg("reason", error.to_string()))
    }

    fn pin_host(&self) -> Result<(), String> {
        let known_hosts = &self.target.known_hosts;
        match check_host_key(&self.ssh, known_hosts, &self.target.host, self.target.port).map_err(|words| format!("host key: {words}"))? {
            HostTrust::Pinned { .. } => Ok(()),
            HostTrust::New(key) => {
                println!("the host shows the key {} and is pinned now", key.fingerprint);
                pin(known_hosts, &key).map_err(|words| format!("pin: {words}"))
            }
            HostTrust::Changed { .. } => Err("the host key is another one than before".to_string()),
        }
    }

    fn step(&self, step: &str, ports: BTreeSet<Port>) -> Result<(), String> {
        let keys = owner(&self.work)?;
        let fetch = |processor| self.fetch(processor);
        let server = OwnedServer { ssh: &self.ssh, target: &self.target, keys: &keys, program: &fetch, limit: LIMIT };
        let words = |words: Words| words.to_string();
        if step == "take" {
            self.pin_host()?;
            let Taken { known, program } = server.take_orders(self.known()?, &mut OsRng).map_err(words)?;
            println!("it takes the orders of this folder: {known:?}, {program:?}");
            return self.keep(known);
        }
        let mut known = self.known()?.ok_or("run `take` first")?;
        let way = ToServer { ssh: &self.ssh, target: &self.target, limit: LIMIT };
        let sender = Sender { way: &way, login: Login::of(&self.target.user), keys: &keys };
        let done = match step {
            "look" => server.look_around(&mut known, &mut OsRng).map(|around| println!("{around:#?}")).map_err(words),
            "lock-down" => server.lock_down(&mut known, ports, &mut OsRng, &mut std::thread::sleep).map(|locked| println!("{locked:#?}")).map_err(words),
            "updates" => server.security_updates(&mut known, &mut OsRng).map(|()| println!("the security updates are on")).map_err(words),
            "no-yes" => {
                println!("{:#?}", sender.own(&mut known, Order::LockDown { open: ports }, &[], &mut OsRng));
                Ok(())
            }
            "standing" => {
                println!("{:#?}", sender.frame::<Order>(&mut known, frame::Order::Look, &[], &mut OsRng));
                Ok(())
            }
            "open" => {
                for port in ports {
                    println!("{:#?}", sender.own(&mut known, Order::OpenPort { port }, &[], &mut OsRng));
                }
                Ok(())
            }
            "stranger" => self.stranger(&way, known),
            _ => Err(HELP.to_string()),
        };
        // the number has risen whatever came of the order
        self.keep(known)?;
        done
    }

    /// Somebody who can sign in over SSH and does not have the key of the workspace.
    fn stranger(&self, way: &ToServer<'_>, known: Known) -> Result<(), String> {
        let keys = new_keys(&mut OsRng)?;
        let mut theirs = known;
        let sender = Sender { way, login: Login::of(&self.target.user), keys: &keys };
        match sender.own(&mut theirs, Order::LookAround, &[], &mut OsRng) {
            Sent::Ended(Ended::Refused(Refusal::NotSigned)) => println!("an order with another key: refused"),
            other => return Err(format!("an order with another key: {other:?}")),
        }
        let fetch = |processor| self.fetch(processor);
        let server = OwnedServer { ssh: &self.ssh, target: &self.target, keys: &keys, program: &fetch, limit: LIMIT };
        match server.take_orders(None, &mut OsRng) {
            Err(words) => println!("another owner: refused, {words}"),
            Ok(_) => return Err("another owner took the server".to_string()),
        }
        Ok(())
    }
}

fn run() -> Result<(), String> {
    let mut words = std::env::args().skip(1);
    let mut next = |what: &str| words.next().ok_or_else(|| format!("{what} is missing\n{HELP}"));
    let place = next("USER@HOST")?;
    let (user, host) = place.split_once('@').ok_or(HELP)?;
    let mut named = |name: &str| -> Result<String, String> {
        let found = next(name)?;
        if found == name { next(name) } else { Err(format!("{name} is expected and not {found}\n{HELP}")) }
    };
    let port = named("--port")?.parse().map_err(|_| "--port needs a number".to_string())?;
    let (key, work, program) = (named("--key")?, PathBuf::from(named("--work")?), PathBuf::from(named("--program")?));
    let step = next("STEP")?;
    let ports = words
        .map(|word| word.parse().map(|number| Port { protocol: Protocol::Tcp, number }).map_err(|_| format!("{word} is no port")))
        .collect::<Result<BTreeSet<Port>, String>>()?;
    fs::create_dir_all(&work).map_err(|error| format!("{}: {error}", work.display()))?;
    let target = Target { host: host.to_string(), port, user: user.to_string(), key_path: PathBuf::from(key), known_hosts: work.join("known_hosts") };
    Trial { target, work, program, ssh: OpenSsh::default() }.step(&step, ports)
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("azworkspace-vmorders: {why}");
            ExitCode::FAILURE
        }
    }
}
