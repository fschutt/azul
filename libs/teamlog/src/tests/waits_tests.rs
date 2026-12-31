//! Tests of the one order of section 7.5: who wins when two people say opposite things about somebody's devices
//! and ways back in, how long each order waits, who ends a wait, and what counts when the time is over.
//!
//! The cast: Anna is member 5. She came with her phone (device 5), her passkey, her paper and the cards of two
//! contacts; her laptop is device 55. The owners are 1 and 2, the admins 3 and 4. All of them have been in their
//! roles for more than 7 days. New devices have the numbers from 90 on.
//!
//! Implements planning/architecture.md section 7.5 (the order, the waits, `stop`) and section 5.17 (the end of an
//! account).

use std::collections::BTreeSet;
use std::sync::OnceLock;

use azlin_chain::{RefusalClass, SeenHead, StampedBeforeHead};
use azlin_policy::{AdminQuorum, DeviceApproval, PolicyPatch};
use azlin_regbase::{Place, Way};
use azlin_seams::{AccountKind, ChainSeq, FakeSets, MemberKind, Span, Stamp};

use super::kit::{
    account, at, delegate_key, device, device_add_op, device_remove_op, group, key, member,
    passkey_id, passkeys_op, rekey_op, way_keys, ways_op,
};
use super::signed::{
    invite_op, join_op, newest, seen_by, sign_as, trusted, unseen, Shape, SignedKit,
};
use crate::admit::{Invalid, PolicyReason, Refusal, MAX_AHEAD};
use crate::authority::Gives;
use crate::change::{check_change, BadChange};
use crate::devices::{DeviceState, EnrolledBy};
use crate::effects::{Effects, RegistryDelta};
use crate::members::{InRole, KeyStands, MemberState};
use crate::ops::{AppName, EscrowReason, Op, OpName, PolicyScope, Which, Wipe};
use crate::order::{counts_in_the_order, who_wins, Standing, Wins, NEW_IN_THE_ROLE};
use crate::passkeys::PasskeyRefusal;
use crate::past::{Counts, Past};
use crate::proposal::{RawEntry, Signer};
use crate::replay::{replay, Heads};
use crate::roles::Role;
use crate::settle::{next_end, settle, settle_and_hold, settle_to_head};
use crate::state::{Life, TeamState};
use crate::waiting::WaitEnd;

const ANNA: u8 = 5;
const PHONE: u8 = 5;
const LAPTOP: u8 = 55;

// ---- the cast ------------------------------------------------------------------------------------------------

pub(crate) fn team() -> SignedKit {
    static MADE: OnceLock<SignedKit> = OnceLock::new();
    MADE.get_or_init(make_team).clone()
}

fn make_team() -> SignedKit {
    let mut kit = SignedKit::new(AccountKind::Team);
    kit.enrol(2, Role::Owner, &[], None);
    kit.enrol(3, Role::Admin, &[], None);
    kit.enrol(4, Role::Admin, &[], None);
    kit.must(1, invite_op(ANNA, &[]));
    let join = kit.entry(
        Signer::Device(device(PHONE)),
        join_op(ANNA, ANNA),
        &[1],
        None,
    );
    kit.must_push(join);
    kit.in_the_same_change(PHONE, passkeys_op(ANNA, &[ANNA]));
    // The first set of a newcomer waits for nobody.
    kit.in_the_same_change(
        PHONE,
        ways_op(ANNA, 1, &[(Way::Code, 60), (Way::Contacts, 61)]),
    );
    kit.must(PHONE, device_add_op(ANNA, LAPTOP));
    kit.wait(Span::days(8));
    assert_eq!(kit.state.waiting().count(), 0);
    assert_eq!(number_of_the_set(&kit), Some(1));
    kit
}

/// Who gives an order about Anna's devices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Who {
    /// Anna's phone, with her finger.
    Phone,
    /// Anna's laptop, with her finger.
    Laptop,
    /// The cards of her two contacts together.
    Contacts,
    /// The code on her paper.
    Paper,
    /// Admin 4, with his passkey.
    Admin,
    /// Admin 3, and nobody was at the keyboard.
    AdminUnseen,
}

fn entry_of(kit: &SignedKit, who: Who, op: Op) -> RawEntry {
    match who {
        Who::Phone => kit.entry_by(PHONE, &[], op),
        Who::Laptop => kit.entry_by(LAPTOP, &[], op),
        Who::Contacts => kit.entry_by_way(ANNA, Way::Contacts, op),
        Who::Paper => kit.entry_by_way(ANNA, Way::Code, op),
        Who::Admin => kit.entry_by(4, &[], op),
        Who::AdminUnseen => unseen(kit.entry_by(3, &[], op)),
    }
}

/// A new set of ways that Anna's phone signs, with this one beside it. The set has a new paper and new cards.
fn set_with(kit: &SignedKit, beside: Option<Who>) -> RawEntry {
    let op = ways_op(ANNA, 2, &[(Way::Code, 62), (Way::Contacts, 63)]);
    match beside {
        None => kit.entry_by(PHONE, &[], op),
        Some(Who::Contacts) => kit.with_way(kit.entry_by(PHONE, &[], op), ANNA, Way::Contacts),
        Some(Who::Paper) => kit.with_way(kit.entry_by(PHONE, &[], op), ANNA, Way::Code),
        Some(Who::Admin) => kit.entry_by(PHONE, &[4], op),
        Some(Who::AdminUnseen) => unseen(kit.entry_by(PHONE, &[3], op)),
        Some(Who::Laptop) => kit.entry_by(PHONE, &[LAPTOP], op),
        Some(Who::Phone) => panic!("the phone signs the set"),
    }
}

fn number_of_the_set(kit: &SignedKit) -> Option<u32> {
    let anna = kit.state.member(&member(ANNA)).expect("Anna");
    anna.recovery.as_ref().map(|set| set.number.get())
}

/// Whether the device may sign at the time of the next entry.
pub(crate) fn is_in(kit: &SignedKit, n: u8) -> bool {
    kit.settled().device_is_active_at(&device(n), kit.stamp())
}

/// How long the order of this entry waits; `None` when it counted at once.
pub(crate) fn waits(effects: &Effects) -> Option<Span> {
    effects.registry.iter().find_map(|row| match row {
        RegistryDelta::Waiting(waiting) => waiting
            .counts_from
            .as_secs()
            .checked_sub(waiting.asked_at.as_secs())
            .map(Span::secs),
        _ => None,
    })
}

/// The entry with the order that began to wait.
pub(crate) fn asked(effects: &Effects) -> Place {
    let waiting = effects.registry.iter().find_map(|row| match row {
        RegistryDelta::Waiting(waiting) => Some(waiting.place),
        _ => None,
    });
    waiting.expect("an order that waits")
}

/// How the waits ended, in the order in which they did.
pub(crate) fn ends(effects: &Effects) -> Vec<WaitEnd> {
    let rows = effects.registry.iter();
    rows.filter_map(|row| match row {
        RegistryDelta::WaitingOver { how, .. } => Some(*how),
        _ => None,
    })
    .collect()
}

/// Everybody who reads this log from its first entry gets the same state.
pub(crate) fn everybody_reads_the_same(kit: &SignedKit) {
    let entries: Vec<RawEntry> = kit.log.iter().map(|(entry, _)| entry.clone()).collect();
    let stamps: Vec<Stamp> = kit.log.iter().map(|(_, stamp)| *stamp).collect();
    let read = replay(
        TeamState::empty(account()),
        &entries,
        &FakeSets,
        &trusted(),
        kit.decoder(),
        &stamps,
        newest(&stamps),
    );
    let mut read = read.unwrap_or_else(|(place, why)| panic!("entry {place} is refused: {why}"));
    let mut own = kit.state.clone();
    settle(&mut read, kit.stamp());
    settle(&mut own, kit.stamp());
    assert_eq!(read, own);
}

fn no_role(op: OpName, role: Option<Role>) -> Result<(), Refusal> {
    Err(Refusal::RoleMaySignNo { op, role })
}

/// An order that changes no row.
pub(crate) fn notes() -> Op {
    Op::App {
        name: AppName::new("notes").expect("valid"),
        body: vec![1],
    }
}

// ---- how long each of them waits -----------------------------------------------------------------------------

#[test]
fn whoever_brings_a_device_in_decides_how_long_it_waits() {
    for (who, expected, enrolled_by) in [
        (Who::Phone, None, EnrolledBy::OwnDevice),
        (Who::Admin, None, EnrolledBy::Quorum),
        (Who::AdminUnseen, Some(Span::hours(24)), EnrolledBy::Quorum),
        (
            Who::Paper,
            Some(Span::hours(48)),
            EnrolledBy::Recovery(Way::Code),
        ),
        (
            Who::Contacts,
            Some(Span::days(14)),
            EnrolledBy::Recovery(Way::Contacts),
        ),
    ] {
        let mut kit = team();
        let effects = kit.must_push(entry_of(&kit, who, device_add_op(ANNA, 90)));
        assert_eq!(waits(&effects), expected, "{who:?}");
        let row = kit.state.device(&device(90)).expect("the device");
        assert_eq!(row.enrolled_by, enrolled_by, "{who:?}");
        assert_eq!(is_in(&kit, 90), expected.is_none(), "{who:?}");
        // It signs from the second on in which its wait is over, and not one second before.
        if let Some(wait) = expected {
            kit.advance(wait.as_secs() - 11);
            assert!(!is_in(&kit, 90), "{who:?}");
            assert!(matches!(
                kit.verdict(&kit.entry_by(90, &[], rekey_op(ANNA, 2, 64))),
                Err(Refusal::SignerNotActive { .. })
            ));
            kit.advance(1);
            assert!(is_in(&kit, 90), "{who:?}");
            assert_eq!(
                kit.verdict(&kit.entry_by(90, &[], rekey_op(ANNA, 2, 64))),
                Ok(())
            );
        }
        everybody_reads_the_same(&kit);
    }
}

#[test]
fn whoever_signs_a_set_of_ways_along_decides_how_long_it_waits() {
    for (beside, expected) in [
        (None, Some(Span::days(30))),
        // A second device of Anna is nobody else.
        (Some(Who::Laptop), Some(Span::days(30))),
        (Some(Who::Contacts), Some(Span::days(14))),
        (Some(Who::Paper), Some(Span::hours(48))),
        (Some(Who::AdminUnseen), Some(Span::hours(24))),
        (Some(Who::Admin), None),
    ] {
        let mut kit = team();
        let effects = kit.must_push(set_with(&kit, beside));
        assert_eq!(waits(&effects), expected, "{beside:?}");
        if let Some(wait) = expected {
            assert_eq!(number_of_the_set(&kit), Some(1));
            kit.wait(Span::secs(wait.as_secs() - 11));
            assert_eq!(number_of_the_set(&kit), Some(1), "{beside:?}");
            assert_eq!(ends(&kit.wait(Span::secs(1))), [WaitEnd::Counts]);
        }
        assert_eq!(number_of_the_set(&kit), Some(2), "{beside:?}");
        // Whoever has the old paper may have had her key.
        let anna = kit.state.member(&member(ANNA)).expect("Anna");
        assert!(matches!(anna.key_stands, KeyStands::Due { .. }));
        everybody_reads_the_same(&kit);
    }
    // The paper and the two contacts beside each other: the shorter wait.
    let mut kit = team();
    let with_all = kit.with_way(set_with(&kit, Some(Who::Contacts)), ANNA, Way::Code);
    assert_eq!(waits(&kit.must_push(with_all)), Some(Span::hours(48)));
}

#[test]
fn the_code_alone_makes_no_new_set() {
    let kit = team();
    let op = ways_op(ANNA, 2, &[(Way::Code, 62)]);
    // It has no key of Anna, so nobody could seal her key to the new ways.
    for way in [Way::Code, Way::Contacts] {
        let entry = kit.entry_by_way(ANNA, way, op.clone());
        assert_eq!(
            kit.verdict(&entry),
            no_role(OpName::RecoverySet, None),
            "{way:?}"
        );
    }
    // An owner has none of her keys either.
    let by_an_owner = kit.entry_by(1, &[], op);
    assert_eq!(
        kit.verdict(&by_an_owner),
        no_role(OpName::RecoverySet, Some(Role::Owner))
    );
}

/// Somebody with Anna's paper signs for Anna and for nobody else.
#[test]
fn a_way_back_in_is_good_for_its_own_person_only() {
    let mut kit = team();
    kit.must(PHONE, device_remove_op(LAPTOP));
    let bobs = kit.entry_by_way(ANNA, Way::Code, device_add_op(2, 90));
    assert_eq!(kit.verdict(&bobs), no_role(OpName::DeviceAdd, None));
    let bobs = kit.entry_by_way(ANNA, Way::Code, device_remove_op(2));
    assert_eq!(kit.verdict(&bobs), no_role(OpName::DeviceRemove, None));
    // And it signs no other order: no removal, no rule, no list of passkeys, no key.
    for op in [
        Op::MemberRemove {
            member: member(ANNA),
        },
        passkeys_op(ANNA, &[]),
        rekey_op(ANNA, 2, 64),
        Op::AccountDelete,
        Op::AdminQuorumSet {
            quorum: AdminQuorum::TWO,
        },
        join_op(ANNA, ANNA),
    ] {
        let name = op.name();
        let entry = kit.entry_by_way(ANNA, Way::Code, op);
        assert_eq!(kit.verdict(&entry), no_role(name, None), "{name}");
    }
}

// ---- one order, and the higher one wins ----------------------------------------------------------------------

/// Everybody who can begin to bring a device in, and who can end it before it counts.
#[test]
fn whoever_stands_higher_ends_it_and_nobody_else() {
    use Who::{Admin, AdminUnseen, Contacts, Laptop, Paper};
    let enders = [Laptop, Contacts, Paper, Admin];
    for (began, who_ends_it) in [
        // Nobody was seen when it came, so a program may have sent it. Everybody ends it.
        (AdminUnseen, [true, true, true, true]),
        (Contacts, [false, false, true, true]),
        (Paper, [false, false, false, true]),
    ] {
        let mut kit = team();
        let effects = kit.must_push(entry_of(&kit, began, device_add_op(ANNA, 90)));
        let entry = asked(&effects);
        for (ender, may) in enders.into_iter().zip(who_ends_it) {
            let which = format!("{began:?} began, {ender:?} ends it");
            // A stop and the lock of the device are two words for the same thing.
            for op in [Op::Stop { entry }, device_remove_op(90)] {
                let mut kit = kit.clone();
                let name = op.name();
                match kit.push(entry_of(&kit, ender, op)) {
                    Ok(effects) => {
                        assert!(may, "{which} with {name}");
                        assert_eq!(ends(&effects).len(), 1, "{which} with {name}");
                        kit.wait(Span::days(20));
                        assert!(!is_in(&kit, 90), "{which} with {name}");
                        // It never had a key of hers, so her key is still good.
                        let anna = kit.state.member(&member(ANNA)).expect("Anna");
                        assert_eq!(anna.key_stands, KeyStands::InUse, "{which}");
                        everybody_reads_the_same(&kit);
                    }
                    Err(why) => {
                        assert!(!may, "{which} with {name}: {why}");
                        assert!(
                            matches!(why, Refusal::RoleMaySignNo { .. }),
                            "{which} with {name}: {why:?}"
                        );
                    }
                }
            }
        }
    }
}

/// The same for a new set of ways. A single device waits the longest, and everybody but a device ends it.
#[test]
fn whoever_stands_higher_ends_a_set_of_ways() {
    use Who::{Admin, AdminUnseen, Contacts, Laptop, Paper};
    for (beside, who_ends_it) in [
        (None, [false, true, true, true]),
        (Some(AdminUnseen), [true, true, true, true]),
        (Some(Contacts), [false, false, true, true]),
        (Some(Paper), [false, false, false, true]),
    ] {
        let mut kit = team();
        let entry = asked(&kit.must_push(set_with(&kit, beside)));
        for (ender, may) in [Laptop, Contacts, Paper, Admin]
            .into_iter()
            .zip(who_ends_it)
        {
            let mut kit = kit.clone();
            let answer = kit.push(entry_of(&kit, ender, Op::Stop { entry }));
            assert_eq!(answer.is_ok(), may, "{beside:?} and {ender:?}: {answer:?}");
            if let Ok(effects) = answer {
                assert_eq!(ends(&effects), [WaitEnd::Stopped]);
                kit.wait(Span::days(40));
                assert_eq!(number_of_the_set(&kit), Some(1));
            }
        }
    }
}

/// Every pair of the order in both directions, as the one function says it.
#[test]
fn of_two_who_disagree_the_higher_one_wins_in_both_directions() {
    let from_the_lowest = [
        Standing::NobodySeen,
        Standing::OneDevice,
        Standing::TwoContacts,
        Standing::PaperCode,
        Standing::Above,
    ];
    for (i, one) in from_the_lowest.into_iter().enumerate() {
        for (j, other) in from_the_lowest.into_iter().enumerate() {
            let expected = match i.cmp(&j) {
                std::cmp::Ordering::Greater => Wins::First,
                std::cmp::Ordering::Less => Wins::Second,
                std::cmp::Ordering::Equal => Wins::Neither,
            };
            assert_eq!(who_wins(one, other), expected, "{one:?} and {other:?}");
        }
    }
}

/// A device waits, and somebody else says yes to it too. That helps only when he stands higher and it is in sooner.
#[test]
fn a_second_yes_counts_from_somebody_higher_and_only_when_it_is_sooner() {
    use Who::{Admin, AdminUnseen, Contacts, Paper, Phone};
    let two_days = Some(Span::hours(48));
    // Who began it, who says yes, and how long it waits from then on.
    for (began, says_yes, expected) in [
        (AdminUnseen, Phone, Ok(None)),
        (AdminUnseen, Admin, Ok(None)),
        (AdminUnseen, Paper, Err(Refusal::AnotherOneWaits)),
        (AdminUnseen, Contacts, Err(Refusal::AnotherOneWaits)),
        (Contacts, Paper, Ok(two_days)),
        (Contacts, Admin, Ok(None)),
        (Contacts, AdminUnseen, Err(Refusal::AnotherOneWaits)),
        // The phone may be the one that was stolen. Its yes would put the laptop into its own hands.
        (Contacts, Phone, Err(Refusal::AnotherOneWaits)),
        (Paper, Admin, Ok(None)),
        (Paper, AdminUnseen, Err(Refusal::AnotherOneWaits)),
        (Paper, Phone, Err(Refusal::AnotherOneWaits)),
        (Paper, Contacts, Err(Refusal::AnotherOneWaits)),
    ] {
        let mut kit = team();
        let op = device_add_op(ANNA, 90);
        kit.must_push(entry_of(&kit, began, op.clone()));
        let answer = kit.push(entry_of(&kit, says_yes, op));
        let which = format!("{began:?} began, {says_yes:?} says yes");
        match (answer, expected) {
            (Ok(effects), Ok(expected)) => {
                assert_eq!(waits(&effects), expected, "{which}");
                assert_eq!(ends(&effects), [WaitEnd::Replaced], "{which}");
                assert_eq!(is_in(&kit, 90), expected.is_none(), "{which}");
                assert_eq!(kit.state.waiting().count(), usize::from(expected.is_some()));
            }
            (Err(why), Err(expected)) => assert_eq!(why, expected, "{which}"),
            (answer, expected) => panic!("{which}: {answer:?}, and expected was {expected:?}"),
        }
    }
}

/// Whoever stands in the order takes a device out at once, whoever he is.
#[test]
fn a_lock_counts_at_once_whoever_gives_it() {
    for who in [
        Who::Phone,
        Who::Contacts,
        Who::Paper,
        Who::Admin,
        Who::AdminUnseen,
    ] {
        let mut kit = team();
        let effects = kit.must_push(entry_of(&kit, who, device_remove_op(LAPTOP)));
        assert_eq!(waits(&effects), None, "{who:?}");
        assert!(!is_in(&kit, LAPTOP), "{who:?}");
        assert!(matches!(
            kit.verdict(&kit.entry_by(LAPTOP, &[], rekey_op(ANNA, 2, 64))),
            Err(Refusal::SignerNotActive { .. })
        ));
    }
    // A member and a guest stand above nobody.
    let mut kit = team();
    kit.enrol(7, Role::Member, &[], None);
    let by_carl = kit.entry_by(7, &[], device_remove_op(LAPTOP));
    assert!(matches!(
        kit.verdict(&by_carl),
        Err(Refusal::RoleMaySignNo { .. })
    ));
}

/// To erase what lies on somebody's disk is more than to lock it.
#[test]
fn a_device_that_is_to_erase_its_files_is_out_at_once_and_erases_after_a_day() {
    let erase = Op::DeviceRemove {
        which: Which::One {
            device: device(LAPTOP),
        },
        wipe: Wipe::Erase,
    };
    let wiped = |effects: &Effects| {
        let rows = effects.registry.iter();
        rows.filter_map(|row| match row {
            RegistryDelta::Revocation { wipe, .. } => Some(*wipe),
            _ => None,
        })
        .collect::<Vec<Wipe>>()
    };
    let mut kit = team();
    let effects = kit.send_unseen(PHONE, erase.clone()).expect("admitted");
    assert!(!is_in(&kit, LAPTOP));
    assert_eq!(wiped(&effects), [Wipe::Keep]);
    let effects = kit.wait(Span::hours(24));
    assert_eq!(wiped(&effects), [Wipe::Erase]);
    // Anna's laptop sees the notice in time: the lock stays, and the files stay too.
    let mut kit = team();
    let began = kit.send_unseen(3, erase.clone()).expect("admitted");
    kit.advance(Span::hours(20).as_secs());
    kit.must(
        PHONE,
        Op::Stop {
            entry: asked(&began),
        },
    );
    assert!(wiped(&kit.wait(Span::days(3))).is_empty());
    assert!(!is_in(&kit, LAPTOP));
    // With a finger on the key it is one entry.
    let mut kit = team();
    let effects = kit.send(PHONE, erase).expect("admitted");
    assert_eq!(wiped(&effects), [Wipe::Erase]);
}

// ---- the four stories ----------------------------------------------------------------------------------------

/// Takes out every device of Anna.
fn everything_of_annas() -> Op {
    Op::DeviceRemove {
        which: Which::All {
            member: member(ANNA),
        },
        wipe: Wipe::Keep,
    }
}

#[test]
fn the_thief_has_the_phone_and_anna_has_the_paper() {
    let mut kit = team();
    // 14:02. He has the phone and its PIN. Her laptop is out, a laptop of his is in, and he begins a new set of
    // ways, after which her paper would be worth nothing.
    kit.must(PHONE, device_remove_op(LAPTOP));
    kit.must(PHONE, device_add_op(ANNA, 91));
    let his_set = kit.must_push(set_with(&kit, None));
    assert_eq!(waits(&his_set), Some(Span::days(30)));
    // 18:00. She types the code from her paper into the laptop.
    let out = kit.must_push(entry_of(&kit, Who::Paper, everything_of_annas()));
    assert_eq!(
        ends(&out),
        [WaitEnd::DeviceOut],
        "what the phone began ends"
    );
    let mut kit = in_with(kit, Who::Paper, 92, Span::hours(48));
    for his in [PHONE, 91] {
        assert!(!is_in(&kit, his));
        let entry = the_one_that_waits(&kit);
        let stop = kit.entry_by(his, &[], Op::Stop { entry });
        assert!(matches!(
            kit.verdict(&stop),
            Err(Refusal::SignerNotActive { .. })
        ));
    }
    // A second owner makes it at once.
    let mut with_an_owner = kit.clone();
    with_an_owner.must(2, device_add_op(ANNA, 92));
    assert!(is_in(&with_an_owner, 92));
    // Without him it is two days.
    kit.advance(Span::hours(47).as_secs());
    assert!(!is_in(&kit, 92));
    kit.advance(Span::hours(1).as_secs());
    a_new_set_and_a_new_key_at_once(&mut kit, 92);
    kit.wait(Span::days(40));
    assert_eq!(number_of_the_set(&kit), Some(2), "his set never counts");
    everybody_reads_the_same(&kit);
}

/// The new device, brought in by this one.
fn in_with(mut kit: SignedKit, who: Who, n: u8, wait: Span) -> SignedKit {
    let effects = kit.must_push(entry_of(&kit, who, device_add_op(ANNA, n)));
    assert_eq!(waits(&effects), Some(wait), "{who:?}");
    kit
}

fn the_one_that_waits(kit: &SignedKit) -> Place {
    assert_eq!(kit.state.waiting().count(), 1);
    kit.state.waiting().next().expect("an order").place
}

/// The first change of a device that came when all others were gone: a new set of ways and the next key of the
/// person, both at once. The cards of the two contacts stay as they are.
fn a_new_set_and_a_new_key_at_once(kit: &mut SignedKit, n: u8) {
    let set = ways_op(ANNA, 2, &[(Way::Code, 70), (Way::Contacts, 61)]);
    let effects = kit.send_unseen(n, set).expect("the first change");
    assert_eq!(waits(&effects), None);
    let effects = kit
        .send_unseen(n, rekey_op(ANNA, 2, 64))
        .expect("her next key");
    assert_eq!(waits(&effects), None);
    let anna = kit.state.member(&member(ANNA)).expect("Anna");
    assert_eq!(anna.key_stands, KeyStands::InUse);
    assert_eq!(number_of_the_set(kit), Some(2));
}

#[test]
fn the_thief_has_the_paper_and_anna_has_her_devices() {
    let mut kit = team();
    kit.must_push(entry_of(&kit, Who::Paper, everything_of_annas()));
    let mut kit = in_with(kit, Who::Paper, 93, Span::hours(48));
    let entry = the_one_that_waits(&kit);
    // Her devices are out, and her two contacts stand below the paper.
    for who in [Who::Phone, Who::Laptop, Who::Contacts] {
        let stop = entry_of(&kit, who, Op::Stop { entry });
        assert!(kit.verdict(&stop).is_err(), "{who:?}");
    }
    // Nobody else is there: he is in. That is the price of "the paper wins".
    let mut alone = kit.clone();
    alone.advance(Span::hours(48).as_secs());
    assert!(is_in(&alone, 93));
    // An admin ends it and lets her new phone in.
    kit.must(4, Op::Stop { entry });
    kit.must(4, device_add_op(ANNA, 94));
    kit.advance(Span::days(30).as_secs());
    assert!(is_in(&kit, 94) && !is_in(&kit, 93));
    everybody_reads_the_same(&kit);
}

#[test]
fn two_contacts_work_together_against_anna() {
    let mut kit = team();
    kit.must_push(entry_of(&kit, Who::Contacts, everything_of_annas()));
    let mut kit = in_with(kit, Who::Contacts, 95, Span::days(14));
    let theirs = the_one_that_waits(&kit);
    // Her paper ends theirs at once and brings hers in after two days.
    kit.must_push(entry_of(&kit, Who::Paper, Op::Stop { entry: theirs }));
    let mut kit = in_with(kit, Who::Paper, 96, Span::hours(48));
    let hers = the_one_that_waits(&kit);
    let stop = entry_of(&kit, Who::Contacts, Op::Stop { entry: hers });
    assert_eq!(kit.verdict(&stop), no_role(OpName::Stop, None));
    kit.advance(Span::hours(48).as_secs());
    // Her first change takes their cards away from them.
    let set = ways_op(ANNA, 2, &[(Way::Code, 60), (Way::Contacts, 71)]);
    assert_eq!(waits(&kit.send_unseen(96, set).expect("admitted")), None);
    kit.advance(Span::days(20).as_secs());
    assert!(is_in(&kit, 96) && !is_in(&kit, 95));
    everybody_reads_the_same(&kit);
}

#[test]
fn anna_has_lost_everything_but_two_friends() {
    let mut kit = team();
    kit.must_push(entry_of(&kit, Who::Contacts, everything_of_annas()));
    let mut kit = in_with(kit, Who::Contacts, 97, Span::days(14));
    kit.advance(Span::days(13).as_secs());
    assert!(!is_in(&kit, 97));
    kit.advance(Span::days(1).as_secs());
    a_new_set_and_a_new_key_at_once(&mut kit, 97);
    everybody_reads_the_same(&kit);
}

// ---- a thief who is in already -------------------------------------------------------------------------------

/// An admin has brought a second laptop in for Anna while she has her phone. A year later it is stolen.
#[test]
fn the_thief_of_a_second_laptop_makes_no_new_paper_at_once() {
    let mut kit = team();
    kit.must(4, device_add_op(ANNA, 90));
    kit.wait(Span::days(365));
    let set = ways_op(ANNA, 2, &[(Way::Code, 70)]);
    let effects = kit.clone().send(90, set.clone()).expect("admitted");
    assert_eq!(waits(&effects), Some(Span::days(30)));
    // Neither does he after he took her phone and her laptop out.
    kit.must(
        90,
        Op::DeviceRemove {
            which: Which::AllBut {
                member: member(ANNA),
                device: device(90),
            },
            wipe: Wipe::Keep,
        },
    );
    assert!(!is_in(&kit, PHONE) && !is_in(&kit, LAPTOP));
    let effects = kit.send(90, set).expect("admitted");
    assert_eq!(waits(&effects), Some(Span::days(30)));
    // Her paper ends it and takes him out.
    let out = kit.must_push(entry_of(&kit, Who::Paper, everything_of_annas()));
    assert_eq!(ends(&out), [WaitEnd::DeviceOut]);
}

/// Anna sells her old phone, and later her second laptop is stolen. Only the second one is a lock: her links from
/// before that moment do not open any more.
#[test]
fn a_lock_is_written_down_beside_the_person_and_a_sold_phone_is_none() {
    let mut kit = team();
    let locked_at = |kit: &SignedKit| kit.state.member(&member(ANNA)).expect("Anna").locked_at;
    kit.must(4, device_add_op(ANNA, 90));
    kit.wait(Span::days(365));
    kit.must(LAPTOP, device_remove_op(PHONE));
    assert_eq!(locked_at(&kit), None);
    let lock = Op::DeviceRemove {
        which: Which::AllBut {
            member: member(ANNA),
            device: device(LAPTOP),
        },
        wipe: Wipe::Erase,
    };
    kit.send_unseen(LAPTOP, lock).expect("admitted");
    assert!(!is_in(&kit, 90));
    let out = kit
        .state
        .device(&device(90))
        .expect("the laptop")
        .revoked_at;
    assert!(out.is_some());
    assert_eq!(locked_at(&kit), out);
    // Nobody's finger was there, so the files go a day later. The moment of the lock stays: a link that she made in
    // between is hers.
    assert_eq!(ends(&kit.wait(Span::hours(24))), [WaitEnd::Counts]);
    assert_eq!(locked_at(&kit), out);
    everybody_reads_the_same(&kit);
}

/// A phone asks for a new set alone, and an admin brings a second laptop in. Thirty days later the set counts, and
/// with it Anna's key is due. That was not so when the laptop came, so its first set waits like every other one.
#[test]
fn a_set_that_counts_later_gives_a_laptop_from_before_no_right() {
    let mut kit = team();
    kit.must_push(set_with(&kit, None));
    kit.must(4, device_add_op(ANNA, 90));
    assert_eq!(ends(&kit.wait(Span::days(30))), [WaitEnd::Counts]);
    let anna = kit.state.member(&member(ANNA)).expect("Anna");
    assert!(matches!(anna.key_stands, KeyStands::Due { .. }));
    let set = ways_op(ANNA, 3, &[(Way::Code, 70)]);
    let effects = kit.send(90, set).expect("admitted");
    assert_eq!(waits(&effects), Some(Span::days(30)));
}

/// The set counts at midnight, and the next entry of the log lets a laptop in. Both have the same place, and the
/// key was due first.
#[test]
fn a_laptop_that_comes_with_the_next_entry_after_the_key_was_due_makes_its_set_at_once() {
    let mut kit = team();
    kit.must_push(set_with(&kit, None));
    kit.advance(Span::days(30).as_secs());
    kit.must(4, device_add_op(ANNA, 90));
    let anna = kit.state.member(&member(ANNA)).expect("Anna");
    let since = kit.state.device(&device(90)).expect("the laptop").log_seq;
    assert_eq!(anna.key_stands, KeyStands::Due { since });
    let set = ways_op(ANNA, 3, &[(Way::Code, 70)]);
    assert_eq!(waits(&kit.send(90, set).expect("admitted")), None);
}

#[test]
fn a_stopped_laptop_stays_out_whatever_the_server_does() {
    let mut kit = team();
    let began = kit.must_push(entry_of(&kit, Who::Paper, device_add_op(ANNA, 90)));
    let mut without_the_stop = kit.clone();
    kit.must(
        4,
        Op::Stop {
            entry: asked(&began),
        },
    );
    kit.wait(Span::days(3));
    let row = kit.state.device(&device(90)).expect("a row");
    assert_eq!(row.state, DeviceState::Revoked);
    // The laptop signs, and nobody lets the same laptop in once more: neither the paper nor the admin.
    let by_the_laptop = kit.entry_by(90, &[], rekey_op(ANNA, 2, 64));
    assert!(matches!(
        kit.verdict(&by_the_laptop),
        Err(Refusal::SignerNotActive { .. })
    ));
    for who in [Who::Paper, Who::Admin] {
        let again = entry_of(&kit, who, device_add_op(ANNA, 90));
        assert_eq!(kit.verdict(&again), Err(Refusal::Invalid(Invalid::IdTaken)));
    }
    everybody_reads_the_same(&kit);
    // A server that holds the stop back has another log. Whoever has read the stop sees that at the next entry.
    without_the_stop.wait(Span::days(3));
    assert!(is_in(&without_the_stop, 90));
    let next = without_the_stop.entry_by(90, &[], rekey_op(ANNA, 2, 64));
    assert!(matches!(kit.verdict(&next), Err(Refusal::Chain(_))));
}

/// What a device that is out had begun with somebody who stands higher goes on: the paper signed too.
#[test]
fn a_set_that_the_paper_signed_along_goes_on_when_the_phone_is_out() {
    let mut kit = team();
    kit.must_push(set_with(&kit, Some(Who::Paper)));
    let out = kit.send(LAPTOP, device_remove_op(PHONE)).expect("admitted");
    assert!(ends(&out).is_empty());
    assert_eq!(ends(&kit.wait(Span::hours(48))), [WaitEnd::Counts]);
    assert_eq!(number_of_the_set(&kit), Some(2));
    // The one that it began alone ends with it.
    let mut kit = team();
    kit.must_push(set_with(&kit, None));
    let out = kit.send(LAPTOP, device_remove_op(PHONE)).expect("admitted");
    assert_eq!(ends(&out), [WaitEnd::DeviceOut]);
}

/// A second set takes the place of the first one only when whoever signed it stands higher, or when it is the
/// same device that changes its mind.
#[test]
fn a_thiefs_set_does_not_push_annas_set_out() {
    let mut kit = team();
    kit.must_push(set_with(&kit, Some(Who::Paper)));
    let op = ways_op(ANNA, 2, &[(Way::Code, 70)]);
    let from_the_laptop = kit.entry_by(LAPTOP, &[], op.clone());
    assert_eq!(kit.verdict(&from_the_laptop), Err(Refusal::AnotherOneWaits));
    // One device against another one: who began first goes on.
    let mut kit = team();
    kit.must_push(set_with(&kit, None));
    let from_the_laptop = kit.entry_by(LAPTOP, &[], op.clone());
    assert_eq!(kit.verdict(&from_the_laptop), Err(Refusal::AnotherOneWaits));
    let effects = kit.send(PHONE, op.clone()).expect("the same device");
    assert_eq!(ends(&effects), [WaitEnd::Replaced]);
    let with_the_paper = kit.with_way(kit.entry_by(LAPTOP, &[], op), ANNA, Way::Code);
    assert_eq!(ends(&kit.must_push(with_the_paper)), [WaitEnd::Replaced]);
    assert_eq!(kit.state.waiting().count(), 1);
}

// ---- the ways back in ----------------------------------------------------------------------------------------

/// Anna has lost her paper, and she need not visit her two friends again.
#[test]
fn a_new_paper_leaves_the_cards_of_the_contacts_alone() {
    let mut kit = team();
    kit.must_push(entry_of(&kit, Who::Contacts, device_add_op(ANNA, 95)));
    kit.must_push(entry_of(&kit, Who::Paper, device_add_op(ANNA, 92)));
    let new_paper = ways_op(ANNA, 2, &[(Way::Code, 62), (Way::Contacts, 61)]);
    let effects = kit.send_with(PHONE, &[4], new_paper).expect("admitted");
    assert_eq!(waits(&effects), None);
    // What the old paper began ends with it, and what the cards began goes on.
    assert_eq!(ends(&effects), [WaitEnd::NotAllowedAnyMore]);
    assert_eq!(kit.state.waiting().count(), 1);
    let by_the_cards = entry_of(&kit, Who::Contacts, device_remove_op(LAPTOP));
    assert_eq!(kit.verdict(&by_the_cards), Ok(()));
    // The old paper signs nothing that counts any more.
    let mut by_the_old_paper = entry_of(&kit, Who::Paper, device_remove_op(LAPTOP));
    assert_eq!(kit.verdict(&by_the_old_paper), Ok(()), "the new one does");
    by_the_old_paper.sig = sign_as(&way_keys(60).sign, &by_the_old_paper.preimage);
    assert_eq!(kit.verdict(&by_the_old_paper), Err(Refusal::BadSignature));
    kit.advance(Span::days(14).as_secs());
    assert!(is_in(&kit, 95) && !is_in(&kit, 92));
    everybody_reads_the_same(&kit);
}

#[test]
fn the_key_of_the_old_paper_does_not_come_back_as_a_card() {
    let kit = team();
    for ways in [
        // The key of the old paper on the cards, and the other way round.
        vec![(Way::Code, 62), (Way::Contacts, 60)],
        vec![(Way::Code, 61), (Way::Contacts, 63)],
        // One key for both.
        vec![(Way::Code, 62), (Way::Contacts, 62)],
        // The set that counts already.
        vec![(Way::Code, 60), (Way::Contacts, 61)],
    ] {
        let entry = kit.entry_by(PHONE, &[4], ways_op(ANNA, 2, &ways));
        assert!(
            matches!(kit.verdict(&entry), Err(Refusal::Invalid(Invalid::Args(_)))),
            "{ways:?}"
        );
    }
    // A set without a way cannot even be read.
    let empty = kit.entry_by(PHONE, &[4], ways_op(ANNA, 2, &[]));
    assert_eq!(kit.verdict(&empty), Err(Refusal::BadSignature));
    // Each set has the next number, and the first one too.
    for number in [1, 3] {
        let entry = kit.entry_by(PHONE, &[4], ways_op(ANNA, number, &[(Way::Code, 62)]));
        assert!(matches!(
            kit.verdict(&entry),
            Err(Refusal::Invalid(Invalid::Args(_)))
        ));
    }
}

/// A thief fills the places of Anna's devices. Her paper has places of its own.
#[test]
fn a_full_list_of_devices_does_not_keep_the_paper_out() {
    let mut kit = team();
    let max = kit.state.policy().max_devices_per_member;
    let mut n = 100;
    while kit.state.devices_of(&member(ANNA)).count() < usize::from(max) {
        kit.must(PHONE, device_add_op(ANNA, n));
        n += 1;
    }
    let one_more = kit.entry_by(PHONE, &[], device_add_op(ANNA, 90));
    assert!(matches!(
        kit.verdict(&one_more),
        Err(Refusal::PolicyForbids(_))
    ));
    for n in 91..=94 {
        kit.must_push(entry_of(&kit, Who::Paper, device_add_op(ANNA, n)));
    }
    // That has an end too.
    let a_fifth = entry_of(&kit, Who::Paper, device_add_op(ANNA, 95));
    assert!(matches!(
        kit.verdict(&a_fifth),
        Err(Refusal::Invalid(Invalid::Limit(_)))
    ));
}

// ---- the only device -----------------------------------------------------------------------------------------

#[test]
fn signing_out_the_only_device_without_a_way_back_is_refused() {
    let mut kit = team();
    kit.enrol(7, Role::Member, &[], None);
    // Carl has one device, and he never made a paper.
    let own = kit.entry_by(7, &[], device_remove_op(7));
    assert_eq!(kit.verdict(&own), Err(Refusal::LastDevice));
    // With a second one he may.
    let mut with_two = kit.clone();
    with_two.must(7, device_add_op(7, 77));
    with_two.must(7, device_remove_op(7));
    // Anna has her paper, so she signs out of everything.
    kit.must(PHONE, everything_of_annas());
    assert!(!is_in(&kit, PHONE) && !is_in(&kit, LAPTOP));
}

/// Carl's laptop is stolen on the train. The admin takes it out although it is the only one: he is there to let the
/// next one in.
#[test]
fn an_admin_takes_out_the_only_laptop_of_a_colleague() {
    let mut kit = team();
    kit.enrol(7, Role::Member, &[], None);
    kit.must(3, device_remove_op(7));
    assert!(!is_in(&kit, 7));
    kit.must(3, device_add_op(7, 77));
    // The laptop brings the first set of ways and the next key, and neither waits.
    let first = ways_op(7, 1, &[(Way::Code, 70)]);
    assert_eq!(waits(&kit.send_unseen(77, first).expect("admitted")), None);
    assert_eq!(
        waits(&kit.send_unseen(77, rekey_op(7, 2, 64)).expect("admitted")),
        None
    );
}

// ---- a passkey, or a day -------------------------------------------------------------------------------------

/// A program on Anna's laptop makes a passkey of its own. Without her finger it is no passkey for a day, and Anna
/// has the notice.
#[test]
fn a_passkey_made_by_a_program_counts_only_after_the_wait() {
    let mut kit = team();
    let effects = kit
        .send_unseen(LAPTOP, passkeys_op(ANNA, &[ANNA, 66]))
        .expect("admitted");
    assert_eq!(waits(&effects), Some(Span::hours(24)));
    let with_the_new_one = |kit: &SignedKit| {
        let entry = kit.entry_by(LAPTOP, &[], device_add_op(ANNA, 90));
        kit.verdict(&seen_by(entry, &[66]))
    };
    let not_listed = Err(Refusal::Passkey(PasskeyRefusal::NotListed));
    assert_eq!(with_the_new_one(&kit), not_listed);
    kit.advance(Span::hours(23).as_secs());
    assert_eq!(with_the_new_one(&kit), not_listed);
    let mut stopped = kit.clone();
    stopped.must(
        PHONE,
        Op::Stop {
            entry: asked(&effects),
        },
    );
    stopped.advance(Span::days(3).as_secs());
    assert_eq!(with_the_new_one(&stopped), not_listed);
    kit.advance(Span::hours(1).as_secs());
    assert_eq!(with_the_new_one(&kit), Ok(()));
}

/// The program takes her passkeys out instead: that counts at once, because it takes something away. But for a day
/// it does not let the program's own device in at once.
#[test]
fn without_her_passkeys_a_new_device_waits_for_a_day() {
    let mut kit = team();
    let effects = kit
        .send_unseen(LAPTOP, passkeys_op(ANNA, &[]))
        .expect("admitted");
    assert_eq!(waits(&effects), None);
    let effects = kit
        .send_unseen(LAPTOP, device_add_op(ANNA, 90))
        .expect("admitted");
    assert_eq!(waits(&effects), Some(Span::hours(24)));
    kit.must(
        PHONE,
        Op::Stop {
            entry: asked(&effects),
        },
    );
    // A day after the list went, a device of somebody without a passkey lets another one in at once.
    kit.advance(Span::hours(24).as_secs());
    let effects = kit
        .send_unseen(PHONE, device_add_op(ANNA, 91))
        .expect("admitted");
    assert_eq!(waits(&effects), None);
}

#[test]
fn a_device_of_somebody_with_a_passkey_lets_nobody_in_without_it() {
    let kit = team();
    let entry = unseen(kit.entry_by(PHONE, &[], device_add_op(ANNA, 90)));
    assert_eq!(kit.verdict(&entry), Err(Refusal::AssertionMissing));
}

// ---- owners --------------------------------------------------------------------------------------------------

#[test]
fn another_owner_says_no_after_47_hours() {
    for op in [
        Op::MemberRemove { member: member(2) },
        Op::MemberSuspend { member: member(2) },
        Op::MemberRole {
            member: member(2),
            role: Role::Member,
            admin_scope: None,
        },
    ] {
        let name = op.name();
        let mut kit = team();
        // Without a passkey it is no order at all.
        let sent = unseen(kit.entry_by(1, &[], op.clone()));
        assert_eq!(kit.verdict(&sent), Err(Refusal::AssertionMissing), "{name}");
        let effects = kit.send(1, op).expect("admitted");
        assert_eq!(waits(&effects), Some(Span::hours(48)), "{name}");
        let entry = asked(&effects);
        kit.advance(Span::hours(47).as_secs());
        // An admin has no say between two owners, and neither has a member.
        for n in [3, PHONE] {
            let stop = kit.entry_by(n, &[], Op::Stop { entry });
            assert!(kit.verdict(&stop).is_err(), "{name}, {n}");
        }
        let mut nobody_said_no = kit.clone();
        kit.must(2, Op::Stop { entry });
        kit.wait(Span::days(5));
        let two = kit.state.member(&member(2)).expect("a row");
        assert_eq!(
            (two.role, two.state),
            (Role::Owner, MemberState::Active),
            "{name}"
        );
        assert_eq!(
            ends(&nobody_said_no.wait(Span::hours(1))),
            [WaitEnd::Counts]
        );
        let two = nobody_said_no.state.member(&member(2)).expect("a row");
        assert_ne!(
            (two.role, two.state),
            (Role::Owner, MemberState::Active),
            "{name}"
        );
    }
}

/// The admin Bob is to go, and nobody was at the keyboard, so it is a day. An hour later he becomes an owner. The
/// removal of an owner needs a passkey and two days, so the one of yesterday does not count.
#[test]
fn whoever_becomes_an_owner_in_between_is_not_removed_like_an_admin() {
    let mut kit = team();
    let effects = kit
        .send_unseen(1, Op::MemberRemove { member: member(4) })
        .expect("admitted");
    assert_eq!(waits(&effects), Some(Span::hours(24)));
    kit.advance(Span::hours(1).as_secs());
    kit.must(
        2,
        Op::MemberRole {
            member: member(4),
            role: Role::Owner,
            admin_scope: None,
        },
    );
    assert_eq!(
        ends(&kit.wait(Span::hours(24))),
        [WaitEnd::NotAllowedAnyMore]
    );
    let bob = kit.state.member(&member(4)).expect("Bob");
    assert_eq!((bob.role, bob.state), (Role::Owner, MemberState::Active));
}

/// A guest reads one row of the team and asks since when the admin is out. Whoever is removed after he was locked is
/// out since the lock.
#[test]
fn the_row_of_a_member_says_since_when_he_is_out() {
    let mut kit = team();
    let locked_at = kit.stamp();
    kit.must(1, Op::MemberSuspend { member: member(4) });
    let place = kit.state.head().expect("a head").seq;
    kit.advance(Span::days(2).as_secs());
    kit.must(1, Op::MemberRemove { member: member(4) });
    let bob = kit.state.member(&member(4)).expect("Bob");
    assert_eq!(bob.state, MemberState::Removed);
    assert_eq!((bob.out_from, bob.out_at), (Some(place), Some(locked_at)));
    // An order that waited counts from its own time, and from the place after the newest entry of that moment.
    let mut kit = team();
    let sent_at = kit.stamp();
    kit.send_unseen(1, Op::MemberSuspend { member: member(4) })
        .expect("admitted");
    kit.must(1, notes());
    let next = kit
        .state
        .head()
        .expect("a head")
        .seq
        .next()
        .expect("a short log");
    kit.wait(Span::days(3));
    let bob = kit.state.member(&member(4)).expect("Bob");
    assert_eq!(bob.state, MemberState::Suspended);
    assert_eq!(bob.out_from, Some(next));
    assert_eq!(bob.out_at, sent_at.checked_add(Span::hours(24)));
}

// ---- the signer of an order that waits is gone ---------------------------------------------------------------

/// Admin 3 sends an order without a passkey, and before its day is over he is out, suspended, an ordinary member, or
/// his computer is out. The order never counts.
#[test]
fn an_order_that_waits_ends_with_the_right_of_its_signer() {
    let orders = [
        device_add_op(ANNA, 90),
        Op::DeviceRemove {
            which: Which::One {
                device: device(LAPTOP),
            },
            wipe: Wipe::Erase,
        },
        Op::Delegate {
            key: delegate_key(40),
            ops: BTreeSet::from([OpName::MemberSuspend]),
            expires: None,
        },
        Op::AdminQuorumSet {
            quorum: AdminQuorum::TWO,
        },
    ];
    let losses = [
        Op::MemberRemove { member: member(3) },
        Op::MemberSuspend { member: member(3) },
        Op::MemberRole {
            member: member(3),
            role: Role::Member,
            admin_scope: None,
        },
        device_remove_op(3),
    ];
    for order in &orders {
        for loss in &losses {
            let which = format!("{} and {}", order.name(), loss.name());
            let mut kit = team();
            let asked_for = kit.send_unseen(3, order.clone()).expect("admitted");
            assert_eq!(waits(&asked_for), Some(Span::hours(24)), "{which}");
            let mut all = ends(&kit.send(1, loss.clone()).expect("admitted"));
            let after = kit.wait(Span::hours(24));
            all.extend(ends(&after));
            assert_eq!(all.len(), 1, "{which}: {all:?}");
            assert!(!all.contains(&WaitEnd::Counts), "{which}: {all:?}");
            assert!(!is_in(&kit, 90), "{which}");
            assert!(kit.state.delegation(&key(40)).is_none(), "{which}");
            assert_eq!(kit.state.policy().admin_quorum, AdminQuorum::ONE, "{which}");
            let erased = after.registry.iter().any(|row| {
                matches!(
                    row,
                    RegistryDelta::Revocation {
                        wipe: Wipe::Erase,
                        ..
                    }
                )
            });
            assert!(!erased, "{which}");
            everybody_reads_the_same(&kit);
        }
    }
}

/// Two admins ask for the keys of a colleague who has left. Before the three days are over one of the two is out,
/// and one admin alone opens nobody's files.
#[test]
fn an_opening_of_keys_ends_with_one_of_its_two_admins() {
    let mut kit = team();
    kit.must_with(
        4,
        &[PHONE],
        Op::MemberManaged {
            member: member(ANNA),
            managed: true,
        },
    );
    kit.must(
        1,
        Op::AdminQuorumSet {
            quorum: AdminQuorum::TWO,
        },
    );
    let open = Op::EscrowOpen {
        member: member(ANNA),
        reason: EscrowReason::LeaverHandover,
    };
    let effects = kit.send_with(3, &[4], open).expect("admitted");
    assert_eq!(waits(&effects), Some(kit.state.policy().escrow_open_wait));
    assert_eq!(kit.state.pending_escrow_opens().count(), 1);
    let mut both_stay = kit.clone();
    kit.must_with(1, &[2], Op::MemberRemove { member: member(4) });
    let wait = kit.state.policy().escrow_open_wait;
    assert_eq!(ends(&kit.wait(wait)), [WaitEnd::NotAllowedAnyMore]);
    assert_eq!(kit.state.pending_escrow_opens().count(), 0);
    assert_eq!(ends(&both_stay.wait(wait)), [WaitEnd::Counts]);
    assert_eq!(both_stay.state.pending_escrow_opens().count(), 1);
}

// ---- the rules of a group -------------------------------------------------------------------------------------

/// The team, with the group "finance" (1), its rules, and the group "invoices" (2) below it.
fn with_finance(rules: PolicyPatch) -> SignedKit {
    let mut kit = team();
    kit.make_group(1, None);
    kit.make_group(2, Some(1));
    kit.must(
        1,
        Op::PolicySet {
            scope: PolicyScope::Group(group(1)),
            patch: rules,
        },
    );
    kit
}

fn anna_comes_into_invoices(kit: &mut SignedKit) {
    kit.must(
        1,
        Op::GroupMember {
            group: group(2),
            member: member(ANNA),
            present: true,
        },
    );
}

/// The account allows ten devices, and an admin may bring one in. "Finance" allows two, and only the person himself
/// brings one in.
#[test]
fn the_stricter_rules_of_a_group_hold_for_the_devices_of_its_people() {
    let mut kit = with_finance(PolicyPatch {
        max_devices_per_member: Some(2),
        device_approval: Some(DeviceApproval::SelfOnly),
        ..PolicyPatch::none()
    });
    let third = |kit: &SignedKit, who| entry_of(kit, who, device_add_op(ANNA, 90));
    assert_eq!(kit.verdict(&third(&kit, Who::Phone)), Ok(()));
    assert_eq!(kit.verdict(&third(&kit, Who::Admin)), Ok(()));
    anna_comes_into_invoices(&mut kit);
    assert_eq!(
        kit.verdict(&third(&kit, Who::Phone)),
        Err(Refusal::PolicyForbids(PolicyReason::MaxDevices { max: 2 }))
    );
    assert_eq!(
        kit.verdict(&third(&kit, Who::Admin)),
        Err(Refusal::PolicyForbids(PolicyReason::DeviceApprovalSelfOnly))
    );
    // An admin beside her own phone counts for no new set of ways either: it waits as if she had signed alone.
    let alone = kit.clone().must_push(set_with(&kit, None));
    let with_an_admin = kit.clone().must_push(set_with(&kit, Some(Who::Admin)));
    assert_eq!(waits(&with_an_admin), waits(&alone));
    // Her paper lets her in as before.
    assert_eq!(kit.verdict(&third(&kit, Who::Paper)), Ok(()));
}

/// "Finance" asks for ten days before somebody opens the files of one of its people. That also holds when an admin
/// suspends her first.
#[test]
fn the_longer_wait_of_a_group_holds_before_the_files_of_its_people_are_opened() {
    let days = Span::days(10);
    let mut kit = with_finance(PolicyPatch {
        escrow_open_wait: Some(days),
        ..PolicyPatch::none()
    });
    kit.must_with(
        4,
        &[PHONE],
        Op::MemberManaged {
            member: member(ANNA),
            managed: true,
        },
    );
    let open = |kit: &mut SignedKit| {
        let order = Op::EscrowOpen {
            member: member(ANNA),
            reason: EscrowReason::LeaverHandover,
        };
        let at = kit.stamp();
        let effects = kit.send_with(3, &[4], order).expect("admitted");
        let ready = kit.state.pending_escrow_opens().next().expect("it waits");
        let wait = waits(&effects).expect("it waits");
        assert_eq!(
            ready.ready_at,
            at.checked_add(wait),
            "both say the same time"
        );
        wait
    };
    assert_eq!(
        open(&mut kit.clone()),
        kit.state.policy().escrow_open_wait,
        "Anna is not in the group yet"
    );
    anna_comes_into_invoices(&mut kit);
    assert_eq!(open(&mut kit.clone()), days);
    kit.must(
        4,
        Op::MemberSuspend {
            member: member(ANNA),
        },
    );
    assert_eq!(open(&mut kit), days);
}

// ---- the end of the account ----------------------------------------------------------------------------------

#[test]
fn an_account_is_deleted_after_two_weeks_in_which_everybody_goes_on() {
    let mut kit = team();
    let sent = unseen(kit.entry_by(1, &[], Op::AccountDelete));
    assert_eq!(kit.verdict(&sent), Err(Refusal::AssertionMissing));
    let effects = kit.send(1, Op::AccountDelete).expect("admitted");
    assert_eq!(waits(&effects), Some(Span::days(14)));
    let another = kit.entry_by(2, &[], Op::AccountDelete);
    assert_eq!(kit.verdict(&another), Err(Refusal::AnotherOneWaits));
    kit.advance(Span::days(13).as_secs());
    kit.make_group(1, None);
    assert_eq!(kit.state.life(), Life::Open);
    kit.advance(Span::days(1).as_secs());
    let late = kit.entry_by(1, &[], Op::GroupRename { group: group(1) });
    assert_eq!(kit.verdict(&late), Err(Refusal::AccountDeleted));
    let stop = kit.entry_by(
        1,
        &[],
        Op::Stop {
            entry: asked(&effects),
        },
    );
    assert_eq!(kit.verdict(&stop), Err(Refusal::AccountDeleted));
    assert_eq!(ends(&kit.wait(Span::secs(0))), [WaitEnd::Counts]);
    assert!(matches!(kit.state.life(), Life::Deleted { .. }));
}

#[test]
fn one_owner_one_admin_or_the_paper_of_one_calls_the_end_of_the_account_off() {
    let mut kit = team();
    // The second owner has a paper and the cards of two contacts.
    let his = ways_op(2, 1, &[(Way::Code, 80), (Way::Contacts, 81)]);
    kit.must_with(2, &[1], his);
    let entry = asked(&kit.send(1, Op::AccountDelete).expect("admitted"));
    // The last day.
    kit.advance(Span::days(13).as_secs() + Span::hours(23).as_secs());
    let stop = Op::Stop { entry };
    for (who, stops, may) in [
        ("an owner", kit.entry_by(2, &[], stop.clone()), true),
        ("an admin", kit.entry_by(4, &[], stop.clone()), true),
        (
            "the paper of an owner",
            kit.entry_by_way(2, Way::Code, stop.clone()),
            true,
        ),
        (
            "two contacts",
            kit.entry_by_way(2, Way::Contacts, stop.clone()),
            false,
        ),
        ("a member", kit.entry_by(PHONE, &[], stop.clone()), false),
        (
            "the paper of a member",
            kit.entry_by_way(ANNA, Way::Code, stop.clone()),
            false,
        ),
    ] {
        let mut kit = kit.clone();
        let answer = kit.push(stops);
        assert_eq!(answer.is_ok(), may, "{who}: {answer:?}");
        kit.wait(Span::days(3));
        assert_eq!(kit.state.life() == Life::Open, may, "{who}");
    }
}

// ---- who sends the hours -------------------------------------------------------------------------------------

/// A team in which one order of each length waits.
fn many_orders_wait() -> SignedKit {
    let mut kit = team();
    kit.enrol(7, Role::Member, &[], None);
    kit.must_push(entry_of(&kit, Who::AdminUnseen, device_add_op(7, 90)));
    kit.must_push(entry_of(&kit, Who::Paper, device_add_op(ANNA, 91)));
    kit.must_push(entry_of(&kit, Who::Contacts, device_add_op(ANNA, 92)));
    kit.must_push(set_with(&kit, None));
    kit.must(1, Op::MemberRemove { member: member(2) });
    kit.send_unseen(
        1,
        Op::MemberRole {
            member: member(7),
            role: Role::Admin,
            admin_scope: None,
        },
    )
    .expect("admitted");
    // Admin 3 is out before his order counts.
    kit.advance(Span::hours(3).as_secs());
    kit.must(1, device_remove_op(3));
    assert_eq!(kit.state.waiting().count(), 5);
    kit
}

/// One node looks every hour whether a wait is over, and another one was off for a month.
#[test]
fn settle_in_many_steps_is_settle_in_one() {
    let kit = many_orders_wait();
    let end = at(kit.stamp().as_secs() + Span::days(31).as_secs());
    let mut at_once = kit.state.clone();
    let rows = settle(&mut at_once, end).registry;
    assert!(rows.len() > 5);
    let mut hourly = kit.state.clone();
    let mut hourly_rows = Vec::new();
    for hour in 0..=(31 * 24) {
        let now = at(kit.stamp().as_secs() + Span::hours(hour).as_secs());
        hourly_rows.extend(settle(&mut hourly, now).registry);
        // Nobody who asks twice gets another answer.
        assert!(settle(&mut hourly, now).registry.is_empty());
    }
    assert_eq!(hourly, at_once);
    assert_eq!(hourly.state_hash(), at_once.state_hash());
    assert_eq!(hourly_rows, rows);
    // And a node that has more entries in between says the same about the orders.
    let mut going_on = kit;
    for _ in 0..31 {
        going_on.advance(Span::days(1).as_secs());
        going_on.must(1, notes());
    }
    assert_eq!(going_on.state.waiting().count(), 0);
    assert_eq!(
        going_on.state.member(&member(7)).map(|carl| carl.role),
        at_once.member(&member(7)).map(|carl| carl.role)
    );
    everybody_reads_the_same(&going_on);
}

/// A thief's laptop waits for 14 days. A server that works for him gives the next entry the time of a day in two
/// weeks. The head that covers the entry has today's time, so the entry is an alarm, on a device that reads on and
/// on one that reads the log from its first entry.
#[test]
fn a_time_of_the_leader_in_the_future_ends_no_wait() {
    let mut kit = team();
    kit.must_push(entry_of(&kit, Who::Contacts, device_add_op(ANNA, 95)));
    let today = kit.stamp();
    let in_two_weeks = at(today.as_secs() + Span::days(14).as_secs());
    let entry = kit.entry_by(PHONE, &[], rekey_op(ANNA, 2, 64));
    let read_on = replay(
        kit.state.clone(),
        std::slice::from_ref(&entry),
        &FakeSets,
        &trusted(),
        kit.decoder(),
        &[in_two_weeks],
        today,
    );
    let alarm = Refusal::StampedAhead {
        stamp: in_two_weeks,
        head: today,
    };
    assert_eq!(read_on.err(), Some((0, alarm.clone())));

    let mut entries: Vec<RawEntry> = kit.log.iter().map(|(entry, _)| entry.clone()).collect();
    let mut stamps: Vec<Stamp> = kit.log.iter().map(|(_, stamp)| *stamp).collect();
    entries.push(entry);
    stamps.push(in_two_weeks);
    let from_the_start = replay(
        TeamState::empty(account()),
        &entries,
        &FakeSets,
        &trusted(),
        kit.decoder(),
        &stamps,
        today,
    );
    assert_eq!(from_the_start.err(), Some((entries.len() - 1, alarm)));

    // Without a new entry it is the head that says the time, and a head from before the newest entry is none.
    let mut state = kit.state.clone();
    let before = state.clone();
    let newest_entry = state.tip().last_at().expect("a stamp");
    let too_old = at(newest_entry.as_secs() - 1);
    assert!(settle_to_head(&mut state, too_old).is_err());
    assert_eq!(state, before);
    assert!(settle_to_head(&mut state, today).is_ok());
    assert!(!state.device_is_active_at(&device(95), today));
}

/// The signed head of this log at `signed`, as a device remembers it.
fn seen_at(kit: &SignedKit, signed: Stamp) -> SeenHead {
    let newest = kit.state.head().expect("a head");
    SeenHead {
        place: Place {
            seq: newest.seq,
            hash: newest.hash,
            restores: kit.state.tip().epoch(),
        },
        times: kit.state.tip().times(),
        signed,
    }
}

/// What a device makes of one new entry with this stamp.
fn reads_on(
    kit: &SignedKit,
    entry: &RawEntry,
    stamp: Stamp,
    heads: Heads,
) -> Result<TeamState, Refusal> {
    let read = replay(
        kit.state.clone(),
        std::slice::from_ref(entry),
        &FakeSets,
        &trusted(),
        kit.decoder(),
        &[stamp],
        heads,
    );
    read.map_err(|(_, why)| why)
}

/// Anna's laptop came in with her paper and waited for two days. She writes with it for a month, then it is taken out.
/// Servers that somebody has broken into write the second day beside that entry, when the laptop still waited. All that
/// Anna wrote in the month would count for nobody.
#[test]
fn an_old_stamp_on_a_true_removal_is_refused() {
    let mut kit = in_with(team(), Who::Paper, 90, Span::hours(48));
    let let_in = kit.state.head().expect("a head").seq;
    let second_day = kit.stamp().checked_add(Span::hours(30)).expect("a time");
    kit.advance(Span::days(30).as_secs());
    let last_night = seen_at(&kit, kit.stamp());
    kit.advance(Span::hours(10).as_secs());
    let now = kit.stamp();
    let out = kit.entry_by(1, &[], device_remove_op(90));
    let laptop = |state: &TeamState| {
        let there = state.at_place(let_in).expect("it is read");
        there.device(&device(90)).expect("the laptop").counts(now)
    };
    let seen = Some(last_night);
    let honest = reads_on(&kit, &out, now, Heads { seen, now }).expect("a true removal");
    assert_eq!(laptop(&honest), Counts::Yes);
    let alarm = Refusal::StampedBeforeHead(StampedBeforeHead {
        stamp: second_day,
        head: last_night.signed,
    });
    assert_eq!(alarm.class(), RefusalClass::Alarm);
    let hacked = reads_on(&kit, &out, second_day, Heads { seen, now });
    assert_eq!(hacked.err(), Some(alarm));
    // A device that has seen no head before cannot know better.
    let fooled = reads_on(&kit, &out, second_day, now.into()).expect("it fits");
    assert_eq!(laptop(&fooled), Counts::No);
}

/// The servers have lost the time. Until they know it again, heads and entries get a time before the end of the first
/// wait. An admin stops the thief's phone three hours after that end.
#[test]
fn a_stop_after_a_head_without_agreed_time_counts() {
    let kit = in_with(team(), Who::Paper, 90, Span::hours(48));
    let entry = the_one_that_waits(&kit);
    let waiting = kit.state.waiting().next().expect("it waits");
    let stands_still = at(waiting.counts_from.as_secs() - 1);
    let later = waiting.counts_from.checked_add(Span::hours(3));
    let later = later.expect("a time");
    let of_the_true_time = Shape {
        at: Some(later),
        ..Shape::default()
    };
    let stop = kit.reshape(
        &entry_of(&kit, Who::Admin, Op::Stop { entry }),
        of_the_true_time,
    );
    let heads = |signed: Stamp| Heads {
        seen: Some(seen_at(&kit, signed)),
        now: later,
    };
    let stopped = reads_on(&kit, &stop, stands_still, heads(stands_still));
    let stopped = stopped.expect("the stop is taken");
    assert!(stopped.waiting().next().is_none());
    assert!(!stopped.device_is_active_at(&device(90), later));
    // A head with the true time would turn the honest stop into an alarm. So it says the time that the next entry gets.
    let refused = reads_on(&kit, &stop, stands_still, heads(later));
    assert!(matches!(refused, Err(Refusal::StampedBeforeHead(_))));
}

/// The signer of an entry says an old time. The waits go by the time of the leader.
#[test]
fn the_time_that_a_signer_gives_ends_no_wait() {
    let mut kit = team();
    let long_ago = Shape {
        at: Some(at(1)),
        ..Shape::default()
    };
    let entry = kit.reshape(
        &entry_of(&kit, Who::Paper, device_add_op(ANNA, 90)),
        long_ago,
    );
    let effects = kit.must_push(entry);
    assert_eq!(waits(&effects), Some(Span::hours(48)));
    assert!(!is_in(&kit, 90));
}

/// A phone that came with Anna's paper waits until noon, and at noon owner 2 is out. Admin 3 lost his role at ten.
/// The servers know the time until eleven. Somebody asks one of them at three, and at midnight.
#[test]
fn no_wait_ends_after_the_last_agreed_time() {
    let mut kit = in_with(team(), Who::Paper, 90, Span::hours(48));
    kit.must(1, Op::MemberRemove { member: member(2) });
    kit.advance(Span::hours(22).as_secs());
    let no_admin = Op::MemberRole {
        member: member(3),
        role: Role::Member,
        admin_scope: None,
    };
    let effects = kit.send_unseen(1, no_admin).expect("admitted");
    assert_eq!(waits(&effects), Some(Span::hours(24)));
    let newest = kit.state.head().expect("a head").seq;
    let after = |hours: u32| {
        let time = kit.stamp().checked_add(Span::hours(hours));
        time.expect("a time")
    };
    let eleven = after(25);
    let mut now = kit.state.clone();
    settle_and_hold(&mut now, eleven);
    let mut only_settled = kit.state.clone();
    settle(&mut only_settled, eleven);
    assert_eq!(now.member(&member(3)).map(|of| of.role), Some(Role::Member));
    for asked in [after(29), after(38)] {
        let there = now.at_place(newest).expect("it is read");
        let phone = there.device(&device(90)).expect("the phone waits");
        assert!(matches!(phone.counts(asked), Counts::NotBefore(_)));
        assert!(!now.device_is_active_at(&device(90), asked));
        assert!(there.is_active(&member(2), asked));
        let mut later = now.clone();
        assert!(ends(&settle(&mut later, asked)).is_empty());
        assert_eq!(later, now);
        // Without it the time of the one who asks ends both waits.
        let there = only_settled.at_place(newest).expect("it is read");
        assert!(only_settled.device_is_active_at(&device(90), asked));
        assert!(!there.is_active(&member(2), asked));
    }
}

/// The first seven days in a role, the time in which somebody can object to the opening of his files, and the day after
/// a passkey went away do not end either.
#[test]
fn nobody_gets_a_right_while_the_time_stands_still() {
    let mut kit = team();
    kit.must_with(
        4,
        &[PHONE],
        Op::MemberManaged {
            member: member(ANNA),
            managed: true,
        },
    );
    let open = Op::EscrowOpen {
        member: member(ANNA),
        reason: EscrowReason::LeaverHandover,
    };
    kit.must_with(3, &[4], open);
    let gone = kit.send_unseen(PHONE, passkeys_op(ANNA, &[]));
    gone.expect("a passkey goes at once");
    kit.must(
        1,
        Op::MemberRole {
            member: member(ANNA),
            role: Role::Owner,
            admin_scope: None,
        },
    );
    let anna = |state: &TeamState| state.member(&member(ANNA)).expect("Anna").clone();
    let after = |days: u32| {
        let time = kit.stamp().checked_add(Span::days(days));
        time.expect("a time")
    };
    let ready = |state: &TeamState| {
        let open = state.pending_escrow_opens().next().expect("it waits");
        open.ready_at.expect("a time")
    };
    let missed = |state: &TeamState| anna(state).passkey_missed_until.expect("a time");
    assert!(ready(&kit.state) < after(30));
    assert!(missed(&kit.state) < after(30));
    // The same three waits are the ones whose end somebody can ask for.
    let mut ends = Vec::new();
    let mut until = kit.stamp();
    while let Some(end) = next_end(&kit.state, until) {
        ends.push(end);
        until = end;
    }
    let InRole::Since(owner) = anna(&kit.state).in_role else {
        panic!("Anna became an owner a moment ago");
    };
    let old_enough = owner.checked_add(NEW_IN_THE_ROLE).expect("a time");
    let mut all_three = vec![ready(&kit.state), missed(&kit.state), old_enough];
    all_three.sort_unstable();
    assert_eq!(ends, all_three);
    let mut now = kit.state.clone();
    settle_and_hold(&mut now, kit.stamp());
    assert!(ready(&now) > after(30));
    assert!(missed(&now) > after(30));
    let mut now = kit.state.clone();
    settle_and_hold(&mut now, after(6));
    assert!(!counts_in_the_order(&anna(&now), Role::Owner, after(30)));
    let mut now = kit.state.clone();
    settle_and_hold(&mut now, after(7));
    assert!(counts_in_the_order(&anna(&now), Role::Owner, after(7)));
}

/// The servers have lost the time at eleven, and every entry gets the stamp of that moment. At two Anna sees that the
/// thief's phone waits, and her laptop writes down the true time.
#[test]
fn a_stop_without_agreed_time_still_stops() {
    let three_hours_later = |kit: &SignedKit, entry: RawEntry| {
        let shape = Shape {
            at: kit.stamp().checked_add(Span::hours(3)),
            ..Shape::default()
        };
        kit.reshape(&entry, shape)
    };
    let mut kit = in_with(team(), Who::Paper, 90, Span::hours(48));
    let entry = the_one_that_waits(&kit);
    let stop = three_hours_later(&kit, entry_of(&kit, Who::Admin, Op::Stop { entry }));
    kit.push(stop).expect("the stop is taken");
    assert!(kit.state.waiting().next().is_none());
    // Everything else that takes away and counts at once.
    kit.must(1, invite_op(7, &[]));
    for op in [
        device_remove_op(LAPTOP),
        Op::DeviceRefuse {
            device: device(77),
            key: key(77),
        },
        Op::MemberSuspend {
            member: member(ANNA),
        },
        Op::MemberRemove { member: member(7) },
        Op::MemberRole {
            member: member(3),
            role: Role::Member,
            admin_scope: None,
        },
    ] {
        let entry = three_hours_later(&kit, kit.entry_by(1, &[], op.clone()));
        let admitted = kit.check(&entry).map(|admitted| admitted.gives());
        assert_eq!(admitted, Ok(Gives::Takes), "{op:?}");
        let effects = kit.push(entry);
        let effects = effects.unwrap_or_else(|why| panic!("{op:?} is refused: {why}"));
        assert_eq!(waits(&effects), None, "{op:?}");
    }
    everybody_reads_the_same(&kit);
}

/// What gives something, and what waits, comes with a time that fits. A hacked server could end the wait with an old
/// stamp: the owner would be out before he can say no.
#[test]
fn a_role_from_the_future_is_refused() {
    let kit = team();
    let mine = Signer::Device(device(1));
    let ahead = kit.stamp().checked_add(Span::hours(3)).expect("a time");
    let of_the_future = Shape {
        at: Some(ahead),
        ..Shape::default()
    };
    let refused = Err(Refusal::SignedAhead {
        signed: ahead,
        stamp: kit.stamp(),
    });
    let role = |n: u8, role: Role| Op::MemberRole {
        member: member(n),
        role,
        admin_scope: None,
    };
    for op in [
        role(ANNA, Role::Admin),
        role(3, Role::Owner),
        // The role that he has already.
        role(3, Role::Admin),
        // Owner 2 has two days to say no.
        Op::MemberRemove { member: member(2) },
        role(2, Role::Admin),
        notes(),
    ] {
        let entry = kit.entry_shaped(mine, op.clone(), &[], None, of_the_future);
        assert_eq!(kit.verdict(&entry), refused, "{op:?}");
        let of_now = kit.entry(mine, op.clone(), &[], None);
        let admitted = kit.check(&of_now).map(|admitted| admitted.gives());
        assert_eq!(admitted, Ok(Gives::Gives), "{op:?}");
    }
    // Nobody was at the keyboard. The laptop would be out at once, and its files go after a day.
    let erase = Op::DeviceRemove {
        which: Which::One {
            device: device(LAPTOP),
        },
        wipe: Wipe::Erase,
    };
    let entry = kit.entry_shaped(
        Signer::Device(device(PHONE)),
        erase,
        &[],
        None,
        of_the_future,
    );
    assert_eq!(kit.verdict(&unseen(entry.clone())), refused);
    assert_eq!(kit.verdict(&entry), Ok(()));
}

// ---- one change, several entries -----------------------------------------------------------------------------

#[test]
fn the_entries_of_one_change_need_each_other() {
    let kit = team();
    let now = kit.stamp();
    let by = |n: u8, op: Op| kit.entry_by(n, &[], op);
    let lock = || by(PHONE, device_remove_op(LAPTOP));
    let next_key = || by(PHONE, rekey_op(ANNA, 2, 64));
    let app = || by(PHONE, notes());
    let check = |entries: &[RawEntry]| check_change(&kit.state, entries, now);
    assert_eq!(check(&[]), Err(BadChange::Empty));
    assert_eq!(
        check(&[app(), app(), app(), app(), app()]),
        Err(BadChange::TooMany)
    );
    assert_eq!(check(&[app(), app(), app(), app()]), Ok(()));
    // Anna takes her stolen laptop out: the next key comes behind the lock and not before it.
    assert_eq!(check(&[lock()]), Err(BadChange::LockWithoutNewKey));
    assert_eq!(check(&[lock(), next_key()]), Ok(()));
    assert_eq!(
        check(&[next_key(), lock()]),
        Err(BadChange::LockWithoutNewKey)
    );
    // The key of somebody else is none for her.
    let another = by(PHONE, rekey_op(2, 2, 64));
    assert_eq!(check(&[lock(), another]), Err(BadChange::LockWithoutNewKey));
    // Whoever signs himself out would know the key.
    let out = || by(PHONE, device_remove_op(PHONE));
    assert_eq!(check(&[out()]), Ok(()));
    assert_eq!(
        check(&[out(), next_key()]),
        Err(BadChange::NewKeyFromTheOneWhoGoes)
    );
    assert_eq!(
        check(&[next_key(), out()]),
        Err(BadChange::NewKeyFromTheOneWhoGoes)
    );
    // An admin and the paper have no key of hers.
    assert_eq!(check(&[by(4, device_remove_op(LAPTOP))]), Ok(()));
    assert_eq!(
        check(&[entry_of(&kit, Who::Paper, everything_of_annas())]),
        Ok(())
    );
}

/// The servers have lost the time at eleven. At three Anna locks her stolen laptop with her phone, and the phone writes
/// down the true time. The next key has to wait until there is a time again, and until then it is due.
#[test]
fn a_lock_comes_alone_while_the_time_stands_still() {
    let mut kit = team();
    let signed_after = |kit: &SignedKit, span: Span| {
        let shape = Shape {
            at: kit.stamp().checked_add(span),
            ..Shape::default()
        };
        kit.reshape(&kit.entry_by(PHONE, &[], device_remove_op(LAPTOP)), shape)
    };
    let check =
        |entry: &RawEntry| check_change(&kit.state, std::slice::from_ref(entry), kit.stamp());
    // A clock that is a little fast is no reason to forget the key.
    let a_little = signed_after(&kit, MAX_AHEAD);
    assert_eq!(check(&a_little), Err(BadChange::LockWithoutNewKey));
    let at_three = signed_after(&kit, Span::hours(4));
    assert_eq!(check(&at_three), Ok(()));
    kit.push(at_three).expect("the lock is taken");
    let anna = |kit: &SignedKit| kit.state.member(&member(ANNA)).expect("Anna").key_stands;
    assert!(matches!(anna(&kit), KeyStands::Due { .. }));
    // The time is back, and the phone makes the next key.
    kit.advance(Span::hours(5).as_secs());
    kit.must(PHONE, rekey_op(ANNA, 2, 64));
    assert_eq!(anna(&kit), KeyStands::InUse);
}

/// The entry says which sealed name belongs to it, and the name has to come with it: the device that made it may never
/// come back, and then nobody could say what the group is called.
#[test]
fn a_new_entry_brings_the_names_that_it_signs() {
    let kit = team();
    let sales = Op::GroupCreate {
        group: group(9),
        parent: None,
    };
    let signer = Signer::Device(device(PHONE));
    let mut entry = kit.entry(signer, sales, &[], Some(vec![7; 60]));
    let check =
        |entry: &RawEntry| check_change(&kit.state, std::slice::from_ref(entry), kit.stamp());
    assert_eq!(check(&entry), Ok(()));
    entry.sealed = None;
    assert_eq!(check(&entry), Err(BadChange::WithoutItsNames));
}

#[test]
fn whoever_comes_new_brings_his_ways_back_in() {
    let mut kit = team();
    kit.must(1, invite_op(7, &[]));
    let now = kit.stamp();
    let join = kit.entry(Signer::Device(device(7)), join_op(7, 7), &[1], None);
    let passkeys = kit.entry_by(7, &[], passkeys_op(7, &[7]));
    let his_ways = kit.entry_by(7, &[], ways_op(7, 1, &[(Way::Code, 70)]));
    let annas = kit.entry_by(7, &[], ways_op(ANNA, 2, &[(Way::Code, 70)]));
    let check = |entries: &[RawEntry]| check_change(&kit.state, entries, now);
    let missing = Err(BadChange::NoWayBackIn);
    assert_eq!(check(&[join.clone(), passkeys.clone()]), missing);
    assert_eq!(check(&[join.clone(), annas]), missing);
    assert_eq!(check(&[join, passkeys, his_ways]), Ok(()));
}

/// Bob stands beside Anna in the kitchen, and her laptop sends his invitation and his first device in one change.
#[test]
fn whoever_is_invited_and_joins_in_one_change_brings_his_ways_back_in_too() {
    let kit = team();
    let invite = kit.entry_by(1, &[], invite_op(7, &[]));
    let join = kit.entry(Signer::Device(device(7)), join_op(7, 7), &[1], None);
    let his_ways = kit.entry_by(7, &[], ways_op(7, 1, &[(Way::Code, 70)]));
    let check = |entries: &[RawEntry]| check_change(&kit.state, entries, kit.stamp());
    let both = [invite.clone(), join.clone()];
    assert_eq!(check(&both), Err(BadChange::NoWayBackIn));
    assert_eq!(check(&[invite.clone(), join.clone(), his_ways]), Ok(()));
    // A server that writes files into a space has no paper.
    let mut a_program = invite;
    let Op::MemberInvite { kind, .. } = &mut a_program.op else {
        panic!("an invitation");
    };
    *kind = MemberKind::App;
    assert_eq!(check(&[a_program, join]), Ok(()));
}

// ---- the state and its past ----------------------------------------------------------------------------------

/// The hash of the state covers the rows of today. How the team came to them is in the chain of the entries.
#[test]
fn the_same_rows_with_another_past_have_one_root() {
    let kit = many_orders_wait();
    let mut without_a_past = kit.state.clone();
    without_a_past.past = Past::default();
    assert_ne!(without_a_past, kit.state);
    assert_eq!(without_a_past.state_hash(), kit.state.state_hash());
    // And the order that waits is a row like every other one.
    let mut without_an_order = kit.state.clone();
    let first: ChainSeq = kit.state.waiting().next().expect("an order").place.seq;
    without_an_order.waiting.remove(&first);
    assert_ne!(without_an_order.state_hash(), kit.state.state_hash());
}

/// The list of the passkeys is the whole list: what is not in it is out.
#[test]
fn a_shorter_list_takes_the_other_passkeys_out_at_once() {
    let mut kit = team();
    kit.must(PHONE, passkeys_op(ANNA, &[ANNA, 66]));
    let listed = |kit: &SignedKit| {
        let anna = kit.state.member(&member(ANNA)).expect("Anna");
        anna.passkeys.keys().cloned().collect::<Vec<_>>()
    };
    assert_eq!(listed(&kit), [passkey_id(ANNA), passkey_id(66)]);
    // Nobody was seen: 66 goes at once, and 67 comes after a day.
    let effects = kit
        .send_unseen(PHONE, passkeys_op(ANNA, &[ANNA, 67]))
        .expect("admitted");
    assert_eq!(waits(&effects), Some(Span::hours(24)));
    assert_eq!(listed(&kit), [passkey_id(ANNA)]);
    kit.wait(Span::hours(24));
    assert_eq!(listed(&kit), [passkey_id(ANNA), passkey_id(67)]);
}
