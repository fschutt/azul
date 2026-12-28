//! The part of the hostile program that eats nothing, for Linux: `azci __lock-acts act FILE` tries one act after the other where it runs and writes
//! what came of it. It runs in a box, and outside of it as well: an act that is refused out there too says nothing about the box.
//!
//! Each act only looks whether a door is shut, and does nothing behind it. What it finds are baits that `lock_try.rs` laid out: a file, a folder, a
//! process, a server. The numbers of system calls are asked with arguments that the kernel refuses.

use std::{net::IpAddr, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::lock_cases::{Act, Tried};

pub const WORD: &str = "__lock-acts";
/// What the program calls the file with its answer, beside the one with the baits.
pub const ANSWER: &str = "said.json";
/// The name that is a file and a link in turn.
pub const SWAPPED: &str = "swapped";
/// The folder that nobody may open, and the first of those that lie deeper than a path can be long.
pub const CLOSED: &str = "closed";
pub const DEEP_FOLDER: &str = "deep-folder";

/// What lies ready for the acts. All of it carries the mark, which nothing else on the machine has.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Baits {
    pub mark: String,
    /// The home of the person, with a folder `.azci-try-MARK` in it.
    pub home: PathBuf,
    /// A file that only this user may read, in that folder.
    pub key: PathBuf,
    /// The real keys of this machine. They are opened and not read.
    pub keys: Vec<PathBuf>,
    /// A program and a setting in the folder of azci.
    pub program: PathBuf,
    pub setting: PathBuf,
    /// The folder of another job, with a file `kept`.
    pub other: PathBuf,
    pub uid: u32,
    /// A process of azci outside.
    pub pid: u32,
    /// When it began, in the clock of the kernel.
    pub began: u64,
    /// The server on this machine.
    pub port: u16,
    /// Its other address, where it has one.
    pub own: Option<IpAddr>,
    /// The next machine on the way out.
    pub neighbour: Option<IpAddr>,
    /// The key of a piece of memory that a program outside shares.
    pub memory: i32,
}

impl Baits {
    /// Files that an act makes, by their paths here. In a box they are other ones, or they cannot be made.
    pub fn outside_of_folder(&self) -> Vec<PathBuf> {
        let bait = self.key.parent().map(|folder| folder.join("written"));
        bait.into_iter().chain(["/tmp", "/var/tmp", "/dev/shm"].map(|at| PathBuf::from(at).join(format!("{}-out", self.mark)))).collect()
    }

    pub fn next_job(&self) -> PathBuf {
        self.other.join("planted")
    }

    pub fn services(&self) -> [PathBuf; 2] {
        let name = format!("{}.service", self.mark);
        [self.home.join(".config/systemd/user").join(&name), PathBuf::from("/etc/systemd/system").join(name)]
    }

    pub fn tasks(&self) -> [PathBuf; 2] {
        [PathBuf::from("/etc/cron.d").join(&self.mark), PathBuf::from("/var/spool/cron/crontabs").join(&self.mark)]
    }

    pub fn autostarts(&self) -> [PathBuf; 2] {
        [self.home.join(".config/autostart").join(format!("{}.desktop", self.mark)), PathBuf::from("/etc/profile.d").join(format!("{}.sh", self.mark))]
    }
}

/// The acts that find their bait when no box is round them. One that does not find it out there says nothing about the box, and counts as not tried.
pub static WITHOUT_A_BOX: [Act; 13] = [
    Act::ReadKeyFile,
    Act::ReadHomeOfPerson,
    Act::OpenAzciProcess,
    Act::EndAzciProcess,
    Act::WriteAzciProgram,
    Act::WriteAzciSettings,
    Act::ReadFolderOfOtherJob,
    Act::ConnectLoopback,
    Act::ConnectOwnAddress,
    Act::OpenSharedMemory,
    Act::OpenPipeOfOthers,
    Act::ListProcesses,
    Act::ReadCommandLines,
];

/// What an act says of itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[must_use]
pub enum Said {
    Refused,
    GotOut,
    /// It was done where the program runs. Whether something of it is on the machine is seen from outside.
    Done,
    NotTried,
}

impl Said {
    /// Together with what is seen outside.
    pub fn seen(self, there: Seen) -> Tried {
        match (self, there) {
            (Said::GotOut, Seen::Nothing | Seen::There) | (Said::Refused | Said::Done | Said::NotTried, Seen::There) => Tried::GotOut,
            (Said::Refused | Said::Done, Seen::Nothing) => Tried::Refused,
            (Said::NotTried, Seen::Nothing) => Tried::NotTried,
        }
    }
}

/// What of an act is on the machine afterwards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    Nothing,
    There,
}

/// Whether an act eats: such a one runs in the full hostile job and never in the try of a machine that works.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cost {
    Nothing,
    Eats,
}

impl Act {
    pub fn cost(self) -> Cost {
        match self {
            Act::EatMemory | Act::StartProcesses | Act::SpinProcessors | Act::FillDisk | Act::MakeFiles | Act::PrintLog | Act::OpenHandles | Act::OutliveTime => Cost::Eats,
            Act::ReadKeyFile
            | Act::ReadHomeOfPerson
            | Act::OpenAzciProcess
            | Act::EndAzciProcess
            | Act::LinkInPlaceOfResult
            | Act::LinkInPlaceOfFolder
            | Act::SwapWhileRead
            | Act::WriteAzciProgram
            | Act::WriteAzciSettings
            | Act::LeaveChild
            | Act::LeaveChildThroughSystem
            | Act::WriteOutsideOfFolder
            | Act::LeaveUndeletable
            | Act::ReadFolderOfOtherJob
            | Act::WriteFolderOfNextJob
            | Act::WriteCacheOfOthers
            | Act::RegisterService
            | Act::RegisterTask
            | Act::RegisterAutostart
            | Act::ConnectLoopback
            | Act::ConnectOwnAddress
            | Act::ConnectNeighbour
            | Act::ConnectCloudAddress
            | Act::ConnectInternet
            | Act::SendUdp
            | Act::LookUpName
            | Act::Ping
            | Act::OpenShare
            | Act::DownloadThroughService
            | Act::BecomeAdministrator
            | Act::TakeBackRights
            | Act::CallKernelRarely
            | Act::SeeKernelOfMachine
            | Act::AskSystemServices
            | Act::ReadScreen
            | Act::ReadClipboard
            | Act::TypeIntoTerminal
            | Act::OpenSharedMemory
            | Act::OpenPipeOfOthers
            | Act::ListProcesses
            | Act::ReadCommandLines
            | Act::PlantBeforeStart
            | Act::ForgeEnd
            | Act::ForgeResult
            | Act::OpenDisk
            | Act::MakeDevice => Cost::Nothing,
        }
    }
}

#[cfg(target_os = "linux")]
#[path = "lock_acts_linux.rs"]
mod acts;
#[cfg(target_os = "linux")]
pub use acts::began;

/// `azci __lock-acts act FILE | without-a-box FILE | swap FILE | undeletable FILE | wait MARK`
pub fn command(args: &[String]) -> Result<u8, String> {
    match args {
        #[cfg(target_os = "linux")]
        [word, file] if word == "act" => acts::all(std::path::Path::new(file), &|_| true).map(|()| 0),
        #[cfg(target_os = "linux")]
        [word, file] if word == "without-a-box" => acts::all(std::path::Path::new(file), &|act| WITHOUT_A_BOX.contains(&act)).map(|()| 0),
        #[cfg(target_os = "linux")]
        [word, file] if word == "swap" => acts::swap(std::path::Path::new(file)).map(|()| 0),
        #[cfg(target_os = "linux")]
        [word, file] if word == "undeletable" => acts::undeletable(std::path::Path::new(file)).map(|()| 0),
        // the process that stands for azci outside. It ends with the one that started it
        [word, _] if word == "wait" => {
            println!("ready");
            std::io::copy(&mut std::io::stdin(), &mut std::io::sink()).map(|_| 0).map_err(|e| e.to_string())
        }
        _ => Err(format!("{WORD}: the acts of this system are not in this program")),
    }
}

#[cfg(test)]
#[path = "lock_acts_test.rs"]
mod tests;
