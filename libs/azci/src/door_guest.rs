//! What a guest and its engine are told about the door of the job (`door.rs`), and the door of `azci job` as a whole: the rules, the secrets, who
//! answers for GitHub.
//!
//! The address and the word of a step lie in a file beside the folder of the job, which the guest does not see. The process that starts the engine
//! takes the file away and hands the word to the engine in its environment; the guest gets neither.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};

use azlin_secrets::Zeroizing;
use serde_json::{json, Value};

use crate::{
    action_context::TOKEN,
    approval::{HasFile, Hosts, Loaded},
    azci_derive,
    azci_json::{Answer, Ask, JobRules, Rules, Who},
    door::{Asked, Door, Pass, Provided, Provider, Said, Setup},
    door_log::Log,
    door_out::Web,
    door_own::Own,
    door_secrets::{self, Vault},
    github::Facts,
    github_api,
    job::Store,
    secrets::{self, Values},
    standing::KeptFor,
};

/// The option of the engine that leads every connection of the guest to one address, and the variable that has the word for it.
static OPTION: &str = "--net-via";
static WORD_VARIABLE: &str = "WASMER_NET_VIA_AUTH";
/// Beside the folder of the job.
static FILE: &str = "door";
/// How often one job may start another run, and how deep a run started by a job may start others.
const MOST_STARTS: usize = 10;
const DEEPEST: usize = 3;
/// How deep this run is.
pub static DEPTH: &str = "AZCI_CI_DEPTH";

/// Where the engine leads the connections of one step.
#[derive(Clone, PartialEq, Eq)]
pub struct Via {
    pub address: String,
    pub word: String,
    /// The folder that is the loopback of the guest (`services.rs`); `None`: it has none.
    pub loopback: Option<PathBuf>,
    /// The sockets of the services that a step finds behind the ports of its loopback ([`crate::services::sockets`]).
    pub services: Vec<PathBuf>,
    /// The certificate of the door, as PEM: the one authority that the guest trusts (`guest_ca::trust`).
    pub authority: String,
}

/// Writes it for the job whose folder is `work`, before the job starts.
pub fn note(work: &Path, via: Option<&Via>) -> Result<(), String> {
    let (Some(via), Some(folder)) = (via, work.parent()) else { return Ok(()) };
    let file = folder.join(FILE);
    let told = json!({"address": via.address, "word": via.word, "loopback": via.loopback, "services": via.services, "authority": via.authority});
    crate::private::write(&file, told.to_string()).map_err(|e| crate::fsio::io_error(&file, &e))
}

/// Takes it: the file is gone when the engine starts.
pub fn take(work: &Path) -> Option<Via> {
    let file = work.parent()?.join(FILE);
    let text = crate::fsio::read_text_capped(&file, 16 << 10).ok()?;
    let _ = std::fs::remove_file(&file);
    let value: Value = serde_json::from_str(&text).ok()?;
    let address: std::net::SocketAddr = value["address"].as_str()?.parse().ok()?;
    let word = value["word"].as_str()?.to_string();
    let authority = value["authority"].as_str().filter(|pem| pem.contains("-----BEGIN CERTIFICATE-----"))?.to_string();
    let loopback = value["loopback"].as_str().map(PathBuf::from);
    let services = value["services"].as_array().into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from).collect();
    (address.ip().is_loopback() && word.bytes().all(|b| (b' '..0x7f).contains(&b))).then(|| Via { address: address.to_string(), word, loopback, services, authority })
}

/// Leads the guest of these arguments to the door: they are those of `wasmer run ...`.
pub fn lead(args: &mut Vec<String>, via: &Via) {
    if args.first().is_none_or(|first| first != "run") {
        return;
    }
    // the older way for an action that was handed the token
    args.retain(|arg| !arg.starts_with("--net="));
    let mut own = vec![format!("{OPTION}={}", via.address)];
    own.extend(via.loopback.as_ref().map(|folder| format!("--net-loopback={}", folder.display())));
    args.splice(1..1, own);
}

/// The variable for the engine.
pub fn word(via: &Via) -> (&'static str, &str) {
    (WORD_VARIABLE, &via.word)
}

/// Whether the engine can lead a guest to a door.
pub fn engine_has_one(engine: &dyn crate::engine::Runtime) -> bool {
    engine.has(Feature::Door.option()).unwrap_or(false)
}

/// The same for the network inside of a job.
pub fn engine_has_loopback(engine: &dyn crate::engine::Runtime) -> bool {
    engine_has_one(engine) && engine.has(Feature::Loopback.option()).unwrap_or(false)
}

/// What the engine does for the network of a job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feature {
    /// Every connection of a guest leads to the door.
    Door,
    /// The guests of one job reach each other.
    Loopback,
}

impl Feature {
    /// The option of the engine, without its dashes.
    fn option(self) -> &'static str {
        match self {
            Feature::Door => "net-via",
            Feature::Loopback => "net-loopback",
        }
    }

    /// The patch of the pinned engine that brings it.
    fn patch(self) -> &'static str {
        match self {
            Feature::Door => "net-via.patch",
            Feature::Loopback => "job-loopback.patch",
        }
    }
}

/// Whether the jobs of this machine have a feature of the engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Has {
    /// The engine that is here has it.
    Here,
    /// No engine is here yet: a run fetches the pinned one, and that has it.
    WithTheRun,
    /// The engine that is here, or the one that a run would fetch, does not have it.
    No,
    /// The engine did not come, or did not answer.
    NotKnown(String),
}

impl Has {
    /// Whether a job has it once it runs.
    pub fn in_a_run(&self) -> bool {
        match self {
            Has::Here | Has::WithTheRun => true,
            Has::No | Has::NotKnown(_) => false,
        }
    }
}

/// Whether the jobs of this machine have it. An engine that is not here yet is fetched with `fetch`; without, the pinned one is judged by its patches.
pub fn machine_has(store: &Store, feature: Feature, fetch: bool) -> Has {
    if !fetch && std::env::var_os("AZCI_WASMER").is_none() && !crate::runtime::has(store) {
        return if crate::runtime::pins_patch(feature.patch()) { Has::WithTheRun } else { Has::No };
    }
    let engine = crate::runtime::find_wasmer(store).and_then(|wasmer| crate::engine::select_from_env(crate::job::Engine::default(), wasmer));
    match engine.and_then(|engine| engine.has(feature.option())) {
        Ok(true) => Has::Here,
        Ok(false) => Has::No,
        Err(why) => Has::NotKnown(why),
    }
}

/// The secrets of a job and its door.
pub struct Keeper {
    pub vault: Arc<Vault>,
    /// `None`: this engine has no way to one, and every guest is closed as it was before.
    door: Option<Door>,
    /// What the job as a whole has to say about it.
    pub notes: Vec<String>,
    /// Whether the repository has an azci.json: then nothing that holds a secret leaves the job.
    strict: bool,
    /// azci answers for GitHub, or GitHub does with the approval of the owner.
    answers: bool,
    /// `owner/name` of the job and the word that counts as its token: a native job pushes with them.
    own: (String, String),
    /// The secrets that the job has a stand-in for although nobody said where they may go: a step that signed with one would sign nothing.
    waiting: BTreeSet<String>,
    /// The network inside of the job.
    loopback: Option<PathBuf>,
    sockets: Vec<PathBuf>,
    has_services: bool,
    /// How the packages come that cargo takes from git; `None` where the job has no door.
    pub packages: Option<crate::git_packages::Way>,
}

/// The work behind a door.
pub enum Work<'a> {
    /// A workflow file.
    File(&'a str),
    /// A command of the person.
    Command(&'a str),
}

/// What `azci job` knows when it opens the door.
pub struct Opening<'a> {
    pub store: &'a Store,
    pub root: &'a Path,
    /// The folder where git is asked for the repository of `root`: `root` itself, or the folder of the repository as it was found when a command was let
    /// in. A job that runs beside the command can have changed what git says in `root`.
    pub clone: &'a Path,
    pub facts: &'a Facts,
    /// The job in the words of the log: the workflow file and the name of the job.
    pub workflow: &'a str,
    pub job: &'a str,
    /// What says the hosts of the job when there is no azci.json.
    pub work: Work<'a>,
    /// What the workflow lets the token of the job do.
    pub permissions: crate::github_rights::Rights,
    /// Its checkout keeps no login for a push.
    pub no_login: bool,
    pub has_engine: bool,
    /// The job came from another machine.
    pub away: bool,
    /// The longest that the job goes on.
    pub seconds: u64,
    /// The job runs in the box of the native lane: its door answers for GitHub, and nobody reads what goes to an open host.
    pub native: bool,
}

/// The variables by which a program goes over a proxy, as it may be spelled.
static PROXIES: [&str; 4] = ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"];
/// The same for what a native job asks without TLS. curl reads the small one only.
static PLAIN_PROXY: &str = "http_proxy";
/// The variables by which the programs that ask GitHub find the certificate of the door, and no other program loses one that its owner has set: git,
/// cargo and pip never ask it.
static TRUST_OF_NATIVE: [&str; 5] = ["SSL_CERT_FILE", "NODE_EXTRA_CA_CERTS", "CURL_CA_BUNDLE", "REQUESTS_CA_BUNDLE", "DENO_CERT"];
/// Where the systems keep the roots that their programs trust.
static ROOTS: [&str; 4] = ["/etc/ssl/certs/ca-certificates.crt", "/etc/pki/tls/certs/ca-bundle.crt", "/etc/ssl/ca-bundle.pem", "/etc/ssl/cert.pem"];

fn roots_of_the_machine() -> Option<String> {
    let given = std::env::var("SSL_CERT_FILE").ok().filter(|file| !file.is_empty());
    given.into_iter().chain(ROOTS.iter().map(|file| (*file).to_string())).find_map(|file| crate::fsio::read_text_capped(Path::new(&file), 8 << 20).ok()).filter(|text| text.contains("-----BEGIN CERTIFICATE-----"))
}

/// The settings by which the pushes of a native job to GitHub find the door, whatever address they name: it takes those to the repository of the job.
/// What the job fetches is what it was.
fn push_settings(repository: &str, token: &str, trusted: &str) -> String {
    let plain = |text: &str| text.bytes().all(|b| b.is_ascii_alphanumeric() || b"/-._".contains(&b));
    if repository.is_empty() || !plain(repository) || !plain(token) {
        return String::new();
    }
    let logins = ["", "x-access-token:", "github-actions:", "github-actions[bot]:", "oauth2:", "git:"].iter().map(|name| if name.is_empty() { format!("{token}@") } else { format!("{name}{token}@") });
    let mut out = format!("[url \"https://{}/\"]\n", crate::door::OWN_GIT);
    for start in ["git@github.com:".to_string(), "ssh://git@github.com/".to_string(), "https://github.com/".to_string()].into_iter().chain(logins.map(|login| format!("https://{login}github.com/"))) {
        out.push_str(&format!("\tpushInsteadOf = {start}\n"));
    }
    out + &format!("[http \"https://{}/\"]\n\tsslCAInfo = {trusted}\n", crate::door::OWN_GIT)
}

/// Whether a native job of this machine can have a door. Its programs have to take a certificate from a file, which those of Windows do not all do, and a
/// machine that reaches the internet over a proxy of its own keeps that one. On a Mac the programs that ask the keychain do not get to GitHub through it:
/// the box closes the service of the certificates. git, curl, cargo, node and python read the file.
pub fn native_has_one() -> bool {
    cfg!(any(target_os = "linux", target_os = "macos")) && !PROXIES.iter().any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty())) && roots_of_the_machine().is_some()
}

/// For a job of another machine: the runs and the releases are there.
struct Away;

impl Provider for Away {
    fn answer(&self, asked: &Asked<'_>, _: &mut dyn std::io::Read) -> Option<Provided> {
        self.takes(asked).then(|| github_api::unknown("GitHub for a job that another machine sent: it runs on the machine that starts the run"))
    }

    fn takes(&self, asked: &Asked<'_>) -> bool {
        asked.host == "api.github.com" || asked.host == "uploads.github.com"
    }
}

/// A door that leads to `hosts` and nowhere else, knows no secret and answers for nobody. With the variables by which a program finds it. `name` says
/// whose door it is, for example "the image of the boxes", which fetches packages through it.
pub fn for_hosts(name: &str, hosts: &[&str], seconds: u64) -> Result<(Door, Vec<(String, String)>), String> {
    // it is no job, and its door is for nobody else
    let rules = Rules { derived: hosts.iter().map(|host| (Who::Command, (*host).to_string())).collect(), ..Default::default() }.of_job(&Who::Command);
    let (vault, _) = Vault::new(&Values::default(), &BTreeMap::new(), BTreeSet::new())?;
    let setup = Setup { rules, vault: Arc::new(vault), own: Own::default(), provider: None, world: Box::new(Web::new(&[])?), log: None, token: door_secrets::word("ghs_")?, straight: true, public_only: true, allow_write: None };
    let door = Door::open(name, seconds, setup)?;
    let pass = door.step(1, "packages", false, false)?;
    let proxy = format!("http://azci:{}@{}", pass.word.trim_start_matches("Bearer "), door.address());
    let variables = PROXIES[..2].iter().chain([&PLAIN_PROXY]).map(|name| ((*name).to_string(), proxy.clone())).collect();
    Ok((door, variables))
}

impl Keeper {
    /// Takes the secrets of a job apart, and opens its door. The second part is what the job gets, with a token for GitHub that is worth
    /// something at this door only. `loaded` was worked out before the job and for this job alone, and nothing of it is read again.
    pub fn open(ask: &Opening<'_>, mut loaded: Loaded<JobRules>, packed: &[u8]) -> Result<(Keeper, Zeroizing<Vec<u8>>, Vec<String>), String> {
        let mut values = secrets::unpack(packed)?;
        let at = crate::ci_ref::given(&|name| std::env::var(name).ok());
        let pull = loaded.kept_for.is_pull() || crate::ci_run::is_pull(Some(ask.facts.event_name()), at.as_ref());
        if loaded.takes_derived() && loaded.hosts == Hosts::NotRead && ask.has_engine {
            let derived = match ask.work {
                Work::File(file) => azci_derive::of_run(&ask.store.root, ask.root, &[PathBuf::from(file)], pull.then_some(at.as_ref())),
                Work::Command(text) => azci_derive::of_command(ask.root, text),
            };
            loaded.notes.extend(derived.told().cloned());
            loaded.rules.add_derived(derived.hosts);
            loaded.hosts = Hosts::Read;
        }
        Keeper::with(ask, &mut values, loaded, pull)
    }

    fn with(ask: &Opening<'_>, values: &mut Values, loaded: Loaded<JobRules>, pull: bool) -> Result<(Keeper, Zeroizing<Vec<u8>>, Vec<String>), String> {
        let mut notes: Vec<String> = loaded.notes.iter().cloned().chain(loaded.withheld.iter().map(ToString::to_string)).collect();
        let mut stand_ins: BTreeMap<String, Vec<String>> = loaded.rules.stand_ins.clone();
        // the user gave the run a token of GitHub itself: it is used there, and the job does not read it
        let real = values.contains_key(TOKEN);
        if real && ask.has_engine {
            stand_ins.insert(TOKEN.to_string(), vec!["api.github.com".to_string(), "uploads.github.com".to_string()]);
        }
        let mut answer = loaded.rules.github();
        if ask.native && answer == Answer::GitHub {
            notes.push("azci answers for GitHub here: a native job has no token of yours".to_string());
            answer = Answer::Local;
        }
        if answer == Answer::GitHub && !real {
            return Err(format!("azci.json says that GitHub itself answers, and the run has no {TOKEN}: azci run --secret {TOKEN} gives it one"));
        }
        let sealed: BTreeSet<String> = loaded.rules.asks.iter().filter_map(|rule| if let Ask::InJob(name) = rule { Some(name.clone()) } else { None }).collect();
        let words = words_of_the_repository(ask.root, &loaded.repository, values);
        if !words.is_empty() {
            notes.push(format!("words of this repository, so nothing is searched for them: {}", words.iter().cloned().collect::<Vec<_>>().join(", ")));
        }
        let (vault, mut for_job) = Vault::with(values, &stand_ins, sealed, &words)?;
        let vault = Arc::new(vault);
        let token = door_secrets::word("ghs_")?;
        if ask.has_engine && !real {
            for_job.insert(TOKEN.to_string(), Zeroizing::new(token.clone()));
        }
        let names: Vec<String> = for_job.keys().cloned().collect();
        let packed = Zeroizing::new(secrets::pack(&for_job));
        let (strict, waiting) = (loaded.file == HasFile::Yes || loaded.known == HasFile::Yes, loaded.rules.unspoken.clone());
        if !ask.has_engine {
            if !loaded.rules.asks.is_empty() {
                notes.push("this engine has no way to the hosts of azci.json: every step is closed (azci update brings a newer one)".to_string());
            }
            return Ok((Keeper { vault, door: None, notes, strict, answers: false, own: Default::default(), waiting, loopback: None, sockets: Vec::new(), has_services: false, packages: None }, packed, names));
        }
        let answers = !ask.away && (!real || answer == Answer::GitHub);
        let provider: Option<Box<dyn Provider>> = match (ask.away, real) {
            (true, _) => Some(Box::new(Away)),
            (_, true) => None,
            _ => local(ask, &token, pull, loaded.kept_for.clone().or_side(ask.facts.field("ref"))).map(|local| Box::new(local) as Box<dyn Provider>),
        };
        let classical = loaded.rules.classical();
        let about = json!({
            "repository": loaded.repository, "commit": ask.facts.field("sha"), "ref": ask.facts.field("ref"), "event": ask.facts.event_name(),
            "run": run_of_this(), "workflow": ask.workflow, "job": ask.job, "entry": loaded.rules.who().entry(), "native": ask.native,
        });
        let mut own = if vault.is_empty() && loaded.rules.asks.is_empty() { Own::default() } else { Own::of(ask.root) };
        if pull {
            // the names of the packages came with the pull request
            own = Own { github: own.github, ..Own::default() };
        }
        let by = (ask.facts.field("repository").unwrap_or("").to_string(), token.clone());
        let packages = Some(crate::git_packages::Way { store: ask.store.root.clone(), rules: loaded.rules.clone(), classical: classical.clone() });
        let setup = Setup { rules: loaded.rules, vault: vault.clone(), own, provider, world: Box::new(Web::new(&classical)?), log: Some(Log::open(&ask.store.root, about)?), token, straight: ask.native, public_only: true, allow_write: None };
        let door = Door::open("azci run", ask.seconds.saturating_add(3600), setup)?;
        Ok((Keeper { vault, door: Some(door), notes, strict, answers, own: by, waiting, loopback: None, sockets: Vec::new(), has_services: false, packages }, packed, names))
    }

    /// The door of a command of the native lane, which has no workflow and no secret.
    pub fn for_a_command(store: &Store, of: &crate::own_lane::Admitted, job: &crate::job::Job, seconds: u64, find: crate::azci_approve::Find) -> Result<Keeper, String> {
        Keeper::for_words(store, of, (&job.code.to_string(), &job.spec().command), seconds, find)
    }

    /// The same for words that no job of the store has: a step on a Mac. `named`: the name of the job in the notes, and the words.
    pub fn for_words(store: &Store, of: &crate::own_lane::Admitted, named: (&str, &str), seconds: u64, find: crate::azci_approve::Find) -> Result<Keeper, String> {
        let mut facts = Facts::of_job(&of.top);
        facts.set("repository", of.repo.clone());
        let (name, text) = named;
        let opening = Opening { store, root: &of.top, clone: &of.common, facts: &facts, workflow: "a command", job: name, work: Work::Command(text), permissions: crate::github_rights::Rights::default(), has_engine: true, away: false, seconds, native: true, no_login: false };
        let loaded = crate::azci_approve::load_of(&store.root, &of.top, &of.common, None, find)?.of_job(&Who::Command);
        Keeper::open(&opening, loaded, &secrets::pack(&Values::default())).map(|(keeper, _, _)| keeper)
    }

    /// Where the door is on this machine.
    pub fn address(&self) -> Option<String> {
        self.door.as_ref().map(|door| door.address().to_string())
    }

    /// Whether a step that writes to GitHub has an answer here.
    pub fn answers(&self) -> bool {
        self.answers
    }

    pub fn has_a_door(&self) -> bool {
        self.door.is_some()
    }

    /// Whether a secret may not leave the job in a file, an output or a log.
    pub fn is_strict(&self, secret: &str) -> bool {
        self.strict || self.vault.is_sealed(&BTreeSet::from([secret.to_string()]))
    }

    /// Why a step that reads these secrets does not run.
    pub fn refuses(&self, names: &BTreeSet<String>) -> Option<String> {
        let name = names.iter().find(|name| self.waiting.contains(*name))?;
        Some(format!("nobody has approved what the secret {name} is for: azci config shows it, azci config approve approves it"))
    }

    /// Lets a step in, unless it holds the value of a secret. `action`: it is an action and not a script of the workflow.
    pub fn let_in(&self, number: usize, label: &str, action: bool, names: &BTreeSet<String>) -> Result<Option<(Via, Pass)>, String> {
        let Some(door) = self.door.as_ref().filter(|_| !self.vault.is_sealed(names)) else { return Ok(None) };
        // a step that holds a value reaches GitHub, as it always did, and nothing else
        let mut pass = door.step(number, label, action, self.vault.holds(names))?;
        if let Some(loopback) = &self.loopback {
            door.on_the_loopback(loopback, &mut pass)?;
        }
        Ok(Some((Via { address: door.address().to_string(), word: pass.word.clone(), loopback: self.loopback.clone(), services: self.sockets.clone(), authority: door.certificate() }, pass)))
    }

    /// The way of a service of the job: it knocks at the door like a step that holds a secret, so nothing outside is open to it.
    pub fn for_a_service(&self, label: &str) -> Result<Via, String> {
        let door = self.door.as_ref().ok_or("the services of a job need its door")?;
        let pass = door.step(0, label, false, true)?;
        Ok(Via { address: door.address().to_string(), word: pass.word, loopback: None, services: Vec::new(), authority: door.certificate() })
    }

    /// What a step has to know of the network inside of the job, after it has ended.
    pub fn told_of_the_loopback(&self, names: &BTreeSet<String>) -> Option<String> {
        let folder = self.loopback.as_ref()?;
        let ports: Vec<String> = crate::services::ended_with_the_step(folder).iter().map(u16::to_string).collect();
        let is_plural = ports.len() > 1;
        let ended = (!ports.is_empty()).then(|| format!("the server{} on port {} ended with the step that started it", if is_plural { "s" } else { "" }, ports.join(", ")));
        ended.or_else(|| (self.has_services && self.vault.is_sealed(names)).then(|| "it holds a secret of in_job, so it had no network and reached no service of the job".to_string()))
    }

    /// Gives the steps the network inside of the job. On a runner they reach the `sockets` of the services by its ports, in a container the services by
    /// their names.
    pub fn join(&mut self, loopback: PathBuf, sockets: Vec<PathBuf>, services: BTreeMap<String, PathBuf>, has_services: bool) {
        self.has_services = has_services;
        self.loopback = Some(loopback);
        self.sockets = sockets;
        if let Some(door) = &self.door {
            door.serves(services);
        }
    }

    /// Lets a step of a native job in: the variables by which its programs find the door. `folder` is one of the job, outside of its files, and `inside` what
    /// the step calls it.
    pub fn let_native_in(&self, folder: &Path, inside: &Path, number: usize, label: &str) -> Result<Option<(Vec<(String, String)>, Pass)>, String> {
        let Some(door) = &self.door else { return Ok(None) };
        let trusted = folder.join("trusted.pem");
        if !trusted.exists() {
            let roots = roots_of_the_machine().ok_or("the roots that this machine trusts are not found")?;
            crate::fsio::write_whole(&trusted, format!("{}\n{}", roots.trim_end(), door.certificate()).as_bytes())?;
        }
        let pass = door.step(number, label, false, false)?;
        let proxy = format!("http://azci:{}@{}", pass.word.trim_start_matches("Bearer "), door.address());
        let trusted = trusted.display().to_string();
        let mut out: Vec<(String, String)> = PROXIES[..2].iter().map(|name| ((*name).to_string(), proxy.clone())).collect();
        out.push((PLAIN_PROXY.to_string(), proxy));
        out.extend(["NO_PROXY", "no_proxy"].map(|name| (name.to_string(), "localhost,127.0.0.1,::1".to_string())));
        out.extend(TRUST_OF_NATIVE.iter().map(|name| ((*name).to_string(), trusted.clone())));
        out.push(("GH_TELEMETRY".to_string(), "false".to_string()));
        // `gh auth login` and `gh auth setup-git` write down who the job is: beside the job, and not where the owner has his own
        let settings = folder.join("gitconfig");
        if !settings.exists() {
            crate::fsio::write_whole(&settings, push_settings(&self.own.0, &self.own.1, &inside.join("trusted.pem").display().to_string()).as_bytes())?;
        }
        out.push(("GIT_CONFIG_GLOBAL".to_string(), settings.display().to_string()));
        out.push(("GH_CONFIG_DIR".to_string(), folder.join("gh").display().to_string()));
        Ok(Some((out, pass)))
    }

    pub fn end(&self, pass: &Pass) -> Said {
        self.door.as_ref().map(|door| door.end(pass)).unwrap_or_default()
    }
}

/// The secrets whose value is an ordinary word that stands in the files of the repository or in its name: the name of an account, of a region. The
/// values go to git over a pipe.
fn words_of_the_repository(root: &Path, repository: &str, values: &Values) -> BTreeSet<String> {
    let is_word = |value: &str| value.len() <= 40 && value.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._/:@-".contains(&b));
    values
        .iter()
        .map(|(name, value)| (name, value.trim()))
        .filter(|(_, value)| !value.is_empty() && is_word(value) && (repository.contains(value) || stands_in_files(root, value)))
        .map(|(name, _)| name.clone())
        .collect()
}

fn stands_in_files(root: &Path, value: &str) -> bool {
    // a value that git could not look for stays a secret
    let Ok(repository) = crate::git::Repository::at(root) else { return false };
    crate::git::fed(repository.command().args(["grep", "-F", "-q", "-f", "-"]), format!("{value}\n").as_bytes()).is_ok()
}

/// The code of the run that this job belongs to.
fn run_of_this() -> Option<String> {
    Some(PathBuf::from(std::env::var_os("AZCI_CI_CODE_FILE")?).parent()?.file_name()?.to_str()?.to_string())
}

/// azci answers for GitHub, when the job has a repository there.
fn local(ask: &Opening<'_>, token: &str, pull: bool, kept_for: KeptFor) -> Option<github_api::Local> {
    let repository = ask.facts.field("repository").filter(|name| name.split('/').filter(|part| !part.is_empty()).count() == 2 && name.matches('/').count() == 1)?.to_string();
    let (store, root) = (ask.store.clone(), ask.root.to_path_buf());
    let started = AtomicUsize::new(0);
    let depth = std::env::var(DEPTH).ok().and_then(|text| text.parse::<usize>().ok()).unwrap_or(0);
    let family = std::env::var(crate::ci_run::FAMILY).ok().filter(|name| !name.is_empty()).or_else(run_of_this);
    let dispatch = {
        let (store, by) = (store.clone(), kept_for.clone());
        // a run starts in the repository itself. One without files has none, and then in the checkout
        let from = Some(crate::ci_run::main_worktree(ask.clone)).filter(|from| from != ask.clone).unwrap_or_else(|| root.clone());
        move |file: &str, reference: &str, inputs: &[(String, String)]| {
            if depth >= DEEPEST {
                return Err(format!("a run that was started by a run that was started by a run starts no other ({DEEPEST} at most)"));
            }
            if started.fetch_add(1, Ordering::AcqRel) >= MOST_STARTS {
                return Err(format!("a job starts at most {MOST_STARTS} runs"));
            }
            crate::ci_run::start_dispatch(&store, &from, file, reference, inputs, &by, depth + 1, family.as_deref())
        }
    };
    let origin = crate::github::origin(ask.clone);
    Some(github_api::Local { store, root, clone: ask.clone.to_path_buf(), repository, origin, no_login: ask.no_login, run: run_of_this(), rights: ask.permissions.clone(), facts: ask.facts.clone(), token: token.to_string(), pull, kept_for, dispatch: Box::new(dispatch) })
}

#[cfg(test)]
#[path = "door_guest_test.rs"]
mod tests;
