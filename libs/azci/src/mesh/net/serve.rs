//! The serving machine: what a machine does that was started with `azci mesh serve`.
//!
//! It accepts a connection from a member of the signed list, and from a stranger who may do exactly one thing: ask to join
//! (`join`, see `pair.rs`). A request to join is held until a person decides, never accepted by itself, and it expires. Only
//! the founder (the holder of the owner key) signs a change of the list; another member shows the request and can send it
//! to the founder (`ask`). Every request is one stream; a stream is capped in size, in number and in time. The list is
//! read for every new connection, so a removed member is refused from then on.
//!
//! A job: the signed envelope is opened (see `signed.rs`), the files it lacks are pulled from the submitter over the SAME
//! connection (the box opens streams to the submitter; the submitter serves only the hashes of this job), the executor
//! runs it, the log is streamed back while it runs, and the files it wrote are served back by hash. A job that is signed
//! `detach` goes on when the connection ends: the box says its code (`started`) and the submitter asks about it later, on
//! any connection, with signed `control` messages (`status`, `attach` from a byte of the log, `cancel`). The box notes which
//! machine sent each job and answers those messages to that machine only.
//!
//! The commands `requests`, `accept`, `refuse` and `ask` run in other processes: the serving process mirrors each open
//! request into `requests/<name>.json` and looks every 400 ms for `requests/<name>.accept` (or `.refuse`, `.ask`) that a
//! command or the console wrote, so nothing listens on a local port for them.

use crate::fsio::write_private;
use std::{
    collections::HashSet,
    net::{IpAddr, SocketAddr},
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant, SystemTime},
};

use iroh::{
    endpoint::{Connection, IncomingAddr, RecvStream, SendStream, VarInt},
    Endpoint, EndpointId,
};
use serde_json::{json, Value};
use tokio::sync::{oneshot, Semaphore};

use crate::clock::now_s;
use crate::job::{Spec, Store};
use crate::refusal::{Fault, Refusal};
use crate::rights::{kinds_of, Applied, Kinds, Origin, Size};
use crate::textfmt::id12;

use super::{
    blobs::{self, BlobStore, Manifest, Served, Want},
    ci_net, client,
    devices::{self, Device, List, Signed},
    endpoint,
    exec::{Executor, Finished, Running},
    keys::{Identity, Owner},
    leave,
    limits::*,
    pair::{self, Asking},
    release,
    rights::{self, Offered},
    seal,
    signed::{self, Nonces, Senders},
    util::{hex, s, Home},
    wire::{recv_json, send_json, send_log, send_log_packed, text},
};

/// How often the machine looks whether the list or the settings changed.
const SENDERS_POLL: Duration = Duration::from_secs(2);
/// The pause between two talks with the other machines, and the longest one of them takes.
const STEP_EVERY: Duration = Duration::from_secs(20);
const STEP_TIME: Duration = Duration::from_secs(15);
/// The close code of a connection from a machine that is not a member and has no business here.
const NOT_ALLOWED: u32 = 2;
/// The longest a refused machine has to read the reason before its connection is closed.
const REFUSAL_READ: Duration = Duration::from_secs(2);

/// Tells a machine why it is refused, waits until it read the answer, then closes its connection. A connection that is closed first
/// drops the answer, and the machine says "connection lost" and not the reason.
async fn refuse(conn: &Connection, send: &mut SendStream, why: &str) -> Result<(), String> {
    let sent = send_json(send, &json!({"t": "error", "why": why})).await;
    let _ = send.finish();
    let _ = tokio::time::timeout(REFUSAL_READ, send.stopped()).await;
    conn.close(VarInt::from_u32(NOT_ALLOWED), b"not a member");
    sent
}
/// The close code of a connection that is refused because the machine is busy.
const BUSY: u32 = 3;

/// The answer to a request to join: the signed list, or why not.
type Answer = Result<Value, String>;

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

/// What one connection knows.
pub struct Session {
    pub remote: String,
    /// The address it came from, for the rate limit.
    pub from: String,
    pub device: Option<Device>,
    pub served: Served,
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
    list_lock: Mutex<()>,
    endpoint: Mutex<Option<Endpoint>>,
    jobs: Arc<Semaphore>,
    /// The places of the jobs of workflow runs, counted apart from the single jobs.
    ci_jobs: Arc<Semaphore>,
    ci_slots: usize,
    /// The one place of an answer about the sums of the jobs ([`super::stats_net`]).
    pub(super) sums: Semaphore,
    /// The keys that wait for the secrets of a job.
    seal_keys: Mutex<seal::Keys>,
    /// Connections on their way up: one place each until the handshake is done.
    handshakes: Arc<Semaphore>,
    /// The places of members, and the places of strangers: the two kinds are counted apart.
    connections: Arc<Semaphore>,
    strangers: Arc<Semaphore>,
    /// The addresses that hold a stranger connection: one each.
    stranger_from: Mutex<HashSet<String>>,
    /// How long a stranger connection may sit idle with every stream closed before the box closes it.
    stranger_idle: Mutex<Duration>,
    /// The list of members as the file had it (its size, time and file) and what it said: a stream looks at the list every time.
    listed: Mutex<Option<(ListKey, Signed)>>,
    /// Everything said on the console, newest last (capped); the tests read it.
    said: Mutex<Vec<String>>,
    pub quiet: bool,
}

/// What tells that the file of the list is the same one: its size, its time and (where the system has it) its file number.
type ListKey = (u64, Option<SystemTime>, u64);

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
        let signed = devices::load(&home)?.ok_or("this machine is in no network: `azci network create NAME` makes one, `azci join NAME` joins one")?;
        if signed.list.find(&identity.id_hex()).is_none() {
            return Err("this machine is not in the list of members of its network (the machine that holds the owner key took it out); `azci leave`, then `azci join NAME`".to_string());
        }
        if let Some(owner) = &owner {
            if hex(&owner.verify.to_bytes()) != signed.list.owner_keys {
                return Err("the owner key of this machine is not the owner of the mesh in its list".to_string());
            }
        }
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
            list_lock: Mutex::new(()),
            endpoint: Mutex::new(None),
            jobs: Arc::new(Semaphore::new(MAX_JOBS)),
            ci_jobs: Arc::new(Semaphore::new(crate::ci_box::slots())),
            ci_slots: crate::ci_box::slots(),
            sums: Semaphore::new(1),
            seal_keys: Mutex::new(seal::Keys::default()),
            handshakes: Arc::new(Semaphore::new(MAX_HANDSHAKES)),
            connections: Arc::new(Semaphore::new(MAX_CONNECTIONS)),
            strangers: Arc::new(Semaphore::new(MAX_STRANGERS)),
            stranger_from: Mutex::new(HashSet::new()),
            stranger_idle: Mutex::new(Duration::from_secs(STRANGER_IDLE_S)),
            listed: Mutex::new(None),
            said: Mutex::new(Vec::new()),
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

    #[cfg(test)]
    pub fn said(&self) -> Vec<String> {
        locked(&self.said).clone()
    }

    /// Whether this machine holds the owner key.
    #[cfg(test)]
    pub fn is_founder(&self) -> bool {
        self.owner.is_some()
    }

    /// The list of members as this machine has it.
    pub fn list(&self) -> Result<Signed, String> {
        devices::load(&self.home)?.ok_or_else(|| "this machine has no list of members".to_string())
    }

    /// The list as the file has it now, read and checked again only when the file changed: a stream looks at it every time.
    fn list_now(&self) -> Result<Signed, String> {
        let key = std::fs::metadata(self.home.members_file()).ok().map(|meta| {
            #[cfg(unix)]
            let number = std::os::unix::fs::MetadataExt::ino(&meta);
            #[cfg(not(unix))]
            let number = 0;
            (meta.len(), meta.modified().ok(), number)
        });
        if let (Some(key), Some((kept, signed))) = (key, locked(&self.listed).as_ref()) {
            if *kept == key {
                return Ok(signed.clone());
            }
        }
        let signed = self.list()?;
        *locked(&self.listed) = key.map(|key| (key, signed.clone()));
        Ok(signed)
    }

    /// How long a stranger connection may sit idle with every stream closed (the tests make it short).
    #[cfg(test)]
    pub fn set_stranger_idle(&self, idle: Duration) {
        *locked(&self.stranger_idle) = idle;
    }

    /// Changes the list (only the founder can) and keeps it, signed. One change at a time.
    pub fn edit_list<T>(&self, change: impl FnOnce(&mut List) -> Result<T, String>) -> Result<(T, Signed), String> {
        let owner = self.owner.as_ref().ok_or("only the machine with the owner key changes the list of members")?;
        let _guard = locked(&self.list_lock);
        let mut list = self.list()?.list;
        let out = change(&mut list)?;
        let signed = devices::commit(&self.home, owner, &list)?;
        Ok((out, signed))
    }

    fn founder_name(&self) -> String {
        self.list().ok().and_then(|signed| signed.list.founder().map(|d| d.name.clone())).unwrap_or_else(|| "the machine with the owner key".to_string())
    }

    // -------------------------------------------------------------------------------------------------------
    // the requests that wait for a person

    /// The open requests: handle, name, code, fingerprint.
    pub fn waiting(&self) -> Vec<(String, String, String, String)> {
        locked(&self.requests).iter().map(|r| (r.handle.clone(), r.asking.about.name.clone(), r.code.clone(), r.fp.clone())).collect()
    }

    fn mirror(&self, request: &Request) {
        let value = json!({
            "v": 1, "handle": request.handle, "name": request.asking.about.name, "id": request.asking.joiner_hex(),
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
        let id = asking.joiner_hex();
        if self.list()?.list.find(&id).is_some() {
            return Err("this machine is a member already".to_string());
        }
        let mut requests = locked(&self.requests);
        if requests.len() >= MAX_REQUESTS {
            return Err(format!("{MAX_REQUESTS} requests to join are open on this machine, which is the most; refuse one or wait for one to expire"));
        }
        if requests.iter().any(|r| r.asking.joiner_hex() == id) {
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
    fn take(&self, handle: &str) -> Result<Request, String> {
        let request = {
            let mut requests = locked(&self.requests);
            let at = requests.iter().position(|r| r.handle == handle).ok_or_else(|| format!("no request to join from {handle:?} is open"))?;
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
                let handle = devices::clean_name(who).replace('.', "-");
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
                Ok(signed) => {
                    for d in &signed.list.devices {
                        self.say(&format!("{:<20} {:<8} {}", d.name, d.role, d.id));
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
                        Ok(()) => me.decide(&handle, verb).await,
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
        let request = requests.iter().find(|r| r.handle == handle).ok_or_else(|| format!("no request to join from {handle:?} is open"))?;
        if !given.is_empty() && digits_of(given) == digits_of(&request.code) {
            Ok(())
        } else {
            Err(format!("the code differs from the one that {:?} shows; the request stays open", request.asking.about.name))
        }
    }

    /// Does what the person decided about a request.
    pub async fn decide(self: &Arc<Self>, handle: &str, verb: &str) -> Result<String, String> {
        match verb {
            "refuse" => {
                let mut request = self.take(handle)?;
                if let Some(reply) = request.reply.take() {
                    let _ = reply.send(Err(format!("refused at {}", self.name)));
                }
                Ok(format!("refused \"{}\"", request.asking.about.name))
            }
            "accept" => {
                if self.owner.is_none() {
                    return Err(format!("only {}, which holds the owner key, accepts; `azci node ask {handle}` sends the request to it", self.founder_name()));
                }
                let mut request = self.take(handle)?;
                let device = request.asking.device();
                let joiner = request.asking.joiner_hex();
                match self.edit_list(|list| list.add(device)) {
                    Ok(((), signed)) => {
                        let name = signed.list.find(&joiner).map_or_else(|| request.asking.about.name.clone(), |d| d.name.clone());
                        if let Some(reply) = request.reply.take() {
                            let _ = reply.send(Ok(signed.envelope.clone()));
                        }
                        let epoch = signed.list.epoch;
                        if let Some(seen) = request.seen {
                            let _ = client::note_seen(&self.home, &joiner, seen);
                        }
                        self.spawn_push(signed, vec![joiner]);
                        Ok(format!("accepted \"{name}\"; the list of members is at epoch {epoch}"))
                    }
                    Err(why) => {
                        if let Some(reply) = request.reply.take() {
                            let _ = reply.send(Err(format!("it could not be added: {why}")));
                        }
                        Err(why)
                    }
                }
            }
            "ask" => self.ask(handle).await,
            other => Err(format!("no decision called {other:?}")),
        }
    }

    /// A member that is not the founder sends the request to the founder: the same code and fingerprint, computed again there.
    async fn ask(self: &Arc<Self>, handle: &str) -> Result<String, String> {
        if self.owner.is_some() {
            return Err("this machine holds the owner key: it accepts, it has nobody to ask".to_string());
        }
        let (asking, seen, left) = {
            let requests = locked(&self.requests);
            let request = requests.iter().find(|r| r.handle == handle).ok_or_else(|| format!("no request to join from {handle:?} is open"))?;
            if request.asked {
                return Err("the request was sent to the machine that holds the owner key already; its answer comes here".to_string());
            }
            (request.asking.clone(), request.seen, request.deadline.saturating_duration_since(Instant::now()))
        };
        if left.is_zero() {
            return Err("the request expired".to_string());
        }
        let founder = self.list()?.list.founder().cloned().ok_or("the list names no machine with the owner key")?;
        let endpoint = locked(&self.endpoint).clone().ok_or("this machine is not on the network")?;
        let id: EndpointId = founder.id.parse().map_err(|e| format!("the id of the machine with the owner key: {e}"))?;
        let unreachable = |why: String| format!("{} (the machine that holds the owner key) is not reachable now ({why}); the request stays open until it expires, ask again when it is there", founder.name);
        let conn = endpoint::connect(&endpoint, id, &client::hints_of(&self.home, &founder.id)).await.map_err(&unreachable)?;
        let (mut send, mut recv) = conn.open_bi().await.map_err(|e| unreachable(e.to_string()))?;
        let mut relay = pair::relay_message(&asking);
        relay["hint"] = json!(seen.map(|seen| seen.to_string()));
        send_json(&mut send, &relay).await.map_err(&unreachable)?;
        let _ = send.finish();
        let seen = match tokio::time::timeout(Duration::from_secs(10), recv_json(&mut recv)).await {
            Ok(Ok(seen)) => seen,
            Ok(Err(why)) => return Err(unreachable(why)),
            Err(_) => return Err(unreachable("no answer within 10 seconds".to_string())),
        };
        match text(&seen, "t")? {
            "join-relay-seen" => {}
            "join-relay-no" => return Err(format!("the machine that holds the owner key refuses it: {}", text(&seen, "why").unwrap_or("no reason given"))),
            _ => return Err("the machine that holds the owner key answered something other than a receipt".to_string()),
        }
        let reply = {
            let mut requests = locked(&self.requests);
            let request = requests.iter_mut().find(|r| r.handle == handle).ok_or("the request is gone")?;
            request.asked = true;
            self.mirror(request);
            request.reply.take()
        };
        let me = self.clone();
        let handle = handle.to_string();
        let founder_name = founder.name.clone();
        let joiner = asking.joiner_hex();
        tokio::spawn(async move {
            let message = match tokio::time::timeout(left, recv_json(&mut recv)).await {
                Ok(Ok(message)) => message,
                Ok(Err(why)) => json!({"t": "join-relay-no", "why": format!("the answer of the machine that holds the owner key did not come: {why}")}),
                Err(_) => json!({"t": "join-relay-no", "why": "the machine that holds the owner key did not answer in time"}),
            };
            conn.close(0u32.into(), b"done");
            let outcome: Answer = match text(&message, "t") {
                Ok("join-relay-ok") => match message.get("list") {
                    Some(envelope) => me.take_list(envelope, &joiner).inspect(|_| me.take_hints_of(message.get("hints"))),
                    None => Err("the answer of the machine that holds the owner key has no list".to_string()),
                },
                Ok(_) => Err(format!("refused by {founder_name}: {}", text(&message, "why").unwrap_or("no reason given"))),
                Err(why) => Err(why),
            };
            match &outcome {
                Ok(_) => me.say(&format!("{founder_name}, which holds the owner key, accepted \"{handle}\"")),
                Err(why) => me.say(&format!("\"{handle}\": {why}")),
            }
            if let Some(reply) = reply {
                let _ = reply.send(outcome);
            }
            let _ = me.take(&handle);
        });
        Ok(format!("sent \"{}\" to {}, which holds the owner key: it shows the same code and fingerprint; its answer comes here", asking.about.name, founder.name))
    }

    /// The list the founder signed, taken in if it is newer, handed on to the joiner if it has the joiner in it.
    fn take_list(&self, envelope: &Value, joiner: &str) -> Answer {
        let (list, _kept) = devices::offer(&self.home, envelope)?;
        if list.find(joiner).is_none() {
            return Err("the list of the machine that holds the owner key does not have this machine".to_string());
        }
        Ok(envelope.clone())
    }

    /// Keeps the addresses a member told for the other members of the list this machine holds.
    fn take_hints_of(&self, given: Option<&Value>) {
        if let Ok(signed) = self.list() {
            client::take_hints(&self.home, &signed.list, &self.identity.id_hex(), given);
        }
    }

    /// The addresses this machine holds for the members of its list, for a message to a member.
    fn hints_now(&self) -> Value {
        self.list().map_or(Value::Null, |signed| client::hints_json(&self.home, &signed.list, &self.identity.id_hex()))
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

    /// Hands a new list to the other members, in the background.
    fn spawn_push(self: &Arc<Self>, signed: Signed, skip: Vec<String>) {
        let me = self.clone();
        tokio::spawn(async move {
            let endpoint = locked(&me.endpoint).clone();
            let Some(endpoint) = endpoint else { return };
            let mut skip = skip;
            skip.push(me.identity.id_hex());
            for (name, outcome) in client::push_list(&endpoint, &me.home, &signed, &skip).await {
                if let Err(why) = outcome {
                    me.say(&format!("the new list could not be handed to {name} now ({why}); it takes it when it next talks to a machine that has it"));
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

    /// Accepts connections until the endpoint is closed.
    pub async fn run(self: Arc<Self>, endpoint: Endpoint) {
        *locked(&self.endpoint) = Some(endpoint.clone());
        self.take_up_again();
        let _senders = Ending(tokio::spawn(self.clone().watch_senders()));
        while let Some(incoming) = endpoint.accept().await {
            let from = match incoming.remote_addr() {
                IncomingAddr::Ip(address) => address.ip().to_string(),
                _ => "relay".to_string(),
            };
            // a connection on its way up takes a place of its own and a time limit: whether it comes from a member is known
            // after the handshake, and the places of the members are taken then
            let Ok(place) = self.handshakes.clone().try_acquire_owned() else {
                incoming.refuse();
                continue;
            };
            let me = self.clone();
            tokio::spawn(async move {
                let up = tokio::time::timeout(Duration::from_secs(HANDSHAKE_S), async { incoming.await }).await;
                drop(place);
                match up {
                    Ok(Ok(conn)) => me.connection(conn, from).await,
                    Ok(Err(why)) => me.say(&format!("a connection did not come up: {why}")),
                    Err(_) => me.say(&format!("a connection from {from} took more than {HANDSHAKE_S} seconds to come up")),
                }
            });
        }
    }

    /// The workflow jobs that an earlier process of this listener started and that still run hold their places again.
    fn take_up_again(self: &Arc<Self>) {
        let Some(store) = &self.store else { return };
        for job in crate::ci_box::going(store) {
            let (Ok(permit), Some(running)) = (self.ci_jobs.clone().try_acquire_owned(), self.exec.open(&job.code.text())) else { continue };
            let me = self.clone();
            tokio::spawn(async move { me.watch_alone(running, permit).await });
        }
    }

    async fn connection(self: Arc<Self>, conn: Connection, from: String) {
        let remote = conn.remote_id().to_string();
        // the peers that come over a relay share the address of the relay: each is counted by its endpoint id
        let from = if from == "relay" { format!("relay:{remote}") } else { from };
        let device = match self.list_now() {
            Ok(signed) => signed.list.find(&remote).cloned(),
            Err(why) => {
                self.say(&format!("the list of members could not be read: {why}"));
                None
            }
        };
        // a member takes one of the places of the members, a stranger one of the places of the strangers and the one of its
        // address: however many strangers there are, the places of the members are left alone
        let (_member_place, _stranger_place, _stranger_from) = if device.is_some() {
            match self.connections.clone().try_acquire_owned() {
                Ok(permit) => (Some(permit), None, None),
                Err(_) => {
                    conn.close(VarInt::from_u32(BUSY), b"busy");
                    return;
                }
            }
        } else {
            let place = self.strangers.clone().try_acquire_owned().ok();
            let slot = place.as_ref().and_then(|_| locked(&self.stranger_from).insert(from.clone()).then(|| StrangerSlot { server: self.clone(), from: from.clone() }));
            if place.is_none() || slot.is_none() {
                conn.close(VarInt::from_u32(BUSY), b"busy");
                return;
            }
            (None, place, slot)
        };
        let idle = *locked(&self.stranger_idle);
        if device.is_some() {
            if let Some(seen) = self.dial_address(&remote, &from, None) {
                let _ = client::note_seen(&self.home, &remote, seen);
            }
        }
        let session = Arc::new(Session { remote, from, device, served: blobs::served() });
        let streams = Arc::new(Semaphore::new(MAX_STREAMS));
        loop {
            let accepted = if session.device.is_none() {
                match tokio::time::timeout(idle, conn.accept_bi()).await {
                    Ok(accepted) => accepted,
                    // a stranger whose request still waits for a person has a stream open: the connection stays
                    Err(_) if streams.available_permits() < MAX_STREAMS => continue,
                    Err(_) => {
                        self.say(&format!("closed a connection of {} that sat idle for {} seconds", id12(&session.remote), idle.as_secs()));
                        conn.close(VarInt::from_u32(BUSY), b"idle");
                        break;
                    }
                }
            } else {
                conn.accept_bi().await
            };
            let Ok((send, recv)) = accepted else { break };
            let Ok(permit) = streams.clone().try_acquire_owned() else { continue };
            let me = self.clone();
            let conn = conn.clone();
            let session = session.clone();
            tokio::spawn(async move {
                let _permit = permit;
                me.stream(conn, session, send, recv).await;
            });
        }
    }

    async fn stream(self: Arc<Self>, conn: Connection, session: Arc<Session>, mut send: SendStream, mut recv: RecvStream) {
        let first = match tokio::time::timeout(Duration::from_secs(30), recv_json(&mut recv)).await {
            Ok(Ok(first)) => first,
            _ => return,
        };
        let kind = first.get("t").and_then(Value::as_str).unwrap_or("").to_string();
        let result = if kind == "join" {
            self.join_stream(&conn, &session, &mut send, &mut recv, &first).await
        } else if kind == "about" {
            self.about_stream(&mut send).await
        } else if session.device.is_none() {
            self.say(&format!("refused a {kind:?} request from {}: not a member", id12(&session.remote)));
            refuse(&conn, &mut send, "this machine is not a member of the mesh").await
        } else if !matches!(self.list_now().map(|signed| signed.list.find(&session.remote).is_some()), Ok(true)) {
            // the list as it is at this stream: a machine that was taken out after its connection came up is refused on that connection
            self.say(&format!("refused a {kind:?} request from {}: its machine was taken out of the list", id12(&session.remote)));
            refuse(&conn, &mut send, "this machine was taken out of the list of members of the mesh").await
        } else {
            match kind.as_str() {
                "ping" => self.ping_stream(&session, &mut send).await,
                "list" => self.list_stream(&mut send).await,
                "rights" => self.rights_stream(&mut send).await,
                "rights-push" => self.rights_push_stream(&session, &mut send, &first).await,
                "list-push" => self.list_push_stream(&session, &mut send, &first).await,
                "release" => self.release_stream(&session, &mut send, &first).await,
                "join-relay" => self.relay_stream(&conn, &session, &mut send, &first).await,
                "leave" => self.leave_stream(&session, &mut send, &first).await,
                "stats" => super::stats_net::answer(&self, &session.remote, &mut send, &first).await,
                "job" => self.job_stream(&conn, &session, &mut send, &mut recv, &first).await,
                "seal-key" => self.seal_key_stream(&session, &mut send, &first).await,
                "control" => self.control_stream(&conn, &session, &mut send, &mut recv, &first).await,
                "get" => blobs::serve_get(&mut send, &first, &session.served).await,
                other => Err(format!("a request of kind {other:?}")),
            }
        };
        if let Err(why) = result {
            self.say(&format!("a request from {} failed: {why}", id12(&session.remote)));
            let _ = send_json(&mut send, &json!({"t": "error", "why": why})).await;
        }
        let _ = send.finish();
        let _ = tokio::time::timeout(Duration::from_secs(60), send.stopped()).await;
    }

    /// What a machine that thinks of joining is told: the name and the short id of the network and how many machines are in
    /// it. A machine that is no member may ask, as it may ask to join.
    async fn about_stream(&self, send: &mut SendStream) -> Result<(), String> {
        let signed = self.list()?;
        let list = &signed.list;
        let answer = json!({"t": "about", "name": list.name, "id": list.short_id(), "members": list.devices.len(), "machine": self.name});
        send_json(send, &answer).await
    }

    /// A member leaves the network: the machine that holds the owner key takes it out of the list and hands the new list to the others.
    async fn leave_stream(self: &Arc<Self>, session: &Session, send: &mut SendStream, request: &Value) -> Result<(), String> {
        let device = session.device.clone().ok_or("this machine is no member")?;
        if self.owner.is_none() {
            return Err("only the machine that holds the owner key takes a machine out of the list: send the message to that machine".to_string());
        }
        let envelope = request.get("leave").ok_or("the message has no leave")?;
        let signed = self.list()?;
        leave::open(envelope, &device, &signed.list.id(), now_s())?;
        let (gone, new) = self.edit_list(|list| list.remove(&device.id))?;
        self.say(&format!("{} left the network; the list of members is at epoch {}", gone.name, new.list.epoch));
        let epoch = new.list.epoch;
        self.spawn_push(new, vec![device.id.clone()]);
        send_json(send, &json!({"t": "left", "epoch": epoch})).await
    }

    /// A member that wants to send a job with secrets gets a key for them, made for that one job and signed.
    async fn seal_key_stream(&self, session: &Session, send: &mut SendStream, request: &Value) -> Result<(), String> {
        self.takes_from(&session.remote)?;
        let answer = locked(&self.seal_keys).offer(&self.identity, &session.remote, request)?;
        send_json(send, &answer).await
    }

    async fn ping_stream(&self, session: &Session, send: &mut SendStream) -> Result<(), String> {
        let me = self.identity.id_hex();
        let mut rights = rights::pong_part(&self.home, &me);
        rights["refuses"] = self.takes_from(&session.remote).err().map_or(Value::Null, |refusal| refusal.to_json());
        let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
        let free_mb = super::super::settings::disk_free_kb(&self.home.dir).map_or(0, |kb| kb / 1024);
        let running = MAX_JOBS - self.jobs.available_permits().min(MAX_JOBS);
        let signed = self.list().ok();
        let epoch = signed.as_ref().map_or(0, |signed| signed.list.epoch);
        let releases = signed.as_ref().map_or_else(|| json!({}), |signed| release::summary(&self.home, &signed.list.owner_keys));
        let kvm = crate::kvm::probe();
        send_json(
            send,
            &json!({
                "t": "pong", "v": 1, "name": self.name, "os": std::env::consts::OS, "arch": std::env::consts::ARCH,
                "cores": cores, "free_mb": free_mb, "disk_max_mb": self.limit_bytes >> 20,
                "jobs": running, "azci": env!("CARGO_PKG_VERSION"), "epoch": epoch, "founder": self.owner.is_some(),
                "target": release::target(), "releases": releases, "kvm": kvm.usable, "kvm_why": kvm.why, "hints": self.hints_now(), "rights": rights,
                "ci": ci_net::pong_part(self.store.as_ref(), self.ci_slots, self.ci_slots - self.ci_jobs.available_permits().min(self.ci_slots)),
            }),
        )
        .await
    }

    /// A member asks for the record of the release for its target. It is answered with the record this machine holds (or null), and
    /// the file of that release is served on this connection from then on, so that the member can take it.
    async fn release_stream(&self, session: &Session, send: &mut SendStream, request: &Value) -> Result<(), String> {
        let target = text(request, "target")?;
        if !release::valid_target(target) {
            return Err(format!("{target:?} is not the name of a kind of machine"));
        }
        let signed = self.list()?;
        let held = match release::load(&self.home, &signed.list.owner_keys, target) {
            Ok(held) => held,
            Err(why) => {
                self.say(&format!("a record of a release that does not check is not handed on: {why}"));
                None
            }
        };
        let answer = match held {
            Some((envelope, found)) if release::blob_file(&self.home, &found.id).is_file() => {
                if let Ok(mut served) = session.served.lock() {
                    served.insert(found.id.clone(), release::blob_file(&self.home, &found.id));
                }
                json!({"t": "release", "record": envelope})
            }
            _ => json!({"t": "release", "record": Value::Null}),
        };
        send_json(send, &answer).await
    }

    // -------------------------------------------------------------------------------------------------------
    // what the owner of the network decided for this machine

    /// The settings as they hold now. They are read at every question: what the owner took away is away at the next job.
    fn applied(&self) -> Result<Applied, Refusal> {
        rights::applied(&self.home, &self.identity.id_hex())?.ok_or(Refusal::Unreadable(Fault::NoNetwork))
    }

    fn takes_from(&self, sender: &str) -> Result<(), Refusal> {
        self.applied()?.takes_from(Origin::Member(sender))
    }

    /// Whether the job runs here, as far as its command tells. What a job of a workflow is stands in its files, so the runner asks again
    /// when they are here (`ci_box.rs`).
    fn takes(&self, sender: &str, command: &str) -> Result<(), Refusal> {
        let (applied, origin) = (self.applied()?, Origin::Member(sender));
        applied.takes_from(origin)?;
        if crate::ci_ask::is_ask(command) {
            applied.takes(&Kinds::default(), origin, Size::here())?;
            return applied.may_see_all(crate::ci_ask::Ask::parse(command).map_err(Refusal::Unjudged)?.secrets.iter().map(String::as_str));
        }
        applied.takes(&kinds_of(command), origin, Size::here())
    }

    /// Whether a job here may have every secret of `pack`. One that the job of a workflow does not name does not come in beside the others.
    fn may_have(&self, command: &str, pack: &[u8]) -> Result<(), Refusal> {
        let values = crate::secrets::unpack(pack).map_err(Refusal::Unjudged)?;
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

    fn member_still(&self, id: &str) -> Result<(), Refusal> {
        let signed = self.list_now().map_err(|why| Refusal::Unreadable(Fault::System(why)))?;
        signed.list.find(id).map(|_| ()).ok_or(Refusal::NoMember)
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
            let may_send = || applied.as_ref().map_or(Ok(()), |applied| applied.takes_from(Origin::Member(&sender)));
            let why = match self.member_still(&sender).and_then(|()| may_send()) {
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

    /// What tells that the list or the settings changed.
    fn settings_key(&self) -> [Option<(u64, Option<SystemTime>)>; 2] {
        [self.home.members_file(), self.home.rights_file()].map(|file| std::fs::metadata(file).ok().map(|meta| (meta.len(), meta.modified().ok())))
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
        let mut open: std::collections::HashMap<String, Connection> = std::collections::HashMap::new();
        loop {
            let devices = self.list_now().map(|signed| signed.list.devices).unwrap_or_default();
            let me = self.identity.id_hex();
            let asked = devices.into_iter().filter(|device| device.id != me).map(|device| {
                let (me, endpoint, kept) = (self.clone(), endpoint.clone(), open.remove(&device.id));
                tokio::spawn(async move {
                    let asking = async {
                        let conn = match kept {
                            Some(conn) if conn.close_reason().is_none() => conn,
                            _ => endpoint::connect(&endpoint, device.id.parse::<EndpointId>().map_err(s)?, &client::hints_of(&me.home, &device.id)).await?,
                        };
                        let pong = client::ping(&conn).await?;
                        if let Some(line) = client::sync_list(&conn, &me.home, &pong).await {
                            me.say(&format!("{}: {line}", device.name));
                        }
                        Ok::<_, String>(conn)
                    };
                    let conn = tokio::time::timeout(STEP_TIME, asking).await.ok().and_then(Result::ok);
                    (device.id, conn)
                })
            });
            for asking in asked.collect::<Vec<_>>() {
                if let Ok((id, Some(conn))) = asking.await {
                    open.insert(id, conn);
                }
            }
            tokio::time::sleep(STEP_EVERY).await;
        }
    }

    /// The settings of the machines as this one holds them, for a member.
    async fn rights_stream(&self, send: &mut SendStream) -> Result<(), String> {
        send_json(send, &json!({"t": "rights", "rights": rights::envelope(&self.home)})).await
    }

    /// Settings that a member handed over. They are kept only if the owner signed them for this network with a higher number.
    fn take_rights(&self, session: &Session, envelope: &Value) -> Result<Offered, Fault> {
        let from = session.device.as_ref().map_or("a member", |device| device.name.as_str());
        let offered = rights::offer(&self.home, envelope, from);
        match &offered {
            Ok(Offered::Taken(epoch)) => self.say(&format!("this machine follows version {epoch} of its settings now (from {from})")),
            Ok(Offered::Held(_)) => {}
            Err(why) => self.say(&format!("settings from {from} were refused: {why}")),
        }
        offered
    }

    async fn rights_push_stream(&self, session: &Session, send: &mut SendStream, request: &Value) -> Result<(), String> {
        let envelope = request.get("rights").ok_or("a rights-push without settings")?;
        match self.take_rights(session, envelope) {
            Ok(Offered::Taken(epoch) | Offered::Held(epoch)) => send_json(send, &json!({"t": "ok", "epoch": epoch})).await,
            Err(why) => send_json(send, &json!({"t": "error", "why": why.to_string(), "fault": why.to_json()})).await,
        }
    }

    async fn list_stream(&self, send: &mut SendStream) -> Result<(), String> {
        send_json(send, &json!({"t": "list", "list": self.list()?.envelope, "rights": rights::envelope(&self.home)})).await
    }

    /// A member hands over a list. It is kept only if the owner signed it and its epoch is higher than this machine's.
    async fn list_push_stream(&self, session: &Session, send: &mut SendStream, request: &Value) -> Result<(), String> {
        let envelope = request.get("list").ok_or("a list-push without a list")?;
        match devices::offer(&self.home, envelope) {
            Ok((list, kept)) => {
                if kept {
                    let from = session.device.as_ref().map_or("a member", |d| d.name.as_str());
                    self.say(&format!("the list of members is at epoch {} now (from {from})", list.epoch));
                }
                client::take_hints(&self.home, &list, &self.identity.id_hex(), request.get("hints"));
                // the list says from which number on this machine has to have the settings: they come with it, and what is refused is noted
                if let Some(envelope) = request.get("rights").filter(|envelope| !envelope.is_null()) {
                    // drop: a refusal is noted for azci status, and the list that came with them stays
                    let _ = self.take_rights(session, envelope);
                }
                send_json(send, &json!({"t": "ok", "epoch": list.epoch, "kept": kept})).await
            }
            Err(why) => {
                self.say(&format!("a list from {} was refused: {why}", id12(&session.remote)));
                send_json(send, &json!({"t": "error", "why": why})).await
            }
        }
    }

    // -------------------------------------------------------------------------------------------------------
    // joining

    /// A machine asks to join (a stranger may do nothing else). It is held until a person decides.
    async fn join_stream(&self, conn: &Connection, session: &Session, send: &mut SendStream, recv: &mut RecvStream, hello: &Value) -> Result<(), String> {
        let no = |why: &str| json!({"t": "join-no", "why": why});
        if session.device.is_some() {
            return send_json(send, &no("this machine is a member already")).await;
        }
        if let Err(why) = self.allow_join(&session.from) {
            self.say(&format!("refused a request to join from {}: {why}", session.from));
            return send_json(send, &no(&why)).await;
        }
        if let Some(net) = hello.get("net").filter(|net| !net.is_null()) {
            let (asked, asked_id) = (text(net, "name").unwrap_or(""), text(net, "id").unwrap_or(""));
            match self.list() {
                Ok(signed) if signed.list.name == asked && signed.list.short_id() == asked_id => {}
                Ok(signed) => {
                    let why = format!("this machine is in {} (id {}), not in {asked} (id {asked_id})", signed.list.name, signed.list.short_id());
                    return send_json(send, &no(&why)).await;
                }
                Err(why) => return send_json(send, &no(&why)).await,
            }
        }
        let about = pair::About::from_json(hello);
        let parsed = (|| -> Result<(u16, Vec<u8>, Vec<u8>), String> {
            let suite = hello.get("suite").and_then(Value::as_u64).and_then(|n| u16::try_from(n).ok()).ok_or("the request has no suite")?;
            let keys = super::util::unhex(text(hello, "keys")?, super::keys::MAX_KEYS_BYTES)?;
            let commit = super::util::unhex(text(hello, "commit")?, 64)?;
            super::keys::verify_keys_of(suite, &hex(&keys))?;
            Ok((suite, keys, commit))
        })();
        let (suite, keys, commit) = match parsed {
            Ok(parsed) => parsed,
            Err(why) => return send_json(send, &no(&why)).await,
        };
        let nonce_m = pair::nonce()?;
        send_json(send, &json!({"t": "join-nonce", "nm": hex(&nonce_m), "member": self.name})).await?;
        let reveal = match tokio::time::timeout(Duration::from_secs(30), recv_json(recv)).await {
            Ok(Ok(reveal)) if text(&reveal, "t") == Ok("join-reveal") => reveal,
            _ => return Ok(()),
        };
        let asking = (|| -> Result<Asking, String> {
            let nonce_j = <[u8; 16]>::try_from(super::util::unhex(text(&reveal, "nj")?, 16)?.as_slice()).map_err(|_| "the nonce is not 16 bytes".to_string())?;
            if !azul_crypto::ct::ct_eq(&pair::commit_of(&nonce_j), &commit) {
                return Err("the nonce is not the one the request committed to".to_string());
            }
            let asking = Asking {
                about,
                suite,
                keys,
                joiner_id: *conn.remote_id().as_bytes(),
                member_id: *self.identity.id().as_bytes(),
                nonce_j,
                nonce_m,
                sig: super::util::unhex(text(&reveal, "sig")?, super::keys::MAX_SIG_BYTES)?,
            };
            asking.verify()?;
            Ok(asking)
        })();
        let asking = match asking {
            Ok(asking) => asking,
            Err(why) => {
                self.say(&format!("a request to join from {} was refused: {why}", session.from));
                return send_json(send, &no(&why)).await;
            }
        };
        let (reply, answer) = oneshot::channel();
        let said = hello.get("listen").and_then(Value::as_u64).and_then(|port| u16::try_from(port).ok());
        let seen = self.dial_address(&asking.joiner_hex(), &session.from, said);
        let handle = match self.add_request(asking, None, seen, Some(reply)) {
            Ok(handle) => handle,
            Err(why) => return send_json(send, &no(&why)).await,
        };
        self.announce(&handle);
        let waited = tokio::select! {
            waited = tokio::time::timeout(self.request_lifetime, answer) => Some(waited),
            _ = conn.closed() => None,
        };
        // a joiner that went away takes its request with it
        let _ = self.take(&handle);
        match waited {
            Some(Ok(Ok(Ok(envelope)))) => send_json(send, &json!({"t": "join-ok", "list": envelope, "hints": self.hints_now()})).await,
            Some(Ok(Ok(Err(why)))) => send_json(send, &no(&why)).await,
            Some(_) => send_json(send, &no("nobody accepted it in time")).await,
            None => Ok(()),
        }
    }

    /// A member forwards a request to the founder (this machine). The code and the fingerprint are computed again here.
    async fn relay_stream(&self, conn: &Connection, session: &Session, send: &mut SendStream, message: &Value) -> Result<(), String> {
        let no = |why: &str| json!({"t": "join-relay-no", "why": why});
        // the role as it is now: the connection may be older than the list
        let Some(member) = self.list_now().ok().and_then(|signed| signed.list.find(&session.remote).cloned()) else {
            return send_json(send, &no("this machine is not a member")).await;
        };
        if self.owner.is_none() {
            return send_json(send, &no("only the machine that holds the owner key does this")).await;
        }
        if member.role == devices::ROLE_AGENT {
            return send_json(send, &no("an agent brings no machine into the network")).await;
        }
        let asking = match pair::read_relay(message, conn.remote_id().as_bytes()) {
            Ok(asking) => asking,
            Err(why) => {
                self.say(&format!("a request to join forwarded by {} was refused: {why}", member.name));
                return send_json(send, &no(&why)).await;
            }
        };
        let (reply, answer) = oneshot::channel();
        let seen = message.get("hint").and_then(Value::as_str).and_then(|text| text.parse::<SocketAddr>().ok());
        let handle = match self.add_request(asking, Some(member.name.clone()), seen, Some(reply)) {
            Ok(handle) => handle,
            Err(why) => return send_json(send, &no(&why)).await,
        };
        self.announce(&handle);
        send_json(send, &json!({"t": "join-relay-seen", "handle": handle})).await?;
        let waited = tokio::select! {
            waited = tokio::time::timeout(self.request_lifetime, answer) => Some(waited),
            _ = conn.closed() => None,
        };
        let _ = self.take(&handle);
        match waited {
            Some(Ok(Ok(Ok(envelope)))) => send_json(send, &json!({"t": "join-relay-ok", "list": envelope, "hints": self.hints_now()})).await,
            Some(Ok(Ok(Err(why)))) => send_json(send, &no(&why)).await,
            Some(_) => send_json(send, &no("nobody accepted it in time")).await,
            None => Ok(()),
        }
    }

    // -------------------------------------------------------------------------------------------------------
    // jobs

    async fn job_stream(self: &Arc<Self>, conn: &Connection, session: &Session, send: &mut SendStream, recv: &mut RecvStream, request: &Value) -> Result<(), String> {
        let reject = |why: &str| json!({"t": "rejected", "why": why});
        let refuse = |why: &Refusal| json!({"t": "rejected", "why": why.to_string(), "refusal": why.to_json()});
        let Some(device) = session.device.clone() else {
            return send_json(send, &reject("this machine is not paired")).await;
        };
        let envelope = request.get("job").ok_or("a job request without a job")?;
        let now = now_s();
        let body = match signed::open(envelope, &device, &self.identity.id_hex(), &session.remote, now) {
            Ok(body) => body,
            Err(why) => {
                self.say(&format!("refused a job from {}: {why}", device.name));
                return send_json(send, &reject(&why)).await;
            }
        };
        let mut spec = Spec::parse(&body.spec);
        spec.command = crate::tool_use::received_command(&spec.command);
        // the settings of this machine come before the nonce, the secrets and the files
        if let Err(why) = self.takes(&device.id, &spec.command) {
            self.say(&format!("refused a job from {}: {why}", device.name));
            return send_json(send, &refuse(&why)).await;
        }
        if spec.command.trim().is_empty() || spec.command.len() > MAX_COMMAND_BYTES || spec.tools.len() > MAX_TOOLS {
            return send_json(send, &reject("the job has no command, a command over the cap or too many tools")).await;
        }
        let (places, most) = if crate::ci_ask::is_ask(&spec.command) { (&self.ci_jobs, self.ci_slots) } else { (&self.jobs, MAX_JOBS) };
        let Ok(permit) = places.clone().try_acquire_owned() else {
            return send_json(send, &reject(&format!("the box runs {most} jobs already"))).await;
        };
        // the nonce is taken last: a job the box refuses for a reason of its own (a full box, a bad command) leaves the table as it was
        let taken = locked(&self.nonces).take(&body.nonce, body.expires, now, &device.id);
        if let Err(why) = taken {
            self.say(&format!("refused a job from {}: {why}", device.name));
            return send_json(send, &reject(&why)).await;
        }
        let secrets = match &body.sealed {
            None => azlin_secrets::Zeroizing::new(Vec::new()),
            Some(sealed) => {
                let opened = super::util::unhex(text(request, "sealed").unwrap_or(""), MAX_CONTROL / 2)
                    .and_then(|bytes| locked(&self.seal_keys).open(&self.identity.id_hex(), &device.id, sealed, &bytes, &body.tree, &body.spec));
                let pack = match opened {
                    Ok(pack) => pack,
                    Err(why) => {
                        self.say(&format!("refused a job from {}: {why}", device.name));
                        return send_json(send, &reject(&why)).await;
                    }
                };
                if let Err(why) = self.may_have(&spec.command, &pack) {
                    self.say(&format!("refused a job from {}: {why}", device.name));
                    return send_json(send, &refuse(&why)).await;
                }
                pack
            }
        };
        send_json(send, &json!({"t": "accepted"})).await?;
        self.say(&format!("job from {}: {}", device.name, crate::textfmt::one_line(spec.command.lines().next().unwrap_or(""), 200)));
        let failed = |why: String| json!({"t": "failed", "why": why, "ran": false});
        let ended = |why: &Refusal, ran: bool| json!({"t": "failed", "why": why.to_string(), "refusal": why.to_json(), "ran": ran});
        let files = match self.take_files(conn, &body.tree, &spec).await {
            Ok(files) => files,
            Err(why) => {
                self.say(&format!("the job's files did not come: {why}"));
                return send_json(send, &failed(why)).await;
            }
        };
        send_log(send, format!("[box {}] {} files are here, starting\n", self.name, files.entries.len()).as_bytes()).await?;
        // the files may have come for a while, and the settings of now count
        let still = self.member_still(&device.id).and_then(|()| self.takes(&device.id, &spec.command)).and_then(|()| self.may_have(&spec.command, &secrets));
        if let Err(why) = still {
            self.say(&format!("a job from {} does not start: {why}", device.name));
            return send_json(send, &ended(&why, false)).await;
        }
        let manifest = Arc::new(files);
        let blob_store = self.blobs.clone();
        let exec = self.exec.clone();
        let spec_for_exec = spec.clone();
        let sender = device.id.clone();
        let started = tokio::task::spawn_blocking(move || {
            let mut fill = |work: &Path| blobs::materialize(&manifest, &blob_store, work);
            exec.start_with(&spec_for_exec, &secrets, &sender, &mut fill)
        })
        .await
        .map_err(s)?;
        let mut running = match started {
            Ok(running) => running,
            Err(why) => {
                self.say(&format!("the job did not start: {why}"));
                return send_json(send, &failed(why)).await;
            }
        };
        let code = running.code();
        // out of the lock before anything is sent
        let noted = {
            let goes_on = |code: &str| self.exec.open(code).is_some_and(|mut running| running.finished().is_none());
            locked(&self.senders).note(&code, &device.id, &goes_on)
        };
        if let Err(why) = noted {
            // nobody could end it when its sender goes out
            self.say(&format!("job {code} of {} ends, because its sender could not be noted: {why}", device.name));
            self.stop(running.as_mut());
            return send_json(send, &ended(&Refusal::Unreadable(Fault::System(why)), true)).await;
        }
        // a sender that went out while the job started: whoever looked for its jobs before this line did not find this one
        if let Err(why) = self.member_still(&device.id).and_then(|()| self.takes_from(&device.id)) {
            self.say(&format!("job {code} of {} ends: {why}", device.name));
            self.stop(running.as_mut());
            return send_json(send, &ended(&why, true)).await;
        }
        let told = send_json(send, &json!({"t": "started", "job": code})).await;
        if body.detach {
            // the job is the box's now: it goes on whatever the submitter does
            let me = self.clone();
            tokio::spawn(async move { me.watch_alone(running, permit).await });
            return Ok(());
        }
        if let Err(why) = told {
            self.stop(running.as_mut());
            return Err(why);
        }
        self.follow(conn, session, send, recv, &mut running, Tail { offset: 0, ends_with_connection: true, pack: false }).await
    }

    /// A job that runs on its own: the box looks at it until it has ended (and stops it when it runs too long). The place it holds
    /// among the jobs the box runs at once is free again after that.
    async fn watch_alone(&self, mut running: Box<dyn Running>, permit: tokio::sync::OwnedSemaphorePermit) {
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
    async fn follow(&self, conn: &Connection, session: &Session, send: &mut SendStream, recv: &mut RecvStream, running: &mut Box<dyn Running>, tail: Tail) -> Result<(), String> {
        let Tail { mut offset, ends_with_connection, pack } = tail;
        let began = Instant::now();
        let mut tick = tokio::time::interval(LOG_POLL);
        let mut over_time = false;
        let mut sent_at: Option<Instant> = None;
        let finished: Finished = loop {
            tokio::select! {
                _ = tick.tick() => {}
                _ = conn.closed() => {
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
                let sent = if pack { send_log_packed(send, &bytes).await } else { send_log(send, &bytes).await };
                if sent.is_err() {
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
                send_log(send, format!("[box {}] the job ran over {} hours and was cancelled\n", self.name, MAX_JOB_S / 3600).as_bytes()).await?;
            }
        };
        let outputs = tokio::task::spawn_blocking({
            let finished = finished.clone();
            move || list_outputs(&finished)
        })
        .await
        .map_err(s)?;
        let (entries, paths) = match outputs {
            Ok(pair) => pair,
            Err(why) => {
                send_log(send, format!("[box {}] the files of the job do not come back: {why}\n", self.name).as_bytes()).await?;
                (Vec::new(), Vec::new())
            }
        };
        // a list that is too long for one message goes as a file of its own, by its hash
        let listed = (entries.len() > MAX_LISTED_OUTPUTS)
            .then(|| -> Result<(String, u64), String> {
                let bytes = serde_json::to_vec(&json!({"v": 1, "files": entries})).map_err(s)?;
                Ok((self.blobs.put(&bytes)?, bytes.len() as u64))
            })
            .transpose()?;
        if let Ok(mut served) = session.served.lock() {
            for (id, path) in paths {
                served.insert(id, path);
            }
            if let Some((id, _)) = &listed {
                served.insert(id.clone(), self.blobs.path(id));
            }
        }
        let mut done = json!({"t": "done", "status": finished.status, "exit": finished.exit, "outputs": [], "seconds": finished.seconds});
        match listed {
            Some((id, size)) => done["outputs_file"] = json!({"h": id, "s": size}),
            None => done["outputs"] = json!(entries),
        }
        send_json(send, &done).await?;
        // the submitter fetches the files, then says so; the files are served on other streams of this connection
        if matches!(tokio::time::timeout(Duration::from_secs(1800), recv_json(recv)).await, Ok(Ok(_))) {
            running.fetched();
        }
        if let Ok(mut served) = session.served.lock() {
            served.clear();
        }
        Ok(())
    }

    /// A signed message about a job that was sent: its state, its log from a byte on, or its end. Only the machine that
    /// sent the job is answered.
    async fn control_stream(&self, conn: &Connection, session: &Session, send: &mut SendStream, recv: &mut RecvStream, request: &Value) -> Result<(), String> {
        let reject = |why: &str| json!({"t": "rejected", "why": why});
        let Some(device) = session.device.clone() else {
            return send_json(send, &reject("this machine is not paired")).await;
        };
        let envelope = request.get("req").ok_or("a control request without a message")?;
        let now = now_s();
        let control = match signed::open_control(envelope, &device, &self.identity.id_hex(), &session.remote, now) {
            Ok(control) => control,
            Err(why) => {
                self.say(&format!("refused a message from {}: {why}", device.name));
                return send_json(send, &reject(&why)).await;
            }
        };
        let taken = locked(&self.nonces).take(&control.nonce, control.expires, now, &device.id);
        if let Err(why) = taken {
            self.say(&format!("refused a message from {}: {why}", device.name));
            return send_json(send, &reject(&why)).await;
        }
        let sender = locked(&self.senders).of(&control.job);
        match sender {
            Some(sender) if sender == device.id => {}
            Some(_) => return send_json(send, &reject(&format!("the job {} was sent by another machine: only that machine follows or stops it", control.job))).await,
            None => return send_json(send, &reject(&format!("this box has no record of a job {} that any machine sent", control.job))).await,
        }
        let Some(mut running) = self.exec.open(&control.job) else {
            return send_json(send, &reject(&format!("this box has no job {} (its folder was cleaned)", control.job))).await;
        };
        running.heard();
        match control.op.as_str() {
            "attach" => {
                send_json(send, &json!({"t": "attached", "job": control.job})).await?;
                self.follow(conn, session, send, recv, &mut running, Tail { offset: control.offset, ends_with_connection: false, pack: control.pack }).await
            }
            "cancel" => {
                self.say(&format!("{} stops job {}", device.name, control.job));
                let (mut running, stopped) = tokio::task::spawn_blocking(move || {
                    let stopped = running.cancel();
                    (running, stopped)
                })
                .await
                .map_err(s)?;
                if let Err(fault) = stopped {
                    return send_json(send, &reject(&format!("the job {} was not told to stop: {fault}", control.job))).await;
                }
                send_json(send, &state_message(&control.job, running.finished())).await
            }
            _ => send_json(send, &state_message(&control.job, running.finished())).await,
        }
    }

    /// The manifest of the job's tree and every file and tool it needs, from the submitter.
    async fn take_files(&self, conn: &Connection, tree: &str, spec: &Spec) -> Result<Manifest, String> {
        let mut keep: HashSet<String> = HashSet::new();
        keep.insert(tree.to_string());
        if !self.blobs.has(tree) {
            let size = blobs::stat(conn, tree).await?;
            if size > 64 << 20 {
                return Err(format!("the list of files is {} MiB; the most is 64 MiB", size >> 20));
            }
            blobs::make_room(&self.blobs, size, self.limit_bytes, &keep)?;
            blobs::fetch(conn, &self.blobs, &[Want { id: tree.to_string(), size }], &mut |_done: u64, _total: u64| {}).await?;
        }
        let manifest = Manifest::parse(&self.blobs.read(tree, 64 << 20)?)?;
        let wants = manifest.wants();
        let mut need = 0u64;
        for want in &wants {
            keep.insert(want.id.clone());
            if !self.blobs.has(&want.id) {
                need = need.saturating_add(want.size);
            }
        }
        // the tools the box lacks, as files by hash first
        let mut tool_wants = Vec::new();
        if let Some(store) = &self.store {
            // the list of this machine decides, whatever the submitter sends; the look at a newer list blocks
            let (own, tools) = (store.clone(), spec.tools.clone());
            tokio::task::spawn_blocking(move || crate::tool_use::judge_handed(&own, &tools)).await.map_err(|e| format!("the tools of the job: {e}"))??;
            for used in &spec.tools {
                if crate::tool_use::has(store, used) {
                    continue;
                }
                if !blobs::valid_id(&used.digest) {
                    return Err(format!("the tool {} has no sha384 digest", used.name));
                }
                let size = blobs::stat(conn, &used.digest).await?;
                need = need.saturating_add(size);
                keep.insert(used.digest.clone());
                tool_wants.push(Want { id: used.digest.clone(), size });
            }
        } else if !spec.tools.is_empty() {
            return Err("this box has no tool store".to_string());
        }
        blobs::make_room(&self.blobs, need, self.limit_bytes, &keep)?;
        let mut all = wants;
        all.extend(tool_wants.iter().cloned());
        if all.iter().any(|w| !self.blobs.has(&w.id)) {
            self.say(&format!("fetching {} files ({} MiB) from the submitter", all.len(), need >> 20));
        }
        blobs::fetch(conn, &self.blobs, &all, &mut |_done: u64, _total: u64| {}).await?;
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

/// A task that ends with the value.
struct Ending(tokio::task::JoinHandle<()>);

impl Drop for Ending {
    fn drop(&mut self) {
        self.0.abort();
    }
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

/// What a box says of a job: `running`, or how it ended.
fn state_message(code: &str, finished: Option<Finished>) -> Value {
    match finished {
        Some(finished) => json!({"t": "job-state", "job": code, "status": finished.status, "exit": finished.exit, "seconds": finished.seconds}),
        None => json!({"t": "job-state", "job": code, "status": "running", "exit": Value::Null, "seconds": 0}),
    }
}

/// The files a job wrote: for each its entry of the answer and where it is.
type Outputs = (Vec<Value>, Vec<(String, std::path::PathBuf)>);

fn list_outputs(finished: &Finished) -> Result<Outputs, String> {
    if finished.outputs.len() > MAX_OUTPUT_FILES {
        return Err(format!("the job wrote {} files; at most {MAX_OUTPUT_FILES} come back", finished.outputs.len()));
    }
    let mut entries = Vec::new();
    let mut paths = Vec::new();
    let mut total = 0u64;
    for name in &finished.outputs {
        let path = finished.work.join(name);
        let meta = std::fs::symlink_metadata(&path).map_err(|e| format!("{name}: {e}"))?;
        if !meta.is_file() {
            continue;
        }
        total = total.saturating_add(meta.len());
        if total > MAX_OUTPUT_BYTES {
            return Err(format!("the files of the job are over {} GiB; none come back", MAX_OUTPUT_BYTES >> 30));
        }
        let id = blobs::id_of_file(&path)?;
        #[cfg(unix)]
        let exec = {
            use std::os::unix::fs::PermissionsExt;
            meta.permissions().mode() & 0o111 != 0
        };
        #[cfg(not(unix))]
        let exec = false;
        entries.push(json!({"p": name, "h": id, "s": meta.len(), "x": exec}));
        paths.push((id, path));
    }
    Ok((entries, paths))
}

#[cfg(test)]
#[path = "serve_test.rs"]
mod tests;
