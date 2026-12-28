//! What is held, what this machine does not offer, and what is wrong.

use std::{io, path::PathBuf};

use azlin_syscalls::{Machine, Who};

use crate::{
    asks::{Asks, Meets},
    may::{May, Memory, Net, System, User},
    offers::{Filter, Landlock, Offers},
};

/// How one lock stands.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lock {
    Held(By),
    /// The machine cannot do it. The program starts only when the caller accepts this.
    NotOffered(Lack),
    /// The program does not start, whatever the caller accepts.
    Refused(Fault),
}

/// What holds a lock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    /// Landlock of this version.
    Landlock(u32),
    /// The filter of system calls.
    Filter,
    /// The watch, which makes the connections of the program after a look at the address.
    Watch,
    /// Marks that the system never takes from a process again.
    System,
    /// A user of its own.
    User,
    /// The box around it, which the caller answers for.
    Box,
    /// Windows: the container, which opens only what names it.
    Container,
    /// Windows: the job object.
    Job,
    /// Windows: the switches of the process, which it cannot take back.
    Switches,
}

/// What a machine does not have, one name for each. A new one does not compile until every [`Policy`] says something about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Lack {
    /// Before Landlock 3 (Linux 6.2): files outside of its folders that its user may write can be cut short.
    CutsFiles,
    /// Before Landlock 4 (Linux 6.7): it connects to every TCP port and listens on it.
    EveryPort,
    /// Before Landlock 10 (Linux 7.2): it sends datagrams to every address.
    EveryDatagram,
    /// Streams that are no plain TCP (MPTCP, SCTP, SMC) are open, and the rules for ports do not see them.
    OtherStreams,
    /// Before Landlock 12 (Linux 7.4): a send with `MSG_FASTOPEN` connects past the rules for ports.
    SendsThatConnect,
    /// It connects to sockets of other programs of this machine: before Landlock 9 (Linux 7.1) by their path, before 6 (Linux 6.12) by a name.
    SocketsOfOthers,
    /// Before Landlock 6 (Linux 6.12): it sends signals to other processes of its user.
    SignalsToOthers,
    /// `/proc` is open to it: it sees the command lines of other processes. Their environments stay closed.
    CommandLinesOfOthers,
    /// It runs as the same user as other programs.
    SharedUser,
    /// Nobody holds its memory.
    MemoryOfTheMachine,
    /// Windows has no list of the system calls that a program may make.
    ListOfCalls,
    /// The usual container of Windows and not the strict one: what Windows opens to every container is open, its own files and some of its services.
    CommonContainer,
    /// Windows does not limit the open files of a program and the size of a file.
    LimitsOfFiles,
}

/// What is wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// This crate has no locks for this system yet.
    NotBuilt,
    /// Without Landlock nothing keeps the program from files.
    NoLandlock(Landlock),
    /// No filter of system calls, or no list for this processor.
    NoFilter,
    /// The description opens the whole disk.
    OpensEverything(PathBuf),
    OpensHidden { open: PathBuf, hidden: PathBuf },
    /// A path that the caller named, and what the system says of it.
    Path { path: PathBuf, error: io::ErrorKind },
    /// [`Net::ByTheWatch`] and [`Who::CiEngine`] go together, and one of them is missing.
    NetWithoutItsCalls,
    /// This system, or this crate on it, cannot do what this field says.
    NotForThisSystem(Field),
    /// Windows: the container of the program could not be made. The number is the error of the system.
    Container(i32),
    /// Windows: the job object could not be made. The number is the error of the system.
    Job(i32),
    /// This process is not the user that the program shall be.
    OtherUser { wanted: u32, is: u32 },
    /// The new process could not take this step before the program began. The number is the error of the system.
    Step { step: Step, error: i32 },
    /// The program was started, and the system does not say of it what it should. It was ended.
    NotSeen(Seen),
}

/// The fields of [`May`] and [`crate::Words`] that not every system knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    /// [`May::net`]
    Net,
    /// [`May::user`]
    User,
    /// [`crate::Limits::memory`], also when the caller says that he holds it and names no control group.
    Memory,
    /// [`crate::Words::handles`]
    Handles,
    /// [`crate::Words::group`]
    Group,
    /// [`crate::Words::umask`]
    Umask,
    /// [`crate::Words::name`]
    Name,
    /// [`crate::Words::parent`]
    Parent,
}

/// What the new process does before the program begins, in this order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Step {
    Session = 1,
    Parent,
    Group,
    Handles,
    Limits,
    NoNewRights,
    OwnProcess,
    Landlock,
    /// The root of the disk was opened behind Landlock, which has to fail.
    TryLandlock,
    Calls,
}

impl Step {
    pub(crate) fn of(byte: u8) -> Option<Step> {
        [Step::Session, Step::Parent, Step::Group, Step::Handles, Step::Limits, Step::NoNewRights, Step::OwnProcess, Step::Landlock, Step::TryLandlock, Step::Calls]
            .into_iter()
            .find(|step| *step as u8 == byte)
    }
}

/// What was looked for from outside.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    /// What the system says of the process could not be read.
    Status(io::ErrorKind),
    NoNewRights,
    Filter,
    /// The kernel gave no watch over its calls: another one stands above this process.
    Watch,
    /// Windows: it is in another container than it should be, or it has rights that nobody gave it.
    Container,
    /// Windows: it is not in its job object.
    Job,
    /// Windows: one of its switches is not on.
    Switches,
}

/// The names of the locks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Which {
    /// Files and folders, and which programs may start.
    Files,
    /// TCP ports to connect to and to listen on.
    Ports,
    /// UDP.
    Datagrams,
    /// Streams that the rules for ports do not see.
    Streams,
    /// Sockets of this machine that belong to others.
    Services,
    /// The system calls.
    Calls,
    /// Signals to other processes, and looking into them.
    Processes,
    /// What other processes were started with.
    WordsOfOthers,
    /// No program gets more rights than it was started with.
    Rights,
    /// The files that were open when it was started.
    Handles,
    User,
    Limits,
}

/// Every lock with how it stands.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Locks {
    pub files: Lock,
    pub ports: Lock,
    pub datagrams: Lock,
    pub streams: Lock,
    pub services: Lock,
    pub calls: Lock,
    pub processes: Lock,
    pub words_of_others: Lock,
    pub rights: Lock,
    pub handles: Lock,
    pub user: Lock,
    pub limits: Lock,
}

/// What the caller says to a [`Lack`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Accept,
    Refuse,
}

/// The caller's answer to each lack. Write it as a `match` without `_`.
pub type Policy = fn(Lack) -> Answer;

/// For a machine that runs the code of others.
#[must_use]
pub fn accept_none(_: Lack) -> Answer {
    Answer::Refuse
}

/// Why no program runs.
#[derive(Debug)]
pub enum NotStarted {
    /// These locks have a fault.
    Refused(Vec<(Which, Fault)>),
    /// The machine lacks these, and the caller did not accept them.
    NotAccepted(Vec<(Which, Lack)>),
    /// The locks were ready, and the program did not begin: it is not there, or it is no program.
    Program(io::Error),
    /// This machine could not make what is needed to start one.
    System(io::Error),
}

impl Locks {
    fn all(&self) -> [(Which, &Lock); 12] {
        // by name, so that a new field does not compile until it stands here
        let Locks { files, ports, datagrams, streams, services, calls, processes, words_of_others, rights, handles, user, limits } = self;
        [
            (Which::Files, files),
            (Which::Ports, ports),
            (Which::Datagrams, datagrams),
            (Which::Streams, streams),
            (Which::Services, services),
            (Which::Calls, calls),
            (Which::Processes, processes),
            (Which::WordsOfOthers, words_of_others),
            (Which::Rights, rights),
            (Which::Handles, handles),
            (Which::User, user),
            (Which::Limits, limits),
        ]
    }

    pub fn iter(&self) -> impl Iterator<Item = (Which, &Lock)> {
        self.all().into_iter()
    }

    /// What the caller accepts of them, or why the program does not start. Faults come first.
    ///
    /// # Errors
    ///
    /// [`NotStarted::Refused`] or [`NotStarted::NotAccepted`], each with all that there are.
    pub fn judged(&self, policy: Policy) -> Result<(), NotStarted> {
        let (mut faults, mut lacks) = (Vec::new(), Vec::new());
        for (which, lock) in self.iter() {
            match lock {
                Lock::Held(_) => {}
                Lock::NotOffered(lack) => match policy(*lack) {
                    Answer::Accept => {}
                    Answer::Refuse => lacks.push((which, *lack)),
                },
                Lock::Refused(fault) => faults.push((which, fault.clone())),
            }
        }
        match (faults.is_empty(), lacks.is_empty()) {
            (false, _) => Err(NotStarted::Refused(faults)),
            (true, false) => Err(NotStarted::NotAccepted(lacks)),
            (true, true) => Ok(()),
        }
    }
}

const TCP: u64 = 1;
const UDP: u64 = 2;
/// IPv4 and IPv6.
static INTERNET: [u64; 2] = [2, 10];
/// SCTP, SMC and MPTCP.
static OTHER_STREAMS: [u64; 3] = [132, 256, 262];
/// `MSG_FASTOPEN`.
const CONNECTS: u64 = 0x2000_0000;

/// How the locks for `may` stand on a machine that offers `offers`. It starts nothing. `me` is the user of this process.
pub fn locks(may: &May, offers: Offers, me: u32) -> Locks {
    let asks = Machine::here().filter(|_| offers.filter == Filter::There).map(|machine| Asks::of(may.calls, machine));
    let version = match offers.landlock {
        Landlock::Version(version @ 1..) => version,
        // a kernel does not say 0
        Landlock::Version(0) | Landlock::NotBuilt | Landlock::SwitchedOff | Landlock::Closed(_) => 0,
    };
    let landlock = |lock: Lock| if version == 0 { Lock::Refused(Fault::NoLandlock(offers.landlock)) } else { lock };
    let from = |least: u32, lack: Lack| if version >= least { Lock::Held(By::Landlock(version)) } else { Lock::NotOffered(lack) };
    let by_filter = |lock: &dyn Fn(&Asks) -> Lock| asks.as_ref().map_or(Lock::Refused(Fault::NoFilter), lock);
    let closed = |asks: &Asks, kind: u64, protocol: u64| INTERNET.iter().all(|family| asks.call("socket", [*family, kind, protocol, 0, 0, 0]) == Meets::Refusal);
    let watched = |asks: &Asks| ["connect", "bind"].iter().all(|call| asks.call(call, [0; 6]) == Meets::TheWatch);
    let is_ci = matches!(may.calls, Who::CiEngine(_));

    let ports = match &may.net {
        Net::OfItsBox => Lock::Held(By::Box),
        Net::ByTheWatch { .. } => by_filter(&|asks| if is_ci && watched(asks) { Lock::Held(By::Watch) } else { Lock::Refused(Fault::NetWithoutItsCalls) }),
        Net::Closed | Net::Only { .. } if is_ci => Lock::Refused(Fault::NetWithoutItsCalls),
        Net::Closed => by_filter(&|asks| if closed(asks, TCP, 0) { Lock::Held(By::Filter) } else { from(4, Lack::EveryPort) }),
        Net::Only { .. } => from(4, Lack::EveryPort),
    };
    let datagrams = match &may.net {
        Net::OfItsBox => Lock::Held(By::Box),
        Net::Closed | Net::Only { .. } | Net::ByTheWatch { .. } => by_filter(&|asks| if closed(asks, UDP, 0) { Lock::Held(By::Filter) } else { from(10, Lack::EveryDatagram) }),
    };
    let streams = match &may.net {
        Net::OfItsBox => Lock::Held(By::Box),
        Net::Closed | Net::Only { .. } | Net::ByTheWatch { .. } => by_filter(&|asks| {
            // the watch sees every connection, whatever its protocol, but not a send
            let others = watched(asks) || OTHER_STREAMS.iter().all(|protocol| closed(asks, TCP, *protocol));
            let sends = closed(asks, TCP, 0)
                || [("sendto", 3), ("sendmsg", 2), ("sendmmsg", 3)].iter().all(|(call, at)| {
                    let mut arguments = [0; 6];
                    arguments[*at] = CONNECTS;
                    asks.call(call, arguments) == Meets::Refusal
                });
            match (others, sends) {
                (true, true) => Lock::Held(By::Filter),
                (false, _) => Lock::NotOffered(Lack::OtherStreams),
                (true, false) => from(12, Lack::SendsThatConnect),
            }
        }),
    };
    let services = by_filter(&|asks| {
        if asks.call("socket", [1, TCP, 0, 0, 0, 0]) == Meets::Refusal {
            Lock::Held(By::Filter)
        } else if watched(asks) {
            Lock::Held(By::Watch)
        } else if may.net == Net::OfItsBox {
            Lock::Held(By::Box)
        } else {
            from(9, Lack::SocketsOfOthers)
        }
    });
    let opens_processes = may.files.system == System::Programs || may.files.read.iter().chain(&may.files.write).any(|path| path.starts_with("/proc"));
    Locks {
        files: landlock(from(3, Lack::CutsFiles)),
        ports: landlock(ports),
        datagrams: landlock(datagrams),
        streams: landlock(streams),
        services: landlock(services),
        calls: by_filter(&|_| Lock::Held(By::Filter)),
        processes: landlock(from(6, Lack::SignalsToOthers)),
        words_of_others: landlock(match (opens_processes, may.net == Net::OfItsBox) {
            (false, _) => Lock::Held(By::Landlock(version)),
            (true, true) => Lock::Held(By::Box),
            (true, false) => Lock::NotOffered(Lack::CommandLinesOfOthers),
        }),
        rights: Lock::Held(By::System),
        handles: Lock::Held(By::System),
        user: match &may.user {
            User::Shared => Lock::NotOffered(Lack::SharedUser),
            User::OfItsOwn(wanted) if *wanted == me => Lock::Held(By::User),
            User::OfItsOwn(wanted) => Lock::Refused(Fault::OtherUser { wanted: *wanted, is: me }),
            User::Container(_) => Lock::Refused(Fault::NotForThisSystem(Field::User)),
        },
        limits: match may.limits.memory {
            Memory::HeldByTheCaller => Lock::Held(By::System),
            Memory::Most(_) => Lock::Refused(Fault::NotForThisSystem(Field::Memory)),
            Memory::Open => Lock::NotOffered(Lack::MemoryOfTheMachine),
        },
    }
}

#[cfg(test)]
#[path = "lock_test.rs"]
mod tests;
