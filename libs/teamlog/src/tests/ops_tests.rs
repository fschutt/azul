//! Tests of the ops: the words of the table of planning/architecture.md section 5.9, the app name, the
//! mapping of an op to its name, and the redaction of the invite secret (lane W1-S17c1).

use std::collections::BTreeSet;

use azlin_policy::{AdminQuorum, PolicyPatch};
use azlin_regbase::{Place, Way};
use azlin_seams::{AccountKind, ByteCount, ChainSeq, Epoch, MemberKind, RestoreEpoch};

use super::kit::{
    account, at, carry_op, delegate_key, device, device_add_op, device_remove_op, genesis_op,
    group, hash, key, keys, member, passkeys_op, rekey_op, seal_key, secret_hash, ways_op,
};
use crate::codec::entry_bytes;
use crate::decode::DecodedEntry;
use crate::ops::{
    About, AppName, EntitlementState, EntitlementVersion, EscrowReason, GroupKind, GroupRole,
    GroupState, InviteSecret, NameOf, NextGroupKey, Op, OpName, PolicyScope, UnknownOp,
    APP_NAME_MAX_LEN,
};
use crate::proposal::Signer;
use crate::roles::Role;

/// The words of the 33 fixed ops of the table of planning/architecture.md section 5.9, typed here
/// from the plan and not from `OpName::as_str`.
const TABLE_WORDS: [&str; 33] = [
    "genesis",
    "device_add",
    "device_remove",
    "member_invite",
    "member_join",
    "member_role",
    "member_suspend",
    "member_remove",
    "member_managed",
    "group_create",
    "group_member",
    "group_move",
    "policy_set",
    "escrow_set",
    "audit_key_set",
    "admin_quorum_set",
    "escrow_open",
    "delegate",
    "entitlement",
    "group_kind",
    "group_rename",
    "group_state",
    "group_role",
    "device_refuse",
    "member_rekey",
    "group_rekey",
    "passkeys_set",
    "recovery_set",
    "stop",
    "account_delete",
    "member_resume",
    "order_carry",
    "rename",
];

#[test]
fn every_word_of_the_table_is_an_op_and_only_those() {
    for word in TABLE_WORDS {
        let op = OpName::from_wire(word).expect("a word of the table");
        assert_eq!(op.as_str(), word);
    }
    // 33 fixed words and `app`: the 34 ops.
    assert_eq!(OpName::ALL.len(), 34);
    let words: BTreeSet<&str> = OpName::ALL.iter().map(|op| op.as_str()).collect();
    assert_eq!(words.len(), 34, "no two ops share a word");
    for word in TABLE_WORDS {
        assert!(words.contains(word));
    }
    assert!(words.contains("app"));
}

#[test]
fn unknown_wire_words_are_refused_not_defaulted() {
    for word in [
        "",
        "Genesis",
        "GENESIS",
        " genesis",
        "genesis ",
        "member-role",
        "member_roles",
        "grant",
        "space_grant",
        "space_delete",
        "app",
        "app:",
        "app:/x",
        "app:Notes/x",
        "app:-notes/x",
        "apps:notes/x",
    ] {
        assert_eq!(OpName::from_wire(word), Err(UnknownOp), "{word:?}");
    }
}

#[test]
fn app_wire_words_are_one_op_whatever_the_app() {
    for word in [
        "app:notes/new",
        "app:notes",
        "app:a.b_c-d/x/y",
        "app:0day/z",
    ] {
        assert_eq!(OpName::from_wire(word), Ok(OpName::App), "{word:?}");
    }
}

#[test]
fn app_names_are_lower_case_ascii_and_bounded() {
    assert!(AppName::new("notes").is_ok());
    assert!(AppName::new("a").is_ok());
    assert!(AppName::new("0a.b_c-d").is_ok());
    assert!(AppName::new(&"a".repeat(APP_NAME_MAX_LEN)).is_ok());
    assert_eq!(APP_NAME_MAX_LEN, 48);
    for bad in [
        "",
        "Notes",
        "n o",
        "n/x",
        "n:x",
        "-n",
        ".n",
        "_n",
        "caf\u{e9}",
        "n\0",
    ] {
        assert!(AppName::new(bad).is_err(), "{bad:?}");
    }
    assert!(AppName::new(&"a".repeat(APP_NAME_MAX_LEN + 1)).is_err());
    assert_eq!(AppName::new("notes").expect("valid").as_str(), "notes");
    assert_eq!(AppName::new("notes").expect("valid").to_string(), "notes");
}

/// One value of every op, for the tests that walk them all.
pub(crate) fn one_of_every_op() -> Vec<Op> {
    let mut ops = BTreeSet::new();
    ops.insert(OpName::MemberSuspend);
    vec![
        genesis_op(AccountKind::Team),
        device_add_op(1, 2),
        device_remove_op(2),
        Op::MemberInvite {
            member: member(2),
            kind: MemberKind::Person,
            role: Role::Member,
            invite_hash: secret_hash(2),
            groups: BTreeSet::new(),
            app: None,
        },
        Op::MemberJoin {
            member: member(2),
            device: device(3),
            member_keys: keys(4),
            device_keys: keys(5),
            secret: InviteSecret([7; 32]),
        },
        Op::MemberRole {
            member: member(2),
            role: Role::Admin,
            admin_scope: None,
        },
        Op::MemberSuspend { member: member(2) },
        Op::MemberRemove { member: member(2) },
        Op::MemberManaged {
            member: member(2),
            managed: true,
        },
        Op::GroupCreate {
            group: group(1),
            parent: None,
        },
        Op::GroupMember {
            group: group(1),
            member: member(2),
            present: true,
        },
        Op::GroupMove {
            group: group(1),
            new_parent: group(2),
        },
        Op::PolicySet {
            scope: PolicyScope::Account,
            patch: PolicyPatch::none(),
        },
        Op::EscrowSet {
            escrow_pub: seal_key(1),
            holders: BTreeSet::new(),
        },
        Op::AuditKeySet {
            audit_pub: seal_key(2),
        },
        Op::AdminQuorumSet {
            quorum: AdminQuorum::TWO,
        },
        Op::EscrowOpen {
            member: member(2),
            reason: EscrowReason::LeaverHandover,
        },
        Op::Delegate {
            key: delegate_key(1),
            ops,
            expires: Some(at(5)),
        },
        Op::Entitlement {
            version: EntitlementVersion(1),
            state: EntitlementState::Active,
            quota: ByteCount::gib(1),
            seats: 3,
        },
        Op::App {
            name: AppName::new("notes").expect("valid"),
            body: vec![1],
        },
        Op::GroupKind {
            group: group(1),
            kind: GroupKind::Project,
        },
        Op::GroupRename { group: group(1) },
        Op::GroupState {
            group: group(1),
            state: GroupState::Active,
            ends: Some(at(9)),
        },
        Op::GroupRole {
            group: group(1),
            member: member(2),
            role: GroupRole::Admin,
            ends: None,
        },
        Op::DeviceRefuse {
            device: device(4),
            key: key(4),
        },
        rekey_op(2, 2, 5),
        Op::GroupRekey {
            group: group(1),
            keys: NextGroupKey {
                epoch: Epoch::FIRST,
                public: seal_key(6),
            },
        },
        passkeys_op(2, &[2, 3]),
        ways_op(2, 1, &[(Way::Code, 7), (Way::Contacts, 8)]),
        Op::Stop {
            entry: Place {
                seq: ChainSeq::new(12),
                hash: hash(12),
                restores: RestoreEpoch::ZERO,
            },
        },
        Op::AccountDelete,
        Op::MemberResume { member: member(2) },
        carry_op(&entry_bytes(&a_suspension()).expect("a short entry")),
        Op::Rename {
            who: NameOf::Device { device: device(2) },
        },
    ]
}

/// The order that [`one_of_every_op`] carries: the device 1 suspends the member 2.
fn a_suspension() -> DecodedEntry {
    DecodedEntry {
        account: account(),
        seq: ChainSeq::new(5),
        prev: hash(9),
        at: at(1_000),
        epoch: RestoreEpoch::ZERO,
        signer: Signer::Device(device(1)),
        op: Op::MemberSuspend { member: member(2) },
        names: None,
    }
}

#[test]
fn op_name_of_every_op_is_the_op_of_the_table_in_order() {
    let ops = one_of_every_op();
    assert_eq!(ops.len(), OpName::ALL.len());
    for (op, name) in ops.iter().zip(OpName::ALL) {
        assert_eq!(op.name(), name);
    }
}

/// Seven orders name somebody or something: a person, a device or a group. Every other one names nobody.
#[test]
fn an_order_says_whom_its_names_are_about() {
    let mut named = Vec::new();
    for op in one_of_every_op() {
        if let Some(about) = op.names_about() {
            named.push((op.name(), about));
        }
    }
    assert_eq!(
        named,
        [
            (OpName::Genesis, About::Member(member(1))),
            (OpName::DeviceAdd, About::Device(device(2))),
            (OpName::MemberInvite, About::Member(member(2))),
            (OpName::MemberJoin, About::Device(device(3))),
            (OpName::GroupCreate, About::Group(group(1))),
            (OpName::GroupRename, About::Group(group(1))),
            (OpName::Rename, About::Device(device(2))),
        ]
    );
    let person = Op::Rename {
        who: NameOf::Member { member: member(2) },
    };
    assert_eq!(person.names_about(), Some(About::Member(member(2))));
}

#[test]
fn the_invite_secret_never_prints_a_byte() {
    let secret = InviteSecret([0xAB; 32]);
    let text = format!("{secret:?}");
    assert_eq!(text, "InviteSecret(***)");
    assert!(!text.to_lowercase().contains("ab"));
    // Nor does an op that carries it.
    let op = Op::MemberJoin {
        member: member(2),
        device: device(3),
        member_keys: keys(4),
        device_keys: keys(5),
        secret,
    };
    assert!(!format!("{op:?}").contains("171"), "no decimal byte either");
    assert!(format!("{op:?}").contains("InviteSecret(***)"));
}

#[test]
fn words_of_the_small_enums_are_the_plans() {
    assert_eq!(EntitlementState::Active.word(), "active");
    assert_eq!(EntitlementState::Lapsed.word(), "lapsed");
    assert_eq!(EscrowReason::LeaverHandover.word(), "leaver_handover");
    assert_eq!(EscrowReason::LegalRequest.word(), "legal_request");
    assert_eq!(EscrowReason::Other.word(), "other");
    assert!(EntitlementVersion(2) > EntitlementVersion(1));
}
