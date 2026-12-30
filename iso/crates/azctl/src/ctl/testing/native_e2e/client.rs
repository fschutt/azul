//! A client process, as the test sees it: it gets its orders in a file, and says line by line what the
//! storage told it.
//!
//! The process is this program again (`azctl test native-device --orders FILE`), so the client library runs
//! in a process of its own and the test shares no memory with it. Its error output goes into a file beside
//! the orders.

use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout};

use super::orders::{Failure, Job, Line, Opens, Orders, Told, GAVE_UP, GO};
use crate::ctl::config::write_private;

/// A running client process. It is killed when it is dropped.
pub struct Client {
    child: Child,
    input: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    /// The name of the run, for the sentences of the test.
    name: String,
    errors: PathBuf,
}

/// How a client process ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// All its steps are done.
    Done,
    /// It gave up a step, for this reason.
    GaveUp(Failure),
}

impl Client {
    /// Starts a process that works in a space.
    ///
    /// # Errors
    /// The file with its orders cannot be written or the process not be started.
    pub fn start(folder: &Path, name: &str, orders: &Orders) -> Result<Client, String> {
        Client::begins(folder, name, &Job::Works(orders.clone()))
    }

    /// Starts a process that opens an account.
    ///
    /// # Errors
    /// As [`Client::start`].
    pub fn opens(folder: &Path, name: &str, orders: Opens) -> Result<Client, String> {
        Client::begins(folder, name, &Job::Opens(orders))
    }

    /// Writes the job to `folder/<name>.json` and starts the process.
    fn begins(folder: &Path, name: &str, job: &Job) -> Result<Client, String> {
        let file = folder.join(format!("{name}.json"));
        let text = serde_json::to_vec_pretty(job).map_err(|e| format!("{name}: {e}"))?;
        write_private(&file, &text).map_err(|e| format!("{name}: {e:#}"))?;
        let errors = folder.join(format!("{name}.errors.txt"));
        let out = std::fs::File::create(&errors).map_err(|e| format!("{name}: {e}"))?;
        let mut child = crate::ctx::async_self_command()
            .args(["test", "native-device", "--orders"])
            .arg(&file)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(out))
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("{name}: {e}"))?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(format!("{name}: it has no input or no output"));
        };
        Ok(Client {
            child,
            input,
            lines: BufReader::new(output).lines(),
            name: name.to_string(),
            errors,
        })
    }

    /// What the client says next; none when its output ended. It may be asked again after a time limit
    /// around it: no line is lost.
    ///
    /// # Errors
    /// Something else than a line of [`Line`] came.
    pub async fn line(&mut self) -> Result<Option<Line>, String> {
        let line = self.lines.next_line().await;
        let Some(text) = line.map_err(|e| format!("{}: {e}", self.name))? else {
            return Ok(None);
        };
        serde_json::from_str(&text)
            .map(Some)
            .map_err(|e| format!("{}: {e} in {text:?}", self.name))
    }

    /// Lets a client go on that waits in the middle of a step.
    ///
    /// # Errors
    /// The process is gone.
    pub async fn go(&mut self) -> Result<(), String> {
        let word = format!("{GO}\n");
        let sent = match self.input.write_all(word.as_bytes()).await {
            Ok(()) => self.input.flush().await,
            Err(e) => Err(e),
        };
        sent.map_err(|e| format!("{}: {e}{}", self.name, self.said_at_last()))
    }

    /// Hears everything until the process ends, and passes each line to `hear`.
    ///
    /// # Errors
    /// It does not end within `limit`, it ended in another way than [`End`] knows, or `hear` said no.
    pub async fn hear_to_the_end(
        mut self,
        limit: Duration,
        mut hear: impl FnMut(&Line) -> Result<(), String>,
    ) -> Result<End, String> {
        let deadline = tokio::time::Instant::now() + limit;
        let late = |client: &Client| {
            format!(
                "{} still runs after {} s{}",
                client.name,
                limit.as_secs(),
                client.said_at_last()
            )
        };
        let mut gave_up = None;
        loop {
            let next = tokio::time::timeout_at(deadline, self.line()).await;
            let Some(line) = next.map_err(|_| late(&self))?? else {
                break;
            };
            hear(&line)?;
            if let Told::GaveUp { why } = line.told {
                gave_up = Some(why);
            }
        }
        let ended = tokio::time::timeout_at(deadline, self.child.wait()).await;
        let status = ended
            .map_err(|_| late(&self))?
            .map_err(|e| format!("{}: {e}", self.name))?;
        self.end_of(status, gave_up)
    }

    fn end_of(&self, status: ExitStatus, gave_up: Option<Failure>) -> Result<End, String> {
        match (status.code(), gave_up) {
            (Some(0), None) => Ok(End::Done),
            (Some(GAVE_UP), Some(why)) => Ok(End::GaveUp(why)),
            (_, gave_up) => Err(format!(
                "{} ended with {status}, having given up {gave_up:?}{}",
                self.name,
                self.said_at_last()
            )),
        }
    }

    /// The last lines of its error output, for a sentence of the test.
    fn said_at_last(&self) -> String {
        match std::fs::read_to_string(&self.errors) {
            Ok(text) if text.trim().is_empty() => String::new(),
            Ok(text) => {
                let lines: Vec<&str> = text.trim().lines().rev().take(5).collect();
                let lines: Vec<&str> = lines.into_iter().rev().collect();
                format!("; its error output: {}", lines.join(" | "))
            }
            Err(e) => format!("; {}: {e}", self.errors.display()),
        }
    }
}
