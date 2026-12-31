//! Tests of the state hash (planning/architecture.md section 5.9 "a hash of the registry state"): it is
//! independent of the order the facts were inserted in, and it changes with EVERY field of the state
//! (one case per field; a field that is added to a structure of the state and is not written into the
//! hash makes `every_field_of_every_structure_is_named_here` fail to compile; lane W1-S17c1).

use azlin_chain::{ChainId, Head, Tip};
use azlin_policy::{
    apply as apply_patch, AdminQuorum, AudienceSet, AuditLevel, DeviceApproval, ExternalSharing,
    Field, LinkMakers, LinkPolicyPatch, ManagedDefault, PaddingPolicy, Policy, PolicyPatch,
    RequestPolicyPatch, UpdatePolicy,
};
use azlin_regbase::{ClientVersion, CosignedBy, Place, Way};
use azlin_seams::{
    AccountId, AccountKind, ByteCount, ChainSeq, Epoch, Hash48, KeyId, PolicyEpoch, RestoreEpoch,
    Span,
};

use super::kit::{
    account, along, at, by, delegate_key, device, group, hash, key, keys, keys_of, member,
    names_key, passkey_id, passkey_key, random, rich_business, seal_key, secret_hash, way_keys,
};
use crate::apply::{apply, Actor, Admitted, EntryMeta};
use crate::carry::{LastDay, Row, What, Whom};
use crate::codec::{entry_bytes, EntryCodec};
use crate::decode::{canonical_of, DecodedEntry, EntryDecoder, NotAnEntry};
use crate::devices::{Device, DeviceState, EnrolledBy};
use crate::groups::Group;
use crate::hash::{entry_hash, policy_patch_bytes, ENTRY_HASH_DOMAIN, STATE_HASH_DOMAIN};
use crate::members::{
    AppSpec, Away, InRole, Invite, KeyStands, LogMoment, Member, MemberState, WaySet,
};
use crate::ops::{
    AppName, EntitlementState, EntitlementVersion, EscrowReason, NameOf, Names, NextGroupKey, Op,
    OpName, PolicyScope, WayKeys,
};
use crate::proposal::Signer;
use crate::roles::Role;
use crate::state::{Delegation, EntitlementFacts, Life, PendingOpen, RefusedKey, TeamState};
use crate::waiting::Waiting;

fn base() -> TeamState {
    rich_business().state
}

#[test]
fn state_hash_independent_of_insertion_order() {
    let rich = base();
    // Two replicas that learned the same facts in opposite orders.
    let mut forward = TeamState::empty(account());
    let mut backward = TeamState::empty(account());
    for state in [&mut forward, &mut backward] {
        state.genesis_hash = rich.genesis_hash;
        state.tip = rich.tip.clone();
        state.policy = rich.policy.clone();
        state.policy_epoch = rich.policy_epoch;
        state.escrow_pub = rich.escrow_pub.clone();
        state.escrow_holders = rich.escrow_holders.clone();
        state.audit_pub = rich.audit_pub.clone();
        state.group_keys = rich.group_keys.clone();
        state.refused_keys = rich.refused_keys.clone();
        state.names_key = rich.names_key;
        state.entitlement = rich.entitlement.clone();
        // The past and the last day are a history. It has one order, that of the entries.
        state.past = rich.past.clone();
        state.last_day = rich.last_day.clone();
    }
    let members: Vec<&Member> = rich.members.values().collect();
    let devices: Vec<&Device> = rich.devices.values().collect();
    let groups: Vec<&Group> = rich.groups.iter().collect();
    let pairs = rich.groups.membership_pairs();
    let patches: Vec<_> = rich.group_patches.iter().collect();
    let delegations: Vec<&Delegation> = rich.delegations.values().collect();
    let opens: Vec<&PendingOpen> = rich.pending_opens.values().collect();
    let orders: Vec<&Waiting> = rich.waiting.values().collect();
    assert_eq!(orders.len(), 2, "a device and an escrow opening wait");
    for value in &members {
        forward.members.insert(value.id, (*value).clone());
    }
    for value in members.iter().rev() {
        backward.members.insert(value.id, (*value).clone());
    }
    for value in &devices {
        forward.devices.insert(value.id, (*value).clone());
    }
    for value in devices.iter().rev() {
        backward.devices.insert(value.id, (*value).clone());
    }
    for value in &groups {
        assert!(forward.groups.insert((*value).clone()));
    }
    for value in groups.iter().rev() {
        assert!(backward.groups.insert((*value).clone()));
    }
    for (group_id, member_id) in &pairs {
        assert!(forward.groups.add_member(group_id, *member_id));
    }
    for (group_id, member_id) in pairs.iter().rev() {
        assert!(backward.groups.add_member(group_id, *member_id));
    }
    for (group_id, patch) in &patches {
        forward.group_patches.insert(**group_id, (*patch).clone());
    }
    for (group_id, patch) in patches.iter().rev() {
        backward.group_patches.insert(**group_id, (*patch).clone());
    }
    for value in &delegations {
        forward.delegations.insert(value.key.id(), (*value).clone());
    }
    for value in delegations.iter().rev() {
        backward
            .delegations
            .insert(value.key.id(), (*value).clone());
    }
    for value in &opens {
        forward.pending_opens.insert(value.seq, (*value).clone());
    }
    for value in opens.iter().rev() {
        backward.pending_opens.insert(value.seq, (*value).clone());
    }
    for value in &orders {
        forward.waiting.insert(value.place.seq, (*value).clone());
    }
    for value in orders.iter().rev() {
        backward.waiting.insert(value.place.seq, (*value).clone());
    }
    assert_eq!(forward.canonical_bytes(), backward.canonical_bytes());
    assert_eq!(forward.state_hash(), backward.state_hash());
    // And both are the state they were copied from.
    assert_eq!(forward, rich);
    assert_eq!(backward, rich);
    assert_eq!(forward.state_hash(), rich.state_hash());
}

#[test]
fn state_hash_is_a_hash_of_the_canonical_bytes_under_its_own_domain() {
    let state = base();
    let bytes = state.canonical_bytes();
    assert_eq!(
        state.state_hash(),
        azlin_seams::hash48(STATE_HASH_DOMAIN, &[&bytes])
    );
    assert_ne!(
        state.state_hash(),
        azlin_seams::hash48(ENTRY_HASH_DOMAIN, &[&bytes]),
        "two domains, two functions"
    );
    assert_eq!(STATE_HASH_DOMAIN, "azlin-teamlog-state-v1");
    assert_ne!(STATE_HASH_DOMAIN, ENTRY_HASH_DOMAIN);
    // The same state hashes the same, every time.
    assert_eq!(state.state_hash(), state.clone().state_hash());
}

#[test]
fn entry_hash_is_the_hash_of_the_preimage_under_its_domain() {
    assert_eq!(
        entry_hash(b"preimage"),
        azlin_seams::hash48(ENTRY_HASH_DOMAIN, &[b"preimage".as_slice()])
    );
    assert_ne!(entry_hash(b"preimage"), entry_hash(b"preimagf"));
    assert_ne!(entry_hash(b""), entry_hash(b"\0"));
    assert_eq!(ENTRY_HASH_DOMAIN, "azlin-teamlog-entry-v1");
}

#[test]
fn genesis_state_pins_genesis_hash() {
    let state = TeamState::genesis_state(
        account(),
        &Policy::defaults(AccountKind::Team),
        member(1),
        device(1),
        &keys(1),
        &keys(101),
        names_key(),
        hash(7),
        at(500),
        RestoreEpoch::new(2),
    );
    assert_eq!(state.genesis_hash(), Some(hash(7)));
    assert_eq!(state.names_key(), Some(names_key()));
    assert_eq!(TeamState::empty(account()).names_key(), None);
    assert_eq!(
        state.head(),
        Some(Head {
            chain: ChainId::team_log(account()),
            seq: ChainSeq::MIN,
            hash: hash(7),
        })
    );
    assert_eq!(state.tip().last_at(), Some(at(500)));
    assert_eq!(state.tip().epoch(), RestoreEpoch::new(2));
    assert!(!state.is_empty());
    let owner = state.member(&member(1)).expect("the first owner");
    assert_eq!(owner.role, Role::Owner);
    assert_eq!(owner.state, MemberState::Active);
    assert_eq!(owner.keys, Some(keys(1)));
    assert_eq!(owner.log_seq, ChainSeq::MIN);
    let first = state.device(&device(1)).expect("the first device");
    assert_eq!(first.member, member(1));
    assert_eq!(first.state, DeviceState::Active);
    assert_eq!(first.enrolled_by, EnrolledBy::Genesis);
    assert_eq!(first.keys, keys(101));
    // `apply` of the genesis entry makes the very same state. The chain of an account born after two
    // restores stands in restore epoch 2 from the start, and its genesis carries exactly that epoch (an
    // entry never moves the epoch: X-DELTA-W1S47A-3).
    let mut via_apply = TeamState::empty(account());
    via_apply.tip.raise_floor(RestoreEpoch::new(2));
    let meta = EntryMeta {
        account: account(),
        seq: ChainSeq::MIN,
        prev: azlin_seams::Hash48::ZERO,
        hash: hash(7),
        epoch: RestoreEpoch::new(2),
        at: at(500),
        order: hash(7),
    };
    let effects = apply(
        &mut via_apply,
        Admitted::new(
            meta,
            at(500),
            by(1, 1),
            Vec::new(),
            Op::Genesis {
                owner: member(1),
                device: device(1),
                member_keys: keys(1),
                device_keys: keys(101),
                random: random(),
                policy: Policy::defaults(AccountKind::Team),
                names_key: names_key(),
            },
            None,
        ),
    );
    assert!(effects.applied);
    assert_eq!(via_apply, state);
    assert_eq!(via_apply.state_hash(), state.state_hash());
    // The genesis hash is part of the hash of the state: another genesis, another state.
    let other = TeamState::genesis_state(
        account(),
        &Policy::defaults(AccountKind::Team),
        member(1),
        device(1),
        &keys(1),
        &keys(101),
        names_key(),
        hash(8),
        at(500),
        RestoreEpoch::new(2),
    );
    assert_ne!(other.state_hash(), state.state_hash());
}

/// The patch that sets exactly one leaf of the policy to a value the business default does not have.
/// The `match` names every `Field`: a leaf added to the policy does not compile until it has a case.
fn patch_for(field: Field) -> PolicyPatch {
    let none = PolicyPatch::none();
    let link = LinkPolicyPatch::default();
    let request = RequestPolicyPatch::default();
    match field {
        Field::CredentialTtl => PolicyPatch {
            credential_ttl: Some(Span::minutes(15)),
            ..none
        },
        Field::DeviceApproval => PolicyPatch {
            device_approval: Some(DeviceApproval::SelfOnly),
            ..none
        },
        Field::MaxDevicesPerMember => PolicyPatch {
            max_devices_per_member: Some(3),
            ..none
        },
        Field::ManagedDefault => PolicyPatch {
            managed_default: Some(ManagedDefault::No),
            ..none
        },
        Field::SsoRequired => PolicyPatch {
            sso_required: Some(true),
            ..none
        },
        Field::SsoMaxAge => PolicyPatch {
            sso_max_age: Some(Some(Span::hours(1))),
            ..none
        },
        Field::EscrowOpenWait => PolicyPatch {
            escrow_open_wait: Some(Span::hours(24)),
            ..none
        },
        Field::AuditLevel => PolicyPatch {
            audit_level: Some(AuditLevel::AccessFull),
            ..none
        },
        Field::AdminQuorum => PolicyPatch {
            admin_quorum: Some(AdminQuorum::new(3).expect("a quorum of three")),
            ..none
        },
        Field::LinkMakers => PolicyPatch {
            link_policy: LinkPolicyPatch {
                makers: Some(LinkMakers::Managers),
                ..link
            },
            ..none
        },
        Field::LinkAudiences => PolicyPatch {
            link_policy: LinkPolicyPatch {
                audiences: Some(AudienceSet::NONE),
                ..link
            },
            ..none
        },
        Field::LinkMaxExpiry => PolicyPatch {
            link_policy: LinkPolicyPatch {
                max_expiry: Some(Some(Span::days(1))),
                ..link
            },
            ..none
        },
        Field::LinkPasswordForAnyone => PolicyPatch {
            link_policy: LinkPolicyPatch {
                password_for_anyone: Some(true),
                ..link
            },
            ..none
        },
        Field::LinkForcePreviewOnly => PolicyPatch {
            link_policy: LinkPolicyPatch {
                force_preview_only: Some(true),
                ..link
            },
            ..none
        },
        Field::LinkForceWatermark => PolicyPatch {
            link_policy: LinkPolicyPatch {
                force_watermark: Some(true),
                ..link
            },
            ..none
        },
        Field::LinkForceAppOnly => PolicyPatch {
            link_policy: LinkPolicyPatch {
                force_app_only: Some(true),
                ..link
            },
            ..none
        },
        Field::LinkUploads => PolicyPatch {
            link_policy: LinkPolicyPatch {
                uploads: Some(false),
                ..link
            },
            ..none
        },
        Field::LinkEdit => PolicyPatch {
            link_policy: LinkPolicyPatch {
                edit: Some(false),
                ..link
            },
            ..none
        },
        Field::LinkComments => PolicyPatch {
            link_policy: LinkPolicyPatch {
                comments: Some(false),
                ..link
            },
            ..none
        },
        Field::LinkOpenLogs => PolicyPatch {
            link_policy: LinkPolicyPatch {
                open_logs: Some(false),
                ..link
            },
            ..none
        },
        Field::LinkSlugs => PolicyPatch {
            link_policy: LinkPolicyPatch {
                slugs: Some(false),
                ..link
            },
            ..none
        },
        Field::RequestAllowed => PolicyPatch {
            request_policy: RequestPolicyPatch {
                allowed: Some(false),
                ..request
            },
            ..none
        },
        Field::RequestMaxExpiry => PolicyPatch {
            request_policy: RequestPolicyPatch {
                max_expiry: Some(Some(Span::days(2))),
                ..request
            },
            ..none
        },
        Field::RequestMaxFiles => PolicyPatch {
            request_policy: RequestPolicyPatch {
                max_files: Some(5),
                ..request
            },
            ..none
        },
        Field::RequestMaxBytes => PolicyPatch {
            request_policy: RequestPolicyPatch {
                max_bytes: Some(ByteCount::mib(1)),
                ..request
            },
            ..none
        },
        Field::BrowserDevices => PolicyPatch {
            browser_devices: Some(false),
            ..none
        },
        Field::ExternalSharing => PolicyPatch {
            external_sharing: Some(ExternalSharing::Allowed),
            ..none
        },
        Field::Updates => PolicyPatch {
            updates: Some(UpdatePolicy::Auto),
            ..none
        },
        Field::Padding => PolicyPatch {
            padding: Some(PaddingPolicy::Full),
            ..none
        },
        Field::MinClient => PolicyPatch {
            min_client: Some(ClientVersion::new(2, 1, 0)),
            ..none
        },
    }
}

#[test]
fn state_hash_changes_with_every_policy_field() {
    let state = base();
    let before = state.state_hash();
    assert_eq!(Field::ALL.len(), 30, "the policy has 30 leaves");
    for field in Field::ALL {
        let patch = patch_for(*field);
        assert_eq!(
            patch.sets(),
            vec![*field],
            "{field}: the patch sets that leaf only"
        );
        assert_eq!(
            patch.outside(),
            vec![],
            "{field}: a value that the rule may have"
        );
        let mut changed = state.clone();
        changed.policy = apply_patch(&state.policy, &patch);
        assert_ne!(
            changed.policy, state.policy,
            "{field}: the business default differs"
        );
        assert_ne!(changed.state_hash(), before, "the account policy: {field}");
        // The same leaf in the patch of a group.
        let mut patched = state.clone();
        patched.group_patches.insert(group(13), patch);
        assert_ne!(patched.state_hash(), before, "a group patch: {field}");
        let mut replaced = state.clone();
        replaced.group_patches.insert(group(12), patch_for(*field));
        assert_ne!(
            replaced.state_hash(),
            before,
            "the patch of group 12: {field}"
        );
    }
}

/// A change to one field of the state: its name and what it does to a copy of the base state.
type Case = (&'static str, fn(&mut TeamState));

fn member_mut(state: &mut TeamState, n: u8) -> &mut Member {
    state
        .members
        .get_mut(&member(n))
        .expect("a member of the base state")
}

fn device_mut(state: &mut TeamState, n: u8) -> &mut Device {
    state
        .devices
        .get_mut(&device(n))
        .expect("a device of the base state")
}

fn group_mut(state: &mut TeamState, n: u8) -> &mut Group {
    state
        .groups
        .get_mut(&group(n))
        .expect("a group of the base state")
}

/// The passkeys, the paper and the refused device of the base state, and the first order that waits in it.
fn ways_mut(state: &mut TeamState) -> &mut WaySet {
    member_mut(state, 2).recovery.as_mut().expect("a paper")
}

/// A time in which somebody was suspended: place and time of its beginning, and of its end.
fn away(from: (u64, u64), to: (u64, u64)) -> Away {
    let moment = |(place, time): (u64, u64)| LogMoment {
        place: ChainSeq::new(place),
        at: at(time),
    };
    Away {
        from: moment(from),
        to: moment(to),
    }
}

fn refused_mut(state: &mut TeamState) -> &mut RefusedKey {
    state.refused_keys.values_mut().next().expect("a refusal")
}

fn waiting_mut(state: &mut TeamState) -> &mut Waiting {
    state.waiting.values_mut().next().expect("an order")
}

fn group_key_mut(state: &mut TeamState) -> &mut NextGroupKey {
    state.group_keys.get_mut(&group(12)).expect("a key")
}

fn later(at: &mut azlin_seams::Stamp) {
    *at = at.checked_add(Span::secs(1)).expect("a time");
}

/// A case: the closure is coerced to a function pointer here, where its argument type is known.
fn case(name: &'static str, change: fn(&mut TeamState)) -> Case {
    (name, change)
}

/// The end of the log at this head, with a stamp that is `later` by so many seconds. The stamps of all entries together stay
/// as they are, so that each case changes one field.
fn stands_at(s: &TeamState, head: Head, later: u64, epoch: RestoreEpoch) -> Tip {
    let stamp = s.tip.last_at().expect("a stamp");
    let times = s.tip.times().expect("read from the first entry");
    Tip::resume(head, at(stamp.as_secs() + later), epoch).with_times(times)
}

fn cases() -> Vec<Case> {
    vec![
        // ---- TeamState --------------------------------------------------------------------
        case("account", |s| s.account = AccountId::from_bytes([0xBB; 16])),
        case("life", |s| {
            s.life = Life::Deleted {
                by: Place {
                    seq: ChainSeq::MIN,
                    hash: hash(1),
                    restores: RestoreEpoch::ZERO,
                },
                at: at(1),
            }
        }),
        case("genesis_hash", |s| s.genesis_hash = Some(hash(0x77))),
        case("genesis_hash none", |s| s.genesis_hash = None),
        case("tip head hash", |s| {
            let head = s.tip.head().expect("a head");
            let hash = hash(0x66);
            s.tip = stands_at(s, Head { hash, ..head }, 0, s.tip.epoch());
        }),
        case("tip head seq", |s| {
            let head = s.tip.head().expect("a head");
            let seq = ChainSeq::new(head.seq.get() + 1);
            s.tip = stands_at(s, Head { seq, ..head }, 0, s.tip.epoch());
        }),
        case("tip last stamp", |s| {
            let head = s.tip.head().expect("a head");
            s.tip = stands_at(s, head, 1, s.tip.epoch());
        }),
        case("tip restore epoch", |s| {
            let head = s.tip.head().expect("a head");
            s.tip = stands_at(s, head, 0, RestoreEpoch::new(5));
        }),
        case("tip stamps of all entries", |s| {
            s.tip = s.tip.clone().with_times(hash(0x67));
        }),
        case("members: one more", |s| {
            let mut copy = member_mut(s, 2).clone();
            copy.id = member(50);
            s.members.insert(member(50), copy);
        }),
        case("members: one less", |s| {
            s.members.remove(&member(6));
        }),
        case("devices: one more", |s| {
            let mut copy = device_mut(s, 2).clone();
            copy.id = device(50);
            s.devices.insert(device(50), copy);
        }),
        case("devices: one less", |s| {
            s.devices.remove(&device(7));
        }),
        case("groups: one more", |s| {
            assert!(s.groups.insert(Group {
                id: group(50),
                parent: None,
                name: None,
                log_seq: ChainSeq::MIN,
            }));
        }),
        case("group members: one more", |s| {
            assert!(s.groups.add_member(&group(11), member(2)));
        }),
        case("group members: one less", |s| {
            assert!(s.groups.remove_member(&group(13), &member(4)));
        }),
        case("group patches: one more", |s| {
            s.group_patches.insert(group(13), patch_for(Field::Padding));
        }),
        case("group patches: one less", |s| {
            s.group_patches.remove(&group(12));
        }),
        case("policy_epoch", |s| s.policy_epoch = PolicyEpoch::new(99)),
        case("delegations: one more", |s| {
            let mut copy = s.delegations.values().next().expect("a delegation").clone();
            copy.key = delegate_key(41);
            s.delegations.insert(copy.key.id(), copy);
        }),
        case("delegations: one less", |s| s.delegations.clear()),
        case("escrow_pub", |s| s.escrow_pub = Some(seal_key(1))),
        case("escrow_pub none", |s| s.escrow_pub = None),
        case("escrow_holders: one more", |s| {
            s.escrow_holders.insert(member(3));
        }),
        case("escrow_holders: one less", |s| {
            s.escrow_holders.remove(&member(1));
        }),
        case("audit_pub", |s| s.audit_pub = Some(seal_key(2))),
        case("audit_pub none", |s| s.audit_pub = None),
        case("names_key", |s| {
            s.names_key = Some(KeyId::from_bytes([1; KeyId::LEN]))
        }),
        case("names_key none", |s| s.names_key = None),
        case("entitlement none", |s| s.entitlement = None),
        case("pending_opens: one less", |s| s.pending_opens.clear()),
        case("pending_opens: one more", |s| {
            let mut copy = s.pending_opens.values().next().expect("an opening").clone();
            copy.seq = ChainSeq::new(copy.seq.get() + 1);
            s.pending_opens.insert(copy.seq, copy);
        }),
        case("group_keys: one less", |s| s.group_keys.clear()),
        case("group_keys: one more", |s| {
            let copy = group_key_mut(s).clone();
            s.group_keys.insert(group(13), copy);
        }),
        case("group_key.epoch", |s| {
            group_key_mut(s).epoch = Epoch::new(2).expect("epoch 2")
        }),
        case("group_key.public", |s| {
            group_key_mut(s).public = seal_key(0xF4)
        }),
        case("refused_keys: one less", |s| s.refused_keys.clear()),
        case("refused_keys: one more", |s| {
            let copy = RefusedKey {
                by: member(2),
                ..refused_mut(s).clone()
            };
            s.refused_keys.insert((copy.key, copy.by), copy);
        }),
        case("waiting: one less", |s| {
            s.waiting.pop_first();
        }),
        case("waiting: one more", |s| {
            let mut copy = waiting_mut(s).clone();
            copy.place.seq = ChainSeq::new(900);
            s.waiting.insert(copy.place.seq, copy);
        }),
        // ---- RefusedKey ---------------------------------------------------------------------------
        case("refused_key.key", |s| refused_mut(s).key = key(65)),
        case("refused_key.device", |s| refused_mut(s).device = device(65)),
        case("refused_key.by", |s| refused_mut(s).by = member(2)),
        case("refused_key.at", |s| later(&mut refused_mut(s).at)),
        case("refused_key.log_seq", |s| {
            refused_mut(s).log_seq = ChainSeq::new(900)
        }),
        // ---- Waiting (the device d8 for m3, asked by the owner) ------------------------------------
        case("waiting.place.seq", |s| {
            waiting_mut(s).place.seq = ChainSeq::new(900)
        }),
        case("waiting.place.hash", |s| {
            waiting_mut(s).place.hash = hash(0x78)
        }),
        case("waiting.place.restores", |s| {
            waiting_mut(s).place.restores = RestoreEpoch::new(5)
        }),
        case("waiting.by device", |s| waiting_mut(s).by = by(1, 2)),
        case("waiting.by member", |s| waiting_mut(s).by = by(2, 1)),
        case("waiting.by paper", |s| {
            waiting_mut(s).by = Actor::Recovery {
                member: member(1),
                way: Way::Code,
            }
        }),
        case("waiting.by contacts", |s| {
            waiting_mut(s).by = Actor::Recovery {
                member: member(1),
                way: Way::Contacts,
            }
        }),
        case("waiting.by delegate", |s| {
            waiting_mut(s).by = Actor::Delegate(key(40))
        }),
        case("waiting.by payments", |s| {
            waiting_mut(s).by = Actor::Payments
        }),
        case("waiting.helpers device", |s| {
            waiting_mut(s).helpers.push(along(2))
        }),
        case("waiting.helpers paper", |s| {
            waiting_mut(s).helpers.push(CosignedBy::Recovery {
                member: member(2),
                way: Way::Code,
            })
        }),
        case("waiting.helpers contacts", |s| {
            waiting_mut(s).helpers.push(CosignedBy::Recovery {
                member: member(2),
                way: Way::Contacts,
            })
        }),
        case("waiting.asked_at", |s| later(&mut waiting_mut(s).asked_at)),
        case("waiting.counts_from", |s| {
            later(&mut waiting_mut(s).counts_from)
        }),
        case("waiting.names", |s| waiting_mut(s).names = named(&[1])),
        // ---- Member (m2: an admin; m4: invited; m9: an app) ------------------------------------
        case("member.kind", |s| {
            member_mut(s, 2).kind = azlin_seams::MemberKind::App
        }),
        case("member.role", |s| member_mut(s, 2).role = Role::Guest),
        case("member.admin_scope", |s| {
            member_mut(s, 2).admin_scope = Some(group(11))
        }),
        case("member.managed", |s| member_mut(s, 2).managed = true),
        case("member.state", |s| {
            member_mut(s, 2).state = MemberState::Suspended
        }),
        case("member.keys sign", |s| {
            member_mut(s, 2).keys = Some(keys_of(0xF0, 62))
        }),
        case("member.keys seal", |s| {
            member_mut(s, 2).keys = Some(keys_of(62, 0xF1))
        }),
        case("member.keys none", |s| member_mut(s, 2).keys = None),
        case("member.key_epoch", |s| {
            member_mut(s, 2).key_epoch = Epoch::new(3).expect("epoch 3")
        }),
        case("member.key_seq", |s| {
            member_mut(s, 2).key_seq = ChainSeq::new(900)
        }),
        case("member.key_stands", |s| {
            member_mut(s, 2).key_stands = KeyStands::Due {
                since: ChainSeq::MIN,
            }
        }),
        case("member.key_stands since", |s| {
            member_mut(s, 3).key_stands = KeyStands::Due {
                since: ChainSeq::new(900),
            }
        }),
        case("member.in_role", |s| {
            member_mut(s, 2).in_role = InRole::FromTheStart
        }),
        case("member.in_role since", |s| {
            member_mut(s, 2).in_role = InRole::Since(at(1))
        }),
        case("member.admin_since", |s| {
            member_mut(s, 2).admin_since = InRole::FromTheStart
        }),
        case("member.admin_since since", |s| {
            member_mut(s, 2).admin_since = InRole::Since(at(1))
        }),
        case("member.role_from", |s| {
            member_mut(s, 2).role_from = ChainSeq::new(900)
        }),
        case("member.passkeys: one more", |s| {
            let passkeys = &mut member_mut(s, 2).passkeys;
            passkeys.insert(passkey_id(3), passkey_key(3));
        }),
        case("member.passkeys: one less", |s| {
            member_mut(s, 2).passkeys.clear()
        }),
        case("member.passkeys: the key of one", |s| {
            let passkeys = &mut member_mut(s, 2).passkeys;
            passkeys.insert(passkey_id(2), passkey_key(3));
        }),
        case("member.passkeys: the id of one", |s| {
            let passkeys = &mut member_mut(s, 2).passkeys;
            passkeys.clear();
            passkeys.insert(passkey_id(3), passkey_key(2));
        }),
        case("member.passkey_missed_until", |s| {
            member_mut(s, 2).passkey_missed_until = Some(at(1))
        }),
        case("member.recovery none", |s| member_mut(s, 2).recovery = None),
        case("member.out_from", |s| {
            member_mut(s, 2).out_from = Some(ChainSeq::new(900))
        }),
        case("member.out_at", |s| member_mut(s, 2).out_at = Some(at(1))),
        case("member.away", |s| {
            member_mut(s, 2).away = vec![away((1, 1), (2, 2))]
        }),
        case("member.away twice", |s| {
            member_mut(s, 2).away = vec![away((1, 1), (2, 2)), away((1, 1), (2, 2))]
        }),
        case("member.away from place", |s| {
            member_mut(s, 2).away = vec![away((3, 1), (2, 2))]
        }),
        case("member.away from time", |s| {
            member_mut(s, 2).away = vec![away((1, 3), (2, 2))]
        }),
        case("member.away to place", |s| {
            member_mut(s, 2).away = vec![away((1, 1), (3, 2))]
        }),
        case("member.away to time", |s| {
            member_mut(s, 2).away = vec![away((1, 1), (2, 3))]
        }),
        case("member.locked_at", |s| {
            member_mut(s, 2).locked_at = Some(at(1))
        }),
        // ---- WaySet (m2: the first set, with a paper) ---------------------------------------------
        case("ways.number", |s| {
            ways_mut(s).number = Epoch::new(2).expect("epoch 2")
        }),
        case("ways: one more", |s| {
            ways_mut(s).ways.insert(Way::Contacts, way_keys(61));
        }),
        case("ways: contacts and no paper", |s| {
            let ways = &mut ways_mut(s).ways;
            let keys = ways.remove(&Way::Code).expect("a paper");
            ways.insert(Way::Contacts, keys);
        }),
        case("ways.sign", |s| {
            let paper = ways_mut(s).ways.get_mut(&Way::Code);
            paper.expect("a paper").sign = delegate_key(61);
        }),
        case("ways.seal", |s| {
            let paper = ways_mut(s).ways.get_mut(&Way::Code);
            paper.expect("a paper").seal = seal_key(61);
        }),
        case("ways.since", |s| later(&mut ways_mut(s).since)),
        case("ways.log_seq", |s| ways_mut(s).log_seq = ChainSeq::new(900)),
        case("ways.barred", |s| {
            ways_mut(s).barred.insert(Way::Code, at(1));
        }),
        case("ways.barred: the other way", |s| {
            ways_mut(s).barred.insert(Way::Contacts, at(1));
        }),
        case("ways.barred: another end", |s| {
            ways_mut(s).barred.insert(Way::Code, at(2));
        }),
        case("member.invite", |s| {
            member_mut(s, 2).invite = Some(Invite {
                hash: secret_hash(1),
                inviter: None,
            });
        }),
        case("member.invite.hash", |s| {
            member_mut(s, 4).invite.as_mut().expect("an invite").hash = secret_hash(0x44);
        }),
        case("member.invite.inviter", |s| {
            member_mut(s, 4).invite.as_mut().expect("an invite").inviter = None;
        }),
        case("member.app", |s| {
            member_mut(s, 2).app = Some(AppSpec {
                scopes: Default::default(),
                expires_at: None,
            });
        }),
        case("member.app none", |s| member_mut(s, 9).app = None),
        case("member.app.scopes", |s| {
            member_mut(s, 9)
                .app
                .as_mut()
                .expect("an app")
                .scopes
                .insert(AppName::new("mail").expect("valid"));
        }),
        case("member.app.expires_at", |s| {
            member_mut(s, 9).app.as_mut().expect("an app").expires_at = Some(at(1));
        }),
        case("member.app.expires_at none", |s| {
            member_mut(s, 9).app.as_mut().expect("an app").expires_at = None;
        }),
        case("member.added_at", |s| member_mut(s, 2).added_at = at(1)),
        case("member.removed_at", |s| {
            member_mut(s, 2).removed_at = Some(at(1))
        }),
        case("member.log_seq", |s| {
            member_mut(s, 2).log_seq = ChainSeq::new(900)
        }),
        // ---- Device (d8: pending, quorum, sealed label; d1: active) ----------------------------
        case("device.member", |s| device_mut(s, 8).member = member(2)),
        case("device.keys sign", |s| {
            device_mut(s, 8).keys = keys_of(0xF2, 8)
        }),
        case("device.keys seal", |s| {
            device_mut(s, 8).keys = keys_of(8, 0xF3)
        }),
        case("device.hold", |s| device_mut(s, 8).hold = Some(at(1))),
        case("device.hold none", |s| device_mut(s, 8).hold = None),
        case("device.out_from", |s| {
            device_mut(s, 3).out_from = Some(ChainSeq::new(900))
        }),
        case("device.out_from none", |s| device_mut(s, 3).out_from = None),
        case("device.state hold_until", |s| {
            let until = match device_mut(s, 8).state {
                DeviceState::Pending { hold_until } => hold_until,
                other => panic!("pending expected, was {other:?}"),
            };
            device_mut(s, 8).state = DeviceState::Pending {
                hold_until: at(until.as_secs() + 1),
            };
        }),
        case("device.state active", |s| {
            device_mut(s, 8).state = DeviceState::Active
        }),
        case("device.state revoked", |s| {
            device_mut(s, 8).state = DeviceState::Revoked
        }),
        case("device.state revived", |s| {
            device_mut(s, 3).state = DeviceState::Active
        }),
        case("device.enrolled_by", |s| {
            device_mut(s, 8).enrolled_by = EnrolledBy::OwnDevice
        }),
        case("device.enrolled_by paper", |s| {
            device_mut(s, 8).enrolled_by = EnrolledBy::Recovery(Way::Code)
        }),
        case("device.enrolled_by contacts", |s| {
            device_mut(s, 8).enrolled_by = EnrolledBy::Recovery(Way::Contacts)
        }),
        case("device.label", |s| device_mut(s, 8).label = named(&[9, 8])),
        case("device.label set", |s| device_mut(s, 1).label = named(&[1])),
        case("device.added_at", |s| device_mut(s, 8).added_at = at(1)),
        case("device.revoked_at", |s| {
            device_mut(s, 3).revoked_at = Some(at(1))
        }),
        case("device.revoked_at none", |s| {
            device_mut(s, 3).revoked_at = None
        }),
        case("device.log_seq", |s| {
            device_mut(s, 8).log_seq = ChainSeq::new(900)
        }),
        // ---- Group (g12: under g11, sealed name) ------------------------------------------------
        case("group.parent none", |s| group_mut(s, 12).parent = None),
        case("group.parent other", |s| {
            group_mut(s, 12).parent = Some(group(13))
        }),
        case("group.name none", |s| group_mut(s, 12).name = None),
        case("group.name", |s| group_mut(s, 12).name = named(&[9])),
        case("group.name set", |s| group_mut(s, 11).name = named(&[9])),
        case("group.log_seq", |s| {
            group_mut(s, 12).log_seq = ChainSeq::new(900)
        }),
        // ---- Delegation -------------------------------------------------------------------------
        case("delegation.ops", |s| {
            for value in s.delegations.values_mut() {
                value.ops.insert(OpName::MemberInvite);
            }
        }),
        case("delegation.expires none", |s| {
            for value in s.delegations.values_mut() {
                value.expires = None;
            }
        }),
        case("delegation.expires", |s| {
            for value in s.delegations.values_mut() {
                value.expires = Some(at(1));
            }
        }),
        case("delegation.granted_by", |s| {
            for value in s.delegations.values_mut() {
                value.granted_by = member(2);
            }
        }),
        case("delegation.granted_at", |s| {
            for value in s.delegations.values_mut() {
                value.granted_at = at(1);
            }
        }),
        case("delegation.log_seq", |s| {
            for value in s.delegations.values_mut() {
                value.log_seq = ChainSeq::new(900);
            }
        }),
        // ---- EntitlementFacts -------------------------------------------------------------------
        case("entitlement.version", |s| {
            s.entitlement.as_mut().expect("an entitlement").version = EntitlementVersion(4);
        }),
        case("entitlement.state", |s| {
            s.entitlement.as_mut().expect("an entitlement").state = EntitlementState::Lapsed;
        }),
        case("entitlement.quota", |s| {
            s.entitlement.as_mut().expect("an entitlement").quota = ByteCount::gib(101);
        }),
        case("entitlement.seats", |s| {
            s.entitlement.as_mut().expect("an entitlement").seats = 26;
        }),
        case("entitlement.applied_at", |s| {
            s.entitlement.as_mut().expect("an entitlement").applied_at = at(1);
        }),
        // ---- PendingOpen ------------------------------------------------------------------------
        case("pending_open.member", |s| {
            for value in s.pending_opens.values_mut() {
                value.member = member(3);
            }
        }),
        case("pending_open.reason", |s| {
            for value in s.pending_opens.values_mut() {
                value.reason = EscrowReason::Other;
            }
        }),
        case("pending_open.requested_at", |s| {
            for value in s.pending_opens.values_mut() {
                value.requested_at = at(1);
            }
        }),
        case("pending_open.ready_at none", |s| {
            for value in s.pending_opens.values_mut() {
                value.ready_at = None;
            }
        }),
        case("pending_open.ready_at", |s| {
            for value in s.pending_opens.values_mut() {
                value.ready_at = Some(at(1));
            }
        }),
        case("pending_open.signers", |s| {
            for value in s.pending_opens.values_mut() {
                value.signers.push(member(3));
            }
        }),
        // ---- Row --------------------------------------------------------------------------------
        case("last_day", |s| s.last_day = LastDay::default()),
        case("last_day.place.seq", |s| {
            newest_row(s).place.seq = ChainSeq::new(900);
        }),
        case("last_day.place.hash", |s| {
            newest_row(s).place.hash = hash(0x90);
        }),
        case("last_day.place.restores", |s| {
            newest_row(s).place.restores = RestoreEpoch::new(9);
        }),
        case("last_day.at", |s| newest_row(s).at = at(1)),
        case("last_day.what order", |s| {
            newest_row(s).what = What::Entry { order: hash(0x90) };
        }),
        case("last_day.what", |s| newest_row(s).what = What::WaitOver),
        case("last_day.about none", |s| newest_row(s).about.clear()),
        case("last_day.about", |s| {
            newest_row(s).about.insert(Whom::Order(ChainSeq::new(900)));
        }),
        case("last_day.about the name of a member", |s| {
            let who = NameOf::Member { member: member(90) };
            newest_row(s).about.insert(Whom::Name(who));
        }),
        case("last_day.about the name of a device", |s| {
            let who = NameOf::Device { device: device(90) };
            newest_row(s).about.insert(Whom::Name(who));
        }),
    ]
}

fn newest_row(state: &mut TeamState) -> &mut Row {
    state.last_day.newest().expect("an entry of today")
}

#[test]
fn state_hash_changes_with_every_registry_field() {
    let state = base();
    let before = state.state_hash();
    let all = cases();
    let mut names = std::collections::BTreeSet::new();
    for (name, change) in &all {
        assert!(names.insert(*name), "case names are unique: {name}");
        let mut changed = state.clone();
        change(&mut changed);
        assert_ne!(changed, state, "{name}: the case changes the state");
        assert_ne!(changed.state_hash(), before, "{name}: the hash must change");
    }
    // Every field of every structure has at least one case: see the count below.
    assert!(
        all.len() >= FIELD_COUNT,
        "{} cases for {FIELD_COUNT} fields",
        all.len()
    );
}

/// The number of fields of the structures the hash covers: `TeamState`, `Member`, `Device`, `Group`, `Delegation`,
/// `EntitlementFacts`, `PendingOpen`, `Invite`, `AppSpec`, `WaySet`, `WayKeys`, `RefusedKey`, `Waiting` and `Row`. The
/// policy's 30 leaves have their own test.
const FIELD_COUNT: usize = 21 + 25 + 11 + 4 + 6 + 5 + 6 + 2 + 2 + 5 + 2 + 5 + 6 + 4;

// The functions below name EVERY field of one structure the hash covers, with no `..`: a field that is
// added to a structure makes its function stop compiling, so it cannot be added without the author
// reading this test and the encoder in `hash.rs`.

fn fields_of_team_state(state: &TeamState) {
    let TeamState {
        account: _,
        life: _,
        genesis_hash: _,
        tip: _,
        members: _,
        devices: _,
        groups: _,
        policy: _,
        group_patches: _,
        policy_epoch: _,
        delegations: _,
        escrow_pub: _,
        escrow_holders: _,
        audit_pub: _,
        names_key: _,
        entitlement: _,
        pending_opens: _,
        group_keys: _,
        refused_keys: _,
        waiting: _,
        last_day: _,
        // Not hashed, and not counted in `FIELD_COUNT`: it is a table for looking up who could do what at
        // an earlier place of the log, and it follows from the same entries as all the rest. A device that
        // began at a checkpoint has a shorter one than a device that read from the first entry, and both
        // have to get the same hash.
        past: _,
    } = state;
}

fn fields_of_member(value: &Member) {
    let Member {
        id: _,
        kind: _,
        role: _,
        admin_scope: _,
        managed: _,
        state: _,
        keys: _,
        key_epoch: _,
        key_seq: _,
        key_stands: _,
        in_role: _,
        admin_since: _,
        role_from: _,
        passkeys: _,
        passkey_missed_until: _,
        recovery: _,
        invite: _,
        app: _,
        added_at: _,
        removed_at: _,
        out_from: _,
        out_at: _,
        away: _,
        locked_at: _,
        log_seq: _,
    } = value;
}

fn fields_of_ways(value: &WaySet) {
    let WaySet {
        number: _,
        ways,
        since: _,
        log_seq: _,
        barred: _,
    } = value;
    for WayKeys { sign: _, seal: _ } in ways.values() {}
}

fn fields_of_refused_key(value: &RefusedKey) {
    let RefusedKey {
        key: _,
        device: _,
        by: _,
        at: _,
        log_seq: _,
    } = value;
}

fn fields_of_waiting(value: &Waiting) {
    let Waiting {
        place: _,
        // Not hashed, and not counted in `FIELD_COUNT`: the hash of its entry stands in `place`, and that hash
        // covers every byte of the order.
        order: _,
        by: _,
        helpers: _,
        asked_at: _,
        counts_from: _,
        names: _,
    } = value;
}

fn fields_of_row(value: &Row) {
    let Row {
        place: _,
        at: _,
        what: _,
        about: _,
    } = value;
}

fn fields_of_device(value: &Device) {
    let Device {
        id: _,
        member: _,
        keys: _,
        state: _,
        enrolled_by: _,
        label: _,
        added_at: _,
        revoked_at: _,
        hold: _,
        out_from: _,
        log_seq: _,
    } = value;
}

fn fields_of_group(value: &Group) {
    let Group {
        id: _,
        parent: _,
        name: _,
        log_seq: _,
    } = value;
}

fn fields_of_delegation(value: &Delegation) {
    let Delegation {
        key: _,
        ops: _,
        expires: _,
        granted_by: _,
        granted_at: _,
        log_seq: _,
    } = value;
}

fn fields_of_entitlement(value: &EntitlementFacts) {
    let EntitlementFacts {
        version: _,
        state: _,
        quota: _,
        seats: _,
        applied_at: _,
    } = value;
}

fn fields_of_pending_open(value: &PendingOpen) {
    let PendingOpen {
        seq: _,
        member: _,
        reason: _,
        requested_at: _,
        ready_at: _,
        signers: _,
    } = value;
}

fn fields_of_invite(value: &Invite) {
    let Invite {
        hash: _,
        inviter: _,
    } = value;
}

fn fields_of_app_spec(value: &AppSpec) {
    let AppSpec {
        scopes: _,
        expires_at: _,
    } = value;
}

#[test]
fn every_field_of_every_structure_is_named_in_the_hash_tests() {
    // The functions above compile only while the structures have exactly these fields. Calling them
    // on the rows of the base state keeps them used, and the cases above cover every field.
    let state = base();
    fields_of_team_state(&state);
    for value in state.members.values() {
        fields_of_member(value);
        if let Some(ways) = &value.recovery {
            fields_of_ways(ways);
        }
        if let Some(invite) = &value.invite {
            fields_of_invite(invite);
        }
        if let Some(app) = &value.app {
            fields_of_app_spec(app);
        }
    }
    state.devices.values().for_each(fields_of_device);
    state.groups.iter().for_each(fields_of_group);
    state.delegations.values().for_each(fields_of_delegation);
    state.entitlement.iter().for_each(fields_of_entitlement);
    state
        .pending_opens
        .values()
        .for_each(fields_of_pending_open);
    state.refused_keys.values().for_each(fields_of_refused_key);
    state.waiting.values().for_each(fields_of_waiting);
    state.last_day.rows().for_each(fields_of_row);
}

#[test]
fn a_hash_of_a_state_with_one_member_moved_between_groups_differs() {
    // Two states with the same facts in different places are different states: m2 in g12 against m2 in
    // g13.
    let state = base();
    let mut moved = state.clone();
    assert!(moved.groups.remove_member(&group(12), &member(2)));
    assert!(moved.groups.add_member(&group(13), member(2)));
    assert_ne!(moved.state_hash(), state.state_hash());
}

/// The names that these sealed bytes are.
fn named(sealed: &[u8]) -> Option<Names> {
    Some(Names::of(sealed.to_vec()))
}

/// One server gives a device the log with all names, and another one holds a name back. Both devices have the same
/// state, so both can compare it with the one that the group of servers signs.
#[test]
fn a_name_that_is_held_back_is_no_other_state() {
    let whole = base();
    let mut without = whole.clone();
    let name = group_mut(&mut without, 12).name.as_mut();
    let sealed = name.map(|name| name.sealed.take());
    assert_eq!(sealed, Some(Some(vec![1, 2, 3])), "the name was there");
    assert_ne!(without, whole);
    assert_eq!(without.canonical_bytes(), whole.canonical_bytes());
    assert_eq!(without.state_hash(), whole.state_hash());
}

#[test]
fn the_canonical_bytes_do_not_confuse_a_split_byte_string() {
    // The length stands in front of each: an app that may use "ab" and "c" is not one that may use "a" and "bc".
    let app_with = |names: [&str; 2]| {
        let mut state = base();
        let scopes = names.map(|name| AppName::new(name).expect("a name"));
        member_mut(&mut state, 9).app = Some(AppSpec {
            scopes: std::collections::BTreeSet::from(scopes),
            expires_at: None,
        });
        state
    };
    let a = app_with(["ab", "c"]);
    let b = app_with(["a", "bc"]);
    assert_ne!(a.canonical_bytes(), b.canonical_bytes());
    assert_ne!(a.state_hash(), b.state_hash());
}

#[test]
fn the_bytes_of_a_patch_are_the_same_for_the_same_patch_and_differ_for_every_field() {
    let none = policy_patch_bytes(&PolicyPatch::none());
    assert_eq!(none, policy_patch_bytes(&PolicyPatch::none()));
    let mut seen = vec![none.clone()];
    for field in Field::ALL.iter().copied() {
        let bytes = policy_patch_bytes(&patch_for(field));
        assert_eq!(
            bytes,
            policy_patch_bytes(&patch_for(field)),
            "{field:?} twice"
        );
        assert!(
            !seen.contains(&bytes),
            "{field:?} has the bytes of another patch"
        );
        seen.push(bytes);
    }
    // a patch of the registry's row is small
    assert!(seen.iter().all(|bytes| bytes.len() < 1024));
}

/// What a device reads out of the signed bytes of a `policy_set` with this change.
fn read_back(patch: PolicyPatch) -> Result<Op, NotAnEntry> {
    let entry = DecodedEntry {
        account: account(),
        seq: ChainSeq::new(1),
        prev: Hash48::ZERO,
        at: at(10),
        epoch: RestoreEpoch::ZERO,
        signer: Signer::Device(device(1)),
        op: Op::PolicySet {
            scope: PolicyScope::Account,
            patch,
        },
        names: None,
    };
    let bytes = entry_bytes(&entry).expect("a short entry");
    let canonical = canonical_of(&bytes).expect("the bytes of an entry");
    EntryCodec.decode(canonical).map(|entry| entry.op)
}

/// Each rule comes back as it was signed, and a value beyond its ends makes the bytes no entry. *Example:*
/// "a credential lives for one second" would count at once, and nobody could sign in and take it back.
#[test]
fn a_rule_beyond_its_ends_is_no_entry() {
    for field in Field::ALL.iter().copied() {
        let patch = patch_for(field);
        assert_eq!(
            read_back(patch.clone()),
            Ok(Op::PolicySet {
                scope: PolicyScope::Account,
                patch
            }),
            "{field}"
        );
    }
    let none = PolicyPatch::none();
    for beyond in [
        PolicyPatch {
            credential_ttl: Some(Span::secs(1)),
            ..none.clone()
        },
        PolicyPatch {
            max_devices_per_member: Some(0),
            ..none.clone()
        },
        PolicyPatch {
            escrow_open_wait: Some(Span::days(3_650)),
            ..none.clone()
        },
        PolicyPatch {
            request_policy: RequestPolicyPatch {
                max_files: Some(0),
                ..RequestPolicyPatch::default()
            },
            ..none
        },
    ] {
        assert_eq!(beyond.outside().len(), 1);
        assert_eq!(read_back(beyond.clone()), Err(NotAnEntry), "{beyond:?}");
    }
}
