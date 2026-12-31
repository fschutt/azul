//! `azproxy alert`: the watch of a server ([`azlin_watch`]) as azproxy has it. On the server it is a service of its own (`alert-azproxy`), because the service
//! of the proxy sees no other processes, and because it has to go on when the proxy is stopped. What the servers of a network tell each other goes
//! over the links they have ([`crate::peers`]); the owner's computer asks over ssh and signs with the control key.

use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_mesh::Id;
use azlin_watch::{
    command::{Program, Switch},
    desk::Desk,
};
use azul_crypto::sig::SigningKeys;
use serde_json::json;

use crate::{
    args::Parsed,
    cli::{say, Env},
    control,
    serverlist::{self, ServerList},
    store::{rooms, Store},
    unit::Instance,
};

/// The word of the watch itself, of a question from the owner's computer, and of an orderly end.
static SERVE: &str = "serve";
static ASK: &str = "ask";
pub(crate) static STOP: &str = "stop";
/// The word that prints the unit of the watch. An update asks the new program for it, as it asks for the unit of the proxy.
pub(crate) static UNIT: &str = "unit";
/// The flags of `azlin_watch::command` that have a value.
static VALUES: [&str; 4] = ["state", "program", "file", "minutes"];

/// The home folder of the account that runs this.
fn home_folder() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

fn failed(why: String) -> Failure {
    Failure::new(exit::FAILED, "alert", why)
}

/// The words of [`azlin_watch::command::run`], as they were typed.
fn words_of(parsed: &Parsed) -> Vec<String> {
    let mut out = parsed.positionals.clone();
    for name in VALUES {
        if let Some(value) = parsed.value(name) {
            out.extend([format!("--{name}"), value.to_string()]);
        }
    }
    if parsed.has("all") {
        out.push("--all".to_string());
    }
    out
}

/// The desk of the server with this store, for the network of this list. It goes by the id of the network: what the owner approved for a server in a network of the
/// same name from before does not count here, and nobody here hears the alerts of that one. A server in no network has a desk of its own, on which its own watch
/// alone tells.
pub(crate) fn desk_of(store: &Store, network: Option<&ServerList>, own: &Id) -> Result<Desk, String> {
    let owner = control::read_trusted(store).map_err(|failure| failure.message)?.ok_or("this server has no owner yet: azproxy trust")?;
    let (of_list, own_id) = (store.clone(), own.to_string());
    let id = network.map(ServerList::id);
    let mine = network.map(|list| (list.network.clone(), list.origin));
    let members = move || match &mine {
        None => Ok([(own_id.clone(), "this server".to_string())].into()),
        Some((name, origin)) => {
            let gone = || format!("this server is not in this network {name} any more");
            // The folder of a network that the server left still has its last list.
            if !rooms::counts(&of_list).map_err(|failure| failure.message)? {
                return Err(gone());
            }
            let list = serverlist::held(&of_list, name).map_err(|failure| failure.message)?.filter(|list| list.is_of(name, origin)).ok_or_else(gone)?;
            Ok(list.members.into_iter().map(|member| (member.link.to_string(), member.name)).collect())
        }
    };
    let folder = store.room_root().join("watch");
    Ok(Desk::new(&folder, id.as_deref().unwrap_or(""), own, owner, Arc::new(members)))
}

/// The server itself, for a command with `--root`.
struct Here {
    desk: Desk,
}

impl Program for Here {
    fn name(&self) -> &str {
        "azproxy"
    }

    fn desk(&self) -> &Desk {
        &self.desk
    }

    fn owner(&self) -> Result<Arc<SigningKeys>, String> {
        Err("the control key is on the computer of the owner: run it there with --proxy or --network".to_string())
    }

    fn ask(&self, _: &str, _: &[u8]) -> Result<Vec<u8>, String> {
        Err("run it on the computer of the owner, with --proxy or --network".to_string())
    }

    fn switch(&self, _: Switch) -> Result<Vec<String>, String> {
        Err("run it on the computer of the owner, with --proxy or --network: the service is made over ssh".to_string())
    }
}

/// Runs the command.
///
/// # Errors
///
/// A usage failure (64), the failures of the disk and of the connection, and what the watch says.
pub fn run(parsed: &Parsed, env: &Env, out: &mut dyn Write) -> Result<i32, Failure> {
    #[cfg(feature = "install")]
    if let Some(servers) = crate::relay::remote::servers_of(parsed)? {
        return from_afar::run(parsed, env, &servers, out);
    }
    let _ = env;
    if parsed.positionals.first().is_some_and(|word| word == UNIT) {
        return print_unit(parsed, home_folder().as_deref(), out).map(|()| exit::OK);
    }
    // The watch runs for months, so it does not keep the owner from moving the server.
    let store = rooms::open(&crate::relay::command::root_of(parsed, "alert")?)?;
    let network = serverlist::mine(&store)?;
    let own = Id::of(&store.link_key()?.verify_keys());
    let desk = desk_of(&store, network.as_ref(), &own).map_err(failed)?;
    match parsed.positionals.first().map(String::as_str) {
        Some(word) if word == SERVE => return serve(&store, network.as_ref(), desk).map(|()| exit::OK),
        Some(word) if word == STOP => {
            azlin_watch::watch::goodbye(&desk).map_err(|error| Failure::io("the folder of the watch", &error))?;
            say(out, "{\"ok\":true}\n")?;
            return Ok(exit::OK);
        }
        Some(word) if word == ASK => {
            let mut question = Vec::new();
            std::io::Read::read_to_end(&mut std::io::Read::take(std::io::stdin().lock(), azlin_watch::desk::MOST_WORDS as u64), &mut question).map_err(|error| Failure::io("the question", &error))?;
            let reply = desk.answer_here(&question, azlin_watch::now_ms());
            say(out, &format!("{}\n", String::from_utf8_lossy(&reply)))?;
            return Ok(exit::OK);
        }
        Some(_) | None => {}
    }
    let mut words = words_of(parsed);
    // the list and the state have a JSON of their own; the lines of the other words are put into one
    let has_own = matches!(words.first().map(String::as_str), None | Some("list" | "state"));
    if parsed.has("json") && has_own {
        words.push("--json".to_string());
    }
    let answer = azlin_watch::command::run(&Here { desk }, &words);
    if parsed.has("json") && !has_own {
        let value = answer.map_or_else(|why| json!({"ok": false, "message": why}), |lines| json!({"ok": true, "lines": lines}));
        say(out, &format!("{value}\n"))?;
        return Ok(if value["ok"] == true { exit::OK } else { exit::REFUSED });
    }
    say(out, &format!("{}\n", answer.map_err(failed)?.join("\n")))?;
    Ok(exit::OK)
}

/// Prints the unit of the watch of the proxy with the state folder `--root`. It reads no file of the proxy, so an update may ask as root.
fn print_unit(parsed: &Parsed, home: Option<&Path>, out: &mut dyn Write) -> Result<(), Failure> {
    let root = parsed.value("root").ok_or_else(|| Failure::usage("alert unit: say which proxy: --root DIR".to_string()))?;
    let instance = Instance::of_root(Path::new(root), home).ok_or_else(|| Failure::usage(format!("{root:?} is not the state folder of an installed proxy")))?;
    say(out, &unit_of(&instance))
}

#[cfg(not(all(feature = "server", target_os = "linux")))]
fn serve(_: &Store, _: Option<&ServerList>, _: Desk) -> Result<(), Failure> {
    Err(failed("the watch runs on Linux servers only".to_string()))
}

#[cfg(all(feature = "server", target_os = "linux"))]
use here::serve;

#[cfg(all(feature = "server", target_os = "linux"))]
mod here {
    use std::{
        collections::BTreeMap,
        path::{Path, PathBuf},
        sync::{Mutex, PoisonError},
        thread,
        time::Duration,
    };

    use azlin_mesh::{files::May, net::Net, peer::Question, Id};
    use azlin_run_program::{Env, Program, Run, Time, SYSTEM};
    use azlin_watch::{
        alert::Wall,
        desk::MOST_WORDS,
        lookout::{Fetch, Own, Page},
        packages,
        tell::Line,
        watch::{self, Depth, Host, Runs, Service, Setup},
    };

    use super::{exit, failed, json, serverlist, Arc, Desk, Failure, Store, UNIT};
    use crate::{
        acme,
        acme_dns::{Config, Provider},
        server_program::{self, ServerSource},
        serverlist::ServerList,
        unit::{in_home, Instance},
    };

    /// How long a program may take to print its unit.
    const PRINT: Duration = Duration::from_secs(10);
    /// How often the watch looks in which network the server is.
    const LOOK_NETWORK: Duration = Duration::from_secs(5);
    /// How often the runner of the apps is asked what its walls refused.
    const ASK_RUNNER: Duration = Duration::from_secs(5);

    /// The services of a server with azproxy, and the programs that they start. The watch comes first, because its words hold the one of the proxy too.
    pub(super) static SERVICES: [Service; 3] = [
        // it asks the package manager about a file and about updates, and azrun for its unit
        Service { program: "azproxy", word: "alert serve", starts: &["dpkg", "dpkg-query", "apt-get", "azrun"], depth: Depth::Children },
        Service { program: "azproxy", word: "serve", starts: &["ps"], depth: Depth::All },
        // azrun starts one `wasmer` process for each app
        Service { program: "azrun", word: "serve", starts: &["wasmer"], depth: Depth::All },
    ];

    /// What azproxy knows of its own programs.
    pub(super) struct Azproxy {
        pub(super) store: Store,
        pub(super) units: Vec<Unit>,
        pub(super) refused: Arc<Mutex<Refused>>,
    }

    /// What the walls around the apps refused, out of the counts that the runner keeps for each site since its own start.
    #[derive(Debug, Default)]
    pub(super) struct Refused {
        /// When the watch began, in milliseconds since 1970.
        since_ms: u64,
        /// The refusals since the watch began. `None` until a runner that counts has answered.
        all: Option<u64>,
        /// The last count of each site, and of the server functions under the empty name.
        last: BTreeMap<String, u64>,
        /// When the runner began that gave the last counts.
        runner_ms: Option<u64>,
    }

    impl Refused {
        pub(super) fn since(since_ms: u64) -> Refused {
            Refused { since_ms, ..Refused::default() }
        }

        /// Takes the state of the runner, or `None` when it did not answer.
        ///
        /// Example: the site `shop` had 2 refusals and has 5 now, so 3 are added. A runner that began anew says so ("began_ms"): when it has 5 too, all 5
        /// are added. A site that was taken off the server leaves the sum as it is.
        pub(super) fn hear(&mut self, state: Option<&serde_json::Value>) {
            let Some(state) = state else { return };
            let count = |of: &serde_json::Value| of["all"].as_u64();
            let sites = state["sites"].as_object().into_iter().flatten().filter_map(|(name, site)| Some((name.clone(), count(&site["refused"])?)));
            let now: BTreeMap<String, u64> = count(&state["functions_refused"]).map(|functions| (String::new(), functions)).into_iter().chain(sites).collect();
            if now.is_empty() {
                // an older runner does not count
                return;
            }
            // one that does not say when it began counts as one that was always there
            let runner_ms = state["began_ms"].as_u64().unwrap_or(0);
            let new = match self.runner_ms {
                Some(known) if known == runner_ms => {
                    let more = |(name, now): (&String, &u64)| now.checked_sub(self.last.get(name).copied().unwrap_or(0)).unwrap_or(*now);
                    now.iter().map(more).fold(0, u64::saturating_add)
                }
                // what a runner had counted before the watch began is where the watch begins to count, however late its first answer comes
                None if runner_ms < self.since_ms => 0,
                None | Some(_) => now.values().copied().fold(0, u64::saturating_add),
            };
            self.all = Some(self.all.unwrap_or(0).saturating_add(new));
            (self.last, self.runner_ms) = (now, Some(runner_ms));
        }

        pub(super) fn all(&self) -> Option<u64> {
            self.all
        }
    }

    /// Asks the runner of the apps again and again, beside the looks of the watch: a runner that is held up does not hold up the watch.
    fn ask_runner(store: Store) -> std::io::Result<Arc<Mutex<Refused>>> {
        let refused = Arc::new(Mutex::new(Refused::since(azlin_watch::now_ms())));
        let kept = Arc::clone(&refused);
        // the thread ends with the program
        thread::Builder::new().name("azproxy-refusals".to_string()).spawn(move || {
            crate::fault::again("the count of what the apps were refused", &|| false, &mut || loop {
                let state = crate::runner_says::state_of_runner(&store);
                kept.lock().unwrap_or_else(PoisonError::into_inner).hear(state.as_ref());
                thread::sleep(ASK_RUNNER);
            });
        })?;
        Ok(refused)
    }

    /// The unit file of a service of ours, and the command that prints it.
    pub(super) struct Unit {
        file: PathBuf,
        program: PathBuf,
        words: Vec<String>,
    }

    /// The units that an update puts in place (upgrade.rs, which starts the programs with the same words): the one of the proxy with the state folder
    /// `root`, the one of this watch, and the one of the runner of its apps. A service of the user has no runner.
    pub(super) fn units_of(root: &Path, home: Option<&Path>, program: &Path, runner: &Path) -> Vec<Unit> {
        let Some(instance) = Instance::of_root(root, home) else { return Vec::new() };
        let flags = instance.instance_flag();
        let words = |words: &[&str]| words.iter().copied().chain(flags.split_whitespace()).map(str::to_string).collect::<Vec<_>>();
        let of_proxy = in_home(&instance.unit_path(), home).map(|file| Unit { file, program: program.to_path_buf(), words: words(&["print-unit", "--root", &root.display().to_string()]) });
        let of_watch = in_home(&instance.watch_unit_path(), home).map(|file| Unit { file, program: program.to_path_buf(), words: ["alert", UNIT, "--root", &root.display().to_string()].map(str::to_string).to_vec() });
        let of_runner = crate::runner_says::names_of(root).map(|names| {
            let engine = ["--engine", azrun::unit::ENGINE_PATH].map(str::to_string);
            Unit { file: Path::new("/etc/systemd/system").join(names.service()), program: runner.to_path_buf(), words: words(&["print-unit"]).into_iter().chain(engine).collect() }
        });
        of_proxy.into_iter().chain(of_watch).chain(of_runner).collect()
    }

    impl Azproxy {
        /// The commands that renew the certificates of the websites (`azproxy cert HOST --acme --dns-hook COMMAND`), as the settings are now.
        fn hooks(&self) -> Vec<PathBuf> {
            let of_site = |host: String| match Config::load(&self.store.site(&host).ok()?).ok()?.provider {
                Provider::Hook { program, .. } => Some(program),
                Provider::Cloudflare { .. } => None,
            };
            self.store.site_names().into_iter().filter_map(of_site).collect()
        }
    }

    impl Host for Azproxy {
        fn vouches(&self, _: &Path, _: &str) -> Option<String> {
            // a program comes over ssh from the owner's computer, which announces it (`azproxy alert expect`)
            None
        }

        fn refusals(&self) -> Vec<(Wall, u64)> {
            let all = self.refused.lock().unwrap_or_else(PoisonError::into_inner).all();
            all.map(|count| (Wall::Runner, count)).into_iter().collect()
        }

        fn runs(&self, _: &str) -> Runs {
            Runs::Other
        }

        fn is_named(&self, service: &Service, words: &str) -> bool {
            if service.program != "azproxy" {
                return false;
            }
            self.hooks().iter().any(|program| acme::runs_hook(words, program))
        }

        fn printer(&self, unit: &Path) -> Option<PathBuf> {
            self.units.iter().find(|one| one.file == unit).map(|one| one.program.clone())
        }

        fn printed(&self, unit: &Path) -> Option<String> {
            let one = self.units.iter().find(|one| one.file == unit)?;
            let ran = Run::new(Program::file(&one.program), &one.words, Env::ours(&[SYSTEM]), Time::AtMost(PRINT)).run().ok()?;
            ran.went_well().then(|| String::from_utf8(ran.out.whole().ok()?.to_vec()).ok()).flatten()
        }
    }

    /// The links to the other servers of the network. The watch is a program of its own, so it has links of its own. It answers nobody: that does the proxy.
    struct Links(Net);

    impl Line for Links {
        fn ask(&self, server: &str, question: &[u8], wait: Duration) -> Result<Vec<u8>, String> {
            let words = [b"alert\n".as_slice(), question].concat();
            let peer = Id::parse(server).and_then(|id| self.0.peer(&id)).ok_or("the server is not in the list of the network")?;
            let reply = peer.ask(self.0.me(), &Question { words: &words, most: MOST_WORDS, wait, may_repeat: true }).map_err(|why| why.to_string())?;
            match reply.first.as_slice() {
                b"ok" => Ok(reply.body),
                // an older azproxy refuses the question
                other => Err(format!("its azproxy does not know the watch: {}", azlin_watch::prompt::plain(&String::from_utf8_lossy(other), 80))),
            }
        }
    }

    /// Ends the watch when the server gets into another network, or out of its own: the folder and the links of a watch are the ones of one network. systemd
    /// starts it again a second later, as after an update.
    fn end_with_network(store: Store) -> std::io::Result<()> {
        let looks = move || {
            crate::fault::again("the look at the network of the watch", &|| false, &mut || loop {
                thread::sleep(LOOK_NETWORK);
                // One that cannot be read says nothing about where the server is.
                match crate::store::rooms::counts(&store) {
                    Ok(false) => {
                        println!("this server was moved into another network or out of its own, so the watch ends, and what started it starts it again. If nothing does: azproxy alert serve --root {}", store.base_root().display());
                        std::process::exit(exit::OK);
                    }
                    Ok(true) | Err(_) => {}
                }
            });
        };
        // drop: it ends with the program
        thread::Builder::new().name("azproxy-watch-net".to_string()).spawn(looks).map(drop)
    }

    /// For a proxy without a network: there are no other servers to tell.
    struct Alone;

    impl Line for Alone {
        fn ask(&self, _: &str, _: &[u8], _: Duration) -> Result<Vec<u8>, String> {
            Err("this server is in no network".to_string())
        }
    }

    /// The releases of azproxy. The lists of advisories about programs of others are asked by azci, on one server of a network.
    struct Releases {
        cache: PathBuf,
    }

    impl Fetch for Releases {
        fn get(&self, _: &str, _: Option<&str>) -> Result<Page, String> {
            Err("azci asks the lists of advisories: azci alert programs".to_string())
        }

        fn post(&self, _: &str, _: &str) -> Result<String, String> {
            Err("azci asks the lists of advisories: azci alert programs".to_string())
        }

        fn own(&self) -> Result<Vec<Own>, String> {
            let source = ServerSource {
                base: std::env::var(server_program::SOURCE_VARIABLE).ok().filter(|base| !base.is_empty()).unwrap_or_else(|| server_program::DEFAULT_SOURCE.to_string()),
                cache: self.cache.clone(),
                release: server_program::RELEASE_KEY.map(str::to_string),
                now: azlin_watch::now_ms() / 1_000,
            };
            let (_, manifest) = server_program::newest_text(&source).map_err(|failure| failure.message)?;
            Ok(vec![Own { program: "azproxy".to_string(), version: env!("CARGO_PKG_VERSION").to_string(), manifest }])
        }
    }

    /// The watch, until it is asked to end.
    pub(super) fn serve(store: &Store, network: Option<&ServerList>, desk: Desk) -> Result<(), Failure> {
        let own_error = |error: std::io::Error| failed(error.to_string());
        let program = std::env::current_exe().map_err(own_error)?;
        let runner = program.with_file_name("azrun");
        let account = crate::relay::command::own_user().ok_or_else(|| failed("/proc cannot be read".to_string()))?;
        end_with_network(store.clone()).map_err(own_error)?;
        let line: Arc<dyn Line> = match network {
            None => Arc::new(Alone),
            Some(network) => {
                let kept = Arc::new(serverlist::kept(store, &network.network)?);
                // It gives no files.
                Arc::new(Links(crate::peers::net_of(store, kept, Box::new(|_, _, _| May::Not))?))
            }
        };
        let home = super::home_folder().filter(|home| home.is_absolute());
        // The runner may come later: its install brings the program first and then the unit, and this watch still runs then.
        let units = units_of(store.base_root(), home.as_deref(), &program, &runner);
        let setup = Setup {
            left: azlin_watch::left::places(home.as_deref(), account),
            root: PathBuf::from("/"),
            proc: PathBuf::from("/proc"),
            programs: std::iter::once(program).chain(runner.is_file().then_some(runner)).collect(),
            key_files: Vec::new(),
            key_folders: [Some(store.acme_dir()), store.link_key_file().parent().map(PathBuf::from), home.as_ref().map(|home| home.join(".ssh"))].into_iter().flatten().collect(),
            home,
            services: SERVICES.to_vec(),
            version: concat!(env!("CARGO_PKG_VERSION")).to_string(),
            account,
            desk,
            keys: Arc::new(store.link_key()?),
            host: Box::new(Azproxy { store: store.clone(), units, refused: ask_runner(store.clone()).map_err(own_error)? }),
            packages: packages::here(),
            fetch: Some(Box::new(Releases { cache: store.base_root().join("programs") })),
        };
        watch::run(setup, line, Arc::new(|text: &str| println!("{text}"))).map_err(failed)
    }

    /// The first word and the body of the answer to another server of the network.
    pub(crate) fn answer(store: &Store, network: &ServerList, own: &Id, from: &Id, question: &str) -> (&'static str, Vec<u8>) {
        match super::desk_of(store, Some(network), own) {
            Ok(desk) => ("ok", desk.answer(from, question.as_bytes(), azlin_watch::now_ms())),
            Err(why) => ("no", json!({ "message": why }).to_string().into_bytes()),
        }
    }
}

#[cfg(all(feature = "server", target_os = "linux"))]
pub(crate) use here::answer;

/// The unit of the watch of this proxy, as `alert on` writes it and as an update puts it in place.
fn unit_of(instance: &Instance) -> String {
    // a unit of the user names the home itself
    unit_text(&instance.root().replace("$HOME", "%h"), instance)
}

/// The unit of the watch. It sees what an ordinary user sees, writes its own folder only, and gets no new privileges.
#[must_use]
pub fn unit_text(root: &str, instance: &crate::unit::Instance) -> String {
    let (user, writes) = match instance.mode() {
        crate::unit::Mode::System => (format!("User={0}\nGroup={0}\nProtectSystem=strict\nReadWritePaths={root}\nCapabilityBoundingSet=\nPrivateDevices=true\nProtectKernelModules=true\nRestrictNamespaces=true\n", instance.user()), "multi-user.target"),
        crate::unit::Mode::User => (String::new(), "default.target"),
    };
    format!(
        "[Unit]
Description=azproxy alert: says at once what changes on this server
StartLimitIntervalSec=0

[Service]
Type=simple
ExecStart={program} alert {SERVE} --root {root}
Restart=always
RestartSec=1
UMask=0077
LimitCORE=0
NoNewPrivileges=true
{user}RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX
LockPersonality=true
MemoryDenyWriteExecute=true
SystemCallFilter=@system-service
RestrictSUIDSGID=true
Nice=5
MemoryMax=256M

[Install]
WantedBy={writes}
",
        program = instance.binary().replace("$HOME", "%h"),
    )
}

#[cfg(feature = "install")]
pub(crate) use from_afar::{before_runner, before_update, before_way_back, change_is_over, restart_words, Announced};

#[cfg(feature = "install")]
mod from_afar {
    use azlin_watch::{
        board::{Board, Life},
        command::{End, Told},
        item::Item,
        signed::Comes,
    };
    use azworkspace_core::ssh::{HostKey, SshTransport, Target};

    use super::{failed, json, say, unit_of, Arc, Desk, Env, Failure, Id, Parsed, Program, SigningKeys, Switch, Write, ASK, STOP};
    use crate::{
        cli::{home_of, CliSsh},
        home::{split_login, Home},
        relay::remote::{self, Servers},
        remote::{trust_host, Remote, SCRIPT_SECONDS},
        server_program::Part,
    };

    /// The owner's computer.
    struct Owner<'a> {
        desk: Desk,
        home: &'a Home,
        ssh: &'a dyn SshTransport,
        keys: Arc<SigningKeys>,
        names: Vec<String>,
    }

    impl Owner<'_> {
        fn remote(&self, name: &str) -> Result<Remote<'_>, Failure> {
            let record = self.home.record(name)?;
            let (user, host) = split_login(&record.login)?;
            let target = Target { host: host.to_string(), port: record.ssh_port, user: user.to_string(), key_path: record.key.clone(), known_hosts: self.home.known_hosts() };
            let remote = Remote::new(self.ssh, target);
            remote.validate()?;
            let mut never = |_: &HostKey| false;
            trust_host(self.ssh, self.home, host, record.ssh_port, None, &mut never)?;
            Ok(remote)
        }
    }

    /// The script that makes the service of the watch on a server, or takes it away. systemd starts a watch again a second after it ended by itself. So
    /// `off` disables the service first, which may take that long, and stops it right behind the goodbye of the watch: that one takes away the decoy
    /// files in the folders of keys, and a watch that began again would put them back. The unit that an update kept goes with it: it belongs to a watch
    /// that is off.
    pub(super) fn script_of(instance: &crate::unit::Instance, to: Switch) -> String {
        let service = instance.watch_service();
        let (unit, systemctl) = (instance.watch_unit_path(), instance.systemctl());
        let begin = format!("set -eu\n{}", instance.privilege());
        match to {
            Switch::On => format!("{begin}$SUDO mkdir -p \"$(dirname \"{unit}\")\"\n$SUDO tee \"{unit}\" >/dev/null <<'AZ_UNIT'\n{}AZ_UNIT\n{systemctl} daemon-reload\n{systemctl} enable {service}\n{systemctl} restart {service}\n", unit_of(instance)),
            Switch::Off => format!("{begin}if [ -f \"{unit}\" ]; then\n{systemctl} disable {service}\n$AS \"{}\" alert {STOP} --root {} || true # drop: a watch that does not run says no goodbye\n{systemctl} stop {service}\n$SUDO rm -f -- \"{unit}\" \"{unit}.prev\"\n{systemctl} daemon-reload\nfi\n", instance.binary(), instance.root_word()),
        }
    }

    impl Program for Owner<'_> {
        fn name(&self) -> &str {
            "azproxy"
        }

        fn desk(&self) -> &Desk {
            &self.desk
        }

        fn owner(&self) -> Result<Arc<SigningKeys>, String> {
            Ok(Arc::clone(&self.keys))
        }

        fn ask(&self, server: &str, question: &[u8]) -> Result<Vec<u8>, String> {
            let name = self.desk.members()?.remove(server).ok_or("this computer has no login for it")?;
            let value = remote::ask(self.ssh, self.home, &name, &["alert", ASK], Some(question)).map_err(|failure| failure.message)?;
            serde_json::to_vec(&value).map_err(|error| error.to_string())
        }

        fn switch(&self, to: Switch) -> Result<Vec<String>, String> {
            self.names
                .iter()
                .map(|name| {
                    let step = self.home.record(name).and_then(|record| self.remote(name)?.run_ok(&script_of(&record.server()?, to), SCRIPT_SECONDS, "the service of the watch"));
                    let word = match to {
                        Switch::On => "the watch runs",
                        Switch::Off => "the watch is off",
                    };
                    step.map(|_| format!("{name}: {word}")).map_err(|failure| format!("{name}: {}", failure.message))
                })
                .collect()
        }
    }

    /// What the watch of a server knows of an update that comes.
    #[must_use]
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) enum Announced {
        /// None runs there.
        NoWatch,
        /// It runs, and looks at none of the programs that change.
        NotNeeded,
        /// It knows what comes. [`change_is_over`] ends the announcement.
        Told(End),
        /// It did not take the word, or the key of the owner is not here: the watch will report the update as an unexplained change.
        NotTold,
    }

    /// Before an update changes the programs of the server `name`: its watch, when one runs, is told which ones come.
    pub(crate) fn before_update(ssh: &dyn SshTransport, home: &Home, name: &str, files: &[(&str, &std::path::Path)]) -> Announced {
        announce(ssh, home, name, &|owner| azlin_watch::command::expect_programs(owner, name, files))
    }

    /// Before an update of the server `name` is taken back: its watch, when one runs, is told that the programs of before come again.
    pub(crate) fn before_way_back(ssh: &dyn SshTransport, home: &Home, name: &str) -> Announced {
        let bins = [Part::Proxy, Part::Runner, Part::Engine, Part::Php].map(Part::bin);
        announce(ssh, home, name, &|owner| azlin_watch::command::expect_way_back(owner, name, &bins))
    }

    /// Before the app runner is installed on the server `name`: its watch, when one runs, is told what the install makes there.
    pub(crate) fn before_runner(ssh: &dyn SshTransport, home: &Home, name: &str, comes: &[(Item, Comes)]) -> Announced {
        announce(ssh, home, name, &|owner| azlin_watch::command::expect_new(owner, name, comes.to_vec()))
    }

    /// Asks the server for its watch, and gives it the words when it has one. The key of the owner is opened only then.
    fn announce(ssh: &dyn SshTransport, home: &Home, name: &str, words: &dyn Fn(&Owner<'_>) -> Result<Told, String>) -> Announced {
        let Ok(record) = home.record(name) else { return Announced::NoWatch };
        let own = record.link.to_string();
        // a server without the word `alert` has no watch
        let Ok(value) = remote::ask(ssh, home, name, &["alert", "--json"], None) else { return Announced::NoWatch };
        let Ok(board) = Board::parse(&value.to_string()) else { return Announced::NoWatch };
        if !board.servers.iter().any(|row| row.id == own && row.life == Life::ThisServer) {
            return Announced::NoWatch;
        }
        let network = network_of(home, &Servers::Proxy(name.to_string()));
        let told = owner_of(home, ssh, network.as_deref(), vec![name.to_string()]).map_err(|failure| failure.message).and_then(|owner| words(&owner));
        match told {
            Ok(Told::Announced(end)) => Announced::Told(end),
            Ok(Told::Nothing) => Announced::NotNeeded,
            Err(_) => Announced::NotTold,
        }
    }

    /// The change is done, or it does not come: what happens on the server `name` from now on is no part of it. Not for a script whose connection was lost:
    /// it may be at work still.
    pub(crate) fn change_is_over(ssh: &dyn SshTransport, home: &Home, name: &str, announced: &Announced) {
        match announced {
            Announced::Told(end) => {
                // drop: a server that does not take this word ends the announcement when its time is over
                let _ = remote::ask(ssh, home, name, &["alert", ASK], Some(end.words()));
            }
            Announced::NoWatch | Announced::NotNeeded | Announced::NotTold => {}
        }
    }

    /// The words that start the watch of a server again with the new program, when it has one.
    pub(crate) fn restart_words(instance: &crate::unit::Instance) -> String {
        format!("{}{} try-restart {}\n", instance.privilege(), instance.systemctl(), instance.watch_service())
    }

    /// The network of the servers that are named; `None` for a server without a network.
    fn network_of(home: &Home, servers: &Servers) -> Option<String> {
        match servers {
            Servers::Network(name) => Some(name.clone()),
            Servers::Proxy(proxy) => home.network_names().into_iter().find(|name| home.network(name).is_ok_and(|network| network.members.contains(proxy))),
        }
    }

    pub(super) fn run(parsed: &Parsed, env: &Env, servers: &Servers, out: &mut dyn Write) -> Result<i32, Failure> {
        let (home, ssh) = (home_of(env)?, CliSsh::of(env));
        run_over(parsed, &home, &ssh, servers, out)
    }

    pub(super) fn run_over(parsed: &Parsed, home: &Home, ssh: &dyn SshTransport, servers: &Servers, out: &mut dyn Write) -> Result<i32, Failure> {
        let names = remote::names_of(home, servers)?;
        let words = super::words_of(parsed);
        match words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            [] | ["list"] => list(parsed, home, ssh, &names, out),
            // the servers have the alerts: the first one that has this one shows it
            ["show" | "prompt", _] => {
                let mut why = String::new();
                for name in &names {
                    let mut asked: Vec<&str> = std::iter::once("alert").chain(words.iter().map(String::as_str)).collect();
                    asked.push("--json");
                    match remote::ask(ssh, home, name, &asked, None) {
                        Ok(value) if value["ok"] == true => {
                            for line in value["lines"].as_array().into_iter().flatten().filter_map(serde_json::Value::as_str) {
                                say(out, &format!("{line}\n"))?;
                            }
                            return Ok(super::exit::OK);
                        }
                        Ok(value) => why = format!("{name}: {}", value["message"].as_str().unwrap_or("no answer")),
                        Err(failure) => why = format!("{name}: {}", failure.message),
                    }
                }
                Err(failed(why))
            }
            ["seen", ..] | ["state"] => {
                let mut asked: Vec<&str> = std::iter::once("alert").chain(words.iter().map(String::as_str)).collect();
                asked.push("--json");
                let answers: Vec<(String, Result<serde_json::Value, Failure>)> = names.iter().map(|name| (name.clone(), remote::ask(ssh, home, name, &asked, None))).collect();
                let mut code = super::exit::OK;
                for (name, answer) in answers {
                    match answer {
                        Ok(value) if value["ok"] == false => {
                            code = super::exit::REFUSED;
                            say(out, &format!("{name}: {}\n", value["message"].as_str().unwrap_or("refused")))?;
                        }
                        Ok(value) => say(out, &format!("{name}: {}\n", value["lines"][0].as_str().map_or_else(|| value.to_string(), str::to_string)))?,
                        Err(failure) => {
                            code = super::exit::FAILED;
                            say(out, &format!("{name}: {}\n", failure.message))?;
                        }
                    }
                }
                Ok(code)
            }
            _ => {
                let owner = owner_of(home, ssh, network_of(home, servers).as_deref(), names)?;
                let lines = azlin_watch::command::run(&owner, &words).map_err(failed)?;
                if parsed.has("json") {
                    say(out, &format!("{}\n", json!({ "ok": true, "lines": lines })))?;
                } else {
                    say(out, &format!("{}\n", lines.join("\n")))?;
                }
                Ok(super::exit::OK)
            }
        }
    }

    /// The owner's computer, for the servers `names` of this network.
    fn owner_of<'a>(home: &'a Home, ssh: &'a dyn SshTransport, network: Option<&str>, names: Vec<String>) -> Result<Owner<'a>, Failure> {
        let all = network.map_or_else(|| Ok(names.clone()), |network| remote::names_of(home, &Servers::Network(network.to_string())))?;
        let members = all.iter().map(|name| Ok((home.record(name)?.link.to_string(), name.clone()))).collect::<Result<std::collections::BTreeMap<_, _>, Failure>>()?;
        let keys = Arc::new(home.control_keys(false)?.keys);
        let origin = network.map(|network| crate::serverlist::origin_of(home, network)).transpose()?;
        let id = origin.map(|origin| azlin_sdt::text::hex(&origin));
        let folder = origin.map_or_else(|| home.dir().join("watch-alone"), |origin| home.notes_of(&origin).watch_dir());
        let desk = Desk::new(&folder, id.as_deref().unwrap_or(""), &Id::of(&keys.verify_keys()), keys.verify_keys().clone(), Arc::new(move || Ok(members.clone())));
        Ok(Owner { desk, home, ssh, keys, names })
    }

    /// The board of all servers together: each has the alerts of all, unless one of them did not hear.
    fn list(parsed: &Parsed, home: &Home, ssh: &dyn SshTransport, names: &[String], out: &mut dyn Write) -> Result<i32, Failure> {
        let (mut boards, mut silent) = (Vec::new(), Vec::new());
        for name in names {
            let board = remote::ask(ssh, home, name, &["alert", "--json"], None).map_err(|failure| failure.message).and_then(|value| Board::parse(&value.to_string()));
            match board {
                Ok(board) => boards.push(board),
                Err(why) => silent.push(format!("{name}: {why}")),
            }
        }
        if boards.is_empty() {
            return Err(failed(silent.join("; ")));
        }
        let board = Board::merged(boards);
        let text = if parsed.has("json") { board.to_json() } else { board.lines(azlin_watch::now_ms()).join("\n") };
        say(out, &format!("{text}\n"))?;
        if silent.is_empty() {
            return Ok(super::exit::OK);
        }
        if !parsed.has("json") {
            say(out, &format!("{}\n", silent.join("\n")))?;
        }
        Ok(super::exit::TRY_LATER)
    }
}

#[cfg(test)]
#[path = "alert_test.rs"]
mod tests;
