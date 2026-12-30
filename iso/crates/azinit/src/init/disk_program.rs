//! The two programs that touch a disk for init, before the disk belongs to the node.
//!
//! What stands on a disk was written by somebody else: the disk was in another server before, or somebody put it into this one. What its firmware answers
//! comes from outside as well. init may do everything on this machine, so it reads neither. It starts a small program for each question:
//!
//! | | `azinit disk QUESTION` | `azinit format DISK LABEL` |
//! |---|---|---|
//! | does | asks one disk one question, for example for its label ([`read`]) | becomes `mkfs.xfs`, for one blank disk ([`mkfs`]) |
//! | has | this disk, open to read; for the questions to the firmware also `CAP_SYS_RAWIO` | the path of this disk; `CAP_SYS_ADMIN`, without which the kernel sets no block size |
//! | does not have | a file, a port, a second disk, the right to start a program | a file that it can change, a port, a second disk |
//!
//! A disk whose bytes take such a program over gets a wrong answer about itself to init, and that is all. init looks at each answer once more ([`ask`]), and
//! no answer can speak of another disk: which one was asked is what init knows, and not what the program says.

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

/// What a device is to the question for its start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extent {
    /// A whole disk. It can be blank, and then its end is read too.
    WholeDisk,
    Partition,
}

/// What `azinit disk` asks its disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Question {
    /// Which labels are at the start, and whether the disk is blank. The answer: [`Start`].
    Start(Extent),
    /// What the disk says about itself. The answer: `DiskHealth`.
    Health(Speaks),
    /// Whether it starts this self-test, or ends the one that runs (none). The answer: [`Told`].
    SelfTest(Speaks, Option<TestKind>),
}

impl Question {
    const ALL: [Question; 10] = [
        Question::Start(Extent::WholeDisk),
        Question::Start(Extent::Partition),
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
            Question::Start(Extent::WholeDisk) => "start-of-disk",
            Question::Start(Extent::Partition) => "start-of-partition",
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
            Question::Start(_) => CapabilitySet::empty(),
            // the kernel lets a command to the disk itself through with this right only
            Question::Health(_) | Question::SelfTest(..) => CapabilitySet::SYS_RAWIO,
        }
    }
}

/// What is at the start of a device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub enum Start {
    Read {
        /// The label of XFS, when there is one.
        xfs: Option<String>,
        /// The label of FAT, when there is one.
        fat: Option<String>,
        holds: Holds,
    },
    /// The device did not open or did not read: a card reader without a card, or a disk that was pulled out.
    Unreadable,
}

/// Whether anything is on a whole disk. Only one that surely holds nothing is ever formatted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Holds {
    /// Both ends are zero.
    Nothing,
    Something,
    /// It is a partition, or one end does not read.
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
fn this_program() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| "/init".into())
}

/// Gives up every right of root but `keeps`, for good: nothing in this process can take one back, and a program that it becomes has no more either.
///
/// # Errors
/// The kernel does not do it. The program must not go on.
fn keep_only(keeps: CapabilitySet) -> io::Result<()> {
    // a right that the process did not have to begin with is not asked for: a test does not run as root
    let keeps = thread::capabilities(None)?.permitted & keeps;
    let sets = CapabilitySets {
        effective: keeps,
        permitted: keeps,
        inheritable: CapabilitySet::empty(),
    };
    thread::set_capabilities(None, sets)?;
    // with this, the kernel gives root's rights back at no exec
    thread::set_no_new_privs(true)?;
    Ok(())
}

/// Becomes [`USER`] with the one right `keeps`. A process that is not root stays who it is: init started it as this user, or a person started a test.
///
/// # Errors
/// As [`keep_only`].
fn leave_root(keeps: CapabilitySet) -> io::Result<()> {
    if rustix::process::geteuid().is_root() {
        // the change of the user would take the right away too
        thread::set_keep_capabilities(true)?;
        thread::set_thread_groups(&[])?;
        // The group goes before the user, who may not change it any more. These calls are for one thread, and the locks are only closed when there is just one.
        let (user, group) = (Uid::from_raw(USER), Gid::from_raw(USER));
        thread::set_thread_res_gid(group, group, group)?;
        thread::set_thread_res_uid(user, user, user)?;
        thread::set_keep_capabilities(false)?;
    }
    keep_only(keeps)
}

/// The kernel ends this process when it works longer than it can need.
fn work_little() -> io::Result<()> {
    let most = Some(WORK_SECONDS);
    setrlimit(
        Resource::Cpu,
        Rlimit {
            current: most,
            maximum: most,
        },
    )?;
    Ok(())
}

#[cfg(test)]
#[path = "disk_program/disk_program_test.rs"]
mod tests;
