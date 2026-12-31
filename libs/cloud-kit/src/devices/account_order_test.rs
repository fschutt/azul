//! What a window shows of a signed order. It is all that a person has before she says yes, so each part of the order has to be in it.

use azlin_client::enroll::OwnDevice;
use azlin_regbase::Place;
use azlin_seams::{ChainSeq, Hash48, RestoreEpoch};
use azlin_spaces::{GrantTo, Payer};

use super::*;

const BOB: MemberId = MemberId::from_bytes([7; 16]);
const SALES: GroupId = GroupId::from_bytes([9; 16]);

fn says(op: &Op) -> About {
    About::of(op).unwrap()
}

#[test]
fn an_order_about_a_person_names_her() {
    let member = BOB;
    assert_eq!(
        says(&Op::MemberRemove { member }),
        About::RemovesPerson(BOB)
    );
    assert_eq!(
        says(&Op::MemberSuspend { member }),
        About::SuspendsPerson(BOB)
    );
    assert_eq!(
        says(&Op::MemberResume { member }),
        About::ResumesPerson(BOB)
    );
    // "An admin of a group" is only half of it. The other half is which group.
    for (role, of) in [(Role::Admin, None), (Role::GroupAdmin, Some(SALES))] {
        let gets = Op::MemberRole {
            member,
            role,
            admin_scope: of,
        };
        assert_eq!(says(&gets), About::Role { member, role, of });
    }
    let reason = EscrowReason::LeaverHandover;
    assert_eq!(
        says(&Op::EscrowOpen { member, reason }),
        About::OpensFilesOf { member, reason }
    );
}

/// "Bob's computers go" and "Bob's computers go, and so do the files on them" are two questions.
#[test]
fn an_order_that_deletes_files_says_so() {
    for wipe in [Wipe::Keep, Wipe::Erase] {
        let which = Which::All { member: BOB };
        assert_eq!(
            says(&Op::DeviceRemove { which, wipe }),
            About::TakesOut { which, wipe }
        );
    }
}

/// The log writes the end of a right as one that allows no order. The window has other words for it than for a right with few orders.
#[test]
fn the_end_of_a_programs_right_is_no_right_with_an_end() {
    let (key, _) = a_program();
    let ends = Op::Delegate {
        key: key.clone(),
        ops: BTreeSet::new(),
        expires: Some(Stamp::from_secs(5)),
    };
    let may = ProgramMay::Nothing;
    assert_eq!(says(&ends), About::Program { key, may });

    let (key, orders) = a_program();
    let until = Some(Stamp::from_secs(5));
    let gives = Op::Delegate {
        key: key.clone(),
        ops: orders.clone(),
        expires: until,
    };
    let may = ProgramMay::Give { orders, until };
    assert_eq!(says(&gives), About::Program { key, may });
}

/// The key of a program that suspends people.
fn a_program() -> (SignerPublic, BTreeSet<OpName>) {
    let own = OwnDevice::draw(&mut OsEntropy).unwrap();
    let key = own.public().signer().clone();
    (key, BTreeSet::from([OpName::MemberSuspend]))
}

#[test]
fn a_right_in_a_space_names_the_space_and_the_role() {
    let space = SpaceId::from_bytes([8; 16]);
    let shares = SpaceOp::Grant {
        to: GrantTo::Member(BOB),
        role: GrantRole::Manager,
        cap_bytes: None,
        payer: Payer::Owner,
    };
    let about = About::Shares {
        space,
        with: SharedWith::Member(BOB),
        role: SharedAs::Manager,
    };
    assert_eq!(About::of_space(space, &shares), Some(about));
}

/// An order that no button here gives has no line, so nobody is asked about it, and nobody signs it for somebody else.
#[test]
fn an_order_without_words_is_not_shown_as_something_else() {
    let entry = Place {
        seq: ChainSeq::new(3),
        hash: Hash48::from_bytes([1; 48]),
        restores: RestoreEpoch::ZERO,
    };
    assert_eq!(About::of(&Op::Stop { entry }), None);
    let space = SpaceId::from_bytes([8; 16]);
    assert_eq!(About::of_space(space, &SpaceOp::Stop { entry }), None);
}
