//! What a program gets that was slipped onto the computer of an owner. It signs with the key of the computer, as
//! often as it wants, and it has no finger. So each order stands here twice: once with the passkey of the owner, and
//! once without it. The table is written from section 7.5 of the plan and not from `authority.rs`.
//!
//! The cast is the one of `waits_tests.rs`. The computer is device 1, of the owner 1.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use azlin_policy::{AdminQuorum, PolicyPatch};
use azlin_regbase::{Place, Way};
use azlin_seams::{Epoch, Span};

use super::kit::{
    delegate_key, device, device_add_op, device_remove_op, group, key, member, passkeys_op,
    rekey_op, seal_key, ways_op,
};
use super::signed::{invite_op, seen_by, unseen, SignedKit};
use super::waits_tests::{asked, everybody_reads_the_same, notes, team, waits};
use crate::admit::Refusal;
use crate::effects::RegistryDelta;
use crate::ops::{
    EscrowReason, GroupKind, GroupRole, GroupState, NameOf, NextGroupKey, Op, OpName, PolicyScope,
    Which, Wipe,
};
use crate::proposal::{RawEntry, Signer};
use crate::roles::Role;
use crate::waiting::WaitEnd;

/// What becomes of an order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Becomes {
    /// It counts with its entry.
    AtOnce,
    /// It counts after this time, if nobody stops it. The devices show it until then.
    After(Span),
    /// It is refused: "use your passkey".
    Refused,
}

const AT_ONCE: Becomes = Becomes::AtOnce;
const A_DAY: Becomes = Becomes::After(Span::hours(24));
const REFUSED: Becomes = Becomes::Refused;

/// One order of the owner 1.
struct Case {
    what: &'static str,
    op: Op,
    with: Becomes,
    without: Becomes,
}

fn case(what: &'static str, op: Op, with: Becomes, without: Becomes) -> Case {
    Case {
        what,
        op,
        with,
        without,
    }
}

fn hours(hours: u32) -> PolicyPatch {
    PolicyPatch {
        credential_ttl: Some(Span::hours(hours)),
        ..PolicyPatch::none()
    }
}

/// The key 9 may suspend people. The key 8 waits for that right, since an admin without his passkey named it.
fn may_suspend(key: u8) -> Op {
    Op::Delegate {
        key: delegate_key(key),
        ops: BTreeSet::from([OpName::MemberSuspend]),
        expires: None,
    }
}

/// The team with groups: 2 below 1, 4 below 3, Anna in 1. Group 1 has stricter rules. Anna is managed.
fn company() -> (SignedKit, Place) {
    static MADE: OnceLock<(SignedKit, Place)> = OnceLock::new();
    MADE.get_or_init(make_company).clone()
}

fn make_company() -> (SignedKit, Place) {
    let mut kit = team();
    for (n, parent) in [(1, None), (2, Some(1)), (3, None), (4, Some(3))] {
        kit.make_group(n, parent);
    }
    let anna = member(5);
    let joins = Op::GroupMember {
        group: group(1),
        member: anna,
        present: true,
    };
    let stricter = Op::PolicySet {
        scope: PolicyScope::Group(group(1)),
        patch: hours(6),
    };
    let holders = Op::EscrowSet {
        escrow_pub: seal_key(40),
        holders: BTreeSet::from([member(1), member(2)]),
    };
    for op in [joins, stricter, holders, may_suspend(9)] {
        kit.must(1, op);
    }
    kit.enrol(6, Role::Member, &[], None);
    kit.must(1, Op::MemberSuspend { member: member(6) });
    let managed = Op::MemberManaged {
        member: anna,
        managed: true,
    };
    kit.must_with(1, &[5], managed);
    let effects = kit.send_unseen(3, may_suspend(8)).expect("admitted");
    let waits_since = asked(&effects);
    (kit, waits_since)
}

fn cases(waits_since: Place) -> Vec<Case> {
    let role = |n: u8, role: Role, scope: Option<u8>| Op::MemberRole {
        member: member(n),
        role,
        admin_scope: scope.map(group),
    };
    let suspend = |n: u8| Op::MemberSuspend { member: member(n) };
    let remove = |n: u8| Op::MemberRemove { member: member(n) };
    let moves = |from: u8, to: u8| Op::GroupMove {
        group: group(from),
        new_parent: group(to),
    };
    let rules = |patch: PolicyPatch| Op::PolicySet {
        scope: PolicyScope::Account,
        patch,
    };
    let in_group_1 = |present: bool, n: u8| Op::GroupMember {
        group: group(1),
        member: member(n),
        present,
    };
    let two_days = Becomes::After(Span::hours(48));
    vec![
        case(
            "a computer of his own",
            device_add_op(1, 90),
            AT_ONCE,
            REFUSED,
        ),
        case("Anna's laptop goes", device_remove_op(55), AT_ONCE, AT_ONCE),
        // The laptop is out at once in both cases. What waits is that it erases its files.
        case(
            "Anna's laptop goes and erases its files",
            Op::DeviceRemove {
                which: Which::One { device: device(55) },
                wipe: Wipe::Erase,
            },
            AT_ONCE,
            A_DAY,
        ),
        case("an invitation", invite_op(92, &[]), AT_ONCE, AT_ONCE),
        case(
            "Anna runs a group",
            role(5, Role::GroupAdmin, Some(1)),
            AT_ONCE,
            AT_ONCE,
        ),
        case(
            "Anna becomes an admin",
            role(5, Role::Admin, None),
            AT_ONCE,
            A_DAY,
        ),
        case(
            "Anna becomes an owner",
            role(5, Role::Owner, None),
            AT_ONCE,
            A_DAY,
        ),
        case(
            "an admin becomes a member",
            role(3, Role::Member, None),
            AT_ONCE,
            A_DAY,
        ),
        case(
            "another owner becomes an admin",
            role(2, Role::Admin, None),
            two_days,
            REFUSED,
        ),
        case("Anna is suspended", suspend(5), AT_ONCE, AT_ONCE),
        case("an admin is suspended", suspend(3), AT_ONCE, A_DAY),
        case("another owner is suspended", suspend(2), two_days, REFUSED),
        case(
            "somebody who is suspended comes back",
            Op::MemberResume { member: member(6) },
            AT_ONCE,
            A_DAY,
        ),
        case("Anna is removed", remove(5), AT_ONCE, AT_ONCE),
        case("an admin is removed", remove(3), AT_ONCE, A_DAY),
        case("another owner is removed", remove(2), two_days, REFUSED),
        case(
            "nobody opens Anna's files any more",
            Op::MemberManaged {
                member: member(5),
                managed: false,
            },
            AT_ONCE,
            AT_ONCE,
        ),
        case(
            "a group",
            Op::GroupCreate {
                group: group(6),
                parent: None,
            },
            AT_ONCE,
            AT_ONCE,
        ),
        case(
            "an admin comes into a group",
            in_group_1(true, 4),
            AT_ONCE,
            AT_ONCE,
        ),
        case(
            "Anna leaves a group",
            in_group_1(false, 5),
            AT_ONCE,
            AT_ONCE,
        ),
        case(
            "a group comes under stricter rules",
            moves(4, 1),
            AT_ONCE,
            AT_ONCE,
        ),
        case(
            "a group leaves its stricter rules",
            moves(2, 3),
            AT_ONCE,
            A_DAY,
        ),
        case("a stricter rule", rules(hours(1)), AT_ONCE, AT_ONCE),
        case("a looser rule", rules(hours(24)), AT_ONCE, A_DAY),
        case(
            "other people open the files of those who leave",
            Op::EscrowSet {
                escrow_pub: seal_key(41),
                holders: BTreeSet::from([member(1)]),
            },
            AT_ONCE,
            A_DAY,
        ),
        case(
            "the key of the audit",
            Op::AuditKeySet {
                audit_pub: seal_key(42),
            },
            AT_ONCE,
            AT_ONCE,
        ),
        case(
            "two admins for everything",
            Op::AdminQuorumSet {
                quorum: AdminQuorum::TWO,
            },
            AT_ONCE,
            A_DAY,
        ),
        case(
            "somebody opens Anna's files",
            Op::EscrowOpen {
                member: member(5),
                reason: EscrowReason::LegalRequest,
            },
            Becomes::After(Span::hours(72)),
            REFUSED,
        ),
        case("a key that signs for him", may_suspend(10), AT_ONCE, A_DAY),
        case(
            "such a key goes",
            Op::Delegate {
                key: delegate_key(9),
                ops: BTreeSet::new(),
                expires: None,
            },
            AT_ONCE,
            AT_ONCE,
        ),
        case("something of an app", notes(), AT_ONCE, AT_ONCE),
        case(
            "a group is a project",
            Op::GroupKind {
                group: group(2),
                kind: GroupKind::Project,
            },
            AT_ONCE,
            AT_ONCE,
        ),
        case(
            "the name of a group",
            Op::GroupRename { group: group(2) },
            AT_ONCE,
            AT_ONCE,
        ),
        case(
            "the name of Anna",
            Op::Rename {
                who: NameOf::Member { member: member(5) },
            },
            AT_ONCE,
            AT_ONCE,
        ),
        case(
            "the name of his computer",
            Op::Rename {
                who: NameOf::Device { device: device(1) },
            },
            AT_ONCE,
            AT_ONCE,
        ),
        case(
            "a group is archived",
            Op::GroupState {
                group: group(2),
                state: GroupState::Archived,
                ends: None,
            },
            AT_ONCE,
            AT_ONCE,
        ),
        case(
            "Anna runs her group",
            Op::GroupRole {
                group: group(1),
                member: member(5),
                role: GroupRole::Admin,
                ends: None,
            },
            AT_ONCE,
            AT_ONCE,
        ),
        case(
            "no to a device that asks",
            Op::DeviceRefuse {
                device: device(93),
                key: key(93),
            },
            AT_ONCE,
            AT_ONCE,
        ),
        case("his next key", rekey_op(1, 2, 94), AT_ONCE, AT_ONCE),
        case(
            "the key of a group",
            Op::GroupRekey {
                group: group(1),
                keys: NextGroupKey {
                    epoch: Epoch::FIRST,
                    public: seal_key(95),
                },
            },
            AT_ONCE,
            AT_ONCE,
        ),
        case("a second passkey", passkeys_op(1, &[1, 96]), AT_ONCE, A_DAY),
        case("no passkey any more", passkeys_op(1, &[]), AT_ONCE, AT_ONCE),
        // His finger does not help here: whoever has his computer and knows his PIN would make a paper for himself.
        case(
            "a paper",
            ways_op(1, 1, &[(Way::Code, 97)]),
            Becomes::After(Span::days(30)),
            Becomes::After(Span::days(30)),
        ),
        case(
            "no to an order that waits",
            Op::Stop { entry: waits_since },
            AT_ONCE,
            AT_ONCE,
        ),
        case(
            "the end of the account",
            Op::AccountDelete,
            Becomes::After(Span::days(14)),
            REFUSED,
        ),
    ]
}

fn entry_of(kit: &SignedKit, case: &Case) -> RawEntry {
    // A new name travels beside the entry.
    let has_a_name = matches!(case.op, Op::GroupRename { .. } | Op::Rename { .. });
    let name = has_a_name.then(|| vec![1, 2, 3]);
    let entry = kit.entry(Signer::Device(device(1)), case.op.clone(), &[], name);
    // With his finger, also where nobody asks for it.
    seen_by(entry, &[1])
}

/// Sends the entry, waits as long as it says, and tells what became of the order.
fn becomes(mut kit: SignedKit, entry: RawEntry, what: &str) -> Becomes {
    let effects = match kit.push(entry) {
        Ok(effects) => effects,
        Err(Refusal::AssertionMissing) => return Becomes::Refused,
        Err(other) => panic!("{what}: {other}"),
    };
    match waits(&effects) {
        None => Becomes::AtOnce,
        Some(wait) => {
            let place = asked(&effects);
            kit.advance(wait.as_secs() - 11);
            let before = kit.settled();
            let still_waits = before.waiting().any(|waiting| waiting.place == place);
            assert!(still_waits, "{what}: one second before the end");
            let over = kit.wait(Span::secs(1));
            let how = over.registry.iter().find_map(|row| match row {
                RegistryDelta::WaitingOver { seq, how } if *seq == place.seq => Some(*how),
                _ => None,
            });
            assert_eq!(how, Some(WaitEnd::Counts), "{what}: at the end");
            everybody_reads_the_same(&kit);
            Becomes::After(wait)
        }
    }
}

#[test]
fn an_order_without_a_finger_takes_away_at_once_and_gives_after_a_day_or_not_at_all() {
    let (kit, waits_since) = company();
    let mut seen = BTreeSet::new();
    for case in cases(waits_since) {
        let what = case.what;
        seen.insert(case.op.name());
        let entry = entry_of(&kit, &case);
        assert_eq!(
            becomes(kit.clone(), entry.clone(), what),
            case.with,
            "with his finger: {what}"
        );
        assert_eq!(
            becomes(kit.clone(), unseen(entry), what),
            case.without,
            "without it: {what}"
        );
    }
    // The owner's computer cannot give these three: the first one opens an account, the second one comes from a new
    // device, and the third one from the payments service. The last one waits as long as the order that it carries.
    let not_his = BTreeSet::from([
        OpName::Genesis,
        OpName::MemberJoin,
        OpName::Entitlement,
        OpName::OrderCarry,
    ]);
    let all: BTreeSet<OpName> = OpName::ALL.into_iter().collect();
    assert_eq!(&all - &not_his, seen);
}

/// The program gets no further when it does things in another order: the passkey goes from the list at once, and for a
/// day everybody is still asked for it. After that day the owner has seen the notice.
#[test]
fn a_program_that_takes_the_passkey_out_first_lets_no_device_in_at_once() {
    let (mut kit, _) = company();
    kit.send_unseen(1, passkeys_op(1, &[])).expect("admitted");
    let effects = kit.send_unseen(1, device_add_op(1, 90)).expect("admitted");
    assert_eq!(waits(&effects), Some(Span::hours(24)));
    let deletes = unseen(kit.entry_by(1, &[], Op::AccountDelete));
    assert_eq!(kit.verdict(&deletes), Err(Refusal::AssertionMissing));
}
