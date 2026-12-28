use super::*;
use crate::{
    lock_tries::{Key, Trial},
    scratch::Scratch,
};

#[test]
fn the_first_line_counts_the_locks_that_stand_and_names_the_others() {
    let without_machine = |wall| if wall == Wall::VirtualMachine { Up::NotOffered } else { Up::Stands };
    assert_eq!(line(Kind::Native, &without_machine), "2 of 3 locks: this server offers no virtualization");
    assert_eq!(line(Kind::Wasm, &|_| Up::Stands), "3 of 3 locks");
    assert_eq!(line(Kind::Native, &|_| Up::Untried), "0 of 3 locks: the box was not tried here; the account of azci was not tried here; the virtual machine was not tried here");
}

#[test]
fn a_lock_that_a_job_did_not_note_counts_as_one_that_was_not_tried() {
    let noted = Locks { kind: Kind::Native, walls: vec![(Wall::Box, Up::Stands), (Wall::Account, Up::Stands)] };
    assert_eq!(noted.line(), "2 of 3 locks: the virtual machine was not tried here");
}

#[test]
fn an_account_with_keys_of_a_person_or_a_way_to_root_is_no_lock() {
    let words = |list: &[&str]| list.iter().map(|word| (*word).to_string()).collect::<Vec<_>>();
    assert_eq!(account(&[], &words(&["azci", "kvm"])), Up::Stands);
    assert_eq!(account(&words(&["~/.ssh/"]), &words(&["azci"])), Up::NotOffered);
    assert_eq!(account(&[], &words(&["azci", "docker"])), Up::NotOffered);
}

#[test]
fn a_try_that_got_out_stops_native_jobs_until_the_next_one_with_the_name_of_the_case() {
    let root = Scratch::new(std::env::temp_dir().join(format!("azci-lock-told-{}", std::process::id())));
    std::fs::create_dir_all(&*root).unwrap();
    assert_eq!(faults(&root), []);
    let key = Key { azci: "a".into(), boot: "b".into(), system: "c".into(), settings: "d".into(), machine: None };
    let with = |tried| Trial::new(key.clone(), 1, [(Act::ConnectLoopback, tried)].into());
    lock_tries::write(&root, Wall::Box, &with(Tried::GotOut)).unwrap();
    assert_eq!(faults(&root), [Case::LocalPorts]);
    assert!(crate::own_end::NoBox::LetThrough(faults(&root)).to_string().contains("a job could reach the servers on this machine"));
    lock_tries::write(&root, Wall::Box, &with(Tried::Refused)).unwrap();
    assert_eq!(faults(&root), []);
}
