//! `azci native box`: what a machine needs once, by its administrator, before azci can make the boxes of native jobs without a right on it.
//! `azci native box --undo` takes it back.
//!
//! Ubuntu lets a program without rights make namespaces only when AppArmor has a profile for it: the profile names this azci, for the user who
//! called sudo, and nothing else. Whatever lies at that path has the right, and what it starts can have it too. So azci has to lie where only root
//! writes (`/usr/local/bin`): for a program that somebody else could write or swap there is no profile ([`of_root_alone`]). The other two are settings
//! of systemd: the services of the user go on when nobody is logged in, and the user may give out the processors. Each change is said before it is
//! made, and what is there already is left alone.
//!
//! Both ways read one table ([`CHANGES`], [`Machine::row`]). A note of root ([`NOTES`]) says for each user what azci made and with which text, and what was there before: it is
//! written before the change, so that a line that breaks off can be taken back too. The way back goes from the last change to the first and touches
//! what the note says azci made, as long as it is still what azci made.

use std::{
    fs, io,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use serde_json::{json, Value};

const RESTRICTED: &str = "/proc/sys/kernel/apparmor_restrict_unprivileged_userns";
const LOADED: &str = "/sys/kernel/security/apparmor/profiles";
const PROFILES: &str = "/etc/apparmor.d";
const LINGERING: &str = "/var/lib/systemd/linger";
const DELEGATED: &str = "/etc/systemd/system/user@.service.d/azci.conf";
/// One file for each user whose jobs run in boxes here, by the number of the user.
const NOTES: &str = "/var/lib/azci-native-box";
/// The systemd of a user who was not logged in takes a moment to start.
const PATIENCE: Duration = Duration::from_secs(20);

/// Which way the changes go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Make,
    TakeBack,
}

/// One thing that the machine of an administrator gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    /// The program may make namespaces.
    Namespaces,
    /// The services of the user need no login.
    Lingering,
    /// Users may give out processors.
    Processors,
}

/// In the order in which they are made. The last one can be judged only when the services of the user run.
static CHANGES: [Change; 3] = [Change::Namespaces, Change::Lingering, Change::Processors];

impl Change {
    /// Its word in a note.
    fn word(self) -> &'static str {
        match self {
            Change::Namespaces => "namespaces",
            Change::Lingering => "lingering",
            Change::Processors => "processors",
        }
    }
}

/// The command that takes a change back.
enum Back {
    /// It reads the file of the change, so it comes first.
    ThenTheFile(Vec<String>),
    /// It looks at what is there without the file.
    AfterTheFile(Vec<String>),
    /// It takes the file away itself.
    Itself(Vec<String>),
}

/// A change on this machine, for both ways.
struct Row {
    change: Change,
    /// The file that is there when the change is made.
    file: PathBuf,
    /// Its text; `None` when the command makes the file.
    text: Option<String>,
    /// What is said before it is made, and when it is gone.
    gives: String,
    ends: String,
    make: Vec<String>,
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
    /// azci made it, with this text in its file.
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
        let changes = json["changes"].as_object()?.iter().map(|(word, value)| {
            let change = CHANGES.into_iter().find(|change| change.word() == word)?;
            match value {
                Value::Null => Some((change, Noted::Before)),
                Value::String(text) => Some((change, Noted::Made(text.clone()))),
                Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_) => None,
            }
        });
        Some(Note { user: json["user"].as_str()?.to_string(), changes: changes.collect::<Option<_>>()? })
    }
}

/// The profile: everything that this program may do already, and namespaces.
fn profile(name: &str, program: &str) -> String {
    format!(
        "# Written by `sudo azci native box`. The boxes of native jobs are made by this program without root: it needs namespaces of its own.\nabi <abi/4.0>,\ninclude <tunables/global>\n\nprofile {name} {program} flags=(unconfined) {{\n  userns,\n}}\n"
    )
}

/// A path that means the same in the language of AppArmor.
fn plain(program: &Path) -> Result<&str, String> {
    program
        .to_str()
        .filter(|path| path.starts_with('/') && path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._+-".contains(&b)))
        .ok_or_else(|| format!("{}: AppArmor has a meaning of its own for a sign in this path; put azci into another folder", program.display()))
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

/// Whether nobody but root can write the program or put another one in its place: the file and each folder above it belong to root, no group and nobody else
/// writes there, and none of them is a link. What cannot be read is refused.
fn of_root_alone(program: &Path, look: &dyn Fn(&Path) -> io::Result<Stood>) -> Result<(), String> {
    let refused = |why: String| {
        Err(format!(
            "{}: AppArmor would give the right to make namespaces to whatever lies at this path, and {why}. Put azci into a folder in which only root writes, for example /usr/local/bin, and start it there",
            program.display()
        ))
    };
    for (at, part) in program.ancestors().enumerate() {
        let wanted = if at == 0 { Entry::File } else { Entry::Folder };
        let shown = part.display();
        match look(part) {
            Err(e) => return refused(format!("{shown} cannot be read ({e})")),
            Ok(Stood { entry, .. }) if entry != wanted => return refused(format!("{shown} is no {}", if at == 0 { "file" } else { "folder" })),
            Ok(Stood { owner, .. }) if owner != 0 => return refused(format!("{shown} belongs to the user {owner}")),
            // the sticky bit of /tmp is no help: a new entry there can be anybody's
            Ok(Stood { mode, .. }) if mode & 0o022 != 0 => return refused(format!("others than root write in {shown} (mode {mode:04o})")),
            Ok(_) => {}
        }
    }
    Ok(())
}

fn run(words: &[String]) -> Result<(), String> {
    let out = Command::new(&words[0]).args(&words[1..]).stdin(Stdio::null()).output().map_err(|e| format!("{}: {e}", words[0]))?;
    if out.status.success() { Ok(()) } else { Err(format!("{}: {}", words.join(" "), String::from_utf8_lossy(&out.stderr).trim())) }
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

/// The machine, and the user whose jobs run there.
struct Machine<'a> {
    /// `/`; a test has a folder of its own.
    root: &'a Path,
    user: &'a str,
    uid: u32,
    program: &'a str,
    /// What stands at a path of the machine: for the program, whose folders are those of the machine in a test too.
    look: &'a dyn Fn(&Path) -> io::Result<Stood>,
    patience: Duration,
    run: &'a mut dyn FnMut(&[String]) -> Result<(), String>,
    say: &'a mut dyn FnMut(&str),
}

impl Machine<'_> {
    fn at(&self, path: &str) -> PathBuf {
        self.root.join(path.trim_start_matches('/'))
    }

    /// The table: what a change is here, with both of its ways.
    fn row(&self, change: Change) -> Row {
        let words = |list: &[&str]| list.iter().map(|word| word.to_string()).collect::<Vec<_>>();
        let Machine { user, uid, program, .. } = self;
        match change {
            Change::Namespaces => {
                let name = format!("azci-box-{uid}");
                let file = self.at(PROFILES).join(&name);
                let shown = file.display().to_string();
                Row {
                    change,
                    text: Some(profile(&name, program)),
                    gives: format!("{shown}: the program at {program} may make namespaces, and what it starts"),
                    ends: format!("{shown} is gone: the program at {program} may make no namespaces"),
                    make: words(&["apparmor_parser", "--replace", &shown]),
                    back: Back::ThenTheFile(words(&["apparmor_parser", "--remove", &shown])),
                    file,
                    folder: None,
                }
            }
            Change::Lingering => Row {
                change,
                file: self.at(LINGERING).join(user),
                text: None,
                gives: format!("the services of {user} go on when nobody is logged in"),
                ends: format!("the services of {user} end with the last login"),
                make: words(&["loginctl", "enable-linger", user]),
                back: Back::Itself(words(&["loginctl", "disable-linger", user])),
                folder: None,
            },
            Change::Processors => {
                let file = self.at(DELEGATED);
                let shown = file.display().to_string();
                Row {
                    change,
                    text: Some("# Written by `sudo azci native box`.\n[Service]\nDelegate=cpu cpuset io memory pids\n".to_string()),
                    gives: format!("{shown}: users give out processors to their services; it counts after the next start of the machine"),
                    ends: format!("{shown} is gone: users give out no processors; it counts after the next start of the machine"),
                    make: words(&["systemctl", "daemon-reload"]),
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
            Change::Namespaces => text_of(&self.at(RESTRICTED))?.is_some_and(|text| text.trim() == "1"),
            Change::Lingering => true,
            Change::Processors => !self.given()?.split_whitespace().any(|name| name == "cpu"),
        })
    }

    fn stands(&self, row: &Row, note: &Note) -> Result<Stands, String> {
        if !self.is_needed(row.change)? {
            return Ok(Stands::NotNeeded);
        }
        Ok(match (text_of(&row.file)?, &row.text) {
            (None, _) => Stands::Missing,
            (Some(_), None) => Stands::There,
            (Some(there), Some(wanted)) if there == *wanted => Stands::There,
            // for a program in another place, or of another version
            (Some(there), Some(_)) if note.of(row.change) == Some(&Noted::Made(there.clone())) => Stands::Missing,
            (Some(_), Some(_)) => Stands::Foreign,
        })
    }

    fn note_file(&self) -> PathBuf {
        self.at(NOTES).join(self.uid.to_string())
    }

    fn note(&self, file: &Path) -> Result<Option<Note>, String> {
        text_of(file)?.map(|text| Note::read(&text).ok_or_else(|| format!("{}: this note of azci cannot be read, so nobody knows what azci changed", file.display()))).transpose()
    }

    fn make(&mut self) -> Result<(), String> {
        // before the first change: a machine that is half ready helps nobody
        if self.is_needed(Change::Namespaces)? {
            of_root_alone(Path::new(self.program), self.look)?;
        }
        let file = self.note_file();
        let mut note = self.note(&file)?.unwrap_or(Note { user: self.user.to_string(), changes: Vec::new() });
        put(&file, &note.text())?;
        for change in CHANGES {
            let row = self.row(change);
            match self.stands(&row, &note)? {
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
                    note.put(change, Noted::Made(row.text.clone().unwrap_or_default()));
                    put(&file, &note.text())?;
                    if let Some(text) = &row.text {
                        put(&row.file, text)?;
                    }
                }
            }
            (self.run)(&row.make)?;
        }
        Ok(())
    }

    /// The other users whose boxes need the change too, each with the file of the note about that user.
    fn others(&self, change: Change) -> Result<Vec<(PathBuf, Note)>, String> {
        let mut all = Vec::new();
        match change {
            Change::Namespaces | Change::Lingering => return Ok(all),
            Change::Processors => {}
        }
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

    /// Whether AppArmor holds the profile. Where nobody can say it, it is taken for held, and the command answers.
    fn is_loaded(&self) -> Result<bool, String> {
        let name = format!("azci-box-{} ", self.uid);
        Ok(text_of(&self.at(LOADED))?.is_none_or(|text| text.lines().any(|line| line.starts_with(&name))))
    }

    /// Takes one change back that azci made.
    fn take(&mut self, row: &Row) -> Result<(), String> {
        let folder = row.folder.as_deref();
        match &row.back {
            Back::ThenTheFile(command) => {
                if self.is_loaded()? {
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
        let mut all = Vec::new();
        for change in CHANGES.into_iter().rev() {
            let row = self.row(change);
            let taken = match (note.of(change).cloned(), text_of(&row.file)?) {
                (None, None) => Taken::NeverMade,
                (None, Some(_)) => match self.others(change)?.into_iter().find(|(_, other)| matches!(other.of(change), Some(Noted::Made(_)))) {
                    Some((_, other)) => Taken::NeededBy(other.user),
                    None => Taken::NotNoted,
                },
                (Some(_), None) => Taken::Gone,
                (Some(Noted::Before), Some(_)) => Taken::WasBefore,
                (Some(Noted::Made(text)), Some(there)) if row.text.is_some() && there != text => Taken::ChangedSince,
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

/// The program whose jobs run in boxes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum For {
    /// The one that runs now.
    This,
    /// The one at this path: root runs a copy of its own, since the user may write the file there. The path is taken as it stands, and a link on the way is
    /// refused where the program needs a profile ([`of_root_alone`]).
    At(PathBuf),
}

/// What the arguments ask for, if it is this: the command opens no folder of azci, since it runs as root for somebody else.
pub fn asked(args: &[String]) -> Option<(Way, For)> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["native", "box"] => Some((Way::Make, For::This)),
        ["native", "box", "--for", path] => Some((Way::Make, For::At(PathBuf::from(path)))),
        ["native", "box", "--undo"] => Some((Way::TakeBack, For::This)),
        _ => None,
    }
}

pub fn command(way: Way, program: For) -> Result<u8, String> {
    let own = match program {
        For::This => std::env::current_exe().and_then(fs::canonicalize).map_err(|e| format!("where this program is: {e}"))?,
        For::At(path) if path.is_absolute() && path.components().all(|part| matches!(part, Component::RootDir | Component::Normal(_))) => path,
        For::At(path) => return Err(format!("{}: --for takes the whole path of the program", path.display())),
    };
    if !cfg!(target_os = "linux") {
        return Err("only Linux makes these boxes".to_string());
    }
    let words = match way {
        Way::Make => "native box",
        Way::TakeBack => "native box --undo",
    };
    if crate::native_linux::current_uid() != 0 {
        return Err(format!("this is for the administrator of the machine: sudo {} {words}", own.display()));
    }
    let user = std::env::var("SUDO_USER").ok().filter(|user| !user.is_empty() && user != "root" && !user.starts_with(['.', '-']) && user.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)));
    let uid = std::env::var("SUDO_UID").ok().and_then(|uid| uid.parse::<u32>().ok()).filter(|uid| *uid != 0);
    let (Some(user), Some(uid)) = (user, uid) else { return Err("start it with sudo as the user whose jobs run here: it is for that user".to_string()) };
    let mut machine = Machine { root: Path::new("/"), user: &user, uid, program: plain(&own)?, look: &stood, patience: PATIENCE, run: &mut run, say: &mut |text| crate::say(text) };
    match way {
        Way::Make => {
            machine.make()?;
            crate::say("this machine is ready for the boxes of native jobs");
            Ok(0)
        }
        Way::TakeBack => Ok(exit_of(&machine.take_back()?)),
    }
}

#[cfg(test)]
#[path = "own_box_setup_test.rs"]
mod tests;
