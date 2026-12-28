//! How the locks stand on Windows: a container that opens only what names it, a job object, and the switches of a process.

use crate::{
    lock::{By, Fault, Field, Lack, Lock, Locks},
    may::{Around, May, Memory, Net, User},
};

/// How the locks for `may` stand. It starts nothing. What is held here is looked at once more in the new process, before its program begins.
pub fn locks(may: &May) -> Locks {
    let held = || Lock::Held(By::Container);
    let container = |lock: Lock| match may.user {
        User::Container(_) => lock,
        User::OfItsOwn(_) | User::Shared => Lock::Refused(Fault::NotForThisSystem(Field::User)),
    };
    // a container without a capability has no network, not even that of this machine, and there is nothing between that and all of it
    let net = || match may.net {
        Net::Closed => container(held()),
        Net::Only { .. } | Net::ByTheWatch { .. } | Net::OfItsBox => Lock::Refused(Fault::NotForThisSystem(Field::Net)),
    };
    Locks {
        files: match may.around {
            Around::TheMachine => container(held()),
            Around::ABox => Lock::Refused(Fault::NotForThisSystem(Field::Around)),
        },
        // the right to change them stands on the file itself, as every other right does
        attributes: container(held()),
        ports: net(),
        datagrams: net(),
        streams: net(),
        services: container(Lock::NotOffered(Lack::CommonContainer)),
        calls: Lock::NotOffered(Lack::ListOfCalls),
        processes: container(held()),
        words_of_others: container(held()),
        rights: Lock::Held(By::Switches),
        handles: Lock::Held(By::System),
        user: container(held()),
        limits: match may.limits.memory {
            Memory::Most(_) => Lock::NotOffered(Lack::LimitsOfFiles),
            Memory::HeldByTheCaller => Lock::Refused(Fault::NotForThisSystem(Field::Memory)),
            Memory::Open => Lock::NotOffered(Lack::MemoryOfTheMachine),
        },
    }
}

#[cfg(test)]
#[path = "lock_windows_test.rs"]
mod tests;
