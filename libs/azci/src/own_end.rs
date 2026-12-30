//! How a step of a native job ended: one variant for each end that there is, and its cause as an enum too.
//!
//! What ended a step decides what may be said of it. One that gave a code ran to its end, one that a limit ended did a part, and of one whose box is gone
//! nobody knows what it did. The sentences for a person are made here from the variant, and no program reads them back. Between the box and azci
//! outside goes [`Answer`]: a word of it that this azci does not know is "not known", never "passed".

use std::{fmt, num::NonZeroU8, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::{azci_approve::NotNative, git::Trouble, refusal::Refusal, system};

/// How a step of a native job ended.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use = "nothing else says whether the step has passed"]
pub enum BoxEnd {
    /// It ran to its end and gave 0.
    Passed,
    /// It ran to its end and gave this code.
    Code(NonZeroU8),
    /// This signal ended it, and azci had not sent it.
    Signal(i32),
    /// It took more than it may, and was ended.
    Limit(Limit),
    /// Somebody asked for the end of the job.
    Cancelled,
    /// Another machine sent it, and what let it run here was taken back while it ran: a switch, the approval, or the sender's place in the network.
    TakenBack(Refusal),
    /// No program of it ran.
    NotStarted(NotStarted),
    /// It was started, and nobody knows how it ended: it can have done all of its work, a part, or nothing.
    NoAnswer(NoAnswer),
}

/// What a step or its job had too much of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Limit {
    StepTime { seconds: u64 },
    JobTime { minutes: u64 },
    /// The kernel ended a program of the step for it.
    Memory { megabytes: u64 },
    Log { megabytes: u64 },
    Disk { takes: u64, most: u64 },
    Files { has: u64, most: u64 },
    /// Shared memory, message queues and semaphores, of which the system has few places for all.
    SharedObjects { most: u64 },
    /// The machine itself has hardly any room, whoever took it.
    MachineFull { megabytes: u64, percent_of_files: u64 },
    /// What azci cannot count is over the limit.
    NotCounted(String),
}

/// Why no program of a step ran.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotStarted {
    Refused(Refused),
    NoBox(NoBox),
    /// The box has no such program.
    NoProgram { program: String, why: String },
    /// The box never heard of the step.
    NotAsked(String),
    /// Something else that azci makes for the job first.
    NotReady(String),
    /// A program is built for another processor. `who`: the sentence about the machines of the network that have it.
    Processor { foreign: crate::processor::Foreign, who: String },
}

/// Why the jobs of a repository do not run on this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// azci runs as root.
    Root,
    NoRepository { remote: String },
    /// Its line `native` is not approved.
    NotApproved { repo: String, why: NotNative },
    /// A job can have made it.
    OfAJob { made: PathBuf, inside: PathBuf },
    /// The repository at `made` says that its files, or its history, lie somewhere else.
    PointsAway { made: PathBuf, to: PathBuf },
    /// It lies in a checkout of which azci cannot say whether jobs run there.
    OuterNotKnown { made: PathBuf, outer: PathBuf, why: Trouble },
    /// The folder of azci lies in the checkout: a job there could write the files by which azci works.
    HoldsStore { top: PathBuf, store: PathBuf },
    NoCheckout(String),
}

/// Why a job has no box.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoBox {
    /// Another system or another processor.
    System,
    /// The program of a test is not azci.
    Test,
    Cgroups,
    /// The limits of all jobs together could not be set.
    Limits(String),
    /// A Mac with a processor of Intel.
    IntelMac,
    /// The sandbox profile of a Mac does not hold.
    Profile(crate::mac_box::NoProfile),
    /// The person at this Mac has not let native jobs run here.
    NotAllowed,
    /// `azci run --native`: it would copy a checkout of the person in and out.
    MacCommand,
    /// A job of somebody else needs a user of its own on a Mac.
    NoUser(crate::mac_user::Lack),
    /// Without that user a job of the person needs a yes for its repository.
    NoYes(crate::mac_user::Lack),
    /// This azci has a variable with a password in its environment, and a job without a user of its own has only the sandbox between it and that.
    AzciHolds { variable: String },
    /// The last test of the box on this machine got through these locks, so it starts no job.
    LetThrough(Vec<crate::lock_cases::Case>),
    /// The box could not be tested with this azci since the machine started, so nobody knows whether its locks hold. The text says what stopped the test.
    NotTried(String),
    /// The administrator of the machine has to open it once for this program.
    Closed { why: String, program: PathBuf },
    /// The same, and the copy of azci that may make boxes here ([`crate::own_box_program`]) is another build than this program.
    OtherCopy { why: String, program: PathBuf },
    /// The same, and the administrator did not name this account for that copy ([`crate::own_box_access`]).
    NotNamed { why: String },
    /// The free megabytes of the disk of a Mac, what the job needs and how that is known, and what stays free beside it.
    NoRoom { free: u64, needs: u64, from: crate::mac_room::From, stays: u64 },
    /// The free megabytes of the disk, and what is needed.
    Disk { free: u64, needs: u64 },
    FewFiles { percent: u64 },
    /// The job was cancelled while it waited for room beside the others.
    Cancelled,
    /// The memory was taken by other jobs for as long as a job of another member waits.
    NoMemoryFor { minutes: u64 },
    /// A job of another member would take the last place, which is the person's: the megabytes of all native jobs, and what it needs with that place free.
    LastIsThePersons { all: u64, needs: u64 },
    /// It stood, and is no more what it was.
    Lost(Lost),
    /// The folder of azci lies in a checkout: an earlier job can have written there.
    StoreInCheckout { store: PathBuf, top: PathBuf },
    /// The job would see something that no job sees.
    NotShown { path: PathBuf, why: Hidden },
    /// Something went wrong while it was made.
    Made(String),
}

/// What no box shows ([`crate::own_sources`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hidden {
    /// The home of the person, or a folder that holds it.
    Home,
    /// Keys or logins of the person at this place: the folder holds them or lies in them.
    Keys(PathBuf),
    /// The folder of azci at this place, with its keys and what other jobs left.
    Azci(PathBuf),
    /// A folder of the system.
    System,
    /// This link is in a folder where jobs write.
    Link(PathBuf),
    /// Another repository, with its settings.
    Repository,
    /// No regular file, or one of another user.
    Strange,
}

/// What happened to a box that stood.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lost {
    /// No program is left in it.
    Gone,
    /// It cannot be asked.
    NoAnswer(String),
    /// Its programs go on although azci stopped them.
    GoesOn,
}

/// Why nobody knows how a step ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoAnswer {
    Box(Lost),
    /// The azci that waited for the answer was ended by this signal.
    Asker(i32),
    /// The answer is not one that this azci knows.
    NotKnown,
}

/// Whether a box has a program.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Has {
    Yes,
    No,
    NotKnown(BoxEnd),
}

/// Whether all programs of a box are gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use = "a box that stands still writes to its folders"]
pub enum Left {
    Nothing,
    Programs,
}

/// What the first process of a box says about a step, and the azci that asked it to the one that waits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "end", rename_all = "kebab-case")]
pub enum Answer {
    Passed,
    Code { code: NonZeroU8 },
    Signal { signal: i32 },
    NoProgram { program: String, why: String },
    NotAsked { why: String },
    /// The box took the step and went before it answered.
    BoxGone,
    #[serde(other)]
    NotKnown,
}

/// What it says when it was asked to end all programs of the job.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "left", rename_all = "kebab-case")]
pub enum Emptied {
    Nothing,
    Programs,
    #[serde(other)]
    NotKnown,
}

impl Answer {
    /// The answer in a text of the box. One that is cut or strange is not known.
    pub fn read(text: &[u8]) -> Answer {
        serde_json::from_slice(text).unwrap_or(Answer::NotKnown)
    }
}

impl From<Answer> for BoxEnd {
    fn from(answer: Answer) -> BoxEnd {
        match answer {
            Answer::Passed => BoxEnd::Passed,
            Answer::Code { code } => BoxEnd::Code(code),
            Answer::Signal { signal } => BoxEnd::Signal(signal),
            Answer::NoProgram { program, why } => BoxEnd::NotStarted(NotStarted::NoProgram { program, why }),
            Answer::NotAsked { why } => BoxEnd::NotStarted(NotStarted::NotAsked(why)),
            Answer::BoxGone => BoxEnd::NoAnswer(NoAnswer::Box(Lost::Gone)),
            Answer::NotKnown => BoxEnd::NoAnswer(NoAnswer::NotKnown),
        }
    }
}

impl From<NotStarted> for BoxEnd {
    fn from(why: NotStarted) -> BoxEnd {
        match why {
            NotStarted::NoBox(NoBox::Cancelled) => BoxEnd::Cancelled,
            why => BoxEnd::NotStarted(why),
        }
    }
}

impl From<NoBox> for NotStarted {
    fn from(why: NoBox) -> NotStarted {
        NotStarted::NoBox(why)
    }
}

impl From<Refused> for NotStarted {
    fn from(why: Refused) -> NotStarted {
        NotStarted::Refused(why)
    }
}

/// Files and folders of the job that could not be made.
impl From<String> for NotStarted {
    fn from(why: String) -> NotStarted {
        NotStarted::NotReady(why)
    }
}

impl From<String> for NoBox {
    fn from(why: String) -> NoBox {
        NoBox::Made(why)
    }
}

impl From<&str> for NoBox {
    fn from(why: &str) -> NoBox {
        NoBox::Made(why.to_string())
    }
}

/// The command line says it as text.
impl From<Refused> for String {
    fn from(why: Refused) -> String {
        why.to_string()
    }
}

impl BoxEnd {
    /// The code that the report of a step shows: that of its program, and for the ends that azci or the kernel made the one that `timeout`, a shell and
    /// a cancelled command have for them.
    pub fn exit(&self) -> Option<i32> {
        match self {
            BoxEnd::Passed => Some(0),
            BoxEnd::Code(code) => Some(i32::from(code.get())),
            BoxEnd::Limit(Limit::Memory { .. }) => Some(137),
            BoxEnd::Limit(Limit::StepTime { .. } | Limit::JobTime { .. } | Limit::Log { .. } | Limit::Disk { .. } | Limit::Files { .. } | Limit::SharedObjects { .. } | Limit::MachineFull { .. } | Limit::NotCounted(_)) => Some(system::LIMIT_EXIT),
            BoxEnd::Cancelled | BoxEnd::TakenBack(_) => Some(130),
            BoxEnd::NotStarted(_) => Some(127),
            BoxEnd::Signal(_) | BoxEnd::NoAnswer(_) => None,
        }
    }

    /// What ended the step when it was not the step itself.
    pub fn stopped(&self) -> Option<String> {
        match self {
            BoxEnd::Passed | BoxEnd::Code(_) => None,
            BoxEnd::Signal(signal) => Some(format!("signal {} ended it", system::signal_text(*signal))),
            BoxEnd::Limit(limit) => Some(limit.to_string()),
            BoxEnd::Cancelled => Some("it was cancelled".to_string()),
            BoxEnd::TakenBack(why) => Some(format!("azci ended it, because it may not run here any more: {why}")),
            BoxEnd::NotStarted(why) => Some(why.to_string()),
            BoxEnd::NoAnswer(why) => Some(why.to_string()),
        }
    }
}

impl fmt::Display for Limit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Limit::StepTime { seconds } => write!(f, "the step limit of {seconds} s ended it"),
            Limit::JobTime { minutes } => write!(f, "the {minutes} minutes that a native job has are over"),
            Limit::Memory { megabytes } => write!(f, "a program was ended because the job had the {megabytes} MB of memory that it may take"),
            Limit::Log { megabytes } => write!(f, "the job was ended: its log is over the {megabytes} MB that a native job may print"),
            Limit::Disk { takes, most } => write!(f, "the job was ended: its files take {takes} MB, over the {most} MB that it may take"),
            Limit::Files { has, most } => write!(f, "the job was ended: it has {has} files, over the {most} that it may have"),
            Limit::MachineFull { megabytes, percent_of_files } => {
                write!(f, "the disk is nearly full ({megabytes} MB and {percent_of_files} percent of its files are free): the job was ended before the files of the others broke")
            }
            Limit::SharedObjects { most } => write!(f, "the job was ended: it has more than {most} places of shared memory, message queues and semaphores"),
            Limit::NotCounted(why) => write!(f, "the job was ended: its files cannot be counted: {why}"),
        }
    }
}

impl fmt::Display for NotStarted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotStarted::Refused(why) => why.fmt(f),
            NotStarted::NoBox(why) => why.fmt(f),
            NotStarted::NoProgram { program, why } => write!(f, "{program}: {why}"),
            NotStarted::NotAsked(why) => write!(f, "the step did not reach its box: {why}"),
            NotStarted::NotReady(why) => f.write_str(why),
            NotStarted::Processor { foreign, who } if who.is_empty() => foreign.fmt(f),
            NotStarted::Processor { foreign, who } => write!(f, "{foreign}. {who}"),
        }
    }
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Root => f.write_str("a native job does not start as root: run azci as a user of its own on this machine"),
            Refused::NoRepository { remote } => write!(f, "--native runs the jobs of a repository on github.com, and the remote {remote} of this checkout names none"),
            Refused::NotApproved { repo, why } => write!(f, "{repo} runs no native jobs here: {why}. The azci.json of its main branch needs the line \"native\" (azci config generate), and a person approves it (azci config approve)"),
            Refused::OfAJob { made, inside } => {
                write!(f, "{} is a repository inside of {} and no submodule or worktree of it: a job there could have made it, so nothing runs natively from it", made.display(), inside.display())
            }
            Refused::PointsAway { made, to } => {
                write!(f, "the repository at {} says that it belongs to {}: a job could have made it, so nothing runs natively from it", made.display(), to.display())
            }
            Refused::OuterNotKnown { made, outer, why } => {
                write!(f, "{} lies in the checkout {}, and azci cannot say whether jobs run there, so nothing runs natively from it: {why}", made.display(), outer.display())
            }
            Refused::HoldsStore { top, store } => {
                write!(f, "the folder of azci, {}, lies in the checkout {}: a native command there could write it, so nothing runs natively from it", store.display(), top.display())
            }
            Refused::NoCheckout(why) => f.write_str(why),
        }
    }
}

impl fmt::Display for NoBox {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const CLOSED: &str = "a native job runs in a closed box, and";
        match self {
            NoBox::System => write!(f, "{CLOSED} azci makes one on Linux on x86-64 and ARM64 only"),
            NoBox::IntelMac => f.write_str("native jobs need a Mac with Apple silicon"),
            NoBox::NotAllowed => f.write_str("this Mac runs no native jobs. The person at it lets it: azci native allow macos"),
            NoBox::MacCommand => f.write_str("on a Mac a job of a workflow runs natively, and a single command does not"),
            NoBox::Profile(why) => write!(f, "{CLOSED} {why}"),
            NoBox::NoUser(lack) => write!(f, "a native job of somebody else runs as a user of its own, and {lack}"),
            NoBox::NoYes(lack) => write!(
                f,
                "without a user of its own only the sandbox keeps the job from your files and from the passwords in your other programs, a program that it starts can go on running after the job, and {lack}. To run it all the same: azci native allow macos {} OWNER/NAME",
                crate::native::RUN_AS_ME
            ),
            NoBox::AzciHolds { variable } => write!(f, "only the sandbox would keep the job from {variable} in the environment of this azci: start azci without it"),
            NoBox::Test => write!(f, "{CLOSED} the program of a test makes none"),
            NoBox::Cgroups => write!(f, "{CLOSED} its limits need cgroups of version 2"),
            NoBox::Limits(why) => write!(f, "{CLOSED} {why}"),
            NoBox::LetThrough(cases) => {
                let cases: Vec<&str> = cases.iter().map(|case| case.words()).collect();
                write!(f, "no native job runs here: in the last try of the box a job could {}. azci check --machine tries it again", cases.join(", "))
            }
            NoBox::NotTried(why) => write!(f, "no native job runs here before its box was tried, and the try did not get to its end: {why}. azci check --machine tries it again"),
            NoBox::Closed { why, program } => write!(f, "{CLOSED} {why}. The administrator of the machine changes that once: sudo {} native box{}", program.display(), crate::own_box_setup::for_this_account()),
            NoBox::OtherCopy { why, program } => {
                let copy = crate::own_box_program::PROGRAM;
                write!(f, "{CLOSED} {why}. {copy} may make it here, and is another build of azci than this one. The administrator of the machine brings it up to date: sudo {copy} native box --from {}{}", program.display(), crate::own_box_setup::for_this_account())
            }
            NoBox::NotNamed { why } => {
                let copy = crate::own_box_program::PROGRAM;
                write!(f, "{CLOSED} {why}. {copy} may make it here, and this account cannot start it. The administrator of the machine changes that: sudo {copy} native box{}", crate::own_box_setup::for_this_account())
            }
            NoBox::Disk { free, needs } => write!(f, "the disk has {free} MB free, and a native job needs {needs} MB: what it may still take and what stays free beside it"),
            NoBox::NoRoom { free, needs, from, stays } => write!(f, "the disk has {free} MB free. The job needs {needs} MB ({from}), and {stays} MB stay free beside it"),
            NoBox::FewFiles { percent } => write!(f, "the disk has room for only {percent} percent of its files, and a native job starts at 10"),
            NoBox::Cancelled => f.write_str("the job was cancelled while it waited for room on this machine"),
            NoBox::NoMemoryFor { minutes } => write!(f, "the memory for native jobs was taken for {minutes} minutes, and a job of another machine waits no longer"),
            NoBox::LastIsThePersons { all, needs } => write!(f, "a job of another machine needs {needs} MB of memory here, with room for one job of this machine beside it, and all native jobs together have {all} MB"),
            NoBox::Lost(why) => why.fmt(f),
            NoBox::StoreInCheckout { store, top } => {
                write!(f, "the job gets no box, because the folder of azci, {}, lies in the checkout {}, and an earlier job can have written there. Give AZCI_HOME another folder", store.display(), top.display())
            }
            NoBox::NotShown { path, why } => write!(f, "the job gets no box, because it would see {}: {why}", path.display()),
            NoBox::Made(why) => f.write_str(why),
        }
    }
}

impl fmt::Display for Hidden {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Hidden::Home => f.write_str("that is your home folder, or your home folder lies in it"),
            Hidden::Keys(at) => write!(f, "your keys and logins are kept in {}", at.display()),
            Hidden::Azci(at) => write!(f, "azci keeps its keys and the files of other jobs in {}", at.display()),
            Hidden::System => f.write_str("that is a folder of the system"),
            Hidden::Link(at) => write!(f, "{} is a link, and an earlier job can have put it there", at.display()),
            Hidden::Repository => f.write_str("that is another repository, and its settings can hold a login"),
            Hidden::Strange => f.write_str("that is no regular file of you or of root"),
        }
    }
}

impl fmt::Display for Lost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Lost::Gone => f.write_str("the box of the job is gone"),
            Lost::NoAnswer(why) => write!(f, "the box of the job does not answer: {why}"),
            Lost::GoesOn => f.write_str("the box of the job did not come to rest, and was ended"),
        }
    }
}

impl fmt::Display for NoAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoAnswer::Box(why) => write!(f, "{why}: how the step ended is not known"),
            NoAnswer::Asker(signal) => write!(f, "signal {} ended the azci that waited for the step: how it ended is not known", system::signal_text(*signal)),
            NoAnswer::NotKnown => f.write_str("the box gave no answer that this azci knows: how the step ended is not known"),
        }
    }
}

#[cfg(test)]
#[path = "own_end_test.rs"]
mod tests;
