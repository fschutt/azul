//! The runner: one azctl command per job, on an azul `Thread`, in AzCtl's own process.
//!
//! AzCtl links azctl as a library. [`job_thread`] runs `azctl::run` with the job's arguments on a
//! thread of its own, with writers that turn what azctl prints into chunks on a channel (and the
//! job's text, a passphrase, as its stdin), and every [`POLL_MS`] hands the window what arrived as
//! ONE write-back ([`JobMsg`]): the stderr lines (a person's progress under `--json`), and for a
//! streaming job (`logs --follow`) the stdout lines as they come. The last write-back carries the
//! exit code, the whole stdout (the document), the stderr's tail, the time it took and whether it
//! was cancelled. The window cancels through the job's [`JobInit::cancel`] flag, which is the
//! run's own cancel flag (azul's `TerminateThread`, when the window goes, sets it too): the
//! command stops at its next await.
//!
//! The commands a job runs start azctl again for what must outlive the job (the local
//! environment's servers, the scheduled jobs): as AzCtl itself, `AzCtl --cli <args>`
//! ([`self_command`]).
//!
//! The E2E (apps/azctl/e2e/azctl_gui_e2e.py) has no infrastructure behind it: it names its fake
//! azctl in [`FAKE_VAR`], and only then a job spawns that program instead ([`Backend::Fake`]).
//!
//! A job is either a command line (its document read from what azctl writes) or a typed call
//! of the library ([`Call`]: `status`, `image list`, `alerts silence list`, and the local
//! environment's start, its disk and server adds, a disk's evacuation and its moves), whose
//! answer is the CLI's own struct ([`Answer`]) with no JSON in between.
//!
//! The pure half (tested without a window): bytes become lines across reads ([`LineBuffer`]),
//! the last lines of a stream are kept ([`Tail`]), a job from start to end ([`drive`]).

use std::{
    collections::VecDeque,
    ffi::OsString,
    io::{Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};

use azul::{
    callbacks::WriteBackCallbackType,
    prelude::RefAny,
    task::{ThreadReceiveMsg, ThreadReceiver, ThreadSendMsg, ThreadSender, ThreadWriteBackMsg},
};

/// How often the job thread looks at its command, its output and the cancel flag, ms.
pub const POLL_MS: u64 = 50;

/// The least time between two progress write-backs, ms (a chatty command does not rebuild
/// the window for every line).
pub const BATCH_MS: u64 = 200;

/// How many stderr lines a job keeps for the window.
pub const TAIL_LINES: usize = 40;

/// How long the output may still come after the command ended (the fake's grandchild holding a
/// pipe; work azctl left behind holding a writer).
const DRAIN: Duration = Duration::from_secs(1);

/// How long a cancelled READ may take to stop before the job ends without it: a command stops at
/// its next await, and only blocking work that never returns takes longer. A change gets no such
/// grace ([`crate::jobs::grace_of`]): its command may be in the middle of a step, so the job
/// stays, shown as stopping, until the command ends.
pub const CANCEL_GRACE: Duration = Duration::from_secs(5);

/// The stack of the thread azctl runs on: the CLI's main thread has 8 MB, and a command's
/// future lives on that stack while the runtime drives it.
const RUN_STACK: usize = 16 * 1024 * 1024;

/// The variable naming the E2E's fake azctl (apps/azctl/e2e/fake_azctl.py). Only the E2E sets it.
pub const FAKE_VAR: &str = "AZCTL_E2E_FAKE";

/// Splits a byte stream into lines across reads (`\n`, a `\r` before it dropped; invalid UTF-8
/// replaced, never lost).
#[derive(Debug, Default)]
pub struct LineBuffer {
    pending: Vec<u8>,
}

impl LineBuffer {
    /// The lines `bytes` completes.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        self.pending.extend_from_slice(bytes);
        let mut lines = Vec::new();
        while let Some(at) = self.pending.iter().position(|b| *b == b'\n') {
            let mut line: Vec<u8> = self.pending.drain(..=at).collect();
            line.pop(); // the \n
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            lines.push(String::from_utf8_lossy(&line).into_owned());
        }
        lines
    }

    /// The last line, if the stream ended without a newline.
    #[must_use]
    pub fn finish(self) -> Option<String> {
        if self.pending.is_empty() {
            None
        } else {
            Some(String::from_utf8_lossy(&self.pending).into_owned())
        }
    }
}

/// The last `cap` lines of a stream, and how many there were.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tail {
    lines: VecDeque<String>,
    cap: usize,
    total: usize,
}

impl Tail {
    /// Keeps the last `cap` lines.
    #[must_use]
    pub fn new(cap: usize) -> Self {
        Self {
            lines: VecDeque::with_capacity(cap.min(256)),
            cap,
            total: 0,
        }
    }

    pub fn push(&mut self, line: String) {
        self.total += 1;
        if self.cap == 0 {
            return;
        }
        if self.lines.len() == self.cap {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
    }

    /// The lines kept, oldest first.
    #[must_use]
    pub fn lines(&self) -> Vec<String> {
        self.lines.iter().cloned().collect()
    }

    /// How many lines went through.
    #[must_use]
    pub fn total(&self) -> usize {
        self.total
    }
}

/// Where a job's azctl runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Backend {
    /// The azctl library linked into AzCtl, on a thread of the job.
    Library,
    /// The E2E's fake azctl, spawned per job ([`FAKE_VAR`]).
    Fake(PathBuf),
}

impl Backend {
    /// The library, unless `fake` (the value of [`FAKE_VAR`]) names the E2E's fake.
    #[must_use]
    pub fn from_var(fake: Option<OsString>) -> Backend {
        match fake.filter(|p| !p.is_empty()) {
            Some(p) => Backend::Fake(PathBuf::from(p)),
            None => Backend::Library,
        }
    }

    /// [`Backend::from_var`] in a build with the `dev` feature (`dev_build`, the E2E's); any other
    /// build runs the library it links, whatever a variable names: the fake would get the job's
    /// secrets (an IPMI password, the dev key's passphrase), K10-5.
    #[must_use]
    pub fn for_build(dev_build: bool, fake: Option<OsString>) -> Backend {
        if dev_build {
            Backend::from_var(fake)
        } else {
            Backend::Library
        }
    }

    /// [`Backend::for_build`] for this build (`cfg!(feature = "dev")`) and `fake`.
    #[must_use]
    pub fn of_this_build(fake: Option<OsString>) -> Backend {
        Backend::for_build(cfg!(feature = "dev"), fake)
    }

    /// [`Backend::of_this_build`] with this process's [`FAKE_VAR`].
    #[must_use]
    pub fn of_this_process() -> Backend {
        Backend::of_this_build(std::env::var_os(FAKE_VAR))
    }

    /// The word on stdout for scripts (`AZCTL_READY <word>`): `library`, or the fake's path.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Backend::Library => "library".to_string(),
            Backend::Fake(p) => p.display().to_string(),
        }
    }
}

/// AzCtl itself as azctl, for the children a command starts: the running program with
/// [`crate::args::CLI_SWITCH`] (`AzCtl --cli lb ...`), so no binary named azctl is needed.
#[must_use]
pub fn self_command() -> azctl::SelfCommand {
    azctl::SelfCommand {
        program: std::env::current_exe().unwrap_or_else(|_| PathBuf::from("AzCtl")),
        prefix: vec![crate::args::CLI_SWITCH.to_string()],
    }
}

// ==== the job ====

/// A command the library answers typed ([`azctl::api`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    /// `status [<block>]`.
    Status { block: Option<String> },
    /// `image list`.
    Images,
    /// `alerts silence list`.
    Silences,
    /// `dev up`: a preset, or a custom layout.
    DevUp(azctl::api::UpRequest),
    /// `dev disk add --node N [--size S]` (the size of a VM's new disk).
    DevDiskAdd { node: String, size: Option<String> },
    /// `dev node add`.
    DevNodeAdd,
    /// `dev disk evacuate --node N --disk D` with `--dry-run` (the plan) or `--yes` (the run
    /// after the operator's confirm).
    DevDiskEvacuate {
        node: String,
        disk: String,
        dry_run: bool,
    },
    /// `dev rebalance`: one look at the moves.
    Rebalance,
    /// The cluster-map editor's view of the environment ([`crate::mapedit`]).
    MapEditor,
    /// A step on the map draft; the answer is the editor's view after it.
    MapEdit(azctl::api::Edit),
    /// The preview of publishing the draft, the time estimated at `link` bytes a second (none:
    /// azctl's speed).
    MapPreview { link: Option<u64> },
    /// Publishing the draft after the editor's confirm; `draft`: the fingerprint of the draft
    /// its preview showed (azctl refuses another one).
    MapApply { link: Option<u64>, draft: Option<String> },
    /// One look at how the data moves after a map change (any environment).
    MapMoves,
    /// This computer's cluster-map key: looked at, or with `create` made when there is none.
    MapKey { create: bool },
    /// `secrets init [--local] --yes`: the run after the confirm (its plan stays a command line).
    /// A new identity's private key comes back as data, never as a line of the job's output.
    SecretsInit { local: bool },
    /// `dev settings`: the local settings as Settings > Local testing shows them (what is found
    /// where, the versions, the problems).
    LocalReport,
    /// A call of the Go-live page's screens (`golive ...`, [`crate::golive::Call`]).
    GoLive(crate::golive::Call),
    /// A call of the Setup page (`setup <what> ...`, crate::setup::calls).
    Setup(crate::setup::calls::SetupCall),
}

/// The flags after a command's words: `--name value` for the names it takes a value of, lone
/// switches. None when any other word is there: the command stays a command line then.
struct Flags<'a> {
    values: Vec<(&'a str, &'a str)>,
    switches: Vec<&'a str>,
}

impl<'a> Flags<'a> {
    fn of(words: &[&'a str], values: &[&str], switches: &[&str]) -> Option<Flags<'a>> {
        let mut f = Flags {
            values: Vec::new(),
            switches: Vec::new(),
        };
        let mut rest = words.iter().copied();
        while let Some(w) = rest.next() {
            if values.contains(&w) {
                let v = rest.next().filter(|v| !v.starts_with("--"))?;
                f.values.push((w, v));
            } else if switches.contains(&w) {
                f.switches.push(w);
            } else {
                return None;
            }
        }
        Some(f)
    }

    fn value(&self, name: &str) -> Option<&'a str> {
        self.values.iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
    }

    fn has(&self, name: &str) -> bool {
        self.switches.contains(&name)
    }

    /// The whole number of `name`: none when it is not there, `Err` when it is no number.
    fn number(&self, name: &str) -> Result<Option<u32>, ()> {
        self.value(name)
            .map(|v| v.parse::<u32>().map_err(|_| ()))
            .transpose()
    }
}

/// `dev up`'s flags as the typed start takes them.
fn up_request(rest: &[&str]) -> Option<azctl::api::UpRequest> {
    let f = Flags::of(
        rest,
        &["--preset", "--nodes", "--layout", "--disks-per-node"],
        &["--processes", "--vms"],
    )?;
    let preset = match f.value("--preset") {
        Some(p) => Some(azctl::api::Preset::parse(p)?),
        None => None,
    };
    Some(azctl::api::UpRequest {
        preset,
        vms: f.has("--vms") && !f.has("--processes"),
        nodes: f.number("--nodes").ok()?,
        layout: f.value("--layout").map(String::from),
        disks_per_node: f.number("--disks-per-node").ok()?,
    })
}

/// `items` as owned words.
fn owned(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

/// `words` with the link speed a map preview or apply estimates at, in Mbit/s as the CLI takes
/// it (none: azctl's own).
fn with_link(mut words: Vec<String>, link: Option<u64>) -> Vec<String> {
    if let Some(bytes) = link {
        words.extend(["--link-mbps".to_string(), (bytes / 125_000).to_string()]);
    }
    words
}

impl Call {
    /// The typed call a page's command line is, if the library answers it typed.
    #[must_use]
    pub fn of_args(args: &[String]) -> Option<Call> {
        let words: Vec<&str> = args.iter().map(String::as_str).collect();
        match words.as_slice() {
            ["status"] => Some(Call::Status { block: None }),
            ["status", block] if !block.starts_with('-') => Some(Call::Status {
                block: Some((*block).to_string()),
            }),
            ["image", "list"] => Some(Call::Images),
            ["alerts" | "alert", "silence", "list"] => Some(Call::Silences),
            ["dev", "up", rest @ ..] => up_request(rest).map(Call::DevUp),
            ["dev", "disk", "add", rest @ ..] => {
                let f = Flags::of(rest, &["--node", "--size"], &[])?;
                Some(Call::DevDiskAdd {
                    node: f.value("--node")?.to_string(),
                    size: f.value("--size").map(String::from),
                })
            }
            ["dev", "node", "add"] => Some(Call::DevNodeAdd),
            ["dev", "disk", "evacuate", rest @ ..] => {
                let f = Flags::of(rest, &["--node", "--disk"], &["--dry-run", "--yes"])?;
                // a plan or a confirmed run: without either it would ask on a terminal
                let dry_run = match (f.has("--dry-run"), f.has("--yes")) {
                    (true, false) => true,
                    (false, true) => false,
                    _ => return None,
                };
                Some(Call::DevDiskEvacuate {
                    node: f.value("--node")?.to_string(),
                    disk: f.value("--disk")?.to_string(),
                    dry_run,
                })
            }
            ["dev", "rebalance"] => Some(Call::Rebalance),
            ["map", "editor"] => Some(Call::MapEditor),
            ["map", "moves"] => Some(Call::MapMoves),
            ["dev", "settings"] => Some(Call::LocalReport),
            ["golive", rest @ ..] => crate::golive::Call::of_words(rest).map(Call::GoLive),
            ["setup", rest @ ..] => crate::setup::calls::SetupCall::of_args(rest).map(Call::Setup),
            ["secrets", "init", rest @ ..] => {
                let f = Flags::of(rest, &[], &["--local", "--yes"])?;
                f.has("--yes").then_some(Call::SecretsInit {
                    local: f.has("--local"),
                })
            }
            _ => None,
        }
    }

    /// Its command line: what the E2E's fake runs instead, and what the markers name.
    #[must_use]
    pub fn args(&self) -> Vec<String> {
        match self {
            Call::Status { block: None } => owned(&["status"]),
            Call::Status { block: Some(b) } => owned(&["status", b.as_str()]),
            Call::Images => owned(&["image", "list"]),
            Call::Silences => owned(&["alerts", "silence", "list"]),
            Call::DevUp(r) => {
                let mut w = owned(&["dev", "up", if r.vms { "--vms" } else { "--processes" }]);
                if let Some(p) = r.preset {
                    w.extend(owned(&["--preset", p.name()]));
                }
                if let Some(n) = r.nodes {
                    w.extend(["--nodes".to_string(), n.to_string()]);
                }
                if let Some(l) = &r.layout {
                    w.extend(["--layout".to_string(), l.clone()]);
                }
                if let Some(d) = r.disks_per_node {
                    w.extend(["--disks-per-node".to_string(), d.to_string()]);
                }
                w
            }
            Call::DevDiskAdd { node, size } => {
                let mut w = owned(&["dev", "disk", "add", "--node", node.as_str()]);
                if let Some(s) = size {
                    w.extend(["--size".to_string(), s.clone()]);
                }
                w
            }
            Call::DevNodeAdd => owned(&["dev", "node", "add"]),
            Call::DevDiskEvacuate {
                node,
                disk,
                dry_run,
            } => owned(&[
                "dev",
                "disk",
                "evacuate",
                "--node",
                node.as_str(),
                "--disk",
                disk.as_str(),
                if *dry_run { "--dry-run" } else { "--yes" },
            ]),
            Call::Rebalance => owned(&["dev", "rebalance"]),
            Call::MapEditor => owned(&["map", "editor"]),
            Call::MapEdit(e) => vec![
                "map".to_string(),
                "edit".to_string(),
                serde_json::to_string(e).unwrap_or_default(),
            ],
            Call::MapPreview { link } => with_link(owned(&["map", "preview"]), *link),
            Call::MapApply { link, draft } => {
                let mut w = owned(&["map", "apply"]);
                if let Some(d) = draft {
                    w.extend(["--draft-hash".to_string(), d.clone()]);
                }
                w.push("--yes".to_string());
                with_link(w, *link)
            }
            Call::MapMoves => owned(&["map", "moves"]),
            Call::MapKey { create: false } => owned(&["map", "key", "status"]),
            Call::MapKey { create: true } => owned(&["map", "key", "init"]),
            Call::LocalReport => owned(&["dev", "settings"]),
            Call::GoLive(c) => c.args(),
            Call::Setup(c) => c.args(),
            Call::SecretsInit { local } => {
                let mut w = owned(&["secrets", "init"]);
                if *local {
                    w.push("--local".to_string());
                }
                w.push("--yes".to_string());
                w
            }
        }
    }

    /// The command path its document's envelope names.
    #[must_use]
    pub fn command(&self) -> &'static str {
        match self {
            Call::Status { .. } => "status",
            Call::Images => "image list",
            Call::Silences => "alerts silence list",
            Call::DevUp(_) => "dev up",
            Call::DevDiskAdd { .. } => "dev disk add",
            Call::DevNodeAdd => "dev node add",
            Call::DevDiskEvacuate { .. } => "dev disk evacuate",
            Call::Rebalance => "dev rebalance",
            Call::MapEditor => "map editor",
            Call::MapEdit(_) => "map edit",
            Call::MapPreview { .. } => "map preview",
            Call::MapApply { .. } => "map apply",
            Call::MapMoves => "map moves",
            Call::MapKey { .. } => "map key",
            Call::SecretsInit { .. } => "secrets init",
            Call::LocalReport => "dev settings",
            Call::GoLive(c) => c.command(),
            Call::Setup(c) => c.command(),
        }
    }

    /// The call on the library, as one run with `io` (the local environment's calls work on it
    /// whatever `env` is, as the CLI's `dev` commands do).
    fn run(&self, io: azctl::Io, env: Option<&str>) -> Result<Answer, azctl::api::Failure> {
        match self {
            Call::Status { block } => azctl::api::status(io, env, block.as_deref()).map(Answer::Status),
            Call::Images => azctl::api::images(io, env).map(Answer::Images),
            Call::Silences => azctl::api::silences(io, env).map(Answer::Silences),
            Call::DevUp(req) => azctl::api::dev_up(io, req).map(Answer::Action),
            Call::DevDiskAdd { node, size } => {
                azctl::api::dev_disk_add(io, node, size.as_deref()).map(Answer::DiskAdded)
            }
            Call::DevNodeAdd => azctl::api::dev_node_add(io, None).map(Answer::NodeAdded),
            Call::DevDiskEvacuate {
                node,
                disk,
                dry_run,
            } => azctl::api::dev_disk_evacuate(io, node, disk, *dry_run).map(Answer::Action),
            Call::Rebalance => azctl::api::rebalance(io).map(Answer::Rebalance),
            Call::MapEditor => azctl::api::map_editor(io, env).map(|d| Answer::MapEditor(Box::new(d))),
            Call::MapEdit(e) => azctl::api::map_edit(io, env, e).map(|d| Answer::MapEditor(Box::new(d))),
            Call::MapPreview { link } => {
                azctl::api::map_preview(io, env, *link).map(|p| Answer::MapPreview(Box::new(p)))
            }
            Call::MapApply { link, draft } => {
                azctl::api::map_apply(io, env, *link, draft.as_deref()).map(Answer::Action)
            }
            Call::MapMoves => azctl::api::map_progress(io, env).map(Answer::Rebalance),
            Call::MapKey { create } => azctl::api::map_key(io, env, *create).map(Answer::MapKey),
            Call::SecretsInit { local } => {
                azctl::api::secrets_init(io, env, *local).map(Answer::SecretsInit)
            }
            Call::LocalReport => Ok(Answer::LocalReport(azctl::api::local_report(io))),
            Call::GoLive(c) => c.run(io, env).map(|r| Answer::GoLive(Box::new(r))),
            Call::Setup(c) => c.run(io, env),
        }
    }
}

/// What a typed call answered: the CLI's own struct.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Status(azctl::api::StatusDoc),
    Images(azctl::api::ImagesDoc),
    Silences(azctl::api::SilencesDoc),
    /// An action document: a start, an evacuation's plan or its run.
    Action(azctl::api::Action),
    /// What `dev disk add` did.
    DiskAdded(azctl::api::DiskAdded),
    /// What `dev node add` did.
    NodeAdded(azctl::api::NodeAdded),
    /// One look at the moves.
    Rebalance(azctl::api::RebalanceDoc),
    /// The cluster-map editor's view (after a step, when it took one).
    MapEditor(Box<azctl::api::EditorDoc>),
    /// The preview of publishing the map draft.
    MapPreview(Box<azctl::api::Preview>),
    /// This computer's cluster-map key.
    MapKey(azctl::api::KeyState),
    /// What `secrets init` did, a new identity's private key with it.
    SecretsInit(azctl::api::SecretsInit),
    /// The local settings as a settings page shows them.
    LocalReport(azctl::localcfg::LocalReport),
    /// What a call of the Go-live page's screens answered.
    GoLive(Box<crate::golive::Reply>),
    /// What a setup call that is no change answered (a change answers [`Answer::Action`]).
    Setup(Box<crate::setup::calls::SetupBody>),
}

/// What a job runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Work {
    /// `azctl <args>`: the document is what it writes on stdout.
    Args(Vec<String>),
    /// A typed call on `env` (the E2E's fake runs its command line instead).
    Call { call: Call, env: Option<String> },
}

/// How a job ended.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JobDone {
    /// The exit code; `None` when the job was cancelled (or azctl never ran, or panicked).
    pub exit: Option<i32>,
    /// The whole stdout (of a job that does not stream).
    pub stdout: String,
    /// The stderr's last lines.
    pub stderr_tail: Vec<String>,
    pub millis: u64,
    pub cancelled: bool,
    /// azctl could not be started: its thread (or the E2E's fake) did not start, or it panicked.
    pub spawn_error: Option<String>,
    /// A typed call's answer (none for a command line, whose document is `stdout`).
    pub answer: Option<Result<Answer, azctl::api::Failure>>,
}

/// What happened in a job since its last write-back.
#[derive(Debug, Clone, PartialEq)]
pub enum JobEvent {
    /// stderr lines: what the command says it is doing.
    Progress(Vec<String>),
    /// stdout lines of a streaming job.
    Lines(Vec<String>),
    /// Boxed: a typed call's answer makes it far larger than the others.
    Done(Box<JobDone>),
}

/// Which stream a chunk came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pipe {
    Out,
    Err,
}

/// A chunk of a stream, or its end.
enum Chunk {
    Bytes(Pipe, Vec<u8>),
    End(Pipe),
}

/// One of azctl's writers inside AzCtl: what azctl writes becomes the job's chunks. Its end (the
/// run is over and dropped its writers) is the stream's end.
struct ChunkWriter {
    pipe: Pipe,
    tx: mpsc::Sender<Chunk>,
}

impl Write for ChunkWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        // the job thread is gone: azctl reads a closed stdout as "nobody listens" and stops
        self.tx
            .send(Chunk::Bytes(self.pipe, buf.to_vec()))
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::BrokenPipe))?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for ChunkWriter {
    fn drop(&mut self) {
        let _ = self.tx.send(Chunk::End(self.pipe));
    }
}

/// Reads `pipe` to its end into `tx` (on a plain thread: a blocking read; the fake only).
fn read_pipe<R: Read + Send + 'static>(mut reader: R, pipe: Pipe, tx: mpsc::Sender<Chunk>) {
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send(Chunk::Bytes(pipe, buf[..n].to_vec())).is_err() {
                        return;
                    }
                }
            }
        }
        let _ = tx.send(Chunk::End(pipe));
    });
}

/// A job's azctl while it runs.
enum Running {
    /// `azctl::run` (or a typed call) on its own thread: its exit code, and a typed call's
    /// answer, arrive on `done` (`None`: it panicked).
    Library {
        done: mpsc::Receiver<Option<Finished>>,
        cancel: Arc<AtomicBool>,
    },
    /// The E2E's fake as a child process.
    Fake(std::process::Child),
}

/// What the library's thread hands back: the exit code, and a typed call's answer.
type Finished = (i32, Option<Result<Answer, azctl::api::Failure>>);

/// How a running job ended, once it did.
enum Ended {
    /// With this exit code (`None`: killed by a signal) and a typed call's answer.
    Exit(Option<i32>, Option<Result<Answer, azctl::api::Failure>>),
    /// azctl panicked; the message went to AzCtl's stderr.
    Panicked,
}

impl Running {
    /// Starts `args` on `backend`; its output goes to `tx`.
    fn start(
        backend: &Backend,
        work: Work,
        stdin: Option<String>,
        vars: Vec<(String, String)>,
        local: Option<azctl::localcfg::LocalConfig>,
        cancel: &Arc<AtomicBool>,
        tx: &mpsc::Sender<Chunk>,
    ) -> Result<Running, String> {
        match backend {
            Backend::Library => {
                let out = ChunkWriter {
                    pipe: Pipe::Out,
                    tx: tx.clone(),
                };
                let err = ChunkWriter {
                    pipe: Pipe::Err,
                    tx: tx.clone(),
                };
                let mut io = azctl::Io::new(out, err)
                    .with_cancel(cancel.clone())
                    .with_self_command(self_command());
                if let Some(text) = stdin {
                    io = io.with_stdin(std::io::Cursor::new(text.into_bytes()));
                }
                for (name, value) in vars {
                    io = io.with_var(name, value);
                }
                if let Some(cfg) = local {
                    io = io.with_local(cfg);
                }
                let (done_tx, done) = mpsc::channel();
                std::thread::Builder::new()
                    .name("azctl job".to_string())
                    .stack_size(RUN_STACK)
                    .spawn(move || {
                        let finished = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match work {
                            Work::Args(args) => (azctl::run(args, io), None),
                            Work::Call { call, env } => {
                                let answer = call.run(io, env.as_deref());
                                let code = match &answer {
                                    Ok(_) => 0,
                                    Err(f) if f.kind == azctl::api::CANCELLED_KIND => azctl::CANCELLED,
                                    Err(f) if f.kind == azctl::api::kinds::USAGE => 2,
                                    Err(_) => 1,
                                };
                                (code, Some(answer))
                            }
                        }))
                        .ok();
                        let _ = done_tx.send(finished);
                    })
                    .map_err(|e| format!("azctl's thread: {e}"))?;
                Ok(Running::Library {
                    done,
                    cancel: cancel.clone(),
                })
            }
            Backend::Fake(program) => {
                // the fake knows command lines only: a typed call runs as its own
                let args = match work {
                    Work::Args(args) => args,
                    Work::Call { call, env } => {
                        let mut args = vec!["--json".to_string()];
                        if let Some(e) = env {
                            args.extend(["--env".to_string(), e]);
                        }
                        args.extend(call.args());
                        args
                    }
                };
                let mut child = Command::new(program)
                    .args(&args)
                    .envs(vars)
                    .stdin(if stdin.is_some() {
                        Stdio::piped()
                    } else {
                        Stdio::null()
                    })
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .map_err(|e| format!("{}: {e}", program.display()))?;
                if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
                    // written on its own thread: a child that reads nothing must not block us
                    std::thread::spawn(move || {
                        let _ = pipe.write_all(text.as_bytes());
                    });
                }
                if let Some(out) = child.stdout.take() {
                    read_pipe(out, Pipe::Out, tx.clone());
                }
                if let Some(err) = child.stderr.take() {
                    read_pipe(err, Pipe::Err, tx.clone());
                }
                Ok(Running::Fake(child))
            }
        }
    }

    /// How it ended, once it did.
    fn try_wait(&mut self) -> Option<Ended> {
        match self {
            Running::Library { done, .. } => match done.try_recv() {
                Ok(Some((code, answer))) => Some(Ended::Exit(Some(code), answer)),
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => Some(Ended::Panicked),
                Err(mpsc::TryRecvError::Empty) => None,
            },
            Running::Fake(child) => match child.try_wait() {
                Ok(Some(status)) => Some(Ended::Exit(status.code(), None)),
                Ok(None) => None,
                Err(_) => Some(Ended::Exit(None, None)),
            },
        }
    }

    /// Asks it to stop: azctl's cancel flag, the fake's kill.
    fn stop(&mut self) {
        match self {
            Running::Library { cancel, .. } => cancel.store(true, Ordering::Relaxed),
            Running::Fake(child) => {
                let _ = child.kill();
            }
        }
    }
}

/// Whether a job asked to stop at `cancelled_at` is left behind now: only when it has a `grace`
/// ([`crate::jobs::grace_of`]) and that has passed. A change has none: it is waited for.
#[must_use]
pub fn gives_up(cancelled_at: Option<Instant>, grace: Option<Duration>) -> bool {
    match (cancelled_at, grace) {
        (Some(at), Some(grace)) => at.elapsed() > grace,
        _ => false,
    }
}

/// Runs `args` on `backend` from start to end: hands the events to `deliver` in batches (at most
/// every [`BATCH_MS`], `false` back: the window is gone, the job stops), the last batch ending in
/// [`JobEvent::Done`]. `vars` are the run's own variables (a secret a form hands azctl, never an
/// argument), `local` the local settings its dev commands take. `terminate` says whether azul
/// asked the thread to end; `cancel` is set from outside (the window's Cancel) and by this when
/// the window goes; `grace` is how long a stopped command is waited for ([`gives_up`]).
#[allow(clippy::too_many_arguments)]
pub fn drive(
    backend: &Backend,
    work: Work,
    stream: bool,
    stdin: Option<String>,
    vars: Vec<(String, String)>,
    local: Option<azctl::localcfg::LocalConfig>,
    cancel: &Arc<AtomicBool>,
    grace: Option<Duration>,
    mut deliver: impl FnMut(Vec<JobEvent>) -> bool,
    mut terminate: impl FnMut() -> bool,
) {
    let started = Instant::now();
    let elapsed = |at: Instant| u64::try_from(at.elapsed().as_millis()).unwrap_or(u64::MAX);
    let (tx, rx) = mpsc::channel::<Chunk>();
    let mut running = match Running::start(backend, work, stdin, vars, local, cancel, &tx) {
        Ok(r) => r,
        Err(why) => {
            let done = JobDone {
                spawn_error: Some(why),
                millis: elapsed(started),
                ..JobDone::default()
            };
            let _ = deliver(vec![JobEvent::Done(Box::new(done))]);
            return;
        }
    };
    drop(tx);

    let mut out_lines = LineBuffer::default();
    let mut err_lines = LineBuffer::default();
    let mut stdout = String::new();
    let mut tail = Tail::new(TAIL_LINES);
    let mut progress: Vec<String> = Vec::new();
    let mut lines: Vec<String> = Vec::new();
    let mut last_batch = Instant::now();
    let mut cancelled_at: Option<Instant> = None;
    let mut ended = (false, false);
    let mut exit: Option<i32> = None;
    let mut answer: Option<Result<Answer, azctl::api::Failure>> = None;
    let mut panicked = false;
    let mut exited_at: Option<Instant> = None;

    loop {
        // what the streams brought
        loop {
            match rx.try_recv() {
                Ok(Chunk::Bytes(Pipe::Out, bytes)) => {
                    if stream {
                        lines.extend(out_lines.push(&bytes));
                    } else {
                        stdout.push_str(&String::from_utf8_lossy(&bytes));
                    }
                }
                Ok(Chunk::Bytes(Pipe::Err, bytes)) => {
                    for l in err_lines.push(&bytes) {
                        tail.push(l.clone());
                        progress.push(l);
                    }
                }
                Ok(Chunk::End(Pipe::Out)) => ended.0 = true,
                Ok(Chunk::End(Pipe::Err)) => ended.1 = true,
                Err(_) => break,
            }
        }
        // the window's wishes
        if cancelled_at.is_none() && (cancel.load(Ordering::Relaxed) || terminate()) {
            cancelled_at = Some(Instant::now());
            running.stop();
        }
        // the command
        if exited_at.is_none() {
            match running.try_wait() {
                Some(Ended::Exit(code, typed)) => {
                    exit = code;
                    answer = typed;
                    exited_at = Some(Instant::now());
                }
                Some(Ended::Panicked) => {
                    panicked = true;
                    exited_at = Some(Instant::now());
                }
                None => {}
            }
        }
        let streams_done = ended.0 && ended.1;
        let drained = exited_at.is_some_and(|at| streams_done || at.elapsed() > DRAIN);
        // a read that does not stop for its cancel is left behind, the job ends; a change is
        // waited for
        let given_up = gives_up(cancelled_at, grace);
        if drained || given_up {
            break;
        }
        if (!progress.is_empty() || !lines.is_empty())
            && last_batch.elapsed() >= Duration::from_millis(BATCH_MS)
        {
            let mut events = Vec::new();
            if !progress.is_empty() {
                events.push(JobEvent::Progress(std::mem::take(&mut progress)));
            }
            if !lines.is_empty() {
                events.push(JobEvent::Lines(std::mem::take(&mut lines)));
            }
            last_batch = Instant::now();
            if !deliver(events) {
                // the window is gone
                running.stop();
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(POLL_MS));
    }
    if let Some(last) = out_lines.finish() {
        if stream {
            lines.push(last);
        }
    }
    if let Some(last) = err_lines.finish() {
        tail.push(last.clone());
        progress.push(last);
    }
    let cancelled = cancelled_at.is_some();
    let mut events = Vec::new();
    if !progress.is_empty() {
        events.push(JobEvent::Progress(progress));
    }
    if !lines.is_empty() {
        events.push(JobEvent::Lines(lines));
    }
    let ran = Ran {
        exit,
        answer,
        panicked,
        cancelled,
    };
    events.push(JobEvent::Done(Box::new(ran.done(
        stdout,
        tail.lines(),
        elapsed(started),
    ))));
    let _ = deliver(events);
}

/// How the command of a job ended, before it is a [`JobDone`].
#[derive(Debug, Clone, PartialEq)]
pub struct Ran {
    /// The command's exit code; none when it did not end (given up after a cancel).
    pub exit: Option<i32>,
    pub answer: Option<Result<Answer, azctl::api::Failure>>,
    pub panicked: bool,
    /// The window asked the job to stop.
    pub cancelled: bool,
}

impl Ran {
    /// The job's end. A command that ended keeps its exit code and its answer, cancelled or not
    /// (K6): a `block order --yes` that went through before the cancel reached it has ordered,
    /// and the window must show that, never "cancelled, no exit code".
    pub fn done(self, stdout: String, stderr_tail: Vec<String>, millis: u64) -> JobDone {
        JobDone {
            exit: if self.panicked { None } else { self.exit },
            stdout,
            stderr_tail,
            millis,
            cancelled: self.cancelled,
            spawn_error: (self.panicked && !self.cancelled).then(|| "azctl panicked".to_string()),
            answer: self.answer,
        }
    }
}

// ==== the job thread (azul types from here on) ====

/// What a job thread is handed.
pub struct JobInit {
    pub id: u64,
    /// Where azctl runs: the linked library (the E2E's fake only under the E2E).
    pub backend: Backend,
    /// The command line, or the typed call.
    pub work: Work,
    /// Hand stdout over line by line (JSON lines) instead of whole at the end.
    pub stream: bool,
    /// Text azctl reads as its stdin (a passphrase; never logged).
    pub stdin: Option<String>,
    /// The run's own variables (the IPMI password of `server add`; never logged, never an
    /// argument).
    pub vars: Vec<(String, String)>,
    /// The local settings (Settings > Local testing) the run's dev commands take.
    pub local: Option<azctl::localcfg::LocalConfig>,
    /// Set by the window to cancel the job: the run's own cancel flag.
    pub cancel: Arc<AtomicBool>,
    /// How long the job is waited for after a cancel ([`crate::jobs::grace_of`]); none: until
    /// its command ends.
    pub grace: Option<Duration>,
    /// The window's write-back for every [`JobMsg`].
    pub on_event: WriteBackCallbackType,
}

/// One write-back: a job's events, oldest first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JobMsg {
    pub id: u64,
    pub events: Vec<JobEvent>,
}

/// Sends `events` of job `id` to the window; `false` when the window is gone.
fn deliver(
    sender: &mut ThreadSender,
    on_event: WriteBackCallbackType,
    id: u64,
    events: Vec<JobEvent>,
) -> bool {
    sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(
        on_event,
        RefAny::new(JobMsg { id, events }),
    )))
}

/// Whether azul asked the thread to end (the window closes).
fn terminate_asked(receiver: &mut ThreadReceiver) -> bool {
    let mut asked = false;
    while let Some(message) = receiver.recv().into_option() {
        if matches!(message, ThreadSendMsg::TerminateThread) {
            asked = true;
        }
    }
    asked
}

/// The job thread: [`drive`] with azul's sender and receiver.
pub extern "C" fn job_thread(mut init: RefAny, mut sender: ThreadSender, mut receiver: ThreadReceiver) {
    let Some((id, backend, work, stream, stdin, vars, local, cancel, grace, on_event)) =
        init.downcast_mut::<JobInit>().map(|mut i| {
            (
                i.id,
                i.backend.clone(),
                std::mem::replace(&mut i.work, Work::Args(Vec::new())),
                i.stream,
                std::mem::take(&mut i.stdin),
                std::mem::take(&mut i.vars),
                i.local.take(),
                i.cancel.clone(),
                i.grace,
                i.on_event,
            )
        })
    else {
        return;
    };
    drive(
        &backend,
        work,
        stream,
        stdin,
        vars,
        local,
        &cancel,
        grace,
        |events| deliver(&mut sender, on_event, id, events),
        || terminate_asked(&mut receiver),
    );
}

#[cfg(test)]
#[path = "tests/runner_tests.rs"]
mod tests;
