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
    azci_approve::{self, Loaded},
    azci_json::{Answer, Ask},
    door::{Asked, Door, Pass, Provided, Provider, Said, Setup},
    door_log::Log,
    door_out::Web,
    door_own::Own,
    door_secrets::{self, Vault},
    github::Facts,
    github_api,
    job::Store,
    secrets::{self, Values},
};

/// The option of the engine that leads every connection of the guest to one address, and the variable that has the word for it.
static OPTION: &str = "--net-via";
static WORD_VARIABLE: &str = "WASMER_NET_VIA_AUTH";
/// Beside the folder of the job.
static FILE: &str = "door";
/// In the folder of the job: the certificate that its programs have to trust.
static CERTIFICATE: &str = ".azci-job/run-ca.pem";
/// The variables by which programs find that certificate: OpenSSL and Go, node, curl, git, Python, pip, cargo, the AWS tools, Deno.
static TRUST: [&str; 9] = ["SSL_CERT_FILE", "NODE_EXTRA_CA_CERTS", "CURL_CA_BUNDLE", "GIT_SSL_CAINFO", "REQUESTS_CA_BUNDLE", "PIP_CERT", "CARGO_HTTP_CAINFO", "AWS_CA_BUNDLE", "DENO_CERT"];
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
}

/// Writes it for the job whose folder is `work`, before the job starts.
pub fn note(work: &Path, via: Option<&Via>) -> Result<(), String> {
    let (Some(via), Some(folder)) = (via, work.parent()) else { return Ok(()) };
    let file = folder.join(FILE);
    crate::private::write(&file, json!({"address": via.address, "word": via.word}).to_string()).map_err(|e| crate::fsio::io_error(&file, &e))
}

/// Takes it: the file is gone when the engine starts.
pub fn take(work: &Path) -> Option<Via> {
    let file = work.parent()?.join(FILE);
    let text = crate::fsio::read_text_capped(&file, 4096).ok()?;
    let _ = std::fs::remove_file(&file);
    let value: Value = serde_json::from_str(&text).ok()?;
    let address: std::net::SocketAddr = value["address"].as_str()?.parse().ok()?;
    let word = value["word"].as_str()?.to_string();
    (address.ip().is_loopback() && word.bytes().all(|b| (b' '..0x7f).contains(&b))).then(|| Via { address: address.to_string(), word })
}

/// Leads the guest of these arguments to the door: they are those of `wasmer run ...`.
pub fn lead(args: &mut Vec<String>, via: &Via) {
    if args.first().is_none_or(|first| first != "run") {
        return;
    }
    // the older way for an action that was handed the token
    args.retain(|arg| !arg.starts_with("--net="));
    let mut own = vec![format!("{OPTION}={}", via.address)];
    for name in TRUST {
        own.extend(["--env".to_string(), format!("{name}={}", crate::action_js::in_guest(CERTIFICATE))]);
    }
    args.splice(1..1, own);
}

/// The variable for the engine.
pub fn word(via: &Via) -> (&'static str, &str) {
    (WORD_VARIABLE, &via.word)
}

/// Whether the engine can lead a guest to a door.
pub fn engine_has_one(engine: &dyn crate::engine::Runtime) -> bool {
    engine.has("net-via").unwrap_or(false)
}

/// Whether the jobs of this machine have one. An engine that is not here yet is fetched with `fetch`, and else has none.
pub fn machine_has_one(store: &Store, fetch: bool) -> bool {
    if !fetch && std::env::var_os("AZCI_WASMER").is_none() && !crate::runtime::has(store) {
        return false;
    }
    let engine = crate::runtime::find_wasmer(store).and_then(|wasmer| crate::engine::select_from_env(crate::job::Engine::default(), wasmer, store));
    engine.is_ok_and(|engine| engine_has_one(&*engine))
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
    /// The secrets that the job has a stand-in for although nobody said where they may go: a step that signed with one would sign nothing.
    waiting: BTreeSet<String>,
}

/// What `azci job` knows when it opens the door.
pub struct Opening<'a> {
    pub store: &'a Store,
    pub root: &'a Path,
    pub facts: &'a Facts,
    /// The job in the words of the log: the workflow file and the name of the job.
    pub workflow: &'a str,
    pub job: &'a str,
    /// What the workflow lets the token of the job do.
    pub permissions: crate::github_rights::Rights,
    pub has_engine: bool,
    /// The job came from another machine.
    pub away: bool,
    /// The longest that the job goes on.
    pub seconds: u64,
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

impl Keeper {
    /// Takes the secrets of a job apart, and opens its door. The second part is what the job gets, with a token for GitHub that is worth
    /// something at this door only.
    pub fn open(ask: &Opening<'_>, packed: &[u8]) -> Result<(Keeper, Zeroizing<Vec<u8>>, Vec<String>), String> {
        let mut values = secrets::unpack(packed)?;
        let at = crate::ci_ref::given(&|name| std::env::var(name).ok());
        let pull = crate::ci_run::is_pull(Some(ask.facts.event_name()), at.as_ref());
        let loaded = azci_approve::load(&ask.store.root, ask.root, pull.then_some(at.as_ref()))?;
        Keeper::with(ask, &mut values, loaded, pull)
    }

    fn with(ask: &Opening<'_>, values: &mut Values, loaded: Loaded, pull: bool) -> Result<(Keeper, Zeroizing<Vec<u8>>, Vec<String>), String> {
        let mut notes = loaded.notes.clone();
        let mut stand_ins: BTreeMap<String, Vec<String>> = loaded.rules.stand_ins.clone();
        // the user gave the run a token of GitHub itself: it is used there, and the job does not read it
        let real = values.contains_key(TOKEN);
        if real && ask.has_engine {
            stand_ins.insert(TOKEN.to_string(), vec!["api.github.com".to_string(), "uploads.github.com".to_string()]);
        }
        let answer = loaded.rules.github();
        if answer == Answer::Forge {
            notes.push("a forge does not answer for GitHub yet: azci does".to_string());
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
        let (strict, waiting) = (loaded.file.is_some() || loaded.known, loaded.rules.unspoken.clone());
        if !ask.has_engine {
            if !loaded.rules.asks.is_empty() {
                notes.push("this engine has no way to the hosts of azci.json: every step is closed (azci update brings a newer one)".to_string());
            }
            return Ok((Keeper { vault, door: None, notes, strict, answers: false, waiting }, packed, names));
        }
        let answers = !ask.away && (!real || answer == Answer::GitHub);
        let provider: Option<Box<dyn Provider>> = match (ask.away, real) {
            (true, _) => Some(Box::new(Away)),
            (_, true) => None,
            _ => local(ask, &token, pull).map(|local| Box::new(local) as Box<dyn Provider>),
        };
        let classical: Vec<String> = loaded.rules.asks.iter().filter_map(|rule| if let Ask::Allow { host, classical: true } = rule { Some(host.clone()) } else { None }).collect();
        let about = json!({
            "repository": loaded.repository, "commit": ask.facts.field("sha"), "ref": ask.facts.field("ref"), "event": ask.facts.event_name(),
            "run": run_of_this(), "workflow": ask.workflow, "job": ask.job,
        });
        let mut own = if vault.is_empty() && loaded.rules.asks.is_empty() { Own::default() } else { Own::of(ask.root) };
        if pull {
            // the names of the packages came with the pull request
            own = Own { github: own.github, ..Own::default() };
        }
        let setup = Setup { rules: loaded.rules, vault: vault.clone(), own, provider, world: Box::new(Web::new(&classical)?), log: Some(Log::open(&ask.store.root, about)?), token };
        let door = Door::open("azci run", ask.seconds.saturating_add(3600), setup)?;
        Ok((Keeper { vault, door: Some(door), notes, strict, answers, waiting }, packed, names))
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
    pub fn let_in(&self, work: &Path, number: usize, label: &str, action: bool, names: &BTreeSet<String>) -> Result<Option<(Via, Pass)>, String> {
        let Some(door) = self.door.as_ref().filter(|_| !self.vault.is_sealed(names)) else { return Ok(None) };
        crate::step_place::stream_below(work, CERTIFICATE, &mut door.certificate().as_bytes(), 0o644)?;
        // a step that holds a value reaches GitHub, as it always did, and nothing else
        let pass = door.step(number, label, action, self.vault.holds(names))?;
        Ok(Some((Via { address: door.address().to_string(), word: pass.word.clone() }, pass)))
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
    use std::{io::Write, process::{Command, Stdio}};
    let child = Command::new("git").arg("-C").arg(root).args(["grep", "-F", "-q", "-f", "-"]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    let Ok(mut child) = child else { return false };
    let sent = child.stdin.take().is_some_and(|mut pipe| pipe.write_all(format!("{value}\n").as_bytes()).is_ok());
    child.wait().is_ok_and(|status| status.success()) && sent
}

/// The code of the run that this job belongs to.
fn run_of_this() -> Option<String> {
    Some(PathBuf::from(std::env::var_os("AZCI_CI_CODE_FILE")?).parent()?.file_name()?.to_str()?.to_string())
}

/// azci answers for GitHub, when the job has a repository there.
fn local(ask: &Opening<'_>, token: &str, pull: bool) -> Option<github_api::Local> {
    let repository = ask.facts.field("repository").filter(|name| name.split('/').filter(|part| !part.is_empty()).count() == 2 && name.matches('/').count() == 1)?.to_string();
    let (store, root) = (ask.store.clone(), ask.root.to_path_buf());
    let started = AtomicUsize::new(0);
    let depth = std::env::var(DEPTH).ok().and_then(|text| text.parse::<usize>().ok()).unwrap_or(0);
    let family = std::env::var(crate::ci_run::FAMILY).ok().filter(|name| !name.is_empty()).or_else(run_of_this);
    let dispatch = {
        let (store, root) = (store.clone(), root.clone());
        move |file: &str, reference: &str, inputs: &[(String, String)]| {
            if depth >= DEEPEST {
                return Err(format!("a run that was started by a run that was started by a run starts no other ({DEEPEST} at most)"));
            }
            if started.fetch_add(1, Ordering::AcqRel) >= MOST_STARTS {
                return Err(format!("a job starts at most {MOST_STARTS} runs"));
            }
            crate::ci_run::start_dispatch(&store, &root, file, reference, inputs, depth + 1, family.as_deref())
        }
    };
    let origin = crate::github::origin(ask.root);
    Some(github_api::Local { store, root, repository, origin, rights: ask.permissions.clone(), facts: ask.facts.clone(), token: token.to_string(), pull, dispatch: Box::new(dispatch) })
}

#[cfg(test)]
#[path = "door_guest_test.rs"]
mod tests;
