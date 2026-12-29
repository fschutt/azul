use azlin_syscalls::Who;

use super::*;
use crate::{
    accept_none,
    may::{Around, Files, Limits, OwnProcess, System},
    variables::Variables,
    NotStarted, Which,
};

fn may(user: User, net: Net, memory: Memory) -> May {
    let files = Files { run: Vec::new(), read: Vec::new(), write: Vec::new(), sockets: Vec::new(), system: System::Libraries, own_process: OwnProcess::Closed };
    May { around: Around::TheMachine, files, hidden: Vec::new(), net, calls: Who::Engine, user, limits: Limits { open: 64, file: 1 << 20, memory }, variables: Variables::none() }
}

fn site() -> User {
    User::Container("a site".into())
}

#[test]
fn what_windows_lacks_is_named() {
    let locks = locks(&may(site(), Net::Closed, Memory::Most(1 << 30)));
    let Err(NotStarted::NotAccepted(lacks)) = locks.judged(accept_none) else { panic!("{locks:?}") };
    assert_eq!(lacks, [(Which::Services, Lack::CommonContainer), (Which::Calls, Lack::ListOfCalls), (Which::Limits, Lack::LimitsOfFiles)]);
}

#[test]
fn a_program_without_a_container_does_not_start() {
    for user in [User::Shared, User::OfItsOwn(1000)] {
        let locks = locks(&may(user, Net::Closed, Memory::Most(1 << 30)));
        for lock in [&locks.files, &locks.attributes, &locks.ports, &locks.datagrams, &locks.streams, &locks.services, &locks.processes, &locks.words_of_others, &locks.user] {
            assert_eq!(*lock, Lock::Refused(Fault::NotForThisSystem(Field::User)));
        }
    }
}

#[test]
fn there_are_no_boxes_on_windows() {
    let may = May { around: Around::ABox, ..may(site(), Net::Closed, Memory::Most(1 << 30)) };
    assert_eq!(locks(&may).files, Lock::Refused(Fault::NotForThisSystem(Field::Around)));
}

#[test]
fn some_ports_are_no_net_that_windows_can_give() {
    let ports = Net::Only { listen: vec![80], connect: Vec::new(), datagrams: Vec::new() };
    for net in [ports, Net::OfItsBox] {
        assert_eq!(locks(&may(site(), net, Memory::Most(1 << 30))).ports, Lock::Refused(Fault::NotForThisSystem(Field::Net)));
    }
}

#[test]
fn memory_is_held_by_the_job_object_or_said() {
    assert_eq!(locks(&may(site(), Net::Closed, Memory::Open)).limits, Lock::NotOffered(Lack::MemoryOfTheMachine));
    assert_eq!(locks(&may(site(), Net::Closed, Memory::HeldByTheCaller)).limits, Lock::Refused(Fault::NotForThisSystem(Field::Memory)));
}
