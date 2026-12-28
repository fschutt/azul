use azlin_syscalls::{Internet, Local, Sockets};

use super::*;
use crate::{
    lock::{accept_none, Answer, NotStarted, Which},
    may::{Files, Limits, OwnProcess, To},
    variables::Variables,
};

const ME: u32 = 1000;

fn may(calls: Who, net: Net) -> May {
    let files = Files { run: Vec::new(), read: vec!["/app".into()], write: Vec::new(), sockets: Vec::new(), system: System::Libraries, own_process: OwnProcess::Closed };
    May { around: Around::TheMachine, files, hidden: Vec::new(), net, calls, user: User::OfItsOwn(ME), limits: Limits { open: 64, file: 1 << 20, memory: Memory::HeldByTheCaller }, variables: Variables::none() }
}

fn on(version: u32) -> Offers {
    Offers { landlock: Landlock::Version(version), filter: Filter::There }
}

fn some_ports() -> Net {
    Net::Only { listen: vec![80], connect: Vec::new(), datagrams: Vec::new() }
}

fn by_the_watch() -> Net {
    Net::ByTheWatch { to: To::Nothing, local: None }
}

fn step() -> Who {
    Who::CiEngine(Sockets { local: Local::Closed, internet: Internet::Tcp })
}

fn accept_all(_: Lack) -> Answer {
    Answer::Accept
}

#[test]
fn an_engine_of_a_step_needs_nothing_newer_than_linux_6_12() {
    let locks = locks(&may(step(), by_the_watch()), on(6), ME);
    assert!(locks.judged(accept_none).is_ok(), "{locks:?}");
    // the engine sets the rights and times of files for its guests, and the watch makes these calls after a look at the file
    assert_eq!((locks.ports, locks.attributes), (Lock::Held(By::Watch), Lock::Held(By::Watch)));
}

#[test]
fn without_landlock_no_program_starts_whatever_the_caller_accepts() {
    for landlock in [Landlock::NotBuilt, Landlock::SwitchedOff, Landlock::Closed(1), Landlock::Version(0)] {
        let locks = locks(&may(Who::Engine, some_ports()), Offers { landlock, filter: Filter::There }, ME);
        assert_eq!(locks.files, Lock::Refused(Fault::NoLandlock(landlock)));
        assert!(matches!(locks.judged(accept_all), Err(NotStarted::Refused(_))));
    }
}

#[test]
fn without_the_filter_no_program_starts() {
    let locks = locks(&may(Who::Engine, some_ports()), Offers { landlock: Landlock::Version(12), filter: Filter::NotThere }, ME);
    assert_eq!(locks.calls, Lock::Refused(Fault::NoFilter));
    assert!(matches!(locks.judged(accept_all), Err(NotStarted::Refused(_))));
}

#[test]
fn an_older_kernel_lacks_what_its_landlock_does_not_know() {
    let at = |version| locks(&may(Who::Engine, some_ports()), on(version), ME);
    assert_eq!(at(2).files, Lock::NotOffered(Lack::CutsFiles));
    assert_eq!(at(3).files, Lock::Held(By::Landlock(3)));
    assert_eq!(at(3).ports, Lock::NotOffered(Lack::EveryPort));
    assert_eq!(at(4).ports, Lock::Held(By::Landlock(4)));
    assert_eq!(at(5).processes, Lock::NotOffered(Lack::SignalsToOthers));
    assert_eq!(at(6).processes, Lock::Held(By::Landlock(6)));
}

#[test]
fn a_lack_stops_the_start_until_the_caller_accepts_it() {
    let locks = locks(&may(Who::Engine, some_ports()), on(5), ME);
    let Err(NotStarted::NotAccepted(lacks)) = locks.judged(accept_none) else { panic!("{locks:?}") };
    assert!(lacks.contains(&(Which::Processes, Lack::SignalsToOthers)), "{lacks:?}");
    assert!(locks.judged(accept_all).is_ok());
}

/// The answers for the network come from the filter itself: a list that opens a socket is told as a lack, and one that closes it is held.
#[test]
fn the_answer_follows_the_list_of_calls() {
    let machine = Machine::here().unwrap();
    for calls in [Who::Engine, Who::Host, Who::Job { bound: false }] {
        let asks = Asks::of(calls, machine);
        let locks = locks(&may(calls, some_ports()), on(8), ME);
        let udp = INTERNET.iter().any(|family| asks.call("socket", [*family, UDP, 0, 0, 0, 0]) != Meets::Refusal);
        assert_eq!(locks.datagrams, if udp { Lock::NotOffered(Lack::EveryDatagram) } else { Lock::Held(By::Filter) }, "{calls:?}");
        let others = INTERNET.iter().any(|family| OTHER_STREAMS.iter().any(|protocol| asks.call("socket", [*family, TCP, *protocol, 0, 0, 0]) != Meets::Refusal));
        assert_eq!(locks.streams == Lock::NotOffered(Lack::OtherStreams), others, "{calls:?}");
    }
}

#[test]
fn a_program_that_makes_local_sockets_needs_landlock_9_or_a_box() {
    let job = Who::Job { bound: false };
    assert_eq!(locks(&may(job, some_ports()), on(8), ME).services, Lock::NotOffered(Lack::SocketsOfOthers));
    assert_eq!(locks(&may(job, some_ports()), on(9), ME).services, Lock::Held(By::Landlock(9)));
    // a network of its own is no root of its own: the sockets lie in folders
    assert_eq!(locks(&may(job, Net::OfItsBox), on(8), ME).services, Lock::NotOffered(Lack::SocketsOfOthers));
    assert_eq!(locks(&May { around: Around::ABox, ..may(job, Net::OfItsBox) }, on(8), ME).services, Lock::Held(By::Box));
    assert_eq!(locks(&may(Who::Engine, some_ports()), on(1), ME).services, Lock::Held(By::Filter));
}

#[test]
fn the_watch_and_its_list_go_together() {
    let wrong = Lock::Refused(Fault::NetWithoutItsCalls);
    assert_eq!(locks(&may(Who::Engine, by_the_watch()), on(12), ME).ports, wrong);
    assert_eq!(locks(&may(step(), some_ports()), on(12), ME).ports, wrong);
    assert_eq!(locks(&may(step(), Net::Closed), on(12), ME).ports, wrong);
}

#[test]
fn the_user_is_its_own_or_a_lack_or_a_fault() {
    let with = |user| locks(&May { user, ..may(Who::Engine, Net::Closed) }, on(12), ME).user;
    assert_eq!(with(User::OfItsOwn(ME)), Lock::Held(By::User));
    assert_eq!(with(User::Shared), Lock::NotOffered(Lack::SharedUser));
    assert_eq!(with(User::OfItsOwn(7)), Lock::Refused(Fault::OtherUser { wanted: 7, is: ME }));
    assert_eq!(with(User::Container("a site".into())), Lock::Refused(Fault::NotForThisSystem(Field::User)));
}

#[test]
fn memory_is_held_by_somebody_or_a_lack() {
    let with = |memory| locks(&May { limits: Limits { open: 64, file: 1, memory }, ..may(Who::Engine, Net::Closed) }, on(12), ME).limits;
    assert_eq!(with(Memory::HeldByTheCaller), Lock::Held(By::System));
    assert_eq!(with(Memory::Open), Lock::NotOffered(Lack::MemoryOfTheMachine));
    assert_eq!(with(Memory::Most(1 << 30)), Lock::Refused(Fault::NotForThisSystem(Field::Memory)));
}

#[test]
fn a_program_of_a_job_changes_the_attributes_of_files_unless_it_has_a_box() {
    let job = may(Who::Job { bound: false }, some_ports());
    assert_eq!(locks(&job, on(12), ME).attributes, Lock::NotOffered(Lack::AttributesOfFiles));
    assert_eq!(locks(&May { around: Around::ABox, ..job }, on(12), ME).attributes, Lock::Held(By::Box));
    for engine in [Who::Engine, Who::Host] {
        assert_eq!(locks(&may(engine, Net::Closed), on(12), ME).attributes, Lock::Held(By::Watch));
    }
}

#[test]
fn an_open_proc_is_told() {
    let mut open = may(Who::Engine, Net::Closed);
    assert_eq!(locks(&open, on(12), ME).words_of_others, Lock::Held(By::Landlock(12)));
    open.files.read.push("/proc".into());
    assert_eq!(locks(&open, on(12), ME).words_of_others, Lock::NotOffered(Lack::CommandLinesOfOthers));
    open.files.read.clear();
    open.files.run.push("/proc/1".into());
    assert_eq!(locks(&open, on(12), ME).words_of_others, Lock::NotOffered(Lack::CommandLinesOfOthers));
    open.files.run.clear();
    open.files.system = System::Programs;
    assert_eq!(locks(&open, on(12), ME).words_of_others, Lock::NotOffered(Lack::CommandLinesOfOthers));
    open.net = Net::OfItsBox;
    assert_eq!(locks(&open, on(12), ME).words_of_others, Lock::NotOffered(Lack::CommandLinesOfOthers), "a network of its own is no box");
    open.around = Around::ABox;
    assert_eq!(locks(&open, on(12), ME).words_of_others, Lock::Held(By::Box));
}

#[test]
fn a_program_of_a_job_listens_and_pings_past_the_rules_for_ports() {
    let locks = locks(&may(Who::Job { bound: false }, some_ports()), on(12), ME);
    assert_eq!((locks.ports, locks.datagrams), (Lock::NotOffered(Lack::ListensAnywhere), Lock::NotOffered(Lack::EveryDatagram)));
}
