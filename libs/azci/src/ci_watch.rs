//! `azci run ci:push --on-push [--remote origin] [--every S]`: a new commit on the remote is run as it arrives.
//!
//! The watcher asks the remote for its branches and tags (`ci:push`) or its pull requests (`ci:pr`) with `git ls-remote`, a call over the git
//! transport. A ref that has a new commit gets a run of `azci run` for that commit, and the run is told the ref in full (`--as refs/heads/main`):
//! a workflow that is meant for one branch starts for that branch only. When no workflow of the commit is for the ref, no run starts. The run that
//! still goes for the commit that the ref
//! held is stopped first. At most [`MOST_RUNS_GOING`] runs go at once: a ref that is new while they go waits, stays unseen and is taken
//! at a later look. A pull request runs when its author and the owner of its head repository are the owner of the repository, the account
//! that `gh` is logged in with, or an account that `--accept ACCOUNTS` adds; `--accept any` runs the pull requests of every account.
//! Accounts are compared by the id that GitHub gives them: a login that is registered again after a rename or a transfer is another
//! account with another id. The watcher asks `gh` once for the author of a head that is new, keeps the answer with the head, and asks
//! at most [`MOST_AUTHOR_ASKS`] times in one look; a failed question is followed by a pause of 1, 2, 4 ... looks. The first
//! look only notes what is there: the commits that exist when the watch starts stay unrun. A look is the first one only when there is no state
//! file. One that cannot be read, or that is damaged, is kept under another name, and each branch and pull request that it does not show as seen
//! runs. A tag that it does not show is named and not run: the run of an old tag could publish an old release again.
//!
//! `azci run ci:push --on-push` installs a user service for itself (a systemd unit, a launchd agent or a scheduled task) and says so in one line;
//! the service runs the hidden `__ci-watch`. `--once` looks once and starts the runs that are due, and `--remove` takes the service
//! away.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

use azlin_secrets::Zeroizing;
use serde_json::{json, Value};

use crate::{
    azci_approve::{Added, CommitStatus},
    ci_files,
    ci_hook_in::{self, Bell},
    ci_ref::{self, RunRef},
    ci_run::{self, WentAway},
    forge_source::{number_of, Door, Gh, Host, Kind, Place, Pull, Rest, Trouble},
    forge_status::{self, Around, Book, LineRead, Open, Story},
    git::Repository,
    job::{Code, Store},
    own_end::Refused,
    process_id::{self, Note},
    service::{self, Manager, Unit},
    tag_wait,
    textfmt::id8,
};

pub const DEFAULT_EVERY_S: u64 = 60;
const LEAST_EVERY_S: u64 = 10;
const MOST_EVERY_S: u64 = 86_400;
/// The most branches or pull requests of a remote that are followed, and the most tags.
const MOST_REFS: usize = 2000;
const MOST_TAGS: usize = 10_000;
/// The most runs of the watcher that go at the same time.
pub const MOST_RUNS_GOING: usize = 2;
/// The most questions for the author of a pull request that one look asks `gh`.
pub const MOST_AUTHOR_ASKS: usize = 10;
/// The most workflow files of a commit that are looked at.
const MOST_FILES: usize = 500;
/// The most accounts that `--accept` names.
pub const MOST_ACCOUNTS: usize = 50;
/// The longest pause after a failed question of `gh`, in looks.
const MOST_ASK_PAUSE: u64 = 64;
/// The most tags that wait and are said in full in the log; `azci check` lists all.
const MOST_SAID: usize = 5;
/// The most damaged state files of one moment that are kept.
const MOST_DAMAGED: usize = 20;
/// How long one call of `git` or `gh` may take, and how long it has to end after the first signal.
const CALL_LIMIT: Duration = Duration::from_secs(30);
/// The name of the program in a message.
// git: the word in a message and no program
static GIT: &str = "git";
const CALL_GRACE: Duration = Duration::from_secs(5);
/// How long a run that another watcher process started counts as going while its pid file is absent.
const START_GRACE_S: u64 = 60;

/// An account on GitHub: the id that stays when the account is renamed, and the login that shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub id: String,
    pub login: String,
}

/// Who opened a pull request, and who owns the repository of its head.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Author {
    pub who: Account,
    pub head: Account,
}

/// The run that was started for a ref, and the commit it was started for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Active {
    pub sha: String,
    pub run: Code,
}

/// What the watcher knows from the last look.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// The refs and their commits at the last look. `None` before the first look.
    pub seen: Option<BTreeMap<String, String>>,
    pub active: BTreeMap<String, Active>,
    /// The account that opened each pull request, with the head it was asked for: a head is asked once.
    pub authors: BTreeMap<String, (String, Author)>,
    /// The heads that the policy refused. They are looked at again with the answer that is kept, so that a changed policy runs them.
    pub refused: BTreeMap<String, String>,
    /// The number of looks, the look that asks `gh` again after a failed question, and the pause that the last failure gave, in looks.
    pub looks: u64,
    pub ask_from: u64,
    pub ask_pause: u64,
    pub tags: Tags,
    /// The tags that may be new or old after the state file was damaged. They wait until a person has decided, see [`crate::tag_wait`].
    pub waiting: tag_wait::Waiting,
    /// Why the decisions about them could not be read, as it was said last. It is not kept over a restart.
    pub said_of_decisions: String,
    /// How often the branches of a pull request were asked for without an answer. It is not kept over a restart.
    pub unsaid: BTreeMap<String, u32>,
    /// The commits whose run ended without a result and that ran once more for it.
    pub again: BTreeMap<String, String>,
    /// The commit of each ref that was last said to wait. It is not kept over a restart.
    pub told: BTreeMap<String, String>,
    /// The runs whose state could not be read, for example because `run.pid` is damaged, and that were reported once. A restart of the watcher
    /// reports them again.
    pub doubted: BTreeSet<Code>,
    /// What the server is still to be told of the commits.
    pub book: Book,
    /// Whether it is told of the runs that start now, and how; asked at each look and not kept.
    pub telling: Option<Telling>,
}

/// What the state knows of the tags of the remote.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tags {
    /// They were never looked at: the next look notes them and starts no run.
    #[default]
    NotNoted,
    /// A tag that is not among the refs that were seen is new.
    Noted,
    /// The state file was damaged: a tag that it does not show may be new or old.
    InDoubt,
}

/// What the state file says when the watcher starts.
#[derive(Debug, PartialEq, Eq)]
#[must_use]
pub enum Loaded {
    /// There is no such file: the first look.
    First,
    Known(State),
    /// Not all of the file can be believed. The state holds what it still shows, and what it does not show counts as not seen.
    Damaged { state: State, why: Damage, kept: Kept },
}

/// What is wrong with a state file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Damage {
    /// The system does not give its text, and why.
    NotRead(String),
    /// It does not begin as a state file of this azci.
    NoHead,
    /// Its last line is missing.
    CutOff,
    /// The first line that is not understood, counted from 1.
    Line(usize),
}

impl Damage {
    fn text(&self) -> String {
        match self {
            Damage::NotRead(why) => format!("it cannot be read ({why})"),
            Damage::NoHead => "it does not begin as a state file of this azci".to_string(),
            Damage::CutOff => "its end is missing".to_string(),
            Damage::Line(number) => format!("line {number} is not understood"),
        }
    }
}

/// Whether the damaged file stays for a person to look at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kept {
    As(PathBuf),
    /// It could not be kept, and why.
    Not(String),
}

impl Loaded {
    /// The state to go on with, and the line that says what was wrong.
    pub fn state(self, file: &Path) -> (State, Option<String>) {
        match self {
            Loaded::First => (State::default(), None),
            Loaded::Known(state) => (state, None),
            Loaded::Damaged { state, why, kept } => {
                let kept = match kept {
                    Kept::As(path) => format!("it is kept as {}", path.display()),
                    Kept::Not(why) => format!("it could not be kept ({why})"),
                };
                let shown = state.seen.as_ref().map_or(0, BTreeMap::len);
                let line = format!("{}: {}; {kept}. It still shows {} as seen; every other branch and pull request runs now", file.display(), why.text(), counted(shown, "ref", "refs"));
                (state, Some(line))
            }
        }
    }
}

/// The first and the last line of a state file.
const HEAD: &str = "azci-watch 2";
const END: &str = "end";

/// How a server is told of the runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Telling {
    /// `--comment`: a run of a pull request that is not green leaves a comment.
    pub comment: bool,
}

/// So many failed questions for the branches of a pull request, and it runs without the workflows that ask for them.
const MOST_UNSAID: u32 = 3;

impl State {
    /// How the server is told from this look on, or that nobody asks for it.
    fn tells(&mut self, telling: Option<Telling>) {
        if telling.is_none() {
            self.book.keep_told();
        }
        self.telling = telling;
    }

    pub fn to_text(&self) -> String {
        let mut out = format!("{HEAD}\n");
        if let Some(seen) = &self.seen {
            out.push_str("looked\n");
            out.push_str(match self.tags {
                Tags::NotNoted => "",
                Tags::Noted => "tags\n",
                Tags::InDoubt => "tags\tin doubt\n",
            });
            // a tag that waits has a line of its own: when that line is lost, the tag is in doubt again and does not count as seen
            for (name, sha) in seen.iter().filter(|(name, sha)| self.waiting.get(*name).is_none_or(|tag| tag.commit != **sha)) {
                out.push_str(&format!("seen\t{name}\t{sha}\n"));
            }
        }
        for (name, tag) in &self.waiting {
            // as JSON: the command may hold a tab or a line break of the options that the person typed
            out.push_str(&format!("waits\t{name}\t{}\t{}\n", tag.commit, json!(tag.command)));
        }
        for (name, active) in &self.active {
            out.push_str(&format!("run\t{name}\t{}\t{}\n", active.sha, active.run));
        }
        for (name, (sha, author)) in &self.authors {
            out.push_str(&format!("author\t{name}\t{sha}\t{}\t{}\t{}\t{}\n", author.who.id, author.who.login, author.head.id, author.head.login));
        }
        for (name, sha) in &self.again {
            out.push_str(&format!("again\t{name}\t{sha}\n"));
        }
        for (name, sha) in &self.refused {
            out.push_str(&format!("refused\t{name}\t{sha}\n"));
        }
        out.push_str(&format!("asks\t{}\t{}\t{}\n", self.looks, self.ask_from, self.ask_pause));
        out.push_str(&self.book.to_lines());
        out.push_str(END);
        out.push('\n');
        out
    }

    /// The state that the text shows, and what is wrong with the text.
    fn parse(text: &str) -> (State, Result<(), Damage>) {
        let mut state = State::default();
        let mut wrong = None;
        let lines: Vec<&str> = text.lines().collect();
        let body = match lines.split_first() {
            Some((&HEAD, body)) => body,
            _ => return (state, Err(Damage::NoHead)),
        };
        // the `end` counts only with its line break: a file that was cut off inside of a longer last line does not have it
        let (body, whole) = match body.split_last() {
            Some((&END, body)) if text.ends_with('\n') => (body, true),
            _ => (body, false),
        };
        for (at, line) in body.iter().enumerate() {
            if state.take(line) == LineRead::NotUnderstood && wrong.is_none() {
                // the head is line 1
                wrong = Some(Damage::Line(at + 2));
            }
        }
        if !whole {
            wrong = Some(Damage::CutOff);
        }
        (state, wrong.map_or(Ok(()), Err))
    }

    fn take(&mut self, line: &str) -> LineRead {
        let fine = |name: &str, sha: &str| ref_name_is_fine(name) && sha_is_fine(sha);
        let room = |held: usize| if held < MOST_REFS { LineRead::Taken } else { LineRead::NoRoom };
        let parts: Vec<&str> = line.split('\t').collect();
        match parts.as_slice() {
            ["looked"] => self.seen = Some(BTreeMap::new()),
            ["tags"] => self.tags = Tags::Noted,
            ["tags", "in doubt"] => self.tags = Tags::InDoubt,
            ["open", open] => return self.book.read_line(open),
            ["name", name] => return self.book.read_name(name),
            ["seen", name, sha] if fine(name, sha) => {
                self.seen.get_or_insert_with(BTreeMap::new).insert((*name).to_string(), (*sha).to_string());
            }
            ["waits", name, sha, command] if fine(name, sha) && name.starts_with(tag_wait::TAGS) => {
                let Ok(command) = serde_json::from_str::<String>(command) else { return LineRead::NotUnderstood };
                self.seen.get_or_insert_with(BTreeMap::new).insert((*name).to_string(), (*sha).to_string());
                self.waiting.insert((*name).to_string(), tag_wait::Tag { commit: (*sha).to_string(), command });
            }
            ["run", name, sha, run] if fine(name, sha) => {
                let Some(run) = Code::parse(run) else { return LineRead::NotUnderstood };
                self.active.insert((*name).to_string(), Active { sha: (*sha).to_string(), run });
            }
            ["author", name, sha, who_id, who_login, head_id, head_login] if fine(name, sha) => {
                if room(self.authors.len()) == LineRead::NoRoom {
                    return LineRead::NoRoom;
                }
                let account = |id: &&str, login: &&str| Account { id: (*id).to_string(), login: (*login).to_string() };
                let author = Author { who: account(who_id, who_login), head: account(head_id, head_login) };
                self.authors.insert((*name).to_string(), ((*sha).to_string(), author));
            }
            ["refused", name, sha] if fine(name, sha) => {
                if room(self.refused.len()) == LineRead::NoRoom {
                    return LineRead::NoRoom;
                }
                self.refused.insert((*name).to_string(), (*sha).to_string());
            }
            ["again", name, sha] if fine(name, sha) => {
                if room(self.again.len()) == LineRead::NoRoom {
                    return LineRead::NoRoom;
                }
                self.again.insert((*name).to_string(), (*sha).to_string());
            }
            ["asks", looks, from, pause] => {
                let (Ok(looks), Ok(from), Ok(pause)) = (looks.parse(), from.parse(), pause.parse()) else { return LineRead::NotUnderstood };
                (self.looks, self.ask_from, self.ask_pause) = (looks, from, pause);
            }
            _ => return LineRead::NotUnderstood,
        }
        LineRead::Taken
    }

    /// What a damaged file still proves. A branch that it shows with the commit that the remote has now was seen. The rest is asked anew: the
    /// accounts, because they decide whose code runs, and the pull requests, because one that was refused is shown as seen too.
    fn proved(mut self) -> State {
        let mut seen = self.seen.take().unwrap_or_default();
        seen.retain(|name, _| number_of(name).is_none());
        State { seen: Some(seen), tags: Tags::InDoubt, waiting: self.waiting, active: self.active, again: self.again, book: self.book, ..State::default() }
    }

    /// Reads the state file. Only a file that is not there is a first look.
    pub fn load(file: &Path) -> Loaded {
        let bytes = match fs::read(file) {
            Ok(bytes) => bytes,
            // a link whose target is missing counts as an unreadable file: somebody put it there
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && fs::symlink_metadata(file).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) => return Loaded::First,
            Err(e) => return Loaded::Damaged { state: State::default().proved(), why: Damage::NotRead(e.to_string()), kept: keep(file) },
        };
        // bytes that are no text become a character that no name and no commit has: their line is not understood
        match State::parse(&String::from_utf8_lossy(&bytes)) {
            (state, Ok(())) => Loaded::Known(state),
            (state, Err(why)) => Loaded::Damaged { state: state.proved(), why, kept: keep(file) },
        }
    }

    pub fn save(&self, file: &Path) -> Result<(), String> {
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        }
        crate::fsio::write_whole(file, self.to_text())
    }
}

/// Gives a damaged state file a second name, made of the time of its last change: a watcher that starts again finds the same one. The file stays
/// in its place until the next state is saved over it, so that a watcher that ends before that does not find a first look.
fn keep(file: &Path) -> Kept {
    let changed = fs::symlink_metadata(file).and_then(|m| m.modified()).ok().and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |at| at.as_nanos());
    for n in 0..MOST_DAMAGED {
        let mut name = file.file_name().unwrap_or_default().to_os_string();
        name.push(format!(".damaged-{changed}{}", if n == 0 { String::new() } else { format!("-{n}") }));
        let kept = file.with_file_name(name);
        // a second name needs no right to read the file; a disk without second names gets a copy
        match fs::hard_link(file, &kept) {
            Ok(()) => return Kept::As(kept),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => match (fs::read(file), fs::read(&kept)) {
                (Ok(now), Ok(then)) if now != then => {}
                (Ok(_) | Err(_), Ok(_) | Err(_)) => return Kept::As(kept),
            },
            Err(_) => match fs::copy(file, &kept) {
                Ok(_) => return Kept::As(kept),
                Err(why) => return Kept::Not(why.to_string()),
            },
        }
    }
    Kept::Not(format!("{MOST_DAMAGED} others were kept already"))
}

fn sha_is_fine(sha: &str) -> bool {
    (40..=64).contains(&sha.len()) && sha.chars().all(|c| c.is_ascii_hexdigit())
}

/// The refs and commits of the answer of `git ls-remote`, for the refs that match the patterns (`refs/heads/` and `refs/tags/`, or the pull
/// requests `refs/pull/N/head`), and the number of refs that the caps of [`MOST_REFS`] and [`MOST_TAGS`] left out. A signed tag counts with the
/// commit that it names.
pub fn parse_refs_counted(answer: &str, pull_requests: bool) -> (BTreeMap<String, String>, usize) {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    let (mut dropped, mut tags) = (0, 0);
    for line in answer.lines() {
        let Some((sha, name)) = line.split_once('\t') else { continue };
        let fine_sha = sha_is_fine(sha);
        // `refs/tags/v1^{}` comes behind `refs/tags/v1` and has the commit
        if let Some(tag) = name.strip_suffix("^{}") {
            if let Some(there) = out.get_mut(tag).filter(|_| fine_sha) {
                *there = sha.to_string();
            }
            continue;
        }
        let tag = !pull_requests && name.starts_with("refs/tags/") && name.len() > "refs/tags/".len();
        let wanted = if pull_requests {
            number_of(name).is_some()
        } else {
            tag || name.starts_with("refs/heads/") && name.len() > "refs/heads/".len()
        };
        if fine_sha && wanted && ref_name_is_fine(name) {
            let room = if tag { tags < MOST_TAGS } else { out.len() - tags < MOST_REFS };
            if room {
                out.insert(name.to_string(), sha.to_string());
                tags += usize::from(tag);
            } else {
                dropped += 1;
            }
        }
    }
    (out, dropped)
}

/// Whether a ref name follows the rules of `git check-ref-format`: printable characters other than space, `~`, `^`, `:`, `?`, `*`, `[`,
/// backslash and U+FFFD (the character that stands for bytes of invalid UTF-8); the sequences `..`, `@{` and `//` stay out; every
/// component starts with a character other than a dot and ends with something other than `.lock`; the name ends in a character other
/// than a dot or a slash.
pub fn ref_name_is_fine(name: &str) -> bool {
    if name.is_empty() || name == "@" || name.chars().any(|c| c.is_control() || c == ' ' || c == '\u{FFFD}' || "~^:?*[\\".contains(c)) {
        return false;
    }
    if name.contains("..") || name.contains("@{") || name.contains("//") || name.ends_with('/') || name.ends_with('.') {
        return false;
    }
    name.split('/').all(|part| !part.starts_with('.') && !part.ends_with(".lock"))
}

/// What the workflow files of a commit come to for one event and ref.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Files {
    /// Those that it starts, each with the name of the workflow.
    pub started: Vec<(String, String)>,
    /// Those of which nobody knows here whether they are started, in the same way: the run leaves them out and says so.
    pub open: Vec<(String, String)>,
    /// For each one that a filter keeps out, the line that says why.
    pub kept_out: Vec<String>,
}

/// What is asked of git.
pub trait Git {
    /// The answer of `git ls-remote` for the branches and tags or the pull requests of the remote.
    fn ls_remote(&self, remote: &str, pull_requests: bool) -> Result<String, String>;
    /// Brings the commit of the ref to a ref of this repository that only the watcher uses, and says which commit it is.
    fn fetch(&self, remote: &str, reference: &str) -> Result<String, String>;
    /// Removes the ref of the watcher that `fetch` made for the ref, once the remote has dropped it.
    fn forget(&self, reference: &str) -> Result<(), String>;
    /// The account that opened the pull request of a ref `refs/pull/N/head`, and the owner of its head repository.
    fn author(&self, remote: &str, reference: &str) -> Result<Author, String>;
    /// The branch that the pull request of a ref goes into, and the one it comes from. `None`: this server cannot be asked. An error is a
    /// question that failed: it is asked again.
    fn branches(&self, _remote: &str, _reference: &str) -> Result<Option<(String, String)>, String> {
        Ok(None)
    }
    /// The workflow files of a fetched commit that the event starts for the ref. `None`: not looked at, the run finds out.
    fn workflows(&self, _sha: &str, _event: &str, _at: &RunRef) -> Result<Option<Files>, String> {
        Ok(None)
    }
    /// What the server says of the pull request of a ref at this head, as the payload of an event has it.
    fn event(&self, _remote: &str, _reference: &str, _sha: &str) -> Option<Value> {
        None
    }
    /// The account that owns the repository of the remote, as GitHub says it.
    fn owner(&self, remote: &str) -> Result<Account, String>;
    /// The account that `gh` is logged in with.
    fn login(&self) -> Result<Account, String>;
    /// The account of a login that `--accept` names.
    fn account(&self, login: &str) -> Result<Account, String>;
}

/// What starts and stops the runs.
pub trait Runs {
    /// Starts `azci run ci:EVENT` for the commit as what its ref says; the code of the run.
    fn start(&self, word: &str, sha: &str, at: &RunRef) -> Result<Code, String>;
    /// The payload of the event for the run that is started next.
    fn give_event(&self, _event: Option<Value>) {}
    /// Whether the run is still going.
    fn going(&self, run: Code) -> Going;
    /// Stops the run and the jobs it started.
    fn stop(&self, run: Code);
    /// How the run ended, once it does not go any more.
    fn ending(&self, _run: Code) -> Ending {
        Ending::Told
    }
}

/// Whether a run is still going.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Going {
    Yes,
    No,
    /// Nobody can say it, and why.
    NotKnown(String),
}

impl Going {
    /// Whether the run keeps its branch and its place among [`MOST_RUNS_GOING`]. One that may go keeps them: a second run beside it would be worse
    /// than a commit that waits, and a line says that it does.
    fn holds_its_place(&self) -> bool {
        match self {
            Going::Yes | Going::NotKnown(_) => true,
            Going::No => false,
        }
    }
}

/// How a run ended.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Ending {
    /// It has a summary, or somebody stopped it.
    Told,
    /// Its process ended before it wrote a summary.
    Died(WentAway),
}

pub struct Watch<'a> {
    pub remote: String,
    pub word: String,
    pub git: &'a dyn Git,
    pub runs: &'a dyn Runs,
    pub accept: &'a Accepted,
    /// `--let-finish`
    pub let_finish: bool,
    /// `--only`: the names of the branches that are followed, as patterns; none are all branches and tags.
    pub only: &'a [String],
    /// `--file`: the names of the workflow files that this watcher runs; none are all.
    pub files: &'a [String],
    /// The words that every run of this watcher gets, for example `--native`.
    pub extra: &'a [String],
}

/// An account that runs: compared by its id when GitHub gave one, by its login otherwise (an app has an id of another kind than a user).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pinned {
    pub login: String,
    pub id: Option<String>,
}

impl Pinned {
    fn matches(&self, account: &Account) -> bool {
        match &self.id {
            Some(id) => *id == account.id,
            None => app_form(&self.login) == app_form(&account.login),
        }
    }
}

/// Whose pull requests run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Accepted {
    /// `--accept any`: the pull requests of every account run.
    pub any: bool,
    /// The accounts that run otherwise: the owner of the repository, the login of `gh` and the accounts of `--accept`.
    pub accounts: Vec<Pinned>,
    /// True while GitHub has yet to name the owner, the login of `gh` or an account of `--accept`: the watcher asks again at each look.
    pub incomplete: bool,
}

impl Accepted {
    /// Whether the pull request of this author runs: its author and the owner of its head repository are accepted.
    pub fn allows(&self, author: &Author) -> bool {
        self.any || (self.accounts.iter().any(|a| a.matches(&author.who)) && self.accounts.iter().any(|a| a.matches(&author.head)))
    }

    /// The logins, for the lines.
    pub fn names(&self) -> String {
        self.accounts.iter().map(|a| a.login.clone()).collect::<Vec<_>>().join(", ")
    }
}

fn push_account(list: &mut Vec<Pinned>, new: Pinned) {
    let same = |known: &Pinned| match (&known.id, &new.id) {
        (Some(a), Some(b)) => a == b,
        (None, None) => app_form(&known.login) == app_form(&new.login),
        _ => false,
    };
    if !list.iter().any(same) {
        list.push(new);
    }
}

fn pinned(account: &Account) -> Pinned {
    Pinned { login: account.login.clone(), id: Some(account.id.clone()) }
}

/// An app (`dependabot[bot]`, `app/dependabot`) has an id of another kind than a user: it is compared by its login.
fn is_app_login(login: &str) -> bool {
    login.contains('[') || login.contains('/')
}

/// The form of a login that both spellings of an app share: `gh pr view` prints `app/dependabot` and the REST API prints
/// `dependabot[bot]`, and both are the one app. A login with either mark is an app; a person named `dependabot` is another account.
fn app_form(login: &str) -> String {
    let lower = login.to_ascii_lowercase();
    match lower.strip_prefix("app/") {
        Some(name) => format!("{name}[bot]"),
        None => lower,
    }
}

/// When the watcher asks GitHub again for the accounts that it left unnamed: the gap doubles after each answer that is still incomplete, up
/// to `MOST_ASK_PAUSE` looks, so that a mistyped `--accept` name leaves the quota of GitHub alone.
#[derive(Debug, Default)]
pub struct Reask {
    wait: u64,
    gap: u64,
}

impl Reask {
    /// Whether this look asks. A look that skips the ask counts down the wait.
    pub fn due(&mut self) -> bool {
        if self.wait == 0 {
            return true;
        }
        self.wait -= 1;
        false
    }

    /// The answer of an ask: a complete one clears the gap, an incomplete one doubles it.
    pub fn asked(&mut self, incomplete: bool) {
        self.gap = if incomplete { (self.gap * 2).clamp(1, MOST_ASK_PAUSE) } else { 0 };
        self.wait = self.gap;
    }
}

/// The accounts whose pull requests run, and the lines to say when the watcher starts. GitHub names the owner of the repository, the
/// account of `gh` and each account of `--accept`, and the ids are what is compared. An account that GitHub fails to name stays out
/// and is asked again at the next look; the line says which one and why.
pub fn accepted(extra: &[String], any: bool, remote: &str, git: &dyn Git) -> (Accepted, Vec<String>) {
    if any {
        return (Accepted { any: true, accounts: Vec::new(), incomplete: false }, Vec::new());
    }
    let mut lines = Vec::new();
    let mut accounts = Vec::new();
    let mut incomplete = false;
    match git.owner(remote) {
        Ok(account) => push_account(&mut accounts, pinned(&account)),
        Err(why) => {
            incomplete = true;
            lines.push(format!("the owner of {remote} is unknown ({why}): the pull requests of the other accounts run; the owner is asked again at the next look"));
        }
    }
    match git.login() {
        Ok(account) => push_account(&mut accounts, pinned(&account)),
        Err(why) => {
            incomplete = true;
            lines.push(format!("your own account is unknown ({why}): the pull requests of the other accounts run; it is asked again at the next look"));
        }
    }
    let mut by_name = Vec::new();
    for name in extra {
        if is_app_login(name) {
            by_name.push(name.clone());
            push_account(&mut accounts, Pinned { login: name.clone(), id: None });
            continue;
        }
        match git.account(name) {
            Ok(account) => push_account(&mut accounts, pinned(&account)),
            Err(why) => {
                incomplete = true;
                lines.push(format!("the account {name} is unknown ({why}): its pull requests run after GitHub names it, at a later look"));
            }
        }
    }
    if accounts.is_empty() {
        lines.push("the pull requests of every account stay unrun: --accept ACCOUNTS names accounts".to_string());
    } else {
        let accepted = Accepted { any: false, accounts: accounts.clone(), incomplete };
        let by_name = if by_name.is_empty() { String::new() } else { format!("; {} by login", by_name.join(", ")) };
        lines.push(format!("pull requests of {} run here, accounts compared by their id{by_name}", accepted.names()));
    }
    (Accepted { any: false, accounts, incomplete }, lines)
}

/// `1 ref`, `2 refs`.
fn counted(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The first three refs of a list, and how many more there are.
fn named(refs: &[&str]) -> String {
    let shown: Vec<&str> = refs.iter().copied().take(3).collect();
    if refs.len() > shown.len() {
        format!("{} and {} more", shown.join(", "), refs.len() - shown.len())
    } else {
        shown.join(", ")
    }
}

/// One look at the remote. The lines say what was done; the state is what to keep for the next look.
pub fn look(watch: &Watch, state: &mut State) -> Result<Vec<String>, String> {
    let name = ci_files::event_of(&watch.word)?;
    let pull_requests = match name.as_str() {
        "push" => false,
        "pull_request" => true,
        other => return Err(format!("`azci run ci:push --on-push` follows ci:push and ci:pr, not {other}\nNext: azci run ci:{other} runs that event once")),
    };
    let answer = watch.git.ls_remote(&watch.remote, pull_requests).map_err(|why| format!("{}: {why}\nNext: check the remote with `git ls-remote {}`", watch.remote, watch.remote))?;
    let (mut current, dropped) = parse_refs_counted(&answer, pull_requests);
    if !watch.only.is_empty() {
        current.retain(|name, _| name.strip_prefix("refs/heads/").is_some_and(|branch| ci_ref::passes(watch.only, branch)));
    }
    state.looks += 1;
    let mut lines = Vec::new();
    if dropped > 0 {
        lines.push(format!("{} of {} are followed: {} more are left out", current.len(), current.len() + dropped, dropped));
    }
    let tags = current.keys().filter(|name| name.starts_with("refs/tags/")).count();
    if let Some(seen) = state.seen.as_mut().filter(|_| !pull_requests) {
        let open: Vec<(&String, &String)> = current.iter().filter(|(name, sha)| name.starts_with("refs/tags/") && seen.get(*name) != Some(*sha)).collect();
        let notes = match state.tags {
            Tags::NotNoted => true,
            Tags::Noted => false,
            Tags::InDoubt => {
                let new: tag_wait::Waiting = open.iter().map(|(name, sha)| ((*name).clone(), tag_wait::Tag::new(&watch.remote, &watch.word, name, sha, watch.extra))).collect();
                lines.extend(waiting_lines(&new));
                state.waiting.extend(new);
                true
            }
        };
        if notes {
            let open: Vec<(String, String)> = open.into_iter().map(|(name, sha)| (name.clone(), sha.clone())).collect();
            seen.extend(open);
        }
    }
    state.tags = match (pull_requests, watch.only.is_empty(), state.tags) {
        (false, true, _) => Tags::Noted,
        // `--only` leaves the tags out: their doubt stays, and a later watch without `--only` notes the tags that it finds and builds none of them
        (false, false, Tags::InDoubt) => Tags::InDoubt,
        (false, false, Tags::NotNoted | Tags::Noted) | (true, _, _) => Tags::NotNoted,
    };
    if pull_requests && watch.accept.any {
        lines.push("pull requests of every account run here".to_string());
    }
    let Some(before) = state.seen.clone() else {
        let there = if pull_requests { format!("{} pull requests", current.len()) } else { format!("{} and {}", counted(current.len() - tags, "branch", "branches"), counted(tags, "tag", "tags")) };
        lines.push(format!("{}: {there} are there; a new commit on one of them runs {}", watch.remote, watch.word));
        state.seen = Some(current);
        return Ok(lines);
    };
    // a run that ended frees its place, and so does a run that died on the way
    let mut ended: Vec<(String, Active)> = Vec::new();
    for (name, active) in &state.active {
        match watch.runs.going(active.run) {
            Going::Yes => {}
            Going::No => ended.push((name.clone(), active.clone())),
            Going::NotKnown(why) => {
                if state.doubted.insert(active.run) {
                    lines.push(format!("{name}: whether run {} of {} still goes is not known ({why}): it keeps its place, and `azci cancel {}` frees it", active.run, id8(&active.sha), active.run));
                }
            }
        }
    }
    let mut before = before;
    for (reference, active) in ended {
        state.active.remove(&reference);
        let away = match watch.runs.ending(active.run) {
            Ending::Told => continue,
            Ending::Died(away) => away,
        };
        // a run that says nothing about its commit is no result: the commit runs once more, and after that a person has to look. A job that may
        // have begun on another machine never begins a second time by itself, and so its run does not: a person starts it
        let again = match &away {
            WentAway::NoJob => state.again.get(&reference) != Some(&active.sha) && current.contains_key(&reference),
            WentAway::Job { .. } | WentAway::NotKnown(_) => false,
        };
        let next = if again { "it runs once more" } else { "it is not run again" };
        lines.push(format!("{reference}: run {} of {} ended without a result{}: {next}", active.run, id8(&active.sha), away.text()));
        if again {
            state.again.insert(reference.clone(), active.sha.clone());
            before.remove(&reference);
        }
    }
    let mut seen = before.clone();
    let (mut waiting, mut unasked, mut unknown, mut paused): (Vec<&str>, Vec<&str>, Vec<&str>, Vec<&str>) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let (mut asked, mut unknown_why) = (0usize, String::new());
    for (reference, sha) in &current {
        let refused_before = state.refused.get(reference) == Some(sha);
        if before.get(reference) == Some(sha) {
            if !refused_before {
                continue;
            }
            // a refused head is looked at again with the answer that is kept for it: the policy may have changed since
            let cached = state.authors.get(reference).filter(|(head, _)| head == sha).map(|(_, author)| author.clone());
            if cached.is_none_or(|author| !watch.accept.allows(&author)) {
                continue;
            }
        }
        // the ref stays unseen while its run goes: at the look after its end the commit is taken that the ref has then
        if let Some(active) = state.active.get(reference).filter(|active| watch.let_finish && watch.runs.going(active.run).holds_its_place()) {
            if state.told.insert(reference.clone(), sha.clone()).as_ref() != Some(sha) {
                lines.push(format!("{reference}: {} waits until run {} of {} has ended", id8(sha), active.run, id8(&active.sha)));
            }
            continue;
        }
        if let Some(active) = state.active.remove(reference) {
            if watch.runs.going(active.run).holds_its_place() {
                watch.runs.stop(active.run);
                state.book.stopped(active.run, &format!("stopped, {} is newer", id8(sha)));
                lines.push(format!("{reference}: run {} of {} stopped, {} is newer", active.run, id8(&active.sha), id8(sha)));
            }
        }
        // the runs that go are counted at each ref: a run that ended frees its place
        if state.active.values().filter(|active| watch.runs.going(active.run).holds_its_place()).count() >= MOST_RUNS_GOING {
            waiting.push(reference);
            continue;
        }
        if pull_requests && !watch.accept.any {
            // the answer for a head is kept with it: one call of gh for each head
            let known = state.authors.get(reference).filter(|(head, _)| head == sha).map(|(_, author)| author.clone());
            let author = match known {
                Some(author) => author,
                None => {
                    if state.looks < state.ask_from {
                        // a pause that is running goes into its own line; a failure of this look takes the rest of the look with it
                        if unknown.is_empty() {
                            paused.push(reference);
                        } else {
                            unknown.push(reference);
                        }
                        continue;
                    }
                    if asked >= MOST_AUTHOR_ASKS {
                        unasked.push(reference);
                        continue;
                    }
                    asked += 1;
                    match watch.git.author(&watch.remote, reference) {
                        Ok(author) => {
                            state.authors.insert(reference.clone(), (sha.clone(), author.clone()));
                            (state.ask_from, state.ask_pause) = (0, 0);
                            author
                        }
                        Err(why) => {
                            // gh fails to answer: the next questions wait 1, 2, 4 ... looks, and the rest of this look stops asking
                            state.ask_pause = (state.ask_pause * 2).clamp(1, MOST_ASK_PAUSE);
                            state.ask_from = state.looks + state.ask_pause + 1;
                            if unknown.is_empty() {
                                unknown_why = why;
                            }
                            unknown.push(reference);
                            continue;
                        }
                    }
                }
            };
            if !watch.accept.allows(&author) {
                if !refused_before {
                    let (account, why) = if watch.accept.accounts.iter().any(|a| a.matches(&author.who)) {
                        (&author.head, format!("has its head in a repository of {}", author.head.login))
                    } else {
                        (&author.who, format!("is by {}", author.who.login))
                    };
                    let login = &account.login;
                    let mut line = format!("{reference}: {} {why}, who is not one of {}: not run (--accept {login} adds the account)", id8(sha), watch.accept.names());
                    // the ids come from two APIs of GitHub (the REST API for the accounts of the policy, gh for an author): the same login with
                    // another id is a renamed or squatted account, or one account under two spellings of its id, and in both cases it stays unrun
                    if let Some(known) = watch.accept.accounts.iter().find(|a| a.login.eq_ignore_ascii_case(login) && a.id.as_ref().is_some_and(|id| *id != account.id)) {
                        line.push_str(&format!(
                            "; the login is the one of an accepted account and the id differs ({} accepted, {} from gh for this pull request): a mismatch of the ids leaves the own pull requests unrun",
                            known.id.as_deref().unwrap_or_default(),
                            account.id
                        ));
                    }
                    lines.push(line);
                    // the commit of a stranger is not fetched: the workflows are the ones that this repository has
                    let branches = watch.git.branches(&watch.remote, reference).ok().flatten();
                    let at = ref_of(reference, branches, before.contains_key(reference)).ok();
                    let files = at.and_then(|(at, _)| watch.git.workflows("HEAD", &name, &at).ok().flatten()).map(|files| files.started).filter(|files| !files.is_empty());
                    let files = files.unwrap_or_else(|| vec![(String::new(), "workflows".to_string())]);
                    if let Some(telling) = state.telling {
                        state.book.note(Open::new(sha, reference, Story::Waits(login.clone()), &files, &name, telling.comment, crate::clock::now_s()));
                    }
                }
                state.refused.insert(reference.clone(), sha.clone());
                seen.insert(reference.clone(), sha.clone());
                continue;
            }
            state.refused.remove(reference);
        }
        let fetched = match watch.git.fetch(&watch.remote, reference) {
            Ok(fetched) if fetched == *sha => fetched,
            Ok(fetched) => {
                lines.push(format!("{reference}: moved from {} to {} while it was fetched; taken at the next look", id8(sha), id8(&fetched)));
                continue;
            }
            Err(why) => {
                lines.push(format!("{reference}: {why}; looked at again next time"));
                continue;
            }
        };
        let branches = match pull_requests.then(|| watch.git.branches(&watch.remote, reference)) {
            None => None,
            Some(Ok(branches)) => branches,
            // a head that is taken now would leave out the workflows that ask for the branch, for good
            Some(Err(why)) => {
                let times = state.unsaid.entry(reference.clone()).or_default();
                *times += 1;
                if *times < MOST_UNSAID {
                    lines.push(format!("{reference}: the branch that it goes into is not known ({why}); it is asked again at the next look"));
                    continue;
                }
                None
            }
        };
        state.unsaid.remove(reference);
        let at = match ref_of(reference, branches, before.contains_key(reference)) {
            Ok((at, note)) => {
                lines.extend(note);
                at
            }
            Err(why) => {
                lines.push(format!("{reference}: {why}: not run"));
                if let Some(telling) = state.telling {
                    let line = [(String::new(), "workflows".to_string())];
                    state.book.note(Open::new(sha, reference, Story::Unread(why), &line, &name, telling.comment, crate::clock::now_s()));
                }
                seen.insert(reference.clone(), sha.clone());
                continue;
            }
        };
        // a commit that no workflow is for needs no run; a file that cannot be read is said by the run
        let mut files = watch.git.workflows(&fetched, &name, &at).ok().flatten();
        if let Some(files) = &mut files {
            files.started.retain(|(file, _)| ci_run::named_by(watch.files, Path::new(file)));
            files.open.retain(|(file, _)| ci_run::named_by(watch.files, Path::new(file)));
        }
        if let Some(files) = files.as_ref().filter(|files| files.started.is_empty() && files.open.is_empty()) {
            let why = if files.kept_out.is_empty() { String::new() } else { format!(": {}", files.kept_out.join("; ")) };
            lines.push(format!("{reference}: no workflow of {} is for it{why}", id8(&fetched)));
            seen.insert(reference.clone(), sha.clone());
            continue;
        }
        watch.runs.give_event(if pull_requests { watch.git.event(&watch.remote, reference, sha) } else { None });
        match watch.runs.start(&watch.word, &fetched, &at) {
            Ok(run) => {
                lines.push(format!("{reference}: {} is new, {} runs it as run {run}", id8(&fetched), watch.word));
                if let Some(telling) = state.telling {
                    // without the names the run has one line, and no job of it is found under that name: it is told as an error
                    let files = files.map_or_else(|| vec![("workflow files".to_string(), "workflow files".to_string())], |files| files.started.into_iter().chain(files.open).collect());
                    state.book.note(Open::new(sha, reference, Story::Run(run), &files, &name, telling.comment, crate::clock::now_s()));
                }
                state.active.insert(reference.clone(), Active { sha: fetched, run });
                seen.insert(reference.clone(), sha.clone());
            }
            Err(why) => lines.push(format!("{reference}: the run of {} did not start: {why}", id8(&fetched))),
        }
    }
    if !waiting.is_empty() {
        lines.push(format!("waiting for a free place among {MOST_RUNS_GOING} runs: {} ({}); they are taken at a later look", counted(waiting.len(), "ref", "refs"), named(&waiting)));
    }
    if !unasked.is_empty() {
        lines.push(format!("waiting for the question of their author, {MOST_AUTHOR_ASKS} for each look: {} ({}); they are taken at a later look", counted(unasked.len(), "pull request", "pull requests"), named(&unasked)));
    }
    if !unknown.is_empty() {
        lines.push(format!(
            "the author is unknown ({unknown_why}): {} ({}); they are asked again after {}",
            counted(unknown.len(), "pull request", "pull requests"),
            named(&unknown),
            counted(usize::try_from(state.ask_pause).unwrap_or(0), "look", "looks")
        ));
    }
    if !paused.is_empty() {
        lines.push(format!(
            "the question of their author waits until look {} after a failure of gh: {} ({})",
            state.ask_from,
            counted(paused.len(), "pull request", "pull requests"),
            named(&paused)
        ));
    }
    // a ref that is gone has no run to follow, and the ref of the watcher that held its commit goes too
    for reference in before.keys().filter(|r| !current.contains_key(*r)).cloned().collect::<Vec<_>>() {
        if let Err(why) = watch.git.forget(&reference) {
            lines.push(format!("{reference}: the ref of the watcher stays in the repository: {why}"));
        }
        if let Some(active) = state.active.remove(&reference) {
            if watch.runs.going(active.run).holds_its_place() {
                watch.runs.stop(active.run);
                state.book.stopped(active.run, "stopped, its ref is gone");
                lines.push(format!("{reference}: gone from {}, run {} stopped", watch.remote, active.run));
            }
        }
        seen.remove(&reference);
    }
    state.authors.retain(|name, (head, _)| current.get(name) == Some(head));
    state.refused.retain(|name, head| current.get(name) == Some(head));
    state.unsaid.retain(|name, _| current.contains_key(name));
    if watch.only.is_empty() && !pull_requests {
        // a tag that was taken away waits no more, and one that was moved to another commit is new
        state.waiting.retain(|name, tag| current.get(name) == Some(&tag.commit));
    }
    state.seen = Some(seen);
    Ok(lines)
}

/// What a run of this ref is told: a branch and a tag as they are, a pull request with the branch it goes into and whether it is new. Without that
/// branch the workflows that ask for it stay out, and a line says so.
fn ref_of(reference: &str, branches: Option<(String, String)>, seen_before: bool) -> Result<(RunRef, Option<String>), String> {
    let Some(number) = number_of(reference) else {
        return RunRef::parse(reference).map(|at| (at, None));
    };
    let at = RunRef::parse(&format!("refs/pull/{number}/merge"))?.doing(if seen_before { "synchronize" } else { "opened" })?;
    Ok(match branches {
        Some((base, head)) => (at.between(Some(&base), Some(&head))?, None),
        None => (at, Some(format!("{reference}: the server does not say which branch it goes into: a workflow that filters pull requests by branch is not started"))),
    })
}

/// What one round of the service did: the lines to say, and the reason when the save fails. A state whose save failed stays in
/// memory; the next round saves it again.
pub struct Round {
    pub lines: Vec<String>,
    pub save_failed: Option<String>,
}

/// The lines of the log about tags that begin to wait: the first ones in full, and how many more there are.
fn waiting_lines(waiting: &tag_wait::Waiting) -> Vec<String> {
    let mut lines: Vec<String> = waiting.iter().take(MOST_SAID).map(|(name, tag)| tag.line(name)).collect();
    if waiting.len() > MOST_SAID {
        lines.push(format!("{} more wait for a decision: `azci check` in the checkout lists all of them", counted(waiting.len() - MOST_SAID, "tag", "tags")));
    }
    lines
}

/// Takes the tags off the list that a person has decided about since the last look.
fn take_decisions(state: &mut State, file: &Path) -> Vec<String> {
    if state.waiting.is_empty() {
        return Vec::new();
    }
    let decided = match tag_wait::decided(file) {
        Ok(decided) => decided,
        Err(why) if why == state.said_of_decisions => return Vec::new(),
        Err(why) => {
            let line = format!("the tags keep waiting, because the decisions about them cannot be read: {why}");
            state.said_of_decisions = why;
            return vec![line];
        }
    };
    state.said_of_decisions.clear();
    let mut lines = Vec::new();
    state.waiting.retain(|name, tag| {
        let settled = decided.contains(&(name.clone(), tag.commit.clone()));
        if settled {
            lines.push(format!("{name}: decided, it waits no more"));
        }
        !settled
    });
    lines
}

/// The tags that wait in the text of a state file, or what is wrong with the text.
pub fn waiting_tags(text: &str) -> Result<tag_wait::Waiting, String> {
    let (state, whole) = State::parse(text);
    whole.map(|()| state.waiting).map_err(|why| why.text())
}

/// One look, and the save of the state to its file.
pub fn round(watch: &Watch, state: &mut State, file: &Path) -> Result<Round, String> {
    let mut lines = look(watch, state)?;
    lines.extend(take_decisions(state, file));
    Ok(Round { lines, save_failed: state.save(file).err() })
}

// ---------------------------------------------------------------------------------------------------------------
// the real git and the real runs

pub struct RealGit {
    pub repo: PathBuf,
    /// A folder of the watcher where the answers of the calls are written while they go.
    pub scratch: PathBuf,
    calls: Cell<u64>,
    /// The branches of each pull request that the server was asked for.
    pulls: RefCell<BTreeMap<String, (String, String)>>,
    /// The server of the remote, asked over REST; `gh` answers for GitHub when it does not.
    rest: Option<Host<'static>>,
}

impl RealGit {
    pub fn new(repo: PathBuf, scratch: PathBuf) -> RealGit {
        RealGit { repo, scratch, calls: Cell::new(0), pulls: RefCell::new(BTreeMap::new()), rest: None }
    }

    /// The server of the remote answers the questions about accounts and pull requests.
    pub fn with_server(mut self, place: &Place, token: Option<Zeroizing<String>>) -> Result<RealGit, String> {
        self.rest = Some(Host { place: place.clone(), door: Box::new(Rest::new(place, token)?) });
        Ok(self)
    }

    /// The answer of the server; `None` when `gh` is to be asked: there is no server, or GitHub did not answer without it.
    fn ask<T>(&self, question: impl Fn(&Host<'static>) -> Result<T, Trouble>) -> Option<Result<T, String>> {
        let host = self.rest.as_ref()?;
        match question(host) {
            Ok(answer) => Some(Ok(answer)),
            Err(_) if host.place.kind == Kind::GitHub => None,
            Err(why) => Some(Err(why.text())),
        }
    }

    fn number(reference: &str) -> Result<u64, String> {
        number_of(reference).ok_or_else(|| format!("{reference} is not a pull request"))
    }

    fn pull(&self, reference: &str) -> Result<Option<Pull>, String> {
        let number = RealGit::number(reference)?;
        self.ask(|host| host.pull(number)).transpose()
    }

    /// Runs the command for at most `CALL_LIMIT`, with the prompts of git and gh switched off, and gives what it printed.
    fn call(&self, command: &mut Command, what: &str) -> Result<String, String> {
        command.stdin(Stdio::null()).env("GIT_TERMINAL_PROMPT", "0").env("GH_PROMPT_DISABLED", "1");
        limited_text(command, &self.scratch, self.calls.replace(self.calls.get() + 1), CALL_LIMIT, CALL_GRACE, what)
    }

    fn git(&self, args: &[&str]) -> Result<String, String> {
        self.call(Repository::at(&self.repo)?.command().args(args), GIT)
    }

    fn gh(&self, args: &[&str]) -> Result<String, String> {
        // not in the folder that azci was started in: gh asks git there, and that one obeys the settings of the repository
        self.call(Command::new("gh").args(args).current_dir(&self.scratch), "gh")
    }
}

/// The text that a command prints, from a command that may take `limit` at most. The answer goes through two files of `scratch`, so that
/// a long answer is read in full, whatever a pipe holds; the last line of the error output is the reason of a failure.
pub fn limited_text(command: &mut Command, scratch: &Path, number: u64, limit: Duration, grace: Duration, what: &str) -> Result<String, String> {
    fs::create_dir_all(scratch).map_err(|e| format!("{}: {e}", scratch.display()))?;
    let (out_file, err_file) = (scratch.join(format!("call-{}-{number}.out", std::process::id())), scratch.join(format!("call-{}-{number}.err", std::process::id())));
    let open = |file: &Path| fs::File::create(file).map_err(|e| format!("{}: {e}", file.display()));
    command.stdout(Stdio::from(open(&out_file)?)).stderr(Stdio::from(open(&err_file)?));
    let ended = crate::system::run_limited_how(command, limit, grace);
    // bytes of invalid UTF-8 become U+FFFD, so one odd byte in a long answer leaves the rest of it as it is
    let read = |file: &Path| fs::read(file).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).map_err(|e| format!("{}: {e}", file.display()));
    let (out, err) = (read(&out_file), read(&err_file).unwrap_or_default());
    let _ = fs::remove_file(&out_file);
    let _ = fs::remove_file(&err_file);
    match ended {
        Ok(crate::system::Ended::Code(0)) => out.map(|text| text.trim_end().to_string()).map_err(|why| format!("{what}: the answer is unreadable: {why}")),
        Ok(crate::system::Ended::Limit) => Err(format!("{what} took longer than {limit:?} and was ended")),
        Ok(_) => Err(err.trim().lines().last().map_or_else(|| format!("{what} failed"), |line| format!("{what}: {line}"))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && what == "gh" => Err(format!("gh: {e}; install the GitHub command line and log in with `gh auth login`")),
        Err(e) => Err(format!("{what}: {e}")),
    }
}

impl Git for RealGit {
    fn ls_remote(&self, remote: &str, pull_requests: bool) -> Result<String, String> {
        let repository = Repository::at(&self.repo)?;
        let reached = repository.reach(remote)?;
        let pulls = [self.rest.as_ref().map_or(Kind::GitHub, |host| host.place.kind).pull_refs()];
        let patterns: &[&str] = if pull_requests { &pulls } else { &["refs/heads/*", "refs/tags/*"] };
        self.call(reached.command().args(["ls-remote", "--", &reached.address()]).args(patterns), GIT).map_err(|why| why + &reached.note())
    }

    fn fetch(&self, remote: &str, reference: &str) -> Result<String, String> {
        // a ref of the watcher alone: the fetch or pull of the user in this checkout leaves what it names as it is
        let repository = Repository::at(&self.repo)?;
        let reached = repository.reach(remote)?;
        self.call(reached.keeping().args(crate::git::FETCH).args(["--no-tags", "--", &reached.address(), reference]), GIT).map_err(|why| why + &reached.note())?;
        // the object itself: of a tag with a message that is not the commit
        let fetched = |what: &str| self.call(repository.command().args(["rev-parse", "--verify", what]), GIT);
        let commit = fetched("FETCH_HEAD^{commit}")?;
        repository.set_ref(&private_ref(reference), &fetched("FETCH_HEAD")?)?;
        Ok(commit)
    }

    fn forget(&self, reference: &str) -> Result<(), String> {
        // the form with folders (`refs/azci/watch/heads/main`) goes as well, so a repository that holds it is cleaned up as its refs go
        let folders = format!("refs/azci/watch/{}", reference.strip_prefix("refs/").unwrap_or(reference));
        let repository = Repository::at(&self.repo)?;
        for own in [private_ref(reference), folders] {
            repository.drop_ref(&own)?;
        }
        Ok(())
    }

    fn author(&self, remote: &str, reference: &str) -> Result<Author, String> {
        if let Some(pull) = self.pull(reference)? {
            self.pulls.borrow_mut().insert(reference.to_string(), branches_of(&pull)?);
            return Ok(pull.author);
        }
        let number = &RealGit::number(reference)?.to_string();
        let repository = self.repository(remote)?;
        let text = self.gh(&[
            "pr",
            "view",
            number,
            "--repo",
            &repository,
            "--json",
            "author,headRepositoryOwner,baseRefName,headRefName",
            "--jq",
            "[.author.id,.author.login,.headRepositoryOwner.id,.headRepositoryOwner.login,.baseRefName,.headRefName]|@tsv",
        ])?;
        let parts: Vec<&str> = text.split('\t').collect();
        match parts.as_slice() {
            [who_id, who_login, head_id, head_login, base, head] => {
                self.pulls.borrow_mut().insert(reference.to_string(), ((*base).to_string(), (*head).to_string()));
                Ok(Author { who: account_of(who_id, who_login)?, head: account_of(head_id, head_login).map_err(|why| format!("the repository of the head of {reference}: {why}"))? })
            }
            _ => Err(format!("gh named {text:?} for {reference}: an author, a head owner and two branches are expected")),
        }
    }

    fn branches(&self, remote: &str, reference: &str) -> Result<Option<(String, String)>, String> {
        // the base of a pull request can be changed: the answer that is kept is used once
        if let Some(known) = self.pulls.borrow_mut().remove(reference) {
            return Ok(Some(known));
        }
        let number = RealGit::number(reference)?;
        if let Some(host) = &self.rest {
            match host.pull(number) {
                Ok(pull) => return branches_of(&pull).map(Some),
                // GitHub is asked through gh next
                Err(_) if host.place.kind == Kind::GitHub => {}
                // it will refuse again: the workflows that do not ask for the branch run
                Err(Trouble::Refused(_)) => return Ok(None),
                Err(why) => return Err(why.text()),
            }
        }
        let number = &number.to_string();
        // `--accept any` follows servers that nobody can ask
        let Ok(repository) = self.repository(remote) else { return Ok(None) };
        let text = self.gh(&["pr", "view", number, "--repo", &repository, "--json", "baseRefName,headRefName", "--jq", "[.baseRefName,.headRefName]|@tsv"])?;
        text.split_once('\t').map(|(base, head)| Some((base.to_string(), head.to_string()))).ok_or_else(|| format!("gh named {text:?} for {reference}: two branches are expected"))
    }

    fn event(&self, remote: &str, reference: &str, sha: &str) -> Option<Value> {
        let number = number_of(reference)?;
        let asked = match self.pull(reference).ok().flatten() {
            Some(pull) => pull,
            None => {
                let place = Place::of(&format!("https://github.com/{}", self.repository(remote).ok()?), "").ok()?;
                let host = place.host.clone();
                Host { place, door: Box::new(Gh { host, run: Box::new(|words: &[&str]| self.gh(words)) }) }.pull(number).ok()?
            }
        };
        // a head that came in the meantime has a look of its own
        (asked.head == sha).then_some(asked.payload)
    }

    fn workflows(&self, sha: &str, event: &str, at: &RunRef) -> Result<Option<Files>, String> {
        let folder = self.scratch.join(format!("files-{}-{}", std::process::id(), self.calls.get()));
        let written = crate::workflow::FOLDERS.iter().try_for_each(|place| {
            let within = format!("{place}/");
            let listed = self.git(&["ls-tree", "-r", "--name-only", "-z", sha, "--", &within])?;
            let files = folder.join(place);
            fs::create_dir_all(&files).map_err(|e| format!("{}: {e}", files.display()))?;
            listed.split('\0').filter_map(|path| path.strip_prefix(within.as_str())).filter(|name| !name.is_empty() && !name.contains(['/', '\\']) && !name.starts_with('.')).take(MOST_FILES).try_for_each(|name| {
                let text = self.git(&["show", &format!("{sha}:{within}{name}")])?;
                // two workflows that are one on this disk: one of them would never start, and nobody would hear of it
                crate::disk_names::check_beside(&files.join(name))?;
                fs::write(files.join(name), text).map_err(|e| format!("{name}: {e}"))
            })
        });
        let found = written.and_then(|()| ci_files::select(&folder, event, Some(at))).map(|selection| {
            let named = |file: &PathBuf| {
                let short = file.file_name()?.to_str()?.to_string();
                Some((short.clone(), ci_files::name_of(file).unwrap_or(short)))
            };
            Files { started: selection.files.iter().filter_map(named).collect(), open: selection.open.iter().filter_map(|(file, _)| named(file)).collect(), kept_out: selection.kept_out.into_iter().map(|(_, line)| line).collect() }
        });
        let _ = fs::remove_dir_all(&folder);
        found.map(Some)
    }

    fn owner(&self, remote: &str) -> Result<Account, String> {
        if let Some(answer) = self.ask(Host::owner) {
            return answer;
        }
        let repository = self.repository(remote)?;
        let text = self.gh(&["repo", "view", &repository, "--json", "owner", "--jq", ".owner.id+\"\\t\"+.owner.login"])?;
        account_line(&text)
    }

    fn login(&self) -> Result<Account, String> {
        // a token that may set a status only does not say whose it is on GitHub: `gh` does
        if let Some(answer) = self.ask(Host::me) {
            return answer;
        }
        account_line(&self.gh(&["api", "user", "--jq", ".node_id+\"\\t\"+.login"])?)
    }

    fn account(&self, login: &str) -> Result<Account, String> {
        if !account_is_fine(login) {
            return Err(format!("{login:?} fails the rules for the name of an account"));
        }
        if let Some(answer) = self.ask(|host| host.account(login)) {
            return answer;
        }
        account_line(&self.gh(&["api", &format!("users/{login}"), "--jq", ".node_id+\"\\t\"+.login"])?)
    }
}

/// The branch a pull request goes into and the one it comes from.
fn branches_of(pull: &Pull) -> Result<(String, String), String> {
    let name = |side: &str| pull.payload["pull_request"][side]["ref"].as_str().map(str::to_string);
    name("base").zip(name("head")).ok_or_else(|| "the server named a pull request without its branches".to_string())
}

/// The ref of the watcher that holds what a ref of the remote names: `refs/pull/5/head` is kept as `refs/azci/watch/pull%2F5%2Fhead`.
/// The name is one component, so the branches `topic` and `topic/part` live side by side (git keeps a ref and a folder of one name apart).
pub fn private_ref(reference: &str) -> String {
    let rest = reference.strip_prefix("refs/").unwrap_or(reference);
    format!("refs/azci/watch/{}", rest.replace('%', "%25").replace('/', "%2F"))
}

/// An account from the two words that `gh` prints for it: the id and the login.
fn account_of(id: &str, login: &str) -> Result<Account, String> {
    let id_is_fine = !id.is_empty() && id.len() <= 128 && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '=' | '+' | '/'));
    if !id_is_fine || !account_is_fine(login) {
        return Err(format!("gh named the id {id:?} and the login {login:?}: the rules for an account fail"));
    }
    Ok(Account { id: id.to_string(), login: login.to_string() })
}

fn account_line(text: &str) -> Result<Account, String> {
    let (id, login) = text.split_once('\t').ok_or_else(|| format!("gh named {text:?}: an id and a login are expected"))?;
    account_of(id, login)
}

impl RealGit {
    /// `OWNER/NAME` of the remote; the question of the author goes to GitHub, so the address is a github.com one.
    fn repository(&self, remote: &str) -> Result<String, String> {
        let url = self.git(&["remote", "get-url", "--", remote])?;
        github_repository(&url).ok_or_else(|| {
            format!("the address of {remote} ({}) is other than a github.com repository: --accept any runs the pull requests of every account and skips the question of the author", without_login(&url))
        })
    }
}

/// The address with the user name and the password taken out of its `scheme://user:password@host/path` form: what is left names the host
/// and the path.
pub fn without_login(url: &str) -> String {
    let url = url.trim();
    let Some((scheme, rest)) = url.split_once("://") else { return url.to_string() };
    let (authority, path) = rest.split_once('/').map_or((rest, None), |(authority, path)| (authority, Some(path)));
    let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    match path {
        Some(path) => format!("{scheme}://{host}/{path}"),
        None => format!("{scheme}://{host}"),
    }
}

/// `OWNER/NAME` of a remote address on github.com: `https://github.com/o/n(.git)`, `git@github.com:o/n(.git)` or `ssh://git@github.com/o/n`.
pub fn github_repository(url: &str) -> Option<String> {
    let url = without_login(url);
    let rest = ["https://github.com/", "http://github.com/", "ssh://github.com/", "git@github.com:", "git://github.com/"].iter().find_map(|prefix| url.strip_prefix(prefix))?;
    let rest = rest.trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let (owner, name) = rest.split_once('/')?;
    let fine = |part: &str| !part.is_empty() && part.len() <= 100 && part.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    (fine(owner) && fine(name)).then(|| format!("{owner}/{name}"))
}

pub struct RealRuns {
    pub exe: PathBuf,
    pub repo: PathBuf,
    pub store: Store,
    pub extra: Vec<String>,
    /// The runs that this watcher started and that are still to end: the child is kept until it ends, so that it is reaped.
    children: RefCell<BTreeMap<Code, Child>>,
    /// The payload for the next run.
    event: RefCell<Option<Value>>,
}

impl RealRuns {
    pub fn new(exe: PathBuf, repo: PathBuf, store: Store, extra: Vec<String>) -> RealRuns {
        RealRuns { exe, repo, store, extra, children: RefCell::new(BTreeMap::new()), event: RefCell::new(None) }
    }

    fn folder(&self, run: Code) -> PathBuf {
        self.store.root.join("ci").join(run.to_string())
    }

    /// Tells the server what it does not know of the runs. Whether the book changed, and the lines for the log.
    fn tell(&self, state: &mut State, host: &Host<'_>) -> (bool, Vec<String>) {
        if state.book.is_empty() {
            return (false, Vec::new());
        }
        let before = state.book.clone();
        let around = Around {
            seen: &|run| forge_status::seen_in(&self.folder(run), self.going(run).holds_its_place()),
            ours: &|run| self.folder(run).is_dir(),
            link: &|run| forge_status::link_of(host.place.logs.as_deref(), run, &self.folder(run)),
            machine: crate::system::host_name().unwrap_or_else(|| "another machine".to_string()),
            now: crate::clock::now_s(),
        };
        let lines = state.book.settle(host, &around);
        (state.book != before, lines)
    }

    /// Takes the children that ended out of the list. A run that ended while its run.json is missing died on the way (a workflow file
    /// that the event skips, a killed process): its folder gets the marks `died` and `cancelled`, so that `azci status` says that it was lost, the
    /// count of runs that go drops it, and none of its jobs starts any more.
    fn reap(&self) {
        let mut children = self.children.borrow_mut();
        let ended: Vec<Code> = children.iter_mut().filter_map(|(run, child)| child.try_wait().ok().flatten().map(|_| *run)).collect();
        for run in ended {
            children.remove(&run);
            if ci_run::is_going(&self.store, run) {
                for mark in [ci_run::DIED, "cancelled"] {
                    if let Err(why) = crate::private::write(&self.folder(run).join(mark), "") {
                        eprintln!("AzCI: run {run} ended without a summary, and its folder cannot say so: {why}");
                    }
                }
            }
        }
    }
}

/// The words of `azci` that start the run of one commit: the form `azci run ci:EVENT` with the commit, its ref and the code of the run.
///
/// The commits of a pull request run on this machine only: its person accepted the accounts, the other machines of the network did not.
fn run_arguments(word: &str, sha: &str, run: &str, at: &RunRef) -> Vec<String> {
    let here: &[&str] = if word == "ci:pr" { &["--node", "here"] } else { &[] };
    ["run", word, "--ref", sha, "--run", run].iter().chain(here).map(|a| (*a).to_string()).chain(ci_ref::words(at)).collect()
}

/// The line that says what `azci uninstall --watcher` found: a service that it took away, or none that was there.
fn removal_line(manager_word: &str, unit_name: &str, was_there: bool) -> String {
    if was_there {
        format!("removed the {manager_word} {unit_name}")
    } else {
        format!("no {manager_word} {unit_name} is installed here")
    }
}

impl Runs for RealRuns {
    fn give_event(&self, event: Option<Value>) {
        *self.event.borrow_mut() = event;
    }

    fn start(&self, word: &str, sha: &str, at: &RunRef) -> Result<Code, String> {
        self.reap();
        let (run, dir) = ci_run::new_run(&self.store)?;
        let spawned = (|| -> Result<Child, String> {
            let log = fs::File::create(dir.join("watch.log")).map_err(|e| format!("{}: {e}", dir.display()))?;
            let mut command = Command::new(&self.exe);
            command.env_remove(crate::github::EVENT_FILE);
            if let Some(event) = self.event.borrow_mut().take() {
                let file = dir.join("event.json");
                crate::private::write(&file, event.to_string()).map_err(|e| format!("{}: {e}", file.display()))?;
                command.env(crate::github::EVENT_FILE, file);
            }
            command
                .args(run_arguments(word, sha, &run.to_string(), at))
                .args(&self.extra)
                .current_dir(&self.repo)
                .env("AZCI_HOME", &self.store.root)
                .envs(crate::nodehome::pairs())
                .stdin(Stdio::null())
                .stdout(Stdio::from(log.try_clone().map_err(|e| e.to_string())?))
                .stderr(Stdio::from(log));
            #[cfg(unix)]
            std::os::unix::process::CommandExt::process_group(&mut command, 0);
            command.spawn().map_err(|e| format!("{}: {e}", self.exe.display()))
        })();
        match spawned {
            Ok(child) => {
                self.children.borrow_mut().insert(run, child);
                Ok(run)
            }
            Err(why) => {
                // the folder of a run that failed to start is taken away
                let _ = fs::remove_dir_all(&dir);
                Err(why)
            }
        }
    }

    fn going(&self, run: Code) -> Going {
        self.reap();
        if !ci_run::is_going(&self.store, run) {
            return Going::No;
        }
        if self.children.borrow().contains_key(&run) {
            return Going::Yes;
        }
        // a run that another watcher process started: its pid file names its process; a run whose pid file is absent is young or dead
        let folder = self.folder(run);
        match process_id::note_in(&folder.join("run.pid")) {
            Note::Named(process) => match process.runs() {
                process_id::Runs::Yes => Going::Yes,
                process_id::Runs::No => Going::No,
                process_id::Runs::NotKnown(why) => Going::NotKnown(why.to_string()),
            },
            Note::NotThere => match fs::metadata(&folder).and_then(|m| m.modified()) {
                // a folder from the future is a clock that was set back: the run is young
                Ok(at) if at.elapsed().map_or(0, |age| age.as_secs()) < START_GRACE_S => Going::Yes,
                Ok(_) => Going::No,
                Err(why) => Going::NotKnown(format!("{}: {why}", folder.display())),
            },
            Note::NotKnown(why) => Going::NotKnown(why),
        }
    }

    fn stop(&self, run: Code) {
        let _ = ci_run::cancel_run(&self.store, run);
    }

    fn ending(&self, run: Code) -> Ending {
        let folder = self.folder(run);
        let died = folder.is_dir() && !folder.join("run.json").exists() && (folder.join(ci_run::DIED).exists() || !folder.join("cancelled").exists());
        if died { Ending::Died(ci_run::went_away(&folder)) } else { Ending::Told }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the command

const USAGE: &str = "usage: azci run ci:push --on-push [--remote NAME] [--every SECONDS] [--accept ACCOUNTS] [--hook PORT] [--comment] [--native] [--let-finish] [--only BRANCHES] [--file NAME]... [--parallel N] [--manifest FILE] [--once]; azci uninstall --watcher takes the service away";

#[derive(Debug, PartialEq, Eq)]
pub struct Arguments {
    pub word: String,
    pub remote: String,
    pub every: u64,
    pub once: bool,
    pub remove: bool,
    /// `--accept ACCOUNTS`: accounts that run besides the owner of the repository and the login of `gh`.
    pub accept: Vec<String>,
    /// `--accept any`: the pull requests of every account run.
    pub any: bool,
    /// The options of `ci run` that the runs get.
    pub extra: Vec<String>,
    /// `--hook PORT`: the server calls when something was pushed.
    pub hook: Option<u16>,
    /// `--comment`: a pull request whose run is not green gets a comment.
    pub comment: bool,
    /// `--let-finish`: a run goes on to its end when its branch gets a new commit, and the newest one is next.
    pub let_finish: bool,
    /// `--only BRANCHES`: a comma list of names or patterns; other branches and the tags start nothing.
    pub only: Vec<String>,
}

pub fn parse(args: &[String]) -> Result<(Arguments, Vec<String>), String> {
    let mut out = Arguments { word: ci_files::DEFAULT_WORD.to_string(), remote: "origin".to_string(), every: DEFAULT_EVERY_S, once: false, remove: false, accept: Vec::new(), any: false, extra: Vec::new(), hook: None, comment: false, let_finish: false, only: Vec::new() };
    let mut notes = Vec::new();
    let mut named = false;
    let mut it = crate::args::Cursor::new(args);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--remote" => {
                let remote = it.value("--remote")?;
                if remote.is_empty() || remote.starts_with('-') || remote.chars().any(|c| c.is_whitespace() || c.is_control()) {
                    return Err(format!("--remote {remote:?}: the name of a remote of this repository"));
                }
                out.remote = remote;
            }
            "--every" => {
                let text = it.value("--every")?;
                let seconds: u64 = text.parse().map_err(|_| format!("--every {text:?}: a number of seconds"))?;
                out.every = seconds.clamp(LEAST_EVERY_S, MOST_EVERY_S);
                if out.every != seconds {
                    notes.push(format!("--every {seconds} is outside {LEAST_EVERY_S} to {MOST_EVERY_S} seconds: {} is used", out.every));
                }
            }
            "--parallel" | "--manifest" => {
                let text = it.value(arg)?;
                out.extra.push(arg.clone());
                out.extra.push(text);
            }
            "--accept" => {
                let text = it.value("--accept")?;
                for account in text.split(',').map(str::trim).filter(|account| !account.is_empty()) {
                    if account.eq_ignore_ascii_case("any") {
                        out.any = true;
                        continue;
                    }
                    if !account_is_fine(account) {
                        return Err(format!("--accept {account:?}: the name of an account on GitHub (letters, digits, - _ [ ] /)"));
                    }
                    if out.accept.len() >= MOST_ACCOUNTS {
                        notes.push(format!("--accept names more than {MOST_ACCOUNTS} accounts: the first {MOST_ACCOUNTS} are used"));
                        break;
                    }
                    if !out.accept.iter().any(|known| known.eq_ignore_ascii_case(account)) {
                        out.accept.push(account.to_string());
                    }
                }
                if out.accept.is_empty() && !out.any {
                    return Err("--accept needs the name of an account, or any".to_string());
                }
            }
            "--hook" => {
                let text = it.value("--hook")?;
                out.hook = Some(text.parse().ok().filter(|port| *port >= 1024).ok_or_else(|| format!("--hook {text:?}: a port of this machine from 1024 to 65535"))?);
            }
            "--comment" => out.comment = true,
            "--let-finish" => out.let_finish = true,
            "--only" => {
                let text = it.value("--only")?;
                out.only = text.split(',').map(str::trim).filter(|name| !name.is_empty()).map(str::to_string).collect();
                if out.only.is_empty() || out.only.len() > MOST_ACCOUNTS {
                    return Err(format!("--only {text:?}: the names of branches, at most {MOST_ACCOUNTS}, such as main,release/*"));
                }
            }
            "--native" => out.extra.push(arg.clone()),
            "--file" => {
                let name = it.value("--file")?;
                if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
                    return Err(format!("--file {name:?}: the name of a workflow file, such as push.yml"));
                }
                out.extra.extend([arg.clone(), name]);
            }
            "--once" => out.once = true,
            "--remove" => out.remove = true,
            other if other.starts_with("--") => return Err(format!("unknown option {other}\n{USAGE}")),
            word if word.starts_with("ci:") => {
                if named {
                    return Err("name one ci:push or ci:pr".to_string());
                }
                named = true;
                out.word = word.to_string();
            }
            other => return Err(format!("{other:?}: `azci run ci:push --on-push` follows ci:push or ci:pr\n{USAGE}")),
        }
    }
    if out.once && out.remove {
        return Err("--once and --remove exclude each other".to_string());
    }
    if out.once && out.hook.is_some() {
        return Err("--hook is for the service: --once looks once and ends".to_string());
    }
    if ci_files::event_of(&out.word).is_ok_and(|event| event == "pull_request") {
        crate::own_lane::takes_event(out.extra.iter().any(|word| word == "--native").then_some("pull_request"), None)?;
    }
    if !out.only.is_empty() && !ci_files::event_of(&out.word).is_ok_and(|event| event == "push") {
        return Err("--only names branches: it goes with ci:push".to_string());
    }
    if out.any && !out.accept.is_empty() {
        return Err("--accept any runs the pull requests of every account: leave the names of accounts out".to_string());
    }
    if (out.any || !out.accept.is_empty()) && ci_files::event_of(&out.word).is_ok_and(|event| event == "push") {
        return Err("--accept chooses the pull requests that run: name ci:pr".to_string());
    }
    Ok((out, notes))
}

impl Arguments {
    /// The names that `--file` gave: they are among the words that each run gets.
    pub fn files(&self) -> Vec<String> {
        self.extra.windows(2).filter(|pair| pair[0] == "--file").map(|pair| pair[1].clone()).collect()
    }

    /// What tells two watchers of one repository and event apart: the files that each runs.
    fn mark(&self) -> String {
        self.files().iter().map(|name| format!("-{}", name.trim_end_matches(".yaml").trim_end_matches(".yml"))).collect()
    }
}

/// Whether the text can be the login of an account on a server (a name of GitLab may have dots; an app has `[bot]` or `app/` in its name).
pub fn account_is_fine(text: &str) -> bool {
    !text.is_empty() && !text.starts_with(['-', '.']) && text.len() <= 64 && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '[' | ']' | '/'))
}

/// Where the watcher keeps what it saw: one file for each repository, remote and event.
pub fn state_file(store: &Store, repo: &Path, remote: &str, word: &str) -> PathBuf {
    let key = service::clean_name(&format!("{}-{remote}-{word}", repo.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned())));
    watch_folder(store).join(format!("{key}{}", state_ending(repo)))
}

/// Two repositories of one name stay apart by a digest of the whole path.
fn state_ending(repo: &Path) -> String {
    let digest: u32 = repo.display().to_string().bytes().fold(2166136261u32, |h, b| (h ^ u32::from(b)).wrapping_mul(16777619));
    format!("-{digest:08x}.state")
}

/// The state files of all watchers of this checkout, for each remote and event. The path counts as it was typed and with its links followed, because
/// a service sees the second one.
pub fn state_files(store: &Store, repo: &Path) -> Result<Vec<PathBuf>, String> {
    let folder = watch_folder(store);
    let endings = [state_ending(repo), state_ending(&fs::canonicalize(repo).unwrap_or_else(|_| repo.to_path_buf()))];
    let entries = match fs::read_dir(&folder) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(crate::fsio::io_error(&folder, &e)),
    };
    let mut files = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| crate::fsio::io_error(&folder, &e))?;
        if endings.iter().any(|ending| entry.file_name().to_string_lossy().ends_with(ending)) {
            files.push(entry.path());
        }
    }
    files.sort();
    Ok(files)
}

/// The unit of the service of this watch.
pub fn unit_of(arguments: &Arguments, repo: &Path, exe: &Path, store: &Store, node_dir: &Path) -> Unit {
    let mut args = vec!["__ci-watch".to_string(), arguments.word.clone(), "--remote".to_string(), arguments.remote.clone(), "--every".to_string(), arguments.every.to_string()];
    if arguments.any {
        args.extend(["--accept".to_string(), "any".to_string()]);
    } else if !arguments.accept.is_empty() {
        args.extend(["--accept".to_string(), arguments.accept.join(",")]);
    }
    if let Some(port) = arguments.hook {
        args.extend(["--hook".to_string(), port.to_string()]);
    }
    if !arguments.only.is_empty() {
        args.extend(["--only".to_string(), arguments.only.join(",")]);
    }
    args.extend([(arguments.comment, "--comment"), (arguments.let_finish, "--let-finish")].iter().filter(|(on, _)| *on).map(|(_, word)| (*word).to_string()));
    args.extend(arguments.extra.iter().cloned());
    let repo_name = repo.file_name().map_or("repo".to_string(), |n| n.to_string_lossy().into_owned());
    Unit {
        name: service::clean_name(&format!("azci-watch-{repo_name}-{}-{}{}", arguments.remote, arguments.word, arguments.mark())),
        program: exe.to_path_buf(),
        args,
        folder: repo.to_path_buf(),
        env: service::env_for(store, node_dir),
        about: format!("azci run {1} --on-push --remote {0} in {2}", arguments.remote, arguments.word, repo.display()),
    }
}

fn home_dir() -> Result<PathBuf, String> {
    crate::nodehome::home_folder().ok_or_else(|| "no home folder".to_string())
}

/// The one line that says what was installed, which port it opens (none) and how to take it away.
pub fn installed_line(manager: Manager, unit: &Unit, arguments: &Arguments) -> String {
    let open = if arguments.any { "; the pull requests of every account run here: any account on GitHub chooses what runs on this machine" } else { "" };
    let port = arguments.hook.map_or("it opens no port".to_string(), |port| format!("it listens on 127.0.0.1:{port} for the calls of the server"));
    format!(
        "installed the {} {}: it looks at {} every {} s and runs {} for each new commit{open}; {port}; remove it with: azci uninstall --watcher {} --remote {}{}",
        manager.word(),
        unit.name,
        arguments.remote,
        arguments.every,
        arguments.word,
        arguments.word,
        arguments.remote,
        arguments.files().iter().map(|name| format!(" --file {name}")).collect::<String>()
    )
}

/// `azci run ci:push --on-push ...` and `azci uninstall --watcher ...`
pub fn command(store: &Store, args: &[String]) -> Result<u8, String> {
    let (arguments, notes) = parse(args)?;
    for note in &notes {
        eprintln!("AzCI: {note}");
    }
    let repo = crate::check::repo_root().ok_or("no .github/workflows here: run it in a checkout")?;
    let repo = crate::runner::checkout_root().unwrap_or(repo);
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if arguments.once {
        return once(store, &arguments, &repo, &exe);
    }
    if !arguments.remove {
        takes_jobs()?;
        match crate::azci_approve::add(store, &repo, &mut crate::person::asks) {
            Added::Approved => {}
            Added::Refused => return Err("nothing was installed".to_string()),
            Added::Waits(why) => eprintln!("AzCI: not approved: {why}"),
        }
        match may_run(store, &arguments, &repo) {
            Ok(()) => {}
            // the service asks at every look: it begins by itself once a person has approved the line
            Err(NotNow::Refused(why @ Refused::NotApproved { .. })) => eprintln!("AzCI: the service starts no run until then: {why}"),
            Err(why) => return Err(why.into()),
        }
        if arguments.comment && !crate::azci_approve::load(&store.root, &repo, None)?.commit_status.is_on() {
            return Err("--comment goes with the results beside the commits, and nobody asked for those: \"commit_status\": true in azci.json and azci config approve, or the switch in AzWorkspace (CI jobs)".to_string());
        }
    }
    let manager = service::manager_here().ok_or("no service manager on this system\nNext: azci run ci:push --on-push --once, from a timer of your own")?;
    let node_dir = crate::nodehome::node_dir()?;
    let mut unit = unit_of(&arguments, &repo, &exe, store, &node_dir);
    if arguments.extra.iter().any(|word| word == "--native") {
        let (settings, without) = crate::own_lane::for_a_service(&|name| std::env::var(name).ok());
        unit.env.extend(settings);
        if !without.is_empty() && !arguments.remove {
            eprintln!("AzCI: the service has no {}: a value that looks like a secret is not written into the file of a service", without.join(", "));
        }
    }
    let home = home_dir()?;
    if arguments.remove {
        // a scheduled task is a service with a name only: it is asked for by that name
        let was_there = service::unit_path(manager, &home, &unit).is_none_or(|file| file.is_file());
        service::remove(manager, &home, &unit, &mut service::run_for_real)?;
        crate::say(&removal_line(manager.word(), &unit.name, was_there));
        return Ok(0);
    }
    service::install(manager, &home, &unit, &mut service::run_for_real).map_err(|why| {
        format!("{why}\nNext: azci run {} --on-push --remote {} --once looks once, from a timer of your own", arguments.word, arguments.remote)
    })?;
    crate::say(&installed_line(manager, &unit, &arguments));
    Ok(0)
}

/// The accounts of a watch of pull requests, asked once when the watcher starts, and the lines that say who runs. A watch of branches
/// answers the default `Accepted`.
pub fn policy(arguments: &Arguments, git: &dyn Git) -> (Accepted, Vec<String>) {
    if ci_files::event_of(&arguments.word).is_ok_and(|event| event == "pull_request") {
        accepted(&arguments.accept, arguments.any, &arguments.remote, git)
    } else {
        (Accepted::default(), Vec::new())
    }
}

/// The names of the secrets of the watcher: the token for the statuses.
pub static STATUS_TOKEN: &str = "AZCI_STATUS_TOKEN";

/// A secret of the watcher itself, which no run gets: from the credentials that the service manager hands to the service (systemd,
/// `LoadCredentialEncrypted=`), else from the secret store of this machine, for this repository first.
fn own_secret(name: &str, repository: Option<&str>) -> Result<Zeroizing<String>, String> {
    if let Some(folder) = std::env::var_os("CREDENTIALS_DIRECTORY") {
        let file = Path::new(&folder).join(name);
        if file.is_file() {
            let text = Zeroizing::new(crate::fsio::read_text_capped(&file, 64 << 10)?);
            return Ok(Zeroizing::new(text.trim_end_matches(['\r', '\n']).to_string()));
        }
    }
    let wanted = crate::secrets::Wanted { names: vec![name.to_string()], repository: repository.map(str::to_string), needs: crate::secrets::Needs::Nobody, ..crate::secrets::Wanted::default() };
    // (the lines behind the first one say what to type for a run)
    let mut values = crate::secrets::for_here(&wanted).map_err(|why| why.lines().next().unwrap_or_default().to_string())?;
    values.remove(name).filter(|value| !value.is_empty()).ok_or_else(|| format!("there is no secret {name}"))
}

/// Whether the remote that is followed is the repository that azci.json and the switch of AzWorkspace speak for: that is `origin`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Follows {
    Origin,
    Another,
}

/// The server of the remote and the way to it.
struct Server {
    place: Place,
    follows: Follows,
    /// The token for the statuses, or why there is none.
    token: Result<Zeroizing<String>, String>,
}

impl Server {
    fn of(arguments: &Arguments, repo: &Path, store: &Store) -> Result<Server, String> {
        let git = RealGit::new(repo.to_path_buf(), watch_folder(store));
        let address = git.git(&["remote", "get-url", "--", &arguments.remote])?;
        let settings = crate::mesh::settings::text_in(&store.root)?.unwrap_or_default();
        let place = Place::of(&address, &settings)?;
        let follows = match git.git(&["remote", "get-url", "--", "origin"]) {
            Ok(origin) if origin == address || Place::of(&origin, &settings).is_ok_and(|there| (&there.host, &there.path) == (&place.host, &place.path)) => Follows::Origin,
            Ok(_) => Follows::Another,
            // without an origin the folder itself is what the wish is kept for
            Err(_) => Follows::Origin,
        };
        let token = own_secret(STATUS_TOKEN, Some(&place.path));
        Ok(Server { place, follows, token })
    }

    /// Whether there is a way to tell it: with a token, and on GitHub through the sign-in of `gh`.
    fn is_reached(&self) -> bool {
        self.token.is_ok() || self.place.kind == Kind::GitHub
    }

    /// The way to tell it, which is used only when somebody asked for it ([`telling`]).
    fn host<'a>(&self, git: &'a RealGit) -> Result<Option<Host<'a>>, String> {
        let door: Box<dyn Door + 'a> = match (&self.token, self.place.kind) {
            (Ok(token), _) => Box::new(Rest::new(&self.place, Some(token.clone()))?),
            (Err(_), Kind::GitHub) => Box::new(Gh { host: self.place.host.clone(), run: Box::new(move |words: &[&str]| git.gh(words)) }),
            (Err(_), Kind::GitLab | Kind::Forgejo) => return Ok(None),
        };
        Ok(Some(Host { place: self.place.clone(), door }))
    }

    /// What the log of the service says of the statuses.
    fn line(&self, asked: CommitStatus) -> String {
        let commits = format!("the commits on {}", self.place.host);
        match (asked, &self.token) {
            (CommitStatus::Waits, _) => format!("{commits} get no status: the line of azci.json is not approved (azci config approve)"),
            (CommitStatus::NotAsked, Ok(_)) => format!("{commits} get no status: nobody asked for it (commit_status in azci.json)"),
            (CommitStatus::NotAsked, Err(_)) => String::new(),
            (CommitStatus::InFile | CommitStatus::Switched(_), _) if !asked.is_on() => format!("{commits} get no status: it is switched off in AzWorkspace"),
            (CommitStatus::InFile | CommitStatus::Switched(_), Ok(_)) => format!("{commits} get a status, with the token {STATUS_TOKEN}"),
            (CommitStatus::InFile | CommitStatus::Switched(_), Err(why)) if self.is_reached() => format!("{commits} get a status through gh ({why})"),
            (CommitStatus::InFile | CommitStatus::Switched(_), Err(why)) => format!("{commits} get no status: {why}"),
        }
    }
}

/// Whether the server is told of the runs that start now, and how. Asked at every look: the switch of AzWorkspace counts from the next commit on. A
/// commit that was told as pending is told its end all the same ([`State::tells`]). `said` is the line about it that the log has.
fn telling(store: &Store, comment: bool, repo: &Path, server: &Server, said: &mut String) -> Option<Telling> {
    let (asked, line) = match (crate::azci_approve::load(&store.root, repo, None), server.follows) {
        (Ok(loaded), Follows::Origin) => (loaded.commit_status, server.line(loaded.commit_status)),
        (Ok(loaded), Follows::Another) if !loaded.commit_status.is_on() => (CommitStatus::NotAsked, String::new()),
        (Ok(_), Follows::Another) => (CommitStatus::NotAsked, format!("the commits on {} get no status: {} is not the origin of this folder", server.place.host, server.place.path)),
        (Err(why), Follows::Origin | Follows::Another) => (CommitStatus::NotAsked, format!("the commits on {} get no status: {why}", server.place.host)),
    };
    if line != *said {
        if line.is_empty() {
            crate::say(&format!("the commits on {} get no status any more", server.place.host));
        } else {
            crate::say(&line);
        }
        *said = line;
    }
    (asked.is_on() && server.is_reached()).then_some(Telling { comment })
}

/// Two watchers of one state would each start the runs and tell their own verdict: the second one ends. The lock goes with the process.
fn alone(file: &Path) -> Result<fs::File, String> {
    if let Some(folder) = file.parent() {
        crate::private::make_folder(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    }
    crate::fsio::lock_file_for(&file.with_extension("lock"), Duration::from_secs(5))?.ok_or_else(|| "another watcher of this machine looks after this remote already".to_string())
}

/// What a watcher starts with: git with the server behind it, the way to tell the server, and the lines to say.
fn begin(store: &Store, arguments: &Arguments, repo: &Path) -> (RealGit, Option<Server>, Vec<String>) {
    let plain = || RealGit::new(repo.to_path_buf(), watch_folder(store));
    match Server::of(arguments, repo, store) {
        Ok(server) => match plain().with_server(&server.place, server.token.as_ref().ok().cloned()) {
            Ok(git) => (git, Some(server), Vec::new()),
            Err(why) => (plain(), None, vec![why]),
        },
        // a folder or a server of no known kind: the runs start, and nobody is told
        Err(why) => (plain(), None, vec![format!("no server is told of the runs: {why}")]),
    }
}

/// Why a watcher starts no run now.
#[derive(Debug)]
enum NotNow {
    /// The settings of this machine.
    Settings(String),
    Refused(Refused),
}

impl From<NotNow> for String {
    fn from(why: NotNow) -> String {
        match why {
            NotNow::Settings(why) => why,
            NotNow::Refused(why) => why.into(),
        }
    }
}

/// The settings of this machine are asked before a commit is fetched: a machine that takes no job looks for none.
fn takes_jobs() -> Result<(), String> {
    match crate::rights::here()? {
        Some(applied) => applied.takes(&crate::rights::Kinds::default(), crate::rights::Origin::Here, crate::rights::Size::here()).map_err(Into::into),
        None => Ok(()),
    }
}

/// With `--native` the line `native` of the repository that is followed has to be approved: its commits are what runs here, not those of origin.
fn may_run(store: &Store, arguments: &Arguments, repo: &Path) -> Result<(), NotNow> {
    takes_jobs().map_err(NotNow::Settings)?;
    if arguments.extra.iter().any(|word| word == "--native") {
        crate::own_lane::admitted_from(&store.root, repo, &arguments.remote).map_err(NotNow::Refused)?;
    }
    Ok(())
}

fn once(store: &Store, arguments: &Arguments, repo: &Path, exe: &Path) -> Result<u8, String> {
    may_run(store, arguments, repo)?;
    let file = state_file(store, repo, &arguments.remote, &format!("{}{}", arguments.word, arguments.mark()));
    let _alone = alone(&file)?;
    let files = arguments.files();
    let (git, server, lines) = begin(store, arguments, repo);
    lines.iter().for_each(|line| crate::say(line));
    let host = server.as_ref().map(|server| server.host(&git)).transpose()?.flatten();
    let runs = RealRuns::new(exe.to_path_buf(), repo.to_path_buf(), store.clone(), arguments.extra.clone());
    let (accept, start) = policy(arguments, &git);
    for line in start {
        crate::say(&line);
    }
    let watch = Watch { remote: arguments.remote.clone(), word: arguments.word.clone(), git: &git, runs: &runs, accept: &accept, let_finish: arguments.let_finish, only: &arguments.only, files: &files, extra: &arguments.extra };
    let (mut state, wrong) = State::load(&file).state(&file);
    if let Some(line) = wrong {
        eprintln!("AzCI: {line}");
    }
    state.tells(server.as_ref().and_then(|server| telling(store, arguments.comment, repo, server, &mut String::new())));
    let mut done = round(&watch, &mut state, &file)?;
    if let Some(host) = &host {
        // a run that goes on is told as pending now, and its verdict at the next look
        let (changed, lines) = runs.tell(&mut state, host);
        done.lines.extend(lines);
        if changed {
            done.save_failed = state.save(&file).err().or(done.save_failed);
        }
    }
    for line in done.lines {
        crate::say(&line);
    }
    match done.save_failed {
        Some(why) => Err(format!("the state failed to save ({why}): the runs named above start again at the next look")),
        None => Ok(0),
    }
}

/// The folder of the watcher in the store: the state files and the answers of the calls that go.
fn watch_folder(store: &Store) -> PathBuf {
    store.root.join("ci").join("watch")
}

/// How often the runs that go are looked at, so that the server hears of their end soon.
const TELL_EVERY: Duration = Duration::from_secs(3);

/// The hidden entry of the service: look, wait, look again, at once when the server calls. A failed look is said once and tried again at the next one. The state stays
/// in memory between the looks, so that a state whose save failed is saved at a later look and the runs that were started stay
/// counted.
pub fn serve(store: &Store, args: &[String]) -> Result<u8, String> {
    let (arguments, _) = parse(args)?;
    let repo = std::env::current_dir().map_err(|e| e.to_string())?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let file = state_file(store, &repo, &arguments.remote, &format!("{}{}", arguments.word, arguments.mark()));
    let _alone = alone(&file)?;
    let files = arguments.files();
    let (git, server, lines) = begin(store, &arguments, &repo);
    lines.iter().for_each(|line| crate::say(line));
    let host = server.as_ref().map(|server| server.host(&git)).transpose()?.flatten();
    let bell = Arc::new(Bell::default());
    if let Some(port) = arguments.hook {
        let secret = own_secret(ci_hook_in::SECRET, server.as_ref().map(|server| server.place.path.as_str()));
        // the looks at the set time find every commit too: a listener that cannot start does not end the watcher
        match secret.and_then(|secret| ci_hook_in::listen(port, secret, bell.clone())) {
            Ok(address) => crate::say(&format!("the calls of the server are heard on {address}")),
            Err(why) => eprintln!("AzCI: the calls of the server are not heard: {why}"),
        }
    }
    let runs = RealRuns::new(exe, repo.clone(), store.clone(), arguments.extra.clone());
    let (mut accept, start) = policy(&arguments, &git);
    for line in &start {
        crate::say(line);
    }
    let mut said = start;
    let (mut state, wrong) = State::load(&file).state(&file);
    if let Some(line) = wrong {
        eprintln!("AzCI: {line}");
    }
    // said at each start of the service, until somebody has decided
    waiting_lines(&state.waiting).iter().for_each(|line| crate::say(line));
    let mut told = String::new();
    let mut last_failure = String::new();
    let mut reask = Reask::default();
    reask.asked(accept.incomplete);
    loop {
        if accept.incomplete && reask.due() {
            // GitHub left an account unnamed: it is asked again after a gap that grows, and the lines are said when they change
            let (again, lines) = policy(&arguments, &git);
            reask.asked(again.incomplete);
            if lines != said {
                for line in &lines {
                    crate::say(line);
                }
                said = lines;
            }
            accept = again;
        }
        let watch = Watch { remote: arguments.remote.clone(), word: arguments.word.clone(), git: &git, runs: &runs, accept: &accept, let_finish: arguments.let_finish, only: &arguments.only, files: &files, extra: &arguments.extra };
        state.tells(server.as_ref().and_then(|server| telling(store, arguments.comment, &repo, server, &mut told)));
        // asked at every look: a repository whose approval was taken back starts no run more
        match may_run(store, &arguments, &repo).map_err(String::from).and_then(|()| round(&watch, &mut state, &file)) {
            Ok(done) => {
                last_failure.clear();
                if let Some(why) = done.save_failed {
                    eprintln!("AzCI: the state failed to save ({why}): it stays in memory and is saved at the next look");
                }
                for line in done.lines {
                    crate::say(&line);
                }
            }
            Err(why) if why != last_failure => {
                eprintln!("AzCI: {why}");
                last_failure = why;
            }
            Err(_) => {}
        }
        let looked = Instant::now();
        let next = looked + Duration::from_secs(arguments.every);
        loop {
            if let Some(host) = &host {
                let (changed, lines) = runs.tell(&mut state, host);
                lines.iter().for_each(|line| crate::say(line));
                if changed {
                    if let Err(why) = state.save(&file) {
                        eprintln!("AzCI: the state failed to save ({why}): it stays in memory and is saved at the next look");
                    }
                }
            }
            let left = next.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            let pause = if state.book.is_empty() { left } else { left.min(TELL_EVERY) };
            if bell.wait(pause) {
                // many calls in a row are one look
                std::thread::sleep(ci_hook_in::LEAST_GAP.saturating_sub(looked.elapsed()));
                break;
            }
        }
    }
}

#[cfg(test)]
#[path = "ci_watch_test.rs"]
mod tests;
