//! How each way to run a job on a Mac stops the cases of `lock_cases.rs`.

use crate::lock_cases::{Case, Held};

/// The answer of a lane that has not been looked at yet. It counts as "not stopped".
static NOT_YET: Held = Held::NotHeld { why: "not answered yet" };

/// `@macos` (`native.rs`).
pub fn step(case: Case) -> Held {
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
