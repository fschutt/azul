//! `azci native box`: what a machine needs once, by its administrator, before azci can make the boxes of native jobs without a right on it.
//! `azci native box --undo` takes it back.
//!
//! Ubuntu lets a program without rights make namespaces only when AppArmor has a profile for it. The profile names a path: whatever lies there has the
//! right, whoever starts it, and what it starts can have it too. So azci is copied to a place where only root writes, and the profile names that copy
//! ([`crate::own_box_program`]). A folder above it that somebody else could write or swap stops the command ([`of_root_alone`]). Only the accounts that
//! the administrator names can start the copy ([`crate::own_box_access`]): the one that typed sudo, or the ones behind `--for`. An update keeps them. The
//! other two are settings of systemd: the services of the user go on when nobody is logged in, and the user may give out the processors. Each change is
//! said before it is made, and what is there already is left alone.
//!
//! Both ways read one table ([`CHANGES`], [`Machine::row`]). A note of root ([`NOTES`]) says for each user what azci made and with which text, and what was there before: it is
//! written before the change, so that a line that breaks off can be taken back too. The way back goes from the last change to the first and touches
//! what the note says azci made, as long as it is still what azci made.

use std::{
    fs, io,
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};

use azlin_run_program::{Env, Program, Run, Time, SYSTEM};
use serde_json::{json, Value};

use crate::{
    own_box_access::{self, Access, Account, Lists, May, Named, OfTheKernel},
    own_box_program::{self, Original, Questions, RootsCopy, Unsigned, PROGRAM},
};

const RESTRICTED: &str = "/proc/sys/kernel/apparmor_restrict_unprivileged_userns";
const LOADED: &str = "/sys/kernel/security/apparmor/profiles";
const PROFILES: &str = "/etc/apparmor.d";
/// The name of the profile and of its file.
const PROFILE: &str = "azci-box";
const LINGERING: &str = "/var/lib/systemd/linger";
const DELEGATED: &str = "/etc/systemd/system/user@.service.d/azci.conf";
/// One file for each user whose jobs run in boxes here, by the number of the user.
const NOTES: &str = "/var/lib/azci-native-box";
/// The systemd of a user who was not logged in takes a moment to start.
const PATIENCE: Duration = Duration::from_secs(20);

/// Which way the changes go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Way {
    Make { whom: Whom, program: Which, open: Open, unsigned: Unsigned },
    TakeBack { whom: Whom },
}

/// Whose jobs are meant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Whom {
    /// Those of the account that typed sudo.
    WhoAsks,
    /// Those of the accounts with these names (`--for`).
    These(Vec<String>),
}

/// Who may start the copy of azci.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Open {
    /// The accounts whose jobs are meant, and the ones that could start it before.
    ToTheNamed,
    /// `--everyone`: every account of the machine.
    ToEveryone,
}

/// Which azci is copied to [`PROGRAM`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Which {
    /// The one that runs now.
    This,
    /// The one at this path. An azci that only root can write takes a newer one from the folder of a user so, and starts nothing of it as root.
    At(PathBuf),
}

impl Way {
    /// The words that ask for it, after `native box`.
    fn flags(&self) -> String {
        let these = |whom: &Whom| match whom {
            Whom::WhoAsks => String::new(),
            Whom::These(names) => names.iter().map(|name| format!(" --for {name}")).collect(),
        };
        match self {
            Way::Make { whom, program, open, unsigned } => {
                let from = match program {
                    Which::This => String::new(),
                    Which::At(path) => format!(" --from {}", path.display()),
                };
                let everyone = match open {
                    Open::ToTheNamed => "",
                    Open::ToEveryone => " --everyone",
                };
                let taken = match unsigned {
                    Unsigned::Refused => "",
                    Unsigned::Taken => " --unsigned",
                };
                format!("{from}{}{everyone}{taken}", these(whom))
            }
            Way::TakeBack { whom } => format!(" --undo{}", these(whom)),
        }
    }
}

/// One thing that the machine of an administrator gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    /// The copy of azci that makes the boxes.
    Program,
    /// It may make namespaces.
    Namespaces,
    /// The services of the user need no login.
    Lingering,
    /// Users may give out processors.
    Processors,
}

/// In the order in which they are made. The last one can be judged only when the services of the user run.
static CHANGES: [Change; 4] = [Change::Program, Change::Namespaces, Change::Lingering, Change::Processors];

impl Change {
    /// Its word in a note.
    fn word(self) -> &'static str {
        match self {
            Change::Program => "program",
            Change::Namespaces => "namespaces",
            Change::Lingering => "lingering",
            Change::Processors => "processors",
        }
    }
}

/// How a change is taken back.
enum Back {
    /// Its file goes, and that is all.
    TheFile,
    /// It reads the file of the change, so it comes first.
    ThenTheFile(Vec<String>),
    /// It looks at what is there without the file.
    AfterTheFile(Vec<String>),
    /// It takes the file away itself.
    Itself(Vec<String>),
}

/// What the file of a change holds.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Holds {
    /// This text, which azci writes.
    Text(String),
    /// A program: it is compared, and noted, by its sha384.
    Program,
    /// What the command of the change puts there.
    OfTheCommand,
}

/// A change on this machine, for both ways.
struct Row {
    change: Change,
    /// The file that is there when the change is made.
    file: PathBuf,
    holds: Holds,
    /// What is said before it is made, and when it is gone.
    gives: String,
    ends: String,
    /// The command after the file is there, if it takes one.
    make: Option<Vec<String>>,
    back: Back,
    /// A folder that is there for the file: without anything in it, it goes too.
    folder: Option<PathBuf>,
}

/// How a change stands before it is made.
#[derive(Debug, PartialEq, Eq)]
enum Stands {
    NotNeeded,
    There,
    Missing,
    /// Its file holds what azci did not write.
    Foreign,
}

/// What the note says of a change.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Noted {
    /// It was there before azci.
    Before,
    /// azci made it, with this text in its file, or with the program of this sha384.
    Made(String),
}

/// What became of a change on the way back.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Taken {
    Back,
    /// azci never made it, and it is not there.
    NeverMade,
    /// It was there before azci, so it stays.
    WasBefore,
    /// Somebody took it away already.
    Gone,
    /// The boxes of this user need it too. The way back of that user takes it.
    NeededBy(String),
    /// Somebody wrote into the file since.
    ChangedSince,
    /// It is there, and no note says who made it.
    NotNoted,
}

/// The note about one user.
#[derive(Debug, PartialEq, Eq)]
struct Note {
    user: String,
    changes: Vec<(Change, Noted)>,
}

impl Note {
    fn of(&self, change: Change) -> Option<&Noted> {
        self.changes.iter().find(|(there, _)| *there == change).map(|(_, noted)| noted)
    }

    fn put(&mut self, change: Change, noted: Noted) {
        self.leave_out(change);
        self.changes.push((change, noted));
    }

    fn leave_out(&mut self, change: Change) {
        self.changes.retain(|(there, _)| *there != change);
    }

    fn text(&self) -> String {
        let changes: serde_json::Map<String, Value> = self
            .changes
            .iter()
            .map(|(change, noted)| {
                let value = match noted {
                    Noted::Before => Value::Null,
                    Noted::Made(text) => Value::from(text.clone()),
                };
                (change.word().to_string(), value)
            })
            .collect();
        format!("{:#}\n", json!({"user": self.user, "changes": changes}))
    }

    fn read(text: &str) -> Option<Note> {
        let json: Value = serde_json::from_str(text).ok()?;
        let noted = json["changes"].as_object()?;
        if noted.keys().any(|word| CHANGES.iter().all(|change| change.word() != word)) {
            return None;
        }
        // in the order in which they are made: some builds of azci write them by the alphabet, others as they came
        let changes = CHANGES.into_iter().filter_map(|change| Some((change, noted.get(change.word())?))).map(|(change, value)| match value {
            Value::Null => Some((change, Noted::Before)),
            Value::String(text) => Some((change, Noted::Made(text.clone()))),
            Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_) => None,
        });
        Some(Note { user: json["user"].as_str()?.to_string(), changes: changes.collect::<Option<_>>()? })
    }
}

/// The profile: everything that the copy of azci may do already, and namespaces.
fn profile() -> String {
    format!(
        "# Written by `sudo azci native box`. The boxes of native jobs are made by this program without root: it needs namespaces of its own.\nabi <abi/4.0>,\ninclude <tunables/global>\n\nprofile {PROFILE} {PROGRAM} flags=(unconfined) {{\n  userns,\n}}\n"
    )
}

/// What stands at a path: no link is followed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    File,
    Folder,
    /// A link, or something else that is neither.
    Other,
}

/// An entry, whose it is, and its mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stood {
    entry: Entry,
    owner: u32,
    mode: u32,
}

/// Reads what stands at a path of this machine.
fn stood(path: &Path) -> io::Result<Stood> {
    let meta = fs::symlink_metadata(path)?;
    let entry = if meta.is_file() {
        Entry::File
    } else if meta.is_dir() {
        Entry::Folder
    } else {
        Entry::Other
    };
    #[cfg(unix)]
    let (owner, mode) = (std::os::unix::fs::MetadataExt::uid(&meta), std::os::unix::fs::MetadataExt::mode(&meta) & 0o7777);
    // only Linux gets here
    #[cfg(not(unix))]
    let (owner, mode) = (u32::MAX, 0o777);
    Ok(Stood { entry, owner, mode })
}

/// Whether nobody but root can write what lies at `path` or put something else in its place: it and each folder above it belong to root, no group and nobody
/// else writes there, and none of them is a link. What cannot be read is refused.
fn of_root_alone(path: &Path, is: Entry, look: &dyn Fn(&Path) -> io::Result<Stood>) -> Result<(), String> {
    let refused = |why: String| Err(format!("AppArmor would give the right to make namespaces to whatever lies at {PROGRAM}, and {why}. Only root may write there: look at it, and start this again"));
    for (at, part) in path.ancestors().enumerate() {
        let wanted = if at == 0 { is } else { Entry::Folder };
        let shown = part.display();
        match look(part) {
            Err(e) => return refused(format!("{shown} cannot be read ({e})")),
            Ok(Stood { entry, .. }) if entry != wanted => return refused(format!("{shown} is no {}", if wanted == Entry::File { "file" } else { "folder" })),
            Ok(Stood { owner, .. }) if owner != 0 => return refused(format!("{shown} belongs to the user {owner}")),
            // the sticky bit of /tmp is no help: a new entry there can be anybody's
            Ok(Stood { mode, .. }) if mode & 0o022 != 0 => return refused(format!("others than root write in {shown} (mode {mode:04o})")),
            Ok(_) => {}
        }
    }
    Ok(())
}

/// For one command of the set-up. systemd reads all its files again, which takes long on a machine with many.
static LONGEST: Duration = Duration::from_secs(5 * 60);

fn run(words: &[String]) -> Result<(), String> {
    let Some((program, rest)) = words.split_first() else { return Err("no program is named".to_string()) };
    let ran = Run::new(Program::named(program), rest, Env::ours(&[SYSTEM]), Time::AtMost(LONGEST)).run().map_err(|why| why.to_string())?;
    if ran.went_well() { Ok(()) } else { Err(format!("{} {}: {}", words.join(" "), ran.end, ran.err.text().trim())) }
}

fn put(path: &Path, text: &str) -> Result<(), String> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).map_err(|e| crate::fsio::io_error(folder, &e))?;
    }
    crate::fsio::write_whole(path, text)?;
    // everybody may read what the administrator changed
    #[cfg(unix)]
    fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o644)).map_err(|e| crate::fsio::io_error(path, &e))?;
    Ok(())
}

/// Which program becomes the copy of azci, what is asked about it, and who may start it.
struct Taking<'a> {
    original: Original,
    unsigned: Unsigned,
    open: Open,
    ask: Questions<'a>,
}

/// The program that the place gets: judged, and open to those that it is for.
struct Ready {
    sha384: String,
    access: Access,
    /// The copy beside the place, until it is put there.
    copy: Option<RootsCopy>,
}

/// The text of a file, or `None` when there is none.
fn text_of(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(crate::fsio::io_error(path, &e)),
    }
}

/// Takes a file away, and the folder that was there for it when nothing else is in it.
fn remove(file: &Path, folder: Option<&Path>) -> Result<(), String> {
    fs::remove_file(file).map_err(|e| crate::fsio::io_error(file, &e))?;
    match folder.map(|folder| (folder, fs::remove_dir(folder))) {
        Some((folder, Err(e))) if e.kind() != io::ErrorKind::DirectoryNotEmpty => Err(crate::fsio::io_error(folder, &e)),
        _ => Ok(()),
    }
}

/// The machine, and the user whose jobs run there. With several of them the command goes through its table for one after the other.
struct Machine<'a> {
    /// `/`; a test has a folder of its own.
    root: &'a Path,
    user: &'a str,
    uid: u32,
    /// Whose a path of the machine is: in a test nothing belongs to root.
    look: &'a dyn Fn(&Path) -> io::Result<Stood>,
    lists: &'a dyn Lists,
    patience: Duration,
    run: &'a mut dyn FnMut(&[String]) -> Result<(), String>,
    say: &'a mut dyn FnMut(&str),
}

impl<'a> Machine<'a> {
    fn at(&self, path: &str) -> PathBuf {
        self.root.join(path.trim_start_matches('/'))
    }

    /// The table: what a change is here, with both of its ways.
    fn row(&self, change: Change) -> Row {
        let words = |list: &[&str]| list.iter().map(|word| word.to_string()).collect::<Vec<_>>();
        let user = self.user;
        match change {
            Change::Program => {
                let file = self.at(PROGRAM);
                let shown = file.display().to_string();
                Row {
                    change,
                    holds: Holds::Program,
                    gives: format!("{shown}: the copy of azci that makes the boxes, which only root can write"),
                    ends: format!("{shown} is gone"),
                    make: None,
                    back: Back::TheFile,
                    folder: file.parent().map(Path::to_path_buf),
                    file,
                }
            }
            Change::Namespaces => {
                let file = self.at(PROFILES).join(PROFILE);
                let shown = file.display().to_string();
                Row {
                    change,
                    holds: Holds::Text(profile()),
                    gives: format!("{shown}: the program at {PROGRAM} may make namespaces, and so may what it starts"),
                    ends: format!("{shown} is gone: the program at {PROGRAM} may make no namespaces"),
                    make: Some(words(&["apparmor_parser", "--replace", &shown])),
                    back: Back::ThenTheFile(words(&["apparmor_parser", "--remove", &shown])),
                    file,
                    folder: None,
                }
            }
            Change::Lingering => Row {
                change,
                file: self.at(LINGERING).join(user),
                holds: Holds::OfTheCommand,
                gives: format!("the services of {user} go on when nobody is logged in"),
                ends: format!("the services of {user} end with the last login"),
                make: Some(words(&["loginctl", "enable-linger", user])),
                back: Back::Itself(words(&["loginctl", "disable-linger", user])),
                folder: None,
            },
            Change::Processors => {
                let file = self.at(DELEGATED);
                let shown = file.display().to_string();
                Row {
                    change,
                    holds: Holds::Text("# Written by `sudo azci native box`.\n[Service]\nDelegate=cpu cpuset io memory pids\n".to_string()),
                    gives: format!("{shown}: users give out processors to their services; it counts after the next start of the machine"),
                    ends: format!("{shown} is gone: users give out no processors; it counts after the next start of the machine"),
                    make: Some(words(&["systemctl", "daemon-reload"])),
                    back: Back::AfterTheFile(words(&["systemctl", "daemon-reload"])),
                    folder: file.parent().map(Path::to_path_buf),
                    file,
                }
            }
        }
    }

    /// What the systemd of the user may give out. The one of a user who was not logged in starts when [`Change::Lingering`] is made.
    fn given(&self) -> Result<String, String> {
        let file = self.at(&format!("/sys/fs/cgroup/user.slice/user-{0}.slice/user@{0}.service/cgroup.controllers", self.uid));
        let until = Instant::now() + self.patience;
        loop {
            match fs::read_to_string(&file) {
                Ok(text) => return Ok(text),
                Err(e) if Instant::now() > until => return Err(crate::fsio::io_error(&file, &e)),
                Err(_) => std::thread::sleep(Duration::from_millis(200)),
            }
        }
    }

    fn is_needed(&self, change: Change) -> Result<bool, String> {
        Ok(match change {
            Change::Program | Change::Namespaces => text_of(&self.at(RESTRICTED))?.is_some_and(|text| text.trim() == "1"),
            Change::Lingering => true,
            Change::Processors => !self.given()?.split_whitespace().any(|name| name == "cpu"),
        })
    }

    /// What the file of a change holds now, in the form that a note has it; `None` when it is not there.
    fn there(row: &Row) -> Result<Option<String>, String> {
        match row.holds {
            Holds::Program => own_box_program::digest(&row.file),
            Holds::Text(_) | Holds::OfTheCommand => text_of(&row.file),
        }
    }

    /// `wanted`: what the file is to hold, unless the command makes it.
    fn stands(&self, row: &Row, wanted: Option<&str>, note: &Note) -> Result<Stands, String> {
        if !self.is_needed(row.change)? {
            return Ok(Stands::NotNeeded);
        }
        Ok(match (Self::there(row)?, wanted) {
            (None, _) => Stands::Missing,
            (Some(_), None) => Stands::There,
            (Some(there), Some(wanted)) if there == wanted => Stands::There,
            // of another version of azci: this user or another one had it made
            (Some(there), Some(_)) => {
                let made = Noted::Made(there);
                let is_ours = note.of(row.change) == Some(&made) || self.others(row.change)?.iter().any(|(_, other)| other.of(row.change) == Some(&made));
                if is_ours { Stands::Missing } else { Stands::Foreign }
            }
        })
    }

    /// Says which profiles of azci 0.2 are there for other users. Each goes when its user runs this command, and somebody may never do it again.
    fn name_the_old_ones_of_others(&mut self) -> Result<(), String> {
        let folder = self.at(PROFILES);
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(crate::fsio::io_error(&folder, &e)),
        };
        let names = entries.map(|entry| entry.map(|entry| entry.file_name().to_string_lossy().into_owned())).collect::<io::Result<Vec<_>>>().map_err(|e| crate::fsio::io_error(&folder, &e))?;
        let uid_in = |name: &str| name.strip_prefix(PROFILE)?.strip_prefix('-')?.parse::<u32>().ok();
        let mut others: Vec<u32> = names.iter().filter_map(|name| uid_in(name)).filter(|uid| *uid != self.uid).collect();
        others.sort_unstable();
        for uid in others {
            let file = folder.join(format!("{PROFILE}-{uid}"));
            (self.say)(&format!("{} is still there: it gives a right to a program in the home folder of the user {uid}. sudo azci native box --for NAME, with the name of that user, takes it away", file.display()));
        }
        Ok(())
    }

    /// The profile that azci 0.2 wrote for each user. It names the azci in the home folder of the user, and every program of that user can put another one
    /// there, so it goes. Nobody but azci wrote it when the note has its text.
    fn end_the_old_profile(&mut self, file: &Path, note: &mut Note) -> Result<(), String> {
        self.name_the_old_ones_of_others()?;
        let name = format!("{PROFILE}-{}", self.uid);
        let old = self.at(PROFILES).join(&name);
        let shown = old.display().to_string();
        let Some(there) = text_of(&old)? else { return Ok(()) };
        if note.of(Change::Namespaces) != Some(&Noted::Made(there)) {
            (self.say)(&format!("{shown} stays, and azci has no note that it made it. It gives a right to a program that others than root may be able to write: look at it"));
            return Ok(());
        }
        (self.say)(&format!("{shown} goes: it gave the right to make namespaces to a program that others than root can write"));
        if self.is_loaded(&name)? {
            (self.run)(&["apparmor_parser".to_string(), "--remove".to_string(), shown])?;
        }
        remove(&old, None)?;
        note.leave_out(Change::Namespaces);
        put(file, &note.text())
    }

    /// The copy of azci, beside its place: judged, and said. Nothing of the machine is changed yet.
    fn copy(&mut self, taking: &Taking) -> Result<RootsCopy, String> {
        let place = self.at(PROGRAM);
        let folder = Path::new(PROGRAM).parent().unwrap_or(Path::new("/"));
        // the folder of the copy may be missing: it is made for root alone
        let first = if place.parent().is_some_and(Path::exists) { folder } else { folder.parent().unwrap_or(folder) };
        of_root_alone(first, Entry::Folder, self.look)?;
        let there = own_box_program::digest(&place)?;
        let (copy, program) = RootsCopy::beside(&place, &taking.original)?;
        let judged = copy.judged(&taking.original, &program, taking.unsigned, there.as_deref(), &taking.ask)?;
        (self.say)(&judged);
        Ok(copy)
    }

    /// Who may start the copy: the accounts that are meant now, and those that could start the one before. After `--everyone` those are the accounts that
    /// the notes name.
    fn access(&mut self, accounts: &[Account], open: Open) -> Result<Access, String> {
        match open {
            Open::ToEveryone => return Ok(Access::Everyone),
            Open::ToTheNamed => {}
        }
        let place = self.at(PROGRAM);
        let before = match own_box_program::digest(&place)? {
            Some(_) => own_box_access::of(&place, self.lists)?,
            None => Access::Named(Named::default()),
        };
        let mut named = match before {
            Access::Named(named) => named,
            Access::Everyone => {
                let noted = self.notes_of_others()?.into_iter().filter(|(_, note)| note.of(Change::Lingering).is_some());
                let mut users: Vec<(u32, String)> = noted.filter_map(|(file, note)| Some((file.file_name()?.to_str()?.parse().ok()?, note.user))).collect();
                users.extend(accounts.iter().map(|account| (account.uid, account.name.clone())));
                users.sort();
                let names: Vec<&str> = users.iter().map(|(_, name)| name.as_str()).collect();
                (self.say)(&format!("{}: until now every account of this machine could start it. From now on only these can: {}", place.display(), names.join(", ")));
                Named { users: users.iter().map(|(uid, _)| (*uid, May::Start)).collect(), ..Named::default() }
            }
        };
        named.users.extend(accounts.iter().map(|account| (account.uid, May::Start)));
        Ok(Access::Named(named))
    }

    /// The program for the place, or `None` where the machine asks for none. Nothing of the machine is changed yet.
    fn program(&mut self, accounts: &[Account], taking: &Taking) -> Result<Option<Ready>, String> {
        if !self.is_needed(Change::Program)? {
            return Ok(None);
        }
        let copy = self.copy(taking)?;
        let access = self.access(accounts, taking.open)?;
        copy.open_to(&access, self.lists)?;
        Ok(Some(Ready { sha384: copy.sha384.clone(), access, copy: Some(copy) }))
    }

    /// Makes the machine ready for the jobs of each of these accounts. The program is looked at once.
    fn make_for(&mut self, accounts: &'a [Account], taking: &Taking) -> Result<(), String> {
        // before the first change: a machine that is half ready helps nobody
        let mut program = self.program(accounts, taking)?;
        for account in accounts {
            (self.user, self.uid) = (account.name.as_str(), account.uid);
            self.make(program.as_mut())?;
        }
        Ok(())
    }

    /// The account of this machine is not among those any more that may start the copy, which stays for others.
    fn end_access(&mut self, copy: &Path) -> Result<(), String> {
        let mut named = match own_box_access::of(copy, self.lists)? {
            Access::Everyone => {
                (self.say)(&format!("{}: every account of this machine can start it, so {} still can", copy.display(), self.user));
                return Ok(());
            }
            Access::Named(named) => named,
        };
        match named.users.get(&self.uid) {
            Some(May::Start) => {}
            // the administrator shut this account out by hand: without that line it could start the copy through one of its groups
            Some(May::Nothing) | None => return Ok(()),
        }
        named.users.remove(&self.uid);
        own_box_access::give(copy, &Access::Named(named), self.lists)?;
        (self.say)(&format!("{}: {} cannot start it any more", copy.display(), self.user));
        Ok(())
    }

    fn note_file(&self) -> PathBuf {
        self.at(NOTES).join(self.uid.to_string())
    }

    fn note(&self, file: &Path) -> Result<Option<Note>, String> {
        text_of(file)?.map(|text| Note::read(&text).ok_or_else(|| format!("{}: this note of azci cannot be read, so nobody knows what azci changed", file.display()))).transpose()
    }

    fn make(&mut self, mut program: Option<&mut Ready>) -> Result<(), String> {
        let file = self.note_file();
        let mut note = self.note(&file)?.unwrap_or(Note { user: self.user.to_string(), changes: Vec::new() });
        put(&file, &note.text())?;
        self.end_the_old_profile(&file, &mut note)?;
        for change in CHANGES {
            let row = self.row(change);
            let wanted = match &row.holds {
                Holds::Text(text) => Some(text.clone()),
                Holds::Program => program.as_ref().map(|program| program.sha384.clone()),
                Holds::OfTheCommand => None,
            };
            match self.stands(&row, wanted.as_deref(), &note)? {
                Stands::NotNeeded => continue,
                Stands::Foreign => return Err(format!("{} holds what azci did not write: look at it, and take it away before you start this again", row.file.display())),
                Stands::There => {
                    (self.say)(&format!("{}: it is so already", row.gives));
                    if note.of(change).is_none() {
                        note.put(change, Noted::Before);
                        put(&file, &note.text())?;
                    }
                }
                Stands::Missing => {
                    (self.say)(&row.gives);
                    note.put(change, Noted::Made(wanted.unwrap_or_default()));
                    put(&file, &note.text())?;
                    match &row.holds {
                        Holds::Text(text) => put(&row.file, text)?,
                        Holds::Program => {
                            if let Some(copy) = program.as_mut().and_then(|program| program.copy.take()) {
                                copy.put(&row.file)?;
                                self.made_by_this_one(change)?;
                            }
                        }
                        Holds::OfTheCommand => {}
                    }
                }
            }
            // before the profile gives it a right, and also when it was there
            if let (Change::Program, Some(program)) = (change, program.as_ref()) {
                of_root_alone(Path::new(PROGRAM), Entry::File, self.look)?;
                if own_box_access::of(&row.file, self.lists)? != program.access {
                    own_box_access::give(&row.file, &program.access, self.lists)?;
                }
                (self.say)(&match program.access {
                    Access::Everyone => format!("{}: every account of this machine can start it", row.file.display()),
                    Access::Named(_) => format!("{}: {} can start it, and no account can that you did not name", row.file.display(), self.user),
                });
            }
            if let Some(command) = &row.make {
                (self.run)(command)?;
            }
        }
        Ok(())
    }

    /// The file of a change is another one now, and the note of this user has it: the notes of the others no longer say that azci made theirs.
    fn made_by_this_one(&self, change: Change) -> Result<(), String> {
        for (theirs, mut other) in self.others(change)? {
            if matches!(other.of(change), Some(Noted::Made(_))) {
                other.leave_out(change);
                put(&theirs, &other.text())?;
            }
        }
        Ok(())
    }

    /// The other users whose boxes need the change too, each with the file of the note about that user.
    fn others(&self, change: Change) -> Result<Vec<(PathBuf, Note)>, String> {
        match change {
            Change::Lingering => Ok(Vec::new()),
            Change::Program | Change::Namespaces | Change::Processors => self.notes_of_others(),
        }
    }

    /// The notes about the other users, each with its file.
    fn notes_of_others(&self) -> Result<Vec<(PathBuf, Note)>, String> {
        let mut all = Vec::new();
        let folder = self.at(NOTES);
        let failed = |e: io::Error| crate::fsio::io_error(&folder, &e);
        let entries = match fs::read_dir(&folder) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(all),
            entries => entries.map_err(failed)?,
        };
        for entry in entries {
            let file = entry.map_err(failed)?.path();
            if file != self.note_file() {
                all.extend(self.note(&file)?.map(|note| (file, note)));
            }
        }
        Ok(all)
    }

    /// Whether AppArmor holds the profile `name`. Where nobody can say it, it is taken for held, and the command answers.
    fn is_loaded(&self, name: &str) -> Result<bool, String> {
        let name = format!("{name} ");
        Ok(text_of(&self.at(LOADED))?.is_none_or(|text| text.lines().any(|line| line.starts_with(&name))))
    }

    /// Takes one change back that azci made.
    fn take(&mut self, row: &Row) -> Result<(), String> {
        let folder = row.folder.as_deref();
        match &row.back {
            Back::TheFile => remove(&row.file, folder),
            Back::ThenTheFile(command) => {
                if self.is_loaded(PROFILE)? {
                    (self.run)(command)?;
                }
                remove(&row.file, folder)
            }
            Back::AfterTheFile(command) => {
                remove(&row.file, folder)?;
                (self.run)(command)
            }
            Back::Itself(command) => (self.run)(command),
        }
    }

    fn take_back(&mut self) -> Result<Vec<(Change, Taken)>, String> {
        let file = self.note_file();
        let noted = self.note(&file)?;
        let was_noted = noted.is_some();
        let mut note = noted.unwrap_or(Note { user: self.user.to_string(), changes: Vec::new() });
        self.end_the_old_profile(&file, &mut note)?;
        let mut all = Vec::new();
        for change in CHANGES.into_iter().rev() {
            let row = self.row(change);
            let taken = match (note.of(change).cloned(), Self::there(&row)?) {
                (None, None) => Taken::NeverMade,
                (None, Some(_)) => match self.others(change)?.into_iter().find(|(_, other)| matches!(other.of(change), Some(Noted::Made(_)))) {
                    Some((_, other)) => Taken::NeededBy(other.user),
                    None => Taken::NotNoted,
                },
                (Some(_), None) => Taken::Gone,
                (Some(Noted::Before), Some(_)) => Taken::WasBefore,
                (Some(Noted::Made(text)), Some(there)) if row.holds != Holds::OfTheCommand && there != text => Taken::ChangedSince,
                (Some(made @ Noted::Made(_)), Some(_)) => match self.others(change)?.into_iter().next() {
                    Some((theirs, mut other)) => {
                        other.put(change, made);
                        put(&theirs, &other.text())?;
                        Taken::NeededBy(other.user)
                    }
                    None => {
                        self.take(&row)?;
                        Taken::Back
                    }
                },
            };
            let shown = row.file.display();
            (self.say)(&match &taken {
                Taken::Back => row.ends.clone(),
                Taken::NeverMade => format!("{shown} is not there, and azci never made it"),
                Taken::WasBefore => format!("{shown} was there before azci: it stays"),
                Taken::Gone => format!("{shown} is gone already"),
                Taken::NeededBy(other) => format!("{shown} stays: the boxes of {other} need it, and `azci native box --undo` of {other} takes it back"),
                Taken::ChangedSince => format!("{shown} stays: somebody changed it since azci wrote it"),
                Taken::NotNoted => format!("{shown} stays: azci has no note that it made it"),
            });
            // the copy stays for the others, and not for this account
            match (change, &taken) {
                (Change::Program, Taken::NeededBy(_) | Taken::WasBefore) => self.end_access(&row.file)?,
                (Change::Program, Taken::Back | Taken::NeverMade | Taken::Gone | Taken::ChangedSince | Taken::NotNoted) => {}
                (Change::Namespaces | Change::Lingering | Change::Processors, _) => {}
            }
            // what stays because of somebody else keeps its line in the note
            match taken {
                Taken::ChangedSince | Taken::NotNoted => {}
                Taken::Back | Taken::NeverMade | Taken::WasBefore | Taken::Gone | Taken::NeededBy(_) => {
                    note.leave_out(change);
                    if was_noted {
                        put(&file, &note.text())?;
                    }
                }
            }
            all.push((change, taken));
        }
        if was_noted && note.changes.is_empty() {
            remove(&file, file.parent())?;
        }
        Ok(all)
    }
}

/// How the way back ended: whether something stays that azci may have made.
fn exit_of(all: &[(Change, Taken)]) -> u8 {
    let stays = |taken: &Taken| match taken {
        Taken::ChangedSince | Taken::NotNoted => true,
        Taken::Back | Taken::NeverMade | Taken::WasBefore | Taken::Gone | Taken::NeededBy(_) => false,
    };
    if all.iter().any(|(_, taken)| stays(taken)) { crate::end::LEFT_OUT_EXIT } else { 0 }
}

/// What the arguments ask for, if it is this: the command opens no folder of azci, since it runs as root for somebody else.
pub fn asked(args: &[String]) -> Option<Way> {
    enum Goes {
        There,
        Back,
    }
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let ["native", "box", given @ ..] = words.as_slice() else { return None };
    let mut rest = given;
    let (mut goes, mut names, mut program, mut open, mut unsigned) = (Goes::There, Vec::new(), Which::This, Open::ToTheNamed, Unsigned::Refused);
    loop {
        rest = match rest {
            [] => break,
            ["--undo", more @ ..] if matches!(goes, Goes::There) => {
                goes = Goes::Back;
                more
            }
            ["--for", name, more @ ..] => {
                names.push(name.to_string());
                more
            }
            ["--from", path, more @ ..] if program == Which::This => {
                program = Which::At(PathBuf::from(path));
                more
            }
            ["--everyone", more @ ..] if open == Open::ToTheNamed => {
                open = Open::ToEveryone;
                more
            }
            ["--unsigned", more @ ..] if unsigned == Unsigned::Refused => {
                unsigned = Unsigned::Taken;
                more
            }
            _ => return None,
        };
    }
    let whom = if names.is_empty() { Whom::WhoAsks } else { Whom::These(names) };
    match goes {
        Goes::There => Some(Way::Make { whom, program, open, unsigned }),
        Goes::Back if program == Which::This && open == Open::ToTheNamed && unsigned == Unsigned::Refused => Some(Way::TakeBack { whom }),
        Goes::Back => None,
    }
}

/// Opens the program that is copied. What runs now is read from the running program itself: another one may lie at its path meanwhile.
fn original(program: Which, own: PathBuf) -> Result<Original, String> {
    let (path, file) = match program {
        Which::This => {
            let file = fs::File::open("/proc/self/exe").map_err(|e| crate::fsio::io_error(&own, &e))?;
            (own, file)
        }
        Which::At(path) if path.is_absolute() && path.components().all(|part| matches!(part, Component::RootDir | Component::Normal(_))) => {
            let file = crate::own_jail::opened(&path).map_err(|why| format!("{why}. --from takes the path of the program itself, without a link on the way"))?;
            (path, file)
        }
        Which::At(path) => return Err(format!("{}: --from takes the whole path of the program", path.display())),
    };
    match file.metadata() {
        Ok(meta) if meta.is_file() => Ok(Original { path, file }),
        Ok(_) => Err(format!("{} is no file", path.display())),
        Err(e) => Err(crate::fsio::io_error(&path, &e)),
    }
}

/// ` --for ada`, for the account that runs this: what the administrator has to add for it. Without a name in the system it is empty, and then the line is
/// for whoever types it.
pub fn for_this_account() -> String {
    Account::name_of(crate::native_linux::current_uid()).and_then(|name| Account::named(&name).ok()).map_or(String::new(), |account| format!(" --for {}", account.name))
}

/// What `azci native box` says to an account that is not root: who may start the copy. `access` is `None` where there is no copy.
fn who_may(access: Option<&Access>, may_this_one: bool, name_of: &dyn Fn(u32) -> Option<String>, sudo: &str) -> String {
    let named = match access {
        None => return format!("no account can start native jobs here yet. The administrator of the machine changes that once: {sudo}"),
        Some(Access::Everyone) => return format!("{PROGRAM} makes the boxes of native jobs here, and every account of this machine can start it"),
        Some(Access::Named(named)) => named,
    };
    let start = |may: &May| *may == May::Start;
    let users = named.users.iter().filter(|(_, may)| start(may)).map(|(uid, _)| name_of(*uid).unwrap_or_else(|| format!("the account {uid}")));
    let groups = named.groups.iter().filter(|(_, may)| start(may)).map(|(gid, _)| format!("the members of the group {gid}"));
    let all: Vec<String> = ["root".to_string()].into_iter().chain(users).chain(groups).collect();
    let mut said = format!("{PROGRAM} makes the boxes of native jobs here. Who can start it: {}", all.join(", "));
    if !may_this_one {
        said.push_str(&format!("\nThis account cannot. The administrator of the machine changes that: {sudo}"));
    }
    said
}

/// Shows who may start the copy of this machine.
fn show(own: &Path) -> Result<u8, String> {
    let place = Path::new(PROGRAM);
    let access = match fs::symlink_metadata(place) {
        Ok(_) => Some(own_box_access::of(place, &OfTheKernel)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(crate::fsio::io_error(place, &e)),
    };
    if access.is_none() && text_of(Path::new(RESTRICTED))?.is_none_or(|text| text.trim() != "1") {
        crate::say("AppArmor asks for no profile on this machine, so every account makes the boxes of its native jobs with its own azci");
        return Ok(0);
    }
    let may_this_one = access.as_ref().is_some_and(|access| access.lets(crate::native_linux::current_uid(), &own_box_access::own_groups()));
    let program = if access.is_some() { place } else { own };
    crate::say(&who_may(access.as_ref(), may_this_one, &Account::name_of, &format!("sudo {} native box{}", program.display(), for_this_account())));
    Ok(0)
}

/// The accounts that are meant.
fn accounts(whom: &Whom) -> Result<Vec<Account>, String> {
    let names = match whom {
        Whom::These(names) => return names.iter().map(|name| Account::named(name)).collect(),
        Whom::WhoAsks => (std::env::var("SUDO_USER").ok(), std::env::var("SUDO_UID").ok().and_then(|uid| uid.parse::<u32>().ok())),
    };
    let (Some(name), Some(uid)) = names else { return Err("say whose jobs run here: --for NAME, or start it with sudo from that account".to_string()) };
    Account::new(&name, uid).map(|account| vec![account]).map_err(|why| format!("{why}. --for NAME says whose jobs run here"))
}

pub fn command(way: Way) -> Result<u8, String> {
    if !cfg!(target_os = "linux") {
        return Err("only Linux makes these boxes".to_string());
    }
    let own = std::env::current_exe().and_then(fs::canonicalize).map_err(|e| format!("where this program is: {e}"))?;
    if crate::native_linux::current_uid() != 0 {
        // without a word more it changes nothing, so it needs no administrator
        if way.flags().is_empty() {
            return show(&own);
        }
        return Err(format!("this is for the administrator of the machine: sudo {} native box{}", own.display(), way.flags()));
    }
    let accounts = accounts(match &way {
        Way::Make { whom, .. } | Way::TakeBack { whom } => whom,
    })?;
    let Some(first) = accounts.first() else { return Err("nobody is named".to_string()) };
    let mut machine = Machine { root: Path::new("/"), user: &first.name, uid: first.uid, look: &stood, lists: &OfTheKernel, patience: PATIENCE, run: &mut run, say: &mut |text| crate::say(text) };
    match way {
        Way::Make { whom: _, program, open, unsigned } => {
            let ask = Questions { signature: &own_box_program::signature, version: &own_box_program::version };
            machine.make_for(&accounts, &Taking { original: original(program, own)?, unsigned, open, ask })?;
            crate::say("this machine is ready for the boxes of native jobs");
            Ok(0)
        }
        Way::TakeBack { whom: _ } => {
            let mut all = Vec::new();
            for account in &accounts {
                (machine.user, machine.uid) = (account.name.as_str(), account.uid);
                all.extend(machine.take_back()?);
            }
            Ok(exit_of(&all))
        }
    }
}

#[cfg(test)]
#[path = "own_box_setup_test.rs"]
mod tests;
