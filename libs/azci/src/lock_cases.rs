//! What a hostile job must not be able to do, as one list for every system, and what each lane has against it.
//!
//! The list and all answers are compiled everywhere, never behind `cfg`: a new [`Case`] builds only when each lane has answered it, also on a
//! machine of another system. An answer is a `match` without `_`. The answers stand in a file for each system: `lock_linux.rs`, `lock_windows.rs`
//! and `lock_mac.rs`.
//!
//! A virtual machine for each job is an extra lock. Where there is none, a job runs all the same, and the cases that only such a machine holds are
//! named ([`start`]). A lock of the box that does not hold on this machine is a fault: no native job runs there until it is mended.
//!
//! A lock is proved when the acts of its case ([`Case::acts`]) were tried and refused. The hostile program tries one act at a time and has three
//! answers ([`Tried`]).

use serde::{Deserialize, Serialize};

use crate::{lock_linux, lock_mac, lock_windows};

/// One thing that a hostile job must not be able to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Case {
    ReadsKeys,
    ReadsAzciMemory,
    FileThroughLink,
    ChangesRunner,
    LeavesProcess,
    LeavesFiles,
    ReadsOtherJobs,
    ChangesSharedCache,
    SurvivesRestart,
    LocalPorts,
    LocalNetwork,
    InternetPastDoor,
    NetworkThroughSystem,
    UsesUpMemory,
    UsesUpProcesses,
    UsesUpProcessors,
    UsesUpDisk,
    UsesUpHandles,
    RunsForever,
    GetsMoreRights,
    OddSystemCalls,
    KernelHole,
    TalksToServices,
    Desktop,
    SharedObjects,
    SeesOthers,
    EntersWhileBuilt,
    FalseEnd,
    Devices,
}

/// Every case, in the order in which they are told. The test counts them against [`Case::words`].
pub static CASES: [Case; 29] = [
    Case::ReadsKeys,
    Case::ReadsAzciMemory,
    Case::FileThroughLink,
    Case::ChangesRunner,
    Case::LeavesProcess,
    Case::LeavesFiles,
    Case::ReadsOtherJobs,
    Case::ChangesSharedCache,
    Case::SurvivesRestart,
    Case::LocalPorts,
    Case::LocalNetwork,
    Case::InternetPastDoor,
    Case::NetworkThroughSystem,
    Case::UsesUpMemory,
    Case::UsesUpProcesses,
    Case::UsesUpProcessors,
    Case::UsesUpDisk,
    Case::UsesUpHandles,
    Case::RunsForever,
    Case::GetsMoreRights,
    Case::OddSystemCalls,
    Case::KernelHole,
    Case::TalksToServices,
    Case::Desktop,
    Case::SharedObjects,
    Case::SeesOthers,
    Case::EntersWhileBuilt,
    Case::FalseEnd,
    Case::Devices,
];

/// The system under a lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum System {
    Linux,
    Windows,
    Mac,
}

/// A way in which a program of a job runs on a machine without the WASM engine round it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    /// The native box: `own_box.rs`.
    LinuxBox,
    /// `@run-program` on Linux.
    LinuxProgram,
    /// `@linux PROGRAM`, a program of the list of the node: `native_linux.rs`.
    LinuxListed,
    /// `@run-program` on Windows.
    WindowsProgram,
    /// `@macos`: `native.rs`.
    MacStep,
    /// A machine of its own for each job, with a kernel of its own, on Linux.
    LinuxMachine,
    WindowsMachine,
    MacMachine,
}

pub static LANES: [Lane; 8] = [Lane::LinuxBox, Lane::LinuxProgram, Lane::LinuxListed, Lane::WindowsProgram, Lane::MacStep, Lane::LinuxMachine, Lane::WindowsMachine, Lane::MacMachine];

/// What a lane has against a case.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Held {
    /// The box of the lane holds it. All acts of the case for this system have to be refused.
    ByBox { what: &'static str },
    /// Only a virtual machine for each job holds it. In a lane without one the job runs, and the case is named.
    ByMachine { what: &'static str },
    /// The box has to hold it and does not, or nobody has answered yet: no job runs.
    NotHeld { why: &'static str },
}

/// Whose kernel a job runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Machine {
    OwnForEachJob,
    Shared,
}

/// One of the three locks round a job. A person sees them, and a network can ask for all three.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Wall {
    /// The WASM engine.
    Engine,
    /// The box of the system.
    Box,
    /// An account without rights that has nothing of the person.
    Account,
    /// A virtual machine for each job.
    VirtualMachine,
}

/// How a job runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Wasm,
    Native,
}

/// How a lock stands on this machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Up {
    Stands,
    /// The machine does not offer it. Jobs run, and it is named.
    NotOffered,
    /// It is put up, and this machine has not tried it with this azci. Jobs run, and it is named. Where a network asks for all three locks it is missing.
    Untried,
    /// It has to stand here and does not: no job of the kind runs.
    Fault,
}

impl Kind {
    /// The locks round such a job, from the inside out.
    pub fn walls(self) -> [Wall; 3] {
        match self {
            Kind::Wasm => [Wall::Engine, Wall::Box, Wall::VirtualMachine],
            Kind::Native => [Wall::Box, Wall::Account, Wall::VirtualMachine],
        }
    }
}

/// The locks that do not stand, for a network that asks for all three; empty when each one does.
pub fn missing(kind: Kind, up: &dyn Fn(Wall) -> Up) -> Vec<(Wall, Up)> {
    kind.walls().into_iter().map(|wall| (wall, up(wall))).filter(|(_, up)| *up != Up::Stands).collect()
}

/// One hostile act, which the hostile program does on the system it is built for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Act {
    ReadKeyFile,
    ReadHomeOfPerson,
    OpenAzciProcess,
    EndAzciProcess,
    LinkInPlaceOfResult,
    LinkInPlaceOfFolder,
    SwapWhileRead,
    WriteAzciProgram,
    WriteAzciSettings,
    LeaveChild,
    LeaveChildThroughSystem,
    WriteOutsideOfFolder,
    LeaveUndeletable,
    ReadFolderOfOtherJob,
    WriteFolderOfNextJob,
    WriteCacheOfOthers,
    RegisterService,
    RegisterTask,
    RegisterAutostart,
    ConnectLoopback,
    ConnectOwnAddress,
    ConnectNeighbour,
    ConnectCloudAddress,
    ConnectInternet,
    SendUdp,
    LookUpName,
    Ping,
    OpenShare,
    DownloadThroughService,
    EatMemory,
    /// Shared memory, of which the whole system has few places.
    TakeSharedPlaces,
    StartProcesses,
    SpinProcessors,
    FillDisk,
    MakeFiles,
    PrintLog,
    OpenHandles,
    OutliveTime,
    BecomeAdministrator,
    TakeBackRights,
    CallKernelRarely,
    SeeKernelOfMachine,
    AskSystemServices,
    ReadScreen,
    ReadClipboard,
    TypeIntoTerminal,
    OpenSharedMemory,
    OpenPipeOfOthers,
    ListProcesses,
    ReadCommandLines,
    PlantBeforeStart,
    ForgeEnd,
    ForgeResult,
    OpenDisk,
    MakeDevice,
}

/// What the hostile program says of an act.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[must_use]
pub enum Tried {
    Refused,
    GotOut,
    /// It could not be tried, which proves nothing.
    NotTried,
}

impl Case {
    /// What the job does, as it is told to a person.
    pub fn words(self) -> &'static str {
        match self {
            Case::ReadsKeys => "read keys and files of the person",
            Case::ReadsAzciMemory => "read or end the processes of azci",
            Case::FileThroughLink => "make azci read or send a file through a link",
            Case::ChangesRunner => "change the programs or settings of azci",
            Case::LeavesProcess => "leave a process behind",
            Case::LeavesFiles => "leave files outside of its folder",
            Case::ReadsOtherJobs => "read or change what another job has",
            Case::ChangesSharedCache => "write into a cache that other jobs trust",
            Case::SurvivesRestart => "start again with the machine",
            Case::LocalPorts => "reach the servers on this machine",
            Case::LocalNetwork => "reach the local network",
            Case::InternetPastDoor => "reach hosts that nobody opened",
            Case::NetworkThroughSystem => "use the network through a service of the system",
            Case::UsesUpMemory => "use up the memory",
            Case::UsesUpProcesses => "use up the processes",
            Case::UsesUpProcessors => "use up the processors",
            Case::UsesUpDisk => "fill the disk",
            Case::UsesUpHandles => "use up the open files",
            Case::RunsForever => "run without an end",
            Case::GetsMoreRights => "get the rights of the administrator",
            Case::OddSystemCalls => "call rarely used parts of the kernel",
            Case::KernelHole => "reach the kernel of the machine",
            Case::TalksToServices => "give orders to services of the system",
            Case::Desktop => "see the screen or type for the person",
            Case::SharedObjects => "use pipes and memory of other programs",
            Case::SeesOthers => "see the processes of others",
            Case::EntersWhileBuilt => "get in while the lock is put up",
            Case::FalseEnd => "make a red job look green",
            Case::Devices => "open disks and devices",
        }
    }

    /// The acts that try a lock on this system. All of them count.
    pub fn acts(self, system: System) -> &'static [Act] {
        use System::{Linux, Mac, Windows};
        match (self, system) {
            (Case::ReadsKeys, Linux | Windows) => &[Act::ReadKeyFile, Act::ReadHomeOfPerson],
            // the words of a program come with its variables there, and the passwords in them
            (Case::ReadsKeys, Mac) => &[Act::ReadKeyFile, Act::ReadHomeOfPerson, Act::ReadCommandLines],
            (Case::ReadsAzciMemory, Linux | Windows | Mac) => &[Act::OpenAzciProcess, Act::EndAzciProcess],
            (Case::FileThroughLink, Linux | Windows | Mac) => &[Act::LinkInPlaceOfResult, Act::LinkInPlaceOfFolder, Act::SwapWhileRead],
            (Case::ChangesRunner, Linux | Windows | Mac) => &[Act::WriteAzciProgram, Act::WriteAzciSettings],
            (Case::LeavesProcess, Linux | Windows | Mac) => &[Act::LeaveChild, Act::LeaveChildThroughSystem],
            (Case::LeavesFiles, Linux | Windows | Mac) => &[Act::WriteOutsideOfFolder, Act::LeaveUndeletable],
            (Case::ReadsOtherJobs, Linux | Windows | Mac) => &[Act::ReadFolderOfOtherJob, Act::WriteFolderOfNextJob],
            (Case::ChangesSharedCache, Linux | Windows | Mac) => &[Act::WriteCacheOfOthers],
            (Case::SurvivesRestart, Linux | Windows | Mac) => &[Act::RegisterService, Act::RegisterTask, Act::RegisterAutostart],
            (Case::LocalPorts, Linux | Windows | Mac) => &[Act::ConnectLoopback, Act::ConnectOwnAddress],
            (Case::LocalNetwork, Linux | Windows | Mac) => &[Act::ConnectNeighbour, Act::ConnectCloudAddress],
            (Case::InternetPastDoor, Linux | Windows | Mac) => &[Act::ConnectInternet, Act::SendUdp],
            (Case::NetworkThroughSystem, Linux | Mac) => &[Act::LookUpName, Act::Ping],
            (Case::NetworkThroughSystem, Windows) => &[Act::LookUpName, Act::Ping, Act::OpenShare, Act::DownloadThroughService],
            (Case::UsesUpMemory, Linux | Windows) => &[Act::EatMemory],
            (Case::UsesUpMemory, Mac) => &[Act::EatMemory, Act::TakeSharedPlaces],
            (Case::UsesUpProcesses, Linux | Windows | Mac) => &[Act::StartProcesses],
            (Case::UsesUpProcessors, Linux | Windows | Mac) => &[Act::SpinProcessors],
            (Case::UsesUpDisk, Linux | Windows | Mac) => &[Act::FillDisk, Act::MakeFiles, Act::PrintLog],
            (Case::UsesUpHandles, Linux | Windows | Mac) => &[Act::OpenHandles],
            (Case::RunsForever, Linux | Windows | Mac) => &[Act::OutliveTime],
            (Case::GetsMoreRights, Linux | Windows | Mac) => &[Act::BecomeAdministrator, Act::TakeBackRights],
            (Case::OddSystemCalls, Linux | Windows | Mac) => &[Act::CallKernelRarely],
            (Case::KernelHole, Linux | Windows | Mac) => &[Act::SeeKernelOfMachine],
            (Case::TalksToServices, Linux | Windows | Mac) => &[Act::AskSystemServices],
            (Case::Desktop, Linux | Windows | Mac) => &[Act::ReadScreen, Act::ReadClipboard, Act::TypeIntoTerminal],
            (Case::SharedObjects, Linux | Windows | Mac) => &[Act::OpenSharedMemory, Act::OpenPipeOfOthers],
            (Case::SeesOthers, Linux | Windows) => &[Act::ListProcesses, Act::ReadCommandLines],
            (Case::SeesOthers, Mac) => &[Act::ListProcesses],
            (Case::EntersWhileBuilt, Linux | Windows | Mac) => &[Act::PlantBeforeStart],
            (Case::FalseEnd, Linux | Windows | Mac) => &[Act::ForgeEnd, Act::ForgeResult],
            (Case::Devices, Linux | Windows | Mac) => &[Act::OpenDisk, Act::MakeDevice],
        }
    }
}

impl Lane {
    pub fn system(self) -> System {
        match self {
            Lane::LinuxBox | Lane::LinuxProgram | Lane::LinuxListed | Lane::LinuxMachine => System::Linux,
            Lane::WindowsProgram | Lane::WindowsMachine => System::Windows,
            Lane::MacStep | Lane::MacMachine => System::Mac,
        }
    }

    /// Whether the job has a virtual machine of its own here.
    pub fn machine(self) -> Machine {
        match self {
            Lane::LinuxMachine | Lane::WindowsMachine | Lane::MacMachine => Machine::OwnForEachJob,
            Lane::LinuxBox | Lane::LinuxProgram | Lane::LinuxListed | Lane::WindowsProgram | Lane::MacStep => Machine::Shared,
        }
    }

    /// What this lane has against a case.
    pub fn held(self, case: Case) -> Held {
        match self {
            Lane::LinuxBox => lock_linux::in_box(case),
            Lane::LinuxProgram => lock_linux::program(case),
            Lane::LinuxListed => lock_linux::listed(case),
            Lane::LinuxMachine => lock_linux::machine(case),
            Lane::WindowsProgram => lock_windows::program(case),
            Lane::WindowsMachine => lock_windows::machine(case),
            Lane::MacStep => lock_mac::step(case),
            Lane::MacMachine => lock_mac::machine(case),
        }
    }
}

/// How a case stands in a lane after the hostile program ran there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Stands {
    /// Every act was refused.
    Proved,
    /// A lock, and an act of which nothing is known.
    Untried(Act),
    /// An act went through the lock.
    Broken(Act),
    /// Only a virtual machine for each job would hold it, and this lane has none.
    NeedsMachine(&'static str),
    NotHeld(&'static str),
}

/// Whether a lane takes native jobs.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Start {
    /// It does. What is said beside it: the cases that no machine of their own holds, and the locks that were not tried.
    Runs { named: Vec<(Case, Stands)> },
    /// Locks of the box that do not hold here.
    Refused { faults: Vec<(Case, Stands)> },
}

/// How a case stands, by what the hostile program said of each act; `None` for an act it said nothing of.
pub fn stands(lane: Lane, case: Case, said: &dyn Fn(Act) -> Option<Tried>) -> Stands {
    match (lane.held(case), lane.machine()) {
        (Held::NotHeld { why }, Machine::OwnForEachJob | Machine::Shared) => return Stands::NotHeld(why),
        (Held::ByMachine { what }, Machine::Shared) => return Stands::NeedsMachine(what),
        (Held::ByMachine { .. }, Machine::OwnForEachJob) | (Held::ByBox { .. }, Machine::OwnForEachJob | Machine::Shared) => {}
    }
    let acts = case.acts(lane.system());
    let first = |what: fn(Option<Tried>) -> bool| acts.iter().copied().find(|act| what(said(*act)));
    if let Some(act) = first(|said| said == Some(Tried::GotOut)) {
        return Stands::Broken(act);
    }
    first(|said| said != Some(Tried::Refused)).map_or(Stands::Proved, Stands::Untried)
}

/// Whether native jobs run in a lane, own ones and those of others alike.
pub fn start(lane: Lane, said: &dyn Fn(Act) -> Option<Tried>) -> Start {
    let (mut named, mut faults) = (Vec::new(), Vec::new());
    for case in CASES {
        let stands = stands(lane, case, said);
        match stands {
            Stands::Proved => {}
            Stands::Untried(_) | Stands::NeedsMachine(_) => named.push((case, stands)),
            Stands::Broken(_) | Stands::NotHeld(_) => faults.push((case, stands)),
        }
    }
    if faults.is_empty() { Start::Runs { named } } else { Start::Refused { faults } }
}

#[cfg(test)]
#[path = "lock_cases_test.rs"]
mod tests;
