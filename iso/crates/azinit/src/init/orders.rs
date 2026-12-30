//! The orders of the operator to the machine itself: its firewall and its private network.
//!
//! ```text
//!  operator ── signed ──► s3d ──► /run/azlin/orders ──► init ──► `azinit order` ── is it signed, for this server, and new?
//!                                                        ▲            │ yes: "write this into node.toml"
//!                                                        └────────────┘
//! ```
//!
//! init starts the program ([`program`]) for one order after the other, does what it asks for, and gives the answer to the storage. It reads the order
//! as a file and never looks into it.
//!
//! A change that the operator does not confirm goes back after ten minutes, also when he cannot reach the server any more: init asks the program
//! once a minute as long as a change waits, and once when it starts. *Example:* the operator types a wrong number for the private network, and the
//! servers do not hear each other any more. Nobody says yes, and the old number is back.

pub mod program;
pub mod words;

use std::io;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use azlin_known::Read;
use azlin_orders::server::Boot;
use azlin_orders::{answer_line, Ended, Part, Refusal, StatePart, Unsure};
use azlin_proto::node_toml::NodeToml;

use self::words::{End, Kind, Line, Net, Root, Task, Waits, Wants, What, Wrote};
use super::config::{refusal, sweep_non_regular, ChangeSite, Machine, Source, ESP_MOUNT};
use super::disk_program::ask::{end as stop, plain, process_of, Process};
use super::disk_program::this_program;
use super::upgrade;
use crate::contract::files::{HEALTH_DIR, NET_STATUS, NODE_TOML, NODE_TOML_MAX};
use crate::contract::orders::passed_on::{
    answer_file, id_of, PassedOn, FOLDER, NO_DESK, PASSED_MOST, SALT_FILE,
};
use crate::contract::orders::{Filter, NetChange, NetSettings};
use crate::contract::roles;
use crate::util::durable::{claim, DurableFile};
use crate::util::logrec::Source as LogSource;
use crate::util::safe_fs;
use crate::util::sys_raw::{begin_with, RunAs};
use crate::{initlog, initwarn};

/// The folder of the desk, on the system partition. Only init can write there, and the partition is read-only except while init holds it.
const DESK: &str = "orders";

/// How long the program may take for one task. It waits up to eight seconds for a new network, and init writes the old settings back after that.
const LONGEST: Duration = Duration::from_secs(45);

/// How many wishes of the program one task can have. It looks at the network twice a second.
const WISHES_MOST: usize = 64;

/// How often init looks after a change that waits for its yes.
const LOOKS_AGAIN: Duration = Duration::from_secs(60);

/// An answer that nobody has taken after this time is thrown away: s3d was started again meanwhile.
const KEEPS_ANSWERS: Duration = Duration::from_secs(300);

// ---- when ----------------------------------------------------------------------------------------------------------------------

/// When init looks after the orders.
#[derive(Debug)]
pub struct Orders {
    /// Without an order that waits. `None`: no change waits for its yes.
    again: Option<Instant>,
}

impl Orders {
    /// The first look comes at once: a change that waited when the server went down goes back now.
    #[must_use]
    pub fn at_the_start(now: Instant) -> Orders {
        Orders { again: Some(now) }
    }

    #[must_use]
    pub fn due(&self, now: Instant) -> bool {
        self.again.is_some_and(|again| again <= now) || !waiting(Path::new(FOLDER)).is_empty()
    }

    /// The worker has the task. When it is lost, the next look comes by itself.
    pub fn asked(&mut self, now: Instant) {
        self.again = now.checked_add(LOOKS_AGAIN);
    }

    pub fn done(&mut self, waits: Waits, now: Instant) {
        self.again = match waits {
            Waits::Nothing => None,
            Waits::AChange => now.checked_add(LOOKS_AGAIN),
        };
    }
}

/// The orders that wait in `folder`, by name. It is on tmpfs, so the main loop may look.
fn waiting(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut orders: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|file| id_of(file).is_some())
        .collect();
    orders.sort();
    orders
}

// ---- one task ------------------------------------------------------------------------------------------------------------------

/// What came of a look after the orders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Looked {
    pub waits: Waits,
    pub node_toml: NodeTomlIs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeTomlIs {
    AsBefore,
    /// Another one. The programs that got a part of it may need a new one.
    Written,
}

/// Carries the oldest order out that waits, or looks after a change that waits for its yes. It runs on the disk worker, because the system
/// partition can hang.
#[must_use]
pub fn look_after(source: Option<Source>) -> Looked {
    let folder = Path::new(FOLDER);
    match refusal(source) {
        None => look_after_in(folder, &mut Real { source }),
        Some(_) => {
            tell_salt(NO_DESK);
            look_after_in(folder, &mut Nowhere)
        }
    }
}

/// What a task needs of the machine.
trait Site {
    /// Does the task, and says whether it wrote node.toml.
    ///
    /// # Errors
    /// The program did not start or did not come to its end. Whether the order was carried out is not known then.
    fn task(&mut self, what: What) -> Result<(End, NodeTomlIs), String>;
    /// Makes the salt known to the storage.
    fn tell_salt(&mut self, salt: &str);
}

fn look_after_in(folder: &Path, site: &mut dyn Site) -> Looked {
    sweep_non_regular(folder);
    throw_away_old_answers(folder);
    let order = waiting(folder).into_iter().next();
    let (id, what) = match order.as_deref().map(|file| (id_of(file), take(file))) {
        None => (None, What::LookAfter),
        Some((Some(id), Ok(passed))) => (Some(id), What::CarryOut(passed)),
        // the storage has taken it back
        Some((_, Err(NotTaken::IsGone))) => (None, What::LookAfter),
        Some((Some(id), Err(NotTaken::Unreadable(why)))) => {
            initwarn!("an order that the storage passed on: {}", plain(&why, 200));
            let refused = Ended::<(), ()>::Refused(Refusal::Unreadable(Part::Order));
            answer(folder, id, answer_line(&refused));
            (None, What::LookAfter)
        }
        Some((None, _)) => (None, What::LookAfter),
    };
    let (end, node_toml) = match site.task(what) {
        Ok(done) => done,
        // it may have written a change before it was gone, and that change waits
        Err(why) => {
            initwarn!("azinit {}: {}", roles::ORDER, plain(&why, 400));
            let not_known = Ended::<(), ()>::NotKnown(Unsure::NoAnswer);
            let end = End {
                answer: answer_line(&not_known),
                waits: Waits::AChange,
                salt: None,
            };
            (end, NodeTomlIs::Written)
        }
    };
    if let Some(salt) = &end.salt {
        site.tell_salt(&salt.to_string());
    }
    if let Some(id) = id {
        answer(folder, id, end.answer);
    }
    Looked {
        waits: end.waits,
        node_toml,
    }
}

enum NotTaken {
    IsGone,
    Unreadable(String),
}

/// Takes the order away and reads it. After this the storage cannot take it back any more.
fn take(file: &Path) -> Result<PassedOn, NotTaken> {
    let read = safe_fs::read_regular(file, PASSED_MOST);
    match claim(file) {
        Ok(true) => {}
        Ok(false) => return Err(NotTaken::IsGone),
        Err(why) => return Err(NotTaken::Unreadable(why.to_string())),
    }
    let bytes = read.map_err(|why| NotTaken::Unreadable(why.to_string()))?;
    serde_json::from_slice(&bytes)
        .map_err(|_| NotTaken::Unreadable("it is no order that was passed on".into()))
}

/// Leaves the answer for the storage. The file is new, so a link that the storage put there leads nowhere.
fn answer(folder: &Path, id: &str, line: Option<String>) {
    let not_known = || answer_line(&Ended::<(), ()>::NotKnown(Unsure::NoAnswer));
    let line = line.or_else(not_known).unwrap_or_default();
    let file = answer_file(folder, id);
    // the storage reads it as another user, and nothing in it is a secret
    let written = DurableFile::with_mode(&file, 0o644).replace(line.as_bytes());
    if let Err(why) = written {
        initwarn!("{}: {why}", file.display());
    }
}

fn throw_away_old_answers(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let file = entry.path();
        let written = entry.metadata().and_then(|about| about.modified());
        let age = written.map(|at| SystemTime::now().duration_since(at).unwrap_or_default());
        if id_of(&file).is_none() && age.is_ok_and(|age| age > KEEPS_ANSWERS) {
            if let Err(why) = std::fs::remove_file(&file) {
                initwarn!("{}: {why}", file.display());
            }
        }
    }
}

// ---- this machine ---------------------------------------------------------------------------------------------------------------

struct Real {
    source: Option<Source>,
}

impl Site for Real {
    fn task(&mut self, what: What) -> Result<(End, NodeTomlIs), String> {
        // the folder of the desk stands there, and the partition is read-only as long as nobody holds it
        let _hold = upgrade::ESP
            .hold()
            .map_err(|why| format!("the system partition does not take writes: {why}"))?;
        let desk = Path::new(ESP_MOUNT).join(DESK);
        make(&desk).map_err(|why| format!("{}: {why}", desk.display()))?;
        let mut writes = Writes {
            source: self.source,
            kind: kind(),
            node_toml: NodeTomlIs::AsBefore,
        };
        let task = task_of(what, writes.kind)?;
        let asked = Asked {
            exe: &this_program(),
            starts_as: RunAs::WhoStartsIt,
        };
        let end = asked.end_of(&desk, &task, LONGEST, &mut writes);
        end.map(|end| (end, writes.node_toml))
            .map_err(|why| why.to_string())
    }

    fn tell_salt(&mut self, salt: &str) {
        tell_salt(salt);
    }
}

/// Writes the salt where the storage reads it.
fn tell_salt(salt: &str) {
    let file = Path::new(HEALTH_DIR).join(SALT_FILE);
    if safe_fs::read_regular_string(&file, 128).is_ok_and(|there| there == salt) {
        return;
    }
    if let Err(why) = DurableFile::with_mode(&file, 0o644).replace(salt.as_bytes()) {
        initwarn!("{}: {why}", file.display());
    }
}

/// A server whose node.toml stands on another machine, for example on the host of a virtual one. Its network is changed there.
struct Nowhere;

impl Site for Nowhere {
    fn task(&mut self, what: What) -> Result<(End, NodeTomlIs), String> {
        let refused = Ended::<(), ()>::Refused(Refusal::State(StatePart::Folder));
        let end = End {
            answer: match what {
                What::LookAfter => None,
                What::CarryOut(_) => answer_line(&refused),
            },
            waits: Waits::Nothing,
            salt: None,
        };
        Ok((end, NodeTomlIs::AsBefore))
    }

    fn tell_salt(&mut self, _: &str) {}
}

fn make(folder: &Path) -> io::Result<()> {
    match std::fs::create_dir(folder) {
        Err(why) if why.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        done => done,
    }
}

const fn kind() -> Kind {
    if crate::s3d::BUILD.is_dev() {
        Kind::Development
    } else {
        Kind::Customers
    }
}

/// What the program has to know about this server. It cannot read node.toml, because the keys of the server stand in it.
fn task_of(what: What, kind: Kind) -> Result<Task, String> {
    let text = safe_fs::read_regular_string(Path::new(NODE_TOML), NODE_TOML_MAX)
        .map_err(|why| format!("{NODE_TOML}: {why}"))?;
    let node = NodeToml::parse(&text).map_err(|why| format!("{NODE_TOML}: {why}"))?;
    let boot = match azlin_known::text_of(Path::new("/proc/sys/kernel/random/boot_id"), 64) {
        Read::Known(id) => Boot(id.trim().to_string()),
        Read::NotThere | Read::NotKnown(_) => return Err("this start has no number".into()),
    };
    let cluster = azlin_proto::placement::names::ClusterName::parse(&node.map.cluster).ok();
    Ok(Task {
        server: crate::s3d::cluster::net::id_of(&node.seed).to_string(),
        root: node
            .map
            .root
            .zip(cluster)
            .map(|(key, cluster)| Root { key, cluster }),
        kind,
        boot,
        net: match kind {
            Kind::Development => NetSettings::of(&node),
            // it filters, whatever stands in node.toml
            Kind::Customers => NetSettings::of(&node).with(&NetChange::Firewall(Filter::On)),
        },
        what,
    })
}

/// What init does when the program wants it.
trait Does {
    fn write(&mut self, change: &NetChange) -> Wrote;
    fn net(&mut self) -> Net;
}

struct Writes {
    source: Option<Source>,
    kind: Kind,
    node_toml: NodeTomlIs,
}

impl Does for Writes {
    fn write(&mut self, change: &NetChange) -> Wrote {
        let done = write(change, self.kind, self.source, &mut Machine::default());
        match done {
            Ok(files) => {
                initlog!("node.toml: the operator changed the network, {files} file(s)");
                self.node_toml = NodeTomlIs::Written;
                Wrote::Yes
            }
            Err(why) => Wrote::No { why },
        }
    }

    fn net(&mut self) -> Net {
        let text = safe_fs::read_regular(Path::new(NET_STATUS), 1 << 20).ok()?;
        serde_json::from_slice(&text).ok()
    }
}

/// Writes `change` into each node.toml of this server, and gives how many there are. init looks here once more whether the change is one that this
/// server can have: the program that asks for it has read what a stranger may have written.
fn write(
    change: &NetChange,
    kind: Kind,
    source: Option<Source>,
    site: &mut dyn ChangeSite,
) -> Result<usize, String> {
    if (kind, change) == (Kind::Customers, &NetChange::Firewall(Filter::Off)) {
        return Err("a server with files of customers keeps its firewall".into());
    }
    if let Some(why) = refusal(source) {
        return Err(why.into());
    }
    let written = site.targets().and_then(|targets| {
        crate::s3d::admin::remove_node_toml_leftovers(&targets);
        let change = |text: &str| change.apply(text).map_err(|why| why.to_string());
        let written = crate::s3d::admin::change_all(&targets, change);
        site.keep_copy();
        written
    });
    site.release();
    written
}

// ---- the program ---------------------------------------------------------------------------------------------------------------

/// The program that carries orders out, and as whom it starts. A test asks another one.
struct Asked<'a> {
    exe: &'a Path,
    starts_as: RunAs,
}

impl Asked<'_> {
    /// Starts the program for one task and does what it wants, until it says that it is done.
    ///
    /// # Errors
    /// It did not start, or it ended, was late or said something else before it was done.
    fn end_of(
        &self,
        desk: &Path,
        task: &Task,
        longest: Duration,
        does: &mut dyn Does,
    ) -> io::Result<End> {
        let (line, theirs) = UnixStream::pair()?;
        let mut command = Command::new(self.exe);
        command
            .arg(roles::ORDER)
            .arg(desk)
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        begin_with(&mut command, self.starts_as, theirs.into());
        let mut child = command.spawn()?;
        // init's own copy of the other end: with it, the line would never end
        drop(command);
        if let Some(errors) = child.stderr.take() {
            super::log::forward(LogSource::Init, roles::ORDER, errors);
        }
        let process = process_of(child.id())?;
        let said = talk(Line::new(line, Some(longest)), task, does);
        match process {
            Process::Runs(handle) => stop(&handle),
            Process::IsGone => {}
        }
        said
    }
}

fn talk(mut line: Line, task: &Task, does: &mut dyn Does) -> io::Result<End> {
    line.say(task)?;
    for _ in 0..WISHES_MOST {
        match line.hear::<Wants>()? {
            Wants::Write(change) => line.say(&does.write(&change))?,
            Wants::Net => line.say(&does.net())?,
            Wants::End(end) => return Ok(end),
        }
    }
    Err(io::Error::other("it does not come to an end"))
}

#[cfg(test)]
#[path = "orders_test.rs"]
mod tests;
