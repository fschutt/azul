//! The door of a job: every connection of its guests ends here, on this machine, whatever program makes it.
//!
//! The engine leads each connection to it (`--net-via`, a `CONNECT` with a word that is new for each step), so the door knows the step and the
//! name that was asked for. It answers in the name of the host, with the authority of this one run ([`azlin_tls::run_ca`]), and decides:
//!
//! * the calls to GitHub are answered by azci itself (`github_api.rs`), or go on with the token of the user when that was approved,
//! * a host that `azci.json` opens and its owner has approved gets the request, with the secrets that may go there put in on the way,
//! * everything else is refused, and a request that carries a secret to where it may not go is stopped, which makes the job red.
//!
//! The cargo of the store has no TLS. It finds the door on the loopback of the job as a proxy ([`Door::on_the_loopback`]) and says the whole address
//! (`GET https://HOST/PATH`); the rules are the same, and the door does the TLS.
//!
//! A step that holds the value of a secret has no door and no network at all.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io::{self, BufReader, Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex, PoisonError,
    },
    thread,
    time::{Duration, Instant},
};

use azlin_tls::run_ca::RunCa;

use crate::{
    azci_json::{self, Ask, JobRules, Target},
    door_http::{self as http, Answer, Body, Fault, Head, Length},
    door_log::{Line, Log, Verdict},
    door_out::{self, Sending, World},
    door_own::{self, NoMoreParts, Own},
    door_secrets::{Stop, Vault},
};

/// How many connections of one job are open at one time.
const MOST_CONNECTIONS: usize = 128;
/// The same for a native job: they are those of all its programs, and most of them go straight on.
const MOST_STRAIGHT: usize = 2_000;
/// A connection that goes straight on ends when neither side has said anything for so long.
const STILL: Duration = Duration::from_secs(2 * 3600);
/// A guest that says nothing for so long is not waited for.
const SILENCE: Duration = Duration::from_secs(600);
/// A connection that has not said where it goes.
const GREETING: Duration = Duration::from_secs(20);
/// How long one address of a host may take when there are others.
const KNOCK: Duration = Duration::from_millis(1500);
/// How long the end of a step waits for what its last requests came to.
const LAST_WORDS: Duration = Duration::from_secs(3);
/// How long a guest that is turned away may hold up the door.
const HOLDS_UP: Duration = Duration::from_millis(200);
/// How long the door tries to start a thread when the computer has none left for the moment.
const PATIENCE: Duration = Duration::from_secs(2);
/// What a guest is told that the door does not take. Its program shows it: `Received HTTP code 503 from proxy after CONNECT`.
static TURNED_AWAY: &str = "azci: too many connections are open, or this computer can start no more threads just now";
const MOST_SAID: usize = 40;
/// How much of a request that is refused is read to see whether a secret is in it.
const MOST_REFUSED: u64 = 64 << 20;
/// What a report shows of an address.
const MOST_SHOWN: usize = 120;

/// What a step did at the door that its report has to say.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Said {
    /// A secret on its way to where it may not go: the step has failed.
    pub stopped: BTreeSet<String>,
    /// Hosts that are not open.
    pub refused: BTreeSet<String>,
    /// What azci cannot answer, `no answer for GET ...`.
    pub unknown: BTreeSet<String>,
    /// What the report says and what changes nothing.
    pub notes: BTreeSet<String>,
    /// The step asked for something, whatever came of it.
    pub asked: bool,
    /// What was written: a release, a comment, a run that was started.
    pub wrote: BTreeSet<String>,
}

impl Said {
    pub fn is_empty(&self) -> bool {
        *self == Said::default()
    }

    fn add(list: &mut BTreeSet<String>, text: String) {
        if list.len() < MOST_SAID {
            list.insert(text);
        }
    }
}

struct Step {
    number: usize,
    label: String,
    /// It is an action, and not a script of the workflow.
    action: bool,
    /// It holds the value of a secret: it reaches GitHub and nothing else.
    holds: bool,
    said: Mutex<Said>,
    going: AtomicUsize,
}

/// What a step gets to reach the door.
pub struct Pass {
    /// `Bearer ...`: the word of the step, for the engine and never for the guest.
    pub word: String,
    step: Arc<Step>,
    /// The door on the loopback of the job, open as long as the step has its pass.
    #[cfg(unix)]
    _on_loopback: Option<OnLoopback>,
}

/// The port of the door on the loopback of a job. No program of a job listens there.
pub const LOOPBACK_PORT: u16 = 1;

#[cfg(unix)]
struct OnLoopback {
    socket: std::path::PathBuf,
    ended: Arc<AtomicBool>,
    /// The engine gives a port to a program that takes this lock: while the door has it, no program of the job stands in its place.
    _port: crate::fsio::Lock,
}

#[cfg(unix)]
impl Drop for OnLoopback {
    fn drop(&mut self) {
        self.ended.store(true, Ordering::Release);
        // the listener looks at the flag when somebody comes
        let _ = std::os::unix::net::UnixStream::connect(&self.socket); // drop: it only wakes the listener, which may have ended
        let _ = std::fs::remove_file(&self.socket); // drop: a socket that is gone is what is wanted
    }
}

/// A call to GitHub, as the provider gets it.
pub struct Asked<'a> {
    pub host: &'a str,
    pub method: &'a str,
    /// The parts of the path between the slashes, decoded.
    pub parts: Vec<String>,
    pub query: Vec<(String, String)>,
    pub head: &'a Head,
    /// It shows a secret of the job that is a login at GitHub: that of a person, for whom azci answers here too. The secret does not leave the machine.
    pub person: bool,
}

impl Asked<'_> {
    pub fn asks(&self, name: &str) -> Option<&str> {
        self.query.iter().find(|(there, _)| there == name).map(|(_, value)| value.as_str())
    }
}

/// What a provider says.
pub enum Reply {
    Whole(Answer),
    /// A file, streamed. `headers` say what it is.
    File { headers: Vec<(String, String)>, file: std::fs::File, bytes: u64 },
}

pub struct Provided {
    pub reply: Reply,
    /// What the call has written, for the report.
    pub wrote: Option<String>,
    /// The call is not known: this is what the report names.
    pub unknown: Option<String>,
}

impl Provided {
    pub fn whole(answer: Answer) -> Provided {
        Provided { reply: Reply::Whole(answer), wrote: None, unknown: None }
    }
}

/// Who answers for GitHub.
pub trait Provider: Send + Sync {
    /// `None`: the call is not about the repository of the job, and the rules of the network decide.
    fn answer(&self, asked: &Asked<'_>, body: &mut dyn Read) -> Option<Provided>;
    /// Whether [`Provider::answer`] would give one. Nothing is done.
    fn takes(&self, asked: &Asked<'_>) -> bool;
}

static METHODS: [&str; 17] = ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS", "PROPFIND", "PROPPATCH", "MKCOL", "COPY", "MOVE", "LOCK", "UNLOCK", "REPORT", "SEARCH", "PURGE"];
/// The hosts whose calls a provider sees first.
static GITHUB: [&str; 6] = ["api.github.com", "uploads.github.com", "github.com", "codeload.github.com", "raw.githubusercontent.com", "objects.githubusercontent.com"];

/// What a door is made of.
pub struct Setup {
    /// Those of the job that the door is for.
    pub rules: JobRules,
    pub vault: Arc<Vault>,
    pub own: Own,
    pub provider: Option<Box<dyn Provider>>,
    pub world: Box<dyn World>,
    pub log: Option<Log>,
    /// The word that a guest shows as its token for GitHub.
    pub token: String,
    /// The door of a native job: what azci does not answer goes straight on to a public address of a host that is open, and nobody reads it. The box of the job has no
    /// other way out.
    pub straight: bool,
    /// What goes straight on reaches public addresses only: always, but for a test with a server of its own.
    pub public_only: bool,
    /// When set, a non-GET/HEAD/OPTIONS request to `(host, path)` is refused unless this returns `true`.
    pub allow_write: Option<Box<dyn Fn(&str, &str) -> bool + Send + Sync>>,
}

/// The name under which a native job pushes to its repository (`https://azci.invalid/OWNER/NAME`): only this door knows it, so a push that misses the
/// door goes nowhere.
pub static OWN_GIT: &str = "azci.invalid";
/// Why a host is closed, and the line that opens it.
pub static NOT_OPEN: &str = "it is not open for this job (\"network\" in azci.json)";
/// The same for a host that only the workflows name.
pub static NOT_OPEN_TO_A_HOLDER: &str = "the job holds a secret, and azci.json does not name this host";
/// The hosts that a native job is answered for here.
static ANSWERED: [&str; 3] = ["api.github.com", "uploads.github.com", OWN_GIT];

struct Shared {
    setup: Setup,
    ca: RunCa,
    steps: Mutex<HashMap<String, Arc<Step>>>,
    open: AtomicUsize,
    ended: AtomicBool,
    /// How many guests were told [`TURNED_AWAY`] since the report of a step last said so.
    turned_away: AtomicUsize,
    /// The services of a job in a container by their names, each with the folder of its ports.
    services: Mutex<BTreeMap<String, std::path::PathBuf>>,
    has_services: AtomicBool,
    /// The address of a host that answered last.
    answered: Mutex<HashMap<String, SocketAddr>>,
}

impl Shared {
    /// Whether so many connections of the job are open that one more is not taken.
    fn is_full(&self) -> bool {
        self.open.load(Ordering::Acquire) >= if self.setup.straight || self.has_services.load(Ordering::Acquire) { MOST_STRAIGHT } else { MOST_CONNECTIONS }
    }

    /// Tells a guest that the door does not take it, and counts it for the report of the step. A connection that is closed without a word looks to a
    /// program like a broken network.
    fn turn_away(&self, stream: &mut (impl Read + Write)) {
        self.turned_away.fetch_add(1, Ordering::AcqRel);
        refuse_greeting(stream, 503, TURNED_AWAY);
        // its question is read and dropped: a connection that is closed over words nobody has read can lose the answer
        let _ = stream.read(&mut [0u8; 8 << 10]); // drop: whether it had asked already changes nothing
    }

    /// The step of a word, with one more connection that is going; `None`: no step has this word now.
    fn enter(&self, word: &str) -> Option<Arc<Step>> {
        let steps = self.steps.lock().unwrap_or_else(PoisonError::into_inner);
        steps.iter().find(|(there, _)| azul_crypto::ct::ct_eq(there.as_bytes(), word.as_bytes())).map(|(_, step)| {
            // counted before the step can end
            step.going.fetch_add(1, Ordering::AcqRel);
            step.clone()
        })
    }
}

pub struct Door {
    shared: Arc<Shared>,
    address: SocketAddr,
}

/// Where a request goes.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Way {
    /// To the host itself, or where the redirect leads.
    Out { to: Target, redirected: bool },
    Closed,
}

fn shown(text: &str) -> String {
    crate::textfmt::cut(&crate::terminal::plain(text).replace(['\n', '\t'], " "), MOST_SHOWN)
}

impl Door {
    /// Opens the door of a job, for at most `seconds`.
    pub fn open(name: &str, seconds: u64, setup: Setup) -> Result<Door, String> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|e| format!("the door of the job: {e}"))?;
        let address = listener.local_addr().map_err(|e| format!("the door of the job: {e}"))?;
        let ca = RunCa::new(name, azlin_tls::unix_now(), seconds)?;
        let shared = Arc::new(Shared { setup, ca, steps: Mutex::default(), open: AtomicUsize::new(0), ended: AtomicBool::new(false), turned_away: AtomicUsize::new(0), services: Mutex::default(), has_services: AtomicBool::new(false), answered: Mutex::default() });
        let inside = shared.clone();
        thread::Builder::new().name("door".to_string()).spawn(move || listen(&listener, &inside)).map_err(|e| format!("the door of the job: {e}"))?;
        Ok(Door { shared, address })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// The services that the steps reach by name.
    pub fn serves(&self, services: BTreeMap<String, std::path::PathBuf>) {
        self.shared.has_services.store(!services.is_empty(), Ordering::Release);
        *self.shared.services.lock().unwrap_or_else(PoisonError::into_inner) = services;
    }

    /// The certificate that the programs of the guest have to trust.
    pub fn certificate(&self) -> String {
        self.shared.ca.pem()
    }

    /// Lets a step in. The word of the one before is worth nothing any more.
    pub fn step(&self, number: usize, label: &str, action: bool, holds: bool) -> Result<Pass, String> {
        let step = Arc::new(Step { number, label: label.to_string(), action, holds, said: Mutex::default(), going: AtomicUsize::new(0) });
        let word = format!("Bearer {}", crate::door_secrets::word("")?);
        self.shared.steps.lock().unwrap_or_else(PoisonError::into_inner).insert(word.clone(), step.clone());
        Ok(Pass {
            word,
            step,
            #[cfg(unix)]
            _on_loopback: None,
        })
    }

    /// Opens the door for a step on the loopback of its job too, whose ports are Unix sockets in `folder`: there it takes requests with their whole
    /// address and without TLS. Whoever comes is a guest of the step, as nobody else sees the folder.
    #[cfg(unix)]
    pub fn on_the_loopback(&self, folder: &std::path::Path, pass: &mut Pass) -> Result<(), String> {
        let socket = folder.join(LOOPBACK_PORT.to_string());
        let failed = |e: io::Error| crate::fsio::io_error(&socket, &e);
        // the name that the engine gives to the lock of a port (job-loopback.patch, `Kept::lock_of`)
        let port = crate::fsio::lock_file_for(&folder.join(format!("{LOOPBACK_PORT}~")), LAST_WORDS)?.ok_or_else(|| format!("a program of the job has port {LOOPBACK_PORT} of the loopback, where azci listens"))?;
        match std::fs::remove_file(&socket) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(failed(e)),
            _ => {}
        }
        let listener = std::os::unix::net::UnixListener::bind(&socket).map_err(failed)?;
        let ended = Arc::new(AtomicBool::new(false));
        let (shared, word, over) = (self.shared.clone(), pass.word.clone(), ended.clone());
        pass._on_loopback = Some(OnLoopback { socket: socket.clone(), ended, _port: port });
        thread::Builder::new().name("door-loopback".to_string()).spawn(move || listen_on_loopback(&listener, &shared, &word, &over)).map_err(failed)?;
        Ok(())
    }

    #[cfg(not(unix))]
    pub fn on_the_loopback(&self, _: &std::path::Path, _: &mut Pass) -> Result<(), String> {
        Ok(())
    }

    /// The step has ended: what it did here.
    pub fn end(&self, pass: &Pass) -> Said {
        self.shared.steps.lock().unwrap_or_else(PoisonError::into_inner).remove(&pass.word);
        let began = Instant::now();
        while pass.step.going.load(Ordering::Acquire) > 0 && began.elapsed() < LAST_WORDS {
            thread::sleep(Duration::from_millis(20));
        }
        // what is still going was looked at before it left: it waits for its host, and nobody is there for the answer
        let mut said = std::mem::take(&mut *pass.step.said.lock().unwrap_or_else(PoisonError::into_inner));
        let away = self.shared.turned_away.swap(0, Ordering::AcqRel);
        if away > 0 {
            Said::add(&mut said.notes, format!("{away} connections were not taken: {}", TURNED_AWAY.trim_start_matches("azci: ")));
        }
        said
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        self.shared.ended.store(true, Ordering::Release);
        self.shared.steps.lock().unwrap_or_else(PoisonError::into_inner).clear();
        // the listener looks at the flag when somebody comes
        let _ = TcpStream::connect_timeout(&self.address, Duration::from_secs(1));
    }
}

/// Takes one off a count when it goes, whatever ends the work. It was put on before.
struct Count<'a>(&'a AtomicUsize);

impl Drop for Count<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Starts something again and again for `patience`, with short breaks: a computer that is out of threads or files mostly has some a moment later.
fn patiently<T>(patience: Duration, mut start: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let began = Instant::now();
    loop {
        match start() {
            Err(_) if began.elapsed() < patience => thread::sleep(Duration::from_millis(50)),
            done => return done,
        }
    }
}

type Work = Box<dyn FnOnce() + Send>;

fn guest_thread(work: Work) -> io::Result<()> {
    thread::Builder::new().name("door-guest".to_string()).stack_size(1 << 20).spawn(work).map(drop)
}

/// Gives a connection a thread of its own, where `serve` looks after it. `start` starts a thread. When none starts within `patience`, the connection
/// comes back, so that its guest can be told.
fn on_its_own<S: Send + 'static>(stream: S, serve: impl FnOnce(S) + Send + 'static, patience: Duration, start: impl Fn(Work) -> io::Result<()>) -> Result<(), S> {
    // a start that fails drops what it was given: the connection waits here for the next one
    let waits = Arc::new(Mutex::new(Some((stream, serve))));
    let made = patiently(patience, || {
        let waits = waits.clone();
        start(Box::new(move || {
            let taken = waits.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let Some((stream, serve)) = taken {
                serve(stream);
            }
        }))
    });
    if made.is_ok() {
        // the thread is there, and takes the connection when it runs, perhaps only after this function has ended
        return Ok(());
    }
    // the lock is let go before the end of the function
    let left = waits.lock().unwrap_or_else(PoisonError::into_inner).take();
    match left {
        Some((stream, _)) => Err(stream),
        None => Ok(()),
    }
}

fn listen(listener: &TcpListener, shared: &Arc<Shared>) {
    for stream in listener.incoming() {
        if shared.ended.load(Ordering::Acquire) {
            return;
        }
        let Ok(stream) = stream else {
            // out of files, for a moment
            thread::sleep(Duration::from_millis(50));
            continue;
        };
        let away = |mut stream: TcpStream| {
            // a guest that says nothing holds up the others that wait for the door only for this moment
            // without the limit it gets no answer: the connection is closed
            if stream.set_read_timeout(Some(HOLDS_UP)).and(stream.set_write_timeout(Some(HOLDS_UP))).is_ok() {
                shared.turn_away(&mut stream);
            }
        };
        if shared.is_full() {
            away(stream);
            continue;
        }
        shared.open.fetch_add(1, Ordering::AcqRel);
        let inside = shared.clone();
        let serve = move |stream: TcpStream| {
            let _one = Count(&inside.open);
            greet(&inside, stream);
        };
        if let Err(stream) = on_its_own(stream, serve, PATIENCE, guest_thread) {
            shared.open.fetch_sub(1, Ordering::AcqRel);
            away(stream);
        }
    }
}

#[cfg(unix)]
fn listen_on_loopback(listener: &std::os::unix::net::UnixListener, shared: &Arc<Shared>, word: &str, ended: &AtomicBool) {
    use std::os::unix::net::UnixStream;
    for stream in listener.incoming() {
        if ended.load(Ordering::Acquire) || shared.ended.load(Ordering::Acquire) {
            return;
        }
        let Ok(stream) = stream else {
            // out of files, for a moment
            thread::sleep(Duration::from_millis(50));
            continue;
        };
        let away = |mut stream: UnixStream| {
            if stream.set_read_timeout(Some(HOLDS_UP)).and(stream.set_write_timeout(Some(HOLDS_UP))).is_ok() {
                shared.turn_away(&mut stream);
            }
        };
        if shared.is_full() {
            away(stream);
            continue;
        }
        if stream.set_read_timeout(Some(SILENCE)).and(stream.set_write_timeout(Some(SILENCE))).is_err() {
            // the guest is gone already
            continue;
        }
        let Some(step) = shared.enter(word) else { return };
        shared.open.fetch_add(1, Ordering::AcqRel);
        let (inside, of) = (shared.clone(), step.clone());
        let serve = move |stream: UnixStream| {
            let (_one, _of_the_step) = (Count(&inside.open), Count(&of.going));
            let mut stream = BufReader::new(stream);
            let visit = Visit { shared: &inside, step: &of };
            while visit.with_its_address(&mut stream) {}
        };
        if let Err(stream) = on_its_own(stream, serve, PATIENCE, guest_thread) {
            shared.open.fetch_sub(1, Ordering::AcqRel);
            step.going.fetch_sub(1, Ordering::AcqRel);
            away(stream);
        }
    }
}

/// The host and the path of a request that says its whole address.
#[cfg(unix)]
fn whole(target: &str) -> Option<(String, String)> {
    let rest = target.strip_prefix("https://")?;
    let (name, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let host = name.strip_suffix(":443").unwrap_or(name).to_ascii_lowercase();
    let is_public = azci_json::is_host(&host) && host.parse::<IpAddr>().is_err();
    is_public.then(|| (host, if path.is_empty() { "/".to_string() } else { path.to_string() }))
}

/// The word of a step: as the engine says it, or as a program does that has the door for its proxy (`http://azci:WORD@127.0.0.1:PORT`).
fn word_of(said: &str) -> String {
    let basic = said.split_once(' ').filter(|(kind, _)| kind.eq_ignore_ascii_case("basic")).and_then(|(_, code)| crate::cache_goprog::base64_decode(code.trim())).and_then(|bytes| String::from_utf8(bytes).ok());
    match basic.as_deref().and_then(|text| text.split_once(':')) {
        Some(("azci", word)) => format!("Bearer {word}"),
        _ => said.to_string(),
    }
}

/// The words that the engine says for the guest: `CONNECT host:port` with the word of the step.
fn greet(shared: &Shared, stream: TcpStream) {
    let _ = (stream.set_read_timeout(Some(GREETING)), stream.set_write_timeout(Some(SILENCE)), stream.set_nodelay(true));
    let mut writer = match patiently(PATIENCE, || stream.try_clone()) {
        Ok(writer) => writer,
        Err(_) => return shared.turn_away(&mut &stream),
    };
    // one byte at a time from the socket: what follows the greeting belongs to the TLS of the guest
    let mut reader = BufReader::with_capacity(1, &stream);
    let head = match http::read_head(&mut reader) {
        Ok(Some(head)) => head,
        Ok(None) => return,
        Err(fault) => return refuse_greeting(&mut writer, if fault.0 == 0 { 400 } else { fault.0 }, fault.1),
    };
    let word = word_of(head.header("proxy-authorization").unwrap_or(""));
    let Some(step) = shared.enter(&word) else { return refuse_greeting(&mut writer, 407, "this door is for the steps of a job") };
    let _one = Count(&step.going);
    serve(shared, &step, &head, stream, &mut writer);
}

fn refuse_greeting(writer: &mut impl Write, status: u16, why: &str) {
    let answer = Answer::error(status, why);
    // curl and git say the word of a proxy only when they are asked for it
    let answer = if status == 407 { answer.with("Proxy-Authenticate", "Basic realm=\"azci\"") } else { answer };
    let _ = http::write_answer(writer, "CONNECT", &answer, false);
}

fn serve(shared: &Shared, step: &Arc<Step>, head: &Head, stream: TcpStream, writer: &mut TcpStream) {
    if head.method != "CONNECT" {
        // apt asks its servers without TLS and checks the signatures itself
        return match plain(head).filter(|_| shared.setup.straight) {
            Some((host, _)) if shared.setup.vault.found_in(head.target.as_bytes()).is_some() || shared.setup.vault.found_in_host(&host).is_some() || !azci_json::is_host(&host) => refuse_greeting(writer, 403, "azci: only a public name is reached"),
            Some((host, asks)) => {
                step.said.lock().unwrap_or_else(PoisonError::into_inner).asked = true;
                if !shared.setup.rules.opens(&host) {
                    Visit { shared, step }.refused(&host, &head.method, "", NOT_OPEN);
                    return refuse_greeting(writer, 403, "azci: this host is not open for the job");
                }
                straight_on(shared, &host, 80, &stream, writer, Some(&asks))
            }
            None => refuse_greeting(writer, 501, "the door takes CONNECT"),
        };
    }
    let visit = Visit { shared, step };
    visit.say(|said| said.asked = true);
    let Some((host, port)) = head.target.rsplit_once(':').and_then(|(host, port)| Some((host.to_ascii_lowercase(), port.parse::<u16>().ok()?))) else {
        return refuse_greeting(writer, 400, "that is no name and no port");
    };
    // a name can carry a secret by itself: `value.evil.example`
    if let Some(secret) = shared.setup.vault.found_in(head.target.as_bytes()).or_else(|| shared.setup.vault.found_in_host(&host)) {
        visit.stopped(&Stop { secret: secret.to_string(), why: "it is in the name of a host".to_string() }, "a host", "CONNECT", "");
        return refuse_greeting(writer, 403, "azci stopped this");
    }
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let service = shared.services.lock().unwrap_or_else(PoisonError::into_inner).get(bare).cloned();
    if let Some(folder) = service {
        return to_a_service(shared, &folder, port, &stream, writer);
    }
    if shared.setup.straight && !(port == 443 && ANSWERED.contains(&bare)) {
        if !shared.setup.rules.opens(bare) {
            visit.refused(bare, "CONNECT", "", NOT_OPEN);
            return refuse_greeting(writer, 403, "azci: this host is not open for the job");
        }
        return straight_on(shared, bare, port, &stream, writer, None);
    }
    if bare.parse::<IpAddr>().is_ok() || !azci_json::is_host(&host) {
        visit.refused(&host, "CONNECT", "", "only a public name is reached, no address and no name of this machine or this network");
        return refuse_greeting(writer, 403, "azci: only a public name is reached");
    }
    if port != 443 && port != 80 {
        visit.refused(&format!("{host}:{port}"), "CONNECT", "", "only https is let through");
        return refuse_greeting(writer, 403, "azci: only https is let through");
    }
    let _ = stream.set_read_timeout(Some(SILENCE));
    if writer.write_all(b"HTTP/1.1 200 OK\r\n\r\n").is_err() {
        return;
    }
    if port == 80 {
        let mut inside = BufReader::new(stream);
        // nothing leaves without TLS: it is read to see what it carries
        while visit.one(&host, false, &mut inside) {}
        return;
    }
    let Ok(mut inside) = shared.ca.accept(&host, stream) else { return };
    if let Err(why) = inside.shake() {
        // a program that asked and went away has said nothing
        if !why.is_empty() {
            visit.refused(&host, "CONNECT", "", &format!("the program does not take the certificate of the run ({why})"));
        }
        return;
    }
    let mut inside = BufReader::new(inside);
    while visit.one(&host, true, &mut inside) {}
    inside.into_inner().finish();
}

/// The host of a question without TLS (`GET http://HOST/PATH`), and the question as that host takes it: one for each connection.
fn plain(head: &Head) -> Option<(String, Vec<u8>)> {
    let rest = head.target.strip_prefix("http://").filter(|_| matches!(head.method.as_str(), "GET" | "HEAD"))?;
    let (name, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let host = name.strip_suffix(":80").unwrap_or(name).to_ascii_lowercase();
    let mut out = format!("{} {} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n", head.method, if path.is_empty() { "/" } else { path });
    for (name, value) in &head.headers {
        let lower = name.to_ascii_lowercase();
        if !lower.starts_with("proxy-") && !matches!(lower.as_str(), "host" | "connection" | "keep-alive" | "upgrade" | "te" | "transfer-encoding" | "content-length") {
            out.push_str(&format!("{name}: {value}\r\n"));
        }
    }
    out.push_str("\r\n");
    Some((host, out.into_bytes()))
}

/// The addresses of a host in the order to try them: the one that answered `last`, then the two kinds in turns. Of the many addresses of the archive of
/// Ubuntu some answer nothing for days.
fn in_turns(found: Vec<std::net::SocketAddr>, last: Option<std::net::SocketAddr>) -> Vec<std::net::SocketAddr> {
    let (six, four): (Vec<_>, Vec<_>) = found.iter().copied().partition(std::net::SocketAddr::is_ipv6);
    let mut out: Vec<_> = last.filter(|at| found.contains(at)).into_iter().collect();
    for at in 0..six.len().max(four.len()) {
        out.extend(four.get(at).into_iter().chain(six.get(at)).copied().filter(|at| Some(*at) != last));
    }
    out
}

/// The first of them that answers: each gets a short time, and when none has used it, each gets the whole one.
fn reached(all: &[std::net::SocketAddr]) -> Option<TcpStream> {
    [KNOCK, GREETING].iter().find_map(|wait| all.iter().find_map(|at| TcpStream::connect_timeout(at, *wait).ok()))
}

/// Takes the bytes of a connection to where it goes and back, as a proxy does. `asks`: what the other side is asked first, for a program that
/// speaks to the door as to the server itself. Only a public address is reached: it is looked up here, and what was looked at is what is called.
fn straight_on(shared: &Shared, host: &str, port: u16, near: &TcpStream, writer: &mut TcpStream, asks: Option<&[u8]>) {
    let found = std::net::ToSocketAddrs::to_socket_addrs(&(host, port)).map(Iterator::collect::<Vec<_>>).unwrap_or_default();
    let open = |at: &std::net::SocketAddr| !shared.setup.public_only || door_out::is_outside(at.ip());
    if !found.is_empty() && !found.iter().any(open) {
        return refuse_greeting(writer, 403, "azci: only a public address is reached");
    }
    let last = shared.answered.lock().unwrap_or_else(PoisonError::into_inner).get(host).copied();
    let Some(mut far) = reached(&in_turns(found.into_iter().filter(open).collect(), last)) else {
        return refuse_greeting(writer, 502, "azci: the host is not reached");
    };
    if let Ok(at) = far.peer_addr() {
        shared.answered.lock().unwrap_or_else(PoisonError::into_inner).insert(host.to_string(), at);
    }
    let look = Some(Duration::from_secs(20));
    let _ = (far.set_read_timeout(look), far.set_nodelay(true), near.set_read_timeout(look), near.set_write_timeout(None));
    let begun = match asks {
        Some(asks) => far.write_all(asks),
        None => writer.write_all(b"HTTP/1.1 200 OK\r\n\r\n"),
    };
    if begun.is_err() {
        return;
    }
    // the server is silent while a long file goes up: only the silence of both ends it
    let (began, heard) = (Instant::now(), std::sync::atomic::AtomicU64::new(0));
    let is_still = || began.elapsed().as_secs().saturating_sub(heard.load(Ordering::Relaxed)) > STILL.as_secs() || shared.ended.load(Ordering::Acquire);
    let carry = |mut from: &TcpStream, mut to: &TcpStream| {
        let mut part = [0u8; 16 << 10];
        loop {
            match from.read(&mut part) {
                Ok(0) => break,
                Ok(some) => {
                    heard.store(began.elapsed().as_secs(), Ordering::Relaxed);
                    if to.write_all(&part[..some]).is_err() {
                        break;
                    }
                }
                Err(why) if matches!(why.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) && !is_still() => {}
                Err(_) => break,
            }
        }
        // one side has said all: the other hears it, and answers still
        let _ = to.shutdown(std::net::Shutdown::Write);
    };
    if asks.is_some() {
        // one question for each connection: what a program sends after it belongs to the next one, and it asks that again
        carry(&far, near);
        // it is read and dropped: a connection that is closed over words nobody has read takes the end of the answer with it
        if near.set_read_timeout(Some(LAST_WORDS)).is_err() {
            // without a limit of time the words are not waited for
            return;
        }
        let (mut dropped, mut near_) = ([0u8; 4 << 10], near);
        for _ in 0..64 {
            if near_.read(&mut dropped).unwrap_or(0) == 0 {
                break;
            }
        }
        let _ = near.shutdown(std::net::Shutdown::Both);
        return;
    }
    let to_far = || carry(near, &far);
    thread::scope(|scope| {
        let there = patiently(PATIENCE, || thread::Builder::new().name("door-there".to_string()).stack_size(1 << 18).spawn_scoped(scope, to_far));
        if there.is_ok() {
            carry(&far, near);
        } else {
            // it was told 200 already: only the report can say why its connection ends
            shared.turned_away.fetch_add(1, Ordering::AcqRel);
        }
    });
}

/// Takes a connection to a service of the job, whose ports are Unix sockets in its folder.
#[cfg(unix)]
fn to_a_service(shared: &Shared, folder: &std::path::Path, port: u16, near: &TcpStream, writer: &mut TcpStream) {
    use std::os::unix::net::UnixStream;
    let Some(far) = [port.to_string(), format!("{port}.6")].iter().find_map(|name| UnixStream::connect(folder.join(name)).ok()) else {
        return refuse_greeting(writer, 502, "azci: the service does not listen on this port");
    };
    let _ = (near.set_read_timeout(None), near.set_write_timeout(None));
    if writer.write_all(b"HTTP/1.1 200 OK\r\n\r\n").is_err() {
        return;
    }
    let to_far = || {
        let _ = io::copy(&mut &*near, &mut &far);
        let _ = far.shutdown(std::net::Shutdown::Write);
    };
    thread::scope(|scope| {
        let there = patiently(PATIENCE, || thread::Builder::new().name("door-service".to_string()).stack_size(1 << 18).spawn_scoped(scope, to_far));
        if there.is_ok() {
            let _ = io::copy(&mut &far, &mut &*near);
            let _ = near.shutdown(std::net::Shutdown::Write);
        } else {
            shared.turned_away.fetch_add(1, Ordering::AcqRel);
        }
    });
}

#[cfg(not(unix))]
fn to_a_service(_: &Shared, _: &std::path::Path, _: u16, _: &TcpStream, writer: &mut TcpStream) {
    refuse_greeting(writer, 502, "azci: this system has no services");
}

/// One connection of a step.
struct Visit<'a> {
    shared: &'a Shared,
    step: &'a Arc<Step>,
}

impl Visit<'_> {
    fn say(&self, what: impl FnOnce(&mut Said)) {
        what(&mut self.step.said.lock().unwrap_or_else(PoisonError::into_inner));
    }

    fn log(&self, host: &str, method: &str, path: &str, status: u16, secrets: &[String], verdict: Verdict, why: &str) -> Result<(), String> {
        match &self.shared.setup.log {
            Some(log) => log.write(&Line { step: self.step.number, label: &self.step.label, host, method, path, status, secrets, verdict, why }),
            None => Ok(()),
        }
    }

    fn stopped(&self, stop: &Stop, host: &str, method: &str, path: &str) {
        let text = format!("azci stopped the secret {} on its way to {}: {}", stop.secret, shown(host), stop.why);
        self.say(|said| Said::add(&mut said.stopped, text));
        let _ = self.log(host, method, path, 403, std::slice::from_ref(&stop.secret), Verdict::Stopped, "");
    }

    fn refused(&self, host: &str, method: &str, path: &str, why: &str) {
        self.say(|said| Said::add(&mut said.refused, format!("{}: {why}", shown(host))));
        let _ = self.log(host, method, path, 403, &[], Verdict::Refused, why);
    }

    /// Where the network rules lead a request for this host.
    fn way(&self, host: &str) -> Way {
        let setup = &self.shared.setup;
        if self.step.holds && !(setup.provider.is_none() && matches!(host, "api.github.com" | "uploads.github.com")) {
            return Way::Closed;
        }
        let is_open = setup.rules.asks.iter().any(|ask| match ask {
            Ask::Allow { host: pattern, .. } => azci_json::fits(pattern, host),
            // a job that holds a secret reaches the hosts that are named and no other
            Ask::Open { .. } => setup.vault.is_empty(),
            Ask::Redirect { .. } | Ask::Github(_) | Ask::MayGo { .. } | Ask::From { .. } | Ask::InJob(_) | Ask::Deploy(_) | Ask::Branch(_) | Ask::Native(_) | Ask::CommitStatus | Ask::Environment(_) | Ask::Without { .. } => false,
        }) || (setup.vault.is_empty() && setup.rules.names(host))
            // the API of GitHub is answered for a native job: what it asks about another repository goes there, without the word of the run
            || (setup.straight && ANSWERED.contains(&host))
            // the host of a secret that this job holds
            || setup.vault.hosts().any(|pattern| azci_json::fits(pattern, host));
        // a redirect opens nothing: it leads a job on that may reach the host
        match (is_open, setup.rules.redirect(host)) {
            (false, _) => Way::Closed,
            (true, Some(to)) => Way::Out { to: to.clone(), redirected: true },
            (true, None) => Way::Out { to: Target { host: host.to_string(), port: 443, path: String::new() }, redirected: false },
        }
    }

    /// Reads one request and answers it. `false`: the connection ends.
    fn one<S: Read + Write>(&self, host: &str, tls: bool, stream: &mut BufReader<S>) -> bool {
        self.head(host, stream).is_some_and(|head| self.answer(host, tls, &head, stream))
    }

    /// The same for a request on the loopback of the job, which names its host itself (`GET https://HOST/PATH`). Its way out has TLS.
    #[cfg(unix)]
    fn with_its_address<S: Read + Write>(&self, stream: &mut BufReader<S>) -> bool {
        let Some(mut head) = self.head("a host", stream) else { return false };
        self.say(|said| said.asked = true);
        let named = whole(&head.target);
        // a name can carry a secret by itself: `value.evil.example`
        let name = head.target.split_once("://").map_or(head.target.as_str(), |(_, rest)| rest).split('/').next().unwrap_or("");
        if let Some(secret) = self.shared.setup.vault.found_in_host(name) {
            self.stopped(&Stop { secret: secret.to_string(), why: "it is in the name of a host".to_string() }, "a host", &head.method, "");
            let _ = http::write_answer(stream.get_mut(), &head.method, &Answer::error(403, "azci stopped this"), false);
            return false;
        }
        let Some((host, path)) = named else {
            self.refused("a host", &head.method, "", "only https to a public name is let through");
            let _ = http::write_answer(stream.get_mut(), &head.method, &Answer::error(400, "azci: a request here names its whole address, https://HOST/PATH with a public name"), false); // drop: a guest that went away reads no answer
            return false;
        };
        head.target = path;
        self.answer(&host, true, &head, stream)
    }

    /// The start of a request. `None`: there is none, or none that can be answered.
    fn head<S: Read + Write>(&self, host: &str, stream: &mut BufReader<S>) -> Option<Head> {
        let head = match http::read_head(stream) {
            Ok(Some(head)) => head,
            Ok(None) | Err(Fault(0, _)) => return None,
            Err(Fault(status, why)) => {
                self.refused(host, "?", "", why);
                let _ = http::write_answer(stream.get_mut(), "GET", &Answer::error(status, &format!("azci: {why}")), false);
                return None;
            }
        };
        if !METHODS.contains(&head.method.as_str()) {
            Body::new(stream, head.length).skip(MOST_REFUSED);
            self.refused(host, "?", "", "the method of its request is not known");
            let _ = http::write_answer(stream.get_mut(), "GET", &Answer::error(501, "azci: the method of the request is not known"), false);
            return None;
        }
        Some(head)
    }

    /// Answers a request to a host. `false`: the connection ends.
    fn answer<S: Read + Write>(&self, host: &str, tls: bool, head: &Head, stream: &mut BufReader<S>) -> bool {
        // a request names the host of its connection: another one would be a way around the rules
        let named = head.header("host").map(|value| value.strip_suffix(":443").or_else(|| value.strip_suffix(":80")).unwrap_or(value));
        if !head.target.starts_with('/') || named.is_some_and(|named| !named.eq_ignore_ascii_case(host)) || head.headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("host")).count() > 1 {
            self.refused(host, &head.method, "", "its request names another host");
            let _ = http::write_answer(stream.get_mut(), &head.method, &Answer::error(400, "azci: the request names another host than its connection"), false);
            return false;
        }
        if head.header("expect").is_some_and(|value| value.eq_ignore_ascii_case("100-continue")) && stream.get_mut().write_all(b"HTTP/1.1 100 Continue\r\n\r\n").is_err() {
            return false;
        }
        let known = tls && (GITHUB.contains(&host) || host == OWN_GIT);
        if known {
            if let Some(keep) = self.provided(host, head, stream) {
                return keep;
            }
        }
        match self.way(host) {
            // what the provider did not take is a push to another repository
            _ if host == OWN_GIT => self.closed(host, tls, head, stream),
            Way::Out { to, redirected } if tls => self.pass(host, &to, redirected, head, stream),
            _ => self.closed(host, tls, head, stream),
        }
    }

    /// Asks the provider. `None`: it has nothing to do with the call, and nothing of the body was read.
    fn provided<S: Read + Write>(&self, host: &str, head: &Head, stream: &mut BufReader<S>) -> Option<bool> {
        let host = if host == OWN_GIT { "github.com" } else { host };
        let setup = &self.shared.setup;
        let provider = setup.provider.as_ref()?;
        let parts: Option<Vec<String>> = head.path().trim_start_matches('/').split('/').map(|part| http::decoded(part, false)).collect();
        let query: Option<Vec<(String, String)>> = head
            .query()
            .split('&')
            .filter(|pair| !pair.is_empty())
            .map(|pair| {
                let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
                Some((http::decoded(name, true)?, http::decoded(value, true)?))
            })
            .collect();
        let (Some(parts), Some(query)) = (parts, query) else {
            let _ = http::write_answer(stream.get_mut(), &head.method, &Answer::error(400, "azci: the address cannot be read"), false);
            return Some(false);
        };
        // a HEAD is a GET whose body stays here
        let method = if head.method == "HEAD" { "GET" } else { &head.method };
        // the token of a person, by its stand-in or as it is: a call that is answered here needs none of it. Another secret is none
        let login = |value: &str| {
            let code = value.split_once(' ').filter(|(kind, _)| kind.eq_ignore_ascii_case("basic")).and_then(|(_, code)| crate::cache_goprog::base64_decode(code.trim())).unwrap_or_default();
            setup.vault.found_in(value.as_bytes()).or_else(|| setup.vault.found_in(&code)).is_some_and(|name| setup.vault.is_login_of_github(name))
        };
        let person = head.header("authorization").is_some_and(login);
        let asked = Asked { host, method, parts, query, head, person };
        if !provider.takes(&asked) {
            return None;
        }
        let (parts, query) = (&asked.parts, &asked.query);
        // what is written here can leave the machine later
        let texts = head.headers.iter().filter(|(name, _)| !(person && name.eq_ignore_ascii_case("authorization"))).flat_map(|(name, value)| [name, value]).chain(parts).chain(query.iter().flat_map(|(name, value)| [name, value])).chain([&head.target]);
        let heads = texts.into_iter().find_map(|text| setup.vault.found_in(text.as_bytes())).map(str::to_string);
        if let Some(secret) = heads {
            self.stopped(&Stop { secret, why: "it is in the request".to_string() }, host, &head.method, "");
            Body::new(stream, head.length).skip(MOST_REFUSED);
            let _ = http::write_answer(stream.get_mut(), &head.method, &Answer::error(403, "azci stopped this"), false);
            return Some(false);
        }
        let mut body = Body::new(stream, head.length);
        let mut guarded = setup.vault.guard(&mut body);
        let provided = provider.answer(&asked, &mut guarded)?;
        if let Some(secret) = guarded.found().map(str::to_string) {
            self.stopped(&Stop { secret, why: "it is in what the request sends".to_string() }, host, &head.method, head.path());
            body.skip(MOST_REFUSED);
            let _ = http::write_answer(stream.get_mut(), &head.method, &Answer::error(403, "azci stopped this"), false); // drop: a guest that went away reads no answer
            return Some(false);
        }
        let keep = head.keep && body.skip(1 << 20);
        self.say(|said| {
            if let Some(text) = &provided.wrote {
                Said::add(&mut said.wrote, crate::textfmt::cut(&crate::terminal::plain(text).replace(['\n', '\t'], " "), 400));
            }
            if let Some(text) = &provided.unknown {
                Said::add(&mut said.unknown, shown(text));
            }
        });
        let (status, sent) = match provided.reply {
            Reply::Whole(answer) => (answer.status, http::write_answer(stream.get_mut(), &head.method, &answer, keep)),
            Reply::File { headers, file, bytes } => (200, send_file(stream.get_mut(), &head.method, headers, file, bytes, keep)),
        };
        if self.log(host, &head.method, head.path(), status, &[], Verdict::Local, "").is_err() {
            return Some(false);
        }
        Some(keep && sent.is_ok())
    }

    /// Refuses a request, after a look at what it carries.
    fn closed<S: Read + Write>(&self, host: &str, tls: bool, head: &Head, stream: &mut BufReader<S>) -> bool {
        let vault = &self.shared.setup.vault;
        let mut found = vault.outgoing(host, &head.target, &head.headers).err();
        if found.is_none() {
            let mut body = Body::new(stream, head.length);
            let mut guarded = vault.guard((&mut body).take(MOST_REFUSED));
            let _ = io::copy(&mut guarded, &mut io::sink());
            found = guarded.found().map(|secret| Stop { secret: secret.to_string(), why: "it is in what the request sends".to_string() });
            // a program that is still sending would not read the answer
            body.skip(MOST_REFUSED);
        } else {
            Body::new(stream, head.length).skip(MOST_REFUSED);
        }
        let answer = match &found {
            Some(stop) => {
                self.stopped(stop, host, &head.method, "");
                Answer::error(403, "azci stopped this")
            }
            None => {
                let why = if host == OWN_GIT { "a job pushes to its own repository only" } else if tls && self.shared.setup.rules.names(host) { NOT_OPEN_TO_A_HOLDER } else if tls { NOT_OPEN } else { "nothing leaves without https" };
                self.refused(host, &head.method, head.path(), why);
                Answer::error(403, &format!("azci: {host}: {why}"))
            }
        };
        let _ = http::write_answer(stream.get_mut(), &head.method, &answer, false);
        false
    }

    /// Sends a request on, with its secrets, and the answer back.
    fn pass<S: Read + Write>(&self, host: &str, to: &Target, redirected: bool, head: &Head, stream: &mut BufReader<S>) -> bool {
        let setup = &self.shared.setup;
        let stop = |visit: &Self, stop: &Stop, stream: &mut BufReader<S>| {
            visit.stopped(stop, host, &head.method, "");
            let _ = http::write_answer(stream.get_mut(), &head.method, &Answer::error(403, &format!("azci stopped the secret {}: {}", stop.secret, stop.why)), false);
            false
        };
        let tells = setup.vault.tells(&to.host);
        let kept: Vec<(String, String)> = head
            .headers
            .iter()
            .filter(|(name, _)| !between_two(name) && !name.eq_ignore_ascii_case("host") && !name.eq_ignore_ascii_case("expect"))
            // an answer that is packed or comes in parts could carry a secret past the search
            .filter(|(name, _)| !tells || !["accept-encoding", "range", "if-range"].iter().any(|one| name.eq_ignore_ascii_case(one)))
            // the word of this run is for the door and for nobody else
            .filter(|(name, value)| !(name.eq_ignore_ascii_case("authorization") && self.is_token_of_the_run(value)))
            .cloned()
            .collect();
        let target = format!("{}{}", to.path, head.target);
        let outgoing = match setup.vault.outgoing(&to.host, &target, &kept) {
            Ok(outgoing) => outgoing,
            Err(why) => {
                Body::new(stream, head.length).skip(MOST_REFUSED);
                return stop(self, &why, stream);
            }
        };
        let mut body = Body::new(stream, head.length);
        let mut front = Vec::new();
        let writes = !matches!(head.method.as_str(), "GET" | "HEAD" | "OPTIONS");
        if writes && setup.allow_write.as_ref().is_some_and(|allow| !allow(&to.host, head.path())) {
            let why = format!("{} {} is not allowed for this job", head.method, shown(head.path()));
            self.refused(host, &head.method, head.path(), &why);
            body.skip(MOST_REFUSED);
            let _ = http::write_answer(stream.get_mut(), &head.method, &Answer::error(403, &format!("azci: {why}")), false);
            return false;
        }
        if writes && (&mut body).take(door_own::FRONT).read_to_end(&mut front).is_err() {
            return false;
        }
        if writes && matches!(to.host.as_str(), "api.github.com" | "uploads.github.com") && !self.step.action && setup.rules.github() != azci_json::Answer::GitHub {
            // a script of the workflow that publishes is not run here, and this one looked as if azci answered it
            let why = "a script writes to GitHub itself only when azci.json says that GitHub answers";
            self.refused(host, &head.method, head.path(), why);
            body.skip(MOST_REFUSED);
            let _ = http::write_answer(stream.get_mut(), &head.method, &Answer::error(403, &format!("azci: {why}")), false);
            return false;
        }
        if !outgoing.used.is_empty() || writes {
            if let Err(why) = setup.own.allows(&to.host, &head.method, target.split('?').next().unwrap_or(""), head.header("content-type").unwrap_or(""), &front) {
                let why = format!("{} {}: {why}", head.method, shown(head.path()));
                body.skip(MOST_REFUSED);
                if let Some(secret) = outgoing.used.first() {
                    return stop(self, &Stop { secret: secret.clone(), why }, stream);
                }
                self.refused(host, &head.method, head.path(), &why);
                let _ = http::write_answer(stream.get_mut(), &head.method, &Answer::error(403, &format!("azci: {why}")), false);
                return false;
            }
        }
        // the log knows of a secret before the secret leaves
        if let Err(why) = self.log(host, &head.method, head.path(), 0, &outgoing.used, Verdict::Sent, "") {
            self.say(|said| Said::add(&mut said.stopped, format!("the log of the door cannot be written: {why}")));
            let _ = http::write_answer(stream.get_mut(), &head.method, &Answer::error(502, "azci: the log of the door cannot be written"), false);
            return false;
        }
        // the rest of a form that names a package is read for a second name
        let divider = matches!(to.host.as_str(), "upload.pypi.org" | "test.pypi.org").then(|| door_own::divider(head.header("content-type").unwrap_or(""))).flatten();
        let rest: Box<dyn Read + '_> = match &divider {
            Some(divider) if writes => Box::new(NoMoreParts::new(&mut body, divider, &front)),
            _ => Box::new(&mut body),
        };
        let mut guarded = setup.vault.guard(front.as_slice().chain(rest));
        let has_body = head.length != Length::None;
        let came = setup.world.send(Sending { host: &to.host, port: to.port, method: &head.method, target: &outgoing.target, headers: &outgoing.headers, body: has_body.then_some(&mut guarded as &mut dyn Read) });
        let found = guarded.found().map(str::to_string);
        drop(guarded);
        if let Some(secret) = found {
            body.skip(MOST_REFUSED);
            return stop(self, &Stop { secret, why: "it is in what the request sends".to_string() }, stream);
        }
        let came = match came {
            Ok(came) => came,
            Err(why) => {
                let why = setup.vault.without_values(&why);
                self.say(|said| Said::add(&mut said.refused, format!("{}: {}", shown(host), shown(&why))));
                let _ = http::write_answer(stream.get_mut(), &head.method, &Answer::error(502, &format!("azci: {host}: {why}")), false);
                return false;
            }
        };
        let all_read = body.ended();
        self.back(host, to, redirected, head, came, stream) && all_read && head.keep
    }

    /// The answer of a host, to the guest. One that holds a secret does not go in: the job may use it and never read it.
    fn back<S: Read + Write>(&self, host: &str, to: &Target, redirected: bool, head: &Head, mut came: crate::door_out::Came, stream: &mut BufReader<S>) -> bool {
        let vault = &self.shared.setup.vault;
        // a host that got a secret can tell it later too, to a request that carries none
        let tells = vault.tells(&to.host);
        let packed = came.headers.iter().any(|(name, value)| name.eq_ignore_ascii_case("content-encoding") && !value.eq_ignore_ascii_case("identity"));
        if tells && packed {
            self.refused(host, &head.method, head.path(), "its answer is compressed, so nobody can say whether a secret is in it");
            let _ = http::write_answer(stream.get_mut(), &head.method, &Answer::error(502, &format!("azci: {host}: its answer is compressed and cannot be searched")), false);
            return false;
        }
        let length = came.headers.iter().find(|(name, _)| name.eq_ignore_ascii_case("content-length")).and_then(|(_, value)| value.trim().parse::<u64>().ok());
        let mut headers: Vec<(String, String)> = came.headers.iter().filter(|(name, _)| !between_two(name) && !name.eq_ignore_ascii_case("content-length") && !name.eq_ignore_ascii_case("alt-svc")).cloned().collect();
        if redirected {
            // where the target sends its guests on is a place of the target, under the name that the job knows
            let own = to.to_string();
            for (_, value) in headers.iter_mut().filter(|(name, _)| name.eq_ignore_ascii_case("location")) {
                if let Some(rest) = value.strip_prefix(&own).filter(|rest| rest.is_empty() || rest.starts_with(['/', '?'])) {
                    *value = format!("https://{host}{rest}");
                }
            }
        }
        if let Some(secret) = headers.iter().filter(|_| tells).find_map(|(name, value)| vault.told_in(value.as_bytes()).or_else(|| vault.told_in(name.as_bytes()))).map(str::to_string) {
            self.stopped(&Stop { secret, why: "the host sends it back".to_string() }, host, &head.method, "");
            let _ = http::write_answer(stream.get_mut(), &head.method, &Answer::error(502, "azci: the answer holds a secret"), false);
            return false;
        }
        let none = http::bodyless(&head.method, came.status);
        if let Some(length) = length.filter(|_| !none || head.method == "HEAD") {
            headers.push(("Content-Length".to_string(), length.to_string()));
        } else if !none {
            headers.push(("Transfer-Encoding".to_string(), "chunked".to_string()));
        }
        headers.push(("Connection".to_string(), if head.keep { "keep-alive" } else { "close" }.to_string()));
        let to_guest = stream.get_mut();
        if http::write_head(to_guest, came.status, &headers).is_err() {
            return false;
        }
        if none {
            return to_guest.flush().is_ok();
        }
        let mut guarded;
        let from: &mut dyn Read = if tells {
            guarded = vault.guard_answer(&mut came.body);
            &mut guarded
        } else {
            &mut came.body
        };
        let sent = match length {
            Some(length) => io::copy(&mut from.take(length), to_guest).and_then(|sent| to_guest.flush().map(|()| sent)).map(|sent| sent == length),
            None => http::write_pieces(&mut { from }, to_guest).map(|_| true),
        };
        if sent.is_err() && tells {
            // the guest sees a cut answer; whether a secret or the network cut it is told in the report
            self.say(|said| Said::add(&mut said.refused, format!("{}: its answer was cut", shown(host))));
        }
        matches!(sent, Ok(true))
    }

    fn is_token_of_the_run(&self, value: &str) -> bool {
        value.contains(&self.shared.setup.token) || {
            let code = value.split_once(' ').map_or("", |(_, code)| code.trim());
            crate::cache_goprog::base64_decode(code).is_some_and(|text| String::from_utf8_lossy(&text).contains(&self.shared.setup.token))
        }
    }
}

fn send_file(to: &mut impl Write, method: &str, mut headers: Vec<(String, String)>, file: std::fs::File, bytes: u64, keep: bool) -> io::Result<()> {
    headers.push(("Content-Length".to_string(), bytes.to_string()));
    headers.push(("Connection".to_string(), if keep { "keep-alive" } else { "close" }.to_string()));
    http::write_head(to, 200, &headers)?;
    if method != "HEAD" {
        let sent = io::copy(&mut file.take(bytes), to)?;
        if sent != bytes {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the file became shorter"));
        }
    }
    to.flush()
}

/// A header that is about this one connection and not about the request.
fn between_two(name: &str) -> bool {
    ["connection", "keep-alive", "proxy-authenticate", "proxy-authorization", "proxy-connection", "te", "trailer", "transfer-encoding", "upgrade", "http2-settings"].iter().any(|one| name.eq_ignore_ascii_case(one))
}

#[cfg(test)]
#[path = "door_test.rs"]
mod tests;
