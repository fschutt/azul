//! The jobs on disk, one folder each. The command line and the window read the same
//! folders; there is no daemon.
//!
//! ```text
//! <root>/jobs/<code>/spec       the command and the Wasmer packages, as JSON
//!                      state    status, exit code, times
//!                      alive    rewritten every second while the job runs
//!                      cancel   asks the job's supervisor to stop it
//!                      queued   when the job was made, in milliseconds
//!                      metrics  the numbers of the job, one numbered line each (the ring of `metrics.rs`)
//!                      steps    of a workflow job (`azci job`): one line for each step, added when the step ends (`follow.rs`)
//!                      log      stdout and stderr
//!                      log.times  how long the log was, once a second: `<bytes> <ms>` (`logs --since`, `logs --timestamps`)
//!                      left-out  of a workflow job: what azci left out of it, as JSON (`end.rs`)
//!                      pinned   a person read the log: it stays past its time (`log_keep.rs`)
//!                      log-stored  the storage location holds the log: `<bytes> <ms>`
//!                      log-removed  why the log is gone from this folder
//!                      trace    Wasmer's syscall log, of a speculative step until it is read
//!                      work/    the checkout, mounted at /work
//! ```

use crate::clock::{now_ms, seconds};
use std::{
    collections::BTreeMap,
    fmt, fs,
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    str::FromStr,
    time::UNIX_EPOCH,
};

use azul_crypto::{rng::OsRng, Rng};
use serde::{Deserialize, Serialize};

use crate::{end::{self, Full, Left}, guest_ca::Trust, own_size::Size, package::Package, tool_use::Used};

/// The group sizes of a code: `abc-defg-hij`.
pub static CODE_GROUPS: [usize; 3] = [3, 4, 3];

/// The code of a job or of a run of CI jobs, `abc-defg-hij`: letters and digits that are not mistaken for each other, the
/// alphabet of AzMeet's room codes (azlin-readcode). It is kept as the number of its ten letters (base 31) so that it is a
/// plain value that can be copied, compared and used as a key; that number is never shown, and a code is never read from
/// one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Code(u64);

impl Code {
    /// What a person typed, in any case, with or without the dashes.
    pub fn parse(text: &str) -> Option<Code> {
        let code = azlin_readcode::normalize(text, &CODE_GROUPS)?;
        azlin_readcode::value_of(&code).map(Code)
    }

    /// What a person typed, or the words that say what to type.
    pub fn read(text: &str) -> Result<Code, String> {
        Code::parse(text).ok_or_else(|| {
            format!("{text:?} is not a job code. A job code looks like abc-defg-hij: use the code azci run printed, or find it with azci status")
        })
    }

    /// The code that a number kept in a database column stands for.
    pub fn from_value(value: u64) -> Option<Code> {
        azlin_readcode::code_of(value, &CODE_GROUPS).map(|_| Code(value))
    }

    /// The number to keep in a database column ([`Code::from_value`] reads it back).
    pub fn value(self) -> u64 {
        self.0
    }

    /// `abc-defg-hij`
    pub fn text(self) -> String {
        azlin_readcode::code_of(self.0, &CODE_GROUPS).unwrap_or_default()
    }

    /// A new code that `taken` does not know, from the random source of the system; a code that is taken is drawn again.
    pub fn draw(taken: &dyn Fn(Code) -> bool) -> Result<Code, String> {
        let mut source = OsRng;
        let mut fill = |out: &mut [u8]| source.fill(out).map_err(|_| "the system gives no random bytes".to_string());
        // the value 0 is what the numbers of a run (the metrics) say for "no job"
        let known = |text: &str| Code::parse(text).map_or(true, |code| code.value() == 0 || taken(code));
        let text = azlin_readcode::generate_unique(&CODE_GROUPS, &mut fill, &known)?;
        Code::parse(&text).ok_or_else(|| "a new code is not a code".to_string())
    }
}

/// The code that the number of a job in the records of a run (the metrics) stands for: 0 is no job.
pub fn code_of(value: u64) -> Option<Code> {
    Code::from_value(value).filter(|_| value != 0)
}

/// `abc-defg-hij`, or `-` for no job.
pub fn label_of(value: u64) -> String {
    code_of(value).map_or_else(|| "-".to_string(), Code::text)
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text())
    }
}

impl serde::Serialize for Code {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.text())
    }
}

/// Only a text that [`Code::parse`] takes.
impl<'de> serde::Deserialize<'de> for Code {
    fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Code, D::Error> {
        let text = <String as serde::Deserialize>::deserialize(from)?;
        Code::parse(&text).ok_or_else(|| serde::de::Error::custom("no code of a job"))
    }
}

impl FromStr for Code {
    type Err = String;

    fn from_str(text: &str) -> Result<Code, String> {
        Code::read(text)
    }
}

/// A job whose supervisor was silent for this long is lost (killed, or the machine restarted).
pub const LOST_AFTER_MS: u64 = 15_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Preparing,
    Running,
    Passed,
    /// A workflow job in which nothing failed and something was left out ([`Job::left_out`] has it).
    Partly,
    Failed,
    Cancelled,
    Lost,
}

impl Status {
    const ALL: [Status; 7] = [
        Status::Preparing,
        Status::Running,
        Status::Passed,
        Status::Partly,
        Status::Failed,
        Status::Cancelled,
        Status::Lost,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Status::Preparing => "preparing",
            Status::Running => "running",
            Status::Passed => "passed",
            Status::Partly => "partly",
            Status::Failed => "failed",
            Status::Cancelled => "cancelled",
            Status::Lost => "lost",
        }
    }

    pub fn parse(name: &str) -> Option<Status> {
        Status::ALL.into_iter().find(|s| s.name() == name)
    }

    pub fn is_final(self) -> bool {
        !matches!(self, Status::Preparing | Status::Running)
    }
}

/// Which part of the log of a job its program wrote. The rest is azci's own: which limits hold, what was compiled, how much memory was used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Printed {
    /// Nobody noted it: the job goes on, or its supervisor is gone.
    NotKnown,
    /// No program started, and why. The whole log is azci's.
    NotStarted(String),
    /// From the first byte up to the second.
    Between(u64, u64),
}

impl Printed {
    /// The most characters of a reason in the state of a job.
    const MOST_REASON: usize = 400;

    fn tag(&self) -> String {
        match self {
            Printed::NotKnown => "not-known".to_string(),
            Printed::NotStarted(why) => {
                // a line of its own would be another key of the state
                let line = why.lines().map(str::trim).filter(|line| !line.is_empty()).collect::<Vec<_>>().join(" / ");
                format!("not-started {}", crate::textfmt::cut(&crate::terminal::plain(&line), Printed::MOST_REASON))
            }
            Printed::Between(from, to) => format!("between {from} {to}"),
        }
    }

    fn of_tag(tag: &str) -> Printed {
        match tag.split_once(' ') {
            Some(("not-started", why)) => Printed::NotStarted(why.to_string()),
            Some(("between", bytes)) => bytes.split_once(' ').and_then(|(from, to)| Some(Printed::Between(from.parse().ok()?, to.parse().ok()?))).unwrap_or(Printed::NotKnown),
            _ => Printed::NotKnown,
        }
    }

    /// The bytes of a log of `length` bytes that what the program said is looked for in. A log that nobody noted anything about is searched whole.
    pub fn within(&self, length: u64) -> std::ops::Range<u64> {
        match self {
            Printed::NotKnown => 0..length,
            Printed::NotStarted(_) => length..length,
            Printed::Between(from, to) => {
                let to = (*to).min(length);
                (*from).min(to)..to
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    pub status: Status,
    pub exit: Option<i32>,
    /// The number of the signal that ended the command, when one did.
    pub signal: Option<i32>,
    /// What of this machine was used up, when that ended the command.
    pub full: Option<Full>,
    /// Whether a native job got what its line in azci.json asks for.
    pub size: Size,
    /// Where in the log its program wrote.
    pub printed: Printed,
    pub started_ms: u64,
    pub ended_ms: u64,
}

impl State {
    pub fn new(status: Status) -> State {
        State { status, exit: None, signal: None, full: None, size: Size::AsAsked, printed: Printed::NotKnown, started_ms: 0, ended_ms: 0 }
    }

    pub fn to_text(&self) -> String {
        let exit = self.exit.map_or(String::new(), |e| e.to_string());
        let signal = self.signal.map_or(String::new(), |s| s.to_string());
        let full = self.full.map_or(String::new(), Full::tag);
        format!(
            "status={}\nexit={exit}\nsignal={signal}\nfull={full}\nsize={}\nprinted={}\nstarted={}\nended={}\n",
            self.status.name(),
            self.size.tag(),
            self.printed.tag(),
            self.started_ms,
            self.ended_ms
        )
    }

    pub fn parse(text: &str) -> Option<State> {
        let mut state = State::new(Status::Preparing);
        let mut status = None;
        for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
            match key {
                "status" => status = Status::parse(value),
                "exit" => state.exit = value.parse().ok(),
                "signal" => state.signal = value.parse().ok(),
                "full" => state.full = Full::of_tag(value),
                "size" => state.size = Size::of_tag(value),
                "printed" => state.printed = Printed::of_tag(value),
                "started" => state.started_ms = value.parse().unwrap_or(0),
                "ended" => state.ended_ms = value.parse().unwrap_or(0),
                _ => {}
            }
        }
        state.status = status?;
        Some(state)
    }

    /// How long the command ran, or has been running.
    pub fn duration_ms(&self) -> u64 {
        match (self.started_ms, self.ended_ms, self.status) {
            (0, _, _) => 0,
            (start, 0, Status::Running) => now_ms().saturating_sub(start),
            (start, end, _) => end.saturating_sub(start),
        }
    }

    /// `failed (exit 2), 3.1 s`
    pub fn describe(&self) -> String {
        let exit = match (self.status, self.full, self.exit, self.signal) {
            (Status::Failed, Some(full), ..) => format!(" ({})", full.text()),
            (Status::Failed, None, Some(code), _) => format!(" (exit {code})"),
            (Status::Failed, None, None, Some(signal)) => format!(" (signal {})", crate::system::signal_text(signal)),
            _ => String::new(),
        };
        let less = match self.status {
            Status::Failed => self.size.at_a_failure().map_or(String::new(), |less| format!(", {less}")),
            Status::Preparing | Status::Running | Status::Passed | Status::Partly | Status::Cancelled | Status::Lost => String::new(),
        };
        format!("{}{exit}, {}{less}", self.status.name(), seconds(self.duration_ms()))
    }
}

/// What runs the WebAssembly: one of Wasmer's backends. Other engines come later.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Engine {
    #[default]
    Cranelift,
    Singlepass,
    Llvm,
    V8,
}

impl Engine {
    const ALL: [Engine; 4] = [Engine::Cranelift, Engine::Singlepass, Engine::Llvm, Engine::V8];

    pub fn name(self) -> &'static str {
        match self {
            Engine::Cranelift => "wasmer:cranelift",
            Engine::Singlepass => "wasmer:singlepass",
            Engine::Llvm => "wasmer:llvm",
            Engine::V8 => "wasmer:v8",
        }
    }

    /// The flag of `wasmer run` that picks it.
    pub fn wasmer_flag(self) -> &'static str {
        match self {
            Engine::Cranelift => "--cranelift",
            Engine::Singlepass => "--singlepass",
            Engine::Llvm => "--llvm",
            Engine::V8 => "--v8",
        }
    }

    pub fn parse(name: &str) -> Result<Engine, String> {
        Engine::ALL
            .into_iter()
            .find(|e| e.name() == name)
            .ok_or_else(|| {
                let known: Vec<&str> = Engine::ALL.into_iter().map(Engine::name).collect();
                format!("unknown engine {name:?}, there is {}", known.join(", "))
            })
    }
}

/// What a job runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spec {
    /// Wasmer packages besides bash (`--use`). Never of a job for another machine.
    pub packages: Vec<Package>,
    pub command: String,
    /// Log what the command looks at (`split --speculate`).
    pub trace: bool,
    pub engine: Engine,
    /// Keep the list of the files the job writes, for the machine that sent it.
    pub outputs: bool,
    /// The memory that the job asks for, in megabytes ([`crate::job_memory::JOB_VARIABLE`]).
    pub memory_mb: Option<u64>,
    /// Environment variables, none of them secret ([`crate::github::add`]).
    pub variables: Vec<(String, String)>,
    /// Tools of the tool store (`--tool`).
    pub tools: Vec<Used>,
    /// A folder of the host that the guest sees at `/seed` (the seeded files of this run). It stays on this node: the text of a spec
    /// leaves it out.
    pub seed: Option<PathBuf>,
    /// The folder of this node with what the guests of the steps of one job share besides the files of the job: `tmp` and `home`
    /// ([`GUEST_HOME`]). The text of a spec leaves it out.
    pub shared: Option<PathBuf>,
    /// The certificate authorities of the guest ([`crate::guest_ca`]). A folder of this node, so the text of a spec leaves it out.
    pub trust: Option<Trust>,
}

/// The home folder of the steps of a job, as on a runner of GitHub.
pub static GUEST_HOME: &str = "/home/runner";
/// The file of a job that names the folders of this node its guest gets: they are not part of the text of the spec, which goes to other nodes.
static PLACES_FILE: &str = "places";

/// The text of a [`Spec`]: the file `spec` of a job, and what goes to another machine. It is JSON, so a value stays a value: `AZCI_MEMORY: "8G\nuse=x"` of a
/// workflow was a second option when each option had a line of its own. An unknown key is an error, and a variable has one entry.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SpecText {
    command: String,
    engine: String,
    #[serde(default)]
    trace: bool,
    #[serde(default)]
    outputs: bool,
    #[serde(default)]
    memory_mb: Option<u64>,
    #[serde(default)]
    variables: BTreeMap<String, String>,
    #[serde(default)]
    tools: Vec<String>,
    #[serde(default)]
    packages: Vec<Package>,
}

/// The text of [`PLACES_FILE`].
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Places {
    seed: Option<PathBuf>,
    shared: Option<PathBuf>,
}

impl Spec {
    /// The folders of this node, for [`PLACES_FILE`]; `None` without one.
    fn places(&self) -> io::Result<Option<String>> {
        if self.seed.is_none() && self.shared.is_none() {
            return Ok(None);
        }
        Ok(Some(serde_json::to_string(&Places { seed: self.seed.clone(), shared: self.shared.clone() })?))
    }

    pub fn to_text(&self) -> String {
        let text = SpecText {
            command: self.command.clone(),
            engine: self.engine.name().to_string(),
            trace: self.trace,
            outputs: self.outputs,
            memory_mb: self.memory_mb,
            variables: self.variables.iter().cloned().collect(),
            tools: self.tools.iter().map(Used::to_text).collect(),
            packages: self.packages.clone(),
        };
        serde_json::json!(text).to_string()
    }

    /// Reads the text. Whatever does not fit is an error and never left out: a job without one of its tools or limits is another job.
    pub fn parse(text: &str) -> Result<Spec, String> {
        let text: SpecText = serde_json::from_str(text).map_err(|e| format!("the text of the job: {e}"))?;
        let named = |name: &String| !name.is_empty() && !name.contains('=') && !name.contains(char::is_control);
        if let Some(name) = text.variables.keys().find(|name| !named(name)) {
            return Err(format!("the text of the job: {name:?} is no name of a variable"));
        }
        if let Some((name, _)) = text.variables.iter().find(|(_, value)| value.contains('\0')) {
            return Err(format!("the text of the job: the value of {name} holds a zero byte"));
        }
        let tools = text.tools.iter().map(|tool| Used::parse(tool).ok_or_else(|| format!("the text of the job: {tool:?} is no file of the tool store"))).collect::<Result<_, _>>()?;
        Ok(Spec {
            packages: text.packages,
            command: text.command,
            trace: text.trace,
            engine: Engine::parse(&text.engine)?,
            outputs: text.outputs,
            memory_mb: text.memory_mb,
            variables: text.variables.into_iter().collect(),
            tools,
            seed: None,
            shared: None,
            trust: None,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Store {
    pub root: PathBuf,
}

/// The folder of the store from a variable lookup: `$AZCI_HOME`, else the user's data folder. Pure: creates no folders.
pub fn store_root_in(get: &dyn Fn(&str) -> Option<String>) -> Result<PathBuf, String> {
    let var = |name: &str| get(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(root) = var("AZCI_HOME") {
        let root = std::path::absolute(root).map_err(|e| format!("AZCI_HOME: {e}"))?;
        return Ok(root);
    }
    if cfg!(windows) {
        if let Some(data) = var("LOCALAPPDATA").or_else(|| var("APPDATA")) {
            return Ok(data.join("AzCI"));
        }
    }
    let home = crate::nodehome::home_folder_in(get).ok_or("HOME is not set: set AZCI_HOME")?;
    let root = if cfg!(target_os = "macos") {
        home.join("Library/Application Support/AzCI")
    } else {
        var("XDG_DATA_HOME")
            .unwrap_or_else(|| home.join(".local/share"))
            .join("azci")
    };
    Ok(root)
}

impl Store {
    /// `$AZCI_HOME`, else the user's data folder, made and checked.
    pub fn open_default() -> Result<Store, String> {
        Store::open_at(Store::default_root()?)
    }

    /// The folder of the store: `$AZCI_HOME`, else the user's data folder.
    pub fn default_root() -> Result<PathBuf, String> {
        store_root_in(&|name| std::env::var(name).ok())
    }

    /// The store in a folder: made with mode 0700 when it is missing, and refused when other accounts can write in it.
    pub fn open_at(root: PathBuf) -> Result<Store, String> {
        crate::private::open_root(&root)?;
        Ok(Store { root })
    }

    fn jobs_dir(&self) -> PathBuf {
        self.root.join("jobs")
    }

    /// All jobs, the newest first.
    pub fn jobs(&self) -> Vec<Job> {
        let mut found: Vec<(u64, u128, Code)> = fs::read_dir(self.jobs_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| Code::parse(e.file_name().to_str()?))
            .map(|code| {
                let (queued, made) = self.job_at(code).order_key();
                (queued, made, code)
            })
            .collect();
        found.sort_unstable_by(|a, b| b.cmp(a));
        found.into_iter().map(|(_, _, code)| self.job_at(code)).collect()
    }

    pub(crate) fn job_at(&self, code: Code) -> Job {
        Job { code, dir: self.jobs_dir().join(code.text()) }
    }

    /// The job with this code, only looked at: a follower that ended is not started again.
    pub fn look(&self, code: Code) -> Option<Job> {
        Some(self.job_at(code)).filter(|job| job.dir.is_dir())
    }

    pub fn job(&self, code: Code) -> Result<Job, String> {
        let job = self.job_at(code);
        if job.dir.is_dir() {
            // a job on a member of the mesh whose follower ended with no answer is followed again
            crate::remote::revive(self, &job);
            Ok(job)
        } else {
            Err(format!("there is no job {code}: `azci status` lists the jobs"))
        }
    }

    /// The job that a person named by typing its code.
    pub fn job_named(&self, text: &str) -> Result<Job, String> {
        self.job(Code::read(text)?)
    }

    /// A new job folder under a code that no job has.
    pub fn create(&self, spec: &Spec) -> io::Result<Job> {
        crate::private::make_folder(&self.jobs_dir())?;
        let mut tries = 0;
        let job = loop {
            let code = Code::draw(&|code| self.job_at(code).dir.exists()).map_err(io::Error::other)?;
            let job = self.job_at(code);
            match fs::create_dir(&job.dir) {
                Ok(()) => break job,
                // another AzCI took the code between the look and now
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && tries < 16 => tries += 1,
                Err(e) => return Err(e),
            }
        };
        fs::create_dir(job.work())?;
        crate::private::write(&job.dir.join("spec"), spec.to_text())?;
        if let Some(places) = spec.places()? {
            crate::private::write(&job.dir.join(PLACES_FILE), places)?;
        }
        let made = crate::clock::now_ns();
        crate::private::write(&job.dir.join("queued"), (made / 1_000_000).to_string())?;
        crate::private::write(&job.dir.join("made"), made.to_string())?;
        crate::private::write(&job.log_path(), "")?;
        job.write_state(&State::new(Status::Preparing))?;
        Ok(job)
    }
}

/// The bytes of the files below `folder`; a link counts by its own size.
fn folder_bytes(folder: &Path) -> u64 {
    let mut total = 0;
    let mut folders = vec![folder.to_path_buf()];
    while let Some(at) = folders.pop() {
        for entry in fs::read_dir(at).into_iter().flatten().flatten() {
            let Ok(meta) = fs::symlink_metadata(entry.path()) else { continue };
            if meta.is_dir() {
                folders.push(entry.path());
            } else {
                total += meta.len();
            }
        }
    }
    total
}

/// A file in a job's work folder.
#[derive(Clone, Debug)]
pub struct Entry {
    /// Relative to the work folder, with `/`.
    pub path: String,
    pub bytes: u64,
    /// The window lists the newest files first.
    #[cfg_attr(not(feature = "gui"), allow(dead_code))]
    pub modified_ms: u64,
}

#[derive(Clone, Debug)]
pub struct Job {
    pub code: Code,
    pub dir: PathBuf,
}

/// In the folder of a job that is for another one: the lock that the other one holds.
static OWNER: &str = "owner";

/// In the folder of a workflow job: what was left out of it.
static LEFT_OUT: &str = "left-out";

impl Job {
    /// Writes down what was left out of a workflow job, beside its state. Before the state: whoever sees the end finds the list.
    pub fn note_left_out(&self, left: &[Left]) -> Result<(), String> {
        crate::fsio::write_whole(&self.dir.join(LEFT_OUT), end::left_to_json(left).to_string())
    }

    /// What was left out of the job; an error when the list is there and cannot be read.
    pub fn left_out(&self) -> Result<Vec<Left>, String> {
        let file = self.dir.join(LEFT_OUT);
        match fs::symlink_metadata(&file) {
            Err(why) if why.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(why) => Err(crate::fsio::io_error(&file, &why)),
            Ok(_) => {
                let text = crate::fsio::read_text_capped(&file, 4 << 20)?;
                end::left_of_json(&serde_json::from_str(&text).map_err(|why| format!("{}: {why}", file.display()))?)
            }
        }
    }

    /// Which of two jobs is older: when it was queued, in milliseconds, then when its folder was made, in nanoseconds.
    pub fn order_key(&self) -> (u64, u128) {
        (self.queued_ms().unwrap_or(0), self.made_ns())
    }

    /// When the job was made, in nanoseconds: the order of two jobs made in one millisecond. The file `made` holds the reading of the
    /// clock; when the file is missing, the time the file system kept stands in (a file system keeps it in ticks of a few milliseconds).
    fn made_ns(&self) -> u128 {
        if let Some(ns) = fs::read_to_string(self.dir.join("made")).ok().and_then(|t| t.trim().parse().ok()) {
            return ns;
        }
        let at = fs::metadata(&self.dir).and_then(|m| m.created().or_else(|_| m.modified()));
        at.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos())
    }

    pub fn work(&self) -> PathBuf {
        self.dir.join("work")
    }

    /// The folder for [`Spec::shared`], made with `tmp` and `home` in it. It is beside the work folder, where no step can put a link in its place.
    pub fn make_shared(&self) -> io::Result<PathBuf> {
        let shared = self.dir.join("shared");
        crate::private::make_folder(&shared)?;
        for name in ["tmp", "home"] {
            fs::create_dir_all(shared.join(name))?;
        }
        Ok(shared)
    }

    /// The size of the files of the work folder and of the folders that the steps share, in bytes. The folder of a finished job stays as it is, so the first answer is kept in
    /// the file `work-bytes`; ask for a job that has ended.
    pub fn work_bytes(&self) -> u64 {
        let kept = self.dir.join("work-bytes");
        if let Some(bytes) = fs::read_to_string(&kept).ok().and_then(|t| t.trim().parse().ok()) {
            return bytes;
        }
        let bytes = folder_bytes(&self.work()) + folder_bytes(&self.dir.join("shared")) + folder_bytes(&self.dir.join("engine"));
        let _ = crate::private::write(&kept, bytes.to_string());
        bytes
    }

    /// Removes the work folder and says why in the file `work-removed`; the files `spec`, `state` and `log` stay, so that `status`
    /// and `logs` still answer.
    pub fn remove_work(&self, why: &str) -> io::Result<()> {
        fs::remove_dir_all(self.work())?;
        // what the steps shared, and what the engine compiled for them
        for folder in ["shared", "engine"] {
            match fs::remove_dir_all(self.dir.join(folder)) {
                Err(why) if why.kind() != io::ErrorKind::NotFound => return Err(why),
                _ => {}
            }
        }
        crate::private::write(&self.dir.join("work-removed"), format!("{why}\n"))
    }

    /// Why the work folder is gone, when `remove_work` took it.
    pub fn work_removed(&self) -> Option<String> {
        let why = fs::read_to_string(self.dir.join("work-removed")).ok()?;
        Some(why.trim().to_string())
    }

    pub fn log_path(&self) -> PathBuf {
        self.dir.join("log")
    }

    /// The size of the log, in bytes; 0 when the folder holds none.
    pub fn log_bytes(&self) -> u64 {
        fs::metadata(self.log_path()).map_or(0, |m| m.len())
    }

    /// Notes that a person read the log: a pinned log stays past the time of `[logs]`. The first note stays.
    pub fn pin(&self) {
        let note = self.dir.join("pinned");
        if !note.exists() {
            let _ = crate::private::write(&note, now_ms().to_string());
        }
    }

    /// Whether a person read the log.
    pub fn pinned(&self) -> bool {
        self.dir.join("pinned").exists()
    }

    /// Removes the log and its time notes and says why in the file `log-removed`; `spec` and `state` stay, so that `status` still
    /// answers.
    pub fn remove_log(&self, why: &str) -> io::Result<()> {
        fs::remove_file(self.log_path())?;
        let _ = fs::remove_file(self.marks_path());
        crate::private::write(&self.dir.join("log-removed"), format!("{why}\n"))
    }

    /// Why the log is gone, when `remove_log` took it and none came back since.
    pub fn log_removed(&self) -> Option<String> {
        if self.log_path().exists() {
            return None;
        }
        let why = fs::read_to_string(self.dir.join("log-removed")).ok()?;
        Some(why.trim().to_string())
    }

    pub fn trace_path(&self) -> PathBuf {
        self.dir.join("trace")
    }

    /// The steps of a workflow job, one line each, as they ended.
    pub fn steps_path(&self) -> PathBuf {
        self.dir.join("steps")
    }

    /// When the job was made, in milliseconds since 1970.
    pub fn queued_ms(&self) -> Option<u64> {
        fs::read_to_string(self.dir.join("queued")).ok()?.trim().parse().ok()
    }

    /// What the job runs, for whoever starts it.
    pub fn read_spec(&self) -> Result<Spec, String> {
        let (file, places) = (self.dir.join("spec"), self.dir.join(PLACES_FILE));
        let text = fs::read_to_string(&file).map_err(|e| crate::fsio::io_error(&file, &e))?;
        let named = match fs::read_to_string(&places) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| format!("{}: {e}", places.display()))?,
            Err(why) if why.kind() == io::ErrorKind::NotFound => Places::default(),
            Err(why) => return Err(crate::fsio::io_error(&places, &why)),
        };
        Ok(Spec { seed: named.seed, shared: named.shared, ..Spec::parse(&text).map_err(|why| format!("{}: {why}", file.display()))? })
    }

    /// The same for a list or a line of a log. A job whose file cannot be read is shown without a command there; [`Job::read_spec`] says why.
    pub fn spec(&self) -> Spec {
        self.read_spec().unwrap_or_default()
    }

    /// Replaces a file in one step, so that a reader never sees half of it.
    fn replace(&self, name: &str, text: &str) -> io::Result<()> {
        crate::fsio::write_whole(&self.dir.join(name), text).map_err(io::Error::other)
    }

    pub fn write_state(&self, state: &State) -> io::Result<()> {
        self.replace("state", &state.to_text())
    }

    pub fn state(&self) -> State {
        let mut state = fs::read_to_string(self.dir.join("state"))
            .ok()
            .and_then(|t| State::parse(&t))
            .unwrap_or_else(|| State::new(Status::Preparing));
        // No `alive` file yet: the checkout is still being copied.
        let beat = fs::read_to_string(self.dir.join("alive"))
            .ok()
            .and_then(|t| t.parse::<u64>().ok());
        if !state.status.is_final()
            && beat.is_some_and(|b| now_ms().saturating_sub(b) > LOST_AFTER_MS)
        {
            state.status = Status::Lost;
        }
        state
    }

    pub fn beat(&self) {
        let _ = self.replace("alive", &now_ms().to_string());
        self.mark_log();
    }

    fn marks_path(&self) -> PathBuf {
        self.dir.join("log.times")
    }

    /// The bytes of the log at the last note.
    fn last_marked(&self) -> u64 {
        let Ok(mut file) = fs::File::open(self.marks_path()) else { return 0 };
        let length = file.metadata().map_or(0, |m| m.len());
        let _ = file.seek(SeekFrom::Start(length.saturating_sub(64)));
        let mut tail = String::new();
        let _ = file.read_to_string(&mut tail);
        tail.lines().last().and_then(|l| l.split_once(' ')?.0.parse().ok()).unwrap_or(0)
    }

    /// Notes how long the log is now, when it has grown since the last note: a line `<bytes> <ms>` of `log.times`. The
    /// notes stop at 4 MiB, which is more than a day of output.
    pub fn mark_log(&self) {
        const MOST_NOTE_BYTES: u64 = 4 << 20;
        let size = fs::metadata(self.log_path()).map_or(0, |m| m.len());
        if size == 0 || fs::metadata(self.marks_path()).map_or(0, |m| m.len()) > MOST_NOTE_BYTES || size <= self.last_marked() {
            return;
        }
        if let Ok(mut file) = crate::private::append(&self.marks_path()) {
            let _ = writeln!(file, "{size} {}", now_ms());
        }
    }

    /// The notes of `mark_log`: (bytes of the log, milliseconds since 1970), the bytes rising.
    pub fn log_marks(&self) -> Vec<(u64, u64)> {
        let text = fs::read_to_string(self.marks_path()).unwrap_or_default();
        text.lines().filter_map(|l| l.split_once(' ').and_then(|(bytes, ms)| Some((bytes.parse().ok()?, ms.parse().ok()?)))).collect()
    }

    pub fn request_cancel(&self) -> io::Result<()> {
        crate::private::write(&self.dir.join("cancel"), "")
    }

    pub fn cancel_requested(&self) -> bool {
        self.dir.join("cancel").exists() || self.has_lost_its_owner()
    }

    /// The job is for somebody who holds the lock at `lock`, and ends when nobody holds it any more.
    pub fn ends_with(&self, lock: &Path) -> io::Result<()> {
        crate::private::write(&self.dir.join(OWNER), lock.as_os_str().as_encoded_bytes())
    }

    pub fn is_for_another(&self) -> bool {
        self.dir.join(OWNER).is_file()
    }

    fn has_lost_its_owner(&self) -> bool {
        let Ok(lock) = crate::fsio::read_text_capped(&self.dir.join(OWNER), 4096) else { return false };
        let lock = Path::new(&lock);
        // the lock file goes with the folder of its owner
        !lock.is_file() || matches!(crate::fsio::lock_file(lock), Ok(Some(_)))
    }

    /// The files of the work folder, by path. Symbolic links are left out.
    pub fn files(&self) -> Vec<Entry> {
        let work = self.work();
        let mut found = Vec::new();
        let mut folders = vec![work.clone()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
                // does not follow symbolic links
                let Ok(meta) = entry.metadata() else { continue };
                if meta.is_dir() {
                    folders.push(entry.path());
                } else if meta.is_file() {
                    let path = entry.path();
                    let Ok(relative) = path.strip_prefix(&work) else { continue };
                    let modified_ms = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map_or(0, |d| d.as_millis() as u64);
                    found.push(Entry {
                        path: relative.to_string_lossy().replace('\\', "/"),
                        bytes: meta.len(),
                        modified_ms,
                    });
                }
            }
        }
        found.sort_by(|a, b| a.path.cmp(&b.path));
        found
    }

    /// The host path of one file of the work folder. A job can write any symbolic link, so
    /// the path is resolved and must still be inside the work folder.
    pub fn file(&self, path: &str) -> Result<PathBuf, String> {
        let missing = || match self.work_removed() {
            Some(why) => format!("job {} has no file {path:?}: its work folder was removed ({why})", self.code),
            None => format!("job {} has no file {path:?}", self.code),
        };
        let work = self.work().canonicalize().map_err(|_| missing())?;
        let relative = path.strip_prefix("/work/").unwrap_or(path);
        let full = work.join(relative).canonicalize().map_err(|_| missing())?;
        if full.starts_with(&work) && full.is_file() {
            Ok(full)
        } else {
            Err(missing())
        }
    }

    /// The last `lines` lines of the log (looks at its last 256 KB).
    pub fn log_tail(&self, lines: usize) -> String {
        last_lines(&self.log_end(256 * 1024), lines)
    }

    /// The last `most` bytes of the log as text; a first line that is cut in the middle is left as it is.
    pub fn log_end(&self, most: u64) -> String {
        let mut bytes = Vec::new();
        if let Ok(mut file) = fs::File::open(self.log_path()) {
            let length = file.metadata().map_or(0, |m| m.len());
            let _ = file.seek(SeekFrom::Start(length.saturating_sub(most)));
            let _ = file.take(most).read_to_end(&mut bytes);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

pub fn last_lines(text: &str, count: usize) -> String {
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(count)..]
        .iter()
        .map(|l| format!("{l}\n"))
        .collect()
}

#[cfg(test)]
#[path = "job_test.rs"]
mod tests;
