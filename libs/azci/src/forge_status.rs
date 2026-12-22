//! What the server of a repository is told of a run: one line beside the commit for each workflow, `pending` when the run starts and then its
//! verdict.
//!
//! The [`Book`] is what is still to be told. It is kept with the state of the watcher, so a verdict is told after a restart too, and it is sent
//! again until the server took it. A line says `success` only when the run kept a summary, a job of the workflow passed and none did anything
//! else than pass or stay out because it is not for this event. Everything that is not known is an `error`: a run that was lost, stopped or done in
//! part has no verdict, and the commit does not stay `pending` for it.

use std::path::Path;

use serde_json::{json, Value};

use crate::{
    forge_source::{number_of, Host, Mark, Status, Trouble},
    job::Code,
    textfmt::id8,
};

/// What the watcher keeps to tell, at most.
const MOST_OPEN: usize = 500;
/// A verdict that no server took for this long is given up.
const GIVE_UP_S: u64 = 7 * 24 * 3600;
/// The pause after the first failure, and the longest one.
const FIRST_PAUSE_S: u64 = 5;
const LONGEST_PAUSE_S: u64 = 3600;
const LONGEST_CONTEXT: usize = 100;
/// A comment names no more jobs than this.
const MOST_ROWS: usize = 20;

/// What there is to say of a commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Story {
    /// A run was started for it.
    Run(Code),
    /// Its run was stopped, and why.
    Stopped(Code, String),
    /// Its pull request is by somebody whose pull requests do not run here.
    Waits(String),
}

/// One workflow of the commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// The name of its file. Empty for a line of an earlier story that this commit has no workflow for.
    pub file: String,
    pub context: String,
    /// What the server took last.
    pub sent: Option<(Mark, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Open {
    pub sha: String,
    pub reference: String,
    pub story: Story,
    pub lines: Vec<Line>,
    /// When it was noted, in seconds; the failures in a row, and when it is tried again.
    pub since: u64,
    pub tries: u32,
    pub next: u64,
    /// The comment under the pull request is written, or none is wanted.
    pub commented: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Book {
    pub open: Vec<Open>,
    /// The server asked for a pause until this second.
    pub pause: u64,
    /// The last failure that was said: one that lasts is said once.
    said: String,
}

/// The name of the line of a workflow: the same for every commit, and another for a push than for a pull request, which may both run for one
/// commit.
pub fn context_of(workflow: &str, event: &str) -> String {
    let event = if event == "pull_request" { "pull request" } else { event };
    crate::textfmt::cut(&format!("azci / {workflow} ({event})"), LONGEST_CONTEXT)
}

impl Open {
    pub fn new(sha: &str, reference: &str, story: Story, workflows: &[(String, String)], event: &str, comment: bool, now: u64) -> Open {
        let mut lines: Vec<Line> = Vec::new();
        for (file, name) in workflows {
            let mut context = context_of(name, event);
            // two files of one name are two lines
            if lines.iter().any(|line| line.context == context) {
                context = context_of(&format!("{name}, {file}"), event);
            }
            lines.push(Line { file: file.clone(), context, sent: None });
        }
        Open { sha: sha.to_string(), reference: reference.to_string(), story, lines, since: now, tries: 0, next: 0, commented: !comment || number_of(reference).is_none() }
    }

    fn to_json(&self) -> Value {
        let (story, run, text) = match &self.story {
            Story::Run(run) => ("run", run.to_string(), String::new()),
            Story::Stopped(run, why) => ("stopped", run.to_string(), why.clone()),
            Story::Waits(who) => ("waits", String::new(), who.clone()),
        };
        let lines: Vec<Value> = self.lines.iter().map(|line| json!({"file": line.file, "context": line.context, "mark": line.sent.as_ref().map(|(mark, _)| mark.word()), "text": line.sent.as_ref().map(|(_, text)| text)})).collect();
        json!({"sha": self.sha, "ref": self.reference, "story": story, "run": run, "text": text, "lines": lines, "since": self.since, "tries": self.tries, "next": self.next, "commented": self.commented})
    }

    fn from_json(value: &Value) -> Option<Open> {
        let text = |name: &str| value[name].as_str().map(str::to_string);
        let run = || Code::parse(value["run"].as_str()?);
        let story = match value["story"].as_str()? {
            "run" => Story::Run(run()?),
            "stopped" => Story::Stopped(run()?, text("text")?),
            "waits" => Story::Waits(text("text")?),
            _ => return None,
        };
        let lines = value["lines"]
            .as_array()?
            .iter()
            .filter_map(|line| {
                let sent = line["mark"].as_str().and_then(Mark::parse).map(|mark| (mark, line["text"].as_str().unwrap_or("").to_string()));
                Some(Line { file: line["file"].as_str()?.to_string(), context: line["context"].as_str()?.to_string(), sent })
            })
            .collect();
        Some(Open {
            sha: text("sha")?,
            reference: text("ref")?,
            story,
            lines,
            since: value["since"].as_u64()?,
            tries: value["tries"].as_u64().and_then(|n| u32::try_from(n).ok())?,
            next: value["next"].as_u64()?,
            commented: value["commented"].as_bool()?,
        })
    }
}

/// How a run is, as far as this machine knows.
#[derive(Clone, Debug, PartialEq)]
pub enum Seen {
    Going,
    /// With its summary.
    Done(Value),
    Cancelled,
    /// It ended without a summary that can be read.
    Lost,
    /// Its folder is not there.
    Gone,
}

/// A summary that cannot be read is taken for one that is being written, this long.
const BEING_WRITTEN: std::time::Duration = std::time::Duration::from_secs(10);

/// How the run in `folder` is. `alive`: its process works on it.
pub fn seen_in(folder: &Path, alive: bool) -> Seen {
    if !folder.is_dir() {
        return Seen::Gone;
    }
    let file = folder.join("run.json");
    let summary = || crate::fsio::read_text_capped(&file, 64 << 20).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok()).filter(|document| document["jobs"].is_array());
    // the mark `cancelled` is also put on a run that ended without a word
    if folder.join("cancelled").exists() {
        return Seen::Cancelled;
    }
    if let Some(document) = summary() {
        return Seen::Done(document);
    }
    let fresh = std::fs::metadata(&file).and_then(|meta| meta.modified()).ok().and_then(|at| at.elapsed().ok()).is_some_and(|age| age < BEING_WRITTEN);
    if alive || fresh {
        return Seen::Going;
    }
    // the process ended between the two looks, perhaps with a summary
    summary().map_or(Seen::Lost, Seen::Done)
}

fn plural(count: usize, word: &str) -> String {
    format!("{count} {word}")
}

/// The verdict of the jobs of one workflow, out of the summary of the run.
pub fn verdict(document: &Value, file: &str) -> (Mark, String) {
    let Some(all) = document["jobs"].as_array() else { return (Mark::Error, "the summary of the run cannot be read".to_string()) };
    let name_of = |job: &Value| job["file"].as_str().map(|path| path.rsplit(['/', '\\']).next().unwrap_or(path).to_string());
    let jobs: Vec<&Value> = all.iter().filter(|job| name_of(job).as_deref() == Some(file)).collect();
    if jobs.is_empty() {
        return (Mark::Error, "no job of this workflow was in the run".to_string());
    }
    let first = |state: &[&str]| jobs.iter().find(|job| job["state"].as_str().is_some_and(|word| state.contains(&word)));
    let count = |state: &str| jobs.iter().filter(|job| job["state"] == state).count();
    let told = |job: &Value| {
        let reason = job["reason"].as_str().unwrap_or("");
        let id = job["id"].as_str().unwrap_or("a job");
        if reason.is_empty() { id.to_string() } else { format!("{id}: {reason}") }
    };
    if let Some(job) = first(&["failed"]) {
        return (Mark::Failure, format!("{} of {} failed: {}", count("failed"), plural(jobs.len(), "jobs"), told(job)));
    }
    // blocked, only on GitHub, or a word of a later azci: the workflow was not done
    if let Some(job) = jobs.iter().find(|job| !matches!(job["state"].as_str(), Some("passed" | "unchanged" | "skipped"))) {
        return (Mark::Error, format!("not run completely: {}", told(job)));
    }
    let good = count("passed") + count("unchanged");
    if good == 0 {
        // every job stays out: for this event, or because it publishes, which a run here never does
        let other = jobs.iter().find(|job| !job["reason"].as_str().is_some_and(|why| why.contains("`if:` is false") || why.contains("which was left out")));
        return match other {
            None => (Mark::Success, "no job is for this event".to_string()),
            Some(job) => (Mark::Error, format!("no job ran: {}", told(job))),
        };
    }
    // the files that were asked for did not arrive, or the summary says that something else is wrong
    let whole = document["exit"].as_u64().unwrap_or(0);
    let explained = all.iter().any(|job| !matches!(job["state"].as_str(), Some("passed" | "unchanged" | "skipped")));
    if whole != 0 && !explained {
        let why = document["missing"].as_array().and_then(|list| list.first()).and_then(Value::as_str).unwrap_or("the run ended with an error");
        return (Mark::Error, format!("the jobs passed, but {why}"));
    }
    let mut text = plural(good, "passed");
    if count("unchanged") > 0 {
        text.push_str(&format!(" ({} unchanged since an earlier run)", count("unchanged")));
    }
    if count("skipped") > 0 {
        text.push_str(&format!(", {} left out", count("skipped")));
    }
    (Mark::Success, text)
}

/// What is to stand beside the commit now, and whether that is the end.
fn wanted(open: &Open, line: &Line, seen: &Seen) -> (Mark, String, bool) {
    let run = match &open.story {
        Story::Waits(who) => return (Mark::Pending, format!("waits for approval: pull requests by {who} do not run here"), true),
        Story::Stopped(run, why) => return (Mark::Error, format!("run {run}: {why}"), true),
        Story::Run(run) => run,
    };
    if line.file.is_empty() {
        return (Mark::Error, format!("run {run}: this commit has no such workflow"), true);
    }
    let (mark, text) = match seen {
        Seen::Going => return (Mark::Pending, format!("run {run} goes on"), false),
        Seen::Gone => (Mark::Error, "its files are gone, so nothing is known of it".to_string()),
        Seen::Done(document) => verdict(document, &line.file),
        Seen::Cancelled => (Mark::Error, "it was cancelled, or ended without a summary".to_string()),
        Seen::Lost => (Mark::Error, "it was lost: azci or the machine ended before it".to_string()),
    };
    (mark, format!("run {run}: {text}"), true)
}

/// The run that a line of a server speaks of.
fn run_in(text: &str) -> Option<Code> {
    let at = text.find("run ")?;
    let word: String = text[at + 4..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    Code::parse(&word)
}

/// What is around the book: the runs of this machine, the time, the name of the machine.
pub struct Around<'a> {
    pub seen: &'a dyn Fn(Code) -> Seen,
    /// Whether a run is one of this machine.
    pub ours: &'a dyn Fn(Code) -> bool,
    pub link: &'a dyn Fn(Code) -> Option<String>,
    pub machine: String,
    pub now: u64,
}

impl Book {
    /// Takes a new story of a commit. It takes the place of an earlier one of the same commit: lines that only the earlier one had are ended.
    pub fn note(&mut self, mut open: Open) {
        if let Some(at) = self.open.iter().position(|there| there.sha == open.sha && there.reference == open.reference) {
            for line in self.open.remove(at).lines {
                match open.lines.iter_mut().find(|new| new.context == line.context) {
                    Some(new) => new.sent = line.sent,
                    None if line.sent.is_some() => open.lines.push(Line { file: String::new(), ..line }),
                    None => {}
                }
            }
        }
        if open.lines.is_empty() {
            return;
        }
        if self.open.len() >= MOST_OPEN {
            self.open.remove(0);
        }
        self.open.push(open);
    }

    /// The run of a commit was stopped.
    pub fn stopped(&mut self, run: Code, why: &str) {
        for open in &mut self.open {
            if open.story == Story::Run(run) {
                open.story = Story::Stopped(run, why.to_string());
                open.next = 0;
            }
        }
    }

    /// Whether there is something to tell, now or when a run ends.
    pub fn is_empty(&self) -> bool {
        self.open.is_empty()
    }

    /// Tells the server what it does not know yet. The lines are for the log of the watcher.
    pub fn settle(&mut self, host: &Host<'_>, around: &Around<'_>) -> Vec<String> {
        let mut said = Vec::new();
        if around.now < self.pause {
            return said;
        }
        let mut keep = Vec::new();
        for mut open in std::mem::take(&mut self.open) {
            if around.now < self.pause || around.now < open.next {
                keep.push(open);
                continue;
            }
            match tell(&mut open, host, around) {
                Ok(true) => {
                    self.said.clear();
                    let last = open.lines.iter().filter_map(|line| line.sent.as_ref()).map(|(mark, _)| mark.word()).collect::<Vec<_>>().join(", ");
                    said.push(format!("{}: {} is told of {}: {last}", open.reference, host.place.kind.word(), id8(&open.sha)));
                    // a pull request that waits keeps its line, and its story ends here: approval starts a new one
                }
                Ok(false) => keep.push(open),
                Err(trouble) => {
                    let pause = match trouble {
                        Trouble::Wait(seconds) => {
                            self.pause = around.now + seconds;
                            seconds
                        }
                        _ => FIRST_PAUSE_S.saturating_mul(1 << open.tries.min(12)).min(LONGEST_PAUSE_S),
                    };
                    open.tries = open.tries.saturating_add(1);
                    open.next = around.now + pause;
                    let text = trouble.text();
                    if text != self.said {
                        said.push(format!("{}: the status of {} is not told yet: {text}", open.reference, id8(&open.sha)));
                        self.said = text;
                    }
                    if around.now.saturating_sub(open.since) > GIVE_UP_S {
                        said.push(format!("{}: the status of {} is given up after 7 days", open.reference, id8(&open.sha)));
                    } else {
                        keep.push(open);
                    }
                }
            }
        }
        self.open = keep;
        said
    }

    /// One line of text for each story, for the state file of the watcher.
    pub fn to_lines(&self) -> String {
        self.open.iter().map(|open| format!("open\t{}\n", open.to_json())).collect()
    }

    /// Reads one of those lines back; one that is not understood is left out.
    pub fn read_line(&mut self, text: &str) {
        if let Some(open) = serde_json::from_str(text).ok().as_ref().and_then(Open::from_json).filter(|_| self.open.len() < MOST_OPEN) {
            self.open.push(open);
        }
    }
}

/// Tells every line of one commit. `true` when it is at its end and all of it was taken.
fn tell(open: &mut Open, host: &Host<'_>, around: &Around<'_>) -> Result<bool, Trouble> {
    let run = match &open.story {
        Story::Run(run) | Story::Stopped(run, _) => Some(*run),
        Story::Waits(_) => None,
    };
    let seen = run.map_or(Seen::Gone, |run| (around.seen)(run));
    let link = run.and_then(|run| (around.link)(run));
    let new = open.lines.iter().any(|line| line.sent.is_none());
    if new && run.is_some() {
        part_from_others(open, &host.sent(&open.sha)?, around);
    }
    let mut ended = true;
    for at in 0..open.lines.len() {
        let (mark, text, last) = wanted(open, &open.lines[at], &seen);
        ended &= last;
        if open.lines[at].sent.as_ref() == Some(&(mark, text.clone())) {
            continue;
        }
        let status = Status { context: open.lines[at].context.clone(), mark, text: text.clone(), link: link.clone().filter(|_| last) };
        host.send(&open.sha, &status)?;
        open.lines[at].sent = Some((mark, text));
        open.tries = 0;
    }
    if ended && !open.commented {
        if let (Some(number), Some(text)) = (number_of(&open.reference), comment_of(open, &seen)) {
            host.comment(number, &text)?;
        }
        open.commented = true;
    }
    Ok(ended)
}

/// Another machine may watch the same repository. Two runs under one name would hide a failure behind the success that is told last, so the
/// machine that comes second tells its lines under its own name.
fn part_from_others(open: &mut Open, there: &[(String, String)], around: &Around<'_>) {
    for line in open.lines.iter_mut().filter(|line| line.sent.is_none()) {
        let taken = there.iter().any(|(context, text)| *context == line.context && run_in(text).is_some_and(|run| !(around.ours)(run)));
        if taken {
            line.context = crate::textfmt::cut(&format!("{} on {}", line.context, around.machine), LONGEST_CONTEXT + 40);
        }
    }
}

/// The comment under a pull request whose run did not come out green: the jobs and why. In a block of code nothing is a link or a call to
/// a person.
fn comment_of(open: &Open, seen: &Seen) -> Option<String> {
    let bad = open.lines.iter().filter_map(|line| line.sent.as_ref().map(|(mark, text)| (line, mark, text))).filter(|(_, mark, _)| matches!(mark, Mark::Failure | Mark::Error)).collect::<Vec<_>>();
    if bad.is_empty() {
        return None;
    }
    let plain = |text: &str| crate::textfmt::one_line(&text.replace('`', "'"), 300);
    let mut rows: Vec<String> = bad.iter().map(|(line, mark, text)| format!("{} {}: {}", mark.word(), plain(&line.context), plain(text))).collect();
    if let Seen::Done(document) = seen {
        let failed = document["jobs"].as_array().into_iter().flatten().filter(|job| job["state"] == "failed");
        rows.extend(failed.map(|job| format!("  {}: {}", plain(job["id"].as_str().unwrap_or("")), plain(job["reason"].as_str().unwrap_or("")))).take(MOST_ROWS));
    }
    Some(format!("azci, {}\n\n```text\n{}\n```\n", id8(&open.sha), rows.join("\n")))
}

/// The address of the log of a run: the pattern of `ci.toml` (`[forge."HOST"] logs = "https://ci.example.org/{run}"`), when the logs of this run
/// did arrive where that address looks. `None` without one: no link is better than a dead one.
pub fn link_of(pattern: Option<&str>, run: Code, folder: &Path) -> Option<String> {
    let pattern = pattern.filter(|pattern| pattern.starts_with("https://") && pattern.contains("{run}") && !pattern.contains(char::is_whitespace))?;
    let document: Value = serde_json::from_str(&crate::fsio::read_text_capped(&folder.join("run.json"), 64 << 20).ok()?).ok()?;
    document["missing"].is_null().then(|| pattern.replace("{run}", &run.to_string()))
}

#[cfg(test)]
#[path = "forge_status_test.rs"]
mod tests;
