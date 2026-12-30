//! The keys of the groups: who may give a group a new one, and when it needs one. The last test plays many
//! random team logs and counts second by second who could have a key and is out.
//!
//! Implements planning/architecture.md section 5.6 and section 5.9.

use std::collections::{BTreeMap, BTreeSet};

use azlin_regbase::SealPublic;
use azlin_seams::sim::Rng;
use azlin_seams::{AccountKind, ChainSeq, Epoch, GroupId, KeyId, Stamp};
use azul_crypto::kem::kem_keygen_from_seed;
use azul_crypto::registry::SUITE_STRONG_1024;

use super::kit::{at, by, device, group, keys, member, Kit};
use super::signed::SignedKit;
use crate::admit::{Invalid, Refusal};
use crate::apply::{apply, Admitted};
use crate::effects::RegistryDelta;
use crate::group_keys::{GroupKeyNow, GroupKeyReason, GroupKeys};
use crate::ops::{GroupKind, GroupRole, GroupState, NextGroupKey, Op, Which, Wipe};
use crate::receivers::{Claim, NewestKey, SealsTo};
use crate::roles::Role;
use crate::state::TeamState;

/// A real key, because the check of an entry looks whether something can be sealed to it.
fn key(epoch: u32, secret: u64) -> NextGroupKey {
    let mut seed = [0u8; 32];
    seed[..8].copy_from_slice(&secret.to_be_bytes());
    let (public, _) = kem_keygen_from_seed(SUITE_STRONG_1024, &seed).expect("a key pair");
    NextGroupKey {
        epoch: Epoch::new(epoch).expect("an epoch"),
        public: SealPublic::new(SUITE_STRONG_1024, public.bytes).expect("a key"),
    }
}

/// Key `epoch` of group `n`. No two are the same.
fn rekey(n: u8, epoch: u32) -> Op {
    Op::GroupRekey {
        group: group(n),
        keys: key(epoch, u64::from(n) * 1_000 + u64::from(epoch)),
    }
}

fn add(g: u8, m: u8) -> Op {
    Op::GroupMember {
        group: group(g),
        member: member(m),
        present: true,
    }
}

fn take_out(g: u8, m: u8) -> Op {
    Op::GroupMember {
        group: group(g),
        member: member(m),
        present: false,
    }
}

fn lose_device(n: u8) -> Op {
    Op::DeviceRemove {
        which: Which::One { device: device(n) },
        wipe: Wipe::Keep,
    }
}

/// Groups 1 > 2 > 3, and 4 on the top. Member 5 is in 3, 6 in 2 and in 4, 7 in 4. Each group has its first key.
fn with_keys() -> Kit {
    let mut kit = Kit::new(AccountKind::Business);
    assert!(kit.make_group(1, None).applied);
    assert!(kit.make_group(2, Some(1)).applied);
    assert!(kit.make_group(3, Some(2)).applied);
    assert!(kit.make_group(4, None).applied);
    kit.enrol(5, Role::Member, &[3]);
    kit.enrol(6, Role::Member, &[2, 4]);
    kit.enrol(7, Role::Member, &[4]);
    for n in [3, 2, 1, 4] {
        assert!(kit.step(1, 1, rekey(n, 1)).applied);
    }
    assert_eq!(due(&kit), vec![]);
    kit
}

/// The stamp of the newest entry.
fn now(kit: &Kit) -> Stamp {
    kit.state.tip().last_at().expect("a genesis")
}

/// The groups whose keys are due, in the order in which they are made.
fn due_at(kit: &Kit, now: Stamp) -> Vec<GroupId> {
    let due = kit.state.group_keys_due(now).expect("the log is read");
    due.into_iter().map(|due| due.group).collect()
}

fn due(kit: &Kit) -> Vec<GroupId> {
    due_at(kit, now(kit))
}

fn groups<const N: usize>(numbers: [u8; N]) -> Vec<GroupId> {
    numbers.into_iter().map(group).collect()
}

fn reasons(kit: &Kit, n: u8) -> Vec<GroupKeyReason> {
    let mut all = kit.state.group_keys_now(now(kit)).expect("the log is read");
    match all.remove(&group(n)) {
        Some(GroupKeyNow::Due(reasons)) => reasons,
        other => panic!("the key of group {n} is not due: {other:?}"),
    }
}

// ---- when a key is due -----------------------------------------------------------------------------------

#[test]
fn a_group_without_a_key_needs_one_as_soon_as_somebody_is_in_it() {
    let mut kit = Kit::new(AccountKind::Business);
    assert!(kit.make_group(1, None).applied);
    assert!(kit.make_group(2, Some(1)).applied);
    assert_eq!(
        due(&kit),
        vec![],
        "nobody would open what is sealed to them"
    );
    let all = kit.state.group_keys_now(now(&kit)).expect("read");
    assert!(all.values().all(|key| *key == GroupKeyNow::NobodyIn));

    kit.enrol(5, Role::Member, &[2]);
    assert_eq!(due(&kit), groups([2, 1]), "the deepest first");
    assert_eq!(reasons(&kit, 1), vec![GroupKeyReason::NoKeyYet]);
}

#[test]
fn who_leaves_a_group_makes_its_key_due_and_the_keys_of_the_groups_above() {
    let mut kit = with_keys();
    assert!(kit.step(1, 1, take_out(3, 5)).applied);
    let since = now(&kit);
    assert_eq!(due(&kit), groups([2, 1]), "nobody is in 3 any more");
    let left = GroupKeyReason::Member {
        since,
        member: member(5),
    };
    assert_eq!(reasons(&kit, 2), vec![left]);

    // Each new key ends it for its own group and for no other.
    assert!(kit.step(1, 1, rekey(2, 2)).applied);
    assert_eq!(due(&kit), groups([1]));
    assert!(kit.step(1, 1, rekey(1, 2)).applied);
    assert_eq!(due(&kit), vec![]);

    // The next one who comes into group 3 must not get the key that member 5 has.
    assert!(kit.step(1, 1, add(3, 7)).applied);
    assert_eq!(due(&kit), groups([3]));
    assert_eq!(reasons(&kit, 3), vec![left]);
}

#[test]
fn who_comes_back_was_out_in_between() {
    let mut kit = with_keys();
    assert!(kit.step(1, 1, take_out(4, 7)).applied);
    assert!(kit.step(1, 1, add(4, 7)).applied);
    assert_eq!(due(&kit), groups([4]));
}

#[test]
fn whoever_goes_on_through_another_group_makes_no_key_due() {
    let mut kit = with_keys();
    // Member 5 is in 1 and 2 through 3, and from now on also directly in 1.
    assert!(kit.step(1, 1, add(1, 5)).applied);
    assert!(kit.step(1, 1, take_out(3, 5)).applied);
    assert_eq!(due(&kit), groups([2]), "still in group 1");
}

#[test]
fn a_stolen_laptop_makes_the_keys_of_all_groups_of_its_owner_due() {
    let mut kit = with_keys();
    assert!(kit.step(1, 1, lose_device(6)).applied);
    let since = now(&kit);
    // Member 6 is in the groups as before.
    assert!(kit.state.is_effective_member(&member(6), &group(4), since));
    assert_eq!(due(&kit), groups([2, 1, 4]));
    let stolen = GroupKeyReason::Device {
        since,
        member: member(6),
        device: device(6),
    };
    assert_eq!(reasons(&kit, 4), vec![stolen]);
}

#[test]
fn whoever_is_suspended_or_moved_away_with_his_group_is_out() {
    let mut kit = with_keys();
    assert!(
        kit.step(1, 1, Op::MemberSuspend { member: member(7) })
            .applied
    );
    assert_eq!(due(&kit), groups([4]));

    let mut kit = with_keys();
    let away = Op::GroupMove {
        group: group(3),
        new_parent: group(4),
    };
    assert!(kit.step(1, 1, away).applied);
    // Everybody in 3 is out of 2 and 1. In 4 there is only somebody more.
    assert_eq!(due(&kit), groups([2, 1]));
}

#[test]
fn an_archived_group_needs_a_new_key_too() {
    let mut kit = with_keys();
    let archive = Op::GroupState {
        group: group(4),
        state: GroupState::Archived,
        ends: None,
    };
    assert!(kit.step(1, 1, archive).applied);
    assert_eq!(due(&kit), vec![]);
    assert!(kit.step(1, 1, take_out(4, 7)).applied);
    assert_eq!(due(&kit), groups([4]));
}

#[test]
fn the_end_day_of_a_project_makes_its_group_key_due() {
    let mut kit = with_keys();
    let last_day = at(now(&kit).as_secs() + 1_000);
    for op in [
        Op::GroupKind {
            group: group(4),
            kind: GroupKind::Project,
        },
        Op::GroupRole {
            group: group(4),
            member: member(7),
            role: GroupRole::Owner,
            ends: None,
        },
        Op::GroupState {
            group: group(4),
            state: GroupState::Active,
            ends: Some(last_day),
        },
    ] {
        assert!(kit.step(1, 1, op).applied);
    }
    // The day lies ahead, so member 6 still has everything.
    assert_eq!(due(&kit), vec![]);
    assert_eq!(due_at(&kit, at(last_day.as_secs() - 1)), vec![]);
    // The day comes. No entry says so. The owner, member 7, stays.
    assert_eq!(due_at(&kit, last_day), groups([4]));
    let all = kit.state.group_keys_now(last_day).expect("read");
    let out = GroupKeyReason::Member {
        since: last_day,
        member: member(6),
    };
    assert_eq!(all[&group(4)], GroupKeyNow::Due(vec![out]));

    // A key that is made on the day before does not help, and one from the day after does.
    let mut early = kit;
    assert!(early.step(1, 1, rekey(4, 2)).applied);
    assert_eq!(due_at(&early, last_day), groups([4]));
    early.set_clock(last_day.as_secs());
    assert!(early.step(1, 1, rekey(4, 3)).applied);
    assert_eq!(due(&early), vec![]);
}

#[test]
fn a_key_made_before_the_end_day_and_sent_after_it_does_not_count_as_new() {
    let mut kit = with_keys();
    let last_day = now(&kit).as_secs() + 1_000;
    let short = Op::GroupRole {
        group: group(4),
        member: member(7),
        role: GroupRole::Member,
        ends: Some(at(last_day)),
    };
    assert!(kit.step(1, 1, short).applied);
    // The phone makes the key ten minutes before the end, for member 7 too, and has network ten minutes
    // after it.
    let mut meta = kit.next_meta();
    meta.at = at(last_day - 600);
    let sent = at(last_day + 600);
    let entry = Admitted::new(meta, sent, by(1, 1), Vec::new(), rekey(4, 2), None);
    assert!(apply(&mut kit.state, entry).applied);
    assert_eq!(due_at(&kit, sent), groups([4]));
}

#[test]
fn a_state_without_the_past_says_so_and_takes_the_same_entries() {
    // One reader has read the whole log, the other one began at a checkpoint.
    let mut whole = with_keys();
    assert!(whole.step(1, 1, rekey(4, 2)).applied);
    let mut begun = whole.state.clone();
    begun.past.group_keys = GroupKeys::default();
    let time = now(&whole);
    assert!(
        begun.group_keys_now(time).is_err(),
        "that is no \"none yet\""
    );
    assert!(begun.group_keys_due(time).is_err());
    let place = whole.state.head().expect("a head").seq;
    assert!(begun.group_key_at(&group(4), place).is_err());
    // The number, the same key, a key of long ago: both say the same to each.
    let first_again = key(3, 4_001);
    for next in [key(3, 7), key(2, 7), key(4, 7), key(3, 4_002), first_again] {
        let answers =
            [&whole.state, &begun].map(|state| state.check_next_group_key(&group(4), &next));
        assert_eq!(answers[0], answers[1], "{:?}", next.epoch);
    }
}

#[test]
fn a_slow_clock_does_not_hide_an_end_day() {
    let mut kit = with_keys();
    let last_day = at(now(&kit).as_secs() + 100);
    let short = Op::GroupRole {
        group: group(4),
        member: member(7),
        role: GroupRole::Member,
        ends: Some(last_day),
    };
    assert!(kit.step(1, 1, short).applied);
    kit.set_clock(last_day.as_secs());
    assert!(kit.step(1, 1, Op::GroupRename { group: group(1) }).applied);
    assert_eq!(due_at(&kit, at(0)), groups([4]), "the log is past the day");
}

// ---- which key a group has -------------------------------------------------------------------------------

#[test]
fn the_log_says_which_key_a_group_had_at_every_place() {
    let mut kit = with_keys();
    let first = kit.state.head().expect("a head").seq;
    assert!(kit.step(1, 1, rekey(4, 2)).applied);
    let second = kit.state.head().expect("a head").seq;
    let at_place = |place: ChainSeq| {
        let named = kit.state.group_key_at(&group(4), place).expect("read");
        named.map(|named| named.key.epoch.get())
    };
    assert_eq!(at_place(ChainSeq::MIN), None);
    assert_eq!(at_place(first), Some(1));
    assert_eq!(at_place(second), Some(2));
    // A place that nobody has read yet is no "none".
    let ahead = second.next().expect("a place");
    assert!(kit.state.group_key_at(&group(4), ahead).is_err());
}

#[test]
fn a_new_key_changes_one_row_and_a_wrong_one_changes_none() {
    let mut kit = with_keys();
    let effects = kit.step(1, 1, rekey(4, 2));
    let log_seq = kit.state.head().expect("a head").seq;
    let row = RegistryDelta::GroupKey {
        group: group(4),
        key: key(2, 4_002),
        log_seq,
    };
    assert_eq!(effects.registry, vec![row]);
    let before = kit.state.clone();
    for wrong in [rekey(4, 2), rekey(4, 4), rekey(4, 1), rekey(9, 1)] {
        assert!(!kit.step(1, 1, wrong).applied);
        assert_eq!(kit.state, before);
    }
}

// ---- who may give a new one ------------------------------------------------------------------------------

/// Groups 1 > 2 > 3, and 4 on the top. Owner 1, admin 3, group admin 9 for the scope of 4, member 5 who
/// administers group 2, member 6 who is only in group 2, guest 7 in 4.
fn company() -> SignedKit {
    let mut kit = SignedKit::new(AccountKind::Team);
    kit.make_group(1, None);
    kit.make_group(2, Some(1));
    kit.make_group(3, Some(2));
    kit.make_group(4, None);
    kit.enrol(3, Role::Admin, &[], None);
    kit.enrol(5, Role::Member, &[2], None);
    kit.enrol(6, Role::Member, &[2], None);
    kit.enrol(7, Role::Guest, &[4], None);
    kit.enrol(9, Role::GroupAdmin, &[], Some(4));
    kit.must(
        1,
        Op::GroupRole {
            group: group(2),
            member: member(5),
            role: GroupRole::Admin,
            ends: None,
        },
    );
    kit
}

fn refusal(kit: &mut SignedKit, device_n: u8, op: Op) -> Refusal {
    match kit.send(device_n, op.clone()) {
        Err(why) => why,
        Ok(_) => panic!("expected {op:?} to be refused"),
    }
}

#[test]
fn an_administrator_outside_the_group_makes_its_new_key() {
    let mut kit = company();
    // The admin is in no group at all, and the group admin is not in group 4.
    kit.must(3, rekey(1, 1));
    kit.must(9, rekey(4, 1));
    // The admin of group 2 gives keys to it and to the group in it.
    kit.must(5, rekey(2, 1));
    kit.must(5, rekey(3, 1));
}

#[test]
fn whoever_administers_neither_the_group_nor_one_above_it_gives_it_no_key() {
    let mut kit = company();
    let op = rekey(1, 1);
    let name = op.name();
    // The admin of group 2 would know the key of the group above, and so what only that group may read.
    assert_eq!(refusal(&mut kit, 5, op), Refusal::OutOfScope { op: name });
    assert_eq!(
        refusal(&mut kit, 9, rekey(2, 1)),
        Refusal::OutOfScope { op: name }
    );
    for n in [6, 7] {
        let why = refusal(&mut kit, n, rekey(2, 1));
        assert!(matches!(why, Refusal::RoleMaySignNo { .. }), "{why:?}");
    }
    assert_eq!(refusal(&mut kit, 3, rekey(8, 1)), Refusal::SubjectUnknown);
}

/// A device asks before it makes a key, and the answer is that of the rule which its entry meets.
#[test]
fn a_device_knows_before_whether_its_key_would_be_taken() {
    let mut kit = company();
    for n in [1, 3, 5, 6, 7, 9, 77] {
        for g in [1, 2, 3, 4, 8] {
            let now = kit.state.tip().last_at().expect("a genesis");
            let said = kit.state.may_rekey(&device(n), &group(g), now);
            let next = match kit.state.group_key(&group(g)) {
                Some(newest) => newest.epoch.get() + 1,
                None => 1,
            };
            let taken = match kit.send(n, rekey(g, next)) {
                Ok(_) => Claim::Yes,
                Err(_) => Claim::No,
            };
            assert_eq!(said, taken, "device {n}, group {g}");
        }
    }
    let named = kit.state.group_keys_of(&group(4));
    let numbers: Vec<u32> = named.iter().map(|named| named.key.epoch.get()).collect();
    assert_eq!(
        numbers,
        [1, 2, 3],
        "from the owner, the admin and the group admin"
    );
}

#[test]
fn a_new_key_has_the_next_number_and_is_another_one() {
    let mut kit = company();
    let refused = |kit: &mut SignedKit, op: Op| {
        let why = refusal(kit, 3, op);
        assert!(matches!(why, Refusal::Invalid(Invalid::Args(_))), "{why:?}");
    };
    refused(&mut kit, rekey(1, 2));
    kit.must(3, rekey(1, 1));
    refused(&mut kit, rekey(1, 1));
    refused(&mut kit, rekey(1, 3));
    // The same key once more, with the next number.
    let again = Op::GroupRekey {
        group: group(1),
        keys: key(2, 1_001),
    };
    refused(&mut kit, again);
    kit.must(3, rekey(1, 2));
}

// ---- many random logs ------------------------------------------------------------------------------------

const NUMBERS: std::ops::RangeInclusive<u8> = 1..=6;

fn any_op(rng: &mut Rng, state: &TeamState, now: u64) -> Op {
    let mut upto = |n: u64| rng.below(n).unwrap_or(0);
    let mut number = || (upto(6) + 1) as u8;
    let (a, b) = (number(), number());
    let some = upto(4);
    match upto(13) {
        0 => Op::GroupCreate {
            group: group(a),
            parent: (some > 0).then(|| group(b)),
        },
        1 => Op::GroupMove {
            group: group(a),
            new_parent: group(b),
        },
        2 | 3 => add(a, b),
        4 => take_out(a, b),
        5 | 6 => Op::GroupRole {
            group: group(a),
            member: member(b),
            role: if some == 0 {
                GroupRole::Owner
            } else {
                GroupRole::Member
            },
            ends: (some > 1).then(|| at(now + upto(60))),
        },
        // Group 6 is now and then the group of everybody. Groups 4 and 5 are now and then projects with a day.
        7 if some < 2 => Op::GroupKind {
            group: group(6),
            kind: if some == 0 {
                GroupKind::Everyone
            } else {
                GroupKind::Department
            },
        },
        7 => Op::GroupKind {
            group: group(4 + a % 2),
            kind: if some == 2 {
                GroupKind::Team
            } else {
                GroupKind::Project
            },
        },
        8 => Op::GroupState {
            group: group(4 + a % 2),
            state: GroupState::Active,
            ends: (some > 0).then(|| at(now + upto(60))),
        },
        9 if some == 0 => Op::MemberSuspend { member: member(b) },
        9 => Op::MemberRole {
            member: member(b),
            role: if some > 1 { Role::Member } else { Role::Guest },
            admin_scope: None,
        },
        10 => lose_device(b),
        _ => {
            let before = state.group_key(&group(a)).map(|key| key.epoch.get());
            rekey(a, before.unwrap_or(0) + 1)
        }
    }
}

/// Counts for itself who is in which group, second by second, with `effective_groups` of the state of that
/// second. A key is due exactly when somebody was in the group in one second since the key and not in the
/// next one, or when a device of somebody in the group was taken out.
#[test]
fn a_key_is_due_exactly_when_somebody_who_could_have_it_is_out() {
    let (mut good, mut needs) = (0usize, 0usize);
    for seed in 0..40 {
        let mut rng = Rng::new(seed);
        let mut kit = Kit::new(AccountKind::Business);
        for n in 2..=6 {
            kit.enrol(n, Role::Member, &[]);
        }
        let mut somebody_out: BTreeSet<GroupId> = BTreeSet::new();
        for step in 0..150 {
            let before = kit.state.clone();
            let (then, stamp) = (now(&kit).as_secs(), kit.next_stamp().as_secs());
            let op = any_op(&mut rng, &before, stamp);
            if !kit.step(1, 1, op.clone()).applied {
                continue;
            }
            let is_in = |state: &TeamState, time: u64| -> BTreeMap<u8, Vec<GroupId>> {
                let of = |n: u8| state.effective_groups(&member(n), at(time));
                NUMBERS.map(|n| (n, of(n))).collect()
            };
            let gone = |had: &BTreeMap<u8, Vec<GroupId>>, has: &BTreeMap<u8, Vec<GroupId>>| {
                let pairs = had
                    .iter()
                    .flat_map(|(n, all)| all.iter().map(move |id| (*n, *id)));
                pairs
                    .filter(|(n, id)| !has[n].contains(id))
                    .map(|(_, id)| id)
                    .collect::<Vec<GroupId>>()
            };
            // The seconds until the entry, without the last one.
            for second in then + 1..stamp {
                somebody_out.extend(gone(&is_in(&before, second - 1), &is_in(&before, second)));
            }
            if let Op::GroupRekey { group, .. } = &op {
                somebody_out.remove(group);
            }
            // The second of the entry: first the day that comes, then the entry.
            let at_the_entry = is_in(&before, stamp);
            somebody_out.extend(gone(&is_in(&before, stamp - 1), &at_the_entry));
            somebody_out.extend(gone(&at_the_entry, &is_in(&kit.state, stamp)));
            if let Op::DeviceRemove { .. } = &op {
                let hit = NUMBERS.filter(|n| {
                    let works =
                        |state: &TeamState| state.device_is_active_at(&device(*n), at(stamp));
                    works(&before) && !works(&kit.state)
                });
                for n in hit {
                    somebody_out.extend(at_the_entry[&n].iter().copied());
                }
            }

            let inhabited: BTreeSet<GroupId> =
                is_in(&kit.state, stamp).into_values().flatten().collect();
            let all = kit.state.group_keys_now(at(stamp)).expect("read");
            assert_eq!(all.len(), kit.state.groups().len());
            for (id, stands) in all {
                let has_one = kit.state.group_key(&id).is_some();
                let ok = match stands {
                    GroupKeyNow::NobodyIn => !inhabited.contains(&id),
                    GroupKeyNow::Good(key) => {
                        good += 1;
                        let newest = kit.state.group_key(&id);
                        inhabited.contains(&id)
                            && !somebody_out.contains(&id)
                            && newest == Some(&key.key)
                    }
                    GroupKeyNow::Due(reasons) => {
                        needs += 1;
                        let no_key = reasons == vec![GroupKeyReason::NoKeyYet];
                        inhabited.contains(&id)
                            && !reasons.is_empty()
                            && no_key != has_one
                            && (no_key || somebody_out.contains(&id))
                    }
                };
                assert!(ok, "seed {seed}, step {step}, {op:?}, group {id}");
            }
        }
    }
    assert!(good > 500 && needs > 500, "{good} good keys, {needs} due");
}

// ---- to whom something is sealed ---------------------------------------------------------------------------

#[test]
fn a_group_in_a_group_gets_one_wrap_for_all_its_people() {
    let mut kit = with_keys();
    kit.enrol(8, Role::Guest, &[3]);
    let keys = kit.state.keys_now(now(&kit)).expect("the log is read");
    let of = |n: u8| keys.receivers_of_group(&group(n));
    let person = |n: u8| SealsTo::Member(member(n));
    assert_eq!(of(3), vec![person(5), person(8)]);
    assert_eq!(of(2), vec![person(6), SealsTo::Group(group(3))]);
    assert_eq!(of(1), vec![SealsTo::Group(group(2))]);
    assert_eq!(of(99), vec![]);
    // Whoever is in a group below may have the key, and nobody else.
    for (who, claim) in [
        (5, Claim::Yes),
        (6, Claim::Yes),
        (8, Claim::Yes),
        (7, Claim::No),
    ] {
        assert_eq!(keys.claim_to_group(&member(who), &group(1)), claim, "{who}");
    }
    assert_eq!(keys.claim_to_group(&member(6), &group(3)), Claim::No);
}

#[test]
fn nobody_seals_to_a_key_that_somebody_outside_has() {
    let mut kit = with_keys();
    let good = kit
        .state
        .keys_now(now(&kit))
        .expect("read")
        .of(SealsTo::Group(group(4)));
    assert!(matches!(good, NewestKey::Good { .. }));
    assert!(kit.step(1, 1, take_out(4, 7)).applied);
    let of = |kit: &Kit, whom| kit.state.keys_now(now(kit)).expect("read").of(whom);
    assert_eq!(of(&kit, SealsTo::Group(group(4))), NewestKey::Due);
    assert!(kit.step(1, 1, rekey(4, 2)).applied);
    let next = of(&kit, SealsTo::Group(group(4)));
    assert!(matches!(next, NewestKey::Good { .. }));
    assert_ne!(next, good);
    // A group without people, and somebody who is not there.
    assert!(kit.make_group(9, None).applied);
    assert_eq!(of(&kit, SealsTo::Group(group(9))), NewestKey::Nobody);
    assert_eq!(of(&kit, SealsTo::Member(member(77))), NewestKey::Nobody);
}

#[test]
fn nobody_seals_to_somebody_whose_laptop_was_stolen() {
    // Member 7 has a laptop and a phone. The laptop is stolen in the morning and taken out.
    let mut kit = with_keys();
    let phone = Op::DeviceAdd {
        member: member(7),
        device: device(70),
        keys: keys(70),
        note: None,
    };
    assert!(kit.step(7, 7, phone).applied);
    let whom = SealsTo::Member(member(7));
    let of = |kit: &Kit| kit.state.keys_now(now(kit)).expect("read").of(whom);
    assert!(matches!(of(&kit), NewestKey::Good { .. }));
    assert!(kit.step(7, 70, lose_device(7)).applied);
    assert_eq!(
        of(&kit),
        NewestKey::Due,
        "the thief has the key of member 7"
    );
    // He gets the key of his group as soon as he has a new one, and the others are as before.
    let keys = kit.state.keys_now(now(&kit)).expect("read");
    assert!(keys.receivers_of_group(&group(4)).contains(&whom));
    let other = SealsTo::Member(member(6));
    assert!(matches!(keys.of(other), NewestKey::Good { .. }));
}

#[test]
fn everybody_but_guests_gets_the_key_of_the_everyone_group() {
    let mut kit = with_keys();
    kit.enrol(8, Role::Guest, &[4]);
    assert!(kit.make_group(9, None).applied);
    let to_all = Op::GroupKind {
        group: group(9),
        kind: GroupKind::Everyone,
    };
    assert!(kit.step(1, 1, to_all).applied);
    let keys = kit.state.keys_now(now(&kit)).expect("the log is read");
    let everybody: Vec<_> = kit.state.members().map(|member| member.id).collect();
    let guest = member(8);
    assert!(everybody.contains(&guest));
    let others = everybody.into_iter().filter(|id| *id != guest);
    let expected: Vec<_> = others.map(SealsTo::Member).collect();
    assert_eq!(keys.receivers_of_group(&group(9)), expected);
    assert_eq!(keys.of(SealsTo::Group(group(9))), NewestKey::NoneYet);
}

/// The names of all colleagues are sealed to everybody who works here. Mia is the guest of one folder, and she would learn from them who is in
/// the company.
#[test]
fn everybody_but_guests_reads_the_names_in_the_log() {
    let mut kit = with_keys();
    kit.enrol(8, Role::Guest, &[4]);
    let everybody: Vec<_> = kit.state.members().map(|member| member.id).collect();
    let keys = kit.state.keys_now(now(&kit)).expect("the log is read");
    assert_eq!(keys.claim_to_names(&member(8)), Claim::No);
    assert_eq!(keys.claim_to_names(&member(77)), Claim::No, "nobody");
    let others: Vec<_> = everybody
        .into_iter()
        .filter(|id| *id != member(8))
        .collect();
    assert_eq!(keys.receivers_of_names().collect::<Vec<_>>(), others);
    // Whoever leaves has read them so far, and nobody seals him the key any more.
    let leaves = Op::MemberRemove { member: member(7) };
    assert!(kit.step(1, 1, leaves).applied);
    let keys = kit.state.keys_now(now(&kit)).expect("the log is read");
    assert_eq!(keys.claim_to_names(&member(7)), Claim::No);
    assert_eq!(keys.claim_to_names(&member(6)), Claim::Yes);
}

/// Whoever seals asks for the key itself, and the server that takes the wrap asks for its id. The key is there exactly when
/// the id is, and it is the same one.
#[test]
fn the_key_to_seal_to_is_the_one_that_the_server_expects() {
    let mut kit = with_keys();
    assert!(kit.make_group(9, None).applied);
    let laptop = Op::DeviceAdd {
        member: member(7),
        device: device(70),
        keys: keys(70),
        note: None,
    };
    assert!(kit.step(7, 7, laptop).applied);
    let answers = |kit: &Kit| {
        let now = kit.state.keys_now(now(kit)).expect("the log is read");
        let members = [5, 6, 7, 77].map(|n| SealsTo::Member(member(n)));
        let groups = [1, 2, 3, 4, 9, 99].map(|n| SealsTo::Group(group(n)));
        let mut good = 0;
        for whom in members.into_iter().chain(groups) {
            let id = now
                .public_key(whom)
                .map(|key| KeyId::of_sealing(key.suite, &key.bytes));
            match now.of(whom) {
                NewestKey::Good { id: expected } => {
                    good += 1;
                    assert_eq!(id, Some(expected), "{whom:?}");
                }
                NewestKey::Due | NewestKey::NoneYet | NewestKey::Nobody => {
                    assert_eq!(id, None, "{whom:?}");
                }
            }
        }
        good
    };
    let before = answers(&kit);
    assert!(before >= 6, "{before}");
    // The laptop is stolen. Member 7 and the group in which he is need a new key, and nobody seals to the old ones.
    assert!(kit.step(7, 70, lose_device(7)).applied);
    assert!(answers(&kit) < before);
}
