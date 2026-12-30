//! What the server of a repository is told of a run: one line beside the commit for each workflow, `pending` when the run starts and then its
//! verdict.
//!
//! The [`Book`] is what is still to be told. It is kept with the state of the watcher, so a verdict is told after a restart too, and it is sent
//! again until the server took it. A line says `success` only when the run kept a summary and the jobs of the workflow passed ([`Verdict::mark`]).
//! Everything that is not known is an `error`: a run that was lost, stopped or done in part has no verdict, and the commit does not stay
//! `pending` for it.
//!
//! One commit can be on two refs, and each has its run. The first ref has the plain name of the workflow, any other one a name with the ref in
//! it: under one name the run that ends last would cover the other.

use std::path::Path;

use serde_json::{json, Value};

use crate::{
    ci_run::{went_away, WentAway, DIED},
    end::{self, Final, Left, Part, Standing, Verdict},
    forge_source::{number_of, plain_letters, Host, Mark, Status, There, Trouble},
    job::Code,
    textfmt::id8,
};

/// What the watcher keeps to tell, at most.
const MOST_OPEN: usize = 500;
/// How many names of lines are remembered.
const MOST_NAMES: usize = 4_000;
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
    /// Its ref is none that a run can be started for, and why. The watcher does not look at it again, so the commit has to say it.
    Unread(String),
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

/// Which ref of a commit has the line of a workflow.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Name {
    sha: String,
    reference: String,
    /// The name of the workflow's line, and the one that this ref has for it.
    plain: String,
    given: String,
    /// Nothing ran for it: a pull request that waits for approval.
    waits: bool,
}

/// What became of a line of the state file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum LineRead {
    Taken,
    /// It is a good line, and the book holds the most that it takes.
    NoRoom,
    NotUnderstood,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Book {
    pub open: Vec<Open>,
    names: Vec<Name>,
    /// The server asked for a pause until this second.
    pub pause: u64,
    /// The last failure that was said: one that lasts is said once.
    said: String,
}

/// The name of the line of a workflow: the same for every commit, and another for a push than for a pull request, which may both run for one
/// commit.
pub fn context_of(workflow: &str, event: &str) -> String {
    let event = if event == "pull_request" { "pull request" } else { event };
    crate::textfmt::cut(&format!("azci / {} ({event})", plain_letters(workflow)), LONGEST_CONTEXT)
}

/// The name of the line for a second ref of a commit: `azci / Tests (push v1.2.0)`.
fn context_with(context: &str, reference: &str) -> String {
    let short = match number_of(reference) {
        Some(number) => number.to_string(),
        None => plain_letters(reference.strip_prefix("refs/heads/").or_else(|| reference.strip_prefix("refs/tags/")).unwrap_or(reference)),
    };
    // the ref at the end is what makes it another name: a long workflow name is cut, and a long ref keeps its end
    let short: String = if short.chars().count() > 60 { short.chars().skip(short.chars().count() - 60).collect() } else { short };
    let kind = if reference.starts_with("refs/tags/") { "tag " } else { "" };
    match context.strip_suffix(')') {
        Some(start) => format!("{start} {kind}{short})"),
        None => format!("{context} {kind}{short}"),
    }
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
            Story::Unread(why) => ("unread", String::new(), why.clone()),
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
            "unread" => Story::Unread(text("text")?),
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
    /// Its process ended without a summary that can be read. A job of it may be on another machine.
    Lost(WentAway),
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
    let lost = || Seen::Lost(went_away(folder));
    // a run that ended without a word has the mark `cancelled` too
    if folder.join(DIED).exists() {
        return summary().map_or_else(lost, Seen::Done);
    }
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
    summary().map_or_else(lost, Seen::Done)
}

fn plural(count: usize, word: &str) -> String {
    format!("{count} {word}")
}

/// The verdict of the jobs of one workflow, out of the summary of the run.
pub fn verdict(document: &Value, file: &str) -> (Mark, String) {
    of_workflow(document, file).unwrap_or_else(|why| (Verdict::Lost.mark(), format!("the summary of the run cannot be read: {why}")))
}

fn of_workflow(document: &Value, file: &str) -> Result<(Mark, String), String> {
    let all = document["jobs"].as_array().ok_or("it has no jobs")?;
    let own: Vec<Left> = end::left_of_json(&document["left_out"])?.into_iter().filter(|left| left.step == file).collect();
    let is_of_it = |job: &&Value| job["file"].as_str().and_then(|path| path.rsplit(['/', '\\']).next()) == Some(file);
    let mut jobs: Vec<(&str, Final, Vec<Left>)> = Vec::new();
    for job in all.iter().filter(is_of_it) {
        let (end, without) = Final::of_row(job)?;
        jobs.push((job["id"].as_str().unwrap_or("a job"), end, without));
    }
    if jobs.is_empty() {
        let why = own.first().map_or_else(|| "no job of this workflow was in the run".to_string(), Left::told);
        return Ok((Verdict::NotRun.mark(), why));
    }
    let parts = jobs.iter().flat_map(|(id, end, without)| end.parts(id, without)).chain(own.into_iter().map(Part::LeftOut));
    let verdict = end::judge(parts);
    let count = |standing: Standing| jobs.iter().filter(|(_, end, _)| end.standing() == standing).count();
    let first = |standings: &[Standing]| {
        let (id, end, _) = jobs.iter().find(|(_, end, _)| standings.contains(&end.standing()))?;
        let reason = end.reason();
        Some(if reason.is_empty() { format!("{id} {}", end.past()) } else { format!("{id}: {reason}") })
    };
    let text = match &verdict {
        Verdict::Failed | Verdict::TimedOut => {
            let bad = [Standing::Failed, Standing::TimedOut];
            format!("{} of {} failed: {}", count(Standing::Failed) + count(Standing::TimedOut), plural(jobs.len(), "jobs"), first(&bad).unwrap_or_default())
        }
        Verdict::Partly(left) => format!("not run completely: {}", end::told(left)),
        Verdict::NotRun | Verdict::Lost | Verdict::Cancelled => format!("not run completely: {}", first(&[Standing::Cancelled, Standing::Lost, Standing::Blocked]).unwrap_or_default()),
        Verdict::Passed { without } => {
            // the files that were asked for did not arrive: the run is not green, and neither is a line of it
            if let Some(why) = document["missing"].as_array().ok_or("it does not say what is missing")?.first() {
                return Ok((Verdict::Lost.mark(), format!("the jobs passed, but {}", why.as_str().unwrap_or("a file is missing"))));
            }
            // and the summary as a whole has to say what its jobs say
            if end::of_run(document)? == Verdict::Cancelled {
                return Ok((Verdict::Cancelled.mark(), "the run was cancelled".to_string()));
            }
            let (unchanged, skipped) = (count(Standing::Unchanged), count(Standing::Skipped));
            let good = count(Standing::Passed) + unchanged;
            let mut text = if good == 0 { "no job is for this event".to_string() } else { plural(good, "passed") };
            if unchanged > 0 {
                text.push_str(&format!(" ({unchanged} unchanged since an earlier run)"));
            }
            if skipped > 0 && good > 0 {
                text.push_str(&format!(", {skipped} not for this event"));
            }
            if !without.is_empty() {
                text.push_str(&format!(", without: {}", end::told(without)));
            }
            text
        }
    };
    Ok((verdict.mark(), text))
}

/// What is to stand beside the commit now, and whether that is the end.
fn wanted(open: &Open, line: &Line, seen: &Seen) -> (Mark, String, bool) {
    let run = match &open.story {
        Story::Waits(who) => return (Mark::Pending, format!("waits for approval: pull requests by {who} do not run here"), true),
        Story::Stopped(run, why) => return (Mark::Error, format!("run {run}: {why}"), true),
        Story::Unread(why) => return (Verdict::NotRun.mark(), format!("not run: {why}"), true),
        Story::Run(run) => run,
    };
    if line.file.is_empty() {
        return (Mark::Error, format!("run {run}: this commit has no such workflow"), true);
    }
    let (mark, text) = match seen {
        Seen::Going => return (Mark::Pending, format!("run {run} goes on"), false),
        Seen::Gone => (Verdict::Lost.mark(), "its files are gone, so nothing is known of it".to_string()),
        Seen::Done(document) => verdict(document, &line.file),
        Seen::Cancelled => (Verdict::Cancelled.mark(), "it was cancelled".to_string()),
        Seen::Lost(away) => (Verdict::Lost.mark(), format!("it was lost: azci or the machine ended before it{}", away.text())),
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
    /// Gives the lines of a story their names: the one that the ref had for the workflow before, else the plain one when no other ref of the
    /// commit has it. A pull request that waits takes no name from a run, and gives its own to one.
    fn name_lines(&mut self, open: &mut Open) {
        let waits = matches!(open.story, Story::Waits(_));
        let mut lines = Vec::new();
        for mut line in std::mem::take(&mut open.lines) {
            if line.file.is_empty() && line.sent.is_some() {
                // the end of a line that an earlier story has told
                lines.push(line);
                continue;
            }
            let own = self.names.iter().position(|name| name.sha == open.sha && name.reference == open.reference && name.plain == line.context);
            if let Some(at) = own {
                if waits && !self.names[at].waits {
                    continue;
                }
                self.names[at].waits = waits;
                line.context = self.names[at].given.clone();
                lines.push(line);
                continue;
            }
            let plain = line.context.clone();
            let taken = |names: &[Name], context: &str| names.iter().position(|name| name.sha == open.sha && name.given == context);
            if let Some(at) = taken(&self.names, &plain) {
                if waits {
                    continue;
                }
                if self.names[at].waits {
                    let other = self.names.remove(at);
                    for there in self.open.iter_mut().filter(|there| there.sha == other.sha && there.reference == other.reference) {
                        there.lines.retain(|line| line.context != other.given);
                    }
                } else {
                    let with = context_with(&plain, &open.reference);
                    line.context = (1..).map(|n| if n == 1 { with.clone() } else { format!("{with} #{n}") }).find(|name| taken(&self.names, name).is_none()).unwrap_or(with);
                }
            }
            if self.names.len() >= MOST_NAMES {
                self.names.remove(0);
            }
            self.names.push(Name { sha: open.sha.clone(), reference: open.reference.clone(), plain, given: line.context.clone(), waits });
            lines.push(line);
        }
        if !waits {
            // what waited under this ref and is no workflow of the commit is ended
            for name in self.names.iter_mut().filter(|name| name.waits && name.sha == open.sha && name.reference == open.reference) {
                name.waits = false;
                if !lines.iter().any(|line| line.context == name.given) {
                    lines.push(Line { file: String::new(), context: name.given.clone(), sent: None });
                }
            }
        }
        open.lines = lines;
    }

    /// Takes a new story of a commit. It takes the place of an earlier one of the same commit: lines that only the earlier one had are ended.
    pub fn note(&mut self, mut open: Open) {
        if let Some(at) = self.open.iter().position(|there| there.sha == open.sha && there.reference == open.reference) {
            for line in self.open.remove(at).lines {
                let names = &self.names;
                let is = |new: &Line| new.context == line.context || names.iter().any(|name| name.sha == open.sha && name.reference == open.reference && name.plain == new.context && name.given == line.context);
                match open.lines.iter_mut().find(|new| is(new)) {
                    Some(new) => new.sent = line.sent,
                    None if line.sent.is_some() => open.lines.push(Line { file: String::new(), ..line }),
                    None => {}
                }
            }
        }
        self.name_lines(&mut open);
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

    /// Nobody asks for the lines any more. What the server has not seen is let go, and what it was told as pending still gets its end.
    pub fn keep_told(&mut self) {
        for open in &mut self.open {
            open.lines.retain(|line| line.sent.is_some());
            open.commented = true;
        }
        self.open.retain(|open| !open.lines.is_empty());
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
            let before: Vec<String> = open.lines.iter().map(|line| line.context.clone()).collect();
            let told = tell(&mut open, host, around);
            // a name that was given up for one with the machine in it
            for (old, line) in before.iter().zip(&open.lines).filter(|(old, line)| **old != line.context) {
                if let Some(name) = self.names.iter_mut().find(|name| name.sha == open.sha && name.reference == open.reference && name.given == *old) {
                    name.given = line.context.clone();
                }
            }
            match told {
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

    /// One line of text for each story and each name, for the state file of the watcher.
    pub fn to_lines(&self) -> String {
        let names = self.names.iter().map(|name| format!("name\t{}\n", json!({"sha": name.sha, "ref": name.reference, "plain": name.plain, "given": name.given, "waits": name.waits})));
        self.open.iter().map(|open| format!("open\t{}\n", open.to_json())).chain(names).collect()
    }

    /// Reads the line of a name back.
    pub fn read_name(&mut self, text: &str) -> LineRead {
        let value: Value = serde_json::from_str(text).unwrap_or(Value::Null);
        let word = |name: &str| value[name].as_str().map(str::to_string);
        let (Some(sha), Some(reference), Some(plain), Some(given), Some(waits)) = (word("sha"), word("ref"), word("plain"), word("given"), value["waits"].as_bool()) else {
            return LineRead::NotUnderstood;
        };
        if self.names.len() >= MOST_NAMES {
            return LineRead::NoRoom;
        }
        self.names.push(Name { sha, reference, plain, given, waits });
        LineRead::Taken
    }

    /// Reads one of those lines back.
    pub fn read_line(&mut self, text: &str) -> LineRead {
        let Some(open) = serde_json::from_str(text).ok().as_ref().and_then(Open::from_json) else { return LineRead::NotUnderstood };
        if self.open.len() >= MOST_OPEN {
            return LineRead::NoRoom;
        }
        self.open.push(open);
        LineRead::Taken
    }
}

/// Tells every line of one commit. `true` when it is at its end and all of it was taken.
fn tell(open: &mut Open, host: &Host<'_>, around: &Around<'_>) -> Result<bool, Trouble> {
    let run = match &open.story {
        Story::Run(run) | Story::Stopped(run, _) => Some(*run),
        Story::Waits(_) | Story::Unread(_) => None,
    };
    let seen = run.map_or(Seen::Gone, |run| (around.seen)(run));
    let link = run.and_then(|run| (around.link)(run));
    let now: Vec<(Mark, String, bool)> = open.lines.iter().map(|line| wanted(open, line, &seen)).collect();
    // another machine is looked for before the first line and again before a verdict: two that start at the same moment do not see each other
    // at the first look
    let first = open.lines.iter().any(|line| line.sent.is_none());
    let verdict = open.lines.iter().zip(&now).any(|(line, (mark, text, last))| *last && line.sent.as_ref() != Some(&(*mark, text.clone())));
    if run.is_some() && (first || verdict) {
        for back in part_from_others(open, &host.sent(&open.sha)?, around) {
            host.send(&open.sha, &back)?;
        }
    }
    let ended = now.iter().all(|(_, _, last)| *last);
    let mut refused = None;
    for (at, (mark, text, last)) in now.into_iter().enumerate() {
        if open.lines[at].sent.as_ref() == Some(&(mark, text.clone())) {
            continue;
        }
        let status = Status { context: open.lines[at].context.clone(), mark, text: text.clone(), link: link.clone().filter(|_| last) };
        match host.send(&open.sha, &status) {
            Ok(()) => {
                open.lines[at].sent = Some((mark, text));
                open.tries = 0;
            }
            // one line that the server does not take does not keep the others back
            Err(Trouble::Refused(why)) => refused = Some(why),
            Err(trouble) => return Err(trouble),
        }
    }
    if let Some(why) = refused {
        return Err(Trouble::Refused(why));
    }
    if ended && !open.commented {
        if let (Some(number), Some(text)) = (number_of(&open.reference), comment_of(open, &seen)) {
            host.comment(number, &text)?;
        }
        open.commented = true;
    }
    Ok(ended)
}

/// Another machine may watch the same repository. Two runs under one name would hide a failure behind the success that is told last, so a name
/// belongs to the machine whose line stood there first, and the other one tells its lines under its own name. What it has put over a line of
/// the first one in the meantime is set back: those lines are the answer.
fn part_from_others(open: &mut Open, there: &[There], around: &Around<'_>) -> Vec<Status> {
    let mut back = Vec::new();
    for line in &mut open.lines {
        let of_name = || there.iter().filter(|row| row.context == line.context).filter_map(|row| run_in(&row.text).map(|run| (row, (around.ours)(run))));
        if of_name().next().is_none_or(|(_, ours)| ours) {
            continue;
        }
        if of_name().last().is_some_and(|(_, ours)| ours) {
            if let Some((row, _)) = of_name().filter(|(_, ours)| !ours).last() {
                back.push(Status { context: row.context.clone(), mark: row.mark.unwrap_or(Mark::Error), text: row.text.clone(), link: None });
            }
        }
        line.context = crate::textfmt::cut(&format!("{} on {}", line.context, around.machine), LONGEST_CONTEXT + 100);
        line.sent = None;
    }
    back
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
    document["missing"].as_array().is_some_and(Vec::is_empty).then(|| pattern.replace("{run}", &run.to_string()))
}

#[cfg(test)]
#[path = "forge_status_test.rs"]
mod tests;
