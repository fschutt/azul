//! The list of what a hostile job must not be able to do on the machine it runs on, for example "read keys of the person" or "fill the disk".
//! Each way to run a native job (a [`Lane`]) says for each entry of the list how it is stopped.
//!
//! Whoever adds a [`Case`] has to add an answer for each lane, else azci does not compile. The answers for all systems are compiled everywhere,
//! so a missing answer for Windows shows up on a Mac too. They are in `lock_linux.rs`, `lock_windows.rs` and `lock_mac.rs`.
//!
//! A virtual machine for each job is an extra lock. Many rented servers cannot run one. Jobs run there all the same, and azci names what the
//! missing lock would have stopped. It is different when a lock of the box fails on a machine: then its native jobs wait until that is fixed
//! ([`start`]).
//!
//! An answer is only a claim until it was tested: each case has tests ([`Case::acts`]) that try the forbidden thing from inside the box
//! ([`Tried`]).

use serde::{Deserialize, Serialize};

use crate::{lock_linux, lock_mac, lock_windows};

/// One thing that a hostile job must not be able to do. [`Case::words`] says it as a sentence.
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

/// All cases, in the order in which azci shows them.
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

/// The system that a lane runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum System {
    Linux,
    Windows,
    Mac,
}

/// One way to run a program of a job directly on the machine, outside of the WASM engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    /// The box for native jobs on Linux (`own_box.rs`).
    LinuxBox,
    /// `@run-program` on Linux.
    LinuxProgram,
    /// `@linux PROGRAM`: a program that the person at this machine has put on a list (`native_linux.rs`).
    LinuxListed,
    /// `@run-program` on Windows.
    WindowsProgram,
    /// `@macos` (`native.rs`).
    MacStep,
    /// A virtual machine for each job, with its own kernel.
    LinuxMachine,
    WindowsMachine,
    MacMachine,
}

pub static LANES: [Lane; 8] = [Lane::LinuxBox, Lane::LinuxProgram, Lane::LinuxListed, Lane::WindowsProgram, Lane::MacStep, Lane::LinuxMachine, Lane::WindowsMachine, Lane::MacMachine];

/// How a lane stops a case.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Held {
    /// The box stops it. Each test of the case has to fail in the box.
    ByBox { what: &'static str },
    /// Only a virtual machine for each job stops it, for example an attack on a fault of the kernel. A lane without one runs the job and
    /// names the case.
    ByMachine { what: &'static str },
    /// The box should stop it and does not do so yet, or this lane has not been looked at. The lane takes no jobs of other people.
    NotHeld { why: &'static str },
}

/// Whether a job shares the kernel of the machine or has one of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Machine {
    OwnForEachJob,
    Shared,
}

/// One of the locks round a job. Each kind of job can have three of them ([`Kind::walls`]), and a network can demand all three.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Wall {
    /// The WASM engine.
    Engine,
    /// The box that the system offers: on Linux the native box, with its own files, processes and network.
    Box,
    /// An account of its own for azci, without administrator rights and without keys of a person in it.
    Account,
    /// A virtual machine for each job.
    VirtualMachine,
}

/// Whether a job runs in the WASM engine or directly on the machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Wasm,
    Native,
}

/// The state of a lock on this machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[must_use]
pub enum Up {
    Stands,
    /// The machine cannot have it. Jobs run, and azci says that it is missing.
    NotOffered,
    /// It is there, and this machine has not tested it yet with this version of azci. Jobs run, and azci says so. For a network that demands
    /// all three locks it counts as missing.
    Untried,
    /// A test got through it. Jobs that need it wait until it is fixed.
    Fault,
}

impl Kind {
    /// The three locks of such a job, the innermost first.
    pub fn walls(self) -> [Wall; 3] {
        match self {
            Kind::Wasm => [Wall::Engine, Wall::Box, Wall::VirtualMachine],
            Kind::Native => [Wall::Box, Wall::Account, Wall::VirtualMachine],
        }
    }
}

/// The locks that a network which demands all three would miss here. Empty when all three stand.
pub fn missing(kind: Kind, up: &dyn Fn(Wall) -> Up) -> Vec<(Wall, Up)> {
    kind.walls().into_iter().map(|wall| (wall, up(wall))).filter(|(_, up)| *up != Up::Stands).collect()
}

/// One forbidden thing that a test tries, for example [`Act::ReadKeyFile`]: open a key of the person.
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

/// The result of one test.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[must_use]
pub enum Tried {
    Refused,
    GotOut,
    /// The test could not run, so its lock counts as untested.
    NotTried,
}

impl Case {
    /// The case as part of a sentence. Example: "a job could" + "fill the disk".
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

    /// The tests for this case. The case is proved when each of them was refused.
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

    /// Whether each job of this lane gets a virtual machine.
    pub fn machine(self) -> Machine {
        match self {
            Lane::LinuxMachine | Lane::WindowsMachine | Lane::MacMachine => Machine::OwnForEachJob,
            Lane::LinuxBox | Lane::LinuxProgram | Lane::LinuxListed | Lane::WindowsProgram | Lane::MacStep => Machine::Shared,
        }
    }

    /// How this lane stops the case, with the reason in words.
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

/// What is known about a case in a lane after the tests ran there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Stands {
    /// Each test was refused.
    Proved,
    /// The lane has a lock for it, and this test of it has not run.
    Untried(Act),
    /// This test got through the lock.
    Broken(Act),
    /// Only a virtual machine for each job would stop it, and this lane has none.
    NeedsMachine(&'static str),
    NotHeld(&'static str),
}

/// Whether a lane may run native jobs.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Start {
    /// It may. `named` is what azci tells the person: cases that only a virtual machine would stop, and locks that are untested.
    Runs { named: Vec<(Case, Stands)> },
    /// It may not, because of these cases.
    Refused { faults: Vec<(Case, Stands)> },
}

/// Puts the answer of the lane and the results of the tests together. `said` gives the result of a test, or `None` if it has not run.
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

/// Goes through all cases and says whether the lane may run native jobs. `native_policy.rs` asks this for the jobs of other people.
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
