//! A process of an app: started in a process group of its own, its output read line by line into the log of the site (with every
//! secret replaced), its memory read from `/proc`, and ended by a signal to the whole group.

use std::{
    io::{self, BufRead, BufReader, Read},
    process::{Child, Command, ExitStatus, Stdio},
    sync::Arc,
    thread::JoinHandle,
    time::{Duration, Instant},
};

use crate::{
    engine::Line,
    logs::{redact, Logs},
    sys,
};

/// A running process and the threads that read its output.
pub struct Spawned {
    child: Child,
    readers: Vec<JoinHandle<()>>,
}

fn pump(stream: impl Read, logs: &Arc<Logs>, kind: &'static str, secrets: &[String], cap: usize) {
    let mut reader = BufReader::new(stream);
    let mut line = Vec::new();
    loop {
        line.clear();
        match (&mut reader).take(cap as u64).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let text = String::from_utf8_lossy(&line);
        let text = text.trim_end_matches(['\n', '\r']);
        if !text.is_empty() {
            logs.line(kind, &redact(text, secrets));
        }
    }
}

/// Starts the process of `line`. Its standard output and error go to `logs` as the kinds `app` and `app-err`.
///
/// # Errors
///
/// The error of the system when the program cannot be started.
pub fn spawn(line: &Line, logs: &Arc<Logs>, secrets: &[String], line_bytes: usize) -> io::Result<Spawned> {
    let (program, args) = line.argv.split_first().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "an empty command"))?;
    let mut command = Command::new(program);
    command.args(args).env_clear().envs(line.env.iter().map(|(name, value)| (name, value))).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(cwd) = &line.cwd {
        if cwd.is_dir() {
            command.current_dir(cwd);
        }
    }
    sys::own_group(&mut command);
    let mut child = command.spawn()?;
    let mut readers = Vec::new();
    if let Some(out) = child.stdout.take() {
        let (logs, secrets) = (Arc::clone(logs), secrets.to_vec());
        readers.push(std::thread::spawn(move || pump(out, &logs, "app", &secrets, line_bytes)));
    }
    if let Some(err) = child.stderr.take() {
        let (logs, secrets) = (Arc::clone(logs), secrets.to_vec());
        readers.push(std::thread::spawn(move || pump(err, &logs, "app-err", &secrets, line_bytes)));
    }
    Ok(Spawned { child, readers })
}

impl Spawned {
    #[must_use]
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// The exit status when the process has ended.
    ///
    /// # Errors
    ///
    /// The error of the system.
    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.child.try_wait()
    }

    /// TERM to the whole group.
    pub fn terminate(&self) {
        sys::signal_group(self.pid(), false);
    }

    /// KILL to the whole group.
    pub fn kill(&self) {
        sys::signal_group(self.pid(), true);
    }

    /// Ends the group: TERM, then KILL after `grace`, then waits for the process. Returns how it ended.
    pub fn end(&mut self, grace: Duration) -> Option<ExitStatus> {
        if let Ok(Some(status)) = self.child.try_wait() {
            // The process is gone; what it started may not be.
            self.kill();
            self.join_readers();
            return Some(status);
        }
        self.terminate();
        let deadline = Instant::now() + grace;
        let mut status = None;
        while Instant::now() < deadline {
            if let Ok(Some(done)) = self.child.try_wait() {
                status = Some(done);
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        self.kill();
        let status = status.or_else(|| self.child.wait().ok());
        self.join_readers();
        status
    }

    /// Waits at most `limit` for the process to end; past it the group gets TERM, and KILL after `grace`. `Err(status)` is the end
    /// by the limit.
    pub fn wait_for(&mut self, limit: Duration, grace: Duration) -> Result<ExitStatus, Option<ExitStatus>> {
        let deadline = Instant::now() + limit;
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => {
                    self.kill();
                    self.join_readers();
                    return Ok(status);
                }
                Ok(None) => {}
                Err(_) => return Err(self.end(grace)),
            }
            if Instant::now() >= deadline {
                return Err(self.end(grace));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn join_readers(&mut self) {
        for reader in self.readers.drain(..) {
            let _ = reader.join();
        }
    }

    /// The resident memory of the process in KiB (Linux; `None` elsewhere or when the process is gone).
    #[must_use]
    pub fn rss_kib(&self) -> Option<u64> {
        rss_kib(self.pid())
    }
}

impl Drop for Spawned {
    fn drop(&mut self) {
        // A process that is still there when its value goes away is ended; the readers end with its output.
        if let Ok(None) = self.child.try_wait() {
            self.kill();
            let _ = self.child.wait();
        }
    }
}

/// The resident memory of a process in KiB, read from `/proc/PID/status`.
#[must_use]
pub fn rss_kib(pid: u32) -> Option<u64> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let line = text.lines().find(|line| line.starts_with("VmRSS:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

/// A sentence for how a process ended.
#[must_use]
pub fn describe(status: Option<ExitStatus>) -> String {
    match status {
        None => "the end of the process is not known".to_string(),
        Some(status) => match status.code() {
            Some(code) => format!("exit code {code}"),
            None => match std::os::unix::process::ExitStatusExt::signal(&status) {
                Some(signal) => format!("ended by signal {signal}"),
                None => "ended".to_string(),
            },
        },
    }
}

#[cfg(test)]
#[path = "child_test.rs"]
mod tests;
