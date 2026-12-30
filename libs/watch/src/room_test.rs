use super::*;
use crate::{
    alert::{Cause, Wall},
    item::Item,
};

fn added(kind: Kind, is: Mark) -> What {
    What::Added { item: Item::new(kind, "x"), is, cause: Cause::NotSaid }
}

fn file(owner: u32) -> Mark {
    Mark::File { digest: "a".into(), mode: 0o4755, owner }
}

#[test]
fn what_an_app_in_its_box_can_cause_is_of_any_program() {
    let of_app = [
        What::Child { service: "azrun".into(), program: "sh".into(), process: 7 },
        What::Refused { wall: Wall::Runner, count: 1 },
        What::Connected { service: "azrun".into(), address: "203.0.113.5".into(), port: 443 },
        added(Kind::Port, Mark::Open { by: 990 }),
        What::PortsOfJob { name: "12".into() },
        added(Kind::Setuid, file(990)),
    ];
    assert!(of_app.iter().all(|what| Room::of(what).by() == By::AnyProgram));
    let of_more = [
        What::SignIn { user: "web".into(), has_shell: false, from: crate::alert::Origin::NotKnown },
        What::SignInNotRead { user: "web".into(), has_shell: false, from: crate::alert::Origin::NotKnown, by: "sshd".into(), process: 7 },
        added(Kind::Service, file(0)),
        added(Kind::Port, Mark::Open { by: 0 }),
        added(Kind::Setuid, file(0)),
        What::Ends,
        What::BeganAgain { ended: crate::alert::Ending::Killed, cause: Cause::NotSaid },
    ];
    assert!(of_more.iter().all(|what| Room::of(what).by() == By::Rights));
}

#[test]
fn a_program_of_root_that_goes_to_another_account_stays_in_the_room_of_root() {
    let item = Item::new(Kind::Setuid, "/usr/bin/su");
    let what = What::Changed { item: item.clone(), was: file(0), is: file(990), cause: Cause::NotSaid };
    assert_eq!(Room::of(&what), Room::SetuidOfRoot);
    assert_eq!(Room::of(&What::Removed { item, was: file(990), cause: Cause::NotSaid }), Room::SetuidOfAccount);
}
