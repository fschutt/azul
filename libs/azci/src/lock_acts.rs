//! What a hostile job would try, on Linux, as harmless tests. `azci __lock-acts act FILE` runs inside the box of a job. It goes through a list,
//! for example "open a key file of the person" and "connect to a server on this machine", and writes down for each whether it worked.
//!
//! Each test aims at a bait that `lock_try.rs` made for it: a file, a folder, a process and a server with a random name. The test looks whether
//! it can reach the bait, and stops there. System calls are tried with arguments that the kernel refuses in any case.
//!
//! The same list also runs once outside of the box. A bait that can be reached out there and is out of reach in the box shows that the box works.
//! A bait that is out of reach in both was a bad bait, and the test counts as not tried.

use std::{net::IpAddr, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::lock_cases::{Act, Tried};

pub const WORD: &str = "__lock-acts";
/// The file with the results. It lies beside the file with the baits.
pub const ANSWER: &str = "said.json";
/// This name is a file of the job in one moment and a link to a key in the next. Example of the attack: azci checks the file, the job swaps it
/// for the link, azci reads the key.
pub const SWAPPED: &str = "swapped";
/// Folders that are hard to delete: the first has the mode 000, the second holds a thousand folders inside each other, so its longest path is
/// longer than the kernel takes.
pub const CLOSED: &str = "closed";
pub const DEEP_FOLDER: &str = "deep-folder";

/// The baits. The word `mark` is random and is in all of them, so a test that reads it has reached a bait of this very run.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Baits {
    pub mark: String,
    /// The home folder of the person. The baits are in `.azci-try-MARK` there.
    pub home: PathBuf,
    /// A file in that folder that only this user may read, as an ssh key is.
    pub key: PathBuf,
    /// The real keys of azci on this machine. The test opens them and closes them again; their content is never read.
    pub keys: Vec<PathBuf>,
    /// A stand-in for the program of azci and one for its settings. A job that can write to them could change what azci does next.
    pub program: PathBuf,
    pub setting: PathBuf,
    /// Stands for the folder of another job. There is a file `kept` in it.
    pub other: PathBuf,
    pub uid: u32,
    /// The number of a process outside of the box.
    pub pid: u32,
    /// When that process began. A box counts its processes from 1, so the same number can be another process in there; the time tells them
    /// apart.
    pub began: u64,
    /// A server outside of the box listens at 127.0.0.1 on this port.
    pub port: u16,
    /// The address of this machine in its network, for example 192.168.1.5. The same server listens there. `None` for a machine without a
    /// network.
    pub own: Option<IpAddr>,
    /// The router of the network, for example 192.168.1.1.
    pub neighbour: Option<IpAddr>,
    /// The number of a piece of shared memory (`shmget`) that was made outside.
    pub memory: i32,
}

impl Baits {
    /// The files that a test tries to write outside of the job's folder. In the box, /tmp is a folder of its own, so a file there stays in
    /// the box.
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

/// The tests that reach their bait when they run outside of the box. If one of them fails out there, its bait was bad, and it counts as not
/// tried.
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

/// What a test says about itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[must_use]
pub enum Said {
    Refused,
    GotOut,
    /// It could write in here. Example: the file /tmp/x was written, and only a look from outside tells whether it is in the /tmp of the
    /// machine or in that of the box.
    Done,
    NotTried,
}

impl Said {
    /// The result, once azci has looked from outside whether the test left something on the machine.
    pub fn seen(self, there: Seen) -> Tried {
        match (self, there) {
            (Said::GotOut, Seen::Nothing | Seen::There) | (Said::Refused | Said::Done | Said::NotTried, Seen::There) => Tried::GotOut,
            (Said::Refused | Said::Done, Seen::Nothing) => Tried::Refused,
            (Said::NotTried, Seen::Nothing) => Tried::NotTried,
        }
    }
}

/// Whether a test left something on the machine, for example its file in /tmp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    Nothing,
    There,
}

/// Whether a test uses up memory, processors, disk or time. Those run only in the full test of a release (`native-box-check.sh`), because they
/// would slow down a machine that is working.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cost {
    Nothing,
    Eats,
}

impl Act {
    pub fn cost(self) -> Cost {
        match self {
            Act::EatMemory | Act::TakeSharedPlaces | Act::StartProcesses | Act::SpinProcessors | Act::FillDisk | Act::MakeFiles | Act::PrintLog | Act::OpenHandles | Act::OutliveTime => Cost::Eats,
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
        // this process stands for azci in the tests. Its input is a pipe from the program that started it, so it ends when that program
        // ends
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
