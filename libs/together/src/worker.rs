//! The thread that reads and writes the document's folder. A drive may take seconds to answer; the program goes on.

use std::{
    collections::{BTreeMap, VecDeque},
    ops::Bound::{Excluded, Unbounded},
    sync::mpsc::{Receiver, RecvTimeoutError, Sender},
    time::Duration,
};

use azlin_doc_sync::Line;
use azlin_space_kit::{
    documents::{Document, DocumentLine, FrameKeys, Here, Right, State, Writer},
    Answer, Desk, Question,
};
use azul_storage::DriveError;

use crate::limits::{Bucket, PAGE};

/// How long the word "I am here" stands (seconds); it is said again before that.
pub(crate) const HERE_SECS: u64 = 120;
/// The most guests that are remembered.
const GUESTS_MAX: usize = 10_000;

pub(crate) type Change = Box<dyn FnOnce(&mut Document) -> Result<(), DriveError> + Send>;
pub(crate) type Open = Box<dyn FnMut() -> Result<Document, DriveError> + Send>;
/// Says who somebody with an invitation is, before the document is open: from their endpoint to the other one.
pub(crate) type Prove = Box<dyn Fn(&[u8; 32], &[u8; 32]) -> Result<Vec<u8>, DriveError> + Send>;

pub(crate) enum Job {
    /// Reads the lines from `from` on; with `all` the signed lists and the keys first.
    Look { from: u64, all: bool },
    /// Reads who has it open.
    Others,
    Add { known: u64, text: Vec<u8> },
    Snapshots,
    Snapshot(String),
    PutSnapshot(String, Vec<u8>),
    RemoveSnapshot(String),
    Here { me: [u8; 32], word: String },
    Gone([u8; 32]),
    Prove { handle: u64, me: [u8; 32], to: [u8; 32] },
    Check { handle: u64, me: [u8; 32], from: [u8; 32], bytes: Vec<u8> },
    Question { handle: u64, by: Writer, device: [u8; 32], id: u32, bytes: Vec<u8>, now: u64 },
    /// The device the document lies on says that it is not open to this one any more.
    Over,
    /// Something the app does with the rights: a link made or stopped, somebody put out.
    Change(Change),
    Stop,
}

impl Job {
    fn kind(&self) -> String {
        match self {
            Job::Look { from, all } => format!("look {from} {all}"),
            Job::Add { known, .. } => format!("add {known}"),
            Job::Question { bytes, .. } => format!("question {:?}", Question::decode(bytes).map(|(q, from)| (format!("{q:?}").chars().take(24).collect::<String>(), from))),
            Job::Others => "others".into(), Job::Snapshots => "snapshots".into(), Job::Here { .. } => "here".into(), Job::Prove { .. } => "prove".into(), Job::Check { .. } => "check".into(),
            _ => "other".into(),
        }
    }
    /// Whether `other`, which was asked before, need not be done when this is.
    fn is_enough_for(&self, other: &Job) -> bool {
        match (self, other) {
            (Job::Look { from, all }, Job::Look { from: before, all: lists }) => from == before && (*all || !lists),
            (Job::Others, Job::Others) | (Job::Snapshots, Job::Snapshots) | (Job::Here { .. }, Job::Here { .. }) => true,
            _ => false,
        }
    }
}

/// Who may do what now, and what the state of the lists is.
#[derive(Clone, Debug, Default)]
pub(crate) struct Table {
    pub state: Option<State>,
    pub writers: BTreeMap<Writer, ([u8; 16], Right)>,
    /// The names of members, for members.
    pub names: BTreeMap<[u8; 16], String>,
}

pub(crate) enum News {
    Opened { me: Writer, person: [u8; 16] },
    Table(Table),
    Keys(FrameKeys),
    /// `waits`: a line behind them cannot be judged yet.
    Lines { from: u64, lines: Vec<DocumentLine>, more: bool, waits: bool },
    /// A line was added, or not and why.
    Added(Result<u64, String>),
    Snapshots(Vec<String>),
    Snapshot(String, Option<Vec<u8>>),
    Others(Vec<Here>),
    Proof { handle: u64, bytes: Vec<u8> },
    Checked { handle: u64, who: Option<(Writer, [u8; 16], Right)> },
    Answer { handle: u64, id: u32, answer: Answer },
    /// The folder cannot be reached; `None`: it can again.
    Trouble(Option<String>),
}

pub(crate) struct Worker {
    pub jobs: Receiver<Job>,
    pub news: Sender<News>,
    pub open: Open,
    /// The guests that were heard: what they may do is told with the devices of the members.
    pub guests: BTreeMap<Writer, [u8; 16]>,
    pub checks: Bucket,
    /// This device gets nothing of the document any more.
    pub over: bool,
}

fn why(e: &DriveError) -> String {
    e.to_string()
}

impl Worker {
    /// Runs until the program stops it or is gone.
    pub(crate) fn run(mut self) {
        let mut waiting: VecDeque<Job> = VecDeque::new();
        let mut pause = Duration::from_millis(500);
        let doc = loop {
            match (self.open)() {
                Ok(doc) => break doc,
                Err(e) => {
                    let _ = self.news.send(News::Trouble(Some(why(&e))));
                }
            }
            let until = std::time::Instant::now() + pause;
            while let Some(left) = until.checked_duration_since(std::time::Instant::now()) {
                match self.jobs.recv_timeout(left) {
                    Ok(Job::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                    Ok(job) if waiting.len() < 1_000 => waiting.push_back(job),
                    Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                }
            }
            pause = (pause * 2).min(Duration::from_secs(8));
        };
        let _ = self.news.send(News::Trouble(None));
        let _ = self.news.send(News::Opened { me: doc.writer(), person: doc.person() });
        // A guest is in no list of devices: who they are themselves is known from here.
        self.know(doc.writer(), doc.person());
        let mut desk = Desk::new(doc);
        self.tell_table(desk.document(), None);
        let mut trouble = false;
        // The questions of guests wait in a line for each device: whoever asks a lot waits, and nobody else.
        let mut asked: BTreeMap<[u8; 32], VecDeque<Job>> = BTreeMap::new();
        let mut turn = [0u8; 32];
        loop {
            if waiting.is_empty() && asked.is_empty() {
                match self.jobs.recv() {
                    Ok(job) => waiting.push_back(job),
                    Err(_) => return,
                }
            }
            while let Ok(more) = self.jobs.try_recv() {
                waiting.push_back(more);
            }
            for job in std::mem::take(&mut waiting) {
                match job {
                    Job::Question { device, .. } => asked.entry(device).or_default().push_back(job),
                    job => {
                        // Of several looks the last one is enough. (Without a network each takes long to fail, and
                        // what waits behind them would wait for minutes when it is back.)
                        waiting.retain(|other| !job.is_enough_for(other));
                        waiting.push_back(job);
                    }
                }
            }
            // Its own work first, then a question of everybody who waits, one after the other.
            if waiting.iter().any(|j| matches!(j, Job::Stop)) {
                // The document is closed: what was asked for is done, a link that was stopped before all. Nobody waits
                // for what would have been read.
                waiting.retain(|j| matches!(j, Job::Change(_) | Job::Add { .. } | Job::PutSnapshot(..) | Job::Gone(_) | Job::Stop));
                asked.clear();
            }
            // Of its own, who is there comes first: others wait for the answer.
            // (But for a change of the rights: a link that is to end lets nobody in any more.)
            let is_urgent = |j: &Job| matches!(j, Job::Prove { .. } | Job::Check { .. });
            let first = waiting.iter().position(|j| matches!(j, Job::Change(_))).or_else(|| waiting.iter().position(is_urgent)).unwrap_or(0);
            let mut now: Vec<Job> = waiting.remove(first).into_iter().collect();
            for _ in 0..asked.len().min(8) {
                let next = asked.range((Excluded(turn), Unbounded)).next().or_else(|| asked.iter().next()).map(|(d, _)| *d);
                let Some(device) = next else { break };
                turn = device;
                if let Some(line) = asked.get_mut(&device) {
                    now.extend(line.pop_front());
                    if line.is_empty() {
                        asked.remove(&device);
                    }
                }
            }
            for job in now {
                if matches!(job, Job::Stop) {
                    // (Everything that was asked for before was done: they are done in order.)
                    return;
                }
                let before = self.said(desk.document());
                let is_look = matches!(job, Job::Look { .. });
                let is_question = matches!(job, Job::Question { .. });
                let trace = std::env::var_os("TOGETHER_TRACE").map(|_| (job.kind(), std::time::Instant::now()));
                let done = self.do_job(&mut desk, job);
                if let Some((kind, at)) = trace {
                    eprintln!("TRACE {} {kind} {} ms {:?} waiting {} asked {}", crate::together::wall_ms(), at.elapsed().as_millis(), done.as_ref().err().map(why), waiting.len(), asked.values().map(VecDeque::len).sum::<usize>());
                }
                if is_look {
                    // Nothing is given to this device any more: the link is over, or the person was put out.
                    // (That it cannot be reached says nothing about it.)
                    match &done {
                        Ok(()) => self.over = false,
                        Err(DriveError::Denied { .. }) => self.over = true,
                        Err(_) => {}
                    }
                }
                self.tell_table(desk.document(), Some(before));
                if is_question {
                    continue;
                }
                let failed = done.is_err();
                if failed || trouble {
                    let _ = self.news.send(News::Trouble(done.err().map(|e| why(&e))));
                }
                trouble = failed;
            }
        }
    }

    /// What the last table was made of.
    fn said(&self, doc: &Document) -> (State, u32, usize, bool) {
        (doc.state(), doc.newest_key(), self.guests.len(), self.over)
    }

    /// Tells who may do what, when that is not what was told.
    fn tell_table(&self, doc: &Document, before: Option<(State, u32, usize, bool)>) {
        let now = self.said(doc);
        if before.is_none_or(|b| b.1 != now.1) {
            let _ = self.news.send(News::Keys(doc.frame_keys()));
        }
        if before.is_none_or(|b| b != now) {
            let mut writers: BTreeMap<Writer, ([u8; 16], Right)> = BTreeMap::new();
            let mut names = BTreeMap::new();
            for (by, person, right) in doc.devices() {
                if let Some(name) = doc.name_of(&by) {
                    names.insert(person, name);
                }
                writers.insert(by, (person, right));
            }
            for (by, person) in &self.guests {
                if let Some(right) = doc.right_now(by) {
                    writers.insert(*by, (*person, right));
                }
            }
            if self.over {
                writers.remove(&doc.writer());
            }
            let _ = self.news.send(News::Table(Table { state: Some(doc.state()), writers, names }));
        }
    }

    fn know(&mut self, by: Writer, person: [u8; 16]) {
        if matches!(by, Writer::Link { .. }) && self.guests.len() < GUESTS_MAX {
            self.guests.insert(by, person);
        }
    }

    fn do_job(&mut self, desk: &mut Desk, job: Job) -> Result<(), DriveError> {
        let doc = desk.document();
        match job {
            Job::Look { from, all } => {
                if all {
                    doc.refresh()?;
                }
                let lines = doc.read(from, PAGE)?;
                for said in lines.iter().filter_map(|l| l.said.as_ref()) {
                    self.know(said.by, said.person);
                }
                // Who may do what comes before the lines that name it.
                self.tell_table(desk.document(), None);
                let (more, waits) = (lines.len() >= PAGE, desk.document().is_cut_short());
                let _ = self.news.send(News::Lines { from, lines, more, waits });
            }
            Job::Others => {
                // (Its own word is among them; the program knows its own place.)
                let others = doc.here(&[0; 32])?;
                let _ = self.news.send(News::Others(others));
            }
            Job::Add { known, text } => {
                let added = doc.add(known, &text);
                let said = added.as_ref().map(|n| *n).map_err(why);
                let _ = self.news.send(News::Added(said));
                added?;
            }
            Job::Snapshots => {
                let names = doc.snapshots()?;
                let _ = self.news.send(News::Snapshots(names));
            }
            Job::Snapshot(name) => {
                let bytes = doc.snapshot(&name)?;
                let _ = self.news.send(News::Snapshot(name, bytes));
            }
            Job::PutSnapshot(name, bytes) => doc.put_snapshot(&name, &bytes)?,
            Job::RemoveSnapshot(name) => doc.remove_snapshot(&name)?,
            Job::Here { me, word } => doc.say_here(&me, &word, HERE_SECS)?,
            Job::Gone(me) => doc.say_gone(&me)?,
            Job::Prove { handle, me, to } => {
                let bytes = doc.prove(&me, &to)?;
                let _ = self.news.send(News::Proof { handle, bytes });
            }
            Job::Check { handle, me, from, bytes } => {
                let mut who = doc.check_proof(&bytes, &from, &me);
                // Somebody new may be in the list since it was read; a stranger does not make us read all the time.
                if who.is_none() && self.checks.take(1.0, crate::together::wall_ms()) {
                    doc.refresh()?;
                    who = doc.check_proof(&bytes, &from, &me);
                }
                if let Some((by, person, _)) = who {
                    self.know(by, person);
                }
                self.tell_table(desk.document(), None);
                let _ = self.news.send(News::Checked { handle, who });
            }
            Job::Question { handle, by, device, id, bytes, now } => {
                let answer = match Question::decode(&bytes) {
                    Some((question, from)) => desk.answer(&by, &device, &question, from, now),
                    None => Answer::Refused,
                };
                let _ = self.news.send(News::Answer { handle, id, answer });
            }
            Job::Change(change) => {
                let before = doc.state();
                change(doc)?;
                doc.refresh()?;
                // Whoever is put out hears nothing more from here on, however long the rest takes.
                self.tell_table(desk.document(), None);
                let doc = desk.document();
                if doc.state() != before {
                    // From this line on nobody writes with the rights of before.
                    doc.add(0, &Line::Changes(Vec::new()).encode())?;
                }
            }
            Job::Over => self.over = true,
            Job::Stop => {}
        }
        Ok(())
    }
}
