//! One native command that another member of the network sends: `azci run --native --node NAME -- 'COMMAND'`.
//!
//! It runs here only when all of this holds, and this machine looks at each of it itself, whatever the sender says:
//!
//! - the owner of the network switched the native jobs of other machines on for this machine, in the settings that he signs (`mesh/net/rights.rs`), and
//!   those settings let this sender send;
//! - the person at this machine said yes too (`azci set native-from-members on`): each of the two can say no;
//! - the line `native` of the azci.json of the repository is approved, as this machine finds the approval, and it counts for the files that came;
//! - the job brings no secret and no tool of its own;
//! - it is for the processor of this machine, and this machine makes the closed box in which a native job runs.
//!
//! It is asked when the job is offered, before a nonce or a file of it is taken, again when the files are here, and by the process that runs the
//! job: at its start, when it has waited for its place, when its box stands, directly before the command, and every few seconds while the command runs
//! (`own_leave.rs`). Whoever takes a yes back ends the command with it. Both switches are off until somebody turns them on.
//!
//! What cannot be known: the name of the repository is the word of the sender, whose key signed the job. A member that may send jobs can name an
//! approved repository and send other files. What holds the command then is the box. It has the limits of the approved line and reaches the hosts that
//! were approved, of those only the ones with a public address. Of this machine it reads the programs and toolchains, and it writes only into folders of
//! its own: its place, the folder of the job, and the caches that earlier jobs of the same sender for the same repository left. What the person at this
//! machine fetched or compiled is not in the box, also not to read. So the first job of a sender compiles everything, and the later ones do not.
//!
//! When the disk is full, the folders that jobs of members left go for such a job, those of its own sender first. What the person has never goes: without
//! enough room the job is not taken, and its sender learns how much is missing before it sends a file (`mesh/net/serve.rs`).
//!
//! The question travels as the command of a signed job, one line: `@azci-native {json}`. An older azci hands it to bash, which knows no such program.
//! The files run in a place that only the commands of this sender for this repository use; what is the same as before keeps its time, and the build folders
//! of cargo stay. The files that the command writes stay here.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    approval::{Approval, Loaded, Shut},
    azci_approve::{self, native_lane, Find, NotTaken, Sent},
    azci_json::{self, JobRules, Who},
    ci_ask,
    door_guest::{Keeper, Opening, Work},
    fsio::io_error,
    github::Facts,
    job::{Job, Spec, Store},
    native_linux,
    own_box,
    own_end::{BoxEnd, NotStarted},
    own_lane::{self, Admitted, Place},
    own_limits::{self, Limits},
    plan::{arch_name, arch_of, this_arch},
    private,
    refusal::{Brings, Fault, Refusal},
    rights::{self, Applied, OfMembers, Size},
    runner,
    workflow::Arch,
};

/// The first word of the command of such a job.
pub const MARK: &str = "@azci-native ";
const PROTOCOL: u64 = 1;
/// The host of the repositories that have this lane.
const HOST: &str = "github.com/";
/// On the machine that runs it: the sender and the question, in the folder of the job.
const SENT_FILE: &str = "own-sent";
/// On the machine that sends it: the question, in the folder of the job.
const QUESTION_FILE: &str = "native-question";
/// The file with the names of the files of a place, in its `.git`.
const NAMES_FILE: &str = "azci-names";
/// The most bytes of a question.
const MOST_BYTES: u64 = 1 << 20;

/// What is asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub arch: Arch,
    /// The way from the top of the checkout to the folder that the command runs in; empty for the top.
    pub below: String,
    pub command: String,
    pub sent: Sent,
}

/// Whether the command of a job is such a question.
pub fn is_ask(command: &str) -> bool {
    command.starts_with(MARK)
}

impl Ask {
    pub fn to_command(&self) -> String {
        format!("{MARK}{}", json!({"v": PROTOCOL, "arch": arch_name(self.arch), "below": self.below, "command": self.command, "sent": self.sent}))
    }

    pub fn parse(command: &str) -> Result<Ask, String> {
        let text = command.strip_prefix(MARK).ok_or("this is no native job")?;
        let value: Value = serde_json::from_str(text).map_err(|e| format!("the native job is no JSON: {e}"))?;
        if value["v"].as_u64() != Some(PROTOCOL) {
            return Err("the native job is of a version this azci does not read (azci update)".to_string());
        }
        let text = |key: &str| value[key].as_str().map(str::to_string).ok_or_else(|| format!("the native job has no {key}"));
        let ask = Ask {
            arch: arch_of(&text("arch")?).ok_or("the native job names no processor that azci knows")?,
            below: text("below")?,
            command: text("command")?,
            sent: Sent::deserialize(&value["sent"]).map_err(|e| format!("the native job says nothing good of its azci.json: {e}"))?,
        };
        ask.sent.check()?;
        ask.repository()?;
        if ask.command.trim().is_empty() || is_ask(&ask.command) || ci_ask::is_ask(&ask.command) || native_linux::is_step(&ask.command) {
            return Err("the native job has no command that a box runs".to_string());
        }
        if !ask.below.is_empty() && !ci_ask::is_plain(&ask.below) {
            return Err(format!("the native job runs in {:?}, which is no folder below the checkout", ask.below));
        }
        if !ask.sent.by_person.is_empty() {
            return Err(Refusal::NativeBrings { what: Brings::Secrets }.to_string());
        }
        Ok(ask)
    }

    /// `owner/name`. It becomes the name of a folder and a part of an address.
    pub fn repository(&self) -> Result<&str, String> {
        let bad = || format!("the native job names the repository {:?}, and native jobs are for one on github.com", self.sent.repository);
        let name = self.sent.repository.strip_prefix(HOST).ok_or_else(bad)?;
        let is_part = |part: &str| !part.is_empty() && part.len() <= 100 && !part.starts_with(['.', '-']) && part.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_.".contains(&b));
        match name.split_once('/') {
            Some((owner, repo)) if is_part(owner) && is_part(repo) => Ok(name),
            Some(_) | None => Err(bad()),
        }
    }

    /// Whether this machine runs the job for `sender`, as far as it can say before the files are here. `find` gives the approvals.
    pub fn may_run(&self, applied: &Applied, here: OfMembers, sender: &str, find: Find) -> Result<(), Refusal> {
        applied.takes_native(&rights::kinds_of(&self.command), here, sender, Size::here())?;
        if self.arch != this_arch() {
            return Err(Refusal::Processor { wanted: self.arch, here: this_arch() });
        }
        let repository = self.repository().map_err(Refusal::Unjudged)?;
        native_lane(repository, find).map_err(|why| Refusal::NativeLane { repository: repository.to_string(), why: why.to_string() })
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the machine that sends

/// The question for a command that a person starts in a checkout of this machine.
pub fn question(store: &Store, of: &Admitted, arch: Arch, command: &str) -> Result<Ask, String> {
    let loaded = azci_approve::load_of(&store.root, &of.top, &of.common, None, &azci_approve::recorded)?;
    own_lane::in_its_box(&of.repo, &loaded.rules).map_err(|why| why.to_string())?;
    let below = name_in_git(of.below.to_str().ok_or("the name of this folder is no text")?);
    let file = azci_json::text_of(&of.top)?.as_deref().map(azci_json::digest_of);
    let sent = Sent { repository: format!("{HOST}{}", of.repo), commit: own_lane::head_of(&of.top)?, file, known: loaded.known, asks: loaded.rules.of_job(&Who::Command).asks.clone(), by_person: BTreeSet::new() };
    Ask::parse(&Ask { arch, below, command: command.to_string(), sent }.to_command())
}

/// Notes what is asked of the other machine; the job itself has the command as the person wrote it.
pub fn note_question(job: &Job, ask: &Ask) -> Result<(), String> {
    crate::fsio::write_whole(&job.dir.join(QUESTION_FILE), ask.to_command())
}

/// The question that goes to the other machine in the place of the command of the job; `None` for a job of another kind.
pub fn question_of(job: &Job) -> Result<Option<String>, String> {
    let path = job.dir.join(QUESTION_FILE);
    if path.is_file() { crate::fsio::read_text_capped(&path, MOST_BYTES).map(Some) } else { Ok(None) }
}

// ---------------------------------------------------------------------------------------------------------------
// the machine that runs it

/// What a sent command asks of the machine that runs it. A test gives answers of its own.
pub trait Here {
    /// What the owner of the network and the person at this machine say now. An error for a `sender` that is no member of the network any more.
    fn applied(&self, sender: &str) -> Result<(Applied, OfMembers), Refusal>;
    fn approval(&self, repository: &str) -> Result<Option<Approval>, Shut>;
    /// The rules of the files in `root` for a command, as the approval of this machine counts them.
    fn loaded(&self, root: &Path, sent: &Sent) -> Result<Loaded<JobRules>, NotTaken>;
    fn boxes(&self) -> &dyn own_box::Boxes;
}

pub struct ThisMachine<'a> {
    pub store: &'a Store,
}

impl Here for ThisMachine<'_> {
    fn applied(&self, sender: &str) -> Result<(Applied, OfMembers), Refusal> {
        rights::is_member(sender)?;
        Ok((rights::here()?.ok_or(Refusal::Unreadable(Fault::NoNetwork))?, rights::native_of_members()?))
    }

    fn approval(&self, repository: &str) -> Result<Option<Approval>, Shut> {
        azci_approve::recorded(repository)
    }

    fn loaded(&self, root: &Path, sent: &Sent) -> Result<Loaded<JobRules>, NotTaken> {
        azci_approve::for_sent_with(&self.store.root, root, sent, &Who::Command, &[], &|repository| self.approval(repository))
    }

    fn boxes(&self) -> &dyn own_box::Boxes {
        &own_box::OfThisMachine
    }
}

/// What holds for a sent command at one moment.
struct Look {
    loaded: Loaded<JobRules>,
    limits: Limits,
    /// The processors that it may emulate. The azci.json of the files is the word of the sender, so its list counts only when it is the approved file.
    emulate: BTreeSet<Arch>,
}

/// Asks what can be said without the files: that the sender is a member, both switches, and that the line `native` of the repository is approved.
fn may(here: &dyn Here, ask: &Ask, sender: &str) -> Result<(), Refusal> {
    let (applied, of_members) = here.applied(sender)?;
    ask.may_run(&applied, of_members, sender, &|repository| here.approval(repository))
}

/// Whether a command that runs may go on. `counted` are the lines that its box was made with. The files are not asked: the command writes in them, and
/// azci took its rules from them before it started. A line that is approved no longer, or for less, ends the command.
fn goes_on(here: &dyn Here, ask: &Ask, sender: &str, counted: &BTreeSet<azci_json::Ask>) -> Result<(), Refusal> {
    may(here, ask, sender)?;
    let repository = ask.repository().map_err(Refusal::Unjudged)?;
    let lane = |why: String| Refusal::NativeLane { repository: repository.to_string(), why };
    let approval = here.approval(&ask.sent.repository).map_err(|shut| lane(shut.to_string()))?.ok_or_else(|| lane(Shut::NoRecord.to_string()))?;
    let gone = azci_json::meet(&approval.asks, counted).waiting;
    match gone.first() {
        None => Ok(()),
        Some(line) => Err(lane(format!("what the command runs with is approved no longer: {line}"))),
    }
}

/// Asks everything that lets the command run here: both switches, the approval, the files in `files`, and what the machine has room for.
fn look(here: &dyn Here, ask: &Ask, sender: &str, files: &Path) -> Result<Look, NotStarted> {
    may(here, ask, sender).map_err(String::from)?;
    let loaded = here.loaded(files, &ask.sent).map_err(String::from)?;
    let limits = Limits::here(own_lane::in_its_box(ask.repository()?, &loaded.rules)?)?;
    own_limits::fits_a_member(limits)?;
    let approved = here.approval(&ask.sent.repository).ok().flatten().and_then(|approval| approval.file);
    let emulate = if approved.is_some() && approved == ask.sent.file { azci_json::of(files)?.unwrap_or_default().emulate } else { BTreeSet::new() };
    Ok(Look { loaded, limits, emulate })
}

/// Whether the job is a native command that another machine sent.
pub fn is_one(job: &Job) -> bool {
    job.dir.join(SENT_FILE).is_file()
}

/// Makes the job from the files that `fill` writes and starts its process. `secrets` are the packed secrets that came: there may be none.
pub fn start(store: &Store, spec: &Spec, secrets: &[u8], sender: &str, fill: &mut dyn FnMut(&Path) -> Result<(), String>) -> Result<Job, String> {
    let ask = Ask::parse(&spec.command)?;
    brings_nothing(spec, secrets)?;
    let here = ThisMachine { store };
    may(&here, &ask, sender)?;
    if native_linux::current_uid() == 0 {
        return Err(crate::own_end::Refused::Root.to_string());
    }
    here.boxes().possible(&store.root).map_err(|why| Refusal::NoBox(why.to_string()))?;
    crate::disk_guard::admit_a_member(store)?;
    crate::retention::admit(store)?;
    let job = store.create(&Spec { command: ask.command.clone(), ..Spec::default() }).map_err(|e| format!("new job: {e}"))?;
    let made = (|| -> Result<(), String> {
        let io = |e: std::io::Error| e.to_string();
        // before the first file: from here on the job is one of this kind for every process that opens it
        private::write(&job.dir.join(SENT_FILE), json!({"sender": sender, "question": spec.command}).to_string()).map_err(io)?;
        runner::note_origin(&job, "member")?;
        // nothing comes back, and an empty list says so
        private::write(&job.dir.join("outputs"), "").map_err(io)?;
        fill(&job.work())?;
        if let Some(path) = crate::ci_box::git_inside(&job.work())? {
            return Err(format!("the files of the job hold {}: a git folder is not taken from another machine", path.strip_prefix(job.work()).unwrap_or(&path).display()));
        }
        look(&here, &ask, sender, &job.work()).map(|_| ()).map_err(|why| why.to_string())
    })();
    made.map_err(|why| runner::failed(&job, why))?;
    runner::launch(store, &job, &[])?;
    Ok(job)
}

/// Refuses what a native job of another machine may not have beside its files.
pub fn brings_nothing(spec: &Spec, secrets: &[u8]) -> Result<(), Refusal> {
    if !secrets.is_empty() && !crate::secrets::unpack(secrets).is_ok_and(|values| values.is_empty()) {
        return Err(Refusal::NativeBrings { what: Brings::Secrets });
    }
    if !spec.tools.is_empty() || !spec.packages.is_empty() || !spec.variables.is_empty() {
        return Err(Refusal::NativeBrings { what: Brings::Tools });
    }
    Ok(())
}

/// Runs the command in its place. Everything is asked again here, after each wait too: a switch or an approval that was taken back meanwhile stops it.
pub fn run(store: &Store, job: &Job, here: &dyn Here) -> Result<BoxEnd, NotStarted> {
    let value: Value = serde_json::from_str(&crate::fsio::read_text_capped(&job.dir.join(SENT_FILE), MOST_BYTES * 2)?).map_err(|e| format!("who sent the job: {e}"))?;
    let part = |key: &str| value[key].as_str().ok_or_else(|| format!("the job does not say its {key}"));
    let (sender, ask) = (part("sender")?, Ask::parse(part("question")?)?);
    // what does not hold now waits for nothing
    let Look { .. } = look(here, &ask, sender, &job.work())?;
    let repo = ask.repository()?;
    let stop = || job.cancel_requested();
    let (place, leftovers) = Place::of_member(&store.root, sender, repo, own_lane::MOST_WAIT, &stop, &mut |text| crate::ci_log::line(job, text))?;
    let Look { loaded, limits, emulate } = look(here, &ask, sender, &job.work())?;
    own_lane::note_size(job, own_lane::in_its_box(repo, &loaded.rules)?.beside(limits))?;
    place.fill(&store.root, &job.work(), repo, &mut |text| crate::ci_log::line(job, text))?;
    if !has_folder(&place.dir, &ask.below) {
        return Err(format!("the files of the job have no folder {}", ask.below).into());
    }
    let temporary = job.dir.join("tmp");
    private::make_folder(&temporary).map_err(|e| io_error(&temporary, &e))?;
    let mut facts = Facts::of_job(&place.dir);
    facts.set("repository", repo.to_string());
    if !ask.sent.commit.is_empty() {
        facts.set("sha", ask.sent.commit.clone());
    }
    let (name, seconds) = (job.code.to_string(), own_lane::COMMAND_LIMIT.as_secs());
    let opening = Opening {
        store, root: &place.dir, clone: &place.dir, facts: &facts, workflow: "a command of another machine", job: &name, work: Work::Command(&ask.command),
        permissions: crate::github_rights::Rights::default(), has_engine: true, away: true, seconds, native: true, no_login: true,
    };
    let counted = loaded.rules.clone();
    let still = || {
        let now = look(here, &ask, sender, &place.dir)?;
        if now.loaded.rules == counted && now.limits == limits && now.emulate == emulate { Ok(()) } else { Err(NotStarted::NotReady(format!("what is approved here for {repo} changed while the job waited: send it again"))) }
    };
    let keeper = Keeper::open(&opening, loaded, &crate::secrets::pack(&crate::secrets::Values::default())).map(|(keeper, _, _)| keeper)?;
    let goes_on = || goes_on(here, &ask, sender, &counted.asks);
    // what such a command compiles and fetches never comes to a job of this machine
    let by = own_box::By::Member { emulate: &emulate, still: &still, goes_on: &goes_on, leftovers: &leftovers };
    let outside = own_box::Outside { by, store: &store.root, limits, stop: &stop, job: &job.dir, files: &place.dir, below: Path::new(&ask.below), temporary: &temporary, repo };
    place.note_box(&own_box::name_of(&job.dir))?;
    own_lane::in_a_box(store, job, &outside, &keeper, here.boxes()).map(|(end, _)| end)
}

// ---------------------------------------------------------------------------------------------------------------
// the files of a place

/// Whether two entries say the same: two files with the same bytes and the same right to run, or two links to the same name.
fn is_same(one: &Path, other: &Path) -> bool {
    let (Ok(a), Ok(b)) = (fs::symlink_metadata(one), fs::symlink_metadata(other)) else { return false };
    if a.is_symlink() && b.is_symlink() {
        return matches!((fs::read_link(one), fs::read_link(other)), (Ok(a), Ok(b)) if a == b);
    }
    a.is_file() && b.is_file() && a.len() == b.len() && runs(&a) == runs(&b) && same_bytes(one, other).unwrap_or(false)
}

#[cfg(unix)]
fn runs(meta: &fs::Metadata) -> bool {
    std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o100 != 0
}

#[cfg(not(unix))]
fn runs(_: &fs::Metadata) -> bool {
    false
}

fn same_bytes(one: &Path, other: &Path) -> std::io::Result<bool> {
    use std::io::Read;
    let (mut a, mut b) = (fs::File::open(one)?, fs::File::open(other)?);
    let (mut left, mut right) = (vec![0u8; 64 << 10], vec![0u8; 64 << 10]);
    loop {
        let read = a.read(&mut left)?;
        if read == 0 {
            return Ok(b.read(&mut right[..1])? == 0);
        }
        // the second one may have become shorter meanwhile: that is another file
        match b.read_exact(&mut right[..read]) {
            Ok(()) if left[..read] == right[..read] => {}
            Ok(()) => return Ok(false),
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(false),
            Err(e) => return Err(e),
        }
    }
}

/// Whether the place has the folder `below`. Two links can lead out of a place together although the text of each stays inside: the sender sends `sub`, which
/// leads to `target/out`, and his job before left `target/out`, which leads to a folder of this machine. The answer for such a pair is no, whether the
/// folder is there or not, so nobody learns from it what this machine has.
fn has_folder(place: &Path, below: &str) -> bool {
    match (fs::canonicalize(place), fs::canonicalize(place.join(below))) {
        (Ok(place), Ok(folder)) => folder.starts_with(place) && folder.is_dir(),
        (Err(_), _) | (_, Err(_)) => false,
    }
}

/// Puts what lies at `new` to `old`, with the time of now. The files of a job are written when it comes, and it can wait for its place while the job before
/// it compiles: with their own time a build tool would take them for older than what it made of the other ones, and what passed would be the job before.
fn moved(new: &Path, old: &Path) -> std::io::Result<Moved> {
    if fs::symlink_metadata(new)?.is_symlink() {
        fs::rename(new, old)?;
        return Ok(Moved::Link);
    }
    fs::rename(new, old)?;
    fs::File::open(old)?.set_modified(std::time::SystemTime::now())?;
    Ok(Moved::File)
}

/// What was moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Moved {
    File,
    /// A build tool asks for the time of the file behind it, which says nothing about the link.
    Link,
}

/// Moves the files of `from` into the place `to`. A file that is the same there stays, with its time, and one that is moved is newer than all that was there,
/// so a build tool sees what changed. What `from` does not have goes, but for the build folders that `keeps` names: their names are the answer. When a
/// link changed they go too. No link in the place is followed.
pub fn settle(from: &Path, to: &Path, keeps: &dyn Fn(&Path) -> bool) -> Result<Vec<String>, String> {
    private::make_folder(to).map_err(|e| io_error(to, &e))?;
    let (mut kept, mut todo, mut links) = (Vec::new(), vec![PathBuf::new()], false);
    let is_folder = |path: &Path| fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir());
    while let Some(at) = todo.pop() {
        let (source, target) = (from.join(&at), to.join(&at));
        for entry in fs::read_dir(&target).map_err(|e| io_error(&target, &e))? {
            let entry = entry.map_err(|e| io_error(&target, &e))?;
            if fs::symlink_metadata(source.join(entry.file_name())).is_ok() {
                continue;
            }
            if keeps(&entry.path()) {
                kept.push(at.join(entry.file_name()));
            } else {
                own_lane::remove_tree(&entry.path())?;
            }
        }
        for entry in fs::read_dir(&source).map_err(|e| io_error(&source, &e))? {
            let name = entry.map_err(|e| io_error(&source, &e))?.file_name();
            let (new, old) = (source.join(&name), target.join(&name));
            if is_folder(&new) {
                if !is_folder(&old) {
                    own_lane::remove_tree(&old)?;
                    private::make_folder(&old).map_err(|e| io_error(&old, &e))?;
                }
                todo.push(at.join(&name));
            } else if !is_same(&new, &old) {
                own_lane::remove_tree(&old)?;
                links |= moved(&new, &old).map_err(|e| io_error(&old, &e))? == Moved::Link;
            }
        }
    }
    if links {
        kept.drain(..).try_for_each(|folder: PathBuf| own_lane::remove_tree(&to.join(folder)))?;
    }
    kept.sort();
    Ok(kept.iter().map(|folder| folder.display().to_string()).collect())
}

/// The name of a file as git has it. A backslash parts folders on Windows, and elsewhere it is a letter like others.
fn name_in_git(name: &str) -> String {
    if cfg!(windows) { name.replace('\\', "/") } else { name.to_string() }
}

/// Tells the new repository of a place which files are in it, as `git add -N` does: a tool that asks git for the files finds them. It has no commit. The
/// build folders are left out.
pub fn name_files(place: &Path) -> Result<(), String> {
    let own = place.join(".git");
    let (mut names, mut todo) = (Vec::new(), vec![PathBuf::new()]);
    while let Some(at) = todo.pop() {
        for entry in fs::read_dir(place.join(&at)).map_err(|e| io_error(&place.join(&at), &e))? {
            let entry = entry.map_err(|e| io_error(&place.join(&at), &e))?;
            let (name, path) = (at.join(entry.file_name()), entry.path());
            if path == own || own_lane::is_marked(&path) {
                continue;
            }
            if entry.file_type().map_err(|e| io_error(&path, &e))?.is_dir() {
                todo.push(name);
            } else if let Some(name) = name.to_str() {
                names.extend_from_slice(name_in_git(name).as_bytes());
                names.push(0);
            }
        }
    }
    let list = own.join(NAMES_FILE);
    fs::write(&list, &names).map_err(|e| io_error(&list, &e))?;
    if !names.is_empty() {
        let from = format!("--pathspec-from-file={}", list.display());
        crate::git::out(crate::git::own(&own, Some(place)).args(["--literal-pathspecs", "add", "-f", "-N", from.as_str(), "--pathspec-file-nul"]))?;
    }
    // on no branch: the name that git gives a first branch would pass for the ref of the job
    crate::fsio::write_whole(&own.join("HEAD"), format!("{}\n", "0".repeat(40)))
}

#[cfg(test)]
#[path = "native_sent_test.rs"]
mod tests;
