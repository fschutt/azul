//! The two programs that touch a disk for init, before the disk belongs to the node.
//!
//! What stands on a disk was written by somebody else: the disk was in another server before, or somebody put it into this one. What its firmware answers
//! comes from outside as well. init may do everything on this machine, so it reads neither. It starts a small program for each question:
//!
//! | | `azinit disk QUESTION` | `azinit format DISK LABEL` |
//! |---|---|---|
//! | does | asks one disk one question, for example for its label ([`read`]) | becomes `mkfs.xfs`, for one blank disk ([`mkfs`]) |
//! | has | this disk, open to read; for the questions to the firmware also `CAP_SYS_RAWIO` | the path of this disk; `CAP_SYS_ADMIN`, without which the kernel sets no block size |
//! | runs as | user 1007 ([`USER`]) | user 1008 ([`mkfs::USER`]) |
//! | does not have | a file, a port, a second disk, the right to start a program | a file of its own except the node of this disk, a port, a second disk, a second process |
//!
//! A disk whose bytes take such a program over gets a wrong answer about itself to init. While it is asked about its health it can also be lost: the right that
//! this question needs lets every command through to the disk, also one that writes, and the kernel's filter cannot look into a command. The other disks and
//! the files of the server stay out of reach. init looks at each answer once more ([`ask`]), and no answer can speak of another disk: which one was asked is
//! what init knows, and not what the program says.

pub mod ask;
pub mod mkfs;
pub mod read;

use std::{io, path::PathBuf};

use azlin_proto::disklife::health::TestKind;
use rustix::{
    process::{setrlimit, Resource, Rlimit},
    thread::{self, CapabilitySet, CapabilitySets, Gid, Uid},
};
use serde::{Deserialize, Serialize};

use crate::s3d::smart::Speaks;

/// The user of `azinit disk`. No file belongs to it.
pub const USER: u32 = 1007;

/// How long `azinit disk` may work. Two megabytes are read in a few milliseconds, and to wait for the disk is no work.
const WORK_SECONDS: u64 = 5;
/// How much memory `azinit disk` may take beyond what it has at its start. It reads two megabytes. The start is not part of the number, because the allocator
/// of this program takes a gigabyte of addresses at once and uses a small part of it.
const MEMORY_MORE: u64 = 256 << 20;
/// `oom_score_adj` of the kernel for both programs. When the memory of the server runs out, the program with the highest number is ended first. The door has
/// 600 and the store 0. init can ask a disk again.
const GOES_FIRST: &str = "900";

/// What `azinit disk` asks its disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Question {
    /// What is at the start, and whether the disk or partition is blank. The answer: [`Start`].
    Start,
    /// What the disk says about itself. The answer: `DiskHealth`.
    Health(Speaks),
    /// Whether it starts this self-test, or ends the one that runs (none). The answer: [`Told`].
    SelfTest(Speaks, Option<TestKind>),
}

impl Question {
    const ALL: [Question; 9] = [
        Question::Start,
        Question::Health(Speaks::Ata),
        Question::Health(Speaks::Scsi),
        Question::SelfTest(Speaks::Ata, Some(TestKind::Short)),
        Question::SelfTest(Speaks::Ata, Some(TestKind::Long)),
        Question::SelfTest(Speaks::Ata, None),
        Question::SelfTest(Speaks::Scsi, Some(TestKind::Short)),
        Question::SelfTest(Speaks::Scsi, Some(TestKind::Long)),
        Question::SelfTest(Speaks::Scsi, None),
    ];

    /// The word for it on the command line of the program.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Question::Start => "start",
            Question::Health(Speaks::Ata) => "health-ata",
            Question::Health(Speaks::Scsi) => "health-scsi",
            Question::SelfTest(Speaks::Ata, Some(TestKind::Short)) => "test-short-ata",
            Question::SelfTest(Speaks::Ata, Some(TestKind::Long)) => "test-long-ata",
            Question::SelfTest(Speaks::Ata, None) => "test-stop-ata",
            Question::SelfTest(Speaks::Scsi, Some(TestKind::Short)) => "test-short-scsi",
            Question::SelfTest(Speaks::Scsi, Some(TestKind::Long)) => "test-long-scsi",
            Question::SelfTest(Speaks::Scsi, None) => "test-stop-scsi",
        }
    }

    #[must_use]
    pub fn parse(word: &str) -> Option<Question> {
        Question::ALL
            .into_iter()
            .find(|question| question.word() == word)
    }

    /// The one right of root that the program keeps for this question.
    fn needs(self) -> CapabilitySet {
        match self {
            Question::Start => CapabilitySet::empty(),
            // the kernel lets a command to the disk itself through with this right only
            Question::Health(_) | Question::SelfTest(..) => CapabilitySet::SYS_RAWIO,
        }
    }
}

/// A file system of XFS, as its first sector names it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Volume {
    /// Empty when it has none.
    pub label: String,
    /// The number that `mkfs.xfs` drew for it. It is on this disk only, unless somebody copied the whole disk.
    pub id: [u8; 16],
}

/// What is at the start of a device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Start {
    Read {
        xfs: Option<Volume>,
        /// The label of FAT, when there is one.
        fat: Option<String>,
        holds: Holds,
    },
    /// The device did not open or did not read: a card reader without a card, or a disk that was pulled out.
    Unreadable,
}

/// Whether anything is on a disk or a partition. Only one that surely holds nothing is ever formatted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Holds {
    /// Both ends are zero.
    Nothing,
    Something,
    /// One end does not read, or it is too small to have two.
    Unknown,
}

/// What came of a self-test that was asked for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Told {
    /// The disk took the command.
    Done,
    /// It did not. The words are for the log.
    Refused(String),
}

/// The file of this program, which both of them are a part of.
pub(in crate::init) fn this_program() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| "/init".into())
}

/// Who has the right that a process keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::init) enum KeptBy {
    ThisProgram,
    /// Also the program that this process becomes.
    TheNextOneToo,
}

/// Gives up every right of root but `keeps`, for good: nothing in this process can take one back, and a program that it becomes has no more either.
///
/// # Errors
/// The kernel does not do it. The program must not go on.
pub(in crate::init) fn keep_only(keeps: CapabilitySet, kept_by: KeptBy) -> io::Result<()> {
    // a right that the process did not have to begin with is not asked for: a test does not run as root
    let keeps = thread::capabilities(None)?.permitted & keeps;
    let sets = CapabilitySets {
        effective: keeps,
        permitted: keeps,
        inheritable: match kept_by {
            KeptBy::ThisProgram => CapabilitySet::empty(),
            KeptBy::TheNextOneToo => keeps,
        },
    };
    thread::set_capabilities(None, sets)?;
    // with this, the kernel gives root's rights back at no exec
    thread::set_no_new_privs(true)?;
    match kept_by {
        KeptBy::ThisProgram => {}
        // "ambient" is the only kind of right that a program of an ordinary user begins with
        KeptBy::TheNextOneToo => {
            for right in keeps.iter() {
                thread::configure_capability_in_ambient_set(right, true)?;
            }
        }
    }
    Ok(())
}

/// Becomes `user` with the one right `keeps`. A process that is not root stays who it is: init started it as this user, or a person started a test.
///
/// # Errors
/// As [`keep_only`].
fn leave_root(user: u32, keeps: CapabilitySet, kept_by: KeptBy) -> io::Result<()> {
    if rustix::process::geteuid().is_root() {
        // the change of the user would take the right away too
        thread::set_keep_capabilities(true)?;
        thread::set_thread_groups(&[])?;
        // The group goes before the user, who may not change it any more. These calls are for one thread, and the locks are only closed when there is just one.
        let (user, group) = (Uid::from_raw(user), Gid::from_raw(user));
        thread::set_thread_res_gid(group, group, group)?;
        thread::set_thread_res_uid(user, user, user)?;
        thread::set_keep_capabilities(false)?;
    }
    keep_only(keeps, kept_by)
}

/// The kernel ends this process when it works longer than it can need, and gives it no more memory than it can need.
pub(in crate::init) fn work_little() -> io::Result<()> {
    let memory = addresses(&std::fs::read_to_string("/proc/self/status")?)
        .ok_or_else(|| io::Error::other("/proc/self/status has no line VmSize"))?
        .saturating_add(MEMORY_MORE);
    for (what, most) in [(Resource::Cpu, WORK_SECONDS), (Resource::As, memory)] {
        let most = Some(most);
        setrlimit(
            what,
            Rlimit {
                current: most,
                maximum: most,
            },
        )?;
    }
    Ok(())
}

/// How many bytes of addresses a process has. `status` is `/proc/<pid>/status`, with a line like `VmSize:     5312 kB`.
fn addresses(status: &str) -> Option<u64> {
    let size = status
        .lines()
        .find_map(|line| line.strip_prefix("VmSize:"))?;
    let kilobytes: u64 = size.trim().strip_suffix(" kB")?.parse().ok()?;
    kilobytes.checked_mul(1024)
}

/// The kernel ends this process before the others when the memory of the server runs out. A process may always give itself a higher number.
pub(in crate::init) fn goes_first() -> io::Result<()> {
    std::fs::write("/proc/self/oom_score_adj", GOES_FIRST)
}

#[cfg(test)]
#[path = "disk_program/disk_program_test.rs"]
mod tests;
