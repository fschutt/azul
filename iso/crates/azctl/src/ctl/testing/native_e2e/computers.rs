//! The computers of a person, for the tests of a synced folder: each is the program `azdrive`, started anew for
//! each command, with folders of its own and nothing else in common with the others.
//!
//! ```text
//! devices/way-1-laptop/   home/  state/  data/  azlin/  config.json  folder/      <- the synced folder
//! devices/way-1-phone/    home/  state/  ...                         folder/
//! ```
//!
//! `azdrive` is a test build (the feature `test-hooks`): a shipped one talks to the live service whatever it is
//! told. So the first question to each computer is where it would go ([`Computer::new`]), and no command runs
//! before the answer is right.
//!
//! What the storage was before `azlin/1`, a token server and an S3 address, is an [`OldDoor`] here: an address
//! that every computer is given, at which nobody answers, and which counts who came.

use std::ffi::OsString;
use std::fs::File;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use azlin_run_program::{Cap, End, Env, Output, Program, Ran, Run, Stop, Time, KEPT_BYTES};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::ctl::config::write_private;

/// Of our own variables a computer gets only these. The home folder is its own.
const VARIABLES: &[&str] = &["PATH", "LANG", "LC_ALL", "TZ", "TMPDIR"];
/// How long a command may take that moves no files.
const QUESTION: Duration = Duration::from_secs(120);

/// The address of the old way to the storage. Whoever comes is counted and sent away.
pub struct OldDoor {
    address: SocketAddr,
    came: Arc<AtomicU64>,
    task: JoinHandle<()>,
}

impl Drop for OldDoor {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl OldDoor {
    /// # Errors
    /// The system gives no port.
    pub async fn open() -> Result<OldDoor, String> {
        let fault = |e: std::io::Error| format!("the old door: {e}");
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.map_err(fault)?;
        let address = listener.local_addr().map_err(fault)?;
        let came = Arc::new(AtomicU64::new(0));
        let count = Arc::clone(&came);
        let task = tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((visitor, _)) => {
                        count.fetch_add(1, Ordering::SeqCst);
                        drop(visitor);
                    }
                    // collapse-ok: whoever came is gone again, and the next one is waited for
                    Err(_) => tokio::time::sleep(Duration::from_millis(10)).await,
                }
            }
        });
        Ok(OldDoor {
            address,
            came,
            task,
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    /// # Errors
    /// A computer has tried the old way.
    pub fn nobody_came(&self) -> Result<(), String> {
        match self.came.load(Ordering::SeqCst) {
            0 => Ok(()),
            n => Err(format!(
                "a computer asked the token server or S3, {n} times: that is not azlin/1"
            )),
        }
    }
}

/// Why a command did not do its work, as `azdrive` says it (`"why"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// The storage takes nothing from this computer any more.
    SignedOut,
    /// A pass of the sync has done a part.
    Unfinished,
    Other,
}

/// What came of a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Came {
    /// It has done its work; its answer.
    Done(Value),
    /// It has not, and says why.
    NotDone { why: Why, text: String },
    /// The test ended it with SIGKILL.
    Killed,
}

/// One computer.
#[derive(Debug, Clone)]
pub struct Computer {
    program: PathBuf,
    name: String,
    place: PathBuf,
}

impl Computer {
    /// Makes the folders of a computer in `place`, and asks its program where it would go.
    ///
    /// # Errors
    /// The disk, or the program is no test build: it would go to the live service.
    pub async fn new(
        program: &Path,
        name: &str,
        place: PathBuf,
        old: &OldDoor,
    ) -> Result<Computer, String> {
        let computer = Computer {
            program: program.to_path_buf(),
            name: name.to_string(),
            place,
        };
        for part in ["home", "state", "data", "azlin", "folder"] {
            let folder = computer.place.join(part);
            std::fs::create_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        }
        let url = old.url();
        let config = json!({"endpoints": {"profile": "local", "token": url, "s3": url}});
        write_private(&computer.config(), config.to_string().as_bytes())
            .map_err(|e| format!("{name}: {e:#}"))?;
        let said = computer.does("config", &[]).await?;
        goes_only_to(&said, &url).map_err(|why| format!("{}: {why}", program.display()))?;
        Ok(computer)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The synced folder.
    pub fn folder(&self) -> PathBuf {
        self.place.join("folder")
    }

    /// A file of this computer that is not in the synced folder.
    pub fn beside(&self, name: &str) -> PathBuf {
        self.place.join(name)
    }

    fn config(&self) -> PathBuf {
        self.place.join("config.json")
    }

    /// The command line of a command, for a program that knows only this computer.
    fn words(&self, verb: &str, more: &[OsString]) -> Vec<OsString> {
        let mut words: Vec<OsString> = Vec::new();
        // the computer of a test has no keyring, so its keys lie in its own folder
        words.extend(["cloud", "--json", "--allow-plain-secrets"].map(OsString::from));
        let folders = [
            ("--config", self.config()),
            ("--state-dir", self.place.join("state")),
            ("--data-dir", self.place.join("data")),
            ("--azlin-home", self.place.join("azlin")),
        ];
        for (flag, folder) in folders {
            words.extend([OsString::from(flag), folder.into_os_string()]);
        }
        words.extend(["--device-name", &self.name, verb].map(OsString::from));
        words.extend_from_slice(more);
        words
    }

    /// A command that is ready to start. It gets our `PATH` and a few more variables, and its errors go into a file
    /// of this computer.
    ///
    /// # Errors
    /// The disk.
    pub fn run_of(&self, verb: &str, more: &[OsString], time: Time) -> Result<Run, String> {
        let errors = self.beside("errors.txt");
        let errors = File::options()
            .create(true)
            .append(true)
            .open(&errors)
            .map_err(|e| format!("{}: {e}", errors.display()))?;
        let run = Run::new(
            Program::file(&self.program),
            self.words(verb, more),
            Env::ours(&[VARIABLES]),
            time,
        );
        Ok(run
            .variable("HOME", self.place.join("home"))
            .grace(Duration::ZERO)
            .out(Output::Kept(Cap::last(KEPT_BYTES)))
            .err(Output::File(errors)))
    }

    /// Runs one command to its end, or until `stop` is true: then it gets SIGKILL, as in a crash.
    ///
    /// # Errors
    /// It cannot be started, it did not end within `limit`, or it gave no answer that can be read.
    pub async fn runs(
        &self,
        verb: &str,
        more: &[OsString],
        limit: Duration,
        stop: Arc<AtomicBool>,
    ) -> Result<Came, String> {
        let what = format!("{} {verb}", self.name);
        let run = self.run_of(verb, more, Time::AtMost(limit))?;
        let ran = tokio::task::spawn_blocking(move || {
            run.run_until(&|| {
                if stop.load(Ordering::SeqCst) {
                    Stop::Now
                } else {
                    Stop::GoOn
                }
            })
        });
        let ran = ran.await.map_err(|e| format!("{what}: {e}"))?;
        came_of(&ran.map_err(|e| format!("{what}: {e}"))?).map_err(|why| format!("{what}: {why}"))
    }

    /// A command that moves no files and that nobody ends.
    ///
    /// # Errors
    /// [`Computer::runs`].
    pub async fn asks(&self, verb: &str, more: &[&str]) -> Result<Came, String> {
        let more: Vec<OsString> = more.iter().map(OsString::from).collect();
        self.runs(verb, &more, QUESTION, Arc::default()).await
    }

    /// The same for a command that has to do its work.
    ///
    /// # Errors
    /// It did not.
    pub async fn does(&self, verb: &str, more: &[&str]) -> Result<Value, String> {
        match self.asks(verb, more).await? {
            Came::Done(said) => Ok(said),
            other => Err(format!("{} {verb}: {other:?}", self.name)),
        }
    }

    /// One pass of the sync of its folder.
    ///
    /// # Errors
    /// [`Computer::runs`].
    pub async fn syncs(&self, limit: Duration, stop: Arc<AtomicBool>) -> Result<Came, String> {
        let folder = [self.folder().into_os_string()];
        self.runs("sync", &folder, limit, stop).await
    }
}

/// Reads what a program left behind.
///
/// # Errors
/// It ended in a way that `azdrive` never does, or its answer has another form.
pub fn came_of(ran: &Ran) -> Result<Came, String> {
    let code = match ran.end {
        End::Stopped => return Ok(Came::Killed),
        End::Code(code) => code,
        ref other => return Err(format!("it ended with {other}")),
    };
    let text = ran.out.text();
    let said: Value = serde_json::from_str(text.trim())
        .map_err(|e| format!("it ended with {code} and said no JSON: {e} in {text:?}"))?;
    match (code, said.get("ok").and_then(Value::as_bool)) {
        (0, Some(true)) => Ok(Came::Done(said)),
        (1, Some(false)) => {
            let why = said.get("why").cloned();
            let why = why.ok_or_else(|| format!("it gives no reason: {said}"))?;
            let why =
                serde_json::from_value(why).map_err(|e| format!("its reason: {e}: {said}"))?;
            Ok(Came::NotDone {
                why,
                text: said.to_string(),
            })
        }
        _ => Err(format!("it ended with {code} and said {said}")),
    }
}

/// Whether the program takes its addresses from its settings, as a test build does.
///
/// # Errors
/// It would go somewhere else.
fn goes_only_to(said: &Value, url: &str) -> Result<(), String> {
    for (name, pointer) in [
        ("token server", "/endpoints/token/value"),
        ("S3 address", "/endpoints/s3/value"),
    ] {
        let to = said.pointer(pointer).and_then(Value::as_str);
        if to != Some(url) {
            return Err(format!(
                "its {name} is {to:?} and not {url}. It has to be a build with `--features test-hooks`; any other would go to the live service, so nothing was started"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "computers_tests.rs"]
mod tests;
