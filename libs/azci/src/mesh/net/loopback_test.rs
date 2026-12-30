//! The mesh in one process: two or three iroh endpoints on the loopback of this machine, no local network, no Wasmer. A shell
//! stands where the runner stands (the seam is `exec::Executor`). Proves: a new machine joins only when a person accepts, a
//! signed job runs on the other machine, its log streams back, its exit code and its files come back, and the box refuses an
//! unknown device, an expired job and a replayed nonce; the founder rule and the relay of a request. The search of the
//! local network (mDNS) is NOT proven here: it needs two machines.

use std::{
    collections::HashMap,
    fs,
    net::SocketAddr,
    ops::{Deref, DerefMut},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use azlin_mesh::{
    door::{Begun as DoorBegun, Caller as DoorCaller, Door},
    Id,
};
use iroh::EndpointId;
use serde_json::{json, Value};

use crate::scratch::Held;
use crate::{
    clock::now_s,
    end::Cause,
    file_worker::Worker,
    job::{Job, Spec, Status, Store},
    mesh::listener::LetsIn,
    remote::{self, Late, Record},
};

use super::{
    blobs::{self, BlobStore},
    client::{self, Announced, Caller, Direct, Files, Follow, JoinWant, Results, Target},
    endpoint::{self, Lan},
    exec::{Executor, Finished, Running},
    keys::{self, Identity, DOMAIN_JOIN},
    link::{Heard, Link, Question, Row, Why},
    members::{self, Role, View},
    network,
    pair::{self, About, Asking},
    release,
    remote::{follow_in, late_word, Setup},
    scratch, scratch_home, signed,
    serve::{Config, Server},
    stranger,
    talk::{Ask, Begun, JobStatus, Outputs, Said},
    util::Home,
};

// ---------------------------------------------------------------------------------------------------------------
// a shell in place of the runner

struct ShellExecutor {
    base: crate::scratch::Scratch,
    started: AtomicU32,
    /// How often somebody asked for a job by its code.
    opened: AtomicU32,
    /// The jobs by code: a job is found again from its code, as the runner finds it in its store.
    jobs: Mutex<HashMap<String, Shell>>,
}

impl ShellExecutor {
    fn new(name: &str) -> Arc<ShellExecutor> {
        Arc::new(ShellExecutor { base: scratch(name), started: AtomicU32::new(0), opened: AtomicU32::new(0), jobs: Mutex::new(HashMap::new()) })
    }

    fn started(&self) -> u32 {
        self.started.load(Ordering::SeqCst)
    }
}

/// The shell of a job. It leads a process group of its own, and the group ends with the last holder of the shell, so that the
/// programs of a job (a `sleep`, say) stay below the test that started them.
struct Guest(Child);

impl Deref for Guest {
    type Target = Child;

    fn deref(&self) -> &Child {
        &self.0
    }
}

impl DerefMut for Guest {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

impl Drop for Guest {
    fn drop(&mut self) {
        crate::system::kill_own_group(self.0.id());
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[derive(Clone)]
struct Shell {
    code: String,
    child: Arc<Mutex<Guest>>,
    cancelled: Arc<AtomicBool>,
    work: PathBuf,
    log: PathBuf,
    began: Instant,
}

impl Executor for ShellExecutor {
    fn worker(&self) -> Result<Worker, String> {
        Ok(Worker::locked())
    }

    fn start(&self, spec: &Spec, fill: &mut dyn FnMut(&Path) -> Result<(), String>) -> Result<Box<dyn Running>, String> {
        let number = self.started.fetch_add(1, Ordering::SeqCst);
        let dir = self.base.join(format!("job-{number}"));
        let work = dir.join("work");
        fs::create_dir_all(&work).map_err(|e| e.to_string())?;
        fill(&work)?;
        let log = dir.join("log.txt");
        let file = fs::File::create(&log).map_err(|e| e.to_string())?;
        let err = file.try_clone().map_err(|e| e.to_string())?;
        let mut command = Command::new("sh");
        // a native job is a question, and this runner has no box for its command
        let script = crate::native_sent::Ask::parse(&spec.command).map_or_else(|_| spec.command.clone(), |ask| ask.command);
        command.arg("-c").arg(script).current_dir(&work).stdout(Stdio::from(file)).stderr(Stdio::from(err));
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let child = Guest(command.spawn().map_err(|e| e.to_string())?);
        let shell = Shell { code: format!("job-{number}"), child: Arc::new(Mutex::new(child)), cancelled: Arc::new(AtomicBool::new(false)), work, log, began: Instant::now() };
        self.jobs.lock().unwrap().insert(shell.code.clone(), shell.clone());
        Ok(Box::new(shell))
    }

    fn open(&self, code: &str) -> Option<Box<dyn Running>> {
        self.opened.fetch_add(1, Ordering::SeqCst);
        self.jobs.lock().unwrap().get(code).cloned().map(|shell| Box::new(shell) as Box<dyn Running>)
    }
}

fn files_below(root: &Path, base: &Path, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(root) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            files_below(&path, base, out);
        } else if let Ok(relative) = path.strip_prefix(base) {
            out.push(relative.to_string_lossy().replace('\\', "/"));
        }
    }
}

impl Running for Shell {
    fn code(&self) -> String {
        self.code.clone()
    }

    fn read_log(&self, offset: u64) -> Vec<u8> {
        let Ok(bytes) = fs::read(&self.log) else { return Vec::new() };
        bytes.get(offset as usize..).unwrap_or_default().to_vec()
    }

    fn finished(&mut self) -> Option<Finished> {
        let status = self.child.lock().unwrap().try_wait().ok()??;
        let mut outputs = Vec::new();
        files_below(&self.work.join("out"), &self.work, &mut outputs);
        let ended = if self.cancelled.load(Ordering::SeqCst) {
            JobStatus::Cancelled
        } else if status.success() {
            JobStatus::Passed
        } else {
            JobStatus::Failed
        };
        Some(Finished { status: ended, exit: status.code(), work: self.work.clone(), outputs, seconds: self.began.elapsed().as_secs() })
    }

    fn cancel(&mut self) -> Result<(), crate::refusal::Fault> {
        self.cancelled.store(true, Ordering::SeqCst);
        let mut child = self.child.lock().unwrap();
        crate::system::kill_own_group(child.id());
        let _ = child.kill();
        let _ = child.wait();
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------------------------
// machines

/// A serving machine on the loopback.
struct Node {
    home: Home,
    server: Arc<Server>,
    id: Id,
    dial: EndpointId,
    addr: SocketAddr,
    _endpoint: iroh::Endpoint,
}

/// A home with a new mesh in it: this machine is the founder.
fn founder_home(name: &str) -> Held<Home> {
    let keep2 = scratch(name);
    let home = Home::at(keep2.to_path_buf());
    let identity = keys::load_or_create(&home).unwrap();
    let owner = keys::create_owner(&home).unwrap();
    let _ = members::found(&home, &owner, &identity, name, "home").unwrap();
    Held::new(home, keep2)
}

/// A home with a new network of this name: this machine holds the owner key.
fn founder_home_in(folder: &str, network: &str) -> Held<Home> {
    let keep3 = scratch(folder);
    let home = Home::at(keep3.to_path_buf());
    let identity = keys::load_or_create(&home).unwrap();
    let owner = keys::create_owner(&home).unwrap();
    let _ = members::found(&home, &owner, &identity, folder, network).unwrap();
    Held::new(home, keep3)
}

/// The members as the machine has them now.
fn view(home: &Home) -> View {
    members::load(home).unwrap().expect("the machine is in a network").1
}

/// The names of the list of a machine, in its order.
fn names_of(home: &Home) -> Vec<String> {
    view(home).members.into_iter().map(|member| member.name).collect()
}

async fn serve(home: Home, name: &str, exec: Arc<dyn Executor>, lifetime: Duration) -> Node {
    let for_bind = keys::load_or_create(&home).unwrap();
    let bound = endpoint::bind(&for_bind, None, Lan::Off).await.unwrap();
    serve_on(home, name, exec, lifetime, bound).await
}

/// A serving machine on the endpoint `bound`.
async fn serve_on(home: Home, name: &str, exec: Arc<dyn Executor>, lifetime: Duration, bound: endpoint::Bound) -> Node {
    let identity = keys::load_or_create(&home).unwrap();
    let owner = keys::load_owner(&home).unwrap();
    let (id, dial) = (identity.id(), identity.dial());
    let config = Config { home: home.clone(), identity, owner, name: name.to_string(), exec, store: None, limit_bytes: 1 << 30, request_lifetime: lifetime, quiet: true };
    let server = Server::new(config).unwrap();
    let port = endpoint::port_of(&bound.endpoint).unwrap();
    tokio::spawn(server.clone().run(bound.endpoint.clone()));
    tokio::spawn(server.clone().watch());
    Node { home, server, id, dial, addr: SocketAddr::from(([127, 0, 0, 1], port)), _endpoint: bound.endpoint }
}

async fn until<T>(what: &str, mut look: impl FnMut() -> Option<T>) -> T {
    for _ in 0..300 {
        if let Some(found) = look() {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out waiting for {what}");
}

/// A new machine asks `node` to let it join and the person accepts as soon as the request shows. The lines the joiner
/// printed come back with the machine.
async fn join_and_accept(node: &Node, name: &str) -> (Home, Identity, Vec<String>, crate::scratch::Scratch) {
    let keep4 = scratch(&format!("{name}-home"));
    let home = Home::at(keep4.to_path_buf());
    let identity = keys::load_or_create(&home).unwrap();
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let writer = seen.clone();
    let mut say = move |line: &str| writer.lock().unwrap().push(line.to_string());
    let joiner = client::join(&home, &identity, Some(name), Some(Direct { id: node.dial, addr: node.addr }), None, Duration::from_secs(60), &mut say);
    let server = node.server.clone();
    let person = async {
        let (handle, ..) = until("the request to join", || server.waiting().into_iter().next()).await;
        server.decide(&handle, "accept").await.unwrap();
    };
    let (joined, ()) = tokio::join!(joiner, person);
    joined.unwrap();
    let lines = seen.lock().unwrap().clone();
    (home, identity, lines, keep4)
}

/// A new machine joins `founder` and says the port it serves on (the person accepts as soon as the request shows), then it serves
/// on that port.
async fn join_serving(founder: &Node, name: &str) -> (Node, crate::scratch::Scratch) {
    let keep = scratch_home(name);
    let home = Home::at(keep.to_path_buf());
    let identity = keys::load_or_create(&home).unwrap();
    // the endpoint takes its port from the system first and holds it, so no other test can take the port the joiner announces
    let bound = endpoint::bind(&identity, None, Lan::Off).await.unwrap();
    let port = endpoint::port_of(&bound.endpoint).unwrap();
    let want = JoinWant { network: None, id: None, listen: Some(port) };
    let (mut confirm, mut say) = (|_: &Announced| Ok(()), |_: &str| {});
    let joiner = client::join_with(&home, &identity, &want, Some(name), Some(Direct { id: founder.dial, addr: founder.addr }), None, Duration::from_secs(60), &mut confirm, &mut say);
    let server = founder.server.clone();
    let person = async {
        let (handle, ..) = until("the request to join", || server.waiting().into_iter().next()).await;
        server.decide(&handle, "accept").await.unwrap();
    };
    let (joined, ()) = tokio::join!(joiner, person);
    joined.unwrap().keep(&home).unwrap();
    let node = serve_on(home, name, ShellExecutor::new(&format!("{name}-exec")), Duration::from_secs(60), bound).await;
    // It asks the others for a newer list before it answers anybody. A test that changes a list or an address next would meet that question half way.
    caller_of(&founder.home).await.call(&target_of(&node)).await.unwrap().close();
    (node, keep)
}

/// The name a machine answers with when `from` asks it how it is, using only the addresses `from` holds.
async fn ping_by_hints(from: &Node, to: &Node) -> String {
    let caller = caller_of(&from.home).await;
    let target = Target { hints: client::hints_of(&from.home, &to.id.to_string()), ..target_of(to) };
    let link = caller.call(&target).await.unwrap();
    let pong = caller.ping(&link).await.unwrap();
    link.close();
    pong.about["name"].as_str().unwrap().to_string()
}

fn tree_with(top: &Path, text: &str) -> Files {
    fs::create_dir_all(top).unwrap();
    fs::write(top.join("input.txt"), text).unwrap();
    let (manifest, paths) = blobs::build_manifest(Worker::locked(), top, &["input.txt".to_string()]).unwrap();
    Files { manifest, paths, tools: Vec::new() }
}

fn job(command: &str) -> Spec {
    Spec { command: command.to_string(), ..Spec::default() }
}

// ---------------------------------------------------------------------------------------------------------------
// the proofs

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_machine_joins_only_when_a_person_accepts_then_a_job_runs_and_comes_back() {
    let exec = ShellExecutor::new("loop1-exec");
    let kept101 = founder_home("loop1-box");
    let box_node = serve(kept101.clone(), "box", exec.clone(), Duration::from_secs(60)).await;

    // the new machine asks; nothing is accepted by itself
    let keep5 = scratch("loop1-mac");
    let home = Home::at(keep5.to_path_buf());
    let lap = keys::load_or_create(&home).unwrap();
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let writer = seen.clone();
    let mut say = move |line: &str| writer.lock().unwrap().push(line.to_string());
    let joiner = client::join(&home, &lap, Some("mac"), Some(Direct { id: box_node.dial, addr: box_node.addr }), None, Duration::from_secs(60), &mut say);
    let server = box_node.server.clone();
    let person = async {
        let (handle, name, code, fp) = until("the request to join", || server.waiting().into_iter().next()).await;
        assert_eq!((handle.as_str(), name.as_str()), ("mac", "mac"));
        tokio::time::sleep(Duration::from_millis(700)).await;
        assert_eq!(server.waiting().len(), 1, "the request is still waiting for the person");
        assert!(view(&box_node.home).find(&lap.id()).is_none(), "not a member before the person accepts");
        let shown = seen.lock().unwrap().join("\n");
        assert!(shown.contains(&code), "the joiner shows the code {code}: {shown}");
        assert!(shown.contains(&fp), "the joiner shows the fingerprint {fp}: {shown}");
        assert!(server.said().iter().any(|l| l.contains("wants to join") && l.contains(&code) && l.contains(&fp)), "the box shows the same two");
        // a member that is not the founder would be refused here; the founder accepts
        server.decide(&handle, "accept").await.unwrap()
    };
    let (joined, accepted) = tokio::join!(joiner, person);
    let list = joined.unwrap();
    assert!(accepted.contains("accepted"), "{accepted}");
    assert_eq!(list.serial, 2);
    assert_eq!(list.find(&lap.id()).unwrap().role, Role::Member);
    let here = view(&home);
    assert_eq!((here.serial, here.members), (list.serial, list.members), "the joiner kept the list");
    assert!(server.waiting().is_empty());

    // a signed job runs on the box, the log streams back, the exit code and the files come back
    let (caller, conn) = dial(&home, &box_node).await;
    let pong = caller.ping(&conn).await.unwrap().about;
    assert_eq!(pong["epoch"], json!(2));
    let kvm = crate::kvm::probe();
    assert_eq!(pong["kvm"], json!(kvm.usable), "the pong carries the answer of the probe of the box");
    assert_eq!(pong["kvm_why"], json!(kvm.why));
    let store = BlobStore::open(home.blobs_dir()).unwrap();
    let out = scratch("loop1-out");
    let mut log: Vec<u8> = Vec::new();
    let spec = job("cat input.txt; mkdir -p out; echo built > out/result.txt; echo second line");
    let keep6 = scratch("loop1-tree");
    let outcome = client::submit(&conn, &lap, &store, tree_with(&keep6, "hello from the mac\n"), &spec, Some(Results { to: &out, worker: &Ok(Worker::locked()) }), now_s(), &mut log).await.unwrap();
    assert_eq!((outcome.status, outcome.exit, outcome.files), (JobStatus::Passed, Some(0), 1));
    let log = String::from_utf8_lossy(&log).to_string();
    assert!(log.contains("hello from the mac") && log.contains("second line"), "{log}");
    assert_eq!(fs::read_to_string(out.join("out/result.txt")).unwrap().trim(), "built");

    // the exit code is the job's
    let keep7 = scratch("loop1-tree2");
    let failing = client::submit(&conn, &lap, &store, tree_with(&keep7, "x"), &job("echo bad; exit 7"), None, now_s(), &mut Vec::<u8>::new()).await.unwrap();
    assert_eq!((failing.status, failing.exit), (JobStatus::Failed, Some(7)));
    assert_eq!(exec.started(), 2);
    conn.close();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_box_refuses_an_unknown_device_an_expired_job_and_a_replayed_nonce() {
    let exec = ShellExecutor::new("loop2-exec");
    let kept102 = founder_home("loop2-box");
    let box_node = serve(kept102.clone(), "box", exec.clone(), Duration::from_secs(60)).await;
    let (home, lap, _, _kept) = join_and_accept(&box_node, "mac").await;
    let box_id = box_node.id.to_string();
    let (_caller, conn) = dial(&home, &box_node).await;
    let store = BlobStore::open(home.blobs_dir()).unwrap();

    // (a) a machine that is not in the list, and has a copy of it
    let (stranger_home, _kept8) = with_a_copy_of_the_list("loop2-stranger", &box_node);
    let why = refused_by(&stranger_home, &box_node).await;
    assert!(why.contains("list of members"), "{why}");
    until("the box to say it refused the stranger", || box_node.server.said().iter().any(|l| l.contains("refused a connection")).then_some(())).await;

    // (b) a job that expired (signed 1000 seconds ago, valid for 300)
    let keep10 = scratch("loop2-tree-b");
    let expired = client::submit(&conn, &lap, &store, tree_with(&keep10, "x"), &job("echo no"), None, now_s() - 1000, &mut Vec::<u8>::new()).await.unwrap_err();
    assert!(expired.begun == Begun::No && expired.why.contains("expired"), "{expired:?}");

    // (c) the same signed envelope twice: the first is taken (it fails to find its files), the second is a replay
    let tree = format!("sha384:{}", "1".repeat(96));
    let body = signed::new_body(&lap, &box_id, &tree, &job("echo replayed").to_text(), now_s()).unwrap();
    let envelope = signed::sign(&lap, &body).unwrap();
    let (_first_caller, first) = dial(&home, &box_node).await;
    let answer = first_word_of(&first, &lap, &envelope).await;
    assert!(matches!(answer, Said::Accepted), "{answer:?}");
    first.close();
    let (_second_caller, second) = dial(&home, &box_node).await;
    let answer = first_word_of(&second, &lap, &envelope).await;
    assert!(matches!(&answer, Said::Rejected { why } if why.contains("sent before")), "{answer:?}");

    assert_eq!(exec.started(), 0, "none of the three ran anything");
    conn.close();
}

/// A folder with a copy of the list of `node`, and a key that is not in it.
fn with_a_copy_of_the_list(name: &str, node: &Node) -> (Home, crate::scratch::Scratch) {
    let keep = scratch(name);
    let home = Home::at(keep.to_path_buf());
    let list = view(&node.home);
    let text = fs::read_to_string(node.home.members_file()).unwrap();
    let _ = members::accept_first(&home, &list.name, &list.owner, &text).unwrap();
    (home, keep)
}

/// What the machine of `home`, which is no member of the network of `node`, hears from it.
async fn refused_by(home: &Home, node: &Node) -> String {
    let caller = caller_of(home).await;
    match caller.call(&target_of(node)).await {
        Err(none) => none.to_string(),
        // the machine that calls has proved itself last: it hears at its first question that it is refused
        Ok(link) => caller.ping(&link).await.map(|pong| pong.about).expect_err("a stranger got an answer"),
    }
}

/// Sends a signed job as it is and gives the first word of the answer.
async fn first_word_of(link: &Link, identity: &Identity, envelope: &Value) -> Said {
    let body = serde_json::to_vec(envelope).unwrap();
    let mut talk = link.talk().await.unwrap();
    talk.put(&Ask::Job { keys: identity.keys_hex(), envelope: body.len() }, &body).await.unwrap();
    match talk.hear(Duration::from_secs(20)).await.unwrap() {
        Heard::Said(said) => said,
        other => panic!("no word came: {other:?}"),
    }
}

/// What a joiner would send to the member `member`, signed with its own key.
fn asking_of(joiner: &Identity, member: &Node) -> Asking {
    let mut asking = Asking {
        about: About::this_machine("third"),
        keys: joiner.verify.clone(),
        joiner_dial: joiner.dial(),
        member_id: member.id,
        member_dial: member.dial,
        bind: [7; 32],
        nonce_j: pair::nonce().unwrap(),
        nonce_m: pair::nonce().unwrap(),
        sig: Vec::new(),
    };
    asking.sig = keys::sign(joiner, DOMAIN_JOIN, &asking.transcript().bytes()).unwrap();
    asking
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_founder_accepts_a_member_forwards_the_request_unchanged_and_a_relay_that_alters_it_is_refused() {
    let exec = ShellExecutor::new("loop3-exec");
    let kept103 = founder_home("loop3-founder");
    let founder = serve(kept103.clone(), "founder", exec.clone(), Duration::from_secs(60)).await;

    // a first member joins the founder, then serves too
    let (member_home, _member_identity, _, _kept) = join_and_accept(&founder, "member").await;
    let member = serve(member_home, "member", exec.clone(), Duration::from_secs(60)).await;

    // a third machine asks the member
    let keep11 = scratch("loop3-third");
    let home = Home::at(keep11.to_path_buf());
    let third = keys::load_or_create(&home).unwrap();
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let writer = seen.clone();
    let mut say = move |line: &str| writer.lock().unwrap().push(line.to_string());
    let joiner = client::join(&home, &third, Some("third"), Some(Direct { id: member.dial, addr: member.addr }), None, Duration::from_secs(60), &mut say);
    let (member_server, founder_server) = (member.server.clone(), founder.server.clone());
    let people = async {
        let (handle, _, code, fp) = until("the request at the member", || member_server.waiting().into_iter().next()).await;
        // the member is not the founder: it cannot accept, it can ask
        let error = member_server.decide(&handle, "accept").await.unwrap_err();
        assert!(error.contains("holds the owner key"), "{error}");
        assert_eq!(member_server.waiting().len(), 1, "a refused accept leaves the request open");
        let asked = member_server.decide(&handle, "ask").await.unwrap();
        assert!(asked.contains("founder"), "{asked}");
        // the founder shows the SAME code and fingerprint
        let (founder_handle, _, founder_code, founder_fp) = until("the request at the founder", || founder_server.waiting().into_iter().next()).await;
        assert_eq!((founder_code.as_str(), founder_fp.as_str()), (code.as_str(), fp.as_str()));
        tokio::time::sleep(Duration::from_millis(500)).await;
        let shown = seen.lock().unwrap().join("\n");
        assert!(shown.contains(&code) && shown.contains(&fp), "the joiner shows the same two: {shown}");
        assert!(founder_server.said().iter().any(|l| l.contains("forwarded by member")), "the founder says who forwarded it");
        // nobody but the founder can say yes: the member's own attempt to accept it after asking stays refused
        assert!(member_server.decide(&handle, "accept").await.is_err());
        founder_server.decide(&founder_handle, "accept").await.unwrap();
    };
    let (joined, ()) = tokio::join!(joiner, people);
    let list = joined.unwrap();
    assert_eq!(list.serial, 3);
    assert!(list.find(&third.id()).is_some());
    until("the member to have the new list", || (view(&member.home).serial == 3).then_some(())).await;
    assert_eq!(view(&founder.home).serial, 3);

    // a relay that alters the code is refused by the founder, and nothing is left open
    let fourth = Identity::generate().unwrap();
    let asking = asking_of(&fourth, &member);
    let relayed = |code: String| Ask::JoinRelay { ask: asking.to_json(), code, fp: asking.fingerprint(), hint: None };
    let (_caller, conn) = dial(&member.home, &founder).await;
    let answer = first_said(&conn, &relayed("000 000".to_string())).await;
    assert!(matches!(&answer, Said::Refused { why } if why.contains("altered")), "{answer:?}");
    assert!(founder.server.waiting().is_empty());
    // forwarded unchanged, the same request is taken (and waits for the founder)
    let answer = first_said(&conn, &relayed(asking.code())).await;
    assert!(matches!(answer, Said::RelaySeen { .. }), "{answer:?}");
    assert_eq!(founder.server.waiting().len(), 1);
    assert_eq!(asking.joiner_id(), fourth.id());
    conn.close();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_request_that_nobody_answers_expires_and_the_joiner_is_told() {
    let exec = ShellExecutor::new("loop4-exec");
    let kept104 = founder_home("loop4-box");
    let box_node = serve(kept104.clone(), "box", exec, Duration::from_secs(2)).await;
    let keep12 = scratch("loop4-mac");
    let home = Home::at(keep12.to_path_buf());
    let lap = keys::load_or_create(&home).unwrap();
    let answer = client::join(&home, &lap, Some("mac"), Some(Direct { id: box_node.dial, addr: box_node.addr }), None, Duration::from_secs(30), &mut |_: &str| {}).await;
    let error = answer.unwrap_err();
    assert!(error.contains("not accepted") && error.contains("in time"), "{error}");
    assert!(box_node.server.waiting().is_empty());
    assert!(members::load(&home).unwrap().is_none(), "nothing was kept");
}

// ---------------------------------------------------------------------------------------------------------------
// the file of a release

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_member_takes_the_file_of_a_release_on_the_connection_that_asked_for_its_record() {
    let exec = ShellExecutor::new("net2-rel-exec");
    let kept = founder_home_in("net2-rel-lead", "home");
    let node = serve(kept.clone(), "lead", exec, Duration::from_secs(60)).await;
    let (mac, _, _, _kept) = join_and_accept(&node, "net2-rel-mac").await;
    // the leader publishes a file as the release for this kind of machine
    let target = "x86_64-unknown-linux-gnu";
    let folder = scratch("net2-rel-file");
    let file = folder.to_path_buf().join("azci-night");
    let mut bytes = b"\x7fELF".to_vec();
    bytes.resize(super::limits::MIN_RELEASE_BYTES as usize + 7, 3);
    std::fs::write(&file, &bytes).unwrap();
    let owner = keys::load_owner(&node.home).unwrap().unwrap();
    let (_, published) = release::publish(&node.home, &owner, &file, "0.1.1", target).unwrap();

    // the file is served on the connection that asked for the record
    let mac_store = BlobStore::open(folder.to_path_buf().join("mac-blobs")).unwrap();
    let (caller, conn) = dial(&mac, &node).await;
    let record = client::ask_release(&conn, target).await.unwrap().expect("the member holds a record");
    assert_eq!(release::Release::open(&record, &owner.verify).unwrap(), published);
    client::fetch_release(&conn, &mac_store, &published).await.unwrap();
    assert_eq!(std::fs::read(mac_store.path(&published.id)).unwrap(), bytes);
    conn.close();

    // another connection did not ask: the member serves nothing on it
    let other_store = BlobStore::open(folder.to_path_buf().join("other-blobs")).unwrap();
    let conn = caller.call(&target_of(&node)).await.unwrap();
    let want = blobs::Want { id: published.id.clone(), size: published.size };
    let not_given = blobs::fetch(&conn, &other_store, &[want], &mut |_: u64, _: u64| {}).await.map(blobs::Fetched::all);
    assert!(!matches!(not_given, Ok(Ok(()))), "{not_given:?}");
    assert!(!other_store.has(&published.id));
    conn.close();
}

// a job that goes on by itself, and the machine that follows it

/// A program of the machine of `home`, beside the one that serves: it has an endpoint of its own.
async fn caller_of(home: &Home) -> Caller {
    let identity = keys::load_or_create(home).unwrap();
    let bound = endpoint::bind(&identity, None, Lan::Off).await.unwrap();
    Caller::new(&bound.endpoint, home, &identity).unwrap()
}

/// `node` as a member that a caller names, at the address it serves on.
fn target_of(node: &Node) -> Target {
    Target { name: node.server.name.clone(), id: node.id.to_string(), member: node.id, role: Role::Member, dial: Some(node.dial), hints: vec![node.addr] }
}

/// A link of the machine of `home` to `node`.
async fn dial(home: &Home, node: &Node) -> (Caller, Link) {
    let caller = caller_of(home).await;
    let link = caller.call(&target_of(node)).await.unwrap();
    (caller, link)
}

/// Puts a question and gives the first word of the answer.
async fn first_said(link: &Link, ask: &Ask) -> Said {
    let mut talk = link.talk().await.unwrap();
    talk.put(ask, &[]).await.unwrap();
    match talk.hear(Duration::from_secs(20)).await.unwrap() {
        Heard::Said(said) => said,
        other => panic!("no word came: {other:?}"),
    }
}

fn refusal(error: Follow) -> String {
    match error {
        Follow::Refused(why) => why,
        Follow::Broken(why) => panic!("the connection broke where the box should have said no: {why}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_detached_job_goes_on_without_its_submitter_and_only_that_machine_follows_it() {
    let exec = ShellExecutor::new("loop5-exec");
    let kept105 = founder_home("loop5-box");
    let box_node = serve(kept105.clone(), "box", exec.clone(), Duration::from_secs(60)).await;
    let (home, lap, _, _kept) = join_and_accept(&box_node, "mac5").await;
    let store = BlobStore::open(home.blobs_dir()).unwrap();

    // the job is started and the connection that sent it ends: the box goes on
    let (_caller, conn) = dial(&home, &box_node).await;
    let spec = job("cat input.txt; sleep 1; echo second; mkdir -p out; echo built > out/result.txt");
    let keep13 = scratch("loop5-tree");
    let code = client::start_detached(&conn, &lap, &store, tree_with(&keep13, "hello\n"), &spec, now_s()).await.unwrap();
    conn.close();
    assert_eq!(code, "job-0");

    let (_caller, conn) = dial(&home, &box_node).await;
    let state = client::job_state(&conn, &lap, &code, now_s()).await.unwrap();
    assert_eq!(state.status, JobStatus::Running, "the job went on when the connection that sent it ended");

    // the log from the first byte, then the answer and the files
    let out = scratch("loop5-out");
    let mut log: Vec<u8> = Vec::new();
    let outcome = client::attach(&conn, &lap, &store, &code, 0, Some(Results { to: &out, worker: &Ok(Worker::locked()) }), &mut log, now_s()).await.unwrap();
    assert_eq!((outcome.status, outcome.exit), (JobStatus::Passed, Some(0)));
    assert_eq!(String::from_utf8(log).unwrap(), "hello\nsecond\n");
    assert_eq!(outcome.written, vec!["out/result.txt".to_string()]);
    assert_eq!(fs::read_to_string(out.join("out/result.txt")).unwrap().trim(), "built");

    // a job that ended answers at once, from the byte that is asked for
    let mut rest: Vec<u8> = Vec::new();
    let again = client::attach(&conn, &lap, &store, &code, 6, None, &mut rest, now_s()).await.unwrap();
    assert_eq!((again.status, String::from_utf8(rest).unwrap().as_str()), (JobStatus::Passed, "second\n"));
    assert_eq!(client::job_state(&conn, &lap, &code, now_s()).await.unwrap().status, JobStatus::Passed);
    conn.close();

    // a box that was started again still knows the job: its executor finds it by its code, the file of senders is the box's
    let restarted = serve(box_node.home.clone(), "box", exec.clone(), Duration::from_secs(60)).await;
    let (_caller, conn) = dial(&home, &restarted).await;
    assert_eq!(client::job_state(&conn, &lap, &code, now_s()).await.unwrap().status, JobStatus::Passed);
    conn.close();

    // another member of the mesh is refused, for every word, and so is a code that no machine sent
    let (third_home, third, _, _kept) = join_and_accept(&box_node, "pc5").await;
    let (_caller, conn) = dial(&third_home, &box_node).await;
    let keep14 = scratch("loop5-third-blobs");
    let third_store = BlobStore::open(keep14.to_path_buf()).unwrap();
    let state = refusal(client::job_state(&conn, &third, &code, now_s()).await.unwrap_err());
    assert!(state.contains("sent by another machine"), "{state}");
    let cancel = refusal(client::cancel_job(&conn, &third, &code, now_s()).await.unwrap_err());
    assert!(cancel.contains("sent by another machine"), "{cancel}");
    let attach = refusal(client::attach(&conn, &third, &third_store, &code, 0, None, &mut Vec::<u8>::new(), now_s()).await.unwrap_err());
    assert!(attach.contains("sent by another machine"), "{attach}");
    let unknown = refusal(client::job_state(&conn, &third, "job-77", now_s()).await.unwrap_err());
    assert!(unknown.contains("no record"), "{unknown}");
    conn.close();
    assert_eq!(exec.started(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_detached_job_keeps_its_place_until_it_ends_and_a_cancel_stops_it() {
    let exec = ShellExecutor::new("loop6-exec");
    let kept106 = founder_home("loop6-box");
    let box_node = serve(kept106.clone(), "box", exec.clone(), Duration::from_secs(60)).await;
    let (home, lap, _, _kept) = join_and_accept(&box_node, "mac6").await;
    let store = BlobStore::open(home.blobs_dir()).unwrap();
    let (caller, conn) = dial(&home, &box_node).await;
    let start = |name: String| {
        let (conn, lap, store) = (conn.clone(), &lap, &store);
        async move { client::start_detached(&conn, lap, store, tree_with(&scratch(&name), "x"), &job("sleep 30"), now_s()).await }
    };
    let first = start("loop6-tree-a".to_string()).await.unwrap();
    let second = start("loop6-tree-b".to_string()).await.unwrap();
    // the connection that sent them is not the job's: the box still counts both
    let full = start("loop6-tree-c".to_string()).await.unwrap_err();
    assert!(full.begun == Begun::No && full.why.contains("2 jobs already"), "{full:?}");
    // whoever asks before sending learns it from the pong, and the scheduler passes the box by
    let report = crate::mesh::net::ci_net::facts_of(&caller.ping(&conn).await.unwrap().about).report.unwrap();
    assert_eq!(report.full, "it runs 2 jobs already");

    let stopped = client::cancel_job(&conn, &lap, &first, now_s()).await.unwrap();
    assert_eq!(stopped.status, JobStatus::Cancelled);
    assert_eq!(client::job_state(&conn, &lap, &second, now_s()).await.unwrap().status, JobStatus::Running, "the other job is not touched");
    client::cancel_job(&conn, &lap, &second, now_s()).await.unwrap();
    // the box looks at its jobs once a second: the places are free again soon after
    let mut third = None;
    for n in 0..60 {
        match start(format!("loop6-tree-d{n}")).await {
            Ok(code) => {
                third = Some(code);
                break;
            }
            Err(error) => assert!(error.why.contains("2 jobs already"), "{error:?}"),
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let third = third.expect("a place was free again after both jobs were stopped");
    client::cancel_job(&conn, &lap, &third, now_s()).await.unwrap();
    conn.close();
}

/// The name of the box in the list of its mesh (the founder is called after its folder).
fn name_of(node: &Node) -> String {
    view(&node.home).find(&node.id).unwrap().name.clone()
}

/// A job folder of this machine for a job that runs on `node`, with `text` as its only file.
fn local_job(name: &str, node: &str, command: &str, text: &str) -> (Store, Job, crate::scratch::Scratch) {
    let keep16 = scratch(name);
    let store = Store { root: keep16.to_path_buf() };
    let job = store.create(&job(command)).unwrap();
    fs::write(job.work().join("input.txt"), text).unwrap();
    fs::write(job.dir.join("sent"), "input.txt\0").unwrap();
    remote::write(&job, &Record { node: node.to_string(), ..Record::default() }).unwrap();
    (store, job, keep16)
}

fn setup_of(home: Home, identity: Identity, give_up: Duration) -> Setup {
    Setup { home, identity, relay: None, lan: Lan::Off, give_up, late: Duration::ZERO, alone_wait: crate::fsio::LOCK_GRACE, renew_after: None, secrets: azlin_secrets::Zeroizing::new(Vec::new()) }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_follower_makes_the_job_of_the_box_a_job_of_this_machine() {
    let exec = ShellExecutor::new("loop7-exec");
    let kept107 = founder_home("loop7-box");
    let box_node = serve(kept107.clone(), "box", exec.clone(), Duration::from_secs(60)).await;
    let (home, lap, _, _kept) = join_and_accept(&box_node, "mac7").await;
    // the follower finds the box by its name in the list and the address that was seen when it joined
    let setup = |give_up| setup_of(home.clone(), keys::load_or_create(&home).unwrap(), give_up);
    assert_eq!(lap.id_text(), keys::load_or_create(&home).unwrap().id_text());

    let (store, passing, _kept) = local_job("loop7-a", &name_of(&box_node), "cat input.txt; sleep 1; echo second; mkdir -p out; echo built > out/result.txt", "hello\n");
    let copy_to = scratch("loop7-copy");
    remote::write(&passing, &Record { node: name_of(&box_node), out: Some(copy_to.display().to_string()), ..Record::default() }).unwrap();
    follow_in(&setup(Duration::from_secs(60)), &store, &passing).await.unwrap();
    let state = passing.state();
    assert_eq!((state.status, state.exit), (Status::Passed, Some(0)));
    assert!(state.started_ms > 0 && state.ended_ms >= state.started_ms);
    assert_eq!(fs::read_to_string(passing.log_path()).unwrap(), "hello\nsecond\n", "the log is the log of the box, byte for byte");
    assert_eq!(fs::read_to_string(passing.work().join("out/result.txt")).unwrap().trim(), "built");
    assert_eq!(fs::read_to_string(passing.work().join("input.txt")).unwrap(), "hello\n");
    assert_eq!(fs::read_to_string(copy_to.join("out/result.txt")).unwrap().trim(), "built", "--out gets the files the job wrote");
    let record = remote::read(&passing).unwrap();
    assert_eq!((record.job.as_deref(), record.note.as_str()), (Some("job-0"), ""));

    // the exit code of the job is the job's
    let (store, failing, _kept) = local_job("loop7-b", &name_of(&box_node), "echo bad; exit 7", "x");
    follow_in(&setup(Duration::from_secs(60)), &store, &failing).await.unwrap();
    let state = failing.state();
    assert_eq!((state.status, state.exit), (Status::Failed, Some(7)));
    assert_eq!(fs::read_to_string(failing.log_path()).unwrap(), "bad\n");

    // a second follower for a job that is followed ends at once and changes nothing
    let (store, held, _kept) = local_job("loop7-c", &name_of(&box_node), "echo held", "x");
    let lock = fs::File::create(held.dir.join("follow.lock")).unwrap();
    lock.lock().unwrap();
    follow_in(&setup(Duration::from_secs(60)), &store, &held).await.unwrap();
    assert_eq!(held.state().status, Status::Preparing);
    assert_eq!(exec.started(), 2, "no job was sent for the job that had a follower");
}

/// `--node any` names a second member. It gets the job when the first is full, and nobody is asked after it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_job_that_a_full_member_turns_away_goes_to_the_next_one_once() {
    let exec = ShellExecutor::new("loop-next-exec");
    let kept = founder_home("loop-next-box");
    let full = serve(kept.clone(), "box", exec.clone(), Duration::from_secs(60)).await;
    let (free, _kept_free) = join_serving(&full, "loop-next-free").await;
    let (home, lap, _, _kept) = join_and_accept(&full, "mac-next").await;
    client::remember(&home, &free.id.to_string(), &[free.addr]).unwrap();
    let store = BlobStore::open(home.blobs_dir()).unwrap();
    let (_caller, conn) = dial(&home, &full).await;
    let mut running = Vec::new();
    for name in ["loop-next-tree-a", "loop-next-tree-b"] {
        running.push(client::start_detached(&conn, &lap, &store, tree_with(&scratch(name), "x"), &job("sleep 60"), now_s()).await.unwrap());
    }
    let setup = setup_of(home.clone(), keys::load_or_create(&home).unwrap(), Duration::from_secs(60));

    let (own, sent, _kept_a) = local_job("loop-next-a", &name_of(&full), "cat input.txt", "hello\n");
    remote::write(&sent, &Record { node: name_of(&full), next: Some(name_of(&free)), ..Record::default() }).unwrap();
    follow_in(&setup, &own, &sent).await.unwrap();
    let log = fs::read_to_string(sent.log_path()).unwrap();
    assert_eq!((sent.state().status, sent.state().exit), (Status::Passed, Some(0)), "{log}");
    assert!(log.contains("2 jobs already") && log.ends_with("hello\n"), "{log}");
    let record = remote::read(&sent).unwrap();
    assert_eq!((record.node, record.next), (name_of(&free), None));

    // the next one is full too: the job ends, and says why
    let (own, sent, _kept_b) = local_job("loop-next-b", &name_of(&full), "cat input.txt", "x");
    remote::write(&sent, &Record { node: name_of(&full), next: Some(name_of(&full)), ..Record::default() }).unwrap();
    follow_in(&setup, &own, &sent).await.unwrap();
    assert_eq!((sent.state().status, sent.state().exit), (Status::Failed, Some(127)));
    assert_eq!(fs::read_to_string(sent.log_path()).unwrap().matches("2 jobs already").count(), 2);
    assert_eq!(exec.started(), 2, "nothing of a job that was turned away ran");
    for code in running {
        let _ = client::cancel_job(&conn, &lap, &code, now_s()).await.unwrap();
    }
    conn.close();
}

/// A link takes no question when it is an hour old, and the files are asked for at the end of the job. Here the follower takes a new one every second.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_job_that_runs_longer_than_a_link_brings_its_whole_log_and_its_files() {
    let exec = ShellExecutor::new("loop-renew-exec");
    let kept = founder_home("loop-renew-box");
    let box_node = serve(kept.clone(), "box", exec.clone(), Duration::from_secs(60)).await;
    let (home, lap, _, _kept) = join_and_accept(&box_node, "macr").await;
    let (store, job, _kept) = local_job("loop-renew-job", &name_of(&box_node), "for i in 1 2 3 4 5 6 7 8; do echo line $i; sleep 0.5; done; mkdir -p out; echo built > out/result.txt", "x");
    let setup = Setup { renew_after: Some(Duration::from_secs(1)), ..setup_of(home, lap, Duration::from_secs(60)) };
    tokio::time::timeout(Duration::from_secs(60), follow_in(&setup, &store, &job)).await.expect("the job ended").unwrap();
    assert_eq!((job.state().status, job.state().exit), (Status::Passed, Some(0)));
    let wanted: String = (1..=8).map(|i| format!("line {i}\n")).collect();
    assert_eq!(fs::read_to_string(job.log_path()).unwrap(), wanted, "no line twice and none left out");
    assert_eq!(fs::read_to_string(job.work().join("out/result.txt")).unwrap().trim(), "built");
    assert_eq!(exec.started(), 1);
    let opened = exec.opened.load(Ordering::SeqCst);
    assert!(opened > 2, "the follower came back over new links: {opened}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancel_of_the_job_here_stops_the_job_on_the_box() {
    let exec = ShellExecutor::new("loop8-exec");
    let kept108 = founder_home("loop8-box");
    let box_node = serve(kept108.clone(), "box", exec.clone(), Duration::from_secs(60)).await;
    let (home, _lap, _, _kept) = join_and_accept(&box_node, "mac8").await;
    let identity = keys::load_or_create(&home).unwrap();
    let (store, job, _kept) = local_job("loop8-a", &name_of(&box_node), "sleep 30", "x");
    let setup = setup_of(home, identity, Duration::from_secs(60));
    let follower = follow_in(&setup, &store, &job);
    let person = async {
        until("the box to have started the job", || remote::read(&job).and_then(|record| record.job)).await;
        assert_eq!(job.state().status, Status::Running);
        // what `azci cancel CODE` does here, as for any job
        job.request_cancel().unwrap();
    };
    let (ended, ()) = tokio::time::timeout(Duration::from_secs(60), async { tokio::join!(follower, person) }).await.expect("the cancel reached the box");
    ended.unwrap();
    assert_eq!(job.state().status, Status::Cancelled);
}

/// How a job ended, written by another program of this machine.
fn ended_here(job: &Job, status: Status, exit: Option<i32>) {
    let mut state = job.state();
    (state.status, state.exit) = (status, exit);
    job.write_state(&state).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_follower_that_finds_the_end_written_leaves_it() {
    let kept = founder_home("loop-ended");
    let home: Home = (*kept).clone();
    let setup = setup_of(home.clone(), keys::load_or_create(&home).unwrap(), Duration::from_secs(60));
    // a follower that asked for this machine would write that it is no member; a cancelled job that no box has is as over as the others
    for (name, status, exit) in [("loop-ended-a", Status::Passed, Some(0)), ("loop-ended-b", Status::Failed, Some(7)), ("loop-ended-c", Status::Cancelled, None)] {
        let (store, job, _kept) = local_job(name, "stranger", "echo hi", "x");
        ended_here(&job, status, exit);
        if status == Status::Cancelled {
            job.request_cancel().unwrap();
        }
        follow_in(&setup, &store, &job).await.unwrap();
        assert_eq!((job.state().status, job.state().exit), (status, exit));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancel_that_was_written_without_a_follower_still_stops_the_job_on_the_box() {
    let exec = ShellExecutor::new("loop8c-exec");
    let kept = founder_home("loop8c-box");
    let box_node = serve(kept.clone(), "box", exec.clone(), Duration::from_secs(60)).await;
    let (home, lap, _, _kept) = join_and_accept(&box_node, "mac8c").await;
    let store = BlobStore::open(home.blobs_dir()).unwrap();
    let (_caller, conn) = dial(&home, &box_node).await;
    let tree = scratch("loop8c-tree");
    let code = client::start_detached(&conn, &lap, &store, tree_with(&tree, "x"), &job("sleep 30"), now_s()).await.unwrap();
    let (local, job, _kept) = local_job("loop8c-a", &name_of(&box_node), "sleep 30", "x");
    remote::write(&job, &Record { node: name_of(&box_node), job: Some(code.clone()), ..Record::default() }).unwrap();
    ended_here(&job, Status::Cancelled, None);
    job.request_cancel().unwrap();
    let setup = setup_of(home.clone(), keys::load_or_create(&home).unwrap(), Duration::from_secs(60));
    tokio::time::timeout(Duration::from_secs(60), follow_in(&setup, &local, &job)).await.expect("the cancel reached the box").unwrap();
    assert_eq!(client::job_state(&conn, &lap, &code, now_s()).await.unwrap().status, JobStatus::Cancelled);
    assert_eq!(job.state().status, Status::Cancelled);
    conn.close();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_follower_that_is_started_again_goes_on_from_the_byte_it_has() {
    let exec = ShellExecutor::new("loop9-exec");
    let kept109 = founder_home("loop9-box");
    let box_node = serve(kept109.clone(), "box", exec.clone(), Duration::from_secs(60)).await;
    let (home, lap, _, _kept) = join_and_accept(&box_node, "mac9").await;
    let store = BlobStore::open(home.blobs_dir()).unwrap();
    let (_caller, conn) = dial(&home, &box_node).await;
    let keep17 = scratch("loop9-tree");
    let code = client::start_detached(&conn, &lap, &store, tree_with(&keep17, "x"), &job("echo a; echo b"), now_s()).await.unwrap();
    let box_log = exec.base.join("job-0/log.txt");
    until("the job to end on the box", || (fs::read_to_string(&box_log).ok()? == "a\nb\n").then_some(())).await;
    conn.close();

    // the first follower was gone after the first line
    let (local, job, _kept) = local_job("loop9-a", &name_of(&box_node), "echo a; echo b", "x");
    fs::write(job.log_path(), "a\n").unwrap();
    remote::write(&job, &Record { node: name_of(&box_node), job: Some(code), ..Record::default() }).unwrap();
    follow_in(&setup_of(home.clone(), lap, Duration::from_secs(60)), &local, &job).await.unwrap();
    assert_eq!(fs::read_to_string(job.log_path()).unwrap(), "a\nb\n", "no line twice");
    assert_eq!(job.state().status, Status::Passed);
    assert_eq!(exec.started(), 1, "the job was not sent again");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_follower_waits_for_a_lock_that_a_child_keeps_and_then_follows() {
    let kept = founder_home("loop-kept");
    let home: Home = (*kept).clone();
    let identity = keys::load_or_create(&home).unwrap();
    let setup = Setup { alone_wait: Duration::from_secs(10), ..setup_of(home, identity, Duration::from_secs(60)) };
    let (store, job, _kept) = local_job("loop-kept-job", "stranger", "echo hi", "x");
    let freed = crate::scratch::Kept::lock(&job.dir.join("follow.lock")).release_after(Duration::from_millis(100));
    follow_in(&setup, &store, &job).await.unwrap();
    assert_eq!(job.state().status, Status::Failed, "the follower took the lock and followed the job to its end");
    assert!(freed.join().unwrap());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_follower_says_why_a_job_cannot_go_on_and_never_runs_it_here() {
    let exec = ShellExecutor::new("loop10-exec");
    let kept110 = founder_home("loop10-box");
    let box_node = serve(kept110.clone(), "box", exec.clone(), Duration::from_secs(60)).await;
    let (home, _lap, _, _kept) = join_and_accept(&box_node, "mac10").await;
    let setup = |give_up| setup_of(home.clone(), keys::load_or_create(&home).unwrap(), give_up);

    // a name that is no member
    let (store, nobody, _kept) = local_job("loop10-a", "nobody", "echo no", "x");
    follow_in(&setup(Duration::from_secs(60)), &store, &nobody).await.unwrap();
    let state = nobody.state();
    assert_eq!((state.status, state.exit), (Status::Failed, Some(127)));
    let log = fs::read_to_string(nobody.log_path()).unwrap();
    assert!(log.contains("no member called \"nobody\"") && log.contains("Next:"), "{log}");

    // a code that the box never gave
    let (store, lost, _kept) = local_job("loop10-b", &name_of(&box_node), "echo no", "x");
    remote::write(&lost, &Record { node: name_of(&box_node), job: Some("job-99".to_string()), ..Record::default() }).unwrap();
    follow_in(&setup(Duration::from_secs(60)), &store, &lost).await.unwrap();
    assert_eq!(lost.state().status, Status::Failed);
    let log = fs::read_to_string(lost.log_path()).unwrap();
    assert!(log.contains("no record"), "{log}");
    assert_eq!(exec.started(), 0);

    // a box that does not answer: the follower tries for as long as it was told, says so in the record and ends with no answer
    let (store, silent, _kept) = local_job("loop10-c", &name_of(&box_node), "echo no", "x");
    remote::write(&silent, &Record { node: name_of(&box_node), job: Some("job-0".to_string()), ..Record::default() }).unwrap();
    client::remember(&home, &box_node.id.to_string(), &[SocketAddr::from(([127, 0, 0, 1], 9))]).unwrap();
    follow_in(&setup(Duration::from_secs(1)), &store, &silent).await.unwrap();
    let record = remote::read(&silent).unwrap();
    assert!(record.note.contains("did not answer"), "{}", record.note);
    let written = fs::read_to_string(silent.dir.join("state")).ok().and_then(|text| crate::job::State::parse(&text));
    assert!(written.is_none_or(|state| !state.status.is_final()), "no end was written: the job reads as lost, and the next command asks again");
}

// ---------------------------------------------------------------------------------------------------------------
// the network has a name

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_serving_machine_tells_its_network_and_a_join_by_name_and_id_reaches_the_right_one() {
    let exec = ShellExecutor::new("net1-exec");
    let kept111 = founder_home_in("net1-lead", "home");
    let node = serve(kept111.clone(), "lead", exec, Duration::from_secs(60)).await;
    let (name, short) = ("home", view(&node.home).short_id());

    // the machine tells which network it serves
    let keep18 = scratch("net1-mac");
    let home = Home::at(keep18.to_path_buf());
    let identity = keys::load_or_create(&home).unwrap();
    let bound = endpoint::bind(&identity, None, Lan::Off).await.unwrap();
    let conn = endpoint::connect(&bound.endpoint, node.dial, &[node.addr], stranger::ALPN).await.unwrap();
    let about = client::ask_about(&conn).await.unwrap();
    assert_eq!((about.name.as_str(), about.id.as_str(), about.members, about.machine.as_str()), (name, short.as_str(), 1, "lead"));
    assert_eq!(about.device, node.dial.to_string());
    assert!(about.joining_line().starts_with(&format!("Joining home (id {short}) through device ")), "{}", about.joining_line());
    // a request for another network is refused by the machine itself
    let why = pair::joiner_side(&conn, &identity, "mac", Some(stranger::Net { name: "office".to_string(), id: "000000".to_string() }), None, Duration::from_secs(5), &mut |_: &str, _: &str, _: &str| {}).await.unwrap_err();
    assert!(why.contains("not in office (id 000000)") && why.contains(&format!("in home (id {short})")), "{why}");
    conn.close(0u32.into(), b"done");
    bound.endpoint.close().await;
    assert!(node.server.waiting().is_empty(), "no request waits for a person");

    // another name or another id: the answer says what the machine serves, and the person is asked no question
    let direct = || Some(Direct { id: node.dial, addr: node.addr });
    let mut asked = 0;
    for (network, id) in [("office", None), ("home", Some("000000"))] {
        let want = JoinWant { network: Some(network), id, listen: None };
        let why = client::join_with(&home, &identity, &want, Some("mac"), direct(), None, Duration::from_secs(5), &mut |_: &Announced| { asked += 1; Ok(()) }, &mut |_: &str| {}).await.unwrap_err();
        assert!(why.contains(&format!("that machine is in home (id {short})")), "{network}: {why}");
    }
    assert_eq!(asked, 0, "a network that does not match reaches no question");
    assert!(node.server.waiting().is_empty());

    // a "no" of the person stops the join before the machine is asked
    let want = JoinWant { network: Some("home"), id: Some(&short), listen: None };
    let why = client::join_with(&home, &identity, &want, Some("mac"), direct(), None, Duration::from_secs(5), &mut |about: &Announced| Err(format!("no to {}", about.name)), &mut |_: &str| {}).await.unwrap_err();
    assert_eq!(why, "no to home");
    assert!(node.server.waiting().is_empty());

    // the right name and id: the person accepts on the serving machine, the list comes back and is not kept yet
    let lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let writer = lines.clone();
    let mut say = move |line: &str| writer.lock().unwrap().push(line.to_string());
    let mut seen_block = Vec::new();
    let mut confirm = |about: &Announced| {
        seen_block.push(about.joining_line());
        Ok(())
    };
    let joiner = client::join_with(&home, &identity, &want, Some("mac"), direct(), None, Duration::from_secs(60), &mut confirm, &mut say);
    let server = node.server.clone();
    let person = async {
        let (handle, ..) = until("the request to join", || server.waiting().into_iter().next()).await;
        server.decide(&handle, "accept").await.unwrap();
    };
    let (joined, ()) = tokio::join!(joiner, person);
    let accepted = joined.unwrap();
    assert_eq!((accepted.view.name.as_str(), accepted.view.short_id()), (name, short.clone()));
    assert!(members::load(&home).unwrap().is_none(), "join_with leaves the keeping to the caller");
    assert!(lines.lock().unwrap().join("\n").contains("join home"), "{:?}", lines.lock().unwrap());
    assert_eq!(seen_block.len(), 1);
    accepted.keep(&home).unwrap();
    assert_eq!(view(&home).name, "home");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_member_that_leaves_is_taken_out_by_the_machine_with_the_owner_key_and_nobody_else_can_ask_for_it() {
    let exec = ShellExecutor::new("net2-exec");
    let kept112 = founder_home_in("net2-lead", "home");
    let node = serve(kept112.clone(), "lead", exec, Duration::from_secs(60)).await;
    let (mac, mac_id, _, _kept) = join_and_accept(&node, "net2-mac").await;
    let (third, _third_id, _, _kept) = join_and_accept(&node, "net2-third").await;
    assert_eq!(names_of(&node.home).len(), 3);
    client::remember(&mac, &node.id.to_string(), &[node.addr]).unwrap();
    client::remember(&third, &node.id.to_string(), &[node.addr]).unwrap();

    // the message of one machine takes that machine out: epoch 3 is the join of the third, epoch 4 the leaving
    let told = caller_of(&mac).await.send_leave(&mac_id).await;
    assert!(matches!(told, Row::Done(client::Out::Now)), "{told:?}");
    assert_eq!(names_of(&node.home), ["net2-lead", "net2-third"]);
    assert_eq!(view(&node.home).serial, 4);
    assert!(node.server.said().iter().any(|l| l.contains("net2-mac left the network")), "{:?}", node.server.said());

    // a machine that never heard the answer asks again: it is out, which is what it wanted, and no new list is signed for it
    let told = caller_of(&mac).await.send_leave(&mac_id).await;
    assert!(matches!(told, Row::Done(client::Out::Before)), "{told:?}");
    assert_eq!((names_of(&node.home).len(), view(&node.home).serial), (2, 4));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_machine_that_joins_another_network_is_taken_out_of_its_own_and_both_lists_say_so() {
    let kept113 = founder_home_in("net3-home", "home");
    let home_node = serve(kept113.clone(), "net3-h", ShellExecutor::new("net3-exec-h"), Duration::from_secs(60)).await;
    let kept114 = founder_home_in("net3-office", "office");
    let office_node = serve(kept114.clone(), "net3-o", ShellExecutor::new("net3-exec-o"), Duration::from_secs(60)).await;
    let (mover, old_id, _, _kept) = join_and_accept(&office_node, "net3-mover").await;
    let mover_id = Identity::generate().unwrap();
    client::remember(&mover, &office_node.id.to_string(), &[office_node.addr]).unwrap();
    let before = network::summary(&mover).unwrap().unwrap();
    assert_eq!((before.name.as_str(), before.machines, before.owner_here), ("office", 2, false));

    // the machine asks home; the block names the network and the device that answers
    let short = view(&home_node.home).short_id();
    let want = JoinWant { network: Some("home"), id: Some(&short), listen: None };
    let mut block = Vec::new();
    let mut confirm = |about: &Announced| {
        block.push(about.joining_line());
        Ok(())
    };
    let mut quiet = |_: &str| {};
    let joiner = client::join_with(
        &mover,
        &mover_id,
        &want,
        Some("net3-mover"),
        Some(Direct { id: home_node.dial, addr: home_node.addr }),
        None,
        Duration::from_secs(60),
        &mut confirm,
        &mut quiet,
    );
    let server = home_node.server.clone();
    let person = async {
        let (handle, ..) = until("the request to join", || server.waiting().into_iter().next()).await;
        server.decide(&handle, "accept").await.unwrap();
    };
    let (joined, ()) = tokio::join!(joiner, person);
    let accepted = joined.unwrap();
    assert_eq!(block, [format!("Joining home (id {short}) through device {}...", &home_node.dial.to_string()[..8])]);

    // the old network is told, its files and its keys go, the ones of the new network take their place
    let told = caller_of(&mover).await.send_leave(&old_id).await;
    assert!(matches!(told, Row::Done(client::Out::Now)), "{told:?}");
    assert_eq!(network::forget_files(&mover, &before.name, &before.id), Ok(keys::Gone::All));
    assert!(network::summary(&mover).unwrap().is_none(), "between the two networks the machine is in none");
    assert!(!mover.key_file().exists(), "nobody uses the keys of a machine that is out");
    keys::keep(&mover, &mover_id).unwrap();
    accepted.keep(&mover).unwrap();
    let after = network::summary(&mover).unwrap().unwrap();
    assert_eq!((after.name.as_str(), after.id.as_str(), after.machines), ("home", short.as_str(), 2));

    assert_eq!(names_of(&office_node.home), ["net3-office"], "office lost the machine");
    assert_eq!(names_of(&home_node.home), ["net3-home", "net3-mover"], "home has it");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_member_that_the_list_took_out_is_refused_on_the_connection_it_had_open() {
    let kept115 = founder_home("fix1-s01-box");
    let node = serve(kept115.clone(), "box", ShellExecutor::new("fix1-s01-exec"), Duration::from_secs(60)).await;
    let (home, mac, _, _kept) = join_and_accept(&node, "fix1-s01-mac").await;
    let (caller, conn) = dial(&home, &node).await;
    caller.ping(&conn).await.unwrap();
    let out = mac.id_text();
    node.server.edit_list(move |network, owner| network.remove(owner, &out)).await.unwrap();
    let why = caller.ping(&conn).await.map(|pong| pong.about).unwrap_err();
    assert!(why.contains("list of members"), "the machine is told the reason: {why}");
    until("the box to say it refused the machine that is out", || node.server.said().iter().any(|l| l.contains("taken out of the list")).then_some(())).await;
    let why = refused_by(&home, &node).await;
    assert!(why.contains("list of members"), "a new connection of that machine is a stranger's and is refused with the reason: {why}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn strangers_that_sit_idle_are_closed_and_never_take_the_places_of_members() {
    let kept116 = founder_home("fix1-s08-box");
    let node = serve(kept116.clone(), "box", ShellExecutor::new("fix1-s08-exec"), Duration::from_secs(60)).await;
    node.server.set_stranger_idle(Duration::from_millis(700));
    let (home, _, _, _kept) = join_and_accept(&node, "fix1-s08-mac").await;
    // more strangers than the box has places for them, each with a key of its own, each of them idle
    let mut strangers = Vec::new();
    for _ in 0..7 {
        let bound = endpoint::bind(&Identity::generate().unwrap(), None, Lan::Off).await.unwrap();
        let conn = endpoint::connect(&bound.endpoint, node.dial, &[node.addr], stranger::ALPN).await.unwrap();
        strangers.push((bound.endpoint, conn));
    }
    let (caller, conn) = dial(&home, &node).await;
    caller.ping(&conn).await.unwrap();
    for (_endpoint, stranger) in &strangers {
        tokio::time::timeout(Duration::from_secs(20), stranger.closed()).await.expect("the box closes a stranger that sits idle");
    }
    assert!(node.server.said().iter().any(|l| l.contains("sat idle")), "{:?}", node.server.said());
    caller.ping(&conn).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_box_that_goes_silent_after_it_accepted_ends_the_start_with_a_named_error() {
    let kept = founder_home("fix1-s09-box");
    let (stand_in, _asked) = stand_in_box(&kept, After::Accepted).await;
    let caller = caller_of(&kept).await;
    let link = caller.call(&stand_in).await.unwrap();
    let error = client::start_on_within(&link, &Ask::Files, &[], Duration::from_secs(1), Duration::from_secs(1)).await.unwrap_err();
    assert!(error.why.contains("silent for 1 seconds"), "{error:?}");
    assert_eq!(error.begun, Begun::Maybe, "the box had accepted the job: it may run");
}

/// What the stand-in of a box does with a job.
#[derive(Clone, Copy)]
enum After {
    /// It says that it takes the job, and then nothing more.
    Accepted,
    /// It reads the whole question and ends the connection without a word.
    HungUp,
    /// It ran the job and says how it ended; its files are more than any machine takes.
    TooManyFiles,
}

/// A second machine of the network of `founder` with a serving side that does what `after` says, and the jobs that it was asked for. It is
/// called `other`.
async fn stand_in_box(founder: &Home, after: After) -> (Target, Arc<AtomicU32>) {
    let identity = Identity::generate().unwrap();
    let owner = keys::load_owner(founder).unwrap().unwrap();
    let (network, _) = members::load(founder).unwrap().unwrap();
    let (member, _) = network.add(&owner, &members::Member::of(&identity, "other", Role::Member)).unwrap();
    let me = identity.me(&Arc::new(network)).unwrap();
    let bound = endpoint::bind(&identity, None, Lan::Off).await.unwrap();
    let addr = SocketAddr::from(([127, 0, 0, 1], endpoint::port_of(&bound.endpoint).unwrap()));
    let (kept, _) = members::load(founder).unwrap().unwrap();
    let door = Door::new(vec![DoorBegun::by_itself(&kept.name, kept.kept().members(), Arc::new(|_| None), 0, 0)]);
    let asked = Arc::new(AtomicU32::new(0));
    let count = asked.clone();
    tokio::spawn(async move {
        while let Some(incoming) = bound.endpoint.accept().await {
            let place = door.enter(DoorCaller::NotKnown).unwrap();
            let Ok(conn) = incoming.await else { continue };
            let Ok(link) = Link::answer(conn, &me, place).await else { continue };
            let count = count.clone();
            tokio::spawn(async move {
                while let Ok(mut talk) = link.next().await {
                    let (link, count) = (link.clone(), count.clone());
                    tokio::spawn(async move {
                        let Ok(Question::Ask(ask, _)) = talk.question(1 << 20, Duration::from_secs(10)).await else { return };
                        if matches!(ask, Ask::Job { .. }) {
                            count.fetch_add(1, Ordering::SeqCst);
                        }
                        match after {
                            After::Accepted => {
                                talk.say(&Said::Accepted).await.unwrap();
                                tokio::time::sleep(Duration::from_secs(30)).await;
                            }
                            After::HungUp => link.close(),
                            After::TooManyFiles => match ask {
                                Ask::Job { .. } => {
                                    talk.say(&Said::Started { job: "job-0".to_string() }).await.unwrap();
                                    talk.end().await.unwrap();
                                    talk.until_closed(Duration::from_secs(10)).await;
                                }
                                _ => {
                                    let outputs = Outputs::Listed { count: super::limits::MAX_OUTPUT_FILES + 1 };
                                    talk.say(&Said::Done { status: JobStatus::Passed, exit: Some(0), seconds: 1, outputs }).await.unwrap();
                                    talk.end().await.unwrap();
                                    talk.until_closed(Duration::from_secs(10)).await;
                                }
                            },
                        }
                    });
                }
            });
        }
    });
    client::remember(founder, &member.id_text(), &[addr]).unwrap();
    (Target { hints: vec![addr], ..Target::of(founder, &member) }, asked)
}

/// The finding M1: the question left whole, no answer came, and the job ran a second time elsewhere.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_job_whose_answer_is_lost_may_have_begun_and_is_not_sent_again() {
    let kept = founder_home("lost-answer");
    let home: Home = (*kept).clone();
    let (_box, asked) = stand_in_box(&home, After::HungUp).await;
    let setup = || setup_of(home.clone(), keys::load_or_create(&home).unwrap(), Duration::from_secs(5));

    let (store, plain, _kept) = local_job("lost-answer-a", "other", "echo deploy", "x");
    follow_in(&setup(), &store, &plain).await.unwrap();
    assert_eq!(plain.state().status, Status::Lost, "{}", plain.log_tail(9));
    assert!(plain.log_tail(9).contains("not known whether the job began there"), "{}", plain.log_tail(9));
    assert!(remote::ended(&plain) && !remote::needs_follower(&plain), "no later command sends it again");

    let (store, step, _kept) = workflow_job("lost-answer-b", "other", "echo deploy");
    follow_in(&setup(), &store, &step).await.unwrap();
    assert_eq!(step.state().status, Status::Lost);
    let fault = fault_file(&step);
    let words: Vec<&str> = fault.lines().next().unwrap().splitn(4, ' ').collect();
    assert_eq!((words[0], words[2], words[3]), ("stopped-answering", "not-known", "other"), "{fault}");
    assert_eq!(asked.load(Ordering::SeqCst), 2, "one question for each job");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_job_whose_files_are_too_many_has_not_passed_here() {
    let kept = founder_home("many-files");
    let home: Home = (*kept).clone();
    let (_box, _asked) = stand_in_box(&home, After::TooManyFiles).await;
    let (store, job, _kept) = local_job("many-files-a", "other", "make all", "x");
    follow_in(&setup_of(home.clone(), keys::load_or_create(&home).unwrap(), Duration::from_secs(5)), &store, &job).await.unwrap();
    let state = job.state();
    assert_eq!((state.status, state.exit), (Status::Partly, Some(3)), "{}", job.log_tail(9));
    assert!(job.log_tail(9).contains("none were taken"), "{}", job.log_tail(9));
    assert!(job.left_out().unwrap().iter().all(|left| left.cause == Cause::FilesNotHere && left.what.contains("none were taken")), "{:?}", job.left_out());
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_that_cannot_be_written_to_the_folder_of_out_is_named_and_the_job_has_not_passed() {
    let kept = founder_home("no-out-box");
    let box_node = serve(kept.clone(), "box", ShellExecutor::new("no-out-exec"), Duration::from_secs(60)).await;
    let (home, lap, _, _kept) = join_and_accept(&box_node, "macout").await;
    let (store, job, _kept) = local_job("no-out-a", &name_of(&box_node), "mkdir -p out; echo built > out/result.txt", "x");
    // a file stands where the folder of the job's file has to go
    let copy_to = scratch("no-out-copy");
    fs::write(copy_to.join("out"), "in the way").unwrap();
    remote::write(&job, &Record { node: name_of(&box_node), out: Some(copy_to.display().to_string()), ..Record::default() }).unwrap();
    follow_in(&setup_of(home, lap, Duration::from_secs(60)), &store, &job).await.unwrap();
    let state = job.state();
    assert_eq!((state.status, state.exit), (Status::Partly, Some(3)), "{}", job.log_tail(9));
    assert!(job.log_tail(9).contains("result.txt"), "{}", job.log_tail(9));
    assert_eq!(job.left_out().unwrap().len(), 1, "{:?}", job.left_out());
}

/// Two programs of the machine with the owner key change the list at the same moment: a machine that is taken out and one that comes in.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_removal_at_the_same_moment_as_other_changes_is_never_lost() {
    let kept = founder_home("same-moment");
    let home: Home = (*kept).clone();
    let owner = || keys::load_owner(&home).unwrap().unwrap();
    let (network, _) = members::load(&home).unwrap().unwrap();
    let thief = Identity::generate().unwrap();
    let _ = network.add(&owner(), &members::Member::of(&thief, "thief", Role::Member)).unwrap();
    let first = view(&home).serial;
    let mut programs = Vec::new();
    for number in 0..5 {
        let home = home.clone();
        let out = thief.id_text();
        programs.push(std::thread::spawn(move || {
            // each program opens the folder for itself, as another process does
            let (network, _) = members::load(&home).unwrap().unwrap();
            let owner = keys::load_owner(&home).unwrap().unwrap();
            if number == 3 {
                network.remove(&owner, &out).map(|_| ())
            } else {
                network.add(&owner, &members::Member::of(&Identity::generate().unwrap(), &format!("new-{number}"), Role::Member)).map(|_| ())
            }
        }));
    }
    for program in programs {
        program.join().unwrap().unwrap();
    }
    let after = view(&home);
    assert!(after.find(&thief.id()).is_none(), "the removal holds: {:?}", names_of(&home));
    assert_eq!((after.members.len(), after.serial), (5, first + 5), "and so does every other change: {:?}", names_of(&home));
}

/// Three machines: one is taken out while another is off, and the one that was off hears of it from the next machine it talks to.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_machine_that_was_silent_during_a_removal_is_named_and_learns_it_at_its_next_talk() {
    let kept = founder_home("silent-lead");
    let lead = serve(kept.clone(), "lead", ShellExecutor::new("silent-exec"), Duration::from_secs(60)).await;
    let (off, _keep_off) = join_serving(&lead, "silent-off").await;
    let (gone_home, gone, _, _keep_gone) = join_and_accept(&lead, "silent-gone").await;
    until("both lists to be the same", || (view(&off.home).serial == view(&lead.home).serial).then_some(())).await;
    off._endpoint.close().await;

    let out = gone.id_text();
    let (_, now) = lead.server.edit_list(move |network, owner| network.remove(owner, &out)).await.unwrap();
    let caller = caller_of(&lead.home).await;
    let answers = caller.push_list(&[]).await.unwrap();
    assert_eq!(answers.split().others, ["silent-off"], "the machine that is off is named");
    assert_eq!(answers.end(), azlin_mesh::answer::End::NotKnown);
    assert!(view(&off.home).find(&gone.id()).is_some(), "it still believes the old list");

    // it comes back, and the machine that is out is the first that calls it: it asks the others before it lets anybody in
    let back = serve(off.home.clone(), "silent-off", ShellExecutor::new("silent-back-exec"), Duration::from_secs(60)).await;
    let why = refused_by(&gone_home, &back).await;
    assert!(why.contains("list of members"), "{why}");
    assert!(view(&back.home).find(&gone.id()).is_none());
    assert!(back.server.said().iter().any(|line| line.contains(&format!("version {} now", now.serial))), "{:?}", back.server.said());
}

/// A machine that was taken out comes back: its old keys let it in nowhere, new ones do once a person says yes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_machine_that_was_taken_out_gets_in_with_new_keys_and_never_with_the_old_ones() {
    let kept = founder_home_in("again-lead", "home");
    let lead = serve(kept.clone(), "lead", ShellExecutor::new("again-exec"), Duration::from_secs(60)).await;
    let (home, old, _, _kept) = join_and_accept(&lead, "again-mac").await;
    let out = old.id_text();
    lead.server.edit_list(move |network, owner| network.remove(owner, &out)).await.unwrap();

    // the same keys in a folder of their own, as somebody has them who copied node.key
    let copied = scratch("again-copied");
    let thief = Home::at(copied.to_path_buf());
    keys::keep(&thief, &old).unwrap();
    let mut quiet = |_: &str| {};
    let joiner = client::join(&thief, &old, Some("again-mac"), Some(Direct { id: lead.dial, addr: lead.addr }), None, Duration::from_secs(60), &mut quiet);
    let server = lead.server.clone();
    let person = async {
        let (handle, ..) = until("the request to join", || server.waiting().into_iter().next()).await;
        server.decide(&handle, "accept").await
    };
    let (joined, decided) = tokio::join!(joiner, person);
    assert!(joined.is_err() && decided.unwrap_err().contains("was taken out of this network"));
    assert_eq!(names_of(&lead.home), ["again-lead"]);

    // the person moves on with new keys
    let have = network::summary(&home).unwrap().unwrap();
    assert_eq!(network::forget_files(&home, &have.name, &have.id), Ok(keys::Gone::All));
    let (_, new, _, _kept) = join_and_accept(&lead, "again-mac").await;
    assert_ne!(new.id(), old.id());
    assert_eq!(names_of(&lead.home), ["again-lead", "again-mac"]);
    assert!(refused_by(&thief_with_list(&thief, &lead), &lead).await.contains("list of members"));
}

/// Gives a folder with keys the list of `node` as well.
fn thief_with_list(home: &Home, node: &Node) -> Home {
    let list = view(&node.home);
    let text = fs::read_to_string(node.home.members_file()).unwrap();
    let _ = members::accept_first(home, &list.name, &list.owner, &text).unwrap();
    Home::at(home.dir.clone())
}

/// Somebody makes another network of the same name in the folder while the listener runs: nothing says which of the two holds, so it lets nobody in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_listener_that_finds_the_list_of_another_network_in_its_folder_lets_nobody_in_and_says_so() {
    let kept = founder_home_in("other-lead", "home");
    let lead = serve(kept.clone(), "lead", ShellExecutor::new("other-exec"), Duration::from_secs(60)).await;
    let (mac, _, _, _kept) = join_and_accept(&lead, "other-mac").await;
    assert_eq!(lead.server.lets_in(), LetsIn::Members);
    // the same owner, name and folder: the first network was given up
    let owner = keys::load_owner(&lead.home).unwrap().unwrap();
    fs::remove_file(lead.home.members_file()).unwrap();
    let elsewhere = scratch("other-new");
    let new = Home::at(elsewhere.to_path_buf());
    let _ = members::found(&new, &owner, &Identity::generate().unwrap(), "new", "home").unwrap();
    fs::copy(new.members_file(), lead.home.members_file()).unwrap();

    let LetsIn::Nobody(why) = lead.server.lets_in() else { panic!("it goes on with one of the two") };
    assert!(why.contains("founded again"), "{why}");
    assert!(lead.server.said().iter().any(|line| line.contains("lets nobody in")), "{:?}", lead.server.said());
    refused_by(&mac, &lead).await;
}

/// Two computers of the owner sign the next list at the same moment: both lists have one number. No machine takes the other list, and the owner reads it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_lists_with_one_number_are_told_to_the_owner_and_the_next_change_fixes_them() {
    let kept = founder_home_in("fork-lead", "home");
    let lead = serve(kept.clone(), "lead", ShellExecutor::new("fork-exec"), Duration::from_secs(60)).await;
    let (other, _keep_other) = join_serving(&lead, "fork-other").await;
    // the second computer of the owner has a copy of the folder from before
    let copy = scratch("fork-copy");
    let second = Home::at(copy.to_path_buf());
    second.ensure().unwrap();
    for (from, to) in [(lead.home.members_file(), second.members_file()), (lead.home.network_file(), second.network_file())] {
        fs::copy(from, to).unwrap();
    }
    let owner = keys::load_owner(&lead.home).unwrap().unwrap();
    let add = |home: &Home, name: &str| {
        let (network, _) = members::load(home).unwrap().unwrap();
        let added = members::Member::of(&Identity::generate().unwrap(), name, Role::Member);
        let _ = network.add(&owner, &added).unwrap();
        network.text().unwrap()
    };
    let text = add(&second, "from-second");
    let _ = add(&lead.home, "from-lead");
    let took = members::load(&other.home).unwrap().unwrap().0.offer(&text).unwrap();
    assert_eq!(took.news, azlin_mesh::list::News::Newer);

    let answers = caller_of(&lead.home).await.push_list(&[]).await.unwrap();
    let row = answers.rows().iter().find(|(name, _)| name.to_string() == "fork-other").map(|(_, answer)| answer).unwrap();
    assert!(matches!(row, Row::Refused(why) if why.why == Why::OtherList), "{row:?}");
    assert!(other.server.said().iter().any(|line| line.contains("two different lists of members")), "{:?}", other.server.said());

    // the next change holds everywhere
    let _ = add(&lead.home, "from-lead-later");
    let answers = caller_of(&lead.home).await.push_list(&[]).await.unwrap();
    let row = answers.rows().iter().find(|(name, _)| name.to_string() == "fork-other").map(|(_, answer)| answer).unwrap();
    assert!(matches!(row, Row::Done(_)), "{row:?}");
    assert_eq!(names_of(&other.home), names_of(&lead.home));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_job_that_the_box_refuses_for_being_full_keeps_its_nonce_for_the_next_try() {
    let exec = ShellExecutor::new("fix1-s22-exec");
    let kept117 = founder_home("fix1-s22-box");
    let box_node = serve(kept117.clone(), "box", exec.clone(), Duration::from_secs(60)).await;
    let (home, lap, _, _kept) = join_and_accept(&box_node, "fix1-s22-mac").await;
    let box_id = box_node.id.to_string();
    let store = BlobStore::open(home.blobs_dir()).unwrap();
    let (_caller, conn) = dial(&home, &box_node).await;
    let mut codes = Vec::new();
    for n in 0..2 {
        let keep19 = scratch(&format!("fix1-s22-tree-{n}"));
        let code = client::start_detached(&conn, &lap, &store, tree_with(&keep19, "x"), &job("sleep 30"), now_s()).await.unwrap();
        codes.push(code);
    }
    let tree = format!("sha384:{}", "1".repeat(96));
    let body = signed::new_body(&lap, &box_id, &tree, &job("echo again").to_text(), now_s()).unwrap();
    let envelope = signed::sign(&lap, &body).unwrap();
    let is_full = |said: &Said| matches!(said, Said::Rejected { why } if why.contains("2 jobs already"));
    let full = first_word_of(&conn, &lap, &envelope).await;
    assert!(is_full(&full), "{full:?}");
    for code in &codes {
        client::cancel_job(&conn, &lap, code, now_s()).await.unwrap();
    }
    let mut answer = full;
    for _ in 0..60 {
        answer = first_word_of(&conn, &lap, &envelope).await;
        if !is_full(&answer) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert!(matches!(answer, Said::Accepted), "the same signed job is taken once a place is free: {answer:?}");
    conn.close();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn members_dial_each_other_by_the_addresses_the_founder_saw_and_hands_on() {
    let kept_lead1 = founder_home_in("hint1-lead", "home");
    let founder = serve(kept_lead1.clone(), "lead", ShellExecutor::new("hint1-exec"), Duration::from_secs(60)).await;
    let (first, _kept_a) = join_serving(&founder, "hint1-a").await;
    // the founder dials the machine that joined by the address the request came from and the port it said
    assert_eq!(client::hints_of(&founder.home, &first.id.to_string()), [first.addr]);
    assert_eq!(ping_by_hints(&founder, &first).await, "hint1-a");
    let (second, _kept_b) = join_serving(&founder, "hint1-b").await;
    // the answer of the founder names the machines that were in before
    assert_eq!(client::hints_of(&second.home, &first.id.to_string()), [first.addr]);
    assert_eq!(client::hints_of(&second.home, &founder.id.to_string()), [founder.addr]);
    // the list the founder handed to the first machine names the one that came after
    until("the first machine to hold the address of the second", || (client::hints_of(&first.home, &second.id.to_string()) == [second.addr]).then_some(())).await;
    assert_eq!(ping_by_hints(&first, &second).await, "hint1-b");
    assert_eq!(ping_by_hints(&second, &first).await, "hint1-a");
    assert_eq!(ping_by_hints(&founder, &second).await, "hint1-b");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_machine_that_leaves_out_its_port_is_dialed_on_the_port_of_the_machine_it_joined() {
    let kept_lead2 = founder_home_in("hint2-lead", "home");
    let founder = serve(kept_lead2.clone(), "lead", ShellExecutor::new("hint2-exec"), Duration::from_secs(60)).await;
    let (_home, old, _, _kept_old) = join_and_accept(&founder, "hint2-old").await;
    assert_eq!(client::hints_of(&founder.home, &old.id().to_string()), [SocketAddr::from(([127, 0, 0, 1], founder.addr.port()))]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pong_names_the_other_members_and_a_connection_puts_its_address_in_front() {
    let kept_lead3 = founder_home_in("hint3-lead", "home");
    let founder = serve(kept_lead3.clone(), "lead", ShellExecutor::new("hint3-exec"), Duration::from_secs(60)).await;
    let (first, _kept_a) = join_serving(&founder, "hint3-a").await;
    let (second, _kept_b) = join_serving(&founder, "hint3-b").await;
    until("the first machine to hold the address of the second", || (client::hints_of(&first.home, &second.id.to_string()) == [second.addr]).then_some(())).await;

    // a machine that lost what it held for the second asks the founder how it is and takes the address from the pong
    let a_id = first.id.to_string();
    client::remember(&first.home, &second.id.to_string(), &[]).unwrap();
    assert!(client::hints_of(&first.home, &second.id.to_string()).is_empty());
    let (caller, conn) = dial(&first.home, &founder).await;
    let pong = caller.ping(&conn).await.unwrap();
    assert_eq!(pong.about["hints"][second.id.to_string()], json!([second.addr.to_string()]));
    let _ = caller.sync(&conn, &pong).await;
    assert_eq!(client::hints_of(&first.home, &second.id.to_string()), [second.addr]);
    assert!(client::hints_of(&first.home, &a_id).is_empty());

    // the founder holds an old address first: the address the machine connects from goes in front with the port it said
    let stale: SocketAddr = format!("10.9.9.9:{}", first.addr.port()).parse().unwrap();
    client::remember(&founder.home, &a_id, &[stale]).unwrap();
    let (caller, conn) = dial(&first.home, &founder).await;
    caller.ping(&conn).await.unwrap();
    until("the founder to put the address in front", || (client::hints_of(&founder.home, &a_id) == [first.addr, stale]).then_some(())).await;
}

// ---------------------------------------------------------------------------------------------------------------
// secrets, long logs, and the jobs of a workflow run

/// A shell that takes the secrets of a job and shows them to the test.
struct SecretExecutor {
    shell: Arc<ShellExecutor>,
    got: Mutex<Vec<u8>>,
}

impl Executor for SecretExecutor {
    fn worker(&self) -> Result<Worker, String> {
        Ok(Worker::locked())
    }

    fn start(&self, spec: &Spec, fill: &mut dyn FnMut(&Path) -> Result<(), String>) -> Result<Box<dyn Running>, String> {
        self.shell.start(spec, fill)
    }

    fn start_with(&self, spec: &Spec, secrets: &[u8], sender: &str, fill: &mut dyn FnMut(&Path) -> Result<(), String>) -> Result<Box<dyn Running>, String> {
        assert!(!sender.is_empty(), "the box says who sent the job");
        *self.got.lock().unwrap() = secrets.to_vec();
        self.shell.start(spec, fill)
    }

    fn open(&self, code: &str) -> Option<Box<dyn Running>> {
        self.shell.open(code)
    }
}

const PACK: &[u8] = b"TOKEN\0hush-hush\0";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_secrets_of_a_job_reach_the_runner_of_the_box_and_no_file_of_either_machine() {
    let exec = Arc::new(SecretExecutor { shell: ShellExecutor::new("loop-secret-exec"), got: Mutex::new(Vec::new()) });
    let kept = founder_home("loop-secret-box");
    let box_node = serve(kept.clone(), "box", exec.clone(), Duration::from_secs(60)).await;
    let (home, lap, _, _kept) = join_and_accept(&box_node, "macs").await;
    let (store, job, _kept) = local_job("loop-secret-job", &name_of(&box_node), "cat input.txt", "hello\n");
    let setup = Setup { secrets: azlin_secrets::Zeroizing::new(PACK.to_vec()), ..setup_of(home.clone(), lap, Duration::from_secs(60)) };
    follow_in(&setup, &store, &job).await.unwrap();
    assert_eq!(job.state().status, Status::Passed, "{}", job.log_tail(9));
    assert_eq!(*exec.got.lock().unwrap(), PACK);
    for root in [home.dir.clone(), store.root.clone(), box_node.home.dir.clone(), exec.shell.base.to_path_buf()] {
        let mut names = Vec::new();
        files_below(&root, &root, &mut names);
        for name in names {
            let bytes = fs::read(root.join(&name)).unwrap_or_default();
            assert!(!bytes.windows(9).any(|w| w == b"hush-hush"), "{name} holds the secret");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_runner_that_takes_no_secrets_gets_no_job_with_one() {
    let exec = ShellExecutor::new("loop-nosecret-exec");
    let kept = founder_home("loop-nosecret-box");
    let box_node = serve(kept.clone(), "box", exec.clone(), Duration::from_secs(60)).await;
    let (home, lap, _, _kept) = join_and_accept(&box_node, "macn").await;
    let (store, job, _kept) = local_job("loop-nosecret-job", &name_of(&box_node), "echo ran", "x");
    let setup = Setup { secrets: azlin_secrets::Zeroizing::new(PACK.to_vec()), ..setup_of(home, lap, Duration::from_secs(60)) };
    follow_in(&setup, &store, &job).await.unwrap();
    assert_eq!((job.state().status, exec.started()), (Status::Failed, 0));
    assert!(job.log_tail(9).contains("takes no job with secrets"), "{}", job.log_tail(9));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_long_log_that_is_written_at_the_end_comes_whole() {
    let exec = ShellExecutor::new("loop-long-exec");
    let kept = founder_home("loop-long-box");
    let box_node = serve(kept.clone(), "box", exec.clone(), Duration::from_secs(60)).await;
    let (home, lap, _, _kept) = join_and_accept(&box_node, "macl").await;
    let (store, job, _kept) = local_job("loop-long-job", &name_of(&box_node), "i=0; while [ $i -lt 40000 ]; do echo \"line $i of a log that is long enough to need more than one piece\"; i=$((i+1)); done; echo the end", "x");
    follow_in(&setup_of(home, lap, Duration::from_secs(60)), &store, &job).await.unwrap();
    let log = fs::read_to_string(job.log_path()).unwrap();
    assert_eq!(log.lines().count(), 40001);
    assert!(log.ends_with("the end\n"));
    assert_eq!(log, fs::read_to_string(exec.base.join("job-0/log.txt")).unwrap());
}

/// A job of this machine that is a workflow job for `node`: `parts` names the files that go there.
fn workflow_job(name: &str, node: &str, command: &str) -> (Store, Job, crate::scratch::Scratch) {
    let (store, job, kept) = local_job(name, node, command, "x");
    let (src, index) = (store.root.join("src"), store.root.join("index"));
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("input.txt"), "from the run\n").unwrap();
    super::ci_net::write_index(Worker::locked(), &src, &["input.txt".to_string()], &index).unwrap();
    fs::write(job.dir.join("parts"), json!({"src": src, "index": index, "given": []}).to_string()).unwrap();
    (store, job, kept)
}

/// The follower of a job died, and a new one starts. The code in the record says that the job had begun: whatever is wrong here now, it is not a job that
/// nobody took, which would start on another machine.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_job_that_had_begun_is_never_turned_away() {
    let kept = founder_home("had-begun");
    let home: Home = (*kept).clone();
    let setup = setup_of(home.clone(), keys::load_or_create(&home).unwrap(), Duration::from_secs(5));
    let has_code = |job: &Job, node: &str| remote::write(job, &Record { node: node.to_string(), job: Some("job-1".to_string()), ..Record::default() }).unwrap();

    // its machine is not in the list any more
    let (store, begun, _kept) = workflow_job("had-begun-a", "gone", "echo deploy");
    has_code(&begun, "gone");
    follow_in(&setup, &store, &begun).await.unwrap();
    assert!(fault_file(&begun).starts_with("lost "), "{}", fault_file(&begun));
    assert_eq!(begun.state().status, Status::Lost);
    let (store, never, _kept) = workflow_job("had-begun-b", "gone", "echo deploy");
    follow_in(&setup, &store, &never).await.unwrap();
    assert!(fault_file(&never).starts_with("turned-away "), "{}", fault_file(&never));

    // this machine cannot even begin to ask: a file stands where its folder of files has to be
    let (_box, asked) = stand_in_box(&home, After::HungUp).await;
    fs::write(home.blobs_dir(), "in the way").unwrap();
    let (store, begun, _kept) = workflow_job("had-begun-c", "other", "echo deploy");
    has_code(&begun, "other");
    follow_in(&setup, &store, &begun).await.unwrap();
    assert!(fault_file(&begun).starts_with("stopped-answering - yes other"), "{}", fault_file(&begun));
    let (store, never, _kept) = workflow_job("had-begun-d", "other", "echo deploy");
    follow_in(&setup, &store, &never).await.unwrap();
    assert!(fault_file(&never).starts_with("turned-away "), "{}", fault_file(&never));
    assert_eq!(asked.load(Ordering::SeqCst), 0);
}

fn fault_file(job: &Job) -> String {
    fs::read_to_string(job.dir.join("fault")).unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_workflow_job_gets_the_files_of_the_run_and_a_box_that_is_gone_is_told_apart_from_one_that_says_no() {
    let exec = ShellExecutor::new("loop-ci-exec");
    let kept = founder_home("loop-ci-box");
    let box_node = serve(kept.clone(), "box", exec.clone(), Duration::from_secs(60)).await;
    let (home, lap, _, _kept) = join_and_accept(&box_node, "macc").await;
    let setup = |give_up| setup_of(home.clone(), keys::load_or_create(&home).unwrap(), give_up);
    drop(lap);
    let (store, good, _kept) = workflow_job("loop-ci-a", &name_of(&box_node), "cat input.txt");
    follow_in(&setup(Duration::from_secs(60)), &store, &good).await.unwrap();
    let log = fs::read_to_string(good.log_path()).unwrap();
    assert!(log.starts_with("from the run\nAzCI: no answer came back"), "it ran on the files of the run, and the log says why it does not count: {log}");
    assert_eq!(log.lines().count(), 2, "{log}");
    // the shell of this test passed and gives no answer: the job never reads as passed, not even for a moment
    assert!(fault_file(&good).starts_with("lost no answer came back"), "{}", fault_file(&good));
    assert_eq!(good.state().status, Status::Lost);

    // the box says no: the job never ran
    let (store, refused, _kept) = workflow_job("loop-ci-b", &name_of(&box_node), " ");
    follow_in(&setup(Duration::from_secs(60)), &store, &refused).await.unwrap();
    assert_eq!(refused.state().status, Status::Failed);
    assert!(fault_file(&refused).starts_with("turned-away "), "{}", fault_file(&refused));

    // the box does not know the job any more: whatever it did, its result is gone
    let (store, forgotten, _kept) = workflow_job("loop-ci-c", &name_of(&box_node), "x");
    remote::write(&forgotten, &Record { node: name_of(&box_node), job: Some("job-99".to_string()), ..Record::default() }).unwrap();
    follow_in(&setup(Duration::from_secs(60)), &store, &forgotten).await.unwrap();
    assert!(fault_file(&forgotten).starts_with("lost "), "{}", fault_file(&forgotten));
    assert_ne!(forgotten.state().status, Status::Passed);

    // the box is gone in the middle of the job
    let (store, orphan, _kept) = workflow_job("loop-ci-d", &name_of(&box_node), "sleep 30");
    let wait = setup(Duration::from_millis(200));
    let follower = follow_in(&wait, &store, &orphan);
    let unplug = async {
        until("the box to have started the job", || remote::read(&orphan).and_then(|record| record.job)).await;
        box_node._endpoint.close().await;
    };
    let (ended, ()) = tokio::time::timeout(Duration::from_secs(120), async { tokio::join!(follower, unplug) }).await.expect("the follower gives up");
    ended.unwrap();
    assert_eq!(orphan.state().status, Status::Lost);
    let fault = fault_file(&orphan);
    let words: Vec<&str> = fault.lines().next().unwrap().splitn(4, ' ').collect();
    assert_eq!((words[0], words[2], words[3]), ("stopped-answering", "yes", name_of(&box_node).as_str()), "{fault}");
    let last: u64 = words[1].parse().unwrap();
    assert!(crate::clock::now_ms().saturating_sub(last) < 120_000, "its last contact was during this test: {fault}");
}

/// The box was away for too long and is there again: its word about the job is told, and a job that nobody waits for does not go on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_a_box_says_too_late_is_told_and_a_job_that_still_runs_there_is_stopped() {
    let kept = founder_home("late-box");
    let box_node = serve(kept.clone(), "box", ShellExecutor::new("late-exec"), Duration::from_secs(60)).await;
    let (home, lap, _, _kept) = join_and_accept(&box_node, "late-mac").await;
    let store = BlobStore::open(home.blobs_dir()).unwrap();
    let setup = setup_of(home.clone(), keys::load_or_create(&home).unwrap(), Duration::from_secs(1));
    let (caller, conn) = dial(&home, &box_node).await;
    let keep = scratch("late-tree");
    let passed = client::start_detached(&conn, &lap, &store, tree_with(&keep, "x"), &job("true"), now_s()).await.unwrap();
    let runs = client::start_detached(&conn, &lap, &store, tree_with(&keep, "x"), &job("sleep 30"), now_s()).await.unwrap();
    let target = target_of(&box_node);
    for _ in 0..200 {
        if client::job_state(&conn, &lap, &passed, now_s()).await.unwrap().status != JobStatus::Running {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let word = |code: String| {
        let (setup, caller, target) = (&setup, &caller, &target);
        async move { late_word(setup, caller, target, &code).await.unwrap() }
    };
    assert!(matches!(word(passed).await, Late::Ended { status: Status::Passed, exit: Some(0), .. }));
    assert!(matches!(word(runs.clone()).await, Late::Stopped { .. }));
    assert_eq!(client::job_state(&conn, &lap, &runs, now_s()).await.unwrap().status, JobStatus::Cancelled);
    assert!(matches!(word("job-77".to_string()).await, Late::NotKnown { .. }));
    conn.close();
}

/// This machine did not hear that a box was taken out. It asks the machine with the owner key before a file goes there, and again before a result counts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_box_that_was_taken_out_gets_no_files_and_its_result_does_not_count() {
    let kept = founder_home("out-lead");
    let lead = serve(kept.clone(), "lead", ShellExecutor::new("out-exec"), Duration::from_secs(60)).await;
    let (before, _keep_before) = join_serving(&lead, "out-before").await;
    let (during, _keep_during) = join_serving(&lead, "out-during").await;
    let (mac, _lap, _, _keep_mac) = join_and_accept(&lead, "out-mac").await;
    for node in [&lead, &before, &during] {
        client::remember(&mac, &node.id.to_string(), &[node.addr]).unwrap();
    }
    until("the boxes to have the list", || (view(&before.home).serial == view(&lead.home).serial && view(&during.home).serial == view(&lead.home).serial).then_some(())).await;
    let take_out = |id: String| lead.server.edit_list(move |network, owner| network.remove(owner, &id));
    let setup = || setup_of(mac.clone(), keys::load_or_create(&mac).unwrap(), Duration::from_secs(60));

    // out before the job goes: nobody told this machine, nor the box
    take_out(before.id.to_string()).await.unwrap();
    assert!(view(&mac).find(&before.id).is_some() && view(&before.home).find(&before.id).is_some());
    let (store, never, _kept) = local_job("out-a", "out-before", "echo no", "x");
    follow_in(&setup(), &store, &never).await.unwrap();
    assert_eq!((never.state().status, never.state().exit), (Status::Failed, Some(127)));
    assert_eq!(remote::read(&never).unwrap().job, None, "it was not started");
    let log = fs::read_to_string(never.log_path()).unwrap();
    assert!(log.contains("not in the list of members"), "{log}");

    // out while the job runs: it says "passed", and that does not count
    let (store, job, _kept) = local_job("out-b", "out-during", "sleep 2; echo done", "x");
    let during_setup = setup();
    let follower = follow_in(&during_setup, &store, &job);
    let person = async {
        until("the box to have started the job", || remote::read(&job).and_then(|record| record.job)).await;
        take_out(during.id.to_string()).await.unwrap();
    };
    let (ended, ()) = tokio::join!(follower, person);
    ended.unwrap();
    assert_eq!(job.state().status, Status::Lost);
    let log = fs::read_to_string(job.log_path()).unwrap();
    assert!(log.contains("done") && log.contains("was taken out of the network while it ran the job"), "{log}");
}

/// A machine that slept has its list from before: somebody who was taken out since then must not find it believing the old one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_machine_that_slept_asks_the_others_before_it_lets_anybody_in_again() {
    let kept = founder_home("slept-lead");
    let lead = serve(kept.clone(), "lead", ShellExecutor::new("slept-exec"), Duration::from_secs(60)).await;
    let (sleeper, _keep_sleeper) = join_serving(&lead, "slept-box").await;
    let (gone_home, gone, _, _keep_gone) = join_and_accept(&lead, "slept-gone").await;
    until("both lists to be the same", || (view(&sleeper.home).serial == view(&lead.home).serial).then_some(())).await;
    let (caller, link) = dial(&gone_home, &sleeper).await;
    caller.ping(&link).await.unwrap();

    let out = gone.id_text();
    lead.server.edit_list(move |network, owner| network.remove(owner, &out)).await.unwrap();
    caller.ping(&link).await.expect("nobody has told the box yet");
    sleeper.server.sleep_a_minute();
    assert!(caller.ping(&link).await.is_err(), "a link from before the sleep ends");
    let why = refused_by(&gone_home, &sleeper).await;
    assert!(why.contains("list of members"), "{why}");
    assert!(view(&sleeper.home).find(&gone.id()).is_none());
}

/// A serving machine with a store: its jobs are counted there.
async fn serve_with_store(home: Home, name: &str, exec: Arc<dyn Executor>) -> Node {
    let identity = keys::load_or_create(&home).unwrap();
    let bound = endpoint::bind(&identity, None, Lan::Off).await.unwrap();
    let (owner, id, dial) = (keys::load_owner(&home).unwrap(), identity.id(), identity.dial());
    let store = Store::open_at(home.dir.join("store")).unwrap();
    let server = Server::new(Config { home: home.clone(), identity, owner, name: name.to_string(), exec, store: Some(store), limit_bytes: 1 << 30, request_lifetime: Duration::from_secs(60), quiet: true }).unwrap();
    let port = endpoint::port_of(&bound.endpoint).unwrap();
    tokio::spawn(server.clone().run(bound.endpoint.clone()));
    Node { home, server, id, dial, addr: SocketAddr::from(([127, 0, 0, 1], port)), _endpoint: bound.endpoint }
}

/// Two machines that count jobs of their own show the jobs of both, also those one counted before it was in the network.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_machines_of_a_network_hand_each_other_the_sums_of_their_jobs() {
    use azlin_metrics::tally::{cell::{day_of, hour_of, ServerId}, jobs::{self, Jobs, Which}};
    let kept = founder_home("stats-box");
    let box_node = serve_with_store(kept.clone(), "box", ShellExecutor::new("stats-box-exec")).await;
    let (home, _, _, _keep) = join_and_accept(&box_node, "lap").await;
    let lap = serve_with_store(home, "lap", ShellExecutor::new("stats-lap-exec")).await;
    client::remember(&box_node.home, &lap.id.to_string(), &[lap.addr]).unwrap();
    let dir = |node: &Node| crate::stats::folder(node.server.store.as_ref().unwrap());
    let day = day_of(hour_of(now_s()));
    let ran = |node: &Node, job: &str| crate::stats::add(&dir(node), day, &format!("acme/shop ci.yml {job}"), &jobs::begin).unwrap();
    ran(&lap, "before");
    for node in [&box_node, &lap] {
        let own = crate::stats::Machine { id: ServerId::parse(&node.id.to_string()).unwrap(), name: node.server.name.clone(), network: node.server.list().unwrap().id() };
        crate::stats::name_machine(&dir(node), &own).unwrap();
    }
    ran(&lap, "lap");
    ran(&box_node, "box");
    let shown = |node: &Node| {
        let found = Jobs::of(&crate::stats::read(&dir(node), 0).unwrap(), &Which::default(), 2, hour_of(now_s()));
        let mut names: Vec<String> = found.jobs.iter().map(|(name, _)| name.job.clone()).collect();
        names.sort();
        names
    };
    for (node, want) in [(&box_node, 2), (&lap, 1)] {
        let done = super::stats_net::round(&node.server, &node._endpoint).await;
        assert_eq!(done.iter().map(|(_, result)| result.clone()).collect::<Vec<_>>(), [Ok(want)], "{:?}", node.server.said());
    }
    assert_eq!(shown(&box_node), ["before", "box", "lap"]);
    assert_eq!(shown(&lap), ["before", "box", "lap"]);
    // A stranger gets nothing.
    let (stranger, _kept) = with_a_copy_of_the_list("stats-stranger", &box_node);
    if let Ok(link) = caller_of(&stranger).await.call(&target_of(&box_node)).await {
        let answer = link.ask(&Ask::Stats { ask: "list".to_string() }, &[], 1 << 20, Duration::from_secs(10)).await;
        assert!(answer.is_err(), "{answer:?}");
    }
}

#[path = "loopback_rights_test.rs"]
mod settings;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_member_tells_an_alert_over_its_link_and_a_stranger_to_the_text_is_refused() {
    use azlin_watch::{
        alert::{Alert, What},
        desk::{Question as Words, Reply, MOST_WORDS},
        signed::{NotTaken, Signed},
    };
    let kept = founder_home("alert-founder");
    let founder = serve(kept.clone(), "founder", ShellExecutor::new("alert-exec"), Duration::from_secs(60)).await;
    let (home, identity, _, _keep) = join_and_accept(&founder, "alert-member").await;
    let (_caller, link) = dial(&home, &founder).await;
    let alert = Alert { server: identity.id_text(), network: view(&home).id(), boot: 1, number: 1, at_ms: 1, version: String::new(), what: What::Ends, times: 1, evidence: Vec::new() };
    let mut replies = Vec::new();
    for signed in [Signed::sign(&alert, &identity.signing).unwrap(), Signed::sign(&Alert { network: "other".into(), ..alert }, &identity.signing).unwrap()] {
        let words = serde_json::to_vec(&Words::Alert { signed }).unwrap();
        let (said, reply) = link.ask(&Ask::Alert, &words, MOST_WORDS, Duration::from_secs(20)).await.unwrap();
        assert!(matches!(said, Said::Alert), "{said:?}");
        replies.push(serde_json::from_slice::<Reply>(&reply).unwrap());
    }
    assert_eq!(replies, [Reply::Taken, Reply::Refused { why: NotTaken::OtherNetwork }]);
}
