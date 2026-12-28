//! How the locks stand on Linux: Landlock, the filter of system calls, and marks that the system never takes from a process again.

use azlin_syscalls::{Machine, Who};

use crate::{
    asks::{Asks, Meets},
    lock::{By, Fault, Field, Lack, Lock, Locks},
    may::{Around, May, Memory, Net, System, User},
    offers::{Filter, Landlock, Offers},
};

/// `SOCK_STREAM`, `SOCK_DGRAM` and `SOCK_SEQPACKET`.
const TCP: u64 = 1;
const UDP: u64 = 2;
const PACKETS: u64 = 5;
/// The ping of IPv4 and of IPv6.
static PING: [u64; 2] = [1, 58];
/// They change the rights, the owner, the times and the attributes of a file. No version of Landlock looks at them.
static ATTRIBUTES: [&str; 21] = [
    "chmod", "fchmod", "fchmodat", "fchmodat2", "chown", "fchown", "lchown", "fchownat", "utime", "utimes", "futimesat", "utimensat", "setxattr", "lsetxattr", "fsetxattr", "setxattrat", "removexattr",
    "lremovexattr", "fremovexattr", "removexattrat", "file_setattr",
];
/// The same by `ioctl`: `FS_IOC_SETFLAGS` and `FS_IOC_FSSETXATTR`.
static ATTRIBUTES_BY_REQUEST: [u64; 2] = [0x4008_6602, 0x401C_5820];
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
    let in_a_box = may.around == Around::ABox;
    // a `listen` without a `bind` takes a port that no rule names; the watch refuses that
    let listens_anywhere = |asks: &Asks| asks.call("listen", [0; 6]) == Meets::Open;

    let ports = match &may.net {
        Net::OfItsBox => Lock::Held(By::Box),
        Net::ByTheWatch { .. } => by_filter(&|asks| if is_ci && watched(asks) && !listens_anywhere(asks) { Lock::Held(By::Watch) } else { Lock::Refused(Fault::NetWithoutItsCalls) }),
        Net::Closed | Net::Only { .. } if is_ci => Lock::Refused(Fault::NetWithoutItsCalls),
        Net::Closed | Net::Only { .. } => by_filter(&|asks| match may.net {
            Net::Closed if closed(asks, TCP, 0) => Lock::Held(By::Filter),
            _ if version >= 4 && listens_anywhere(asks) => Lock::NotOffered(Lack::ListensAnywhere),
            _ => from(4, Lack::EveryPort),
        }),
    };
    let datagrams = match &may.net {
        Net::OfItsBox => Lock::Held(By::Box),
        Net::Closed | Net::Only { .. } | Net::ByTheWatch { .. } => by_filter(&|asks| {
            // Landlock looks at UDP only
            let ping = PING.iter().any(|protocol| !closed(asks, UDP, *protocol));
            match (ping, closed(asks, UDP, 0) && closed(asks, UDP, 17)) {
                (true, _) => Lock::NotOffered(Lack::EveryDatagram),
                (false, true) => Lock::Held(By::Filter),
                (false, false) => from(10, Lack::EveryDatagram),
            }
        }),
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
        let opens = |call: &str, kind: u64| asks.call(call, [1, kind, 0, 0, 0, 0]) != Meets::Refusal;
        // a datagram goes to any socket by its path, without a `connect`, and also from one end of a pair
        let datagrams = opens("socket", UDP) || opens("socketpair", UDP);
        let others = opens("socket", TCP) || opens("socket", PACKETS);
        match (datagrams, others) {
            (false, false) => Lock::Held(By::Filter),
            (false, true) if watched(asks) => Lock::Held(By::Watch),
            _ if in_a_box => Lock::Held(By::Box),
            _ => from(9, Lack::SocketsOfOthers),
        }
    });
    let named = may.files.run.iter().chain(&may.files.read).chain(&may.files.write);
    // a path that leads there under another name is a fault at the start
    let opens_processes = may.files.system == System::Programs || named.into_iter().any(|path| path.starts_with("/proc"));
    Locks {
        files: landlock(from(3, Lack::CutsFiles)),
        attributes: match in_a_box {
            true => Lock::Held(By::Box),
            false => by_filter(&|asks| {
                let requests = ATTRIBUTES_BY_REQUEST.iter().map(|request| asks.call("ioctl", [0, *request, 0, 0, 0, 0]));
                let all: Vec<Meets> = ATTRIBUTES.iter().map(|call| asks.call(call, [0; 6])).chain(requests).collect();
                match (all.contains(&Meets::Open), all.contains(&Meets::TheWatch)) {
                    (true, _) => Lock::NotOffered(Lack::AttributesOfFiles),
                    (false, true) => Lock::Held(By::Watch),
                    (false, false) => Lock::Held(By::Filter),
                }
            }),
        },
        ports: landlock(ports),
        datagrams: landlock(datagrams),
        streams: landlock(streams),
        services: landlock(services),
        calls: by_filter(&|_| Lock::Held(By::Filter)),
        processes: landlock(from(6, Lack::SignalsToOthers)),
        words_of_others: landlock(match (opens_processes, in_a_box) {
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
