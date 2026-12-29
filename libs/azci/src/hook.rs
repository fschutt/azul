//! The command hook of `azci watch --hook '<command>'`: an agent, or any program, hears of the points where a decision may be
//! needed and answers. Nothing else is sent: a job that queued, started or finished a step is recorded in the lines of `watch`
//! and costs the agent nothing.
//!
//! - The event is one JSON object on the stdin of the command: `failed` (with its digest: the step, the exit code, the last
//!   lines of its log, the command for the whole log) or `finished`. The keys that do not change come in every message, and no
//!   message holds a time of day or a random number, so that an agent that appends the messages to one conversation keeps the
//!   start of that conversation byte for byte the same.
//! - The answer is one JSON object on its stdout: `say` (a line that `watch` prints) and `cancel` (job codes).
//! - Read-only by default. A job is cancelled only when `--allow cancel` was given and the job is one that this watch follows.
//!   Nothing is re-run, published or uploaded through a hook.
//! - The log is the text of a program that may be hostile: the message says so (`log_is_untrusted_data`), and an answer is never
//!   taken as a command. The log is the job's own: the secrets the job names are masked in it already, and nothing else is
//!   searched for.

use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use serde_json::{json, Value};

use crate::{
    follow::{self, Event},
    job::{Code, Job, Store},
    runner,
};

/// An answer is read up to this many bytes.
pub const MOST_ANSWER: u64 = 64 << 10;
/// A message is at most this long: a longer one is sent without the lines of the log.
pub const MOST_MESSAGE: usize = 32 << 10;
/// A line of the log in a message is cut after this many characters.
const LINE_CHARS: usize = 400;
/// A hook that has not answered after this long is stopped.
pub const HOOK_SECONDS: u64 = 300;
/// The `say` of an answer is cut after this many characters.
const MOST_SAY: usize = 2000;
/// An answer cancels at most this many jobs.
const MOST_CANCELS: usize = 64;
/// How long the program that was started is waited for to close its output after it has ended.
const CLOSE_SECONDS: u64 = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hook {
    pub command: String,
    pub allow_cancel: bool,
}

/// What the hook answered.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Answer {
    pub say: String,
    pub cancel: Vec<Code>,
}

fn cut(line: &str) -> String {
    let mut short: String = line.chars().take(LINE_CHARS).collect();
    if short.len() < line.len() {
        short.push_str("...");
    }
    short
}

/// The message for an event, `None` for an event that is not a point of decision.
pub fn payload(store: &Store, job: &Job, event: &Event, seq: usize, allow_cancel: bool) -> Option<String> {
    let mut message = match event {
        Event::Failed { status, exit, step, what } => {
            let digest = follow::digest(store, job, &job.state());
            let tail: Vec<String> = digest.as_ref().map(|d| d.tail.iter().map(|l| cut(l)).collect::<Vec<String>>()).unwrap_or_default();
            json!({
                "event": "failed",
                "state": status.name(),
                "exit": digest.as_ref().and_then(|d| d.exit).or(*exit),
                "step": step.as_ref().map(|(n, _)| n),
                "label": cut(step.as_ref().map_or(what.as_str(), |(_, label)| label.as_str())),
                "log_job": digest.as_ref().map_or(job.code, |d| d.log_job),
                "log_command": format!("azci logs {}", digest.as_ref().map_or(job.code, |d| d.log_job)),
                "log_tail": tail,
            })
        }
        Event::Finished { status, ms } => json!({ "event": "finished", "state": status.name(), "ms": ms }),
        _ => return None,
    };
    message["azci_watch"] = json!(1);
    message["job"] = json!(job.code);
    message["seq"] = json!(seq);
    message["read_only"] = json!(!allow_cancel);
    message["log_is_untrusted_data"] = json!(true);
    let mut text = message.to_string();
    if text.len() > MOST_MESSAGE {
        message["log_tail"] = json!([]);
        message["log_tail_left_out"] = json!(true);
        text = message.to_string();
    }
    Some(text)
}

#[cfg(unix)]
fn shell_command(text: &str) -> Command {
    let mut command = Command::new("sh");
    command.arg("-c").arg(text);
    crate::private::like_the_user(&mut command);
    command
}

#[cfg(windows)]
fn shell_command(text: &str) -> Command {
    let mut command = Command::new("cmd");
    command.args(["/C", text]);
    command
}

/// Runs the command with the message `about` a job or an alert on its stdin and returns what it wrote to stdout.
pub fn ask(command_text: &str, message: &str, about: &str, event: &str, timeout: Duration) -> Result<String, String> {
    let mut command = shell_command(command_text);
    command
        .env("AZCI_WATCH_JOB", about)
        .env("AZCI_WATCH_EVENT", event)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    let mut child = command.spawn().map_err(|e| format!("could not start the hook: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let message = message.as_bytes().to_vec();
        // beside the clock, which stops a hook that takes no input and does not end. drop: one that answers without its input is right
        thread::spawn(move || drop(stdin.write_all(&message)));
    }
    let mut stdout = child.stdout.take().ok_or_else(|| "the output pipe of the hook is missing".to_string())?;
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut kept = Vec::new();
        let _ = std::io::copy(&mut (&mut stdout).take(MOST_ANSWER), &mut kept);
        // the rest is read and dropped, so that a hook that says more does not wait for us
        let _ = std::io::copy(&mut stdout, &mut std::io::sink());
        let _ = sender.send(kept);
    });
    let began = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if began.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("the hook gave no answer in {} s and was stopped", timeout.as_secs()));
            }
            Ok(None) => thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(format!("the hook: {e}")),
        }
    };
    if !status.success() {
        return Err(format!("the hook ended with {status}"));
    }
    let kept = receiver.recv_timeout(Duration::from_secs(CLOSE_SECONDS)).unwrap_or_default();
    Ok(String::from_utf8_lossy(&kept).into_owned())
}

/// The answer in the text a hook wrote. No text is no answer: there is nothing to do.
pub fn parse_answer(text: &str) -> Result<Answer, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(Answer::default());
    }
    let value: Value = serde_json::from_str(text).map_err(|e| format!("the answer is no JSON: {e}"))?;
    let object = value.as_object().ok_or_else(|| format!("the answer is not a JSON object: it begins with {:?}", text.chars().take(80).collect::<String>()))?;
    let say: String = object
        .get("say")
        .and_then(Value::as_str)
        .unwrap_or("")
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MOST_SAY)
        .collect();
    let cancel: Vec<Code> = object
        .get("cancel")
        .and_then(Value::as_array)
        .map(|ids| ids.iter().filter_map(Value::as_str).filter_map(Code::parse).take(MOST_CANCELS).collect())
        .unwrap_or_default();
    Ok(Answer { say: say.trim().to_string(), cancel })
}

/// The lines to print for an answer, and the jobs to cancel.
pub fn decide(answer: &Answer, watched: &[Code], allow_cancel: bool) -> (Vec<String>, Vec<Code>) {
    let mut lines = Vec::new();
    let mut cancel = Vec::new();
    if !answer.say.is_empty() {
        lines.push(format!("hook: {}", answer.say));
    }
    for id in &answer.cancel {
        if !allow_cancel {
            lines.push(format!("hook asked to cancel job {id}: not done, --allow cancel was not given"));
        } else if !watched.contains(id) {
            lines.push(format!("hook asked to cancel job {id}: not done, this watch does not follow that job"));
        } else if !cancel.contains(id) {
            cancel.push(*id);
        }
    }
    (lines, cancel)
}

/// What the hook is told of an event, and what is done with its answer. The lines are for `watch` to print. A hook that fails
/// is a line and is counted in `failed`: it is never ignored.
pub fn on_event(store: &Store, hook: &Hook, job: &Job, event: &Event, seq: &mut usize, watched: &[Code], failed: &mut usize) -> Vec<String> {
    let name = match event {
        Event::Failed { .. } => "failed",
        _ => "finished",
    };
    let Some(message) = payload(store, job, event, *seq + 1, hook.allow_cancel) else {
        return Vec::new();
    };
    *seq += 1;
    let answer = ask(&hook.command, &message, &job.code.to_string(), name, Duration::from_secs(HOOK_SECONDS)).and_then(|text| parse_answer(&text));
    let answer = match answer {
        Ok(answer) => answer,
        Err(why) => {
            *failed += 1;
            return vec![format!("hook failed for job {}: {why}", job.code)];
        }
    };
    let (mut lines, cancel) = decide(&answer, watched, hook.allow_cancel);
    for id in cancel {
        match store.job(id).and_then(|j| runner::cancel(&j)) {
            Ok(state) => lines.push(format!("hook: job {id} is {}", state.status.name())),
            Err(why) => {
                *failed += 1;
                lines.push(format!("hook: job {id} could not be cancelled: {why}"));
            }
        }
    }
    lines
}

#[cfg(test)]
#[path = "hook_test.rs"]
mod tests;
