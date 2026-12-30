//! How each way to run a job on a Mac stops the cases of `lock_cases.rs`.

use crate::lock_cases::{Case, Held};

/// The answer of a lane that has not been looked at yet. It counts as "not stopped".
static NOT_YET: Held = Held::NotHeld { why: "not answered yet" };

/// `@macos` (`native.rs`), in the box of `mac_box.rs`: the sandbox profile, the user of its own, the limits, and a folder that is copied in and out.
///
/// The user of its own is there when the administrator has made it. Without it a job of the owner runs only after a yes for its repository, and is told what
/// is missing; the job of somebody else does not start.
pub fn step(case: Case) -> Held {
    match case {
        Case::ReadsKeys => Held::ByBox { what: "the sandbox opens the folder of the job only, and its user of its own reads the environment of no other program" },
        Case::ReadsAzciMemory => Held::ByBox { what: "the sandbox lets it signal its own programs only, and the kernel tells a user nothing of the programs of another but names and numbers" },
        Case::FileThroughLink => Held::ByBox { what: "files come back after all programs have ended, no link is followed, and a file with a name elsewhere stays" },
        Case::ChangesRunner => Held::ByBox { what: "the sandbox lets it write its own folder only" },
        Case::LeavesProcess => Held::ByBox { what: "with a user of its own every program of that user is ended; without one azci ends those that it finds by their sandbox, and tells the person that one can go on" },
        Case::LeavesFiles => Held::ByBox { what: "it writes its own folder only, and that goes with it" },
        Case::ReadsOtherJobs => Held::ByBox { what: "one job at a time, and what one left is removed before the next begins" },
        Case::ChangesSharedCache => Held::ByBox { what: "it sees no cache" },
        Case::SurvivesRestart => Held::ByBox { what: "the sandbox closes the folders and the service where a start is written down" },
        Case::LocalPorts | Case::LocalNetwork | Case::InternetPastDoor => Held::ByBox { what: "the sandbox closes the network but for the door" },
        Case::NetworkThroughSystem => Held::ByBox { what: "the sandbox closes the services that look names up and fetch" },
        Case::UsesUpMemory => Held::ByBox { what: "azci counts its memory and its places of shared memory twice a second and ends it" },
        Case::UsesUpProcesses => Held::ByBox { what: "the kernel limits the processes of its user" },
        // it gives way to others and has no limit: macOS has none that a program could set
        Case::UsesUpProcessors => Held::ByMachine { what: "a limit of the processors" },
        Case::UsesUpDisk => Held::ByBox { what: "the size of a file is limited, and azci counts its files, its log and the free room" },
        Case::UsesUpHandles => Held::ByBox { what: "the kernel limits the open files of each program" },
        Case::RunsForever => Held::ByBox { what: "azci ends it when its time is over, and a guard does when azci is gone" },
        Case::GetsMoreRights => Held::ByBox { what: "no program with the rights of another user starts in a sandbox" },
        Case::OddSystemCalls => Held::ByBox { what: "the sandbox opens a list of system calls by name, and refuses all others" },
        Case::KernelHole => Held::ByMachine { what: "a kernel of its own" },
        Case::TalksToServices => Held::ByBox { what: "the sandbox opens a short list of services" },
        Case::Desktop => Held::ByBox { what: "the sandbox closes the screen, the clipboard and the terminal" },
        Case::SharedObjects => Held::ByBox { what: "the sandbox lets it attach no shared memory and open no pipe of others" },
        // the names and numbers stay visible, also for a user of its own: the sandbox does not look at the call that lists them
        Case::SeesOthers => Held::ByMachine { what: "a list of processes of its own" },
        Case::EntersWhileBuilt => Held::ByBox { what: "earlier programs are ended first, and the sandbox is tried before the job starts" },
        Case::FalseEnd => Held::ByBox { what: "the system says how it ended, and what is not known is not passed" },
        Case::Devices => Held::ByBox { what: "the sandbox opens no device but the empty ones" },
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
