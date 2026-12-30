//! The serving machine: what a machine does that was started with `azci mesh serve`.
//!
//! It answers two protocols. On the one of the members (`link.rs`) nothing is said before the caller has proved that the signed list names him, and
//! every record asks the list again, so a machine that is taken out is refused from that moment on. On the other one (`stranger.rs`) a machine that is no
//! member may do two things: ask which network this is, and ask to join (`pair.rs`). A request to join is held until a person decides, never accepted by
//! itself, and it expires. Only the founder (the holder of the owner key) signs a change of the list; another member shows the request and can send it
//! to the founder (`ask`). Every request is one stream; a stream is capped in size, in number and in time.
//!
//! A job: the signed envelope is opened (see `signed.rs`), the files it lacks are pulled from the submitter over the SAME
//! link (the box opens streams to the submitter; the submitter gives only the hashes of this job), the executor
//! runs it, the log is streamed back while it runs, and the files it wrote are given back by hash. A job that is signed
//! `detach` goes on when the connection ends: the box says its code (`started`) and the submitter asks about it later, on
//! any link, with signed `control` messages (`status`, `attach` from a byte of the log, `cancel`). The box notes which
//! machine sent each job and answers those messages to that machine only.
//!
//! The commands `requests`, `accept`, `refuse` and `ask` run in other processes: the serving process mirrors each open
//! request into `requests/<name>.json` and looks every 400 ms for `requests/<name>.accept` (or `.refuse`, `.ask`) that a
//! command or the console wrote, so nothing listens on a local port for them.

use crate::file_worker::Worker;
use crate::fsio::write_private;
use std::{
    collections::HashSet,
    net::{IpAddr, SocketAddr},
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant, SystemTime},
};

use azlin_mesh::{
    answer::Answer as Row,
    door::{Begun as DoorBegun, Caller as DoorCaller, Door, Full},
    kept::Made,
    list::{News, Stand, MOST_BYTES},
    me::PROTOCOL,
    open, Id, Me, Member as Membership,
};
use iroh::{
    endpoint::{Connection, IncomingAddr, RecvStream, SendStream, VarInt},
    Endpoint,
};
use serde_json::{json, Value};
use tokio::sync::{oneshot, watch, Semaphore};

use crate::clock::{now_ms, now_s};
use crate::job::{Spec, Store};
use crate::mesh::listener::LetsIn;
use crate::native_sent;
use crate::refusal::{Fault, Refusal};
use crate::rights::{kinds_of, Applied, Kinds, Origin, Size};
use crate::step_look::{Digest, What};
use crate::textfmt::id12;

use super::{
    blobs::{self, BlobStore, Entry, Giving, Manifest, OfJob, Want},
    ci_net,
    client::{self, Caller, Target},
    exec::{Executor, Finished, Running},
    keys::{self, Identity, Owner},
    leave,
    limits::*,
    link::{Heard, Link, Question, Talk, BUSY, LEFT, NOT_A_MEMBER, NO_LIST},
    members::{self, Member, Network, Role, Took, View},
    pair::{self, Asking},
    parts::Parts,
    release,
    rights::{self, Offered},
    seal,
    signed::{self, Nonces, Senders},
    stranger::{self, Asks, Net, Tells},
    talk::{Ask, Begun, JobStatus, ListNews, Outputs, Said},
    util::{hex, s, unhex, Home},
};

/// How often the machine looks whether the list or the settings changed.
const SENDERS_POLL: Duration = Duration::from_secs(2);
/// The pause between two talks with the other machines, and the longest one of them takes.
const STEP_EVERY: Duration = Duration::from_secs(20);
const STEP_TIME: Duration = Duration::from_secs(15);
/// How long a member may take to fetch the files that its job wrote.
const FETCH_TIME: Duration = Duration::from_secs(1800);

/// The clock is looked at this often, and a machine whose last look is older than `SLEPT` was asleep: the clock goes on then, and its programs do not.
const LOOK_EVERY: Duration = Duration::from_secs(1);
const SLEPT_MS: u64 = 20_000;

/// Whether this machine slept. Its list is from before then, so it asks the others before it lets anybody in again, as at its start.
struct Awake {
    seen_ms: Mutex<u64>,
    /// How often it slept.
    sleeps: watch::Sender<u64>,
}

impl Awake {
    fn new() -> Awake {
        Awake { seen_ms: Mutex::new(now_ms()), sleeps: watch::Sender::new(0) }
    }

    /// One look at the clock: how often this machine slept until now.
    fn look(&self, now_ms: u64) -> u64 {
        let mut seen = locked(&self.seen_ms);
        if now_ms.saturating_sub(*seen) > SLEPT_MS {
            self.sleeps.send_modify(|sleeps| *sleeps += 1);
        }
        *seen = now_ms;
        *self.sleeps.borrow()
    }
}

/// The answer to a request to join: the signed list, or why not.
type Answer = Result<String, String>;

/// A request to join that waits for a person.
struct Request {
    /// What the commands call it: the machine's name.
    handle: String,
    asking: Asking,
    code: String,
    fp: String,
    /// The member that forwarded it (on the founder); `None` when the machine asked this one itself.
    relayed_by: Option<String>,
    deadline: Instant,
    asked_at: u64,
    expires_at: u64,
    /// The request was sent on to the founder.
    asked: bool,
    /// Where the machine that asked was seen, and the port it serves on: the members dial it there once it is in.
    seen: Option<SocketAddr>,
    reply: Option<oneshot::Sender<Answer>>,
}

/// Which request a decision is about.
#[derive(Clone, Copy)]
enum Which<'a> {
    /// The one whose code the person compared.
    Code(&'a str),
    /// The one of this machine.
    Machine(&'a Id),
    /// The one that has the name.
    Named,
}

impl Request {
    fn is_it(&self, which: Which<'_>) -> Result<(), String> {
        match which {
            Which::Code(given) if given.is_empty() || digits_of(given) != digits_of(&self.code) => Err(format!("the code differs from the one that {:?} shows; the request stays open", self.asking.about.name)),
            Which::Machine(id) if self.asking.joiner_id() != *id => Err(format!("the request to join from {:?} is one of another machine now", self.asking.about.name)),
            Which::Code(_) | Which::Machine(_) | Which::Named => Ok(()),
        }
    }
}

/// The link of a member.
pub struct Session {
    pub link: Link,
    /// The files that the member may have on this link: what its job wrote, or a release.
    pub giving: Arc<Giving>,
}

/// What a serving machine is made of.
pub struct Config {
    pub home: Home,
    pub identity: Identity,
    /// The owner key: `Some` on the founder.
    pub owner: Option<Owner>,
    pub name: String,
    pub exec: Arc<dyn Executor>,
    /// The job store of AzCI, for the tools of a job. `None` in the tests.
    pub store: Option<Store>,
    /// The disk maximum, in bytes.
    pub limit_bytes: u64,
    pub request_lifetime: Duration,
    pub quiet: bool,
}

/// The serving machine.
pub struct Server {
    pub home: Home,
    pub identity: Identity,
    pub name: String,
    pub exec: Arc<dyn Executor>,
    pub store: Option<Store>,
    pub blobs: BlobStore,
    pub limit_bytes: u64,
    pub request_lifetime: Duration,
    owner: Option<Owner>,
    requests: Mutex<Vec<Request>>,
    rate: Mutex<Vec<(String, Instant)>>,
    nonces: Mutex<Nonces>,
    senders: Mutex<Senders>,
    /// The list of the members. Every link asks it at every record.
    pub(super) network: Arc<Network>,
    /// The keys that prove who this machine is.
    me: Arc<Me>,
    endpoint: Mutex<Option<Endpoint>>,
    jobs: Arc<Semaphore>,
    /// The places of the native ones among them, one less: they leave one for the other jobs.
    native_jobs: Arc<Semaphore>,
    /// The places of the jobs of workflow runs, counted apart from the single jobs.
    ci_jobs: Arc<Semaphore>,
    ci_slots: usize,
    /// The one place of an answer about the sums of the jobs ([`super::stats_net`]).
    pub(super) sums: Semaphore,
    /// The keys that wait for the secrets of a job.
    seal_keys: Mutex<seal::Keys>,
    /// The places of members, and the places of strangers: the two kinds are counted apart.
    connections: Arc<Semaphore>,
    strangers: Arc<Semaphore>,
    /// The addresses that hold a stranger connection: one each.
    stranger_from: Mutex<HashSet<String>>,
    /// How long a stranger connection may sit idle with every stream closed before the box closes it.
    stranger_idle: Mutex<Duration>,
    /// Everything said on the console, newest last (capped); the tests read it.
    said: Mutex<Vec<String>>,
    /// What the last look at the list gave.
    lets_in: Mutex<LetsIn>,
    awake: Awake,
    pub quiet: bool,
}

/// What a job holds among the ones that run here at once.
struct Places {
    _job: tokio::sync::OwnedSemaphorePermit,
    _native: Option<tokio::sync::OwnedSemaphorePermit>,
}

/// A stranger connection of one address: the address is free for the next one when this is dropped.
struct StrangerSlot {
    server: Arc<Server>,
    from: String,
}

impl Drop for StrangerSlot {
    fn drop(&mut self) {
        locked(&self.server.stranger_from).remove(&self.from);
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Writes the decision of a person about the request `handle`: `verb` is `accept`, `refuse` or `ask`, `from` is `cli` (the
/// serving machine writes the outcome to `<handle>.result`), `window` (the same) or `console`. The folder's protocol is the one of
/// `azlin-mesh-requests`, which AzWorkspace uses too.
pub fn write_decision(home: &Home, handle: &str, verb: &str, from: &str, code: &str) -> Result<(), String> {
    azlin_mesh_requests::Requests::of_mesh(&home.dir).write_decision(handle, verb, from, code)
}

/// The digits of a code as typed: `123 456` and `123456` are the same code.
pub fn digits_of(code: &str) -> String {
    azlin_mesh_requests::digits_of(code)
}

impl Server {
    pub fn new(config: Config) -> Result<Arc<Server>, String> {
        let Config { home, identity, owner, name, exec, store, limit_bytes, request_lifetime, quiet } = config;
        let (network, view) = members::load(&home)?.ok_or_else(|| client::no_network(&home))?;
        if view.find(&identity.id()).is_none() {
            return Err(match &owner {
                // nobody takes this machine out: its own keys are gone
                Some(_) => format!("{}: {}", members::not_in_own_list(&home, &view.name), members::ANEW),
                None => "this machine is not in the list of members of its network: it was taken out, or its keys are other ones now; `azci leave`, then `azci join NAME`".to_string(),
            });
        }
        if owner.as_ref().is_some_and(|owner| owner.verify != view.owner) {
            return Err("the owner key of this machine is not the owner of the mesh in its list".to_string());
        }
        let network = Arc::new(network);
        let me = Arc::new(identity.me(&network)?);
        let blobs = BlobStore::open(home.blobs_dir())?;
        let nonces = Nonces::load(&home.nonces_file(), now_s());
        let senders = Senders::load(&home.senders_file());
        // requests of an earlier run are gone with it
        if let Ok(entries) = std::fs::read_dir(home.requests_dir()) {
            for entry in entries.flatten() {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        let server = Server {
            home,
            identity,
            name,
            exec,
            store,
            blobs,
            limit_bytes,
            request_lifetime,
            owner,
            requests: Mutex::new(Vec::new()),
            rate: Mutex::new(Vec::new()),
            nonces: Mutex::new(nonces),
            senders: Mutex::new(senders),
            network,
            me,
            endpoint: Mutex::new(None),
            jobs: Arc::new(Semaphore::new(MAX_JOBS)),
            native_jobs: Arc::new(Semaphore::new(MAX_JOBS - 1)),
            ci_jobs: Arc::new(Semaphore::new(crate::ci_box::slots())),
            ci_slots: crate::ci_box::slots(),
            sums: Semaphore::new(1),
            seal_keys: Mutex::new(seal::Keys::default()),
            connections: Arc::new(Semaphore::new(MAX_CONNECTIONS)),
            strangers: Arc::new(Semaphore::new(MAX_STRANGERS)),
            stranger_from: Mutex::new(HashSet::new()),
            stranger_idle: Mutex::new(Duration::from_secs(STRANGER_IDLE_S)),
            said: Mutex::new(Vec::new()),
            lets_in: Mutex::new(LetsIn::Members),
            awake: Awake::new(),
            quiet,
        };
        Ok(Arc::new(server))
    }

    /// Says a line on the console.
    pub fn say(&self, line: &str) {
        if !self.quiet {
            crate::say(line);
        }
        let mut said = locked(&self.said);
        if said.len() >= 1000 {
            said.remove(0);
        }
        said.push(line.to_string());
    }

    /// As if the machine had slept for a minute until now.
    #[cfg(test)]
    pub fn sleep_a_minute(&self) {
        *locked(&self.awake.seen_ms) = now_ms() - 60_000;
    }

    #[cfg(test)]
    pub fn said(&self) -> Vec<String> {
        locked(&self.said).clone()
    }

    /// Whether this machine holds the owner key.
    #[cfg(test)]
    pub fn is_founder(&self) -> bool {
        self.owner.is_some()
    }

    /// The list of members as it holds now: a change that another program of this machine made is in it.
    pub fn list(&self) -> Result<View, String> {
        self.network.now()
    }

    /// This machine as one that calls the others; `None` while it is not on the network.
    fn caller(&self) -> Option<Caller> {
        let endpoint = locked(&self.endpoint).clone()?;
        Some(self.caller_on(&endpoint))
    }

    pub(super) fn caller_on(&self, endpoint: &Endpoint) -> Caller {
        Caller::of(endpoint, &self.home, &self.identity, self.network.clone(), self.me.clone())
    }

    /// How long a stranger connection may sit idle with every stream closed (the tests make it short).
    #[cfg(test)]
    pub fn set_stranger_idle(&self, idle: Duration) {
        *locked(&self.stranger_idle) = idle;
    }

    /// Changes the list on the machine with the owner key: `change` is a function of [`Network`]. It waits for a change that another program makes, and
    /// signs, so it runs beside the runtime.
    pub async fn edit_list<T: Send + 'static>(self: &Arc<Self>, change: impl FnOnce(&Network, &Owner) -> Result<T, String> + Send + 'static) -> Result<T, String> {
        let me = self.clone();
        tokio::task::spawn_blocking(move || change(&me.network, me.owner.as_ref().ok_or("only the machine with the owner key changes the list of members")?)).await.map_err(s)?
    }

    fn founder_name(&self) -> String {
        self.list().ok().and_then(|view| view.founder().map(|founder| founder.name.clone())).unwrap_or_else(|| "the machine with the owner key".to_string())
    }

    // -------------------------------------------------------------------------------------------------------
    // the requests that wait for a person

    /// The open requests: handle, name, code, fingerprint.
    pub fn waiting(&self) -> Vec<(String, String, String, String)> {
        locked(&self.requests).iter().map(|r| (r.handle.clone(), r.asking.about.name.clone(), r.code.clone(), r.fp.clone())).collect()
    }

    fn mirror(&self, request: &Request) {
        let value = json!({
            "v": 1, "handle": request.handle, "name": request.asking.about.name, "id": request.asking.joiner_id().to_string(),
            "fp": request.fp, "code": request.code, "os": request.asking.about.os, "arch": request.asking.about.arch,
            "azci": request.asking.about.azci, "relayed_by": request.relayed_by, "founder": self.owner.is_some(),
            "founder_name": self.founder_name(), "asked": request.asked, "asked_at": request.asked_at, "expires": request.expires_at, "served_by": self.name,
        });
        let _ = std::fs::create_dir_all(self.home.requests_dir());
        if let Ok(bytes) = serde_json::to_vec_pretty(&value) {
            let _ = write_private(&self.home.requests_dir().join(format!("{}.json", request.handle)), &bytes);
        }
    }

    fn unmirror(&self, handle: &str) {
        let _ = std::fs::remove_file(self.home.requests_dir().join(format!("{handle}.json")));
    }

    /// Holds a request open. Refuses it, with the reason, over the caps.
    fn add_request(&self, asking: Asking, relayed_by: Option<String>, seen: Option<SocketAddr>, reply: Option<oneshot::Sender<Answer>>) -> Result<String, String> {
        // One that is in the list may ask again: it proved that the keys are its own, and it never heard that it was accepted. A person decides once more.
        let id = asking.joiner_id();
        let mut requests = locked(&self.requests);
        if requests.len() >= MAX_REQUESTS {
            return Err(format!("{MAX_REQUESTS} requests to join are open on this machine, which is the most; refuse one or wait for one to expire"));
        }
        if requests.iter().any(|r| r.asking.joiner_id() == id) {
            return Err("a request of this machine is open already".to_string());
        }
        let handle = asking.about.name.replace('.', "-");
        if requests.iter().any(|r| r.handle == handle) {
            return Err(format!("a request of a machine called {handle:?} is open; wait until it ends or is refused, or join under another name"));
        }
        let request = Request {
            handle: handle.clone(),
            code: asking.code(),
            fp: asking.fingerprint(),
            asking,
            relayed_by,
            deadline: Instant::now() + self.request_lifetime,
            asked_at: now_s(),
            expires_at: now_s() + self.request_lifetime.as_secs(),
            asked: false,
            seen,
            reply,
        };
        self.mirror(&request);
        requests.push(request);
        Ok(handle)
    }

    /// Takes a request out of the open ones.
    fn take(&self, handle: &str, which: Which<'_>) -> Result<Request, String> {
        let request = {
            let mut requests = locked(&self.requests);
            let at = requests.iter().position(|r| r.handle == handle).ok_or_else(|| format!("no request to join from {handle:?} is open"))?;
            requests[at].is_it(which)?;
            requests.remove(at)
        };
        self.unmirror(handle);
        Ok(request)
    }

    /// Ends the requests whose time is up; each joiner is told.
    pub fn expire(&self) {
        let now = Instant::now();
        let mut gone = Vec::new();
        {
            let mut requests = locked(&self.requests);
            let mut at = 0;
            while at < requests.len() {
                if requests[at].deadline <= now {
                    gone.push(requests.remove(at));
                } else {
                    at += 1;
                }
            }
        }
        for mut request in gone {
            self.unmirror(&request.handle);
            if let Some(reply) = request.reply.take() {
                let _ = reply.send(Err("nobody accepted it in time".to_string()));
            }
            self.say(&format!("the request to join of \"{}\" expired", request.asking.about.name));
        }
    }

    /// The serving machine stops: its open requests go with it, the joiners are told.
    pub fn shutdown(&self) {
        let gone: Vec<Request> = std::mem::take(&mut *locked(&self.requests));
        for mut request in gone {
            self.unmirror(&request.handle);
            if let Some(reply) = request.reply.take() {
                let _ = reply.send(Err("the machine stopped serving".to_string()));
            }
        }
    }

    fn announce(&self, handle: &str) {
        let Some((name, code, fp, os, arch, azci, relayed_by)) = locked(&self.requests).iter().find(|r| r.handle == handle).map(|r| {
            (r.asking.about.name.clone(), r.code.clone(), r.fp.clone(), r.asking.about.os.clone(), r.asking.about.arch.clone(), r.asking.about.azci.clone(), r.relayed_by.clone())
        }) else {
            return;
        };
        let via = relayed_by.map_or(String::new(), |member| format!(", forwarded by {member}"));
        self.say(&format!("machine \"{name}\" wants to join: code {code}, fingerprint {fp} ({os} {arch}, azci {azci}{via})"));
        if self.owner.is_some() {
            self.say(&format!("  compare the code and the fingerprint with the screen of \"{name}\", then, with the code that \"{name}\" shows:  azci node accept {handle} CODE   or   azci node refuse {handle}"));
        } else {
            let founder = self.founder_name();
            self.say(&format!("  only {founder}, which holds the owner key, accepts. Compare the screens, then:  azci node ask {handle} CODE  (sends it to {founder} with the same code and fingerprint)   or   azci node refuse {handle}"));
        }
    }

    /// A line the person typed at the console of the serving machine.
    pub fn console(&self, line: &str) {
        let mut words = line.split_whitespace();
        let Some(word) = words.next() else { return };
        let word = word.to_ascii_lowercase();
        let rest: Vec<&str> = words.collect();
        match (word.as_str(), rest.as_slice()) {
            ("accept" | "refuse" | "ask", [who, code @ ..]) if word == "refuse" || !code.is_empty() => {
                let handle = members::clean_name(who).replace('.', "-");
                if locked(&self.requests).iter().any(|r| r.handle == handle) {
                    if let Err(why) = write_decision(&self.home, &handle, &word, "console", &code.concat()) {
                        self.say(&why);
                    }
                } else {
                    self.say(&format!("no request to join from {who:?} is open"));
                }
            }
            ("requests", _) => {
                let open = self.waiting();
                if open.is_empty() {
                    self.say("no request to join is open");
                }
                for (handle, _, code, fp) in open {
                    self.say(&format!("{handle:<16} code {code}   fingerprint {fp}"));
                }
            }
            ("list" | "ls", _) => match self.list() {
                Ok(view) => {
                    for member in &view.members {
                        self.say(&format!("{:<20} {:<8} {}", member.name, member.role.word(), member.id));
                    }
                }
                Err(why) => self.say(&format!("the list of members: {why}")),
            },
            _ => self.say("type `accept NAME CODE`, `refuse NAME`, `ask NAME CODE` (a machine without the owner key), `requests`, `list` or `quit`"),
        }
    }

    /// One look at the decisions that commands and the console wrote, and at the requests whose time is up.
    pub fn poll(self: &Arc<Self>) {
        self.expire();
        let handles: Vec<String> = locked(&self.requests).iter().map(|r| r.handle.clone()).collect();
        let folder = azlin_mesh_requests::Requests::of_mesh(&self.home.dir);
        for handle in handles {
            while let Some((verb, from, given)) = folder.take_decision(&handle) {
                let me = self.clone();
                let handle = handle.clone();
                tokio::spawn(async move {
                    let outcome = match me.check_code(&handle, verb, &given) {
                        Ok(()) => me.decide_on(&handle, verb, Which::Code(&given)).await,
                        Err(why) => Err(why),
                    };
                    let line = match &outcome {
                        Ok(done) => done.clone(),
                        Err(why) => format!("{verb} {handle}: {why}"),
                    };
                    me.say(&line);
                    if matches!(from.trim(), "cli" | "window") {
                        let _ = azlin_mesh_requests::Requests::of_mesh(&me.home.dir).write_result(&handle, &outcome);
                    }
                });
            }
        }
    }

    /// Looks at the decisions until the task is dropped.
    pub async fn watch(self: Arc<Self>) {
        loop {
            self.poll();
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
    }

    /// Accept and ask need the code that the joiner shows: a name alone does not decide who joins.
    pub fn check_code(&self, handle: &str, verb: &str, given: &str) -> Result<(), String> {
        if verb == "refuse" {
            return Ok(());
        }
        let requests = locked(&self.requests);
        requests.iter().find(|r| r.handle == handle).ok_or_else(|| format!("no request to join from {handle:?} is open"))?.is_it(Which::Code(given))
    }

    /// Decides about whatever request has this name.
    #[cfg(test)]
    pub async fn decide(self: &Arc<Self>, handle: &str, verb: &str) -> Result<String, String> {
        self.decide_on(handle, verb, Which::Named).await
    }

    /// Does what the person decided about a request. The code is compared once more in the moment in which the request is taken: until then its time
    /// can end, and another machine can ask under the same name.
    async fn decide_on(self: &Arc<Self>, handle: &str, verb: &str, which: Which<'_>) -> Result<String, String> {
        match verb {
            "refuse" => {
                let mut request = self.take(handle, Which::Named)?;
                if let Some(reply) = request.reply.take() {
                    let _ = reply.send(Err(format!("refused at {}", self.name)));
                }
                Ok(format!("refused \"{}\"", request.asking.about.name))
            }
            "accept" => {
                if self.owner.is_none() {
                    return Err(format!("only {}, which holds the owner key, accepts; `azci node ask {handle}` sends the request to it", self.founder_name()));
                }
                let mut request = self.take(handle, which)?;
                let member = request.asking.member();
                match self.edit_list(move |network, owner| network.add(owner, &member).and_then(|(added, view)| Ok((added, view, network.text().ok_or("the list is gone")?)))).await {
                    Ok((added, view, list)) => {
                        if let Some(reply) = request.reply.take() {
                            // drop: a joiner that went away asks again
                            let _ = reply.send(Ok(list));
                        }
                        if let Some(why) = view.in_file.trouble() {
                            self.say(&format!("the new list of members is not safe on the disk: {why}"));
                        }
                        if let Some(at) = request.seen {
                            // drop: an address that is not kept is found on the local network again
                            let _ = match request.relayed_by {
                                None => client::note_seen(&self.home, &added.id_text(), at),
                                // another member says that it was there
                                Some(_) => client::remember(&self.home, &added.id_text(), &[at]),
                            };
                        }
                        self.spawn_push(vec![added.id]);
                        Ok(format!("accepted \"{}\"; the list of members is at epoch {}", added.name, view.serial))
                    }
                    Err(why) => {
                        if let Some(reply) = request.reply.take() {
                            let _ = reply.send(Err(format!("it could not be added: {why}")));
                        }
                        Err(why)
                    }
                }
            }
            "ask" => self.ask(handle, which).await,
            other => Err(format!("no decision called {other:?}")),
        }
    }

    /// A member that is not the founder sends the request to the founder: the same code and fingerprint, computed again there.
    async fn ask(self: &Arc<Self>, handle: &str, which: Which<'_>) -> Result<String, String> {
        if self.owner.is_some() {
            return Err("this machine holds the owner key: it accepts, it has nobody to ask".to_string());
        }
        let (asking, seen, left) = {
            let requests = locked(&self.requests);
            let request = requests.iter().find(|r| r.handle == handle).ok_or_else(|| format!("no request to join from {handle:?} is open"))?;
            request.is_it(which)?;
            if request.asked {
                return Err("the request was sent to the machine that holds the owner key already; its answer comes here".to_string());
            }
            (request.asking.clone(), request.seen, request.deadline.saturating_duration_since(Instant::now()))
        };
        if left.is_zero() {
            return Err("the request expired".to_string());
        }
        let founder = self.list()?.founder().cloned().ok_or("the list names no machine with the owner key")?;
        let caller = self.caller().ok_or("this machine is not on the network")?;
        let unreachable = |why: String| format!("{} (the machine that holds the owner key) is not reachable now ({why}); the request stays open until it expires, ask again when it is there", founder.name);
        let link = caller.call(&Target::of(&self.home, &founder)).await.map_err(|none| unreachable(none.to_string()))?;
        let mut talk = link.talk().await.map_err(|none| unreachable(none.to_string()))?;
        let relay = Ask::JoinRelay { ask: asking.to_json(), code: asking.code(), fp: asking.fingerprint(), hint: seen.map(|seen| seen.to_string()) };
        talk.put(&relay, &[]).await.map_err(|none| unreachable(none.to_string()))?;
        match talk.hear(Duration::from_secs(10)).await {
            Ok(Heard::Said(Said::RelaySeen { .. })) => {}
            Ok(Heard::Said(other)) => return Err(format!("the machine that holds the owner key refuses it: {}", other.instead_of("a receipt"))),
            Ok(Heard::Bytes(_) | Heard::End) => return Err("the machine that holds the owner key answered something other than a receipt".to_string()),
            Err(none) => return Err(unreachable(none.to_string())),
        }
        let joiner = asking.joiner_id();
        let reply = {
            let mut requests = locked(&self.requests);
            let request = requests.iter_mut().find(|r| r.asking.joiner_id() == joiner).ok_or("the request is gone")?;
            request.asked = true;
            self.mirror(request);
            request.reply.take()
        };
        let me = self.clone();
        let handle = handle.to_string();
        let founder_name = founder.name.clone();
        tokio::spawn(async move {
            let outcome: Answer = match talk.whole(MOST_BYTES, left).await {
                Ok((Said::RelayAccepted { hints }, list)) => {
                    String::from_utf8(list).map_err(s).and_then(|list| me.take_list(list, &joiner)).inspect(|_| me.take_hints_of(&hints))
                }
                Ok((other, _)) => Err(format!("refused by {founder_name}: {}", other.instead_of("its decision"))),
                Err(none) => Err(format!("the answer of the machine that holds the owner key did not come: {none}")),
            };
            link.close();
            match &outcome {
                Ok(_) => me.say(&format!("{founder_name}, which holds the owner key, accepted \"{handle}\"")),
                Err(why) => me.say(&format!("\"{handle}\": {why}")),
            }
            if let Some(reply) = reply {
                let _ = reply.send(outcome);
            }
            // drop: a request that ended in the meantime is gone already, and one of the same name from another machine stays
            let _ = me.take(&handle, Which::Machine(&joiner));
        });
        Ok(format!("sent \"{}\" to {}, which holds the owner key: it shows the same code and fingerprint; its answer comes here", asking.about.name, founder.name))
    }

    /// The list the founder signed, taken in if it is newer, handed on to the joiner if it has the joiner in it.
    fn take_list(&self, list: String, joiner: &Id) -> Answer {
        let Took { view, news } = self.network.offer(&list)?;
        if let Some(line) = client::news_line(&view, news) {
            self.say(&line);
        }
        if view.find(joiner).is_none() {
            return Err("the list of the machine that holds the owner key does not have this machine".to_string());
        }
        // the one that holds now: it may be newer than the answer
        Ok(self.network.text().unwrap_or(list))
    }

    /// Keeps the addresses a member told for the other members of the list this machine holds.
    fn take_hints_of(&self, given: &Value) {
        if let Ok(view) = self.list() {
            client::take_hints(&self.home, &view, &self.identity.id(), given);
        }
    }

    /// The addresses this machine holds for the members of its list, for a message to a member.
    fn hints_now(&self) -> Value {
        self.list().map_or(Value::Null, |view| client::hints_json(&self.home, &view, &self.identity.id()))
    }

    /// The address a machine that connected from `from` is dialed at: the port it said it serves on, else the port kept for it,
    /// else the port this machine serves on.
    fn dial_address(&self, id: &str, from: &str, said: Option<u16>) -> Option<SocketAddr> {
        let ip: IpAddr = from.parse().ok()?;
        let kept = client::hints_of(&self.home, id).first().map(SocketAddr::port);
        let own = || {
            let endpoint = locked(&self.endpoint).clone()?;
            endpoint.bound_sockets().iter().find(|socket| socket.is_ipv4() == ip.is_ipv4()).map(SocketAddr::port)
        };
        let port = said.filter(|port| *port != 0).or(kept).or_else(own)?;
        Some(SocketAddr::new(ip, port))
    }

    /// Hands the new list to the other members, in the background.
    fn spawn_push(self: &Arc<Self>, skip: Vec<Id>) {
        let me = self.clone();
        tokio::spawn(async move {
            let Some(caller) = me.caller() else { return };
            let answers = match caller.push_list(&skip).await {
                Ok(answers) => answers,
                Err(why) => return me.say(&format!("the new list was handed to nobody: {why}")),
            };
            for (name, answer) in answers.rows() {
                match answer {
                    Row::Done(ListNews::LostChange) => me.say(&format!("{name} took the new list, and it had one with another change that was made at the same time: look at the members")),
                    Row::Done(ListNews::NewerNotKnown) => me.say(&format!("{name} took the new list, and the one it had is too old to say whether a change is lost: look at the members")),
                    Row::Done(ListNews::Same | ListNews::Newer | ListNews::Removal | ListNews::Conflict | ListNews::NotKnown) => {}
                    Row::Partly { .. } | Row::Refused(_) | Row::Failed(_) | Row::NotAsked(_) | Row::NoAnswer { .. } | Row::NotKnown(_) => {
                        me.say(&format!("the new list and {name}: {}. It gets it when it next talks to a machine that has it", answer.trouble().unwrap_or_default()));
                    }
                }
            }
        });
    }

    /// Whether one more request to join may come from `from`.
    fn allow_join(&self, from: &str) -> Result<(), String> {
        let mut rate = locked(&self.rate);
        let now = Instant::now();
        rate.retain(|(_, at)| now.duration_since(*at) < Duration::from_secs(60));
        if rate.len() >= JOIN_PER_MINUTE {
            return Err(format!("this machine took {JOIN_PER_MINUTE} requests to join in the last minute, which is the most; try again later"));
        }
        if rate.iter().filter(|(address, _)| address == from).count() >= JOIN_PER_ADDRESS {
            return Err(format!("{JOIN_PER_ADDRESS} requests to join from one address in a minute is the most; try again later"));
        }
        rate.push((from.to_string(), now));
        Ok(())
    }

    // -------------------------------------------------------------------------------------------------------
    // the network

    /// Accepts connections until the endpoint is closed, or a part of the listener has a fault. Says which.
    pub async fn run(self: Arc<Self>, endpoint: Endpoint) -> String {
        *locked(&self.endpoint) = Some(endpoint.clone());
        self.take_up_again();
        let mut parts = Parts::default();
        parts.start("the machines that may send jobs", self.clone().watch_senders());
        parts.start("the sleep of this machine", self.clone().watch_sleep());
        let mut asked = self.awake.look(now_ms());
        // a machine that was off may have missed that another one was taken out, so it asks before it answers anybody
        let door = Door::new(vec![self.ask_first(&endpoint).await]);
        loop {
            let incoming = tokio::select! {
                incoming = endpoint.accept() => match incoming {
                    Some(incoming) => incoming,
                    None => return "its connection to the network was closed".to_string(),
                },
                fault = parts.fault() => return fault,
            };
            // and so may one that slept
            let mut slept = self.awake.sleeps.subscribe();
            self.awake.look(now_ms());
            // what was counted until here; a sleep during the question below ends this link too
            let sleeps = *slept.borrow_and_update();
            if sleeps != asked {
                self.say("this machine slept: it asks the other machines for a newer list of members before it lets anybody in");
                door.add(self.ask_first(&endpoint).await);
                asked = sleeps;
            }
            let at = match incoming.remote_addr() {
                IncomingAddr::Ip(address) => Some(address.ip()),
                _ => None,
            };
            let from = at.map_or("relay".to_string(), |ip| ip.to_string());
            // Anybody can write the address of a member into his first packet. So an address counts only when somebody has answered there, and all others share
            // the places of the strangers. When these are taken, whoever comes has to answer first: then a member gets a place of his own.
            let is_certain = incoming.remote_addr_validated();
            let caller = at.filter(|_| is_certain).map_or(DoorCaller::NotKnown, DoorCaller::At);
            // a connection on its way up takes a place at the door until it has proved who it is: whether it comes from a member is known then, and the places
            // of the members are taken then
            let place = match door.enter(caller) {
                Ok(place) => place,
                Err(Full::ThisAddress | Full::Strangers | Full::All) if at.is_some() && !is_certain => {
                    // drop: it fails only for an address that is certain already
                    let _ = incoming.retry();
                    continue;
                }
                Err(Full::ThisAddress | Full::Strangers | Full::All) => {
                    incoming.refuse();
                    continue;
                }
            };
            let me = self.clone();
            tokio::spawn(async move {
                let conn = match tokio::time::timeout_at(place.deadline().into(), async { incoming.await }).await {
                    Ok(Ok(conn)) => conn,
                    Ok(Err(why)) => return me.say(&format!("a connection did not come up: {why}")),
                    Err(_) => return me.say(&format!("a connection from {from} did not come up in time")),
                };
                if conn.alpn() != PROTOCOL {
                    // the endpoint answers two protocols: this is the other one
                    drop(place);
                    return me.strangers_connection(conn, from).await;
                }
                match Link::answer(conn, &me.me, place).await {
                    Ok(link) => me.member_link(link, from, slept).await,
                    Err(why) => me.say(&format!("refused a connection from {from}: {why}")),
                }
            });
        }
    }

    /// Asks every other machine for a newer list, for a few seconds at most. The list has no addresses, so the door knows the members by where they were seen.
    async fn ask_first(&self, endpoint: &Endpoint) -> DoorBegun {
        let before = self.list().map(|view| view.serial);
        let (caller, home) = (self.caller_on(endpoint), self.home.clone());
        let begun = open::begin(self.network.kept(), self.me.id(), move |server, words| {
            let (caller, target) = (caller.clone(), Target::of(&caller.home, &Member::read(server)));
            async move { caller.ask_mesh(&target, &words).await }
        })
        .await;
        match self.list() {
            Ok(view) if before != Ok(view.serial) => self.say(&format!("the list of members is at version {} now", view.serial)),
            Ok(view) if begun.asked > 0 && begun.answered == 0 => {
                self.say(&format!("no other machine answers now: this one goes by its own list of members, version {}, until one does", view.serial));
            }
            Ok(_) => {}
            Err(why) => self.say(&why),
        }
        let network = self.network.clone();
        let is_member = move |id: &Id| network.member(&network.name, id) == Membership::Yes;
        let server_at = move |ip| client::seen_at(&home, ip).into_iter().find(&is_member);
        DoorBegun::by_itself(&self.network.name, self.network.kept().members(), Arc::new(server_at), begun.asked, begun.answered)
    }

    /// Whether this listener lets the members in now. Without a list that it can read it lets nobody in, and says so once: that is so when somebody made
    /// another network on this machine while the listener ran, and it ends with a start of the listener.
    pub fn lets_in(&self) -> LetsIn {
        let now = match self.list() {
            Ok(_) => LetsIn::Members,
            Err(why) => LetsIn::Nobody(why),
        };
        let before = std::mem::replace(&mut *locked(&self.lets_in), now.clone());
        if before != now {
            match &now {
                LetsIn::Nobody(why) => self.say(&format!("this machine lets nobody in now: {why}")),
                LetsIn::Members => self.say("this machine lets the members of its network in again"),
            }
        }
        now
    }

    /// The workflow jobs that an earlier process of this listener started and that still run hold their places again.
    fn take_up_again(self: &Arc<Self>) {
        let Some(store) = &self.store else { return };
        for job in crate::ci_box::going(store) {
            let (Ok(permit), Some(running)) = (self.ci_jobs.clone().try_acquire_owned(), self.exec.open(&job.code.text())) else { continue };
            let me = self.clone();
            tokio::spawn(async move { me.watch_alone(running, Places { _job: permit, _native: None }).await });
        }
    }

    /// Looks at the clock again and again, so that a sleep of the machine is seen, and the links from before it end.
    async fn watch_sleep(self: Arc<Self>) {
        loop {
            self.awake.look(now_ms());
            tokio::time::sleep(LOOK_EVERY).await;
        }
    }

    /// The questions of a member, until its link ends. A sleep of this machine since the member called (`slept`) ends it: the member may be out by now, and
    /// one that is still in calls again.
    async fn member_link(self: Arc<Self>, link: Link, from: String, mut slept: watch::Receiver<u64>) {
        let id = link.peer().to_string();
        let Ok(_place) = self.connections.clone().try_acquire_owned() else {
            link.conn.close(VarInt::from_u32(BUSY), b"busy");
            return;
        };
        // over a relay there is no address of the machine itself
        if let Some(seen) = self.dial_address(&id, &from, None) {
            // drop: an address that is not kept is found on the local network again
            let _ = client::note_seen(&self.home, &id, seen);
        }
        let session = Arc::new(Session { giving: Giving::new(link.network(), *link.peer(), &self.blobs), link });
        let streams = Arc::new(Semaphore::new(MAX_STREAMS));
        loop {
            let talk = tokio::select! {
                // an error says that the server is gone, and its links with it
                _ = slept.changed() => break session.link.close(),
                talk = session.link.next() => talk,
            };
            let Ok(talk) = talk else { break };
            self.awake.look(now_ms());
            if slept.has_changed().unwrap_or(true) {
                break session.link.close();
            }
            let Ok(permit) = streams.clone().try_acquire_owned() else { continue };
            let (me, session) = (self.clone(), session.clone());
            tokio::spawn(async move {
                let _permit = permit;
                me.stream(session, talk).await;
            });
        }
    }

    async fn stream(self: Arc<Self>, session: Arc<Session>, mut talk: Talk) {
        let peer = id12(&session.link.peer().to_string()).to_string();
        let question = talk.question(MAX_CONTROL, Duration::from_secs(30)).await;
        // the member as the list has it at this stream: its role may be another one since the link was made
        let member = match self.list().map(|view| view.find(session.link.peer()).cloned()) {
            Ok(Some(member)) => member,
            Ok(None) => {
                self.say(&format!("closed the connection of {peer}: its machine was taken out of the list"));
                session.link.conn.close(VarInt::from_u32(NOT_A_MEMBER), b"taken out of the list");
                return;
            }
            Err(why) => {
                self.say(&format!("closed the connection of {peer}: {why}"));
                session.link.conn.close(VarInt::from_u32(NO_LIST), b"no list");
                return;
            }
        };
        let result = match question {
            // a stream that breaks off in its question has nobody who waits for an answer
            Err(_) => return,
            Ok(Question::Mesh(words)) => match self.answer_list(&member, words.clone()).await {
                Ok(Some((first, body))) => talk.reply_mesh(first, &body).await.map_err(s),
                Ok(None) => session.giving.pieces(*session.link.peer(), &mut talk, words).await,
                Err(why) => Err(why),
            },
            Ok(Question::Ask(ask, body)) => self.answer(&session, &member, &mut talk, ask, body).await,
        };
        if let Err(why) = result {
            self.say(&format!("a request from {} failed: {why}", member.name));
            // drop: a member that is gone does not read why either
            let _ = talk.reply(&Said::Refused { why }, &[]).await;
        }
        talk.read_by_the_other(Duration::from_secs(60)).await;
    }

    /// The answer to a question about the list, and `None` for a question about something else. The question may bring a list that this machine does not know.
    async fn answer_list(&self, member: &Member, words: Vec<u8>) -> Result<Option<(&'static str, Vec<u8>)>, String> {
        let (kept, from) = (self.network.kept().clone(), member.id);
        let before = kept.held().known().map(|known| known.stand());
        // it reads the disk and checks signatures
        let answer = tokio::task::spawn_blocking(move || kept.answer(&from, &words)).await.map_err(s)?;
        let now = self.network.kept().held().known().map(|known| known.stand());
        if before != now {
            let view = self.list()?;
            let news = match self.network.kept().made() {
                // no newer one, and it says more: somebody else is out
                _ if before.is_some_and(|stand| stand.serial == view.serial) => News::Removal,
                Made::LostChange { .. } => News::LostChange,
                Made::NotKnown { .. } => News::NewerNotKnown,
                Made::FromTheLast => News::Newer,
            };
            if let Some(line) = client::news_line(&view, news) {
                self.say(&format!("{line} (from {})", member.name));
            }
        }
        Ok(answer)
    }

    async fn answer(self: &Arc<Self>, session: &Session, member: &Member, talk: &mut Talk, ask: Ask, body: Vec<u8>) -> Result<(), String> {
        match ask {
            Ask::Ping { keys } => self.ping_stream(member, talk, &keys).await,
            Ask::ListPush { hints, rights } => self.list_push_stream(member, talk, &hints, &rights, body).await,
            Ask::Rights => talk.reply(&Said::Rights { rights: rights::envelope(&self.home) }, &[]).await.map_err(s),
            Ask::RightsPush { rights } => self.rights_push_stream(member, talk, &rights).await,
            Ask::Release { target } => self.release_stream(session, talk, &target).await,
            Ask::JoinRelay { ask, code, fp, hint } => self.relay_stream(session, member, talk, (&ask, &code, &fp), hint).await,
            Ask::Leave { leave, keys } => self.leave_stream(session, member, &leave, &keys).await,
            Ask::Stats { ask } => super::stats_net::answer(self, &member.id_text(), talk, &ask).await,
            Ask::Alert => super::alert_net::answer(self, member.id, talk, body).await,
            Ask::SealKey { n } => {
                // a member that wants to send a job with secrets gets a key for them, made for that one job and signed
                self.takes_from(&member.id_text())?;
                let answer = locked(&self.seal_keys).offer(&self.identity, &member.id_text(), &n)?;
                talk.reply(&answer, &[]).await.map_err(s)
            }
            Ask::Job { keys, envelope } => self.job_stream(session, member, talk, &keys, envelope, &body).await,
            Ask::Control { req, keys } => self.control_stream(session, member, talk, &req, &keys).await,
            Ask::Files => session.giving.give(talk, &body).await,
            Ask::Sizes => session.giving.say_sizes(talk, &body).await,
            Ask::Fetched => Err("nothing was fetched on this stream".to_string()),
            Ask::NotKnown => talk.reply(&Said::NotUnderstood, &[]).await.map_err(s),
        }
    }

    // -------------------------------------------------------------------------------------------------------
    // machines that are no members

    /// A machine on the protocol for the ones that are no member. However many of them there are, the places of the members are left alone.
    async fn strangers_connection(self: Arc<Self>, conn: Connection, from: String) {
        // the ones that come over a relay share the address of the relay: each is counted by the id of its endpoint
        let from = if from == "relay" { format!("relay:{}", conn.remote_id()) } else { from };
        let place = self.strangers.clone().try_acquire_owned().ok();
        let slot = place.as_ref().and_then(|_| locked(&self.stranger_from).insert(from.clone()).then(|| StrangerSlot { server: self.clone(), from: from.clone() }));
        if place.is_none() || slot.is_none() {
            conn.close(VarInt::from_u32(BUSY), b"busy");
            return;
        }
        let idle = *locked(&self.stranger_idle);
        let streams = Arc::new(Semaphore::new(MAX_STREAMS));
        loop {
            let (send, recv) = match tokio::time::timeout(idle, conn.accept_bi()).await {
                Ok(Ok(stream)) => stream,
                Ok(Err(_)) => break,
                // a stranger whose request still waits for a person has a stream open: the connection stays
                Err(_) if streams.available_permits() < MAX_STREAMS => continue,
                Err(_) => {
                    self.say(&format!("closed a connection from {from} that sat idle for {} seconds", idle.as_secs()));
                    conn.close(VarInt::from_u32(BUSY), b"idle");
                    break;
                }
            };
            let Ok(permit) = streams.clone().try_acquire_owned() else { continue };
            let (me, conn, from) = (self.clone(), conn.clone(), from.clone());
            tokio::spawn(async move {
                let _permit = permit;
                me.strangers_stream(&conn, &from, send, recv).await;
            });
        }
    }

    async fn strangers_stream(&self, conn: &Connection, from: &str, mut send: SendStream, mut recv: RecvStream) {
        let asked = match tokio::time::timeout(Duration::from_secs(30), stranger::receive(&mut recv, stranger::MOST_ASKED)).await {
            Ok(Ok(asked)) => asked,
            Ok(Err(_)) | Err(_) => return,
        };
        let answer = match asked {
            Asks::About => self.about(),
            Asks::Join { about, keys, commit, net, listen } => {
                let hello = Hello { about: pair::About::from_json(&about), keys, commit, net, listen };
                self.join_stream(conn, from, &mut send, &mut recv, hello).await
            }
            Asks::Reveal { .. } | Asks::NotKnown => Err("this machine does not know what is asked".to_string()),
        };
        // drop: a machine that is gone does not read the answer
        let _ = stranger::send(&mut send, &answer.unwrap_or_else(|why| Tells::Refused { why })).await;
        let _ = send.finish();
        let _ = tokio::time::timeout(Duration::from_secs(60), send.stopped()).await;
    }

    /// What a machine that thinks of joining is told: the name and the short id of the network and how many machines are in
    /// it.
    fn about(&self) -> Result<Tells, String> {
        let view = self.list()?;
        Ok(Tells::About { net: Net { id: view.short_id(), name: view.name }, members: view.members.len(), machine: self.name.clone(), id: self.identity.id_text() })
    }

    // -------------------------------------------------------------------------------------------------------
    // the questions of members

    /// A member leaves the network: the machine that holds the owner key takes it out of the list and hands the new list to the others.
    async fn leave_stream(self: &Arc<Self>, session: &Session, member: &Member, envelope: &Value, keys_hex: &str) -> Result<(), String> {
        if self.owner.is_none() {
            return Err("only the machine that holds the owner key takes a machine out of the list: send the message to that machine".to_string());
        }
        leave::open(envelope, member, &keys::keys_of_id(&member.id, keys_hex)?, &self.list()?.id(), now_s())?;
        let id = member.id_text();
        let (gone, view) = self.edit_list(move |network, owner| network.remove(owner, &id)).await?;
        self.say(&format!("{} left the network; the list of members is at epoch {}", gone.name, view.serial));
        self.spawn_push(vec![gone.id]);
        session.link.conn.close(VarInt::from_u32(LEFT), b"left");
        Ok(())
    }

    async fn ping_stream(&self, member: &Member, talk: &mut Talk, keys_hex: &str) -> Result<(), String> {
        let view = self.list()?;
        members::learn(&self.home, &view, &member.id, keys_hex)?;
        let mut rights = rights::pong_part(&self.home, &self.identity.id_text());
        rights["refuses"] = self.takes_from(&member.id_text()).err().map_or(Value::Null, |refusal| refusal.to_json());
        let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
        let free_mb = super::super::settings::disk_free_kb(&self.home.dir).map_or(0, |kb| kb / 1024);
        let running = MAX_JOBS - self.jobs.available_permits().min(MAX_JOBS);
        let full = if running >= MAX_JOBS { format!("it runs {running} jobs already") } else { String::new() };
        let releases = release::summary(&self.home, &view.owner);
        let kvm = crate::kvm::probe();
        let about = json!({
            "name": self.name, "os": std::env::consts::OS, "arch": std::env::consts::ARCH,
            "cores": cores, "free_mb": free_mb, "disk_max_mb": self.limit_bytes >> 20,
            "jobs": running, "full": full, "azci": env!("CARGO_PKG_VERSION"), "epoch": view.serial, "founder": self.owner.is_some(),
            "target": release::target(), "releases": releases, "kvm": kvm.usable, "kvm_why": kvm.why, "emulators": crate::processor::emulators(), "hints": self.hints_now(), "rights": rights,
            "ci": ci_net::pong_part(self.store.as_ref(), self.ci_slots, self.ci_slots - self.ci_jobs.available_permits().min(self.ci_slots)),
        });
        talk.reply(&Said::Pong { keys: self.identity.keys_hex(), about }, &[]).await.map_err(s)
    }

    /// A member asks for the record of the release for its target. It is answered with the record this machine holds (or null), and
    /// the file of that release is given on this link from then on.
    async fn release_stream(&self, session: &Session, talk: &mut Talk, target: &str) -> Result<(), String> {
        if !release::valid_target(target) {
            return Err(format!("{target:?} is not the name of a kind of machine"));
        }
        let held = match release::load(&self.home, &self.list()?.owner, target) {
            Ok(held) => held,
            Err(why) => {
                self.say(&format!("a record of a release that does not check is not handed on: {why}"));
                None
            }
        };
        let record = match held {
            Some((envelope, found)) if release::blob_file(&self.home, &found.id).is_file() => {
                session.giving.allow(found.id.clone(), release::blob_file(&self.home, &found.id));
                envelope
            }
            Some(_) | None => Value::Null,
        };
        talk.reply(&Said::Release { record }, &[]).await.map_err(s)
    }

    // -------------------------------------------------------------------------------------------------------
    // what the owner of the network decided for this machine

    /// The settings as they hold now. They are read at every question: what the owner took away is away at the next job.
    fn applied(&self) -> Result<Applied, Refusal> {
        rights::applied(&self.home, &self.identity.id_text())?.ok_or(Refusal::Unreadable(Fault::NoNetwork))
    }

    fn takes_from(&self, sender: &str) -> Result<(), Refusal> {
        self.applied()?.takes_from(Origin::Member(sender))
    }

    /// Whether the job runs here, as far as its command tells. What a job of a workflow is stands in its files, so the runner asks again
    /// when they are here (`ci_box.rs`).
    fn takes(&self, sender: &str, command: &str) -> Result<(), Refusal> {
        let (applied, origin) = (self.applied()?, Origin::Member(sender));
        applied.takes_from(origin)?;
        if native_sent::is_ask(command) {
            let ask = native_sent::Ask::parse(command).map_err(Refusal::Unjudged)?;
            return ask.may_run(&applied, rights::native_of_members(&self.home)?, sender, &|repository| super::approved::find_at(&self.home, &|| Ok(self.home.clone()), repository));
        }
        if crate::ci_ask::is_ask(command) {
            applied.takes(&Kinds::default(), origin, Size::here())?;
            return applied.may_see_all(crate::ci_ask::Ask::parse(command).map_err(Refusal::Unjudged)?.secrets.iter().map(String::as_str));
        }
        applied.takes(&kinds_of(command), origin, Size::here())
    }

    /// Whether a job here may have every secret of `pack`. One that the job of a workflow does not name does not come in beside the others.
    fn may_have(&self, command: &str, pack: &[u8]) -> Result<(), Refusal> {
        let values = crate::secrets::unpack(pack).map_err(Refusal::Unjudged)?;
        if native_sent::is_ask(command) && !values.is_empty() {
            return Err(Refusal::NativeBrings { what: crate::refusal::Brings::Secrets });
        }
        self.applied()?.may_see_all(values.keys().map(String::as_str))?;
        if crate::ci_ask::is_ask(command) {
            let told = crate::ci_ask::Ask::parse(command).map_err(Refusal::Unjudged)?.secrets;
            if let Some(name) = values.keys().find(|name| !told.contains(name)) {
                return Err(Refusal::Unnamed { name: name.clone() });
            }
        }
        Ok(())
    }

    /// Stops a job whose end nobody waits for.
    fn stop(&self, running: &mut dyn Running) {
        if let Err(fault) = running.cancel() {
            self.say(&format!("job {} was not told to stop: {fault}", running.code()));
        }
    }

    fn member_still(&self, id: &Id) -> Result<(), Refusal> {
        let view = self.list().map_err(|why| Refusal::Unreadable(Fault::System(why)))?;
        view.find(id).map(|_| ()).ok_or(Refusal::NoMember)
    }

    /// Ends the jobs that go on for a sender that may send none any more: it left the network, or the settings took it away. A job of a
    /// member that may still send goes on, also when its kind is off by now. The codes of the ended ones; an error when the settings cannot
    /// be read, which ends only the jobs of machines that left.
    pub fn end_unwelcome(&self) -> Result<Vec<String>, Refusal> {
        let applied = self.applied();
        let (mut ended, mut goes_on) = (Vec::new(), None);
        // out of the lock before a job is ended
        let senders = locked(&self.senders).all().map_err(|why| Refusal::Unreadable(Fault::System(why)))?;
        for (code, sender) in senders {
            let member = || Id::parse(&sender).map_or(Err(Refusal::NoMember), |id| self.member_still(&id));
            let may_send = || applied.as_ref().map_or(Ok(()), |applied| applied.takes_from(Origin::Member(&sender)));
            let why = match member().and_then(|()| may_send()) {
                Ok(()) | Err(Refusal::Unreadable(_)) => continue,
                Err(why) => why,
            };
            let Some(mut running) = self.exec.open(&code) else { continue };
            if running.finished().is_none() {
                match running.cancel() {
                    Ok(()) => {
                        self.say(&format!("job {code} ends: {why}"));
                        ended.push(code);
                    }
                    Err(fault) => goes_on = Some(fault),
                }
            }
        }
        // whoever asked looks again after an error
        match goes_on {
            Some(fault) => Err(Refusal::Unreadable(fault)),
            None => applied.map(|_| ended),
        }
    }

    /// What tells that the list or the settings changed. The list is asked and not its file: a newer one that could not be stored holds as well.
    fn settings_key(&self) -> (Option<Stand>, Option<(u64, Option<SystemTime>)>) {
        let list = self.network.kept().held().known().map(|known| known.stand());
        (list, std::fs::metadata(self.home.rights_file()).ok().map(|meta| (meta.len(), meta.modified().ok())))
    }

    /// Ends the jobs of a sender that went out, soon after the list or the settings changed, whichever program wrote them.
    async fn watch_senders(self: Arc<Self>) {
        let mut seen = None;
        loop {
            let key = self.settings_key();
            if seen != Some(key) {
                let me = self.clone();
                // settings that cannot be read now are looked at again
                if let Ok(Ok(_)) = tokio::task::spawn_blocking(move || me.end_unwelcome()).await {
                    seen = Some(key);
                }
            }
            tokio::time::sleep(SENDERS_POLL).await;
        }
    }

    /// Talks to every other machine again and again, so that a change of the list or of the settings is everywhere within a minute.
    pub async fn keep_in_step(self: Arc<Self>, endpoint: Endpoint) {
        let caller = self.caller_on(&endpoint);
        let mut open: std::collections::HashMap<Id, Link> = std::collections::HashMap::new();
        loop {
            let view = match self.lets_in() {
                LetsIn::Members => self.list().ok(),
                LetsIn::Nobody(_) => None,
            };
            let asked = view.iter().flat_map(|view| view.others(self.me.id())).map(|member| {
                let (me, caller, kept, target) = (self.clone(), caller.clone(), open.remove(&member.id), Target::of(&self.home, member));
                tokio::spawn(async move {
                    let asking = async {
                        let link = match kept {
                            Some(link) if !link.is_due() => link,
                            Some(_) | None => caller.call(&target).await?,
                        };
                        let pong = caller.ping(&link).await?;
                        if let Some(line) = caller.sync(&link, &pong).await {
                            me.say(&format!("{}: {line}", target.name));
                        }
                        Ok::<_, String>(link)
                    };
                    // a machine that is off is no news
                    let link = tokio::time::timeout(STEP_TIME, asking).await.ok().and_then(Result::ok);
                    (target.member, link)
                })
            });
            for asking in asked.collect::<Vec<_>>() {
                if let Ok((id, Some(link))) = asking.await {
                    open.insert(id, link);
                }
            }
            tokio::time::sleep(STEP_EVERY).await;
        }
    }

    /// Settings that a member handed over. They are kept only if the owner signed them for this network with a higher number.
    fn take_rights(&self, member: &Member, envelope: &Value) -> Result<Offered, Fault> {
        let from = &member.name;
        let offered = rights::offer(&self.home, envelope, from);
        match &offered {
            Ok(Offered::Taken(epoch)) => self.say(&format!("this machine follows version {epoch} of its settings now (from {from})")),
            Ok(Offered::Held(_)) => {}
            Err(why) => self.say(&format!("settings from {from} were refused: {why}")),
        }
        offered
    }

    async fn rights_push_stream(&self, member: &Member, talk: &mut Talk, envelope: &Value) -> Result<(), String> {
        let said = match self.take_rights(member, envelope) {
            Ok(Offered::Taken(epoch)) => Said::RightsTaken { epoch, news: ListNews::Newer },
            Ok(Offered::Held(epoch)) => Said::RightsTaken { epoch, news: ListNews::Same },
            Err(why) => Said::RightsRefused { fault: why.to_json() },
        };
        talk.reply(&said, &[]).await.map_err(s)
    }

    /// A member hands over a list. It is kept only if the owner signed it and it is newer than this machine's.
    async fn list_push_stream(&self, member: &Member, talk: &mut Talk, hints: &Value, rights: &Value, list: Vec<u8>) -> Result<(), String> {
        let from = &member.name;
        let said = match String::from_utf8(list).map_err(s).and_then(|list| self.network.offer(&list)) {
            Ok(Took { view, news }) => {
                if let Some(line) = client::news_line(&view, news) {
                    self.say(&format!("{line} (from {from})"));
                }
                let news = match news {
                    News::Same => ListNews::Same,
                    News::Newer => ListNews::Newer,
                    News::LostChange => ListNews::LostChange,
                    News::NewerNotKnown => ListNews::NewerNotKnown,
                    News::Removal => ListNews::Removal,
                    News::Conflict { .. } => ListNews::Conflict,
                };
                client::take_hints(&self.home, &view, &self.identity.id(), hints);
                // the list says from which number on this machine has to have the settings: they come with it
                if !rights.is_null() {
                    // drop: a refusal is noted for azci status, and the list that came with them stays
                    let _ = self.take_rights(member, rights);
                }
                Said::ListTaken { serial: view.serial, news }
            }
            Err(why) => {
                self.say(&format!("a list from {from} was refused: {why}"));
                Said::Refused { why }
            }
        };
        talk.reply(&said, &[]).await.map_err(s)
    }

    // -------------------------------------------------------------------------------------------------------
    // joining

    /// A machine asks to join. It is held until a person decides.
    async fn join_stream(&self, conn: &Connection, from: &str, send: &mut SendStream, recv: &mut RecvStream, hello: Hello) -> Result<Tells, String> {
        if let Err(why) = self.allow_join(from) {
            self.say(&format!("refused a request to join from {from}: {why}"));
            return Err(why);
        }
        if let Some(asked) = &hello.net {
            let view = self.list()?;
            if view.name != asked.name || view.short_id() != asked.id {
                return Err(format!("this machine is in {} (id {}), not in {} (id {})", view.name, view.short_id(), asked.name, asked.id));
            }
        }
        let keys = keys::verify_keys_of(&hello.keys)?;
        let commit = unhex(&hello.commit, 64)?;
        let nonce_m = pair::nonce()?;
        stranger::send(send, &Tells::Nonce { nonce: hex(&nonce_m), machine: self.name.clone(), id: self.identity.id_text() }).await?;
        let (nonce, sig) = match tokio::time::timeout(Duration::from_secs(30), stranger::receive(recv, stranger::MOST_ASKED)).await {
            Ok(Ok(Asks::Reveal { nonce, sig })) => (nonce, sig),
            Ok(Ok(Asks::About | Asks::Join { .. } | Asks::NotKnown)) => return Err("the nonce did not come".to_string()),
            Ok(Err(why)) => return Err(why),
            Err(_) => return Err("the nonce did not come within 30 seconds".to_string()),
        };
        let asking = (|| -> Result<Asking, String> {
            let nonce_j = pair::unhex16(&nonce)?;
            if !azul_crypto::ct::ct_eq(&pair::commit_of(&nonce_j), &commit) {
                return Err("the nonce is not the one the request committed to".to_string());
            }
            let asking = Asking {
                about: hello.about,
                keys,
                joiner_dial: conn.remote_id(),
                member_id: self.identity.id(),
                member_dial: self.identity.dial(),
                bind: stranger::bind_of(conn)?,
                nonce_j,
                nonce_m,
                sig: unhex(&sig, keys::MAX_SIG_BYTES)?,
            };
            asking.verify()?;
            Ok(asking)
        })()
        .inspect_err(|why| self.say(&format!("a request to join from {from} was refused: {why}")))?;
        let (reply, answer) = oneshot::channel();
        let seen = self.dial_address(&asking.joiner_id().to_string(), from, hello.listen);
        let joiner = asking.joiner_id();
        let handle = self.add_request(asking, None, seen, Some(reply))?;
        self.announce(&handle);
        let list = self.decided(&handle, &joiner, answer, conn).await?;
        Ok(Tells::Accepted { list, owner: hex(&self.network.owner.to_bytes()), hints: self.hints_now() })
    }

    /// Waits for the decision about the request `handle`, for as long as the machine that asked is there and the request lives.
    async fn decided(&self, handle: &str, joiner: &Id, answer: oneshot::Receiver<Answer>, conn: &Connection) -> Answer {
        let waited = tokio::select! {
            waited = tokio::time::timeout(self.request_lifetime, answer) => Some(waited),
            _ = conn.closed() => None,
        };
        // drop: a request that was decided is gone already; one whose machine went away goes with it
        let _ = self.take(handle, Which::Machine(joiner));
        match waited {
            Some(Ok(Ok(decided))) => decided,
            Some(Ok(Err(_)) | Err(_)) => Err("nobody accepted it in time".to_string()),
            None => Err("the machine that asked went away".to_string()),
        }
    }

    /// A member forwards a request to the founder (this machine). The code and the fingerprint are computed again here.
    async fn relay_stream(&self, session: &Session, member: &Member, talk: &mut Talk, (ask, code, fp): (&Value, &str, &str), hint: Option<String>) -> Result<(), String> {
        if self.owner.is_none() {
            return Err("only the machine that holds the owner key does this".to_string());
        }
        match member.role {
            Role::Member | Role::Founder => {}
            Role::Agent | Role::NotKnown => return Err("an agent brings no machine into the network".to_string()),
        }
        let asking = pair::read_relay(ask, code, fp, member)?;
        let (reply, answer) = oneshot::channel();
        let seen = hint.and_then(|text| text.parse::<SocketAddr>().ok());
        let joiner = asking.joiner_id();
        let handle = self.add_request(asking, Some(member.name.clone()), seen, Some(reply))?;
        self.announce(&handle);
        talk.say(&Said::RelaySeen { handle: handle.clone() }).await.map_err(s)?;
        let said = match self.decided(&handle, &joiner, answer, &session.link.conn).await {
            Ok(list) => return talk.reply(&Said::RelayAccepted { hints: self.hints_now() }, list.as_bytes()).await.map_err(s),
            Err(why) => Said::Refused { why },
        };
        talk.reply(&said, &[]).await.map_err(s)
    }

    // -------------------------------------------------------------------------------------------------------
    // jobs

    /// A signed job. The body has the envelope in its first `envelope` bytes and the sealed secrets behind it.
    async fn job_stream(self: &Arc<Self>, session: &Session, member: &Member, talk: &mut Talk, keys_hex: &str, envelope: usize, body: &[u8]) -> Result<(), String> {
        let (sender, now) = (member.id_text(), now_s());
        // nothing has run until the executor starts it: every refusal before says so
        let checked = (|| -> Result<_, Turned> {
            let (envelope, sealed) = body.split_at_checked(envelope).ok_or("the job is shorter than it says")?;
            let envelope = serde_json::from_slice(envelope).map_err(|e| format!("the job is no JSON: {e}"))?;
            let job = signed::open(&envelope, member, keys_hex, &self.identity.id_text(), now)?;
            let mut spec = Spec::parse(&job.spec)?;
            crate::package::only_here(&spec.packages)?;
            spec.command = crate::tool_use::received_command(&spec.command);
            // the settings of this machine come before the nonce, the secrets and the files
            self.takes(&sender, &spec.command)?;
            if native_sent::is_ask(&spec.command) {
                native_sent::brings_nothing(&spec, &[])?;
            }
            if spec.command.trim().is_empty() || spec.command.len() > MAX_COMMAND_BYTES || spec.tools.len() > MAX_TOOLS {
                return Err("the job has no command, a command over the cap or too many tools".into());
            }
            let (places, most) = if crate::ci_ask::is_ask(&spec.command) { (&self.ci_jobs, self.ci_slots) } else { (&self.jobs, MAX_JOBS) };
            let native = match native_sent::is_ask(&spec.command) {
                true => Some(self.native_jobs.clone().try_acquire_owned().map_err(|_| format!("the box runs {} native jobs of other machines already", MAX_JOBS - 1))?),
                false => None,
            };
            let permit = Places { _job: places.clone().try_acquire_owned().map_err(|_| format!("the box runs {most} jobs already"))?, _native: native };
            // the nonce is taken last: a job the box refuses for a reason of its own (a full box, a bad command) leaves the table as it was
            locked(&self.nonces).take(&job.nonce, job.expires, now, &sender)?;
            let secrets = match &job.sealed {
                None => azlin_secrets::Zeroizing::new(Vec::new()),
                Some(what) => {
                    let pack = locked(&self.seal_keys).open(&self.identity.id_text(), &sender, what, sealed, &job.tree, &job.spec)?;
                    self.may_have(&spec.command, &pack)?;
                    pack
                }
            };
            Ok((job, spec, permit, secrets))
        })();
        let (job, spec, permit, secrets) = match checked {
            Ok(checked) => checked,
            Err(turned) => {
                let (why, said) = match turned {
                    Turned::Settings(refusal) => (refusal.to_string(), Said::NotAllowed { refusal: refusal.to_json(), begun: Begun::No }),
                    Turned::Words(why) => (why.clone(), Said::Rejected { why }),
                };
                self.say(&format!("refused a job from {}: {why}", member.name));
                return talk.reply(&said, &[]).await.map_err(s);
            }
        };
        talk.say(&Said::Accepted).await.map_err(s)?;
        self.say(&format!("job from {}: {}", member.name, crate::textfmt::one_line(spec.command.lines().next().unwrap_or(""), 200)));
        let not_begun = |why: String| Said::Failed { why, begun: Begun::No };
        let room = {
            let (exec, spec) = (self.exec.clone(), spec.clone());
            saying(talk, tokio::task::spawn_blocking(move || exec.room(&spec))).await.map_err(s)?
        };
        if let Err(why) = room {
            self.say(&format!("a job from {} does not start: {why}", member.name));
            return talk.reply(&Said::NotAllowed { refusal: why.to_json(), begun: Begun::No }, &[]).await.map_err(s);
        }
        let files = match saying(talk, self.take_files(&session.link, &job.tree, &spec)).await {
            Ok(files) => files,
            Err(why) => {
                self.say(&format!("the job's files did not come: {why}"));
                return talk.reply(&not_begun(why), &[]).await.map_err(s);
            }
        };
        talk.log(format!("[box {}] {} files are here, starting\n", self.name, files.entries.len()).as_bytes(), false).await.map_err(s)?;
        // the files may have come for a while, and the settings of now count
        let still = self.member_still(&member.id).and_then(|()| self.takes(&sender, &spec.command)).and_then(|()| self.may_have(&spec.command, &secrets));
        if let Err(why) = still {
            self.say(&format!("a job from {} does not start: {why}", member.name));
            return talk.reply(&Said::NotAllowed { refusal: why.to_json(), begun: Begun::No }, &[]).await.map_err(s);
        }
        let started = {
            let (blob_store, exec, sender) = (self.blobs.clone(), self.exec.clone(), sender.clone());
            let starting = tokio::task::spawn_blocking(move || {
                let mut fill = |work: &Path| blobs::materialize(exec.worker()?, &files, &blob_store, work);
                exec.start_with(&spec, &secrets, &sender, &mut fill)
            });
            saying(talk, starting).await.map_err(s)?
        };
        let mut running = match started {
            Ok(running) => running,
            Err(why) => {
                self.say(&format!("the job did not start: {why}"));
                return talk.reply(&not_begun(why), &[]).await.map_err(s);
            }
        };
        let code = running.code();
        // out of the lock before anything is sent
        let noted = {
            let goes_on = |code: &str| self.exec.open(code).is_some_and(|mut running| running.finished().is_none());
            locked(&self.senders).note(&code, &sender, &goes_on)
        };
        if let Err(why) = noted {
            // nobody could end it when its sender goes out
            self.say(&format!("job {code} of {} ends, because its sender could not be noted: {why}", member.name));
            self.stop(running.as_mut());
            return talk.reply(&Said::NotAllowed { refusal: Refusal::Unreadable(Fault::System(why)).to_json(), begun: Begun::Maybe }, &[]).await.map_err(s);
        }
        // a sender that went out while the job started: whoever looked for its jobs before this line did not find this one
        if let Err(why) = self.member_still(&member.id).and_then(|()| self.takes_from(&sender)) {
            self.say(&format!("job {code} of {} ends: {why}", member.name));
            self.stop(running.as_mut());
            return talk.reply(&Said::NotAllowed { refusal: why.to_json(), begun: Begun::Maybe }, &[]).await.map_err(s);
        }
        let told = talk.say(&Said::Started { job: code }).await;
        if job.detach {
            // the job is the box's now: it goes on whatever the submitter does
            let me = self.clone();
            tokio::spawn(async move { me.watch_alone(running, permit).await });
            // drop: a submitter that did not hear the code counts the job as one that may have begun
            let _ = talk.end().await;
            return Ok(());
        }
        if let Err(why) = told {
            self.stop(running.as_mut());
            return Err(why.to_string());
        }
        self.follow(session, talk, &mut running, Tail { offset: 0, ends_with_connection: true, pack: false }).await
    }

    /// A job that runs on its own: the box looks at it until it has ended (and stops it when it runs too long). The place it holds
    /// among the jobs the box runs at once is free again after that.
    async fn watch_alone(&self, mut running: Box<dyn Running>, permit: Places) {
        let began = Instant::now();
        let mut over_time = false;
        loop {
            tokio::time::sleep(WATCH_POLL).await;
            if running.finished().is_some() {
                break;
            }
            if !over_time && began.elapsed().as_secs() > MAX_JOB_S {
                over_time = true;
                self.say(&format!("job {} ran over {} hours and was cancelled", running.code(), MAX_JOB_S / 3600));
                self.stop(running.as_mut());
            }
        }
        drop(permit);
    }

    /// Streams the log of a job until the job has ended, then its answer and the files it wrote.
    async fn follow(&self, session: &Session, talk: &mut Talk, running: &mut Box<dyn Running>, tail: Tail) -> Result<(), String> {
        let Tail { mut offset, ends_with_connection, pack } = tail;
        let began = Instant::now();
        let mut tick = tokio::time::interval(LOG_POLL);
        let mut over_time = false;
        let mut sent_at: Option<Instant> = None;
        let finished: Finished = loop {
            tokio::select! {
                _ = tick.tick() => {}
                _ = session.link.conn.closed() => {
                    if ends_with_connection {
                        self.stop(running.as_mut());
                        return Err("the submitter went away; the job was cancelled".to_string());
                    }
                    return Ok(());
                }
            }
            running.heard();
            // looked at before the log is read: what was written before the end is in the log then
            let finished = running.finished();
            if finished.is_none() && pack && sent_at.is_some_and(|at| at.elapsed() < PACK_EVERY) {
                continue;
            }
            let bytes = running.read_log(offset);
            if !bytes.is_empty() {
                sent_at = Some(Instant::now());
                if talk.log(&bytes, pack).await.is_err() {
                    if ends_with_connection {
                        self.stop(running.as_mut());
                    }
                    return Err("the submitter stopped reading the log".to_string());
                }
                offset += bytes.len() as u64;
            }
            if let Some(finished) = finished {
                // a long log comes in pieces: the end of the job is told after the last one
                if !bytes.is_empty() {
                    continue;
                }
                break finished;
            }
            if ends_with_connection && !over_time && began.elapsed().as_secs() > MAX_JOB_S {
                over_time = true;
                self.stop(running.as_mut());
                talk.log(format!("[box {}] the job ran over {} hours and was cancelled\n", self.name, MAX_JOB_S / 3600).as_bytes(), false).await.map_err(s)?;
            }
        };
        let (status, exit, seconds, count) = (finished.status, finished.exit.map(i64::from), finished.seconds, finished.outputs.len());
        let worker = self.exec.worker();
        let listed = tokio::task::spawn_blocking(move || list_outputs(worker?, &finished)).await.map_err(s)?;
        let (outputs, list, files) = match listed {
            Ok(Listed { list, files }) => (Outputs::Listed { count }, list, files),
            Err(why) => (Outputs::Withheld { count, why }, Vec::new(), Vec::new()),
        };
        let given: Vec<String> = files.iter().map(|(id, _)| id.clone()).collect();
        files.into_iter().for_each(|(id, file)| session.giving.allow_of_job(id, file));
        talk.reply(&Said::Done { status, exit, seconds, outputs }, &list).await.map_err(s)?;
        // the submitter fetches the files on other streams of this link, then says so on this one. One that says nothing may ask for them again.
        if matches!(talk.question(0, FETCH_TIME).await, Ok(Question::Ask(Ask::Fetched, _))) {
            running.fetched();
        }
        session.giving.withdraw(&given);
        Ok(())
    }

    /// A signed message about a job that was sent: its state, its log from a byte on, or its end. Only the machine that
    /// sent the job is answered.
    async fn control_stream(&self, session: &Session, member: &Member, talk: &mut Talk, envelope: &Value, keys_hex: &str) -> Result<(), String> {
        let (sender, now) = (member.id_text(), now_s());
        let checked = signed::open_control(envelope, member, keys_hex, &self.identity.id_text(), now)
            .and_then(|control| locked(&self.nonces).take(&control.nonce, control.expires, now, &sender).map(|()| control))
            .inspect_err(|why| self.say(&format!("refused a message from {}: {why}", member.name)))
            .and_then(|control| {
                match locked(&self.senders).of(&control.job) {
                    Some(sent_by) if sent_by == sender => {}
                    Some(_) => return Err(format!("the job {} was sent by another machine: only that machine follows or stops it", control.job)),
                    None => return Err(format!("this box has no record of a job {} that any machine sent", control.job)),
                }
                let running = self.exec.open(&control.job).ok_or_else(|| format!("this box has no job {} (its folder was cleaned)", control.job))?;
                Ok((control, running))
            });
        let (control, mut running) = match checked {
            Ok(checked) => checked,
            Err(why) => return talk.reply(&Said::Rejected { why }, &[]).await.map_err(s),
        };
        running.heard();
        match control.op.as_str() {
            "attach" => {
                talk.say(&Said::Attached { job: control.job }).await.map_err(s)?;
                self.follow(session, talk, &mut running, Tail { offset: control.offset, ends_with_connection: false, pack: control.pack }).await
            }
            "cancel" => {
                self.say(&format!("{} stops job {}", member.name, control.job));
                let (mut running, stopped) = tokio::task::spawn_blocking(move || {
                    let stopped = running.cancel();
                    (running, stopped)
                })
                .await
                .map_err(s)?;
                let said = match stopped {
                    Ok(()) => state_message(control.job, running.finished()),
                    Err(fault) => Said::Refused { why: format!("the job {} was not told to stop: {fault}", control.job) },
                };
                talk.reply(&said, &[]).await.map_err(s)
            }
            // `signed::OPS` has no fourth one
            _ => talk.reply(&state_message(control.job, running.finished()), &[]).await.map_err(s),
        }
    }

    /// The manifest of the job's tree and every file and tool it needs, from the submitter.
    async fn take_files(&self, link: &Link, tree: &str, spec: &Spec) -> Result<Manifest, String> {
        let mut keep: HashSet<String> = HashSet::new();
        keep.insert(tree.to_string());
        if !self.blobs.has(tree) {
            let wants = blobs::sizes(link, &[tree.to_string()]).await?;
            let size = wants.iter().map(|want| want.size).sum::<u64>();
            if size > 64 << 20 {
                return Err(format!("the list of files is {} MiB; the most is 64 MiB", size >> 20));
            }
            blobs::make_room(&self.blobs, size, self.limit_bytes, &keep)?;
            blobs::fetch(link, &self.blobs, &wants, &mut |_done: u64, _total: u64| {}).await?.all()?;
        }
        let manifest = Manifest::parse(&self.blobs.read(tree, 64 << 20)?)?;
        let mut all = manifest.wants();
        // the tools the box lacks, as files by hash first
        if let Some(store) = &self.store {
            // the list of this machine decides, whatever the submitter sends; the look at a newer list blocks
            let (own, tools) = (store.clone(), spec.tools.clone());
            tokio::task::spawn_blocking(move || crate::tool_use::judge_handed(&own, &tools)).await.map_err(|e| format!("the tools of the job: {e}"))??;
            let lacking: Vec<_> = spec.tools.iter().filter(|used| !crate::tool_use::has(store, used)).collect();
            if let Some(used) = lacking.iter().find(|used| !blobs::valid_id(&used.digest)) {
                return Err(format!("the tool {} has no sha384 digest", used.name));
            }
            all.extend(blobs::sizes(link, &lacking.iter().map(|used| used.digest.clone()).collect::<Vec<_>>()).await?);
        } else if !spec.tools.is_empty() {
            return Err("this box has no tool store".to_string());
        }
        keep.extend(all.iter().map(|want| want.id.clone()));
        let need = all.iter().filter(|want| !self.blobs.has(&want.id)).fold(0u64, |sum: u64, want: &Want| sum.saturating_add(want.size));
        blobs::make_room(&self.blobs, need, self.limit_bytes, &keep)?;
        if all.iter().any(|want| !self.blobs.has(&want.id)) {
            self.say(&format!("fetching {} files ({} MiB) from the submitter", all.len(), need >> 20));
        }
        blobs::fetch(link, &self.blobs, &all, &mut |_done: u64, _total: u64| {}).await?.all()?;
        if let Some(store) = &self.store {
            for used in &spec.tools {
                if crate::tool_use::has(store, used) {
                    continue;
                }
                let file = std::fs::File::open(self.blobs.path(&used.digest)).map_err(s)?;
                crate::tool_use::take(store, used, file)?;
                // the tool is in the tool store now; the second copy goes
                let _ = std::fs::remove_file(self.blobs.path(&used.digest));
            }
        }
        Ok(manifest)
    }
}

/// Why a job is not taken.
enum Turned {
    /// The settings of this machine, or its list, do not allow it.
    Settings(Refusal),
    Words(String),
}

impl From<Refusal> for Turned {
    fn from(refusal: Refusal) -> Turned {
        Turned::Settings(refusal)
    }
}

impl From<String> for Turned {
    fn from(why: String) -> Turned {
        Turned::Words(why)
    }
}

impl From<&str> for Turned {
    fn from(why: &str) -> Turned {
        Turned::Words(why.to_string())
    }
}

/// What a machine says when it asks to join.
struct Hello {
    about: pair::About,
    keys: String,
    commit: String,
    net: Option<Net>,
    listen: Option<u16>,
}

/// Where the log of a job is streamed from, and what the end of the connection means for the job.
struct Tail {
    /// The byte of the log to begin at.
    offset: u64,
    /// The job is stopped when the connection goes or stops being read (a job that is not detached); else it goes on.
    ends_with_connection: bool,
    /// The log goes once a second and compressed.
    pack: bool,
}

/// Does `work` for a machine that waits, and says every `SAY_EVERY` that this one is still at it.
async fn saying<T>(talk: &mut Talk, work: impl std::future::Future<Output = T>) -> T {
    tokio::pin!(work);
    loop {
        tokio::select! {
            done = &mut work => return done,
            () = tokio::time::sleep(SAY_EVERY) => {
                // drop: what this machine does goes on; the next word of the job finds out whether the other one is still there
                let _ = talk.say(&Said::Accepted).await;
            }
        }
    }
}

/// What a box says of a job: that it runs, or how it ended.
fn state_message(job: String, finished: Option<Finished>) -> Said {
    match finished {
        Some(finished) => Said::JobState { job, status: finished.status, exit: finished.exit.map(i64::from), seconds: finished.seconds },
        None => Said::JobState { job, status: JobStatus::Running, exit: None, seconds: 0 },
    }
}

/// The files that a job wrote: the list as it goes to the submitter, and where each hash is.
struct Listed {
    list: Vec<u8>,
    files: Vec<(String, OfJob)>,
}

/// An error says why none of the files come back. The process of `worker` opens them, locked to the folder of the job.
fn list_outputs(worker: Worker, finished: &Finished) -> Result<Listed, String> {
    if finished.outputs.len() > MAX_OUTPUT_FILES {
        return Err(format!("at most {MAX_OUTPUT_FILES} come back"));
    }
    let (mut manifest, mut files, mut total) = (Manifest::default(), Vec::new(), 0u64);
    // a job can leave a link to a file of this machine in the place of its file, of a folder above it and of its whole folder
    for (name, what) in finished.outputs.iter().zip(worker.look(&finished.work, &finished.outputs, Digest::Sha384, MAX_OUTPUT_BYTES)?) {
        let (size, exec, id) = match what {
            What::File { bytes, mode, digest } => (bytes, mode & 0o111 != 0, digest),
            What::Link { .. } => return Err(format!("{name} is a link")),
            What::Folder | What::Other => return Err(format!("{name}: not a regular file")),
            What::Nothing => return Err(format!("{name} is not there")),
        };
        total = total.saturating_add(size);
        if total > MAX_OUTPUT_BYTES {
            return Err(format!("they are over {} GiB", MAX_OUTPUT_BYTES >> 30));
        }
        manifest.entries.push(Entry { path: name.clone(), id: id.clone(), size, exec, link: None });
        files.push((id, OfJob { work: finished.work.clone(), name: name.clone(), bytes: size }));
    }
    let list = manifest.to_bytes();
    if list.len() > MAX_OUTPUT_LIST {
        return Err(format!("the list of their names is over {} MiB", MAX_OUTPUT_LIST >> 20));
    }
    Ok(Listed { list, files })
}

#[cfg(test)]
#[path = "serve_test.rs"]
mod tests;
