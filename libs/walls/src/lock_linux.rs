//! How the locks stand on Linux: Landlock, the filter of system calls, and marks that the system never takes from a process again.

use azlin_syscalls::{Machine, Who};

use crate::{
    asks::{Asks, Meets},
    lock::{By, Fault, Field, Lack, Lock, Locks},
    may::{May, Memory, Net, System, User},
    offers::{Filter, Landlock, Offers},
};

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
#[path = "lock_linux_test.rs"]
mod tests;
