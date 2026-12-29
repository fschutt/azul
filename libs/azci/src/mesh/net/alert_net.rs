//! The watch of this machine ([`azlin_watch`]) as azci has it: which programs and services are its own, which releases the owner signed, how the
//! other machines of the network are asked ([`Ask::Alert`]), and the words `azci alert`.
//!
//! The watch is a service of its own beside the listener (`azci-alert`): it goes on when the listener is stopped, and says so. The listener takes what
//! the other machines say and puts it into the same folder.

use std::{
    collections::BTreeMap,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use azlin_mesh::Id;
use azlin_watch::{
    alert::Wall,
    board::Board,
    command::{Program, Switch},
    desk::{rings, Desk, Kept, MOST_WORDS},
    left,
    lookout::{self, Fetch, Own, Page},
    packages,
    prompt::prompt,
    tell::Line,
    watch::{self, Connects, Depth, Host, Rings, Runs, Service, Setup},
};
use azul_crypto::{
    hash::{HashAlg, Hasher},
    sig::SigningKeys,
};
use iroh::Endpoint;
use serde_json::json;
use tokio::runtime::Runtime;

use super::{
    cli::runtime,
    client::{self, Caller, Target},
    endpoint::{self, Lan},
    keys,
    link::{Link, Talk},
    members::Network,
    release,
    serve::Server,
    talk::{Ask, Said},
    util::{hex, s, Home},
};
use crate::{
    clock::now_ms,
    hook,
    https::{Call, Client},
    job::Store,
    mesh::{listener, settings},
    program_source,
    service::{self, Manager, Unit},
};

/// The name of the service, and the hidden word that it runs.
pub const UNIT_NAME: &str = "azci-alert";
pub const HIDDEN_WORD: &str = "__alert";
/// How long a person waits for another machine.
const PERSON_WAITS: Duration = Duration::from_secs(20);
/// How often `watch --alerts` looks into the folder.
const LOOK: Duration = Duration::from_millis(500);
const HOOK_TIME: Duration = Duration::from_secs(120);

/// The programs that the listener starts itself. What a job starts is below a process of azci.
// git: a name that the watch compares running processes with
static STARTS: [&str; 7] = ["systemctl", "systemd-run", "loginctl", "nice", "tar", "git", "ps"];
/// The processes of azci below which a job runs: the first word is followed by the code of the job.
static JOB_WORD: &str = "__supervise";
static BOX_WORD: &str = crate::own_jail::WORD;

/// The folder of the watch.
fn desk_of(home: &Home, own: &Id, network: Arc<Network>) -> Result<Desk, String> {
    let view = network.now()?;
    let members = move || Ok(network.now()?.members.iter().map(|member| (member.id_text(), member.name.clone())).collect());
    Ok(Desk::new(&home.dir.join("watch"), &view.id(), own, view.owner, Arc::new(members)))
}

/// What is known on this computer, for a window; `None` when it is in no network. It only reads local files.
///
/// # Errors
///
/// Why the list of the network cannot be read.
pub fn board() -> Result<Option<Board>, String> {
    let home = Home::open()?;
    let Some(network) = Network::open(&home)? else { return Ok(None) };
    let desk = desk_of(&home, &keys::load_or_create(&home)?.id(), Arc::new(network))?;
    Board::of(&desk, now_ms()).map(Some)
}

/// Answers a question of the member `from`.
pub async fn answer(server: &Server, from: Id, talk: &mut Talk, words: Vec<u8>) -> Result<(), String> {
    let desk = desk_of(&server.home, &server.identity.id(), server.network.clone())?;
    // it reads the disk and checks signatures
    let reply = tokio::task::spawn_blocking(move || desk.answer(&from, &words, now_ms())).await.map_err(s)?;
    talk.reply(&Said::Alert, &reply).await.map_err(s)
}

// ---------------------------------------------------------------------------------------------------------------
// the way to the other machines

/// The links to the other machines. Each stays open, so an alert does not wait for a connection.
struct Links {
    runtime: Runtime,
    endpoint: Endpoint,
    caller: Caller,
    open: Mutex<BTreeMap<String, Link>>,
}

impl Links {
    fn new(store: &Store, home: &Home) -> Result<Links, String> {
        let identity = keys::load_or_create(home)?;
        let runtime = runtime()?;
        let relay = settings::load(store).relay;
        let bound = runtime.block_on(endpoint::bind(&identity, relay.as_deref(), Lan::Look))?;
        let caller = Caller::new(&bound.endpoint, home, &identity)?;
        Ok(Links { runtime, endpoint: bound.endpoint, caller, open: Mutex::new(BTreeMap::new()) })
    }

    fn held(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Link>> {
        self.open.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn link(&self, server: &str, wait: Duration) -> Result<Link, String> {
        if let Some(link) = self.held().get(server).filter(|link| !link.is_due()) {
            return Ok(link.clone());
        }
        let view = self.caller.network.now()?;
        let member = view.members.iter().find(|member| member.id_text() == server).ok_or("the machine is not in the list of the network")?;
        let target = Target::of(&self.caller.home, member);
        let link = self.runtime.block_on(async { tokio::time::timeout(wait, self.caller.call(&target)).await }).map_err(|_| format!("{} did not answer in {} s", target.name, wait.as_secs()))??;
        if let Some(old) = self.held().insert(server.to_string(), link.clone()) {
            old.close();
        }
        Ok(link)
    }
}

impl Line for Links {
    fn ask(&self, server: &str, question: &[u8], wait: Duration) -> Result<Vec<u8>, String> {
        let link = self.link(server, wait)?;
        let said = self.runtime.block_on(link.ask(&Ask::Alert, question, MOST_WORDS, wait));
        match said {
            Ok((Said::Alert, reply)) => Ok(reply),
            Ok((other, _)) => Err(other.instead_of("the watch")),
            Err(why) => {
                // the next question makes a new one
                self.held().remove(server);
                link.close();
                Err(why.into())
            }
        }
    }
}

impl Drop for Links {
    fn drop(&mut self) {
        self.runtime.block_on(self.endpoint.close());
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the watch

/// What azci knows of its own programs.
struct Azci {
    home: Home,
    store: PathBuf,
    network: Arc<Network>,
}

/// The digests of a file from one reading, so both are of the same bytes.
fn both_digests(file: &Path) -> std::io::Result<(String, String)> {
    let mut file = std::fs::File::open(file)?.take(crate::update::MOST_PROGRAM_BYTES);
    let (mut one, mut two) = (Hasher::new(HashAlg::Sha384), Hasher::new(HashAlg::Sha256));
    let mut piece = vec![0; 64 << 10];
    loop {
        match file.read(&mut piece)? {
            0 => return Ok((hex(&one.finalize().bytes), hex(&two.finalize().bytes))),
            count => {
                one.update(&piece[..count]);
                two.update(&piece[..count]);
            }
        }
    }
}

impl Host for Azci {
    fn vouches(&self, program: &Path, digest: &str) -> Option<String> {
        // a release that the owner of the network signed
        let owner = self.network.now().ok()?.owner;
        if let Ok(Some((_, held))) = release::load(&self.home, &owner, &crate::update::target()) {
            if held.id == format!("sha384:{digest}") {
                return Some(held.version);
            }
        }
        // a release of the makers: its manifest is signed with the key that this program has in it, and names another digest
        let newest = program_source::kept(&self.store, &program_source::release_of(None).ok()?, now_ms() / 1_000)?;
        let (sha384, sha256) = both_digests(program).ok()?;
        (sha384 == digest && newest.files.iter().any(|file| file.os == std::env::consts::OS && file.sha256 == sha256)).then_some(newest.version)
    }

    fn refusals(&self) -> Vec<(Wall, u64)> {
        // the box of a job does not count yet
        Vec::new()
    }

    fn runs(&self, words: &str) -> Runs {
        let mut words = words.split(' ');
        match words.find(|word| [JOB_WORD, BOX_WORD].contains(word)) {
            Some(word) if word == JOB_WORD => words.next().map_or(Runs::PartOfJob, |code| Runs::Job { name: code.to_string() }),
            Some(_) => Runs::PartOfJob,
            None => Runs::Other,
        }
    }
}

/// The number of the account of this process: the owner of its folder below `/proc`.
#[cfg(unix)]
fn account() -> Result<u32, String> {
    std::fs::metadata("/proc/self").map(|meta| std::os::unix::fs::MetadataExt::uid(&meta)).map_err(|error| format!("/proc/self: {error}"))
}

#[cfg(not(unix))]
fn account() -> Result<u32, String> {
    Err("the watch runs on Linux only".to_string())
}

/// The hidden word that the service runs: the watch of this machine, until it is asked to end.
pub fn serve(store: &Store, args: &[String]) -> Result<u8, String> {
    if let Some(extra) = args.first() {
        return Err(format!("`{HIDDEN_WORD}` takes no words, not {extra:?}"));
    }
    if !cfg!(target_os = "linux") {
        return Err("the watch runs on Linux only".to_string());
    }
    let home = Home::open_quietly()?;
    let identity = keys::load_or_create(&home)?;
    let network = Arc::new(Network::open(&home)?.ok_or_else(|| client::no_network(&home))?);
    let desk = desk_of(&home, &identity.id(), network.clone())?;
    let user_home = crate::nodehome::home_folder();
    let account = account()?;
    let setup = Setup {
        left: left::places(user_home.as_deref(), account),
        root: PathBuf::from("/"),
        proc: PathBuf::from("/proc"),
        key_folders: std::iter::once(home.dir.clone()).chain(user_home.as_ref().map(|user| user.join(".ssh"))).collect(),
        home: user_home,
        programs: vec![std::env::current_exe().map_err(s)?],
        key_files: Vec::new(),
        services: vec![
            Service { program: "azci", word: listener::HIDDEN_WORD, starts: &STARTS, depth: Depth::Children, connects: Connects::NotLimited },
            // the watch itself starts only the package manager
            Service { program: "azci", word: HIDDEN_WORD, starts: &["dpkg", "dpkg-query"], depth: Depth::Children, connects: Connects::NotLimited },
        ],
        version: crate::update::build(),
        account,
        desk,
        keys: Arc::new(identity.signing),
        host: Box::new(Azci { home: home.clone(), store: store.root.clone(), network }),
        packages: packages::here(),
        fetch: Some(Box::new(Lists { client: Client::allowing(&[("api.github.com".to_string(), "the server of the advisories offers no hybrid key exchange")])?, store: store.root.clone() })),
    };
    watch::run(setup, Arc::new(Links::new(store, &home)?), Arc::new(|line: &str| crate::say(line)))?;
    Ok(0)
}

/// The lists of advisories, over the client that every request of azci takes. The servers of the lists see the address of this machine and the versions it asks about.
struct Lists {
    client: Client,
    store: PathBuf,
}

/// The most bytes of a list: the hundred newest advisories of a large project are 1 to 2 MB.
const MOST_LIST: u64 = 16 << 20;

impl Lists {
    fn send(&self, method: &str, url: &str, headers: &[(&str, String)], body: Option<&[u8]>) -> Result<crate::https::Reply, String> {
        let reply = self.client.send(&Call { method, url, headers, body, seconds: 60, most: MOST_LIST, redirects: 0 })?;
        match reply.status {
            200 | 304 => Ok(reply),
            status => Err(format!("status {status}")),
        }
    }
}

impl Fetch for Lists {
    fn get(&self, address: &str, mark: Option<&str>) -> Result<Page, String> {
        let mut headers = vec![("user-agent", "azci".to_string())];
        headers.extend(mark.map(|mark| ("if-none-match", mark.to_string())));
        let reply = self.send("GET", address, &headers, None)?;
        if reply.status == 304 {
            return Ok(Page::Same);
        }
        let mark = reply.header("etag").map(str::to_string);
        Ok(Page::New { mark, text: String::from_utf8_lossy(&reply.body).into_owned() })
    }

    fn post(&self, address: &str, json: &str) -> Result<String, String> {
        let headers = [("user-agent", "azci".to_string()), ("content-type", "application/json".to_string())];
        Ok(String::from_utf8_lossy(&self.send("POST", address, &headers, Some(json.as_bytes()))?.body).into_owned())
    }

    fn own(&self) -> Result<Vec<Own>, String> {
        let manifest = program_source::text_of_newest(&program_source::Source::of_this_computer(&self.store))?;
        Ok(vec![Own { program: "azci".to_string(), version: crate::update::build(), manifest }])
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the service

/// The service of the watch, and what is done with it.
fn with_service<T>(store: &Store, program: Option<&Path>, what: impl FnOnce(Manager, &Path, &Unit) -> Result<T, String>) -> Result<T, String> {
    let manager = listener::manager_here().ok_or("no service manager here, or AZCI_SERVICE=off")?;
    let user_home = crate::nodehome::home_folder().ok_or("no home folder")?;
    let program = program.map_or_else(|| std::env::current_exe().map_err(s), |program| Ok(program.to_path_buf()))?;
    let unit = Unit {
        name: UNIT_NAME.to_string(),
        program,
        args: vec![HIDDEN_WORD.to_string()],
        folder: store.root.clone(),
        env: service::env_for(store, &crate::nodehome::node_dir()?),
        about: "azci alert: says at once what changes on this machine".to_string(),
    };
    what(manager, &user_home, &unit)
}

fn switch(store: &Store, desk: &Desk, to: Switch) -> Result<Vec<String>, String> {
    if !cfg!(target_os = "linux") {
        return Err("the watch runs on Linux only; this machine shows the alerts of the others".to_string());
    }
    with_service(store, None, |manager, user_home, unit| {
        let is_there = service::is_installed(manager, user_home, unit, &mut service::ask_for_real);
        match to {
            Switch::On => {
                // drop: a leftover stop file would end the new watch right away
                let _ = std::fs::remove_file(watch::stop_file(desk));
                service::install(manager, user_home, unit, &mut service::run_for_real)?;
                Ok(vec![format!("the watch runs ({} {})", manager.word(), unit.name)])
            }
            Switch::Off if is_there => {
                watch::goodbye(desk).map_err(s)?;
                service::remove(manager, user_home, unit, &mut service::run_for_real)?;
                Ok(vec!["the watch is off".to_string()])
            }
            Switch::Off => Ok(vec!["the watch is off already".to_string()]),
        }
    })
}

/// Starts the watch again after `update` replaced the program, when it is installed.
pub fn restart_after_update(store: &Store, program: &Path) -> Option<String> {
    listener::manager_here()?;
    let done = with_service(store, Some(program), |manager, user_home, unit| {
        if !service::is_installed(manager, user_home, unit, &mut service::ask_for_real) {
            return Ok(None);
        }
        service::install(manager, user_home, unit, &mut service::run_for_real).map(|_| Some("the watch was started again".to_string()))
    });
    done.unwrap_or_else(|why| Some(format!("the watch could not be started again: {why}")))
}

/// What `azci update --rollback` says about the watch of this machine, when it is on and will ring. The program goes back all the same: that is often
/// needed at once, and the key which announces it is on the computer of the owner. It is asked before, because afterwards the watch has seen it already.
pub fn before_rollback(store: &Store, program: &Path) -> Option<String> {
    listener::manager_here()?;
    let done = with_service(store, Some(program), |manager, user_home, unit| {
        if !service::is_installed(manager, user_home, unit, &mut service::ask_for_real) {
            return Ok(None);
        }
        let here = Here::open(store)?;
        let network = Arc::new(Network::open(&here.home)?.ok_or_else(|| client::no_network(&here.home))?);
        let name = here.desk.members()?.remove(here.desk.own()).unwrap_or_default();
        let azci = Azci { home: here.home, store: store.root.clone(), network };
        Ok(match watch::rings_for(&here.desk, &azci, program, &release::previous(program), now_ms()) {
            Rings::No => None,
            Rings::Yes => Some(line_of_ringing(&name, program)),
        })
    });
    done.unwrap_or_else(|why| Some(format!("whether the watch rings is not known: {why}")))
}

fn line_of_ringing(name: &str, program: &Path) -> String {
    format!("the watch rings: nobody announced this. On the computer with the owner key, before the next time: azci alert expect {name} --program {} --file FILE", program.display())
}

/// Takes the watch away with the listener (`azci uninstall`). The line to print, when there was one.
pub fn remove(store: &Store) -> Option<String> {
    let done = with_service(store, None, |manager, user_home, unit| {
        if !service::is_installed(manager, user_home, unit, &mut service::ask_for_real) {
            return Ok(None);
        }
        if let Ok(here) = Here::open(store) {
            watch::goodbye(&here.desk).map_err(s)?;
        }
        service::remove(manager, user_home, unit, &mut service::run_for_real)?;
        Ok(Some("the watch is off".to_string()))
    });
    done.unwrap_or_else(|why| Some(format!("the watch is not taken away: {why}")))
}

// ---------------------------------------------------------------------------------------------------------------
// the words

/// This machine, for a command.
struct Here<'a> {
    store: &'a Store,
    home: Home,
    desk: Desk,
    links: OnceLock<Result<Links, String>>,
}

impl Here<'_> {
    fn open(store: &Store) -> Result<Here<'_>, String> {
        let home = Home::open()?;
        let identity = keys::load_or_create(&home)?;
        let network = Arc::new(Network::open(&home)?.ok_or_else(|| client::no_network(&home))?);
        let desk = desk_of(&home, &identity.id(), network)?;
        Ok(Here { store, home, desk, links: OnceLock::new() })
    }
}

impl Program for Here<'_> {
    fn name(&self) -> &str {
        "azci"
    }

    fn desk(&self) -> &Desk {
        &self.desk
    }

    fn owner(&self) -> Result<Arc<SigningKeys>, String> {
        keys::load_owner(&self.home)?.map(|owner| Arc::new(owner.signing)).ok_or_else(|| "only the machine with the owner key signs that".to_string())
    }

    fn ask(&self, server: &str, question: &[u8]) -> Result<Vec<u8>, String> {
        let links = self.links.get_or_init(|| Links::new(self.store, &self.home)).as_ref().map_err(Clone::clone)?;
        links.ask(server, question, PERSON_WAITS)
    }

    fn switch(&self, to: Switch) -> Result<Vec<String>, String> {
        switch(self.store, &self.desk, to)
    }
}

/// `azci alert ...`
pub fn command(store: &Store, args: &[String]) -> Result<u8, String> {
    for text in said(store, args)? {
        text.lines().for_each(crate::say);
    }
    Ok(0)
}

/// What `azci alert WORDS` prints, for the window.
///
/// # Errors
///
/// What is wrong, in one sentence.
pub fn said(store: &Store, words: &[String]) -> Result<Vec<String>, String> {
    let here = Here::open(store)?;
    match words {
        [word] if word == "programs" => Ok(lookout::lines(&here.desk, now_ms())),
        [word, file] if word == "programs" => lookout::take(&here.desk, Path::new(file)),
        _ => azlin_watch::command::run(&here, words),
    }
}

/// What a hook reads about an alert.
fn message(kept: &Kept, desk: &Desk) -> String {
    json!({
        "azci_watch": 1,
        "event": "alert",
        "id": kept.id,
        "weight": kept.alert.weight().word(),
        "kind": kept.alert.what.code(),
        "server": kept.alert.server,
        "prompt": prompt(kept, desk),
        "evidence_is_untrusted_data": true,
    })
    .to_string()
}

/// `azci watch --alerts [--hook COMMAND]`: a line for each new alert that a person should see, and the command with the alert on its stdin. The hook is the person's
/// own program; what it answers is printed and never carried out.
pub fn follow(store: &Store, args: &[String]) -> Result<u8, String> {
    let (mut hook, mut json_out, mut timeout) = (None, false, None);
    let mut words = args.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--alerts" => {}
            "--json" => json_out = true,
            "--hook" => hook = Some(words.next().ok_or("--hook needs a command")?.clone()),
            "--timeout" => timeout = Some(crate::follow::parse_timeout(words.next().ok_or("--timeout needs a time")?)?.0),
            other => return Err(format!("usage: azci watch --alerts [--hook COMMAND] [--json] [--timeout T]; not {other:?}")),
        }
    }
    let here = Here::open(store)?;
    let began = Instant::now();
    let mut told: Vec<String> = here.desk.alerts().into_iter().map(|kept| kept.id).collect();
    while timeout.is_none_or(|time| began.elapsed() < time) {
        std::thread::sleep(LOOK);
        let ids = here.desk.alert_ids();
        let new: Vec<Kept> = ids.iter().filter(|id| !told.contains(id)).filter_map(|id| here.desk.alert(id)).collect();
        told = ids;
        for kept in new.iter().filter(|kept| rings(kept)) {
            let text = message(kept, &here.desk);
            if json_out {
                crate::say(&text);
            } else {
                crate::say(&format!("{} {} {}", kept.alert.weight().word(), kept.id, azlin_watch::prompt::plain(&kept.alert.what.sentence(), 300)));
            }
            if let Some(command) = &hook {
                match hook::ask(command, &text, &kept.id, "alert", HOOK_TIME) {
                    Ok(said) => said.lines().take(50).for_each(|line| crate::say(&format!("hook: {line}"))),
                    Err(why) => crate::say(&why),
                }
            }
        }
    }
    Ok(crate::follow::STILL_RUNNING)
}

#[cfg(test)]
#[path = "alert_net_test.rs"]
mod tests;
