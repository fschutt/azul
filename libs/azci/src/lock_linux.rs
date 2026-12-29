//! How each way to run a job on Linux stops the cases of `lock_cases.rs`.

use crate::lock_cases::{Case, Held};

/// The answer of a lane that has not been looked at yet. It counts as "not stopped".
static NOT_YET: Held = Held::NotHeld { why: "not answered yet" };

/// The box for native jobs (`own_box.rs`).
pub fn in_box(case: Case) -> Held {
    match case {
        Case::ReadsKeys | Case::ChangesRunner => Held::ByBox { what: "only the folders of the job are in the box" },
        Case::ReadsAzciMemory | Case::SeesOthers => Held::ByBox { what: "it has process numbers of its own" },
        Case::FileThroughLink => Held::ByBox { what: "azci opens the files of a job below its folder and through no link" },
        Case::LeavesProcess | Case::FalseEnd => Held::ByBox { what: "the kernel ends everything in the box with its first process, and azci reads the end from outside" },
        Case::LeavesFiles | Case::ReadsOtherJobs => Held::ByBox { what: "it has mounts of its own, and they go with the box" },
        Case::ChangesSharedCache => Held::ByBox { what: "a job of another branch writes into a layer that goes with the box" },
        Case::SurvivesRestart | Case::TalksToServices => Held::ByBox { what: "no service of the machine is in the box" },
        Case::LocalPorts | Case::LocalNetwork => Held::ByBox { what: "it has a network of its own with nothing in it" },
        Case::InternetPastDoor | Case::NetworkThroughSystem => Held::ByBox { what: "only the door leads out, to the hosts that were opened" },
        Case::UsesUpMemory => Held::ByBox { what: "the kernel counts its memory" },
        Case::UsesUpProcesses => Held::ByBox { what: "the kernel counts its processes" },
        Case::UsesUpProcessors => Held::ByBox { what: "the kernel shares out the processors" },
        Case::UsesUpDisk => Held::ByBox { what: "azci counts its files, its disk and its log" },
        Case::UsesUpHandles => Held::ByBox { what: "each process may open so many files" },
        Case::RunsForever => Held::ByBox { what: "the job has a time" },
        Case::GetsMoreRights => Held::ByBox { what: "it has no rights and can get none" },
        Case::OddSystemCalls => Held::ByBox { what: "a filter lets through the calls that builds need" },
        Case::Desktop => Held::ByBox { what: "no screen is in the box, and the filter stops typing into a terminal" },
        Case::SharedObjects => Held::ByBox { what: "it has pipes and shared memory of its own" },
        Case::EntersWhileBuilt => Held::ByBox { what: "the walls stand before the first program of the job starts" },
        Case::Devices => Held::ByBox { what: "it has a /dev of its own with a few harmless files" },
        Case::KernelHole => Held::ByMachine { what: "a kernel of its own" },
    }
}

/// `@run-program`.
pub fn program(case: Case) -> Held {
    match case {
        Case::ReadsKeys
        | Case::ReadsAzciMemory
        | Case::FileThroughLink
        | Case::ChangesRunner
        | Case::LeavesProcess
        | Case::LeavesFiles
        | Case::ReadsOtherJobs
        | Case::ChangesSharedCache
        | Case::SurvivesRestart
        | Case::LocalPorts
        | Case::LocalNetwork
        | Case::InternetPastDoor
        | Case::NetworkThroughSystem
        | Case::UsesUpMemory
        | Case::UsesUpProcesses
        | Case::UsesUpProcessors
        | Case::UsesUpDisk
        | Case::UsesUpHandles
        | Case::RunsForever
        | Case::GetsMoreRights
        | Case::OddSystemCalls
        | Case::KernelHole
        | Case::TalksToServices
        | Case::Desktop
        | Case::SharedObjects
        | Case::SeesOthers
        | Case::EntersWhileBuilt
        | Case::FalseEnd
        | Case::Devices => NOT_YET,
    }
}

/// `@linux PROGRAM` (`native_linux.rs`). The program runs as the user of azci, outside of the box, and can do what that user can do. That is why
/// only jobs of the owner may start it.
pub fn listed(case: Case) -> Held {
    match case {
        Case::ReadsKeys
        | Case::ReadsAzciMemory
        | Case::ChangesRunner
        | Case::LeavesFiles
        | Case::ReadsOtherJobs
        | Case::ChangesSharedCache
        | Case::SurvivesRestart
        | Case::GetsMoreRights
        | Case::TalksToServices
        | Case::Desktop
        | Case::SharedObjects
        | Case::SeesOthers
        | Case::FalseEnd
        | Case::Devices => Held::NotHeld { why: "it runs as the user of azci and may do what that user may do" },
        Case::LocalPorts | Case::LocalNetwork | Case::InternetPastDoor | Case::NetworkThroughSystem => Held::NotHeld { why: "it has the network of the machine" },
        Case::UsesUpMemory | Case::UsesUpProcesses | Case::UsesUpProcessors | Case::LeavesProcess => Held::NotHeld { why: "it has limits only where the system hands azci a part of the machine" },
        Case::UsesUpDisk => Held::NotHeld { why: "azci ends it only when the disk is nearly full" },
        Case::UsesUpHandles => Held::NotHeld { why: "it may open as many files as the user of azci" },
        Case::OddSystemCalls => Held::NotHeld { why: "no filter stands before the kernel" },
        Case::EntersWhileBuilt => Held::NotHeld { why: "no lock is put up" },
        Case::FileThroughLink => Held::ByBox { what: "azci opens the files of a job below its folder and through no link" },
        Case::RunsForever => Held::ByBox { what: "the step has a time" },
        Case::KernelHole => Held::ByMachine { what: "a kernel of its own" },
    }
}

/// A virtual machine for each job.
pub fn machine(case: Case) -> Held {
    match case {
        Case::ReadsKeys
        | Case::ReadsAzciMemory
        | Case::FileThroughLink
        | Case::ChangesRunner
        | Case::LeavesProcess
        | Case::LeavesFiles
        | Case::ReadsOtherJobs
        | Case::ChangesSharedCache
        | Case::SurvivesRestart
        | Case::LocalPorts
        | Case::LocalNetwork
        | Case::InternetPastDoor
        | Case::NetworkThroughSystem
        | Case::UsesUpMemory
        | Case::UsesUpProcesses
        | Case::UsesUpProcessors
        | Case::UsesUpDisk
        | Case::UsesUpHandles
        | Case::RunsForever
        | Case::GetsMoreRights
        | Case::OddSystemCalls
        | Case::KernelHole
        | Case::TalksToServices
        | Case::Desktop
        | Case::SharedObjects
        | Case::SeesOthers
        | Case::EntersWhileBuilt
        | Case::FalseEnd
        | Case::Devices => NOT_YET,
    }
}
