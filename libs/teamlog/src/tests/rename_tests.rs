//! Tests of `rename`: who says what somebody or something is called, and what goes on as before.
//!
//! Two casts: the one of `universe` (owners 1 and 2, admins 3 and 4, the admin 5 of group 2, the helpdesk 6, the member 7, the
//! guest 8; the members 20 to 25 stand below group 2 and 30 to 35 beside it) and the one of `waits_tests`, where Anna is member
//! 5 with the phone 5 and the laptop 55.
//!
//! Implements planning/architecture.md section 5.9 (`rename`).

use std::collections::BTreeSet;

use azlin_regbase::Way;
use azlin_seams::{AccountKind, MemberKind, Span};

use super::carry_tests::{carried, newest_place, signed_by_two};
use super::kit::{device, device_add_op, device_remove_op, member};
use super::signed::{join_op, universe, SignedKit};
use super::waits_tests::{asked, ends, everybody_reads_the_same, is_in, team, waits};
use crate::admit::{Invalid, Refusal};
use crate::devices::{Device, DeviceState};
use crate::effects::{Audience, Notice, RegistryDelta, Subject};
use crate::invite::invite_hash;
use crate::members::{AppSpec, MemberState};
use crate::ops::{InviteSecret, NameOf, Names, Op, OpName};
use crate::proposal::{RawEntry, Signer};
use crate::roles::Role;

const ANNA: u8 = 5;
const PHONE: u8 = 5;
const LAPTOP: u8 = 55;

fn person(n: u8) -> Op {
    Op::Rename {
        who: NameOf::Member { member: member(n) },
    }
}

fn computer(n: u8) -> Op {
    Op::Rename {
        who: NameOf::Device { device: device(n) },
    }
}

/// The order with a sealed name beside it, signed by this device.
fn named(kit: &SignedKit, by: u8, order: Op, name: u8) -> RawEntry {
    kit.entry(Signer::Device(device(by)), order, &[], Some(vec![name; 9]))
}

fn verdict(kit: &SignedKit, by: u8, order: Op) -> Result<(), Refusal> {
    kit.verdict(&named(kit, by, order, 7))
}

fn no_role(role: Role) -> Result<(), Refusal> {
    Err(Refusal::RoleMaySignNo {
        op: OpName::Rename,
        role: Some(role),
    })
}

fn row(kit: &SignedKit, n: u8) -> Device {
    kit.state.device(&device(n)).expect("a device").clone()
}

/// Mallory, member 7, would like to be called "Anna Huber". Then Bob would give the wrong one a folder.
#[test]
fn a_member_does_not_take_the_name_of_somebody_else() {
    let kit = universe();
    for (n, role) in [
        (3u8, Role::Admin),
        (5, Role::GroupAdmin),
        (6, Role::Helpdesk),
        (7, Role::Member),
        (8, Role::Guest),
    ] {
        assert_eq!(
            verdict(&kit, n, person(n)),
            no_role(role),
            "himself: {role:?}"
        );
    }
    // An owner could make somebody else an owner and let him do it, so he may do it himself.
    assert_eq!(verdict(&kit, 1, person(1)), Ok(()));
}

#[test]
fn whoever_may_change_the_role_of_a_member_changes_his_name() {
    let kit = universe();
    // An owner: everybody. An admin: everybody below him.
    for n in [2u8, 3, 7, 21, 24, 35] {
        assert_eq!(verdict(&kit, 1, person(n)), Ok(()), "by an owner: {n}");
    }
    for n in [5u8, 7, 24, 35] {
        assert_eq!(verdict(&kit, 3, person(n)), Ok(()), "by an admin: {n}");
    }
    for n in [1u8, 4] {
        assert_eq!(
            verdict(&kit, 3, person(n)),
            no_role(Role::Admin),
            "by an admin: {n}"
        );
    }
    // The admin of a group: whoever stands below him in it.
    assert_eq!(verdict(&kit, 5, person(24)), Ok(()));
    assert_eq!(verdict(&kit, 5, person(20)), no_role(Role::GroupAdmin));
    assert_eq!(
        verdict(&kit, 5, person(34)),
        Err(Refusal::OutOfScope { op: OpName::Rename })
    );
    for (n, role) in [(6u8, Role::Helpdesk), (7, Role::Member), (8, Role::Guest)] {
        assert_eq!(verdict(&kit, n, person(24)), no_role(role), "{role:?}");
    }
    assert_eq!(verdict(&kit, 1, person(99)), Err(Refusal::SubjectUnknown));
}

#[test]
fn whoever_is_out_keeps_his_last_name() {
    let mut kit = universe();
    kit.must(3, Op::MemberRemove { member: member(24) });
    assert_eq!(
        verdict(&kit, 1, person(24)),
        Err(Refusal::Invalid(Invalid::WrongMemberState(
            MemberState::Removed
        )))
    );
}

/// An owner who has the role since yesterday does not call the one before him something else.
#[test]
fn a_new_owner_waits_a_week_before_he_names_an_older_one() {
    let mut kit = team();
    kit.must(
        1,
        Op::MemberRole {
            member: member(4),
            role: Role::Owner,
            admin_scope: None,
        },
    );
    kit.wait(Span::days(1));
    assert_eq!(kit.state.member(&member(4)).expect("he").role, Role::Owner);
    assert!(matches!(
        verdict(&kit, 4, person(1)),
        Err(Refusal::TooNewInTheRole { .. })
    ));
    assert_eq!(verdict(&kit, 4, person(4)), Ok(()));
    assert_eq!(verdict(&kit, 4, person(ANNA)), Ok(()));
    kit.wait(Span::days(7));
    assert_eq!(verdict(&kit, 4, person(1)), Ok(()));
}

/// An admin who names the devices of others could call his own phone "Anna's phone", and hers "old, please lock".
#[test]
fn a_device_gets_its_name_from_its_own_person() {
    let mut kit = team();
    assert_eq!(verdict(&kit, 1, computer(LAPTOP)), no_role(Role::Owner));
    assert_eq!(verdict(&kit, 3, computer(LAPTOP)), no_role(Role::Admin));
    // Her paper lets a device in, and does no more.
    let by_paper = kit.entry_by_way(ANNA, Way::Code, computer(LAPTOP));
    assert_eq!(
        kit.verdict(&by_paper),
        Err(Refusal::RoleMaySignNo {
            op: OpName::Rename,
            role: None
        })
    );

    let before = kit.state.clone();
    let effects = kit.must_push(named(&kit, PHONE, computer(LAPTOP), 8));
    let name = Names::of(vec![8; 9]);
    assert_eq!(
        effects.registry,
        vec![RegistryDelta::DeviceName {
            device: device(LAPTOP),
            name: name.clone(),
        }]
    );
    assert_eq!(
        effects.notices,
        vec![Notice {
            op: OpName::Rename,
            subject: Subject::Device(device(LAPTOP)),
            audience: Audience::Both,
        }]
    );
    // The name is new, and the rest of the row is as it was. The entry that let the laptop in is still the same one.
    let old = before.device(&device(LAPTOP)).expect("a laptop").clone();
    let new = Device {
        label: Some(name),
        ..old.clone()
    };
    assert_ne!(old, new);
    assert_eq!(row(&kit, LAPTOP), new);
    everybody_reads_the_same(&kit);

    kit.must(PHONE, device_remove_op(LAPTOP));
    assert_eq!(
        verdict(&kit, PHONE, computer(LAPTOP)),
        Err(Refusal::Invalid(Invalid::DeviceRevoked))
    );
    assert_eq!(
        verdict(&kit, PHONE, computer(99)),
        Err(Refusal::SubjectUnknown)
    );
}

/// The program that does the bookkeeping has no person who could name its computer.
#[test]
fn an_admin_names_the_device_of_an_app() {
    let mut kit = SignedKit::new(AccountKind::Team);
    kit.enrol(3, Role::Admin, &[], None);
    kit.enrol(4, Role::Member, &[], None);
    let app = Op::MemberInvite {
        member: member(6),
        kind: MemberKind::App,
        role: Role::Member,
        invite_hash: invite_hash(&InviteSecret([6; 32])),
        groups: BTreeSet::new(),
        app: Some(AppSpec {
            scopes: BTreeSet::new(),
            expires_at: None,
        }),
    };
    kit.must(1, app);
    let join = kit.entry(Signer::Device(device(6)), join_op(6, 6), &[1], None);
    kit.must_push(join);
    for order in [computer(6), person(6)] {
        assert_eq!(verdict(&kit, 3, order.clone()), Ok(()));
        assert_eq!(verdict(&kit, 4, order.clone()), no_role(Role::Member));
        // A program does not choose what it is called.
        assert_eq!(verdict(&kit, 6, order), no_role(Role::Member));
    }
}

/// A thief has found Anna's paper and brings his tablet in with it. The tablet waits for two days.
#[test]
fn a_new_name_ends_no_order_that_waits() {
    let mut kit = team();
    let tablet = 90;
    let lets_in = kit.entry_by_way(ANNA, Way::Code, device_add_op(ANNA, tablet));
    let effects = kit.must_push(lets_in);
    let (place, wait) = (asked(&effects), waits(&effects).expect("it waits"));

    // It cannot name itself "Anna's laptop" while it waits. Anna can name it, so that everybody sees what it is.
    assert!(matches!(
        verdict(&kit, tablet, computer(tablet)),
        Err(Refusal::SignerNotActive {
            state: DeviceState::Pending { .. }
        })
    ));
    for (by, order) in [(PHONE, computer(tablet)), (3, person(ANNA))] {
        let effects = kit.must_push(named(&kit, by, order, 9));
        assert!(ends(&effects).is_empty());
        assert_eq!(waits(&effects), None);
    }
    let still: Vec<_> = kit.state.waiting().map(|waiting| waiting.place).collect();
    assert_eq!(still, [place]);

    // Nobody says no, and the tablet is in. It keeps the newer name.
    kit.wait(wait);
    assert!(is_in(&kit, tablet));
    assert_eq!(row(&kit, tablet).label, Some(Names::of(vec![9; 9])));
    everybody_reads_the_same(&kit);
}

/// 1 and 3 sign that member 40 becomes an admin, and before the order is in the log somebody corrects his name. He is still the
/// same person, so nobody signs again.
#[test]
fn a_new_name_ends_no_order_that_two_people_have_signed() {
    let mut kit = universe();
    let order = signed_by_two(&kit);
    kit.must_push(named(&kit, 2, person(40), 8));
    kit.must_push(carried(&kit, 3, &order));
    let role = kit.state.member(&member(40)).expect("he").role;
    assert_eq!(role, Role::Admin);
    everybody_reads_the_same(&kit);
}

/// Two people correct the same name, and the one whose order comes later has not seen the other name.
#[test]
fn an_older_name_does_not_take_the_place_of_a_newer_one() {
    let mut kit = universe();
    let older = named(&kit, 1, person(40), 8);
    let of_another = named(&kit, 1, person(24), 8);
    kit.must_push(named(&kit, 2, person(40), 9));
    let entry = newest_place(&kit);
    assert_eq!(
        kit.verdict(&carried(&kit, 1, &older)),
        Err(Refusal::ChangedSince { entry })
    );
    assert_eq!(kit.verdict(&carried(&kit, 1, &of_another)), Ok(()));
}

/// The state has no names of persons, so everybody who shows one reads it in the entry. The state is as it was before.
#[test]
fn a_new_name_of_a_person_changes_no_row() {
    let mut kit = team();
    let before = kit.settled();
    let effects = kit.must_push(named(&kit, 3, person(ANNA), 8));
    assert!(effects.registry.is_empty());
    assert_eq!(
        effects.notices,
        vec![Notice {
            op: OpName::Rename,
            subject: Subject::Member(member(ANNA)),
            audience: Audience::Both,
        }]
    );
    assert_eq!(
        kit.state.member(&member(ANNA)),
        before.member(&member(ANNA))
    );
    everybody_reads_the_same(&kit);
}

/// Without a name beside it the order would leave the old one, and everybody would think that it is the new one.
#[test]
fn a_new_name_stands_beside_the_order() {
    let kit = team();
    for (by, order) in [(3u8, person(ANNA)), (PHONE, computer(LAPTOP))] {
        for name in [None, Some(Vec::new())] {
            let entry = kit.entry(Signer::Device(device(by)), order.clone(), &[], name);
            assert_eq!(
                kit.verdict(&entry),
                Err(Refusal::Invalid(Invalid::Args("a rename signs a new name")))
            );
        }
    }
}
