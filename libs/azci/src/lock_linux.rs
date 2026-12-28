//! Linux: what each lane has against the cases of `lock_cases.rs`.

use crate::lock_cases::{Case, Held};

/// The lane has not answered the case yet. It counts as no lock.
static NOT_YET: Held = Held::Open { why: "not answered yet" };

/// The native box (`own_box.rs`).
pub fn in_box(case: Case) -> Held {
    match case {
        Case::ReadsKeys | Case::ChangesRunner => Held::Lock { what: "only the folders of the job are in the box" },
        Case::ReadsAzciMemory | Case::SeesOthers => Held::Lock { what: "it has process numbers of its own" },
        Case::FileThroughLink => Held::Lock { what: "azci opens the files of a job below its folder and through no link" },
        Case::LeavesProcess | Case::FalseEnd => Held::Lock { what: "the kernel ends everything in the box with its first process, and azci reads the end from outside" },
        Case::LeavesFiles | Case::ReadsOtherJobs => Held::Lock { what: "it has mounts of its own, and they go with the box" },
        Case::ChangesSharedCache => Held::Lock { what: "a job of another branch writes into a layer that goes with the box" },
        Case::SurvivesRestart | Case::TalksToServices => Held::Lock { what: "no service of the machine is in the box" },
        Case::LocalPorts | Case::LocalNetwork => Held::Lock { what: "it has a network of its own with nothing in it" },
        Case::InternetPastDoor | Case::NetworkThroughSystem => Held::Lock { what: "only the door leads out, to the hosts that were opened" },
        Case::UsesUpMemory => Held::Lock { what: "the kernel counts its memory" },
        Case::UsesUpProcesses => Held::Lock { what: "the kernel counts its processes" },
        Case::UsesUpProcessors => Held::Lock { what: "the kernel shares out the processors" },
        Case::UsesUpDisk => Held::Lock { what: "azci counts its files, its disk and its log" },
        Case::UsesUpHandles => Held::Lock { what: "each process may open so many files" },
        Case::RunsForever => Held::Lock { what: "the job has a time" },
        Case::GetsMoreRights => Held::Lock { what: "it has no rights and can get none" },
        Case::OddSystemCalls => Held::Lock { what: "a filter lets through the calls that builds need" },
        Case::Desktop => Held::Lock { what: "no screen is in the box, and the filter stops typing into a terminal" },
        Case::SharedObjects => Held::Lock { what: "it has pipes and shared memory of its own" },
        Case::EntersWhileBuilt => Held::Lock { what: "the walls stand before the first program of the job starts" },
        Case::Devices => Held::Lock { what: "it has a /dev of its own with a few harmless files" },
        Case::KernelHole => Held::Open { why: "the box shares the kernel of the machine" },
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

/// `@linux PROGRAM` (`native_linux.rs`).
pub fn listed(case: Case) -> Held {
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

/// A machine of its own for each job.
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
