//! The user of native jobs on a Mac: an account without a home, a password or a key, which owns nothing but what its jobs write.
//!
//! The administrator of the Mac makes it once, with the lines of `azci native setup --print`. azci starts the programs of a job as this user through
//! `sudo`, which that set-up opens for this one account and for nobody else. The account runs one job at a time, so whatever runs as it belongs to that
//! job, also a program that left its process group, and "end everything of this user" ends the job.

use std::{fmt, path::{Path, PathBuf}, process::{Command, Stdio}};

/// The names of accounts of the system begin with a line below, and no person has one of these.
pub static NAME: &str = "_azcijob";
/// The folder where the files of a job lie while it runs. It belongs to the user of azci, and the job user may go through it and not look into it.
pub static PLACE: &str = "/private/var/azci-job";
static SUDO: &str = "/usr/bin/sudo";
/// Groups that open something of the machine or of a person.
static CLOSED_GROUPS: [&str; 5] = ["admin", "wheel", "staff", "_developer", "com.apple.access_ssh"];

/// The account, looked at and tried.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobUser {
    pub uid: u32,
    pub place: PathBuf,
}

/// Why the jobs have no user of their own here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lack {
    /// Another system.
    System,
    NoAccount,
    /// The account is root or the person: the end of all its programs would end theirs.
    SameUser { uid: u32 },
    /// It is in a group that opens too much.
    Group(String),
    /// `sudo` does not start a program as this user.
    NoRight,
    /// The folder of the jobs is not as it was made.
    Place { path: PathBuf, why: PlaceIs },
    /// The system does not say it.
    NoAnswer(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceIs {
    Missing,
    NoFolder,
    /// It belongs to another user than the one of azci.
    OfAnother,
    /// Another group than the one of the account.
    OtherGroup,
    /// Others can look into it or write there.
    TooOpen { mode: u32 },
}

impl fmt::Display for Lack {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Lack::System => f.write_str("only a Mac has it"),
            Lack::NoAccount => write!(f, "the account {NAME} is not there. The administrator makes it once: azci native setup --print"),
            Lack::SameUser { uid } => write!(f, "the account {NAME} has the number {uid}, which is that of root or of azci"),
            Lack::Group(name) => write!(f, "the account {NAME} is in the group {name}, which opens too much"),
            Lack::NoRight => write!(f, "azci may not start programs as {NAME}. The administrator opens that once: azci native setup --print"),
            Lack::Place { path, why } => write!(f, "{} {why}", path.display()),
            Lack::NoAnswer(why) => write!(f, "the system does not say who {NAME} is: {why}"),
        }
    }
}

impl fmt::Display for PlaceIs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlaceIs::Missing => f.write_str("is not there. The administrator makes it once: azci native setup --print"),
            PlaceIs::NoFolder => f.write_str("is no folder"),
            PlaceIs::OfAnother => f.write_str("belongs to another user"),
            PlaceIs::OtherGroup => write!(f, "does not belong to the group {NAME}"),
            PlaceIs::TooOpen { mode } => write!(f, "has the mode {mode:o} instead of 710"),
        }
    }
}

/// What the system says of the account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    pub uid: u32,
    pub gid: u32,
    pub groups: Vec<String>,
}

/// Whether an account may run jobs beside the user `me`.
pub fn judge(said: &Said, me: u32) -> Result<(), Lack> {
    if said.uid == 0 || said.uid == me {
        return Err(Lack::SameUser { uid: said.uid });
    }
    match said.groups.iter().find(|group| CLOSED_GROUPS.contains(&group.as_str())) {
        Some(group) => Err(Lack::Group(group.clone())),
        None => Ok(()),
    }
}

/// What the folder of the jobs has to be.
pub fn judge_place(owner: u32, group: u32, mode: u32, me: u32, gid: u32) -> Result<(), PlaceIs> {
    if owner != me {
        Err(PlaceIs::OfAnother)
    } else if group != gid {
        Err(PlaceIs::OtherGroup)
    } else if mode & 0o7777 != 0o710 {
        Err(PlaceIs::TooOpen { mode: mode & 0o7777 })
    } else {
        Ok(())
    }
}

/// The words of `sudo` before a program of the job user. It never asks for a password: it starts the program or fails.
pub fn as_job_user() -> Vec<std::ffi::OsString> {
    [SUDO, "-n", "-u", NAME, "--"].map(Into::into).to_vec()
}

fn asked(program: &str, args: &[&str]) -> Option<String> {
    let said = Command::new(program).args(args).current_dir("/").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    said.status.success().then(|| String::from_utf8_lossy(&said.stdout).trim().to_string())
}

/// Looks at the account and tries it.
pub fn look(me: u32) -> Result<JobUser, Lack> {
    if !cfg!(target_os = "macos") {
        return Err(Lack::System);
    }
    let id = |flag: &str| asked("/usr/bin/id", &[flag, NAME]);
    let uid = id("-u").ok_or(Lack::NoAccount)?;
    let number = |text: &str| text.parse::<u32>().map_err(|_| Lack::NoAnswer(format!("{text:?} is no number")));
    let missing = || Lack::NoAnswer("id gives no groups".to_string());
    let groups = id("-Gn").ok_or_else(missing)?.split_whitespace().map(str::to_string).collect();
    let said = Said { uid: number(&uid)?, gid: number(&id("-g").ok_or_else(missing)?)?, groups };
    judge(&said, me)?;
    // the program that is started has to be that user, whatever the settings of sudo say
    let started = asked(SUDO, &["-n", "-u", NAME, "--", "/usr/bin/id", "-u"]);
    if started.as_deref() != Some(uid.as_str()) {
        return Err(Lack::NoRight);
    }
    let place = PathBuf::from(PLACE);
    look_at_place(&place, me, said.gid).map_err(|why| Lack::Place { path: place.clone(), why })?;
    Ok(JobUser { uid: said.uid, place })
}

#[cfg(unix)]
fn look_at_place(place: &Path, me: u32, gid: u32) -> Result<(), PlaceIs> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(place).map_err(|_| PlaceIs::Missing)?;
    if !meta.is_dir() {
        return Err(PlaceIs::NoFolder);
    }
    judge_place(meta.uid(), meta.gid(), meta.mode(), me, gid)
}

#[cfg(not(unix))]
fn look_at_place(_: &Path, _: u32, _: u32) -> Result<(), PlaceIs> {
    Err(PlaceIs::Missing)
}

/// The lines that an administrator types to make the account, with a number that is free, for the user `owner` of azci.
pub fn setup_lines(owner: &str, number: u32) -> String {
    format!(
        "# an account without a home and a password: native jobs run as it and reach none of your files\n\
         sudo dscl . -create /Groups/{NAME} PrimaryGroupID {number}\n\
         sudo dscl . -create /Users/{NAME} UniqueID {number}\n\
         sudo dscl . -create /Users/{NAME} PrimaryGroupID {number}\n\
         sudo dscl . -create /Users/{NAME} UserShell /usr/bin/false\n\
         sudo dscl . -create /Users/{NAME} NFSHomeDirectory /var/empty\n\
         sudo dscl . -create /Users/{NAME} IsHidden 1\n\
         sudo dscl . -create /Users/{NAME} Password '*'\n\
         # the folder where the files of a job lie while it runs\n\
         sudo install -d -o {owner} -g {NAME} -m 0710 {PLACE}\n\
         # azci may start programs as this account, and as nobody else\n\
         echo '{owner} ALL=({NAME}) NOPASSWD: ALL' | sudo tee /etc/sudoers.d/azci-job > /dev/null\n\
         sudo chmod 0440 /etc/sudoers.d/azci-job\n\
         sudo visudo -c\n"
    )
}

/// A number for the account that no user and no group has, in the range that Apple leaves to services.
pub fn free_number(taken: &dyn Fn(u32) -> bool) -> Option<u32> {
    (450..500).find(|number| !taken(*number))
}

/// The set-up lines for this Mac.
pub fn setup_here() -> Result<String, String> {
    let owner = asked("/usr/bin/id", &["-un"]).ok_or("the name of this user is not known")?;
    if !owner.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) || owner.is_empty() {
        return Err(format!("the name {owner:?} does not fit into the settings of sudo"));
    }
    let list = |of: &str, key: &str| asked("/usr/bin/dscl", &[".", "-list", of, key]).ok_or(format!("dscl does not list {of}"));
    let text = format!("{}\n{}", list("/Users", "UniqueID")?, list("/Groups", "PrimaryGroupID")?);
    let taken: std::collections::BTreeSet<u32> = text.lines().filter_map(|line| line.split_whitespace().last()?.parse().ok()).collect();
    let number = free_number(&|number| taken.contains(&number)).ok_or("no number from 450 to 499 is free for the account")?;
    Ok(setup_lines(&owner, number))
}

#[cfg(test)]
#[path = "mac_user_test.rs"]
mod tests;
