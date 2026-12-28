//! What a program may do.

use std::{ffi::OsString, fmt, net::SocketAddr, path::PathBuf, process::Stdio};

use azlin_syscalls::{Refused, Who};

use crate::variables::Variables;

/// What a program may do. There is no default: every field is a decision.
#[derive(Debug)]
pub struct May {
    pub files: Files,
    /// What the program must never see: keys, settings, the folders of others. An open folder that holds one of them, or lies in one, is a
    /// [`crate::Fault`]. They do not have to exist yet.
    pub hidden: Vec<PathBuf>,
    pub net: Net,
    /// The list of system calls. It also says whether the program may make other processes: only that of a job lets it.
    pub calls: Who,
    pub user: User,
    pub limits: Limits,
    pub variables: Variables,
}

/// The open files. Folders are open with all that is below them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Files {
    /// Programs that may be started, besides the one that is started here.
    pub run: Vec<PathBuf>,
    pub read: Vec<PathBuf>,
    /// Read, written, made and removed. Devices are never made, and nothing in here can be started unless `run` names it too.
    pub write: Vec<PathBuf>,
    /// Sockets of this machine, or folders with some, that the program may connect to.
    pub sockets: Vec<PathBuf>,
    pub system: System,
    pub own_process: OwnProcess,
}

/// What a program reads of the system itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum System {
    /// Not even the libraries: a program that needs none.
    Nothing,
    /// The libraries, names and certificates that one program needs, and the four devices without a memory.
    Libraries,
    /// The programs of the system too, with what they read. `/proc` is open, so the program sees the command lines of others.
    Programs,
}

/// `/proc/self` of the program that is started. Not of the processes that it makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnProcess {
    Readable,
    Closed,
}

/// Where the program may connect to and listen, of the internet and of this machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Net {
    Closed,
    /// TCP on these ports, and UDP to the last ones.
    Only { listen: Vec<u16>, connect: Vec<u16>, datagrams: Vec<u16> },
    /// The watch over its calls makes the connections after a look at the address. For [`Who::CiEngine`], and nothing else goes with that list.
    /// `local`: the folder with the unix sockets that it may use.
    ByTheWatch { to: To, local: Option<PathBuf> },
    /// Not locked here: the program is in a box with a network of its own.
    OfItsBox,
}

/// Where the watch connects to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum To {
    Nothing,
    /// One address of this machine: a door.
    Only(SocketAddr),
    /// Any address with one of these ports.
    Ports(Vec<u16>),
}

/// The user that the program runs as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum User {
    /// This number, which nothing else on the machine has that matters. The process that starts it has to be that user already.
    OfItsOwn(u32),
    /// The same as other programs, whose processes and files the system then does not keep from it. The other locks have to.
    Shared,
}

/// The limits of each process. No memory of a crashed program is ever written to the disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Files that are open at once.
    pub open: u64,
    /// The bytes of one file.
    pub file: u64,
}

/// Hears of each call that the program was refused.
pub type Heard = Box<dyn FnMut(Refused) + Send>;

/// The program and its words, and where it comes out.
pub struct Words {
    pub program: PathBuf,
    /// The name that it is told it has. `None`: its path.
    pub name: Option<OsString>,
    pub words: Vec<OsString>,
    pub folder: PathBuf,
    pub stdin: Stdio,
    pub stdout: Stdio,
    pub stderr: Stdio,
    pub parent: Parent,
    /// The umask of its files. `None`: that of this process.
    pub umask: Option<u32>,
    /// The open `cgroup.procs` of its control group: it goes in before anything else happens.
    pub group: Option<std::fs::File>,
    /// `None`: nobody hears of what it is refused.
    pub heard: Option<Heard>,
}

/// Without the words of the program: a caller may have put into them what no log should have.
impl fmt::Debug for Words {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Words").field("program", &self.program).field("folder", &self.folder).finish_non_exhaustive()
    }
}

/// What happens to the program when the thread that started it ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parent {
    /// The system ends it.
    TakesItAlong,
    /// It goes on.
    LeavesIt,
}
